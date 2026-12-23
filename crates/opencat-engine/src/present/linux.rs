
use std::ffi::c_void;

use crate::gpu::TextureRegistry;
use crate::gpu::egl::EglContext;
use anyhow::{Result, anyhow};
use skia_safe::{
    ColorType,
    gpu::{self, SurfaceOrigin, backend_render_targets, gl},
};

use crate::gpu::compositor::CompositorResolver;
use crate::render::frame::GpuImageResolver;

pub struct WindowHandle {
    pub x11_display: *mut c_void,
    pub x11_window: u64,
}

pub struct Presenter {
    ctx: EglContext,
    skia: gpu::DirectContext,
    current_surface: Option<skia_safe::Surface>,
    surface_size: (i32, i32),
}

impl Presenter {
    pub fn new(window: WindowHandle, _width: i32, _height: i32) -> Result<Self> {
        let ctx = EglContext::from_window(window.x11_display, window.x11_window)?;
        let interface = gl::Interface::new_load_with(crate::gpu::egl::load_proc)
            .ok_or_else(|| anyhow!("failed to create Skia OpenGL interface (EGL)"))?;
        let skia = gpu::direct_contexts::make_gl(interface, None)
            .ok_or_else(|| anyhow!("failed to create Skia OpenGL direct context (EGL)"))?;

        Ok(Self {
            ctx,
            skia,
            current_surface: None,
            surface_size: (0, 0),
        })
    }

    fn make_current(&self) -> Result<()> {
        self.ctx.make_current()
    }

    pub fn begin_frame(&mut self, width: i32, height: i32) -> Result<()> {
        if width <= 0 || height <= 0 {
            return Err(anyhow!("invalid render target size {width}x{height}"));
        }

        self.make_current()?;

        if self.current_surface.is_none() || self.surface_size != (width, height) {
            let backend_render_target = backend_render_targets::make_gl(
                (width, height),
                0,
                8,
                gl::FramebufferInfo {
                    fboid: 0,
                    format: gl::Format::RGBA8.into(),
                    ..Default::default()
                },
            );

            let surface = gpu::surfaces::wrap_backend_render_target(
                &mut self.skia,
                &backend_render_target,
                SurfaceOrigin::BottomLeft,
                ColorType::RGBA8888,
                None,
                None,
            )
            .ok_or_else(|| anyhow!("failed to wrap Linux OpenGL framebuffer for Skia"))?;

            self.current_surface = Some(surface);
            self.surface_size = (width, height);
        }
        Ok(())
    }

    pub fn end_frame(&mut self) -> Result<()> {
        let surface = self
            .current_surface
            .as_mut()
            .ok_or_else(|| anyhow!("end_frame called before begin_frame"))?;
        let _ = self.skia.flush_and_submit_surface(surface, None);
        Ok(())
    }

    pub fn present_frame(&mut self) -> Result<()> {
        self.make_current()?;
        self.ctx.swap_buffers()
    }

    pub fn reset_backend_state(&mut self) {
        self.skia.reset(None);
    }

    pub fn with_canvas_and_resolver(
        &mut self,
        textures: &TextureRegistry,
        f: &mut dyn FnMut(&mut skia_safe::Canvas, Option<&mut dyn GpuImageResolver>) -> Result<()>,
    ) -> Result<()> {
        let surface = self.current_surface.as_mut().ok_or_else(|| {
            anyhow!("skia canvas requested before Linux framebuffer surface was ready")
        })?;
        #[allow(invalid_reference_casting)]
        let canvas: &mut skia_safe::Canvas = unsafe {
            &mut *(surface.canvas() as *const skia_safe::Canvas as *mut skia_safe::Canvas)
        };
        let mut resolver = CompositorResolver {
            skia: &mut self.skia,
            textures,
        };
        f(canvas, Some(&mut resolver))
    }
}

impl Drop for Presenter {
    fn drop(&mut self) {
        self.current_surface.take();
        self.skia.release_resources_and_abandon();
    }
}
