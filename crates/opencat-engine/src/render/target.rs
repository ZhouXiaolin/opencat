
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

pub struct FrameJob<'a> {
    pub render: RenderFrame,
    pub loader: &'a EngineLoader,
    pub label: u32,
}

pub trait RenderTarget {
    fn execute(&mut self, job: FrameJob<'_>) -> Result<Option<Vec<u8>>>;
    fn drain(&mut self) -> Result<Option<Vec<u8>>> {
        Ok(None)
    }
    fn set_pixel_recycle(&mut self, rx: Option<std::sync::mpsc::Receiver<Vec<u8>>>) {
        let _ = rx;
    }
    fn consumes_gpu_streams(&self) -> bool {
        false
    }
    fn pixels_are_deferred(&self) -> bool {
        true
    }
}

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

pub struct GpuRenderTarget {
    session: GpuRenderSession,
    executor: EngineDrawExecutor,
    generated_cache: GeneratedImageCache,
    media_ctx: MediaContext,
    px_recycle: Option<std::sync::mpsc::Receiver<Vec<u8>>>,
}

impl GpuRenderTarget {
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

pub struct StreamRunner {
    tx_gpu: Option<flume::Sender<(u32, RenderFrame, FrameKind)>>,
    tx_lanes: Vec<flume::Sender<(u32, RenderFrame, FrameKind)>>,
    rx_pxs: Vec<flume::Receiver<(u32, Vec<u8>)>>,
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
    #[allow(clippy::too_many_arguments)]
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
                                        if deferred
                                            && pump.pending().is_some()
                                            && let Ok(Some(px)) = target.drain()
                                            && let Some((out_label, px)) = pump.after_drain(px)
                                        {
                                            let _ = tx_px.send((out_label, px));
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
                        if deferred
                            && pump.pending().is_some()
                            && let Ok(Some(px)) = target.drain()
                            && let Some((out_label, px)) = pump.after_drain(px)
                        {
                            let _ = tx_px.send((out_label, px));
                        }
                        super::release_gl_sessions();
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

    pub fn check_error(&self) -> Result<()> {
        match self.error.lock().unwrap().as_ref() {
            Some(e) => Err(anyhow!("gpu 执行线程: {e}")),
            None => Ok(()),
        }
    }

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
