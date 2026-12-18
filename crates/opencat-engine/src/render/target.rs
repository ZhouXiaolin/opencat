//! RenderTarget / StreamRunner —— 执行端骨架（M4-⑦ A′，ADR 0001：只住 engine）。
//!
//! 红线（评审拍板）：
//! - [`RenderTarget::execute`] 吃一帧纯数据 [`FrameJob`]，**不收帧号**——
//!   帧序由调用方（script 侧 frame=f(t)）与 [`StreamRunner`] 的 lane 化
//!   通道 FIFO + `recv_px` 重排承载；重叠流水线（render(N+1) 与
//!   execute(N) 分线程重叠）的命脉就是执行端对「这是第几帧」零依赖。
//!   `FrameJob::label` 只是日志/dump 标签与 lane 分发/重排凭据。
//! - 后端实现不碰 [`OutputFormat`](super::OutputFormat)/flume——运输带
//!   细节全部住 [`StreamRunner`]。
//! - `OC_GPU_PIPELINE` 只选择 GPU 或 CPU；
//!   SwiftShader 只服务 ANGLE/wgpu 的 GL/WEBGPU 流，Skia 2D 走 CPU 光栅。

use std::sync::{Arc, Mutex};

use anyhow::{Result, anyhow};

use super::executor::EngineDrawExecutor;
#[cfg(any(target_os = "windows", target_os = "linux"))]
use super::VkRenderSession as GpuRenderSession;
#[cfg(target_os = "macos")]
use super::MetalRenderSession as GpuRenderSession;
use super::{GeneratedImageCache, generated_image_cache_from_env};
use crate::media::MediaContext;
use crate::resource::loader::EngineLoader;
use opencat_core::ir::RenderFrame;

/// 一帧执行的纯数据输入。`render` 按值接管（`draw` 在重放中被排空）；
/// `loader` 提供当前帧要读取的宿主资源；`label` 仅用于日志/dump 文件名
/// （通常 = 帧号，但执行语义绝不读它）。
pub struct FrameJob<'a> {
    pub render: RenderFrame,
    pub loader: &'a EngineLoader,
    pub label: u32,
}

/// 渲染目标：执行端统一签名（评审 B 的定型依据）。
///
/// 实现者自带会话级可变协作者（draw executor / generated cache /
/// media ctx）——它们只属于执行线程，不跨线程；本 trait 只约定
/// 「一帧纯数据进、一帧 premul RGBA 出」。
pub trait RenderTarget {
    fn execute(&mut self, job: FrameJob<'_>) -> Result<Option<Vec<u8>>>;
    fn drain(&mut self) -> Result<Option<Vec<u8>>> {
        Ok(None)
    }
    fn set_pixel_recycle(&mut self, rx: Option<std::sync::mpsc::Receiver<Vec<u8>>>) {
        let _ = rx;
    }
    /// 本 target 是否自己消费 `RenderFrame.gpu`（Vulkan 腿在 execute_render
    /// 里执行 GL/wgpu 流）。CPU 光栅返回 false：调用方必须先跑有序 GPU
    /// 阶段（回填 plan）再 execute。
    fn consumes_gpu_streams(&self) -> bool {
        false
    }
    fn pixels_are_deferred(&self) -> bool {
        true
    }
}

/// 工厂产物（`Box<dyn RenderTarget>`）直接当 target 用：StreamRunner 的
/// `make_target` 闭包走 [`make_render_target`] 时，执行线程拿到的就是
/// boxed trait 对象——委托 impl 让它与具名 target 同型，Vulkan/CPU 判别
/// 在 Png、MP4、单帧三路一致。
impl RenderTarget for Box<dyn RenderTarget> {
    fn execute(&mut self, job: FrameJob<'_>) -> Result<Option<Vec<u8>>> {
        (**self).execute(job)
    }
    fn drain(&mut self) -> Result<Option<Vec<u8>>> {
        (**self).drain()
    }
    fn set_pixel_recycle(&mut self, rx: Option<std::sync::mpsc::Receiver<Vec<u8>>>) {
        (**self).set_pixel_recycle(rx)
    }
    fn consumes_gpu_streams(&self) -> bool {
        (**self).consumes_gpu_streams()
    }
    fn pixels_are_deferred(&self) -> bool {
        (**self).pixels_are_deferred()
    }
}

/// 生产路的 [`RenderTarget`] 适配：会话 + 执行线程专属协作者
/// 全部在此自建（GL/Skia 上下文非 Send，产物不跨线程）。
pub struct GpuRenderTarget {
    session: GpuRenderSession,
    executor: EngineDrawExecutor,
    generated_cache: GeneratedImageCache,
    media_ctx: MediaContext,
    px_recycle: Option<std::sync::mpsc::Receiver<Vec<u8>>>,
}

impl GpuRenderTarget {
    /// 建会话与线程专属协作者。`width`/`height` 用编排层算好的对齐尺寸
    /// （x264 偶数要求，收编前 = `aligned_info`）；`fps` 进 `MediaContext`
    /// （实时解码窗口用）。
    pub fn new(
        width: u32,
        height: u32,
        fps: u32,
        prefetch: Option<std::sync::Arc<crate::media::prefetch::VideoPrefetchPool>>,
    ) -> Result<Self> {
        let mut media_ctx = MediaContext::with_media_caps(
            super::charter::media_frames_per_worker(),
            super::charter::lanes_per_asset(),
            super::charter::video_assets_budget(),
        );
        media_ctx.set_composition_fps(fps);
        if let Some(pool) = prefetch {
            media_ctx.attach_prefetch_pool(pool);
        }
        Ok(Self {
            session: GpuRenderSession::new(width, height)?,
            executor: EngineDrawExecutor::new(),
            generated_cache: generated_image_cache_from_env(),
            media_ctx,
            px_recycle: None,
        })
    }
}

impl RenderTarget for GpuRenderTarget {
    fn execute(&mut self, job: FrameJob<'_>) -> Result<Option<Vec<u8>>> {
        self.session.execute_render(
            job.render,
            &mut self.executor,
            &mut self.generated_cache,
            &mut self.media_ctx,
            job.loader,
            job.label,
            self.px_recycle.as_ref(),
        )
    }

    fn set_pixel_recycle(&mut self, rx: Option<std::sync::mpsc::Receiver<Vec<u8>>>) {
        self.px_recycle = rx;
    }

    fn consumes_gpu_streams(&self) -> bool {
        true
    }

    fn drain(&mut self) -> Result<Option<Vec<u8>>> {
        let px = self.session.drain_render()?;
        Ok(if px.is_empty() { None } else { Some(px) })
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub use self::GpuRenderTarget as VkRenderTarget;
#[cfg(target_os = "macos")]
pub use self::GpuRenderTarget as MetalRenderTarget;

/// CPU 软光栅目标（三平台通用）：Skia raster surface 直接画 2D。GPU 命令
/// 流不在此执行——GL/wgpu 上下文线程本地且跨帧有状态，流段由调用方的
/// 有序 GPU 阶段（[`StreamRunner`] 的中转线程 / Png、单帧的主线程）先行
/// 执行回填 plan，到这里时 `RenderFrame.gpu` 已被消费。
pub struct CpuRenderTarget {
    executor: EngineDrawExecutor,
    generated_cache: GeneratedImageCache,
    media_ctx: MediaContext,
    surface_w: u32,
    surface_h: u32,
    px_recycle: Option<std::sync::mpsc::Receiver<Vec<u8>>>,
}

impl CpuRenderTarget {
    pub fn new(
        width: u32,
        height: u32,
        fps: u32,
        prefetch: Option<std::sync::Arc<crate::media::prefetch::VideoPrefetchPool>>,
    ) -> Result<Self> {
        let mut media_ctx = MediaContext::with_media_caps(
            super::charter::media_frames_per_worker(),
            super::charter::lanes_per_asset(),
            super::charter::video_assets_budget(),
        );
        media_ctx.set_composition_fps(fps);
        if let Some(pool) = prefetch {
            media_ctx.attach_prefetch_pool(pool);
        }
        Ok(Self {
            executor: EngineDrawExecutor::new(),
            generated_cache: generated_image_cache_from_env(),
            media_ctx,
            surface_w: width,
            surface_h: height,
            px_recycle: None,
        })
    }
}

impl RenderTarget for CpuRenderTarget {
    fn execute(&mut self, job: FrameJob<'_>) -> Result<Option<Vec<u8>>> {
        let timing = opencat_core::env::flag("OC_FRAME_TIMING");
        let t0 = timing.then(std::time::Instant::now);
        let mut frame = job.render.draw;
        let media_plan = &job.render.media;

        let mut surface = skia_safe::surfaces::raster_n32_premul((
            self.surface_w as i32,
            self.surface_h as i32,
        ))
        .ok_or_else(|| anyhow!("failed to create skia raster surface"))?;

        let canvas = surface.canvas();

        super::frame::execute_render_frame(
            &mut frame,
            media_plan,
            job.loader,
            super::frame::FrameExec {
                executor: &mut self.executor,
                media_ctx: &mut self.media_ctx,
                generated_cache: &mut self.generated_cache,
            },
            canvas,
        )?;
        let t_draw = t0.map(|t| t.elapsed());

        let image = surface.image_snapshot();
        let image_info = skia_safe::ImageInfo::new(
            (self.surface_w as i32, self.surface_h as i32),
            skia_safe::ColorType::RGBA8888,
            skia_safe::AlphaType::Premul,
            None,
        );
        let px_len = (self.surface_w as usize) * (self.surface_h as usize) * 4;
        let mut rgba = self
            .px_recycle
            .as_ref()
            .and_then(|rx| rx.try_recv().ok())
            .filter(|buf| buf.len() == px_len)
            .unwrap_or_else(|| vec![0u8; px_len]);
        let read_ok = image.read_pixels(
            &image_info,
            rgba.as_mut_slice(),
            self.surface_w as usize * 4,
            (0, 0),
            skia_safe::image::CachingHint::Allow,
        );
        if !read_ok {
            return Err(anyhow!("failed to read pixels from skia surface"));
        }
        if let Some(t0) = t0 {
            let t_end = t0.elapsed();
            // script 分段由编排层打（[timing-script]）；GPU 流段由有序 GPU
            // 阶段打（[timing-gpu]）；本行只覆盖 2D 光栅段。
            eprintln!(
                "[timing-cpu] f{} draw={:.1}ms readback={:.1}ms total={:.1}ms",
                job.label,
                (t_draw.unwrap_or_default()).as_secs_f64() * 1e3,
                (t_end - t_draw.unwrap_or_default()).as_secs_f64() * 1e3,
                t_end.as_secs_f64() * 1e3,
            );
        }
        Ok(Some(rgba))
    }

    fn pixels_are_deferred(&self) -> bool {
        false
    }

    fn set_pixel_recycle(&mut self, rx: Option<std::sync::mpsc::Receiver<Vec<u8>>>) {
        self.px_recycle = rx;
    }
}

/// 按 GPU 开关建执行端。真 GPU 走合成器；
/// `OC_ANGLE_SWIFTSHADER`（无 GPU 的软渲染腿）只把 ANGLE/wgpu 留在 SwiftShader，
/// Skia 2D 换 Skia 自有 CPU 光栅——SwiftShader 把同样的 2D 流光栅在 Vulkan 上会
/// 慢一倍以上（inspector 66k 点阵实测 241ms vs 106ms），且像素更远离 swgl 参考。
pub fn make_render_target(
    width: u32,
    height: u32,
    fps: u32,
    prefetch: Option<std::sync::Arc<crate::media::prefetch::VideoPrefetchPool>>,
) -> Result<Box<dyn RenderTarget>> {
    let target: Box<dyn RenderTarget> = match super::charter::Leg::detect() {
        super::charter::Leg::CpuRaster => {
            Box::new(CpuRenderTarget::new(width, height, fps, prefetch)?)
        }
        _ => Box::new(GpuRenderTarget::new(width, height, fps, prefetch)?),
    };
    Ok(target)
}

pub fn feed_depth(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|v| (1..=64).contains(v))
        .unwrap_or(default)
}

/// CPU 软光栅 worker 数的自动推导：只用静态事实（核数 × 帧尺寸），
/// 不读运行时负载——同一输入必须产出同样字节，参数不许随机器忙闲漂移。
/// `OC_RASTER_WORKERS`（1..=32）只作覆盖开关。每 worker 常驻一份
/// surface + 读回缓冲（1080p ≈ 16MB）与各自的解码/图缓存，尺寸翻倍
/// 收敛一档以限制常驻增量的增长。
pub fn auto_raster_workers(width: u32, height: u32) -> usize {
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let pixels = u64::from(width) * u64::from(height);
    let by_size = if pixels <= 2_073_600 {
        6
    } else if pixels <= 4_147_200 {
        2
    } else {
        1
    };
    let by_cpus = (cpus / 4).clamp(1, 6);
    by_size.min(by_cpus).max(1)
}

pub fn raster_workers_from_env(width: u32, height: u32) -> usize {
    std::env::var("OC_RASTER_WORKERS")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|v| (1..=32).contains(v))
        .unwrap_or_else(|| auto_raster_workers(width, height))
}

/// 执行端运输带的拓扑（原 GPU 分支手写编排的收编 + 帧级 2D 并行）：
///
/// `script 主线程产 RenderFrame → (flume, 背压 6) → GPU 中转线程
/// （唯一有序：GL/wgpu 流执行回填，`label % N` 分发）→ (flume×N, 背压 6)
/// → N 个 2D 光栅 worker（纯 CPU：Skia raster + 各自的 media_ctx/缓存）
/// → (flume×N, 像素合计背压 6) → `recv_px` 按帧序重排`。
///
/// GL/wgpu 上下线程本地且跨帧有状态（纹理/FBO/program 句柄跨帧引用），
/// 流执行必须全局单线程有序；worker 只复制纯 CPU 缓存，吃回填后的帧。
/// Vulkan 腿（`execute_gpu_stage=false`）中转线程纯转发——流执行仍在
/// VK 执行线程自己的 ANGLE 上下文里，N 固定 1。
/// 像素带 `label` 出站，`recv_px` 按 `expected % N` 选 lane 取头部并断言
/// label，乱序即报错。错误经槽位传递，`recv_px`/`finish` 处显式浮出。
pub struct StreamRunner {
    tx_gpu: Option<flume::Sender<(u32, RenderFrame, FrameKind)>>,
    tx_lanes: Vec<flume::Sender<(u32, RenderFrame, FrameKind)>>,
    rx_pxs: Vec<flume::Receiver<(u32, Vec<u8>)>>,
    /// 编码端下一次要的帧序号（`recv_px` 只被主线程回调调用）。
    next_px: std::cell::Cell<u32>,
    first_label: u32,
    end_label: u32,
    error: Arc<Mutex<Option<String>>>,
    handles: Vec<std::thread::JoinHandle<()>>,
    hints: Option<(
        Arc<EngineLoader>,
        Arc<crate::media::prefetch::VideoPrefetchPool>,
    )>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FrameKind {
    Warmup,
    Normal,
    Last,
}

#[derive(Default)]
pub(super) struct FramePump {
    label: Option<u32>,
    discard: bool,
}

impl FramePump {
    pub(super) fn after_execute(
        &mut self,
        label: u32,
        discard: bool,
        px: Option<Vec<u8>>,
    ) -> Option<(u32, Vec<u8>)> {
        let done = match (self.label, self.discard, px) {
            (Some(prev), false, Some(px)) => Some((prev, px)),
            _ => None,
        };
        self.label = Some(label);
        self.discard = discard;
        done
    }

    pub(super) fn after_drain(&mut self, px: Vec<u8>) -> Option<(u32, Vec<u8>)> {
        let label = self.pending();
        self.label = None;
        self.discard = true;
        label.map(|label| (label, px))
    }

    pub(super) fn pending(&self) -> Option<u32> {
        if self.discard {
            None
        } else {
            self.label
        }
    }
}

impl StreamRunner {
    /// 启动 1 个 GPU 中转线程 + `workers` 个 2D 光栅线程（≥1）。
    /// `execute_gpu_stage=true`（CPU 软光栅腿）时中转线程执行 GL/wgpu
    /// 流段（线程本地 CPU_GL 懒建，全局唯一上下文集合）；false（Vulkan
    /// 腿）时纯转发，流执行留在 VK 执行线程。`make_target` 在各光栅线程
    /// 内调用（产物留在该线程直到 `finish`）；背压与通道拓扑固定——GPU
    /// 与帧通道各深 `OC_FEED_FRAME_Q`，像素通道合计深 `OC_FEED_PX_Q`（按
    /// worker 均分）。编码回调每推进一帧 script、取一帧像素的节奏由编排
    /// 层保持（submit 先于 recv_px）。`first_label` 是像素消费起点（段首
    /// 预热帧不产像素）；`px_recycle` 只接给 0 号 lane（回收 receiver
    /// 单消费者，Vulkan 腿 workers=1 与原行为一致）。
    pub fn spawn<T, F>(
        make_target: F,
        loader: Arc<EngineLoader>,
        mut px_recycle: Option<std::sync::mpsc::Receiver<Vec<u8>>>,
        prefetch: Option<Arc<crate::media::prefetch::VideoPrefetchPool>>,
        workers: usize,
        execute_gpu_stage: bool,
        first_label: u32,
        end_label: u32,
    ) -> Result<Self>
    where
        T: RenderTarget + 'static,
        F: Fn() -> Result<T> + Clone + Send + 'static,
    {
        let workers = workers.max(1);
        let hints = prefetch.map(|pool| (Arc::clone(&loader), pool));
        let c = super::charter::current();
        let gpu_depth = c.gpu_q;
        let frame_depth = c.frame_q;
        let px_depth = c.px_q;
        let (tx_gpu, rx_gpu) = flume::bounded::<(u32, RenderFrame, FrameKind)>(gpu_depth);
        let mut tx_lanes = Vec::with_capacity(workers);
        let mut px_txs = Vec::with_capacity(workers);
        let mut rx_pxs = Vec::with_capacity(workers);
        let mut rx_lanes = Vec::with_capacity(workers);
        for _ in 0..workers {
            let (tx, rx) = flume::bounded::<(u32, RenderFrame, FrameKind)>(frame_depth);
            tx_lanes.push(tx);
            rx_lanes.push(rx);
            let (tx_px, rx_px) = flume::bounded::<(u32, Vec<u8>)>(px_depth);
            px_txs.push(tx_px);
            rx_pxs.push(rx_px);
        }
        let error: Arc<Mutex<Option<String>>> = Arc::default();
        let mut handles = Vec::with_capacity(workers + 1);
        {
            let err_slot = error.clone();
            let lane_txs = tx_lanes.clone();
            handles.push(
                    std::thread::Builder::new()
                    .name("oc-gpu-stage".into())
                    .spawn(move || {
                        let sum_timing = opencat_core::env::flag("OC_FRAME_TIMING");
                        let mut busy = 0.0f64;
                        let mut idle = 0.0f64;
                        let mut n_frames = 0usize;
                        let mut prev_busy_from: Option<std::time::Instant> = None;
                        loop {
                            let t_in = sum_timing.then(std::time::Instant::now);
                            let item = match rx_gpu.recv() {
                                Ok(item) => item,
                                Err(_) => break,
                            };
                            let t_out = std::time::Instant::now();
                            if sum_timing {
                                idle += t_out.duration_since(t_in.unwrap()).as_secs_f64();
                                if let Some(p) = prev_busy_from {
                                    busy += t_in
                                        .unwrap()
                                        .duration_since(p)
                                        .as_secs_f64();
                                }
                                prev_busy_from = Some(t_out);
                                n_frames += 1;
                            }
                            let (label, mut rf, kind) = item;
                            if execute_gpu_stage
                                && let Some(gpu) = rf.gpu.take()
                            {
                                let timing = opencat_core::env::flag("OC_FRAME_TIMING");
                                let t0 = timing.then(std::time::Instant::now);
                                if let Some(dir) = opencat_core::env::value("OC_DUMP_GPU_STREAM") {
                                    super::dump_gpu_streams(std::path::Path::new(&dir), &gpu, label);
                                }
                                if let Err(e) = super::cpu_execute_gpu_streams(
                                    &mut rf.media,
                                    &gpu,
                                    kind == FrameKind::Warmup,
                                ) {
                                    *err_slot.lock().unwrap() =
                                        Some(format!("f{label}: gpu 流段: {e:#}"));
                                    break;
                                }
                                if let Some(t0) = t0 {
                                    eprintln!(
                                        "[timing-gpu] f{} streams={:.1}ms",
                                        label,
                                        t0.elapsed().as_secs_f64() * 1e3
                                    );
                                }
                            }
                            let lane = (label as usize) % lane_txs.len();
                            if lane_txs[lane].send((label, rf, kind)).is_err() {
                                break; // 下游收场
                            }
                        }
                        if sum_timing {
                            if let Some(p) = prev_busy_from {
                                busy += p.elapsed().as_secs_f64();
                            }
                            eprintln!(
                                "[timing-gpush] frames={n_frames} busy={:.1}ms idle={:.1}ms",
                                busy * 1e3,
                                idle.max(0.0) * 1e3
                            );
                        }
                        super::release_gl_sessions();
                        // lane_txs 随闭包结束 drop：worker 端 recv 失败退出。
                    })?,
            );
        }
        for (lane, rx_frame) in rx_lanes.into_iter().enumerate() {
            let err_slot = error.clone();
            let loader = Arc::clone(&loader);
            let make = make_target.clone();
            let tx_px = px_txs[lane].clone();
            let px_recycle = if lane == 0 { px_recycle.take() } else { None };
            handles.push(
                std::thread::Builder::new()
                    .name(format!("oc-raster-{lane}"))
                    .spawn(move || {
                        let mut target = match make() {
                            Ok(t) => t,
                            Err(e) => {
                                *err_slot.lock().unwrap() = Some(format!("会话创建: {e:#}"));
                                return;
                            }
                        };
                        if let Some(rx) = px_recycle {
                            target.set_pixel_recycle(Some(rx));
                        }
                        let deferred = target.pixels_are_deferred();
                        let mut pump = FramePump::default();
                        let sum_timing = opencat_core::env::flag("OC_FRAME_TIMING");
                        let mut w_idle = 0.0f64;
                        let mut w_busy = 0.0f64;
                        let mut w_pxblocked = 0.0f64;
                        let mut w_frames = 0usize;
                        let mut prev_busy_from: Option<std::time::Instant> = None;
                        loop {
                            let t_in = sum_timing.then(std::time::Instant::now);
                            let (label, rf, kind) = match rx_frame.recv() {
                                Ok(item) => item,
                                Err(_) => break,
                            };
                            if sum_timing {
                                let t_out = std::time::Instant::now();
                                w_idle += t_out.duration_since(t_in.unwrap()).as_secs_f64();
                                if let Some(p) = prev_busy_from {
                                    w_busy += t_in.unwrap().duration_since(p).as_secs_f64();
                                }
                                prev_busy_from = Some(t_out);
                                w_frames += 1;
                            }
                            if kind == FrameKind::Warmup && !target.consumes_gpu_streams() {
                                continue;
                            }
                            let job = FrameJob {
                                render: rf,
                                loader: loader.as_ref(),
                                label,
                            };
                            match target.execute(job) {
                                Ok(px) => {
                                    let emitted = if deferred {
                                        pump.after_execute(
                                            label,
                                            kind == FrameKind::Warmup,
                                            px,
                                        )
                                    } else {
                                        px.map(|px| (label, px))
                                    };
                                    if let Some((out_label, px)) = emitted {
                                        let ts = sum_timing.then(std::time::Instant::now);
                                        let sent = tx_px.send((out_label, px));
                                        if let Some(ts) = ts {
                                            w_pxblocked +=
                                                ts.elapsed().as_secs_f64() * 1e3;
                                        }
                                        if sent.is_err() {
                                            break; // 编码端提前收场
                                        }
                                    }
                                    if kind == FrameKind::Last {
                                        if deferred && pump.pending().is_some() {
                                            if let Ok(Some(px)) = target.drain() {
                                                if let Some((out_label, px)) = pump.after_drain(px) {
                                                    let _ = tx_px.send((out_label, px));
                                                }
                                            }
                                        }
                                        break;
                                    }
                                }
                                Err(e) => {
                                    *err_slot.lock().unwrap() = Some(format!("f{label}: {e:#}"));
                                    break;
                                }
                            }
                        }
                        if sum_timing {
                            if let Some(p) = prev_busy_from {
                                w_busy += p.elapsed().as_secs_f64();
                            }
                            eprintln!(
                                "[timing-worker] lane={lane} frames={w_frames} busy={:.1}ms idle={:.1}ms pxblocked={:.1}ms",
                                w_busy * 1e3,
                                w_idle.max(0.0) * 1e3,
                                w_pxblocked
                            );
                        }
                        // 帧通道关闭（finish）而本 lane 未收过 Last：
                        // 序列末帧像素还在 pending 里，补发后退出。
                        if deferred
                            && pump.pending().is_some()
                            && let Ok(Some(px)) = target.drain()
                            && let Some((out_label, px)) = pump.after_drain(px)
                        {
                            let _ = tx_px.send((out_label, px));
                        }
                        super::release_gl_sessions();
                        // tx_px 随闭包结束 drop：script 端 send 失败、编码端
                        // recv 失败，都能感知收场。
                    })?,
            );
        }
        Ok(Self {
            tx_gpu: Some(tx_gpu),
            tx_lanes,
            rx_pxs,
            next_px: std::cell::Cell::new(first_label),
            first_label,
            end_label,
            error,
            handles,
            hints,
        })
    }

    fn lane_of(&self, label: u32) -> usize {
        (label as usize) % self.rx_pxs.len()
    }

    fn kind_of(&self, label: u32) -> FrameKind {
        if label < self.first_label {
            FrameKind::Warmup
        } else if label + self.rx_pxs.len() as u32 >= self.end_label {
            FrameKind::Last
        } else {
            FrameKind::Normal
        }
    }

    pub fn submit(&self, label: u32, render: RenderFrame) {
        if let Some((loader, pool)) = &self.hints {
            pool.hint_render_frame(&render, loader);
        }
        let kind = self.kind_of(label);
        if let Some(tx) = &self.tx_gpu {
            let _ = tx.send((label, render, kind));
        }
    }

    pub fn try_submit(&self, label: u32, render: RenderFrame) -> bool {
        if let Some((loader, pool)) = &self.hints {
            pool.hint_render_frame(&render, loader);
        }
        let kind = self.kind_of(label);
        match &self.tx_gpu {
            Some(tx) => tx.try_send((label, render, kind)).is_ok(),
            None => false,
        }
    }

    /// 取下一帧像素（执行线程死了则报槽位错误）。像素按帧序号重排：
    /// `expected % N` 选 lane，lane FIFO 头部 label 必须等于 expected，
    /// 任何乱序/丢帧在此硬报错。
    pub fn recv_px(&self) -> Result<Vec<u8>> {
        if let Some(e) = self.error.lock().unwrap().as_ref() {
            anyhow::bail!("gpu 执行线程: {e}");
        }
        let expected = self.next_px.get();
        let lane = self.lane_of(expected);
        let (label, px) = self
            .rx_pxs
            .get(lane)
            .ok_or_else(|| anyhow!("像素 lane {lane} 不存在（workers={}）", self.rx_pxs.len()))?
            .recv()
            .map_err(|_| anyhow!("gpu 执行线程提前收场（无更多像素）"))?;
        if label != expected {
            anyhow::bail!("像素乱序: 期望 f{expected}，lane {lane} 实得 f{label}");
        }
        self.next_px.set(expected + 1);
        Ok(px)
    }

    /// 显式检查执行端错误（编码回调里每帧先查再取，与收编前一致）。
    pub fn check_error(&self) -> Result<()> {
        match self.error.lock().unwrap().as_ref() {
            Some(e) => Err(anyhow!("gpu 执行线程: {e}")),
            None => Ok(()),
        }
    }

    /// 收场：drop 帧通道让执行线程 recv 失败自然退出，join 并浮出错误。
    pub fn finish(mut self) -> Result<()> {
        self.tx_gpu = None; // script 已推进完（或中途错），执行线程自然退出
        self.tx_lanes.clear();
        self.rx_pxs.clear();
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
        match self.error.lock().unwrap().take() {
            Some(e) => Err(anyhow!("gpu 执行线程: {e}")),
            None => Ok(()),
        }
    }
}
