
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::gpu::{NativeTexture, TextureId, TextureRegistry};
use anyhow::{Result, anyhow};
use skia_safe::gpu::SurfaceOrigin;
use skia_safe::{AlphaType, ColorType, gpu};
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
use skia_safe::{ImageInfo, Surface};

#[cfg(any(target_os = "windows", target_os = "linux"))]
type PlatformSession = crate::gpu::vk::VkSession;
#[cfg(target_os = "macos")]
type PlatformSession = crate::gpu::metal::MetalSession;

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
pub(crate) struct GpuCompositor {
    skia: gpu::DirectContext,
    surface: Surface,
    pending: Option<Surface>,
    width: u32,
    height: u32,
    _session: PlatformSession,
}

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
impl GpuCompositor {
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    fn make_skia(session: &PlatformSession) -> Result<gpu::DirectContext> {
        gpu::direct_contexts::make_vulkan(session.backend(), None)
            .ok_or_else(|| anyhow!("Skia make_vulkan 失败"))
    }
    #[cfg(target_os = "macos")]
    fn make_skia(session: &PlatformSession) -> Result<gpu::DirectContext> {
        session.make_skia_context()
    }

    pub(crate) fn new(session: PlatformSession, width: u32, height: u32) -> Result<Self> {
        let mut skia = Self::make_skia(&session)?;
        let surface = Self::create_surface(&mut skia, width, height)?;

        Ok(Self {
            skia,
            surface,
            pending: None,
            width,
            height,
            _session: session,
        })
    }

    fn create_surface(skia: &mut gpu::DirectContext, width: u32, height: u32) -> Result<Surface> {
        let info = ImageInfo::new(
            (width as i32, height as i32),
            ColorType::RGBA8888,
            AlphaType::Premul,
            None,
        );
        gpu::surfaces::render_target(
            skia,
            gpu::Budgeted::Yes,
            &info,
            None,
            SurfaceOrigin::TopLeft,
            None,
            None,
            None,
        )
        .ok_or_else(|| anyhow!("Skia GPU render_target 失败"))
    }

    pub(crate) fn split(&mut self) -> (&skia_safe::Canvas, &mut gpu::DirectContext) {
        let canvas = self.surface.canvas();
        (canvas, &mut self.skia)
    }

    pub(crate) fn take_prev_pixels(
        &mut self,
        recycle: Option<&std::sync::mpsc::Receiver<Vec<u8>>>,
    ) -> Result<Vec<u8>> {
        match self.pending.as_mut() {
            Some(s) => {
                let expected = self.width as usize * self.height as usize * 4;
                let mut out = recycle
                    .and_then(|rx| {
                        let mut found = None;
                        while let Ok(v) = rx.try_recv() {
                            if found.is_none() && v.len() == expected {
                                found = Some(v);
                            }
                        }
                        found
                    })
                    .unwrap_or_else(|| vec![0u8; expected]);
                Self::read_pixels_into(s, &mut out, self.width, self.height)?;
                Ok(out)
            }
            None => Ok(Vec::new()),
        }
    }

    pub(crate) fn submit_frame(&mut self) -> Result<()> {
        let _ = self.skia.flush_and_submit_surface(&mut self.surface, Some(gpu::SyncCpu::No));
        match self.pending.as_mut() {
            Some(p) => std::mem::swap(&mut self.surface, p),
            None => {
                let s = Self::create_surface(&mut self.skia, self.width, self.height)?;
                self.pending = Some(std::mem::replace(&mut self.surface, s));
            }
        }
        Ok(())
    }

    #[cfg(any(target_os = "windows", target_os = "linux"))]
    pub(crate) fn pending_surface(&mut self) -> Option<&mut Surface> {
        self.pending.as_mut()
    }

    pub(crate) fn drain(&mut self) -> Result<Vec<u8>> {
        match self.pending.take() {
            Some(mut s) => Self::read_pixels(&mut s, self.width, self.height),
            None => Ok(Vec::new()),
        }
    }

    fn read_pixels(surface: &mut Surface, width: u32, height: u32) -> Result<Vec<u8>> {
        let mut out = vec![0u8; width as usize * height as usize * 4];
        Self::read_pixels_into(surface, &mut out, width, height)?;
        if opencat_core::env::flag("OC_TRACE_COMPOSITOR") {
            let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, -1i32, -1i32);
            for y in 0..height as i32 {
                for x in 0..width as i32 {
                    let a = out[((y as usize * width as usize + x as usize) * 4) + 3];
                    if a != 0 {
                        x0 = x0.min(x);
                        y0 = y0.min(y);
                        x1 = x1.max(x);
                        y1 = y1.max(y);
                    }
                }
            }
            eprintln!(
                "[compositor] surface={}x{} bbox={:?}",
                surface.width(),
                surface.height(),
                (x0, y0, x1, y1)
            );
        }
        Ok(out)
    }

    fn read_pixels_into(
        surface: &mut Surface,
        out: &mut [u8],
        width: u32,
        height: u32,
    ) -> Result<()> {
        let info = ImageInfo::new(
            (width as i32, height as i32),
            ColorType::RGBA8888,
            AlphaType::Premul,
            None,
        );
        if !surface.read_pixels(&info, out, width as usize * 4, (0, 0)) {
            return Err(anyhow!("GPU surface read_pixels 失败"));
        }
        Ok(())
    }
}

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
impl Drop for GpuCompositor {
    fn drop(&mut self) {
        self.skia.release_resources_and_abandon();
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub struct CompositorResolver<'a> {
    pub skia: &'a mut gpu::DirectContext,
    pub textures: &'a TextureRegistry,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl crate::render::frame::GpuImageResolver for CompositorResolver<'_> {
    fn import(
        &mut self,
        id: TextureId,
        width: u32,
        height: u32,
    ) -> anyhow::Result<skia_safe::Image> {
        let native = self
            .textures
            .resolve(id)
            .ok_or_else(|| anyhow!("纹理凭据 {id:?} 不在共享表里（已被归还？）"))?;
        import_texture(self.skia, native, width, height)
    }

    fn debug_sample(&mut self, image: &skia_safe::Image) -> Option<Vec<u8>> {
        let mut px = vec![0u8; 2 * 2 * 4];
        let ok = image.read_pixels_with_context(
            Some(&mut *self.skia),
            &skia_safe::ImageInfo::new(
                (2, 2),
                skia_safe::ColorType::RGBA8888,
                skia_safe::AlphaType::Premul,
                None,
            ),
            &mut px,
            8,
            (960, 540),
            skia_safe::image::CachingHint::Allow,
        );
        eprintln!("[import] read_pixels ok={ok}");
        Some(px)
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn import_texture(
    skia: &mut gpu::DirectContext,
    native: NativeTexture,
    width: u32,
    height: u32,
) -> Result<skia_safe::Image> {
    #[cfg(target_os = "linux")]
    let backend_tex = unsafe {
        let info = gpu::gl::TextureInfo {
            target: crate::gpu::gl::TEXTURE_2D,
            id: native.raw() as u32,
            format: crate::gpu::gl::RGBA8,
            ..Default::default()
        };
        gpu::backend_textures::make_gl(
            (width as i32, height as i32),
            gpu::Mipmapped::No,
            info,
            "gpu-stream-output",
        )
    };
    #[cfg(target_os = "macos")]
    let backend_tex = unsafe {
        let info = gpu::mtl::TextureInfo::new(native.raw() as gpu::mtl::Handle);
        gpu::backend_textures::make_mtl(
            (width as i32, height as i32),
            gpu::Mipmapped::No,
            &info,
            "gpu-stream-output",
        )
    };

    #[cfg(target_os = "linux")]
    let origin = SurfaceOrigin::BottomLeft;
    #[cfg(not(target_os = "linux"))]
    let origin = SurfaceOrigin::TopLeft;
    let img = gpu::images::borrow_texture_from(
        skia,
        &backend_tex,
        origin,
        ColorType::RGBA8888,
        AlphaType::Premul,
        None,
    )
    .ok_or_else(|| anyhow!("borrow_texture_from 失败"))?;

    gpu::images::texture_from_image(skia, &img, gpu::Mipmapped::No, gpu::Budgeted::Yes)
        .ok_or_else(|| anyhow!("texture_from_image 失败（{width}x{height}）"))
}
