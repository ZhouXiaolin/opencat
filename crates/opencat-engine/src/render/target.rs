//! RenderTarget / StreamRunner —— 执行端骨架（M4-⑦ A′，ADR 0001：只住 engine）。
//!
//! 红线（评审拍板）：
//! - [`RenderTarget::execute`] 吃一帧纯数据 [`FrameJob`]，**不收帧号**——
//!   帧序由调用方（script 侧 frame=f(t)）与 [`StreamRunner`] 的通道 FIFO
//!   承载；重叠流水线（render(N+1) 与 execute(N) 分线程重叠）的命脉就是
//!   执行端对「这是第几帧」零依赖。`FrameJob::label` 只是日志/dump 标签。
//! - 后端实现不碰 [`OutputFormat`](super::OutputFormat)/flume——运输带
//!   细节全部住 [`StreamRunner`]。
//! - `OC_GPU_PIPELINE` 只选择 GPU 或 CPU。真 GPU 的 backend 固定为 Vulkan；
//!   SwiftShader 只服务 ANGLE/wgpu 的 GL/WEBGPU 流，Skia 2D 走 CPU 光栅。
//!
//! 原生 EGL/Metal/WGL 不再是离线 engine 的生产渲染 backend。

use std::sync::{Arc, Mutex};

use anyhow::{Result, anyhow};

use super::executor::EngineDrawExecutor;
#[cfg(any(target_os = "windows", target_os = "linux"))]
use super::VkRenderSession;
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
}

/// VK 生产路的 [`RenderTarget`] 适配：会话 + 执行线程专属协作者
/// 全部在此自建（GL/Skia 上下文非 Send，产物不跨线程）。
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub struct VkRenderTarget {
    session: VkRenderSession,
    executor: EngineDrawExecutor,
    generated_cache: GeneratedImageCache,
    media_ctx: MediaContext,
    px_recycle: Option<std::sync::mpsc::Receiver<Vec<u8>>>,
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
impl VkRenderTarget {
    /// 建会话与线程专属协作者。`width`/`height` 用编排层算好的对齐尺寸
    /// （x264 偶数要求，收编前 = `aligned_info`）；`fps` 进 `MediaContext`
    /// （实时解码窗口用）。
    pub fn new(
        width: u32,
        height: u32,
        fps: u32,
        prefetch: Option<std::sync::Arc<crate::media::prefetch::VideoPrefetchPool>>,
    ) -> Result<Self> {
        let mut media_ctx = MediaContext::new();
        media_ctx.set_composition_fps(fps);
        if let Some(pool) = prefetch {
            media_ctx.attach_prefetch_pool(pool);
        }
        Ok(Self {
            session: VkRenderSession::new(width, height)?,
            executor: EngineDrawExecutor::new(),
            generated_cache: generated_image_cache_from_env(),
            media_ctx,
            px_recycle: None,
        })
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
impl RenderTarget for VkRenderTarget {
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

    fn drain(&mut self) -> Result<Option<Vec<u8>>> {
        let px = self.session.drain_render()?;
        Ok(if px.is_empty() { None } else { Some(px) })
    }
}

/// CPU 软光栅目标（三平台通用）：Skia raster surface 直接画，无 GPU 流
/// 执行器（GPU 命令流走 CPU 回读路径 `cpu_execute_gpu_streams`）。
pub struct CpuRenderTarget {
    executor: EngineDrawExecutor,
    generated_cache: GeneratedImageCache,
    media_ctx: MediaContext,
    surface_w: u32,
    surface_h: u32,
    pending: Option<Vec<u8>>,
}

impl CpuRenderTarget {
    pub fn new(
        width: u32,
        height: u32,
        fps: u32,
        prefetch: Option<std::sync::Arc<crate::media::prefetch::VideoPrefetchPool>>,
    ) -> Result<Self> {
        let mut media_ctx = MediaContext::new();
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
            pending: None,
        })
    }
}

impl RenderTarget for CpuRenderTarget {
    fn execute(&mut self, job: FrameJob<'_>) -> Result<Option<Vec<u8>>> {
        let timing = std::env::var_os("OC_FRAME_TIMING").is_some();
        let t0 = timing.then(std::time::Instant::now);
        let mut frame = job.render.draw;
        let mut media_plan = job.render.media;
        if let Some(gpu) = &job.render.gpu {
            if let Some(dir) = std::env::var_os("OC_DUMP_GPU_STREAM") {
                super::dump_gpu_streams(std::path::Path::new(&dir), gpu, job.label);
            }
            super::cpu_execute_gpu_streams(&mut media_plan, gpu)?;
        }
        let t_gpu = t0.map(|t| t.elapsed());

        let mut surface = skia_safe::surfaces::raster_n32_premul((
            self.surface_w as i32,
            self.surface_h as i32,
        ))
        .ok_or_else(|| anyhow!("failed to create skia raster surface"))?;

        // SAFETY: skia_safe::Canvas wraps a C++ ref-counted object with interior mutability.
        // All draw methods take &self at the Rust level while mutating internal C++ state.
        // The surface owns the canvas and no other references exist at this point.
        #[allow(invalid_reference_casting)]
        let canvas: &mut skia_safe::Canvas =
            unsafe { &mut *(surface.canvas() as *const skia_safe::Canvas as *mut skia_safe::Canvas) };

        super::frame::execute_render_frame(
            &mut frame,
            &media_plan,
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
        let mut rgba = vec![0u8; (self.surface_w as usize) * (self.surface_h as usize) * 4];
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
            // script 分段由编排层打（[timing-script]）；本行只覆盖执行段。
            eprintln!(
                "[timing-cpu] f{} gpu-stream={:.1}ms draw={:.1}ms readback={:.1}ms total={:.1}ms",
                job.label,
                (t_gpu.unwrap_or_default()).as_secs_f64() * 1e3,
                (t_draw.unwrap_or_default() - t_gpu.unwrap_or_default()).as_secs_f64() * 1e3,
                (t_end - t_draw.unwrap_or_default()).as_secs_f64() * 1e3,
                t_end.as_secs_f64() * 1e3,
            );
        }
        Ok(self.pending.replace(rgba))
    }

    fn drain(&mut self) -> Result<Option<Vec<u8>>> {
        Ok(self.pending.take())
    }
}

/// 按 GPU 开关建执行端。真 GPU 走 Vulkan 合成器（Skia 与 ANGLE/wgpu 共享设备）；
/// `OC_ANGLE_SWIFTSHADER`（无 GPU 的软渲染腿）只把 ANGLE/wgpu 留在 SwiftShader，
/// Skia 2D 换 Skia 自有 CPU 光栅——SwiftShader 把同样的 2D 流光栅在 Vulkan 上会
/// 慢一倍以上（inspector 66k 点阵实测 241ms vs 106ms），且像素更远离 swgl 参考。
pub fn make_render_target(
    width: u32,
    height: u32,
    fps: u32,
    prefetch: Option<std::sync::Arc<crate::media::prefetch::VideoPrefetchPool>>,
) -> Result<Box<dyn RenderTarget>> {
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    let target: Box<dyn RenderTarget> = if crate::gpu::requested()
        && !crate::gpu::angle::swiftshader_requested()
    {
        Box::new(VkRenderTarget::new(width, height, fps, prefetch)?)
    } else {
        Box::new(CpuRenderTarget::new(width, height, fps, prefetch)?)
    };
    #[cfg(target_os = "macos")]
    let target: Box<dyn RenderTarget> =
        Box::new(CpuRenderTarget::new(width, height, fps, prefetch)?);
    Ok(target)
}

pub fn feed_depth(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|v| (1..=64).contains(v))
        .unwrap_or(default)
}

/// 三级重叠流水线的执行端运输带（原 GPU 分支手写编排的收编）：
///
/// `script 线程产 RenderFrame → (flume, 背压 6) → 执行线程
/// execute(FrameJob) → (flume, 背压 6) → 像素`。
///
/// 帧序 = 双通道 FIFO，各阶段内部严格串行——frame=f(t) 确定性不变。
/// 会话在线程闭包内经 `make_target` 自建（GL/Skia 上下文非 Send）；
/// 错误经槽位传递，`recv_px`/`finish` 处显式浮出。
pub struct StreamRunner {
    tx_frame: Option<flume::Sender<(u32, RenderFrame, FrameKind)>>,
    rx_px: flume::Receiver<Vec<u8>>,
    error: Arc<Mutex<Option<String>>>,
    handle: Option<std::thread::JoinHandle<()>>,
    hints: Option<(
        Arc<EngineLoader>,
        Arc<crate::media::prefetch::VideoPrefetchPool>,
    )>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FrameKind {
    Warmup,
    Normal,
    Last,
}

impl StreamRunner {
    /// 启动执行线程。`make_target` 在线程内调用（产物留在该线程直到
    /// `finish`）；背压与通道拓扑固定——编码回调每推进一帧 script、
    /// 取一帧像素的节奏由编排层保持（submit 先于 recv_px）。
    pub fn spawn<T, F>(
        make_target: F,
        loader: Arc<EngineLoader>,
        px_recycle: Option<std::sync::mpsc::Receiver<Vec<u8>>>,
        prefetch: Option<Arc<crate::media::prefetch::VideoPrefetchPool>>,
    ) -> Result<Self>
    where
        T: RenderTarget + 'static,
        F: FnOnce() -> Result<T> + Send + 'static,
    {
        let hints = prefetch.map(|pool| (Arc::clone(&loader), pool));
        let (tx_frame, rx_frame) = flume::bounded::<(u32, RenderFrame, FrameKind)>(feed_depth(
            "OC_FEED_FRAME_Q",
            6,
        ));
        let (tx_px, rx_px) = flume::bounded::<Vec<u8>>(feed_depth("OC_FEED_PX_Q", 6));
        let error: Arc<Mutex<Option<String>>> = Arc::default();
        let err_slot = error.clone();
        let handle = std::thread::Builder::new()
            .name("oc-gpu-exec".into())
            .spawn(move || {
                let mut target = match make_target() {
                    Ok(t) => t,
                    Err(e) => {
                        *err_slot.lock().unwrap() = Some(format!("会话创建: {e:#}"));
                        return;
                    }
                };
                if let Some(rx) = px_recycle {
                    target.set_pixel_recycle(Some(rx));
                }
                let mut prev_discard = true;
                while let Ok((label, rf, kind)) = rx_frame.recv() {
                    let job = FrameJob {
                        render: rf,
                        loader: loader.as_ref(),
                        label,
                    };
                    match target.execute(job) {
                        Ok(px) => {
                            if !prev_discard {
                                if let Some(px) = px {
                                    if tx_px.send(px).is_err() {
                                        break; // 编码端提前收场
                                    }
                                }
                            }
                            prev_discard = kind == FrameKind::Warmup;
                            if kind == FrameKind::Last {
                                if !prev_discard {
                                    if let Ok(Some(px)) = target.drain() {
                                        let _ = tx_px.send(px);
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
                // tx_px 随闭包结束 drop：script 端 send 失败、编码端
                // recv 失败，都能感知收场。
            })?;
        Ok(Self {
            tx_frame: Some(tx_frame),
            rx_px,
            error,
            handle: Some(handle),
            hints,
        })
    }

    pub fn submit(&self, label: u32, render: RenderFrame, kind: FrameKind) {
        if let Some((loader, pool)) = &self.hints {
            pool.hint_render_frame(&render, loader);
        }
        if let Some(tx) = &self.tx_frame {
            let _ = tx.send((label, render, kind));
        }
    }

    pub fn try_submit(&self, label: u32, render: RenderFrame, kind: FrameKind) -> bool {
        if let Some((loader, pool)) = &self.hints {
            pool.hint_render_frame(&render, loader);
        }
        match &self.tx_frame {
            Some(tx) => tx.try_send((label, render, kind)).is_ok(),
            None => false,
        }
    }

    pub fn queue_len(&self) -> usize {
        self.tx_frame.as_ref().map(|tx| tx.len()).unwrap_or(0)
    }

    /// 取下一帧像素（执行线程死了则报槽位错误）。
    pub fn recv_px(&self) -> Result<Vec<u8>> {
        if let Some(e) = self.error.lock().unwrap().as_ref() {
            anyhow::bail!("gpu 执行线程: {e}");
        }
        self.rx_px
            .recv()
            .map_err(|_| anyhow!("gpu 执行线程提前收场（无更多像素）"))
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
        self.tx_frame = None; // script 已推进完（或中途错），执行线程自然退出
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        match self.error.lock().unwrap().take() {
            Some(e) => Err(anyhow!("gpu 执行线程: {e}")),
            None => Ok(()),
        }
    }
}
