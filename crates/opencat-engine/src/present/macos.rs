
use std::ffi::c_void;

use anyhow::{Result, anyhow};
#[allow(deprecated)]
use cocoa::appkit::NSView;
#[allow(deprecated)]
use cocoa::base::{YES, id};
use core_graphics_types::geometry::CGSize;
use foreign_types::{ForeignType, ForeignTypeRef};
use metal::{CommandQueue, Device, MTLPixelFormat, MetalDrawable, MetalLayer};
use skia_safe::{
    ColorType,
    gpu::{self, SurfaceOrigin, backend_render_targets, mtl},
};

type CanvasDrawFn<'a> = dyn FnMut(
    &mut skia_safe::Canvas,
    Option<&mut dyn crate::render::frame::GpuImageResolver>,
) -> Result<()> + 'a;

pub struct WindowHandle {
    pub ns_view: *mut c_void,
    pub scale_factor: f64,
}

pub struct Presenter {
    layer: MetalLayer,
    command_queue: CommandQueue,
    skia: gpu::DirectContext,
    current_drawable: Option<MetalDrawable>,
    current_surface: Option<skia_safe::Surface>,
}

impl Presenter {
    pub fn new(window: WindowHandle, width: i32, height: i32) -> Result<Self> {
        let device = Device::system_default().ok_or_else(|| anyhow!("no Metal device found"))?;
        let command_queue = device.new_command_queue();

        let layer = MetalLayer::new();
        layer.set_device(&device);
        layer.set_pixel_format(MTLPixelFormat::BGRA8Unorm);
        layer.set_presents_with_transaction(false);
        layer.set_display_sync_enabled(true);
        layer.set_framebuffer_only(false);
        layer.set_contents_scale(window.scale_factor);
        layer.set_drawable_size(CGSize::new(width as f64, height as f64));

        #[allow(deprecated)]
        unsafe {
            let view: id = window.ns_view as id;
            view.setWantsLayer(YES);
            view.setLayer(layer.as_ptr().cast());
        }

        let backend = unsafe {
            mtl::BackendContext::new(
                device.as_ptr() as mtl::Handle,
                command_queue.as_ptr() as mtl::Handle,
            )
        };
        let skia = gpu::direct_contexts::make_metal(&backend, None)
            .ok_or_else(|| anyhow!("failed to create Skia Metal direct context"))?;

        Ok(Self {
            layer,
            command_queue,
            skia,
            current_drawable: None,
            current_surface: None,
        })
    }

    pub fn begin_frame(&mut self, width: i32, height: i32) -> Result<()> {
        if width <= 0 || height <= 0 {
            return Err(anyhow!("invalid render target size {width}x{height}"));
        }

        self.layer
            .set_drawable_size(CGSize::new(width as f64, height as f64));

        let drawable_ref = self
            .layer
            .next_drawable()
            .ok_or_else(|| anyhow!("CAMetalLayer failed to produce drawable"))?;
        let drawable = drawable_ref.to_owned();

        let drawable_size = self.layer.drawable_size();
        let (drawable_width, drawable_height) =
            (drawable_size.width as i32, drawable_size.height as i32);

        if drawable_width <= 0 || drawable_height <= 0 {
            return Err(anyhow!(
                "invalid drawable size {}x{}",
                drawable_width,
                drawable_height
            ));
        }

        let texture_info =
            unsafe { mtl::TextureInfo::new(drawable.texture().as_ptr() as mtl::Handle) };

        let backend_render_target =
            backend_render_targets::make_mtl((drawable_width, drawable_height), &texture_info);

        let surface = gpu::surfaces::wrap_backend_render_target(
            &mut self.skia,
            &backend_render_target,
            SurfaceOrigin::TopLeft,
            ColorType::BGRA8888,
            None,
            None,
        )
        .ok_or_else(|| anyhow!("failed to wrap metal backend render target"))?;

        self.current_drawable = Some(drawable);
        self.current_surface = Some(surface);
        Ok(())
    }

    pub fn end_frame(&mut self) -> Result<()> {
        let surface = self
            .current_surface
            .take()
            .ok_or_else(|| anyhow!("end_frame called before begin_frame"))?;
        let _ = self.skia.flush_and_submit();
        drop(surface);
        Ok(())
    }

    pub fn present_frame(&mut self) -> Result<()> {
        let drawable = self
            .current_drawable
            .take()
            .ok_or_else(|| anyhow!("present_frame called before end_frame"))?;
        let command_buffer = self.command_queue.new_command_buffer();
        command_buffer.present_drawable(&drawable);
        command_buffer.commit();
        Ok(())
    }

    pub fn reset_backend_state(&mut self) {}

    pub fn with_canvas_and_resolver(
        &mut self,
        textures: &crate::gpu::TextureRegistry,
        f: &mut CanvasDrawFn<'_>,
    ) -> Result<()> {
        let surface = self
            .current_surface
            .as_mut()
            .ok_or_else(|| anyhow!("skia canvas requested before drawable surface was ready"))?;
        #[allow(invalid_reference_casting)]
        let canvas: &mut skia_safe::Canvas = unsafe {
            &mut *(surface.canvas() as *const skia_safe::Canvas as *mut skia_safe::Canvas)
        };
        let mut resolver = crate::gpu::compositor::CompositorResolver {
            skia: &mut self.skia,
            textures,
        };
        f(canvas, Some(&mut resolver))
    }
}
