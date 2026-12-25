
use anyhow::Result;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod win32;

#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(target_os = "windows")]
use win32 as platform;

pub use platform::WindowHandle;

use crate::EnginePipeline;
use crate::gpu::TextureId;
use crate::media::MediaContext;
use crate::render::GeneratedImageCache;
use crate::render::executor::EngineDrawExecutor;

pub struct PreviewFrame<'a> {
    pub pipeline: &'a mut EnginePipeline,
    pub media_ctx: &'a mut MediaContext,
    pub executor: &'a mut EngineDrawExecutor,
    pub generated_cache: &'a mut GeneratedImageCache,
    pub width: i32,
    pub height: i32,
    pub frame_index: u32,
    pub render_scale: f32,
    pub decode_scale: Option<f32>,
}

pub struct PreviewPresenter {
    inner: platform::Presenter,
    textures: crate::gpu::TextureRegistry,
}

impl PreviewPresenter {
    /// # Safety
    ///
    /// `window` 的句柄必须指向调用方创建且仍然有效的原生窗口/视图对象，
    /// 其生命周期不短于返回的 `PreviewPresenter`。
    pub unsafe fn for_window(
        window: WindowHandle,
        _pipeline: &EnginePipeline,
        width: i32,
        height: i32,
    ) -> Result<Self> {
        let inner = platform::Presenter::new(window, width, height)?;
        Ok(Self {
            inner,
            textures: crate::gpu::TextureRegistry::new(),
        })
    }

    pub fn render_frame(&mut self, frame: PreviewFrame<'_>) -> Result<()> {
        let PreviewFrame {
            pipeline,
            media_ctx,
            executor,
            generated_cache,
            width,
            height,
            frame_index,
            render_scale,
            decode_scale,
        } = frame;

        self.inner.begin_frame(width, height)?;

        let render = pipeline.render_frame(frame_index)?;
        let mut draw = render.draw;
        let mut media_plan = render.media;
        let gpu_section = render.gpu;

        if let Some(ref gpu) = gpu_section {
            crate::render::cpu_execute_gpu_streams(&mut media_plan, gpu, false)?;
        }

        if let Some(s) = decode_scale.filter(|s| *s > 0.0 && *s < 1.0) {
            for (w, h) in media_plan.image_draw_sizes.values_mut() {
                *w = ((*w as f32 * s).round() as u32).max(1);
                *h = ((*h as f32 * s).round() as u32).max(1);
            }
        }

        let gpu_tokens: Vec<TextureId> = media_plan
            .generated_images
            .iter()
            .filter_map(|g| g.gpu.map(|h| TextureId::from_raw(h.token)))
            .collect();

        if !gpu_tokens.is_empty() {
            self.inner.reset_backend_state();
        }

        let loader = pipeline.loader();
        let textures = &self.textures;
        let result = self
            .inner
            .with_canvas_and_resolver(textures, &mut |canvas, resolver| {
                canvas.reset_matrix();
                if render_scale != 1.0 {
                    canvas.scale((render_scale, render_scale));
                }
                crate::render::frame::execute_render_frame_with_gpu(
                    &mut draw,
                    &media_plan,
                    loader,
                    crate::render::frame::FrameExec {
                        executor,
                        media_ctx,
                        generated_cache,
                    },
                    resolver,
                    canvas,
                )
                .map_err(|e| anyhow::anyhow!("{e}"))
            });
        for id in gpu_tokens {
            textures.release(id);
        }
        result?;

        self.inner.end_frame()?;
        self.inner.present_frame()?;
        Ok(())
    }
}
