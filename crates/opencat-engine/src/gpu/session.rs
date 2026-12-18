
use std::sync::Arc;

use anyhow::Result;

pub struct GlSession {
    gl: Arc<glow::Context>,
    angle: crate::gpu::angle::AngleContext,
}

impl GlSession {
    pub fn angle_context(&self) -> &crate::gpu::angle::AngleContext {
        &self.angle
    }

    pub fn offscreen() -> Result<Self> {
        let angle = crate::gpu::angle::AngleContext::offscreen()?;
        let gl = unsafe {
            glow::Context::from_loader_function_cstr(|name| {
                crate::gpu::angle::load_proc(name.to_str().unwrap_or(""))
            })
        };
        if opencat_core::env::flag("OC_FRAME_TIMING") {
            static GL_LOGGED: std::sync::Once = std::sync::Once::new();
            GL_LOGGED.call_once(|| {
                if let Some((vendor, renderer, version)) = crate::gpu::angle::gl_info() {
                    eprintln!("[gl-device] vendor={vendor} renderer={renderer} version={version}");
                }
            });
        }
        Ok(Self {
            gl: Arc::new(gl),
            angle,
        })
    }

    pub fn gl(&self) -> Arc<glow::Context> {
        self.gl.clone()
    }

    pub fn make_current(&self) -> Result<()> {
        return self.angle.make_current();
    }

    #[cfg(target_os = "linux")]
    pub fn current_angle_binding() -> Option<crate::gpu::angle::CurrentBinding> {
        crate::gpu::angle::CurrentBinding::save()
    }
}
