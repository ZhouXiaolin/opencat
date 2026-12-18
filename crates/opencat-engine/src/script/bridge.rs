
use std::sync::Arc;

use anyhow::{Result, anyhow};
use glow::HasContext;

struct CurrentContextGuard {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    saved: Option<crate::gpu::angle::CurrentBinding>,
    #[cfg(target_os = "linux")]
    saved: Option<(
        Option<crate::gpu::angle::CurrentBinding>,
        Option<(
            khronos_egl::Display,
            khronos_egl::Surface,
            khronos_egl::Surface,
            khronos_egl::Context,
        )>,
    )>,
}

impl CurrentContextGuard {
    fn save() -> Result<Self> {
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        {
            Ok(Self {
                saved: crate::gpu::angle::CurrentBinding::save(),
            })
        }
        #[cfg(target_os = "linux")]
        {
            let angle_saved = crate::gpu::session::GlSession::current_angle_binding();
            let egl_saved = if angle_saved.is_none() {
                crate::gpu::egl::EglContext::get_current_context()
            } else {
                None
            };
            Ok(Self {
                saved: Some((angle_saved, egl_saved)),
            })
        }
    }
}

impl Drop for CurrentContextGuard {
    fn drop(&mut self) {
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        if let Some(binding) = self.saved.take()
            && let Err(e) = binding.restore()
        {
            tracing::warn!("GL 现场恢复失败: {e}");
        }
        #[cfg(target_os = "linux")]
        if let Some((angle_saved, egl_saved)) = self.saved.take() {
            if let Some(binding) = angle_saved {
                if let Err(e) = binding.restore() {
                    tracing::warn!("GL 现场恢复失败: {e}");
                }
            } else if let Some((display, draw, read, context)) = egl_saved
                && let Err(e) =
                    crate::gpu::egl::EglContext::make_current_raw(display, draw, read, context)
            {
                tracing::warn!("GL 现场恢复失败: {e}");
            }
        }
    }
}

thread_local! {
    static REFLECT: std::cell::RefCell<
        Option<(crate::gpu::session::GlSession, Arc<glow::Context>)>,
    > = const { std::cell::RefCell::new(None) };
    static REFLECT_CACHE: std::cell::RefCell<
        std::collections::HashMap<(String, String), serde_json::Value>,
    > = std::cell::RefCell::new(std::collections::HashMap::new());
}

pub(crate) fn release_reflector_session() {
    let _ = REFLECT.try_with(|cell| cell.borrow_mut().take());
}

pub fn install_glsl_reflector(ctx: &crate::script::EngineJsContext) {
    opencat_core::script::js_context::JsContext::set_glsl_reflector(
        ctx,
        Box::new(|vs, fs| {
            let key = (vs.to_string(), fs.to_string());
            if let Some(hit) = REFLECT_CACHE.with(|c| c.borrow().get(&key).cloned()) {
                return Ok(hit);
            }
            let reflected = REFLECT.with(|cell| -> anyhow::Result<serde_json::Value> {
                let mut slot = cell.borrow_mut();
                let _guard = CurrentContextGuard::save()?;
                if slot.is_none() {
                    let session = crate::gpu::session::GlSession::offscreen()?;
                    let gl = session.gl();
                    *slot = Some((session, gl));
                }
                let (session, gl) = slot.as_ref().expect("reflect session");
                session.make_current()?;
                reflect_program_gl(gl, vs, fs)
            })?;
            REFLECT_CACHE.with(|c| c.borrow_mut().insert(key, reflected.clone()));
            Ok(reflected)
        }),
    );
}

pub fn install_asset_bridge(ctx: &crate::script::EngineJsContext, base_dir: &std::path::Path) {
    let root = base_dir.to_path_buf();
    opencat_core::script::js_context::JsContext::set_asset_reader(
        ctx,
        Box::new(move |path| {
            if path.starts_with("https://") || path.starts_with("http://") {
                return crate::script::html::fetch_remote_bytes(&root, path)
                    .map(|(_, bytes)| bytes);
            }
            let full = root.join(path);
            std::fs::read(&full).map_err(|e| anyhow::anyhow!("asset `{path}`: {e}"))
        }),
    );
    opencat_core::script::js_context::JsContext::set_image_decoder(
        ctx,
        Box::new(|bytes| {
            if let Some((rgba, w, h)) = crate::media::svg::rasterize_svg(bytes, None) {
                return Ok((w, h, rgba));
            }
            let img =
                image::load_from_memory(bytes).map_err(|e| anyhow::anyhow!("image decode: {e}"))?;
            let rgba = img.to_rgba8().into_raw();
            Ok((img.width(), img.height(), rgba))
        }),
    );
    let pool_root = base_dir.to_path_buf();
    let pool = std::sync::Mutex::new(crate::media::MediaContext::with_media_caps(
        64,
        1,
        crate::render::charter::js_video_assets_budget(),
    ));
    opencat_core::script::js_context::JsContext::set_video_frame_decoder(
        ctx,
        Box::new(move |path, time_secs| {
            let full = pool_root.join(path);
            let mut guard = pool.lock().expect("video frame pool poisoned");
            let (data, w, h, _cached) = guard.get_video_frame(
                &full,
                crate::media::VideoFrameRequest {
                    composition_time_secs: time_secs,
                    timing: Default::default(),
                    quality: crate::media::VideoPreviewQuality::Exact,
                    target_size: None,
                },
            )?;
            Ok((data.to_vec(), w, h))
        }),
    );
}

fn reflect_program_gl(
    gl: &Arc<glow::Context>,
    vs_es: &str,
    fs_es: &str,
) -> anyhow::Result<serde_json::Value> {
    unsafe {
        let compile = |ty: u32, src: &str| -> Result<glow::Shader> {
            let sh = gl
                .create_shader(ty)
                .map_err(|e| anyhow!("create_shader: {e}"))?;
            gl.shader_source(sh, &crate::gpu::stream_executor::ensure_glsl_version(src));
            gl.compile_shader(sh);
            if !gl.get_shader_compile_status(sh) {
                let log = gl.get_shader_info_log(sh);
                anyhow::bail!("shader 编译失败: {log}\nlen={}", src.len());
            }
            Ok(sh)
        };
        let vs = compile(glow::VERTEX_SHADER, vs_es)?;
        let fs = compile(glow::FRAGMENT_SHADER, fs_es)?;
        let program = gl
            .create_program()
            .map_err(|e| anyhow!("create_program: {e}"))?;
        gl.attach_shader(program, vs);
        gl.attach_shader(program, fs);
        gl.link_program(program);
        gl.delete_shader(vs);
        gl.delete_shader(fs);
        if !gl.get_program_link_status(program) {
            let log = gl.get_program_info_log(program);
            gl.delete_program(program);
            anyhow::bail!("反射 link 失败: {log}");
        }
        let mut uniforms = Vec::new();
        for i in 0..gl.get_active_uniforms(program) {
            if let Some(u) = gl.get_active_uniform(program, i) {
                uniforms.push(serde_json::json!({
                    "n": u.name, "t": u.utype, "s": u.size.max(1),
                }));
            }
        }
        let mut attributes = Vec::new();
        for i in 0..gl.get_active_attributes(program) {
            if let Some(a) = gl.get_active_attribute(program, i) {
                let loc = gl.get_attrib_location(program, &a.name);
                attributes.push(serde_json::json!({
                    "n": a.name, "t": a.atype, "s": a.size.max(1), "l": loc,
                }));
            }
        }
        let mut blocks = Vec::new();
        for i in 0..16u32 {
            let name = gl.get_active_uniform_block_name(program, i);
            if name.is_empty() {
                break;
            }
            blocks.push(serde_json::json!({ "n": name, "i": i }));
        }
        gl.delete_program(program);
        while gl.get_error() != glow::NO_ERROR {}
        Ok(serde_json::json!({
            "uniforms": uniforms,
            "attributes": attributes,
            "blocks": blocks,
        }))
    }
}
