
use glow::HasContext;
use std::num::NonZeroU32;

use super::NativeTexture;

fn nz(v: u32) -> NonZeroU32 {
    NonZeroU32::new(v).expect("glow handle 0")
}

pub const TEXTURE_2D: u32 = 0x0DE1;
pub const RGBA8: u32 = 0x8058;

fn depth_renderbuffers() -> &'static std::sync::Mutex<std::collections::HashMap<u32, u32>> {
    static T: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<u32, u32>>> =
        std::sync::OnceLock::new();
    T.get_or_init(Default::default)
}

pub fn create_framebuffer(
    gl: &glow::Context,
    tex: NativeTexture,
    width: u32,
    height: u32,
) -> Option<u32> {
    unsafe {
        let fbo = gl.create_framebuffer().ok()?;
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(glow::NativeTexture(nz(tex.raw() as u32))),
            0,
        );
        let depth = gl.create_renderbuffer().ok()?;
        gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth));
        gl.renderbuffer_storage(
            glow::RENDERBUFFER,
            glow::DEPTH24_STENCIL8,
            width as i32,
            height as i32,
        );
        gl.framebuffer_renderbuffer(
            glow::FRAMEBUFFER,
            glow::DEPTH_STENCIL_ATTACHMENT,
            glow::RENDERBUFFER,
            Some(depth),
        );
        gl.bind_renderbuffer(glow::RENDERBUFFER, None);
        let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        if status != glow::FRAMEBUFFER_COMPLETE {
            gl.delete_renderbuffer(depth);
            gl.delete_framebuffer(fbo);
            return None;
        }
        depth_renderbuffers()
            .lock()
            .unwrap()
            .insert(fbo.0.get(), depth.0.get());
        Some(fbo.0.get())
    }
}

pub fn delete_framebuffer(gl: &glow::Context, fbo: u32) {
    if fbo == 0 {
        return;
    }
    let depth = depth_renderbuffers().lock().unwrap().remove(&fbo);
    unsafe {
        if let Some(depth) = depth {
            gl.delete_renderbuffer(glow::NativeRenderbuffer(nz(depth)));
        }
        gl.delete_framebuffer(glow::NativeFramebuffer(nz(fbo)));
    }
}

pub fn create_texture_rgba8(gl: &glow::Context, width: u32, height: u32) -> Option<NativeTexture> {
    if width == 0 || height == 0 {
        return None;
    }
    unsafe {
        let tex = gl.create_texture().ok()?;
        gl.bind_texture(glow::TEXTURE_2D, Some(tex));
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA8 as i32,
            width as i32,
            height as i32,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(None),
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MIN_FILTER,
            glow::LINEAR as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MAG_FILTER,
            glow::LINEAR as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_WRAP_S,
            glow::CLAMP_TO_EDGE as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_WRAP_T,
            glow::CLAMP_TO_EDGE as i32,
        );
        gl.bind_texture(glow::TEXTURE_2D, None);
        Some(NativeTexture::from_raw(tex.0.get() as u64))
    }
}

pub fn delete_texture(gl: &glow::Context, tex: NativeTexture) {
    if tex.is_none() {
        return;
    }
    unsafe {
        gl.delete_texture(glow::NativeTexture(nz(tex.raw() as u32)));
    }
}
