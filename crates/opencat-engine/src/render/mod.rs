use std::path::Path;

use anyhow::{Result, anyhow};

#[cfg(any(target_os = "windows", target_os = "linux"))]
mod async_rb;
pub mod charter;
pub mod executor;
pub mod frame;
pub mod target;

use target::{FrameJob, FramePump, RenderTarget, StreamRunner, make_render_target};

pub use crate::media::Mp4Config;

use crate::media::{MediaContext, encode_rgba_frames};
use opencat_core::frame_ctx::duration_secs_to_frames;
use opencat_core::ir::GeneratedImageId;
use skia_safe::Image;

use opencat_core::cache::lru::BoundedLruCache;

pub type GeneratedImageCache = BoundedLruCache<GeneratedImageId, Image>;

pub fn generated_image_cache_from_env() -> GeneratedImageCache {
    let budget = std::env::var("OC_GENERATED_IMAGE_CACHE_BYTES")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|v| *v > 0)
        .map(|bytes| (bytes / (1920 * 1080 * 4)).max(4))
        .unwrap_or(4);
    GeneratedImageCache::new(budget)
}

pub enum OutputFormat {
    Mp4(Mp4Config),
    Mp4Segment(Mp4Config, std::ops::Range<u32>),
    Png(Option<Vec<u32>>),
}

pub struct EncodingConfig {
    pub format: OutputFormat,
}

thread_local! {
    static CPU_GL: std::cell::RefCell<
        Option<(
            Option<crate::gpu::session::GlSession>,
            Option<crate::gpu::stream_executor::GpuStreamExecutor>,
            crate::gpu::wgpu_executor::WgpuStreamExecutor,
        )>,
    > = const { std::cell::RefCell::new(None) };
}

pub fn release_gl_sessions() {
    let _ = CPU_GL.try_with(|cell| cell.borrow_mut().take());
    crate::script::bridge::release_reflector_session();
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn cpu_execute_gpu_streams(
    media_plan: &mut opencat_core::ir::media_plan::FrameMediaPlan,
    section: &opencat_core::ir::GpuSection,
    discard: bool,
) -> Result<()> {
    CPU_GL.with(|cell| -> Result<()> {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            *slot = Some((
                None,
                None,
                crate::gpu::wgpu_executor::WgpuStreamExecutor::new(),
            ));
        }
        let (session, executor, wgpu_executor) = slot.as_mut().unwrap();
        let needs_gl = section
            .streams
            .iter()
            .any(|s| s.backend == opencat_core::ir::GpuBackend::WebGL2);
        if needs_gl && session.is_none() {
            *session = Some(crate::gpu::session::GlSession::offscreen()?);
            *executor = Some(crate::gpu::stream_executor::GpuStreamExecutor::new());
        }
        if let Some(session) = session.as_ref() {
            session.make_current()?;
        }
        execute_streams_by_backend(
            session.as_ref().map(|session| session.gl()),
            executor.as_mut(),
            wgpu_executor,
            section,
            media_plan,
            None,
            discard,
        )?;
        Ok(())
    })
}

#[cfg(target_os = "macos")]
pub(crate) fn cpu_execute_gpu_streams(
    media_plan: &mut opencat_core::ir::media_plan::FrameMediaPlan,
    section: &opencat_core::ir::GpuSection,
    discard: bool,
) -> Result<()> {
    cpu_execute_gpu_streams_inner(media_plan, section, None, discard)
}

#[cfg(target_os = "macos")]
fn cpu_execute_gpu_streams_inner(
    media_plan: &mut opencat_core::ir::media_plan::FrameMediaPlan,
    section: &opencat_core::ir::GpuSection,
    metal: Option<&mut crate::gpu::metal::MetalStreamSink>,
    discard: bool,
) -> Result<()> {
    CPU_GL.with(|cell| -> Result<()> {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            *slot = Some((
                None,
                None,
                crate::gpu::wgpu_executor::WgpuStreamExecutor::new(),
            ));
        }
        let (session, executor, wgpu_executor) = slot.as_mut().unwrap();
        let needs_gl = section
            .streams
            .iter()
            .any(|s| s.backend == opencat_core::ir::GpuBackend::WebGL2);
        if needs_gl && session.is_none() {
            *session = Some(crate::gpu::session::GlSession::offscreen()?);
            *executor = Some(crate::gpu::stream_executor::GpuStreamExecutor::new());
        }
        if let Some(session) = session.as_ref() {
            session.make_current()?;
        }
        let metal_armed = metal.is_some();
        let metal_ptr = metal.map(|s| s as *mut _);
        wgpu_executor.set_metal_sink(metal_ptr);
        if let Some(executor) = executor.as_mut() {
            executor.set_metal_sink(metal_ptr);
        }
        let outcome = execute_streams_by_backend(
            session.as_ref().map(|session| session.gl()),
            executor.as_mut(),
            wgpu_executor,
            section,
            media_plan,
            None,
            discard,
        );
        wgpu_executor.set_metal_sink(None);
        if let Some(executor) = executor.as_mut() {
            executor.set_metal_sink(None);
        }
        outcome?;
        if metal_armed {
            if let Some(session) = session.as_ref() {
                use glow::HasContext as _;
                unsafe { session.gl().finish(); }
            }
        }
        Ok(())
    })
}

fn execute_streams_by_backend(
    gl: Option<std::sync::Arc<glow::Context>>,
    gpu_executor: Option<&mut crate::gpu::stream_executor::GpuStreamExecutor>,
    wgpu_executor: &mut crate::gpu::wgpu_executor::WgpuStreamExecutor,
    gpu: &opencat_core::ir::GpuSection,
    plan: &mut opencat_core::ir::media_plan::FrameMediaPlan,
    textures: Option<&crate::gpu::TextureRegistry>,
    discard: bool,
) -> Result<Vec<crate::gpu::stream_executor::StreamOutput>> {
    let timing = opencat_core::env::flag("OC_FRAME_TIMING");
    let mut wgpu_ms = 0.0f64;
    let has_webgpu = gpu
        .streams
        .iter()
        .any(|s| s.backend == opencat_core::ir::GpuBackend::WebGPU);
    if has_webgpu {
        let webgpu_streams: Vec<&opencat_core::ir::gpu_stream::GpuStream> = gpu
            .streams
            .iter()
            .filter(|s| s.backend == opencat_core::ir::GpuBackend::WebGPU)
            .collect();
        let tw = timing.then(std::time::Instant::now);
        wgpu_executor.execute(&webgpu_streams, plan)?;
        if let Some(tw) = tw {
            wgpu_ms = tw.elapsed().as_secs_f64() * 1e3;
        }
    }
    let filtered;
    let gl_section: &opencat_core::ir::gpu_stream::GpuSection = if has_webgpu {
        filtered = opencat_core::ir::gpu_stream::GpuSection {
            streams: gpu
                .streams
                .iter()
                .filter(|s| s.backend == opencat_core::ir::GpuBackend::WebGL2)
                .cloned()
                .collect(),
        };
        &filtered
    } else {
        gpu
    };
    if gl_section.streams.is_empty() {
        return Ok(Vec::new());
    }
    let gl = gl.ok_or_else(|| anyhow!("WebGL2 stream requires a GL session"))?;
    let gpu_executor = gpu_executor
        .ok_or_else(|| anyhow!("WebGL2 stream requires a GL executor"))?;
    let tg = timing.then(std::time::Instant::now);
    let outputs = gpu_executor.execute(&gl, gl_section, plan, textures, discard)?;
    if let Some(tg) = tg {
        let gl_ms = tg.elapsed().as_secs_f64() * 1e3;
        if let Some(rep) = gpu_executor.take_gpu_report(gl_ms, wgpu_ms, gpu.streams.len()) {
            eprintln!("{rep}");
        }
    }
    Ok(outputs)
}

pub(crate) fn dump_gpu_streams(dir: &std::path::Path, gpu: &opencat_core::ir::GpuSection, label: u32) {
    if label >= 2 && !opencat_core::env::flag("OC_DUMP_GPU_STREAM_ALL") {
        return;
    }
    let _ = std::fs::create_dir_all(dir);
    for (si, stream) in gpu.streams.iter().enumerate() {
        let mut buf: Vec<u8> = Vec::new();
        fn w(buf: &mut Vec<u8>, chunk: &[u8]) {
            buf.extend_from_slice(&(chunk.len() as u32).to_le_bytes());
            buf.extend_from_slice(chunk);
        }
        buf.extend_from_slice(&stream.image_id.0.to_le_bytes());
        w(&mut buf, stream.target_id.as_bytes());
        buf.extend_from_slice(&stream.width.to_le_bytes());
        buf.extend_from_slice(&stream.height.to_le_bytes());
        w(&mut buf, &stream.ops.ops);
        w(&mut buf, &stream.ops.bytes);
        buf.extend_from_slice(&(stream.ops.byte_ranges.len() as u32).to_le_bytes());
        for r in &stream.ops.byte_ranges {
            buf.extend_from_slice(&r.start.to_le_bytes());
            buf.extend_from_slice(&r.len.to_le_bytes());
        }
        let _ = std::fs::write(dir.join(format!("gpu-frame{label}-s{si}.bin")), &buf);
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub struct VkRenderSession {
    compositor: crate::gpu::compositor::GpuCompositor,
    rb_async: Option<async_rb::AsyncReadback>,
    retired_outputs: Vec<crate::gpu::stream_executor::StreamOutput>,
    gl_session: crate::gpu::session::GlSession,
    gpu_executor: crate::gpu::stream_executor::GpuStreamExecutor,
    wgpu_executor: crate::gpu::wgpu_executor::WgpuStreamExecutor,
    textures: crate::gpu::TextureRegistry,
    stream_outputs: Vec<crate::gpu::stream_executor::StreamOutput>,
    queue_family: u32,
    zero_copy: bool,
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
impl VkRenderSession {
    pub fn new(width: u32, height: u32) -> Result<Self> {
        let gl_session = crate::gpu::session::GlSession::offscreen()?;
        let handles = gl_session.angle_context().vulkan_handles();
        let rb_handles = handles.as_ref().map(|h| {
            (
                h.instance as u64,
                h.physical_device as u64,
                h.device as u64,
                h.queue as u64,
                h.queue_family_index,
            )
        });
        let (session, queue_family, zero_copy) = if let Some(handles) = handles {
            let queue_family = handles.queue_family_index;
            let session = crate::gpu::vk::VkSession::from_angle(&handles)?;
            (session, queue_family, true)
        } else {
            tracing::warn!("ANGLE 未交出 Vulkan 句柄；WebGL 保留 ANGLE 执行，输出改走 CPU 回读");
            let session = crate::gpu::vk::VkSession::new()?;
            let queue_family = session.queue_index() as u32;
            (session, queue_family, false)
        };
        let compositor = crate::gpu::compositor::GpuCompositor::new(session, width, height)?;
        let rb_async = match rb_handles {
            Some((instance, physical, device, queue, family))
                if cfg!(target_os = "linux") && zero_copy && async_rb::requested() =>
            {
                match async_rb::AsyncReadback::new(
                    instance, physical, device, queue, family, width, height,
                ) {
                    Ok(rb) => Some(rb),
                    Err(e) => {
                        tracing::warn!("异步回读初始化失败: {e:#}");
                        None
                    }
                }
            }
            _ => None,
        };
        Ok(Self {
            compositor,
            rb_async,
            retired_outputs: Vec::new(),
            gl_session,
            gpu_executor: crate::gpu::stream_executor::GpuStreamExecutor::new(),
            wgpu_executor: crate::gpu::wgpu_executor::WgpuStreamExecutor::new(),
            textures: crate::gpu::TextureRegistry::new(),
            stream_outputs: Vec::new(),
            queue_family,
            zero_copy,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn execute_render(
        &mut self,
        render: opencat_core::ir::RenderFrame,
        executor: &mut crate::render::executor::EngineDrawExecutor,
        generated_cache: &mut BoundedLruCache<GeneratedImageId, Image>,
        media_ctx: &mut MediaContext,
        loader: &crate::resource::loader::EngineLoader,
        label: u32,
        px_recycle: Option<&std::sync::mpsc::Receiver<Vec<u8>>>,
    ) -> Result<Option<Vec<u8>>> {
        let timing = opencat_core::env::flag("OC_FRAME_TIMING");
        let t0 = timing.then(std::time::Instant::now);
        let prev_px = self.take_prev_pixels(px_recycle)?;
        self.gl_session.make_current()?;
        let t_prev = t0.map(|t| t.elapsed());
        let t_script: Option<std::time::Duration> = None;
        let mut frame = render.draw;
        let mut media_plan = render.media;
        if let Some(gpu) = render.gpu.as_ref() {
            if let Some(dir) = opencat_core::env::value("OC_DUMP_GPU_STREAM") {
                dump_gpu_streams(std::path::Path::new(&dir), gpu, label);
            }
            if opencat_core::env::flag("OC_TRACE_STREAMS") {
                eprintln!("[streams] f{label} n={}", gpu.streams.len());
                for s in &gpu.streams {
                    eprintln!(
                        "[streams]   {:?} {}x{} backend={:?}",
                        s.target_id, s.width, s.height, s.backend
                    );
                }
            }
        }
        self.gl_session.make_current()?;
        if let Some(gpu) = &render.gpu {
            self.stream_outputs = execute_streams_by_backend(
                Some(self.gl_session.gl()),
                Some(&mut self.gpu_executor),
                &mut self.wgpu_executor,
                gpu,
                &mut media_plan,
                self.zero_copy.then_some(&self.textures),
                false,
            )?;
            if self.zero_copy
                && gpu
                    .streams
                    .iter()
                    .any(|s| s.backend == opencat_core::ir::GpuBackend::WebGL2)
            {
                use glow::HasContext as _;
                unsafe {
                    self.gl_session.gl().finish();
                }
            }
        }
        let t_streams = t0.map(|t| t.elapsed());
        let gpu_handles: Vec<crate::gpu::TextureId> = media_plan
            .generated_images
            .iter()
            .filter_map(|g| g.gpu.map(|h| crate::gpu::TextureId::from_raw(h.token)))
            .collect();

        {
            let (canvas, skia) = self.compositor.split();
            executor.gpu_ctx = Some(skia as *mut _);
            canvas.clear(skia_safe::Color::TRANSPARENT);
            let mut resolver = VkResolver {
                skia,
                textures: &self.textures,
                queue_family: self.queue_family,
            };
            let draw_result = crate::render::frame::execute_render_frame_with_gpu(
                &mut frame,
                &media_plan,
                loader,
                crate::render::frame::FrameExec {
                    executor,
                    media_ctx,
                    generated_cache,
                },
                Some(&mut resolver),
                canvas,
            )
            .map_err(|e| anyhow!("{e}"));
            executor.gpu_ctx = None;
            draw_result?;
        }
        let t_draw = t0.map(|t| t.elapsed());
        self.compositor.submit_frame()?;

        let outputs = std::mem::take(&mut self.stream_outputs);
        if self.rb_async.is_some() {
            self.retired_outputs = outputs;
        } else {
            self.gpu_executor.recycle(outputs);
        }
        if let Some(rb) = self.rb_async.as_mut() {
            if !rb.failed()
                && let Some(surface) = self.compositor.pending_surface()
                && let Err(e) = rb.begin(surface)
            {
                tracing::warn!("异步回读停用: {e:#}");
                rb.disable();
            }
        }
        for id in gpu_handles {
            self.textures.release(id);
        }
        if let Some(t0) = t0 {
            let t_end = t0.elapsed();
            eprintln!(
                "[timing-vk] f{label} script={:.1}ms gl-stream={:.1}ms draw={:.1}ms readback={:.1}ms prev-rb={:.1}ms total={:.1}ms",
                t_script.unwrap_or_default().as_secs_f64() * 1e3,
                (t_streams.unwrap_or_default() - t_prev.unwrap_or_default()).as_secs_f64() * 1e3,
                (t_draw.unwrap_or_default() - t_streams.unwrap_or_default()).as_secs_f64() * 1e3,
                (t_end - t_draw.unwrap_or_default()).as_secs_f64() * 1e3,
                t_prev.unwrap_or_default().as_secs_f64() * 1e3,
                t_end.as_secs_f64() * 1e3,
            );
        }
        Ok(if prev_px.is_empty() { None } else { Some(prev_px) })
    }

    fn take_prev_pixels(
        &mut self,
        px_recycle: Option<&std::sync::mpsc::Receiver<Vec<u8>>>,
    ) -> Result<Vec<u8>> {
        let mut synced = false;
        let mut px = Vec::new();
        if self.rb_async.is_some() {
            if let Some(rb) = self.rb_async.as_mut() {
                if !rb.failed() {
                    match rb.take(px_recycle) {
                        Ok(v) => {
                            px = v;
                            synced = true;
                        }
                        Err(e) => {
                            tracing::warn!("异步回读停用: {e:#}");
                            rb.disable();
                        }
                    }
                }
            }
            if !synced {
                px = self.compositor.take_prev_pixels(px_recycle)?;
            }
            let retired = std::mem::take(&mut self.retired_outputs);
            self.gpu_executor.recycle(retired);
        } else {
            px = self.compositor.take_prev_pixels(px_recycle)?;
        }
        Ok(px)
    }

    pub fn drain_render(&mut self) -> Result<Vec<u8>> {
        if let Some(rb) = self.rb_async.as_mut() {
            if !rb.failed() {
                match rb.take(None) {
                    Ok(px) if !px.is_empty() => return Ok(px),
                    Ok(_) => {}
                    Err(e) => {
                        tracing::warn!("异步回读停用: {e:#}");
                        rb.disable();
                    }
                }
            }
        }
        self.compositor.drain()
    }
}

#[cfg(target_os = "macos")]
pub struct MetalRenderSession {
    metal_out: crate::gpu::metal::MetalStreamSink,
    compositor: crate::gpu::compositor::GpuCompositor,
}

#[cfg(target_os = "macos")]
impl MetalRenderSession {
    pub fn new(width: u32, height: u32) -> Result<Self> {
        let session = crate::gpu::metal::MetalSession::new()?;
        let device_ptr = session.device_ptr();
        let compositor = crate::gpu::compositor::GpuCompositor::new(session, width, height)?;
        let metal_out = crate::gpu::metal::MetalStreamSink::new(device_ptr);
        Ok(Self {
            metal_out,
            compositor,
        })
    }

    pub fn execute_render(
        &mut self,
        render: opencat_core::ir::RenderFrame,
        executor: &mut crate::render::executor::EngineDrawExecutor,
        generated_cache: &mut BoundedLruCache<GeneratedImageId, Image>,
        media_ctx: &mut MediaContext,
        loader: &crate::resource::loader::EngineLoader,
        label: u32,
        px_recycle: Option<&std::sync::mpsc::Receiver<Vec<u8>>>,
    ) -> Result<Option<Vec<u8>>> {
        let prev_px = self.compositor.take_prev_pixels(px_recycle)?;
        self.metal_out.release();
        let mut frame = render.draw;
        let mut media_plan = render.media;
        let (canvas, skia) = self.compositor.split();
        self.metal_out.arm(skia as *mut _);
        if let Some(gpu) = render.gpu.as_ref() {
            if let Some(dir) = opencat_core::env::value("OC_DUMP_GPU_STREAM") {
                dump_gpu_streams(std::path::Path::new(&dir), gpu, label);
            }
            cpu_execute_gpu_streams_inner(&mut media_plan, gpu, Some(&mut self.metal_out), false)?;
        }
        {
            executor.gpu_ctx = Some(skia as *mut _);
            canvas.clear(skia_safe::Color::TRANSPARENT);
            let draw_result = crate::render::frame::execute_render_frame_with_gpu(
                &mut frame,
                &media_plan,
                loader,
                crate::render::frame::FrameExec {
                    executor,
                    media_ctx,
                    generated_cache,
                },
                Some(&mut self.metal_out),
                canvas,
            )
            .map_err(|e| anyhow!("{e}"));
            executor.gpu_ctx = None;
            draw_result?;
        }
        self.compositor.submit_frame()?;
        Ok(if prev_px.is_empty() { None } else { Some(prev_px) })
    }

    pub fn drain_render(&mut self) -> Result<Vec<u8>> {
        let px = self.compositor.drain()?;
        self.metal_out.release();
        Ok(px)
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
struct VkResolver<'a> {
    skia: &'a mut skia_safe::gpu::DirectContext,
    textures: &'a crate::gpu::TextureRegistry,
    queue_family: u32,
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
impl crate::render::frame::GpuImageResolver for VkResolver<'_> {
    fn import(
        &mut self,
        id: crate::gpu::TextureId,
        width: u32,
        height: u32,
    ) -> anyhow::Result<Image> {
        let native = self
            .textures
            .resolve(id)
            .ok_or_else(|| anyhow!("纹理凭据 {id:?} 不在共享表里（已被归还？）"))?;
        crate::gpu::vk::import_stream_texture(self.skia, native, width, height, self.queue_family)
    }
}

pub fn render_from_source(
    source: &str,
    output_path: impl AsRef<Path>,
    config: &EncodingConfig,
) -> Result<()> {
    render_from_source_with_base(source, None, output_path, config)
}

pub fn render_from_source_with_base(
    input: &str,
    base_dir: Option<&Path>,
    output_path: impl AsRef<Path>,
    config: &EncodingConfig,
) -> Result<()> {
    let output_path = output_path.as_ref();
    let timing = opencat_core::env::flag("OC_FRAME_TIMING");
    let t_all = timing.then(std::time::Instant::now);
    let mut pipeline = crate::pipeline::open_engine_pipeline(input, base_dir)?;
    let info = pipeline.info().clone();
    let frame_count = duration_secs_to_frames(info.duration, info.fps);
    if let Some(t) = t_all {
        eprintln!("[timing-wall] phase=open t={:.0}ms", t.elapsed().as_secs_f64() * 1e3);
    }
    let prefetch_pool = crate::media::prefetch::VideoPrefetchPool::from_env();

    let audio_track = match &config.format {
        OutputFormat::Mp4(_) => {
            let ta = timing.then(std::time::Instant::now);
            let track = crate::media::audio::build_audio_track_from_pipeline(&pipeline)?;
            if let Some(ta) = ta {
                eprintln!(
                    "[timing-wall] phase=audio t={:.0}ms build={:.0}ms",
                    t_all.map(|t| t.elapsed()).unwrap_or_default().as_secs_f64() * 1e3,
                    ta.elapsed().as_secs_f64() * 1e3
                );
            }
            track
        }
        _ => None,
    };

    match &config.format {
        OutputFormat::Png(frames) => {
            let mut target = make_render_target(info.width, info.height, info.fps, prefetch_pool.clone())?;
            let all: Vec<u32>;
            let frames = match frames {
                Some(list) => list.as_slice(),
                None => {
                    all = (0..frame_count).collect();
                    &all
                }
            };
            let mut pump = FramePump::default();
            for &i in frames.iter().filter(|&&i| i < frame_count) {
                let timing = opencat_core::env::flag("OC_FRAME_TIMING");
                let ts = timing.then(std::time::Instant::now);
                let mut render = pipeline.render_frame(i)?;
                if let Some(t) = ts {
                    eprintln!(
                        "[timing-script] f{i} script={:.1}ms",
                        t.elapsed().as_secs_f64() * 1e3
                    );
                }
                if !target.consumes_gpu_streams()
                    && let Some(gpu) = render.gpu.as_ref()
                {
                    if let Some(dir) = opencat_core::env::value("OC_DUMP_GPU_STREAM") {
                        dump_gpu_streams(std::path::Path::new(&dir), gpu, i);
                    }
                    cpu_execute_gpu_streams(&mut render.media, gpu, false)?;
                }
                let rgba = target.execute(FrameJob {
                    render,
                    loader: pipeline.loader(),
                    label: i,
                })?;
                let emitted = if target.pixels_are_deferred() {
                    pump.after_execute(i, false, rgba)
                } else {
                    rgba.map(|px| (i, px))
                };
                if let Some((l, px)) = emitted {
                    let img = image::RgbaImage::from_raw(info.width, info.height, px)
                        .ok_or_else(|| anyhow!("failed to build PNG image from RGBA frame"))?;
                    let filename = output_path.join(format!("frame_{:04}.png", l));
                    img.save(&filename)?;
                }
            }
            if target.pixels_are_deferred() && pump.pending().is_some() {
                if let Some(px) = target.drain()? {
                    if let Some((l, px)) = pump.after_drain(px) {
                        let img = image::RgbaImage::from_raw(info.width, info.height, px)
                            .ok_or_else(|| anyhow!("failed to build PNG image from RGBA frame"))?;
                        let filename = output_path.join(format!("frame_{:04}.png", l));
                        img.save(&filename)?;
                    }
                }
            }
        }
        OutputFormat::Mp4(mp4_config) | OutputFormat::Mp4Segment(mp4_config, _) => {
            let range = match &config.format {
                OutputFormat::Mp4Segment(_, range) => {
                    range.start.min(frame_count)..range.end.min(frame_count)
                }
                _ => 0..frame_count,
            };
            let aligned_info = if info.width % 2 != 0 || info.height % 2 != 0 {
                let aw = (info.width + 1) & !1;
                let ah = (info.height + 1) & !1;
                (aw, ah)
            } else {
                (info.width, info.height)
            };

            let (rb_tx, rb_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(2);
            let leg = charter::Leg::detect();
            let charter = charter::init(leg, aligned_info.0, aligned_info.1);
            charter::log(charter);
            let workers = charter.workers;
            let runner = StreamRunner::spawn(
                {
                    let pool = prefetch_pool.clone();
                    move || make_render_target(aligned_info.0, aligned_info.1, info.fps, pool.clone())
                },
                pipeline.loader_arc().clone(),
                Some(rb_rx),
                prefetch_pool.clone(),
                workers,
                leg == charter::Leg::CpuRaster,
                range.start,
                range.end,
            )?;
            if let Some(t) = t_all {
                eprintln!(
                    "[timing-wall] phase=spawn t={:.0}ms",
                    t.elapsed().as_secs_f64() * 1e3
                );
            }

            if range.start > 0 {
                let warm = pipeline.render_frame(range.start - 1)?;
                runner.submit(range.start - 1, warm);
            }
            {
                let timing = opencat_core::env::flag("OC_FRAME_TIMING");
                let ts = timing.then(std::time::Instant::now);
                match pipeline.render_frame(range.start) {
                    Ok(rf) => {
                        if let Some(t) = ts {
                            eprintln!(
                                "[timing-script] f{} script={:.1}ms",
                                range.start,
                                t.elapsed().as_secs_f64() * 1e3
                            );
                        }
                        runner.submit(range.start, rf);
                    }
                    Err(e) => return Err(anyhow!("script 阶段 f{}: {e:#}", range.start)),
                }
            }

            let mut script_next = range.start + 1;
            let mut script_error: Option<anyhow::Error> = None;
            let mut produce_ref: Option<std::time::Instant> = None;
            let range_end = range.end;
            let script_lookahead = charter.lookahead as u32;
            let encode_result = encode_rgba_frames(
                output_path,
                aligned_info.0,
                aligned_info.1,
                info.fps,
                range.end - range.start,
                mp4_config,
                audio_track.as_ref(),
                Some(rb_tx),
                |_, _| {},
                |encode_index| {
                    if let Some(e) = script_error.as_ref() {
                        anyhow::bail!("script 阶段: {e:#}");
                    }
                    let produce_from = produce_ref.take().unwrap_or_else(std::time::Instant::now);
                    let timing = opencat_core::env::flag("OC_FRAME_TIMING");
                    let mut script_ms = 0.0f64;
                    loop {
                        let submit_ahead =
                            script_next.saturating_sub(range.start + encode_index + 1);
                        if script_next >= range_end || submit_ahead >= script_lookahead {
                            break;
                        }
                        let ts = timing.then(std::time::Instant::now);
                        match pipeline.render_frame(script_next) {
                            Ok(rf) => {
                                if let Some(t) = ts {
                                    let ms = t.elapsed().as_secs_f64() * 1e3;
                                    script_ms += ms;
                                    eprintln!("[timing-script] f{} script={:.1}ms", script_next, ms);
                                }
                                if !runner.try_submit(script_next, rf) {
                                    runner.check_error()?;
                                    anyhow::bail!("script 阶段 f{}: gpu 执行队列拒绝提交", script_next);
                                }
                            }
                            Err(e) => {
                                script_error = Some(anyhow!("script 阶段 f{}: {e:#}", script_next));
                                anyhow::bail!("script 阶段 f{}: {e:#}", script_next);
                            }
                        }
                        script_next += 1;
                    }
                    runner.check_error()?;
                    let px = runner.recv_px()?;
                    let produce_end = std::time::Instant::now();
                    if timing {
                        eprintln!(
                            "[timing-produce] f{} produce={:.1}ms script={:.1}ms",
                            range.start + encode_index,
                            (produce_end - produce_from).as_secs_f64() * 1e3,
                            script_ms
                        );
                    }
                    produce_ref = Some(produce_end);
                    Ok(Some(px))
                },
            );
            let stream_result = runner.finish();
            if let Some(e) = script_error {
                return Err(e);
            }
            if let Some(pool) = &prefetch_pool {
                pool.log_stats();
            }
            crate::media::decode::log_decode_cache_stats();
            crate::render::executor::replay::log_raster_op_stats();
            stream_result?;
            encode_result?;
            if let Some(t) = t_all {
                eprintln!("[timing-wall] total={:.0}ms", t.elapsed().as_secs_f64() * 1e3);
            }
        }
    }

    Ok(())
}

pub fn render_single_frame_from_source_with_base(
    input: &str,
    base_dir: Option<&Path>,
    frame_index: u32,
) -> Result<(Vec<u8>, u32, u32)> {
    let mut pipeline = crate::pipeline::open_engine_pipeline(input, base_dir)?;
    let info = pipeline.info().clone();
    let frame_count = duration_secs_to_frames(info.duration, info.fps);

    if frame_index >= frame_count {
        anyhow::bail!(
            "frame_index {} out of range (composition has {} frames)",
            frame_index,
            frame_count
        );
    }

    let mut target = make_render_target(info.width, info.height, info.fps, None)?;
    let mut render = pipeline.render_frame(frame_index)?;
    if !target.consumes_gpu_streams()
        && let Some(gpu) = render.gpu.as_ref()
    {
        if let Some(dir) = opencat_core::env::value("OC_DUMP_GPU_STREAM") {
            dump_gpu_streams(std::path::Path::new(&dir), gpu, frame_index);
        }
        cpu_execute_gpu_streams(&mut render.media, gpu, false)?;
    }
    let exec_result = target.execute(FrameJob {
        render,
        loader: pipeline.loader(),
        label: frame_index,
    });
    let exec_px = match exec_result {
        Ok(px) => px,
        Err(e) => {
            eprintln!("render_frame_blocking 失败: {e:#}");
            return Err(e);
        }
    };
    let rgba = match exec_px {
        Some(px) => px,
        None => target
            .drain()?
            .ok_or_else(|| anyhow!("单帧渲染无像素（首帧读回缺失）"))?,
    };

    Ok((rgba, info.width, info.height))
}

pub fn render_single_frame_png_with_base(
    input: &str,
    base_dir: Option<&Path>,
    output_path: impl AsRef<Path>,
    frame_index: u32,
) -> Result<()> {
    let output_path = output_path.as_ref();
    let (rgba, width, height) =
        render_single_frame_from_source_with_base(input, base_dir, frame_index)?;
    write_rgba_png(output_path, width, height, rgba)
}

fn write_rgba_png(output_path: &Path, width: u32, height: u32, mut rgba: Vec<u8>) -> Result<()> {
    if let Some(parent) = output_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }

    for px in rgba.chunks_exact_mut(4) {
        let a = px[3] as u32;
        if a == 0 {
            px[..3].fill(0);
        } else if a != 255 {
            for ch in &mut px[..3] {
                *ch = ((*ch as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }

    let image = image::RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| anyhow!("failed to build PNG image from RGBA frame"))?;
    image.save(output_path)?;
    Ok(())
}

impl EncodingConfig {
    pub fn mp4() -> Self {
        let crf = std::env::var("OC_VIDEO_CRF")
            .ok()
            .and_then(|s| s.parse::<u8>().ok())
            .unwrap_or(18);
        Self {
            format: OutputFormat::Mp4(Mp4Config {
                crf,
                preset: "fast".to_string(),
                threads: None,
            }),
        }
    }

    pub fn mp4_segment(range: std::ops::Range<u32>) -> Self {
        let OutputFormat::Mp4(config) = Self::mp4().format else {
            unreachable!("mp4() always builds the Mp4 format")
        };
        Self {
            format: OutputFormat::Mp4Segment(config, range),
        }
    }

    pub fn png() -> Self {
        Self {
            format: OutputFormat::Png(None),
        }
    }

    pub fn png_frames(frames: Vec<u32>) -> Self {
        Self {
            format: OutputFormat::Png(Some(frames)),
        }
    }
}

#[cfg(test)]
mod backend_dispatch_tests {
    use super::execute_streams_by_backend;
    use opencat_core::ir::draw_types::TableRange;
    use opencat_core::ir::generated_image::GeneratedImageId;
    use opencat_core::ir::gpu_stream::gl_opcode as G;
    use opencat_core::ir::gpu_stream::wgpu_opcode as W;
    use opencat_core::ir::gpu_stream::{GpuBackend, GpuOpFrame, GpuSection, GpuStream};
    use opencat_core::ir::media_plan::FrameMediaPlan;

    fn gpu_env_available(tag: &str) -> bool {
        if std::env::var_os("OC_ANGLE_DIR").is_some() {
            return true;
        }
        eprintln!("skipping {tag}: OC_ANGLE_DIR not set (compile-only env)");
        false
    }

    fn webgpu_clear_stream() -> GpuStream {
        let fmt = b"bgra8unorm";
        let view_desc = br#"{}"#;
        let pass_desc = br#"{"colorAttachments":[{"view":{"h":200},"clearValue":{"r":1,"g":0,"b":0,"a":1},"loadOp":"clear","storeOp":"store"}]}"#;
        let mut bytes: Vec<u8> = Vec::new();
        let mut ranges: Vec<TableRange> = Vec::new();
        for seg in [fmt.as_slice(), view_desc, pass_desc] {
            ranges.push(TableRange {
                start: bytes.len() as u32,
                len: seg.len() as u32,
            });
            bytes.extend_from_slice(seg);
        }
        let (fmt_r, view_r, pass_r) = (0u32, 1u32, 2u32); // range id（数组下标）
        let le32 = |v: u32| -> Vec<u8> { v.to_le_bytes().to_vec() };
        let cat = |parts: &[&[u8]]| -> Vec<u8> { parts.concat() };

        let mut ops: Vec<u8> = Vec::new();
        let mut push = |op: u8, payload: &[u8]| {
            ops.push(op);
            ops.extend_from_slice(payload);
        };
        push(
            W::CANVAS_CONFIGURE,
            &cat(&[&le32(fmt_r)[..], &[0][..], &le32(0)[..]]),
        );
        push(
            W::CANVAS_GET_CURRENT_TEXTURE,
            &cat(&[&le32(100)[..], &le32(8)[..], &le32(8)[..]]),
        );
        push(
            W::TEXTURE_VIEW_CREATE,
            &cat(&[&le32(200)[..], &le32(100)[..], &le32(view_r)[..]]),
        );
        push(
            W::ENC_BEGIN_RENDER_PASS,
            &cat(&[&le32(1)[..], &le32(2)[..], &le32(pass_r)[..]]),
        );
        push(W::PASS_END, &le32(2));
        push(W::ENC_FINISH, &cat(&[&le32(1)[..], &le32(3)[..]]));
        push(W::QUEUE_SUBMIT, &cat(&[&le32(1)[..], &le32(3)[..]]));

        GpuStream {
            image_id: GeneratedImageId::from_key("test:backend-dispatch:webgpu-clear"),
            target_id: "fx".into(),
            width: 8,
            height: 8,
            backend: GpuBackend::WebGPU,
            attrs: Default::default(),
            ops: GpuOpFrame {
                ops,
                bytes,
                byte_ranges: ranges,
            },
        }
    }

    #[test]
    fn webgpu_stream_dispatches_to_wgpu_and_backfills_plan() {
        if !gpu_env_available("webgpu_dispatch") {
            return;
        }
        let mut wgpu_executor = crate::gpu::wgpu_executor::WgpuStreamExecutor::new();
        let stream = webgpu_clear_stream();
        let mut plan = FrameMediaPlan::default();
        plan.generated_images
            .push(opencat_core::ir::media_plan::FrameGeneratedImage {
                id: stream.image_id,
                width: stream.width,
                height: stream.height,
                rgba: std::sync::Arc::from(vec![]),
                gpu: None,
            });
        let section = GpuSection { streams: vec![stream] };

        let outputs =
            execute_streams_by_backend(None, None, &mut wgpu_executor, &section, &mut plan, None, false)
                .expect("webgpu-only frame must execute without a GL session");
        assert!(outputs.is_empty(), "WebGPU has no GL output handles");
        let entry = &plan.generated_images[0];
        assert_eq!(
            entry.gpu, None,
            "CPU readback path must not produce GPU handles"
        );
        assert_eq!(
            entry.rgba.len(),
            (8 * 8 * 4) as usize,
            "placeholder must be backfilled with full-frame RGBA"
        );
        for px in entry.rgba.chunks_exact(4) {
            assert_eq!(px, &[255, 0, 0, 255], "every pixel must be the clear red");
        }
    }

    #[test]
    fn webgl_clear_readback_then_publishes_and_releases_texture() {
        if !gpu_env_available("webgl_readback_publish") {
            return;
        }
        let mut session = crate::gpu::session::GlSession::offscreen()
            .expect("offscreen ANGLE session required for this test");
        session
            .make_current()
            .expect("make_current for stream execution");
        let mut gpu_executor = crate::gpu::stream_executor::GpuStreamExecutor::new();
        let mut wgpu_executor = crate::gpu::wgpu_executor::WgpuStreamExecutor::new();

        let mut ops = GpuOpFrame::default();
        let mut clear_color = Vec::with_capacity(4 * std::mem::size_of::<f32>());
        for channel in [1.0f32, 0.0, 0.0, 1.0] {
            clear_color.extend_from_slice(&channel.to_le_bytes());
        }
        ops.push_cmd(G::CLEAR_COLOR, &clear_color);
        ops.push_cmd(G::CLEAR, &[1]);
        let stream = GpuStream {
            image_id: GeneratedImageId::from_key("test:backend-dispatch:webgl-clear"),
            target_id: "fx-gl-clear".into(),
            width: 8,
            height: 8,
            backend: GpuBackend::WebGL2,
            attrs: Default::default(),
            ops,
        };
        let image_id = stream.image_id;
        let width = stream.width;
        let height = stream.height;
        let section = GpuSection {
            streams: vec![stream],
        };
        let mut plan = FrameMediaPlan::default();
        plan.generated_images
            .push(opencat_core::ir::media_plan::FrameGeneratedImage {
                id: image_id,
                width,
                height,
                rgba: std::sync::Arc::from(vec![]),
                gpu: None,
            });

        let outputs = execute_streams_by_backend(
            Some(session.gl()),
            Some(&mut gpu_executor),
            &mut wgpu_executor,
            &section,
            &mut plan,
            None,
            false,
        )
        .expect("WebGL clear must execute through CPU readback");
        assert!(outputs.is_empty(), "readback path has no GL output handles");
        {
            let entry = &plan.generated_images[0];
            assert_eq!(entry.gpu, None, "readback path must not publish a token");
            assert_eq!(entry.rgba.len(), (8 * 8 * 4) as usize);
            for px in entry.rgba.chunks_exact(4) {
                assert_eq!(px, &[255, 0, 0, 255], "every pixel must be the clear red");
            }
        }

        let textures = crate::gpu::TextureRegistry::new();
        let outputs = execute_streams_by_backend(
            Some(session.gl()),
            Some(&mut gpu_executor),
            &mut wgpu_executor,
            &section,
            &mut plan,
            Some(&textures),
            false,
        )
        .expect("WebGL clear must execute through zero-copy publication");
        let token = {
            let entry = &plan.generated_images[0];
            let handle = entry
                .gpu
                .as_ref()
                .expect("zero-copy path must publish a token");
            let token = crate::gpu::TextureId::from_raw(handle.token);
            assert!(textures.resolve(token).is_some());
            assert!(entry.rgba.is_empty(), "zero-copy path must not retain pixels");
            token
        };
        assert_eq!(outputs.len(), 1, "zero-copy path must return one GL output");

        gpu_executor.recycle(outputs);
        textures.release(token);
        assert!(textures.is_empty(), "texture registry must drain after release");
    }

    #[test]
    fn mixed_frame_executes_both_executors() {
        if !gpu_env_available("mixed_frame") {
            return;
        }
        let mut session = crate::gpu::session::GlSession::offscreen()
            .expect("offscreen ANGLE session required for this test");
        session
            .make_current()
            .expect("make_current for stream execution");
        let mut gpu_executor = crate::gpu::stream_executor::GpuStreamExecutor::new();
        let mut wgpu_executor = crate::gpu::wgpu_executor::WgpuStreamExecutor::new();

        let webgpu = webgpu_clear_stream();
        let mut gl_ops = GpuOpFrame::default();
        let green: Vec<u8> = [0.0f32, 1.0, 0.0, 1.0]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        gl_ops.push_cmd(G::CLEAR_COLOR, &green);
        gl_ops.push_cmd(G::CLEAR, &[1]);
        let webgl = GpuStream {
            image_id: GeneratedImageId::from_key("test:backend-dispatch:webgl-empty"),
            target_id: "fx-gl".into(),
            width: 8,
            height: 8,
            backend: GpuBackend::WebGL2,
            attrs: Default::default(),
            ops: gl_ops,
        };
        let mut plan = FrameMediaPlan::default();
        for s in [&webgpu, &webgl] {
            plan.generated_images
                .push(opencat_core::ir::media_plan::FrameGeneratedImage {
                    id: s.image_id,
                    width: s.width,
                    height: s.height,
                    rgba: std::sync::Arc::from(vec![]),
                    gpu: None,
                });
        }
        let section = GpuSection {
            streams: vec![webgpu, webgl],
        };

        let outputs = execute_streams_by_backend(
            Some(session.gl()),
            Some(&mut gpu_executor),
            &mut wgpu_executor,
            &section,
            &mut plan,
            None,
            false,
        )
        .expect("mixed frame must execute on both executors");

        assert!(outputs.is_empty(), "readback must not publish handles");
        let ids: Vec<_> = section.streams.iter().map(|s| s.image_id).collect();
        let webgpu_entry = plan
            .generated_images
            .iter()
            .find(|e| e.id == ids[0])
            .expect("webgpu entry kept");
        assert_eq!(
            webgpu_entry.rgba.len(),
            (8 * 8 * 4) as usize,
            "webgpu entry must be backfilled by the wgpu executor"
        );
        for px in webgpu_entry.rgba.chunks_exact(4) {
            assert_eq!(
                px,
                &[255, 0, 0, 255],
                "clear red must land on the webgpu entry"
            );
        }
        let gl_entry = plan
            .generated_images
            .iter()
            .find(|e| e.id == ids[1])
            .expect("gl entry kept");
        assert!(
            gl_entry.rgba.is_empty() || gl_entry.rgba[0] != 255,
            "GL entry must not receive the wgpu clear red"
        );
    }
}
