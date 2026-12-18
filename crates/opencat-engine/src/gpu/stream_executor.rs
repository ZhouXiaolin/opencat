
use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use glow::HasContext;

use opencat_core::ir::gpu_stream::{GpuSection, GpuStream, gl_opcode};
use opencat_core::ir::media_plan::FrameMediaPlan;

const NULL_HANDLE: u32 = 0xFFFF_FFFF;

#[derive(Default, Clone, Copy)]
pub struct StreamBuckets {
    draw: (u64, u64),
    readback: (u64, u64),
    flip: (u64, u64),
    upload: (u64, u64),
    vbo: (u64, u64),
    state: (u64, u64),
}

#[derive(Default)]
struct GpuProbe {
    cur: StreamBuckets,
    streams: Vec<(String, u32, u32, StreamBuckets)>,
    tail_ns: u64,
}

impl StreamBuckets {
    fn add_op(&mut self, op: u8, ns: u64) {
        let slot = match op {
            gl_opcode::DRAW_ARRAYS
            | gl_opcode::DRAW_ELEMENTS
            | gl_opcode::DRAW_ARRAYS_INSTANCED
            | gl_opcode::DRAW_ELEMENTS_INSTANCED
            | gl_opcode::BLIT_FRAMEBUFFER
            | gl_opcode::GENERATE_MIPMAP => &mut self.draw,
            gl_opcode::TEX_IMAGE_2D
            | gl_opcode::TEX_SUB_IMAGE_2D
            | gl_opcode::TEX_IMAGE_3D
            | gl_opcode::TEX_SUB_IMAGE_3D
            | gl_opcode::TEX_STORAGE_2D
            | gl_opcode::TEX_STORAGE_3D => &mut self.upload,
            gl_opcode::BUFFER_DATA | gl_opcode::BUFFER_DATA_NULL => &mut self.vbo,
            _ => &mut self.state,
        };
        slot.0 += ns;
        slot.1 += 1;
    }

    fn merge(&mut self, o: &StreamBuckets) {
        self.draw.0 += o.draw.0;
        self.draw.1 += o.draw.1;
        self.readback.0 += o.readback.0;
        self.readback.1 += o.readback.1;
        self.flip.0 += o.flip.0;
        self.flip.1 += o.flip.1;
        self.upload.0 += o.upload.0;
        self.upload.1 += o.upload.1;
        self.vbo.0 += o.vbo.0;
        self.vbo.1 += o.vbo.1;
        self.state.0 += o.state.0;
        self.state.1 += o.state.1;
    }

    fn ms(ns: u64) -> String {
        format!("{:.1}", ns as f64 / 1e6)
    }

    fn line(&self) -> String {
        format!(
            "draw={}/{} upload={}/{} vbo={}/{} state={}/{} readback={}/{} flip={}",
            Self::ms(self.draw.0),
            self.draw.1,
            Self::ms(self.upload.0),
            self.upload.1,
            Self::ms(self.vbo.0),
            self.vbo.1,
            Self::ms(self.state.0),
            self.state.1,
            Self::ms(self.readback.0),
            self.readback.1,
            Self::ms(self.flip.0),
        )
    }
}


#[derive(Clone)]
pub struct StreamOutput {
    pub tex: crate::gpu::NativeTexture,
    pub fbo: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Default)]
pub struct GpuStreamExecutor {
    program_cache: HashMap<String, ProgramEntry>,
    texture_cache: HashMap<(u32, u32, i32), String>,
    unpack_flip_y: bool,
    unpack_alignment: i32,
    obj_buffers: HashMap<u32, glow::Buffer>,
    obj_vaos: HashMap<u32, glow::VertexArray>,
    obj_textures: HashMap<u32, glow::NativeTexture>,
    obj_fbos: HashMap<u32, glow::NativeFramebuffer>,
    obj_renderbuffers: HashMap<u32, glow::NativeRenderbuffer>,
    obj_samplers: HashMap<u32, glow::NativeSampler>,
    shader_src: HashMap<u32, Vec<u8>>,
    shader_stage: HashMap<u32, u32>,
    program_shaders: HashMap<u32, (Option<u32>, Option<u32>)>,
    program_attrib_binds: HashMap<u32, Vec<(u32, String)>>,
    program_key_by_pid: HashMap<u32, String>,
    vao_element: HashMap<u32, u32>,
    stream_out_fbo: u32,
    client: ClientGlState,
    clients: HashMap<String, ClientGlState>,
    out_pool: HashMap<String, StreamOutput>,
    out_pending: Vec<String>,
    #[cfg(target_os = "macos")]
    metal_sink: Option<*mut crate::gpu::metal::MetalStreamSink>,
    probe: Option<GpuProbe>,
}

#[cfg(target_os = "macos")]
impl GpuStreamExecutor {
    pub(crate) fn set_metal_sink(&mut self, sink: Option<*mut crate::gpu::metal::MetalStreamSink>) {
        self.metal_sink = sink;
    }

    fn metal_handoff_allowed(&self) -> bool {
        self.metal_sink.is_some()
            && !opencat_core::env::flag("OC_FORCE_CPU_STREAM")
            && !opencat_core::env::flag("OC_DUMP_STREAM_OUTPUT")
    }

    fn create_metal_gl_output(
        &self,
        gl: &Arc<glow::Context>,
        width: u32,
        height: u32,
    ) -> Option<MetalGlBacking> {
        use foreign_types::ForeignType;
        let sink: &mut crate::gpu::metal::MetalStreamSink = unsafe { &mut *self.metal_sink? };
        let metal_tex = sink.create_stream_texture(width, height)?;
        let tex_ptr = ForeignType::as_ptr(&metal_tex) as *const std::ffi::c_void;
        let image = crate::gpu::angle::create_metal_image(tex_ptr)?;
        let glow_tex = match unsafe { gl.create_texture() } {
            Ok(t) => t,
            Err(_) => {
                crate::gpu::angle::destroy_metal_image(image);
                return None;
            }
        };
        let active_unit = self.client.active_unit;
        let prev_bind = self.bound_texture(glow::TEXTURE_2D);
        let import_ok = unsafe {
            gl.active_texture(glow::TEXTURE0 + active_unit);
            gl.bind_texture(glow::TEXTURE_2D, Some(glow_tex));
            let p = crate::gpu::angle::load_proc("glEGLImageTargetTexture2DOES");
            if p.is_null() {
                false
            } else {
                let import: unsafe extern "system" fn(u32, *mut std::ffi::c_void) =
                    std::mem::transmute(p);
                import(glow::TEXTURE_2D, image);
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
                true
            }
        };
        unsafe {
            gl.active_texture(glow::TEXTURE0 + active_unit);
            let restore = prev_bind.and_then(|h| self.obj_textures.get(&h).copied());
            gl.bind_texture(glow::TEXTURE_2D, restore);
        }
        let tex = crate::gpu::NativeTexture::from_raw(glow_tex.0.get() as u64);
        if !import_ok {
            crate::gpu::gl::delete_texture(gl, tex);
            crate::gpu::angle::destroy_metal_image(image);
            return None;
        }
        let fbo = match crate::gpu::gl::create_framebuffer(gl, tex, width, height) {
            Some(f) => f,
            None => {
                crate::gpu::gl::delete_texture(gl, tex);
                crate::gpu::angle::destroy_metal_image(image);
                return None;
            }
        };
        Some(MetalGlBacking {
            tex,
            fbo,
            metal: metal_tex,
            image,
        })
    }
}

#[derive(Clone)]
struct ClientGlState {
    caps: Vec<(u32, bool)>,
    front_face: u32,
    cull_face: u32,
    depth_func: u32,
    depth_mask: bool,
    color_mask: [bool; 4],
    blend_equation: (u32, u32),
    blend_func: (u32, u32, u32, u32),
    blend_color: [f32; 4],
    stencil_func: (u32, i32, u32),
    stencil_op: (u32, u32, u32),
    stencil_mask: u32,
    polygon_offset: (f32, f32),
    clear_color: [f32; 4],
    clear_depth: f32,
    clear_stencil: i32,
    active_unit: u32,
    tex_binds: Vec<(u32, u32, u32)>,
    rb_binds: Vec<(u32, u32)>,
    array_buffer: Option<u32>,
    cur_vao: Option<u32>,
    cur_element: Option<u32>,
    cur_program_key: Option<String>,
    viewport: Option<[i32; 4]>,
    scissor: Option<[i32; 4]>,
}

const DEFAULT_CAPS: [(u32, bool); 9] = [
    (glow::BLEND, false),
    (glow::CULL_FACE, false),
    (glow::DEPTH_TEST, false),
    (glow::DITHER, true),
    (glow::POLYGON_OFFSET_FILL, false),
    (glow::SCISSOR_TEST, false),
    (glow::STENCIL_TEST, false),
    (glow::SAMPLE_ALPHA_TO_COVERAGE, false),
    (glow::SAMPLE_COVERAGE, false),
];

impl Default for ClientGlState {
    fn default() -> Self {
        Self {
            caps: DEFAULT_CAPS.to_vec(),
            front_face: glow::CCW,
            cull_face: glow::BACK,
            depth_func: glow::LESS,
            depth_mask: true,
            color_mask: [true; 4],
            blend_equation: (glow::FUNC_ADD, glow::FUNC_ADD),
            blend_func: (glow::ONE, glow::ZERO, glow::ONE, glow::ZERO),
            blend_color: [0.0; 4],
            stencil_func: (glow::ALWAYS, 0, 0xFFFF_FFFF),
            stencil_op: (glow::KEEP, glow::KEEP, glow::KEEP),
            stencil_mask: 0xFFFF_FFFF,
            polygon_offset: (0.0, 0.0),
            clear_color: [0.0; 4],
            clear_depth: 1.0,
            clear_stencil: 0,
            viewport: None,
            scissor: None,
            active_unit: 0,
            tex_binds: Vec::new(),
            rb_binds: Vec::new(),
            array_buffer: None,
            cur_vao: None,
            cur_element: None,
            cur_program_key: None,
        }
    }
}

impl ClientGlState {
    fn upsert_cap(&mut self, cap: u32, on: bool) {
        if let Some(slot) = self.caps.iter_mut().find(|(c, _)| *c == cap) {
            slot.1 = on;
        } else {
            self.caps.push((cap, on));
        }
    }
}

impl GpuStreamExecutor {
    fn bound_texture(&self, target: u32) -> Option<u32> {
        let binding_target = texture_bind_target(target);
        self.client
            .tex_binds
            .iter()
            .rev()
            .find(|(u, t, _)| *u == self.client.active_unit && *t == binding_target)
            .map(|(_, _, h)| *h)
    }

    fn client_bound_texture(&self, target: u16, label: &str) -> Result<glow::NativeTexture> {
        self.bound_texture(target as u32)
            .and_then(|th| self.obj_textures.get(&th).copied())
            .ok_or_else(|| anyhow!("{label} 无客户端绑定纹理"))
    }

    fn bound_buffer(&self, target: u32) -> Option<u32> {
        if target == glow::ARRAY_BUFFER {
            self.client.array_buffer
        } else {
            self.client.cur_element
        }
    }

    fn bound_renderbuffer(&self, target: u32) -> Option<u32> {
        self.client
            .rb_binds
            .iter()
            .rev()
            .find(|(t, _)| *t == target)
            .map(|(_, h)| *h)
    }
}

fn flip_rows_vertical(bytes: &mut [u8], height: u32) {
    let h = height as usize;
    if h <= 1 || bytes.is_empty() {
        return;
    }
    let row = bytes.len() / h;
    if row == 0 {
        return;
    }
    let mut tmp = vec![0u8; row];
    for i in 0..h / 2 {
        let top = i * row;
        let bottom = (h - 1 - i) * row;
        tmp.copy_from_slice(&bytes[top..top + row]);
        bytes.copy_within(bottom..bottom + row, top);
        bytes[bottom..bottom + row].copy_from_slice(&tmp);
    }
}

fn texture_bind_target(target: u32) -> u32 {
    if (glow::TEXTURE_CUBE_MAP_POSITIVE_X..=glow::TEXTURE_CUBE_MAP_NEGATIVE_Z).contains(&target) {
        glow::TEXTURE_CUBE_MAP
    } else {
        target
    }
}

struct ProgramEntry {
    program: glow::Program,
    attrib_names: Vec<String>,
    attrib_loc: HashMap<String, Option<u32>>,
    uniform_loc: HashMap<String, Option<glow::UniformLocation>>,
    uniform_types: HashMap<String, u32>,
}

impl GpuStreamExecutor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn execute(
        &mut self,
        gl: &Arc<glow::Context>,
        section: &GpuSection,
        plan: &mut FrameMediaPlan,
        textures: Option<&crate::gpu::TextureRegistry>,
        discard: bool,
    ) -> Result<Vec<StreamOutput>> {
        let mut outputs = Vec::new();
        self.out_pending.clear();
        if section.streams.is_empty() {
            return Ok(outputs);
        }
        self.probe = if opencat_core::env::flag("OC_FRAME_TIMING") {
            Some(GpuProbe::default())
        } else {
            None
        };
        for stream in &section.streams {
            let key = stream.target_id.clone();
            let mut saved = self.clients.remove(&key).unwrap_or_default();
            std::mem::swap(&mut self.client, &mut saved);
            if let Some(pr) = self.probe.as_mut() {
                pr.cur = StreamBuckets::default();
            }
            let out = self.execute_stream(gl, stream, plan, textures, discard);
            let updated = std::mem::replace(&mut self.client, saved);
            self.clients.insert(key, updated);
            let out = out?;
            outputs.extend(out);
            if let Some(pr) = self.probe.as_mut() {
                pr.streams.push((
                    stream.target_id.clone(),
                    stream.width,
                    stream.height,
                    pr.cur,
                ));
            }
        }
        let t_tail = self.probe.as_ref().map(|_| std::time::Instant::now());
        restore_default_state(self, gl);
        if let (Some(pr), Some(t0)) = (self.probe.as_mut(), t_tail) {
            pr.tail_ns = t0.elapsed().as_nanos() as u64;
        }
        Ok(outputs)
    }

    pub fn recycle(&mut self, outputs: Vec<StreamOutput>) {
        for (key, out) in self.out_pending.drain(..).zip(outputs) {
            self.out_pool.insert(key, out);
        }
    }

    fn pooled_output(
        &mut self,
        gl: &Arc<glow::Context>,
        stream: &GpuStream,
    ) -> Result<(crate::gpu::NativeTexture, u32)> {
        match self.out_pool.remove(&stream.target_id) {
            Some(out) if out.width == stream.width && out.height == stream.height => {
                Ok((out.tex, out.fbo))
            }
            Some(out) => {
                crate::gpu::gl::delete_framebuffer(gl, out.fbo);
                crate::gpu::gl::delete_texture(gl, out.tex);
                stream_output(gl, stream)
            }
            None => stream_output(gl, stream),
        }
    }

    fn execute_stream(
        &mut self,
        gl: &Arc<glow::Context>,
        stream: &GpuStream,
        plan: &mut FrameMediaPlan,
        textures: Option<&crate::gpu::TextureRegistry>,
        discard: bool,
    ) -> Result<Vec<StreamOutput>> {
        let ops = &stream.ops.ops;
        let bytes: &[u8] = &stream.ops.bytes;
        let ranges: &[opencat_core::ir::draw_types::TableRange] = &stream.ops.byte_ranges;

        let t_rs = self.probe.as_ref().map(|_| std::time::Instant::now());
        restore_default_state(self, gl);
        if let (Some(pr), Some(t0)) = (self.probe.as_mut(), t_rs) {
            pr.cur.state.0 += t0.elapsed().as_nanos() as u64;
            pr.cur.state.1 += 1;
        }

        #[cfg(target_os = "macos")]
        let in_plan = plan
            .generated_images
            .iter()
            .any(|e| e.id == stream.image_id);
        #[cfg(target_os = "macos")]
        let metal_backing = if self.metal_handoff_allowed() && in_plan {
            self.create_metal_gl_output(gl, stream.width, stream.height)
        } else {
            None
        };
        #[cfg(target_os = "macos")]
        let (out_tex, out_fbo) = match metal_backing.as_ref() {
            Some(b) => (b.tex, b.fbo),
            None => self.pooled_output(gl, stream)?,
        };
        #[cfg(not(target_os = "macos"))]
        let (out_tex, out_fbo) = self.pooled_output(gl, stream)?;
        self.stream_out_fbo = out_fbo;

        unsafe {
            gl.bind_framebuffer(
                glow::FRAMEBUFFER,
                Some(glow::NativeFramebuffer(
                    std::num::NonZeroU32::new(out_fbo).unwrap(),
                )),
            );
        }

        let full = [0, 0, stream.width as i32, stream.height as i32];
        let vp = self.client.viewport.unwrap_or(full);
        let sc = self.client.scissor.unwrap_or(full);
        unsafe {
            gl.viewport(vp[0], vp[1], vp[2], vp[3]);
            gl.scissor(sc[0], sc[1], sc[2], sc[3]);
        }

        let trace = opencat_core::env::value("OC_TRACE_GL")
            .map(|v| v == stream.target_id)
            .unwrap_or(false);
        if trace {
            eprintln!("[gl] ===== stream {}", stream.target_id);
        }
        if opencat_core::env::flag("OC_DEBUG_CLEAN_STATE") {
            unsafe {
                gl.disable(glow::CULL_FACE);
                gl.disable(glow::DEPTH_TEST);
                gl.disable(glow::BLEND);
                gl.disable(glow::STENCIL_TEST);
                gl.disable(glow::SCISSOR_TEST);
            }
        }
        let mut r = Replay {
            gl,
            ops,
            bytes,
            ranges,
            trace,
            discard,
            draw_fb_is_output: true,
            target: stream.target_id.clone(),
            probe: self.probe.as_ref().map(|_| StreamBuckets::default()),
        };
        let st = r.run(self)?;
        if let (Some(pr), Some(bp)) = (self.probe.as_mut(), r.probe.take()) {
            pr.cur.merge(&bp);
        }
        if opencat_core::env::flag("OC_DETACH_FBO") {
            unsafe {
                gl.bind_framebuffer(
                    glow::FRAMEBUFFER,
                    Some(glow::NativeFramebuffer(
                        std::num::NonZeroU32::new(out_fbo).unwrap(),
                    )),
                );
                gl.framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    None,
                    0,
                );
                gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            }
        }
        if opencat_core::env::flag("OC_DEBUG_FILL_RED") {
            unsafe {
                gl.bind_framebuffer(
                    glow::FRAMEBUFFER,
                    Some(glow::NativeFramebuffer(
                        std::num::NonZeroU32::new(out_fbo).unwrap(),
                    )),
                );
                gl.clear_color(1.0, 0.0, 0.0, 1.0);
                gl.clear(glow::COLOR_BUFFER_BIT);
                gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            }
        }

        let Some(entry) = plan
            .generated_images
            .iter_mut()
            .find(|e| e.id == stream.image_id)
        else {
            if trace {
                eprintln!(
                    "       [gl] 占位不在 plan: image_id={:?} 现存={:?}",
                    stream.image_id,
                    plan.generated_images
                        .iter()
                        .map(|e| format!("{:?}", e.id))
                        .collect::<Vec<_>>()
                );
            }
            #[cfg(target_os = "macos")]
            if let Some(b) = &metal_backing {
                destroy_metal_gl_output(gl, b.tex, b.fbo, b.image);
                let _ = st;
                return Ok(Vec::new());
            }
            self.out_pool.insert(
                stream.target_id.clone(),
                StreamOutput {
                    tex: out_tex,
                    fbo: out_fbo,
                    width: stream.width,
                    height: stream.height,
                },
            );
            let _ = st;
            return Ok(Vec::new());
        };

        let mut outputs = Vec::new();
        let textures = textures.filter(|_| !opencat_core::env::flag("OC_FORCE_CPU_STREAM"));
        if let Some(textures) = textures {
            let native = crate::gpu::NativeTexture::from_raw(out_tex.raw());
            let token = textures.publish(native, Box::new(()));
            entry.rgba = Arc::from(Vec::new());
            if opencat_core::env::flag("OC_TRACE_DRAW") {
                eprintln!(
                    "[stream] 回填 {:?} {}x{} token={}",
                    entry.id,
                    entry.width,
                    entry.height,
                    token.raw()
                );
            }
            entry.gpu =
                Some(opencat_core::ir::generated_image::GpuImageHandle { token: token.raw() });
            self.out_pending.push(stream.target_id.clone());
            outputs.push(StreamOutput {
                tex: native,
                fbo: out_fbo,
                width: stream.width,
                height: stream.height,
            });
            if let Some(dir) = opencat_core::env::value("OC_DUMP_STREAM_OUTPUT") {
                let rgba =
                    readback_sync(gl, out_fbo, stream.width, stream.height, None)?;
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::fs::write(
                    std::path::Path::new(&dir)
                        .join(format!("f{}-{}.rgba", stream.image_id.0, stream.target_id)),
                    &rgba,
                );
            }
        } else {
            #[cfg(target_os = "macos")]
            if let Some(b) = metal_backing {
                let timing = opencat_core::env::flag("OC_FRAME_TIMING");
                use foreign_types::ForeignType;
                let sink: &mut crate::gpu::metal::MetalStreamSink =
                    unsafe { &mut *self.metal_sink.unwrap() };
                let tex_ptr = ForeignType::as_ptr(&b.metal) as *const std::ffi::c_void;
                let (m_tex, m_fbo, m_image) = (b.tex, b.fbo, b.image);
                let handed = crate::gpu::metal::borrow_metal_texture(
                    sink,
                    tex_ptr,
                    stream.width,
                    stream.height,
                    skia_safe::ColorType::BGRA8888,
                    skia_safe::AlphaType::Unpremul,
                    skia_safe::gpu::SurfaceOrigin::BottomLeft,
                    Box::new(b.metal),
                );
                match handed {
                    Ok(token) => {
                        if timing {
                            eprintln!(
                                "[metal-handoff] gl mode=direct target={} size={}x{} token={token}",
                                stream.target_id, stream.width, stream.height
                            );
                        }
                        entry.rgba = Arc::from(Vec::new());
                        entry.gpu =
                            Some(opencat_core::ir::generated_image::GpuImageHandle { token });
                    }
                    Err(reason) => {
                        if timing {
                            eprintln!(
                                "[metal-handoff] gl mode=readback target={} size={}x{} reason={reason}",
                                stream.target_id, stream.width, stream.height
                            );
                        }
                        let t_rb = self.probe.as_ref().map(|_| std::time::Instant::now());
                        let mut flip_ns = self.probe.as_ref().map(|_| 0u64);
                        let rgba = readback_sync(
                            gl,
                            m_fbo,
                            stream.width,
                            stream.height,
                            flip_ns.as_mut(),
                        )?;
                        if let (Some(pr), Some(t0)) = (self.probe.as_mut(), t_rb) {
                            pr.cur.readback.0 += t0.elapsed().as_nanos() as u64;
                            pr.cur.readback.1 += 1;
                            if let Some(f) = flip_ns {
                                pr.cur.flip.0 += f;
                                pr.cur.flip.1 += 1;
                            }
                        }
                        entry.rgba = Arc::from(rgba);
                        entry.gpu = None;
                    }
                }
                destroy_metal_gl_output(gl, m_tex, m_fbo, m_image);
                return Ok(outputs);
            }
            if discard {
                entry.rgba = Arc::from(Vec::new());
                entry.gpu = None;
            } else {
                let t_rb = self.probe.as_ref().map(|_| std::time::Instant::now());
                let mut flip_ns = self.probe.as_ref().map(|_| 0u64);
                let rgba = readback_sync(
                    gl,
                    out_fbo,
                    stream.width,
                    stream.height,
                    flip_ns.as_mut(),
                )?;
                if let (Some(pr), Some(t0)) = (self.probe.as_mut(), t_rb) {
                    pr.cur.readback.0 += t0.elapsed().as_nanos() as u64;
                    pr.cur.readback.1 += 1;
                    if let Some(f) = flip_ns {
                        pr.cur.flip.0 += f;
                        pr.cur.flip.1 += 1;
                    }
                }
                if let Some(dir) = opencat_core::env::value("OC_DUMP_STREAM_OUTPUT") {
                    let _ = std::fs::create_dir_all(&dir);
                    let _ = std::fs::write(
                        std::path::Path::new(&dir)
                            .join(format!("f{}-{}.rgba", stream.image_id.0, stream.target_id)),
                        &rgba,
                    );
                }
                entry.rgba = Arc::from(rgba);
                entry.gpu = None;
            }
            self.out_pool.insert(
                stream.target_id.clone(),
                StreamOutput {
                    tex: out_tex,
                    fbo: out_fbo,
                    width: stream.width,
                    height: stream.height,
                },
            );
        }
        let _ = st;
        Ok(outputs)
    }
}

fn stream_output(
    gl: &Arc<glow::Context>,
    stream: &GpuStream,
) -> Result<(crate::gpu::NativeTexture, u32)> {
    let out_tex = crate::gpu::gl::create_texture_rgba8(gl, stream.width, stream.height)
        .ok_or_else(|| anyhow!("gpu stream: 输出纹理创建失败"))?;
    let out_fbo = crate::gpu::gl::create_framebuffer(gl, out_tex, stream.width, stream.height)
        .ok_or_else(|| anyhow!("gpu stream: 输出 FBO 创建失败"))?;
    Ok((out_tex, out_fbo))
}

#[cfg(target_os = "macos")]
struct MetalGlBacking {
    tex: crate::gpu::NativeTexture,
    fbo: u32,
    metal: metal::Texture,
    image: *mut std::ffi::c_void,
}

#[cfg(target_os = "macos")]
fn destroy_metal_gl_output(
    gl: &Arc<glow::Context>,
    tex: crate::gpu::NativeTexture,
    fbo: u32,
    image: *mut std::ffi::c_void,
) {
    crate::gpu::gl::delete_framebuffer(gl, fbo);
    crate::gpu::gl::delete_texture(gl, tex);
    crate::gpu::angle::destroy_metal_image(image);
}

fn desktop_buffer_target(target: u32) -> u32 {
    match target {
        0x8F36 | 0x8F37 => glow::ARRAY_BUFFER, // COPY_READ/WRITE_BUFFER
        v => v,
    }
}

impl GpuStreamExecutor {
    pub fn take_gpu_report(
        &mut self,
        gl_ms: f64,
        wgpu_ms: f64,
        total_streams: usize,
    ) -> Option<String> {
        let pr = self.probe.take()?;
        let mut agg = StreamBuckets::default();
        let mut out = String::new();
        for (i, (t, w, h, b)) in pr.streams.iter().enumerate() {
            out.push_str(&format!(
                "[gpu-stream] s{} {} {}x{} {}\n",
                i,
                t,
                w,
                h,
                b.line()
            ));
            agg.merge(b);
        }
        agg.state.0 += pr.tail_ns;
        out.push_str(&format!(
            "[gpu-stream] streams={} gl_ms={:.1} wgpu_ms={:.1} {}",
            total_streams,
            gl_ms,
            wgpu_ms,
            agg.line()
        ));
        Some(out)
    }
}

fn restore_default_state(ex: &mut GpuStreamExecutor, gl: &Arc<glow::Context>) {
    unsafe {
        let vao = ex.client.cur_vao.and_then(|h| ex.obj_vaos.get(&h).copied());
        gl.bind_vertex_array(vao);
        if vao.is_none() {
            ex.client.cur_vao = None;
            ex.client.cur_element = None;
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, None);
        } else {
            let eh = ex
                .client
                .cur_vao
                .and_then(|v| ex.vao_element.get(&v).copied());
            ex.client.cur_element = eh;
            if let Some(h) = eh
                && let Some(buf) = ex.obj_buffers.get(&h)
            {
                gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(*buf));
            }
        }
        let program = ex
            .client
            .cur_program_key
            .as_ref()
            .and_then(|k| ex.program_cache.get(k));
        if program.is_none() {
            ex.client.cur_program_key = None;
        }
        gl.use_program(program.map(|e| e.program));
        let ab = ex
            .client
            .array_buffer
            .and_then(|h| ex.obj_buffers.get(&h).copied());
        if ab.is_none() {
            ex.client.array_buffer = None;
        }
        gl.bind_buffer(glow::ARRAY_BUFFER, ab);
        for unit in 0u32..8 {
            gl.active_texture(glow::TEXTURE0 + unit);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_sampler(glow::TEXTURE0 + unit, None);
        }
        ex.client
            .tex_binds
            .retain(|(_, _, h)| ex.obj_textures.contains_key(h));
        for (unit, target, h) in &ex.client.tex_binds {
            if *unit < 8
                && let Some(tex) = ex.obj_textures.get(h)
            {
                gl.active_texture(glow::TEXTURE0 + unit);
                gl.bind_texture(*target, Some(*tex));
            }
        }
        gl.active_texture(glow::TEXTURE0 + ex.client.active_unit);
        gl.bind_renderbuffer(glow::RENDERBUFFER, None);
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, None);
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, None);
        gl.draw_buffers(&[glow::BACK]);
        for (cap, on) in &ex.client.caps {
            if *on {
                gl.enable(*cap);
            } else {
                gl.disable(*cap);
            }
        }
        gl.front_face(ex.client.front_face);
        gl.cull_face(ex.client.cull_face);
        gl.depth_func(ex.client.depth_func);
        gl.depth_mask(ex.client.depth_mask);
        let cm = ex.client.color_mask;
        gl.color_mask(cm[0], cm[1], cm[2], cm[3]);
        let be = ex.client.blend_equation;
        gl.blend_equation_separate(be.0, be.1);
        let bf = ex.client.blend_func;
        gl.blend_func_separate(bf.0, bf.1, bf.2, bf.3);
        let bc = ex.client.blend_color;
        gl.blend_color(bc[0], bc[1], bc[2], bc[3]);
        let sf = ex.client.stencil_func;
        gl.stencil_func(sf.0, sf.1, sf.2);
        let so = ex.client.stencil_op;
        gl.stencil_op(so.0, so.1, so.2);
        gl.stencil_mask(ex.client.stencil_mask);
        let po = ex.client.polygon_offset;
        gl.polygon_offset(po.0, po.1);
        let cc = ex.client.clear_color;
        gl.clear_color(cc[0], cc[1], cc[2], cc[3]);
        gl.clear_depth_f32(ex.client.clear_depth);
        gl.clear_stencil(ex.client.clear_stencil);
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
        gl.pixel_store_i32(glow::PACK_ALIGNMENT, 4);
    }
}

fn readback_sync(
    gl: &Arc<glow::Context>,
    fbo: u32,
    width: u32,
    height: u32,
    mut flip_ns: Option<&mut u64>,
) -> Result<Vec<u8>> {
    use std::num::NonZeroU32;
    let mut rgba = vec![0u8; width as usize * height as usize * 4];
    unsafe {
        gl.bind_framebuffer(
            glow::READ_FRAMEBUFFER,
            Some(glow::NativeFramebuffer(NonZeroU32::new(fbo).unwrap())),
        );
        gl.read_pixels(
            0,
            0,
            width as i32,
            height as i32,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelPackData::Slice(&mut rgba),
        );
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, None);
    }
    let flip_t0 = flip_ns.as_ref().map(|_| std::time::Instant::now());
    let row = width as usize * 4;
    let mut out = vec![0u8; rgba.len()];
    for (y, dst) in out.chunks_mut(row).enumerate() {
        let src = (height as usize - 1 - y) * row;
        dst.copy_from_slice(&rgba[src..src + row]);
    }
    if let (Some(f), Some(t0)) = (flip_ns.as_deref_mut(), flip_t0) {
        *f = t0.elapsed().as_nanos() as u64;
    }
    Ok(out)
}


struct Replay<'a> {
    gl: &'a Arc<glow::Context>,
    ops: &'a [u8],
    bytes: &'a [u8],
    ranges: &'a [opencat_core::ir::draw_types::TableRange],
    trace: bool,
    discard: bool,
    draw_fb_is_output: bool,
    target: String,
    probe: Option<StreamBuckets>,
}

struct ReplayState {
    program: Option<glow::Program>,
    program_key: Option<String>,
}

impl<'a> Replay<'a> {
    fn run(&mut self, ex: &mut GpuStreamExecutor) -> Result<ReplayState> {
        let gl = self.gl;
        let mut state = ReplayState {
            program: ex
                .client
                .cur_program_key
                .as_ref()
                .and_then(|k| ex.program_cache.get(k))
                .map(|e| e.program),
            program_key: ex.client.cur_program_key.clone(),
        };

        let trace = self.trace;
        let mut p = 0usize;
        unsafe {
            while p < self.ops.len() {
                let opcode = self.ops[p];
                let start = p;
                p += 1;
                if trace {
                    let name = gl_opcode::NAMES
                        .iter()
                        .find(|(_, v)| *v == opcode)
                        .map(|(n, _)| *n)
                        .unwrap_or("UNKNOWN");
                    let arg = match opcode {
                        gl_opcode::PROGRAM_USE
                        | gl_opcode::PROGRAM_CREATE
                        | gl_opcode::PROGRAM_LINK
                        | gl_opcode::PROGRAM_DELETE => {
                            format!(
                                " pid={}",
                                u32::from_le_bytes(self.ops[p..p + 4].try_into().unwrap())
                            )
                        }
                        gl_opcode::SHADER_CREATE => format!(
                            " kind={} sid={}",
                            u16::from_le_bytes(self.ops[p..p + 2].try_into().unwrap()),
                            u32::from_le_bytes(self.ops[p + 2..p + 6].try_into().unwrap())
                        ),
                        _ => String::new(),
                    };
                    eprintln!("[gl] {start:>5} {name}{arg}");
                }
                let op_t0 = if self.probe.is_some() {
                    Some(std::time::Instant::now())
                } else {
                    None
                };
                match opcode {
                    gl_opcode::SHADER_CREATE => {
                        let ty = rd_u16(self.ops, &mut p) as u32;
                        let id = rd_u32(self.ops, &mut p);
                        ex.shader_stage.insert(id, ty);
                    }
                    gl_opcode::SHADER_SOURCE => {
                        let id = rd_u32(self.ops, &mut p);
                        let range = rd_u32(self.ops, &mut p);
                        let src = self.range_bytes(range)?.to_vec();
                        ex.shader_src.insert(id, src);
                    }
                    gl_opcode::COMPILE_SHADER => {
                        rd_u32(self.ops, &mut p);
                    }
                    gl_opcode::PROGRAM_CREATE => {
                        let pid = rd_u32(self.ops, &mut p);
                        ex.program_shaders.remove(&pid);
                        ex.program_key_by_pid.remove(&pid);
                        ex.program_attrib_binds.remove(&pid);
                    }
                    gl_opcode::PROGRAM_ATTACH => {
                        let pid = rd_u32(self.ops, &mut p);
                        let sid = rd_u32(self.ops, &mut p);
                        let slot = ex.program_shaders.entry(pid).or_default();
                        if ex.shader_stage.get(&sid) == Some(&0x8B31) {
                            slot.0 = Some(sid);
                        } else {
                            slot.1 = Some(sid);
                        }
                    }
                    gl_opcode::PROGRAM_LINK => {
                        rd_u32(self.ops, &mut p);
                    }
                    gl_opcode::PROGRAM_USE => {
                        let pid = rd_u32(self.ops, &mut p);
                        if pid == NULL_HANDLE {
                            state.program = None;
                            state.program_key = None;
                            ex.client.cur_program_key = None;
                            gl.use_program(None);
                        } else {
                            let key = ex.program_key_for(gl, pid)?;
                            let entry = ex
                                .program_cache
                                .get(&key)
                                .ok_or_else(|| anyhow!("program {pid} 缓存缺失"))?;
                            state.program = Some(entry.program);
                            state.program_key = Some(key.clone());
                            ex.client.cur_program_key = Some(key);
                            gl.use_program(Some(entry.program));
                        }
                    }
                    gl_opcode::SHADER_DELETE => {
                        let _ = rd_u32(self.ops, &mut p);
                    }
                    gl_opcode::PROGRAM_DELETE => {
                        let pid = rd_u32(self.ops, &mut p);
                        ex.program_shaders.remove(&pid);
                        ex.program_key_by_pid.remove(&pid);
                        ex.program_attrib_binds.remove(&pid);
                    }
                    gl_opcode::BUFFER_DELETE => {
                        let h = rd_u32(self.ops, &mut p);
                        if let Some(buf) = ex.obj_buffers.remove(&h) {
                            gl.delete_buffer(buf);
                        }
                    }
                    gl_opcode::VAO_DELETE => {
                        let h = rd_u32(self.ops, &mut p);
                        if let Some(vao) = ex.obj_vaos.remove(&h) {
                            gl.delete_vertex_array(vao);
                        }
                        if ex.client.cur_vao == Some(h) {
                            ex.client.cur_vao = None;
                            ex.client.cur_element = None;
                        }
                        ex.vao_element.remove(&h);
                    }
                    gl_opcode::TEXTURE_DELETE => {
                        let h = rd_u32(self.ops, &mut p);
                        if let Some(tex) = ex.obj_textures.remove(&h) {
                            gl.delete_texture(tex);
                        }
                        ex.texture_cache.retain(|(th, _, _), _| *th != h);
                        ex.client.tex_binds.retain(|(_, _, th)| *th != h);
                    }
                    gl_opcode::FRAMEBUFFER_DELETE => {
                        let h = rd_u32(self.ops, &mut p);
                        if let Some(fbo) = ex.obj_fbos.remove(&h) {
                            gl.delete_framebuffer(fbo);
                        }
                    }
                    gl_opcode::BUFFER_CREATE => {
                        let handle = rd_u32(self.ops, &mut p);
                        ex.obj_buffers
                            .entry(handle)
                            .or_insert_with(|| gl.create_buffer().expect("create_buffer"));
                    }
                    gl_opcode::BUFFER_BIND => {
                        let target = rd_u16(self.ops, &mut p);
                        let handle = rd_u32(self.ops, &mut p);
                        let dt = desktop_buffer_target(target as u32);
                        let buf = if handle == NULL_HANDLE {
                            ex.client.cur_element = None;
                            None
                        } else {
                            ex.client.cur_element = Some(handle);
                            if target as u32 == glow::ELEMENT_ARRAY_BUFFER
                                && let Some(v) = ex.client.cur_vao
                            {
                                ex.vao_element.insert(v, handle);
                            }
                            Some(
                                *ex.obj_buffers
                                    .entry(handle)
                                    .or_insert_with(|| gl.create_buffer().expect("create_buffer")),
                            )
                        };
                        if target as u32 == glow::ARRAY_BUFFER {
                            ex.client.array_buffer = (handle != NULL_HANDLE).then_some(handle);
                        }
                        gl.bind_buffer(dt, buf);
                    }
                    gl_opcode::BUFFER_DATA => {
                        let target = rd_u16(self.ops, &mut p);
                        let usage = rd_u16(self.ops, &mut p);
                        let range = rd_u32(self.ops, &mut p);
                        let data = self.range_bytes(range)?;
                        if trace {
                            let head: Vec<f32> = data
                                .chunks_exact(4)
                                .take(6)
                                .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                                .collect();
                            eprintln!(
                                "       bufferData target={target} len={} head={head:?}",
                                data.len()
                            );
                        }
                        let buf = ex
                            .bound_buffer(target as u32)
                            .and_then(|h| ex.obj_buffers.get(&h).copied())
                            .ok_or_else(|| anyhow!("BUFFER_DATA 无客户端绑定 buffer"))?;
                        gl.bind_buffer(desktop_buffer_target(target as u32), Some(buf));
                        gl.buffer_data_u8_slice(
                            desktop_buffer_target(target as u32),
                            data,
                            usage as u32,
                        );
                    }
                    gl_opcode::BUFFER_DATA_NULL => {
                        let target = rd_u16(self.ops, &mut p);
                        let usage = rd_u16(self.ops, &mut p);
                        let size = rd_u32(self.ops, &mut p);
                        let buf = ex
                            .bound_buffer(target as u32)
                            .and_then(|h| ex.obj_buffers.get(&h).copied())
                            .ok_or_else(|| anyhow!("BUFFER_DATA_NULL 无客户端绑定 buffer"))?;
                        gl.bind_buffer(desktop_buffer_target(target as u32), Some(buf));
                        gl.buffer_data_size(
                            desktop_buffer_target(target as u32),
                            size as i32,
                            usage as u32,
                        );
                    }
                    gl_opcode::VAO_CREATE => {
                        let handle = rd_u32(self.ops, &mut p);
                        ex.obj_vaos.entry(handle).or_insert_with(|| {
                            gl.create_vertex_array().expect("create_vertex_array")
                        });
                    }
                    gl_opcode::VAO_BIND => {
                        let handle = rd_u32(self.ops, &mut p);
                        let vao = if handle == NULL_HANDLE {
                            None
                        } else {
                            Some(*ex.obj_vaos.entry(handle).or_insert_with(|| {
                                gl.create_vertex_array().expect("create_vertex_array")
                            }))
                        };
                        ex.client.cur_vao = if handle == NULL_HANDLE {
                            None
                        } else {
                            Some(handle)
                        };
                        gl.bind_vertex_array(vao);
                        if let Some(eh) = ex.vao_element.get(&handle).copied() {
                            if let Some(buf) = ex.obj_buffers.get(&eh) {
                                gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(*buf));
                            }
                        }
                    }
                    gl_opcode::ATTRIB_ENABLE => {
                        let name_range = rd_u32(self.ops, &mut p);
                        let loc = self.attrib_loc(ex, &state, name_range)?;
                        if trace {
                            let name = self.range_str(name_range).unwrap_or("?");
                            eprintln!("       attribEnable {name} loc={loc:?}");
                        }
                        if let Some(loc) = loc {
                            gl.enable_vertex_attrib_array(loc);
                        }
                    }
                    gl_opcode::ATTRIB_DISABLE => {
                        let name_range = rd_u32(self.ops, &mut p);
                        if let Some(loc) = self.attrib_loc(ex, &state, name_range)? {
                            gl.disable_vertex_attrib_array(loc);
                        }
                    }
                    gl_opcode::ATTRIB_POINTER => {
                        let name_range = rd_u32(self.ops, &mut p);
                        let size = rd_u8(self.ops, &mut p);
                        let ty = rd_u16(self.ops, &mut p);
                        let normalized = rd_u8(self.ops, &mut p);
                        let stride = rd_u32(self.ops, &mut p);
                        let offset = rd_u32(self.ops, &mut p);
                        let loc = self.attrib_loc(ex, &state, name_range)?;
                        if trace {
                            let name = self.range_str(name_range).unwrap_or("?");
                            eprintln!(
                                "       attribPointer {name} loc={loc:?} size={size} ty={ty} stride={stride} off={offset}"
                            );
                        }
                        if let Some(loc) = loc {
                            gl.vertex_attrib_pointer_f32(
                                loc,
                                size as i32,
                                ty as u32,
                                normalized != 0,
                                stride as i32,
                                offset as i32,
                            );
                        }
                    }
                    gl_opcode::ATTRIB_DIVISOR => {
                        let name_range = rd_u32(self.ops, &mut p);
                        let divisor = rd_u32(self.ops, &mut p);
                        if let Some(loc) = self.attrib_loc(ex, &state, name_range)? {
                            gl.vertex_attrib_divisor(loc, divisor);
                        }
                    }
                    gl_opcode::UNIFORM_1F => {
                        let range = rd_u32(self.ops, &mut p);
                        let x = rd_f32(self.ops, &mut p);
                        if trace {
                            let name = self.range_str(range).unwrap_or("?");
                            eprintln!("       uniform1f {name} = {x}");
                        }
                        gl.uniform_1_f32(self.uniform_loc(ex, &state, range)?.as_ref(), x);
                    }
                    gl_opcode::UNIFORM_2F => {
                        let range = rd_u32(self.ops, &mut p);
                        let x = rd_f32(self.ops, &mut p);
                        let y = rd_f32(self.ops, &mut p);
                        gl.uniform_2_f32(self.uniform_loc(ex, &state, range)?.as_ref(), x, y);
                    }
                    gl_opcode::UNIFORM_3F => {
                        let range = rd_u32(self.ops, &mut p);
                        let x = rd_f32(self.ops, &mut p);
                        let y = rd_f32(self.ops, &mut p);
                        let z = rd_f32(self.ops, &mut p);
                        gl.uniform_3_f32(self.uniform_loc(ex, &state, range)?.as_ref(), x, y, z);
                    }
                    gl_opcode::UNIFORM_4F => {
                        let range = rd_u32(self.ops, &mut p);
                        let x = rd_f32(self.ops, &mut p);
                        let y = rd_f32(self.ops, &mut p);
                        let z = rd_f32(self.ops, &mut p);
                        let w = rd_f32(self.ops, &mut p);
                        gl.uniform_4_f32(self.uniform_loc(ex, &state, range)?.as_ref(), x, y, z, w);
                    }
                    gl_opcode::UNIFORM_1I => {
                        let range = rd_u32(self.ops, &mut p);
                        let v = rd_i32(self.ops, &mut p);
                        gl.uniform_1_i32(self.uniform_loc(ex, &state, range)?.as_ref(), v);
                    }
                    gl_opcode::UNIFORM_NF => {
                        let range = rd_u32(self.ops, &mut p);
                        let count = rd_u32(self.ops, &mut p);
                        let data = self.tail_f32(&mut p, count)?;
                        let loc = self.uniform_loc(ex, &state, range)?;
                        match self.uniform_type(ex, &state, range)? {
                            Some(glow::FLOAT_VEC2) => gl.uniform_2_f32_slice(loc.as_ref(), &data),
                            Some(glow::FLOAT_VEC3) => gl.uniform_3_f32_slice(loc.as_ref(), &data),
                            Some(glow::FLOAT_VEC4) => gl.uniform_4_f32_slice(loc.as_ref(), &data),
                            _ => gl.uniform_1_f32_slice(loc.as_ref(), &data),
                        }
                    }
                    gl_opcode::UNIFORM_NI => {
                        let range = rd_u32(self.ops, &mut p);
                        let count = rd_u32(self.ops, &mut p);
                        let data = self.tail_i32(&mut p, count)?;
                        let loc = self.uniform_loc(ex, &state, range)?;
                        match self.uniform_type(ex, &state, range)? {
                            Some(glow::INT_VEC2 | glow::BOOL_VEC2) => {
                                gl.uniform_2_i32_slice(loc.as_ref(), &data)
                            }
                            Some(glow::INT_VEC3 | glow::BOOL_VEC3) => {
                                gl.uniform_3_i32_slice(loc.as_ref(), &data)
                            }
                            Some(glow::INT_VEC4 | glow::BOOL_VEC4) => {
                                gl.uniform_4_i32_slice(loc.as_ref(), &data)
                            }
                            _ => gl.uniform_1_i32_slice(loc.as_ref(), &data),
                        }
                    }
                    gl_opcode::UNIFORM_MATRIX_4F => {
                        let range = rd_u32(self.ops, &mut p);
                        let count = rd_u32(self.ops, &mut p);
                        let order = rd_u8(self.ops, &mut p);
                        let n = (count * order as u32 * order as u32) as usize;
                        let data = self.tail_f32(&mut p, n as u32)?;
                        let loc = self.uniform_loc(ex, &state, range)?;
                        match order {
                            2 => gl.uniform_matrix_2_f32_slice(loc.as_ref(), false, &data),
                            3 => gl.uniform_matrix_3_f32_slice(loc.as_ref(), false, &data),
                            _ => gl.uniform_matrix_4_f32_slice(loc.as_ref(), false, &data),
                        }
                    }
                    gl_opcode::TEXTURE_CREATE => {
                        let handle = rd_u32(self.ops, &mut p);
                        ex.obj_textures
                            .entry(handle)
                            .or_insert_with(|| gl.create_texture().expect("create_texture"));
                    }
                    gl_opcode::TEXTURE_ACTIVE => {
                        let unit = rd_u8(self.ops, &mut p);
                        ex.client.active_unit = unit as u32;
                        gl.active_texture(glow::TEXTURE0 + unit as u32);
                    }
                    gl_opcode::TEXTURE_BIND => {
                        let target = rd_u16(self.ops, &mut p);
                        let handle = rd_u32(self.ops, &mut p);
                        let tex =
                            if handle == NULL_HANDLE {
                                None
                            } else {
                                Some(*ex.obj_textures.entry(handle).or_insert_with(|| {
                                    gl.create_texture().expect("create_texture")
                                }))
                            };
                        let bind = (ex.client.active_unit, target as u32, handle);
                        ex.client
                            .tex_binds
                            .retain(|b| b.0 != bind.0 || b.1 != bind.1);
                        if handle != NULL_HANDLE {
                            ex.client.tex_binds.push(bind);
                        }
                        gl.bind_texture(target as u32, tex);
                    }
                    gl_opcode::TEX_PARAM_I => {
                        let target = rd_u16(self.ops, &mut p);
                        let pname = rd_u16(self.ops, &mut p);
                        let value = rd_i32(self.ops, &mut p);
                        gl.tex_parameter_i32(target as u32, pname as u32, value);
                    }
                    gl_opcode::TEX_PARAM_F => {
                        let target = rd_u16(self.ops, &mut p);
                        let pname = rd_u16(self.ops, &mut p);
                        let value = rd_f32(self.ops, &mut p);
                        gl.tex_parameter_f32(target as u32, pname as u32, value);
                    }
                    gl_opcode::TEX_IMAGE_2D => {
                        let target = rd_u16(self.ops, &mut p);
                        let level = rd_u8(self.ops, &mut p) as i32;
                        let internal = rd_i32(self.ops, &mut p);
                        let w = rd_u32(self.ops, &mut p);
                        let h = rd_u32(self.ops, &mut p);
                        let format = rd_u16(self.ops, &mut p);
                        let ty = rd_u16(self.ops, &mut p);
                        let has_data = rd_u8(self.ops, &mut p);
                        let range = rd_u32(self.ops, &mut p);
                        if trace {
                            eprintln!(
                                "       texImage2D {w}x{h} has_data={has_data} range={range}"
                            );
                        }
                        let mut data = self.texture_bytes(has_data, range)?;
                        let tex = ex.client_bound_texture(target, "TEX_IMAGE_2D")?;
                        if ex.unpack_flip_y {
                            if let Some(bytes) = data.as_mut() {
                                flip_rows_vertical(bytes, h);
                            }
                        }
                        let mut internal = internal;
                        let mut format = format;
                        let mut expanded = expand_unsized_upload(
                            internal,
                            format as u32,
                            ty as u32,
                            data.as_deref(),
                            w,
                            h,
                            ex.unpack_alignment.max(0) as usize,
                        );
                        if let Some((nint, nfmt, bytes)) = expanded.take() {
                            internal = nint;
                            format = nfmt as u16;
                            data = Some(bytes);
                        }
                        let tex_handle = ex.bound_texture(target as u32).unwrap_or(0);
                        let slot = (tex_handle, target as u32, level);
                        let content_key = format!(
                            "{internal}|{w}x{h}|{format}|{ty}|{}",
                            hash_bytes(data.as_deref().unwrap_or(&[])),
                        );
                        if ex.texture_cache.get(&slot) != Some(&content_key) {
                            gl.bind_texture(texture_bind_target(target as u32), Some(tex));
                            gl.tex_image_2d(
                                target as u32,
                                level,
                                internal,
                                w as i32,
                                h as i32,
                                0,
                                format as u32,
                                ty as u32,
                                data.as_deref(),
                            );
                            if level == 0 {
                                gl.tex_parameter_i32(
                                    texture_bind_target(target as u32),
                                    glow::TEXTURE_MAX_LEVEL,
                                    0,
                                );
                            }
                            ex.texture_cache.insert(slot, content_key);
                        }
                    }
                    gl_opcode::GENERATE_MIPMAP => {
                        let target = rd_u16(self.ops, &mut p);
                        gl.generate_mipmap(target as u32);
                    }
                    gl_opcode::PIXEL_STORE_I => {
                        let pname = rd_u16(self.ops, &mut p);
                        let value = rd_i32(self.ops, &mut p);
                        match pname as u32 {
                            0x9240 => ex.unpack_flip_y = value != 0,
                            0x9241 | 0x9243 => {}
                            0x0CF5 => {
                                ex.unpack_alignment = value;
                                gl.pixel_store_i32(pname as u32, value);
                            }
                            _ => gl.pixel_store_i32(pname as u32, value),
                        }
                    }
                    gl_opcode::DRAW_BUFFERS => {
                        let n = rd_u8(self.ops, &mut p) as usize;
                        let mut modes = [0u32; 8];
                        for m in modes.iter_mut().take(n) {
                            *m = match rd_u32(self.ops, &mut p) {
                                glow::BACK => glow::COLOR_ATTACHMENT0,
                                v => v,
                            };
                        }
                        gl.draw_buffers(&modes[..n]);
                    }
                    gl_opcode::FRAMEBUFFER_CREATE => {
                        let handle = rd_u32(self.ops, &mut p);
                        ex.obj_fbos.entry(handle).or_insert_with(|| {
                            gl.create_framebuffer().expect("create_framebuffer")
                        });
                    }
                    gl_opcode::BIND_FRAMEBUFFER => {
                        let target = rd_u16(self.ops, &mut p);
                        let handle = rd_u32(self.ops, &mut p);
                        let fbo = if handle == NULL_HANDLE {
                            Some(glow::NativeFramebuffer(
                                std::num::NonZeroU32::new(ex.stream_out_fbo).unwrap(),
                            ))
                        } else {
                            Some(*ex.obj_fbos.entry(handle).or_insert_with(|| {
                                gl.create_framebuffer().expect("create_framebuffer")
                            }))
                        };
                        gl.bind_framebuffer(target as u32, fbo);
                        if target as u32 == glow::FRAMEBUFFER
                            || target as u32 == glow::DRAW_FRAMEBUFFER
                        {
                            self.draw_fb_is_output = handle == NULL_HANDLE;
                        }
                    }
                    gl_opcode::FRAMEBUFFER_TEXTURE_2D => {
                        let target = rd_u16(self.ops, &mut p);
                        let attachment = rd_u16(self.ops, &mut p);
                        let textarget = rd_u16(self.ops, &mut p);
                        let handle = rd_u32(self.ops, &mut p);
                        let level = rd_i32(self.ops, &mut p);
                        let tex = if handle == NULL_HANDLE {
                            None
                        } else {
                            Some(
                                *ex.obj_textures
                                    .get(&handle)
                                    .ok_or_else(|| anyhow!("FBO 附着未知纹理 {handle}"))?,
                            )
                        };
                        gl.framebuffer_texture_2d(
                            target as u32,
                            attachment as u32,
                            textarget as u32,
                            tex,
                            level,
                        );
                    }
                    gl_opcode::VIEWPORT => {
                        let x = rd_i32(self.ops, &mut p);
                        let y = rd_i32(self.ops, &mut p);
                        let w = rd_i32(self.ops, &mut p);
                        let h = rd_i32(self.ops, &mut p);
                        ex.client.viewport = Some([x, y, w, h]);
                        gl.viewport(x, y, w, h);
                    }
                    gl_opcode::CLEAR_COLOR => {
                        let r = rd_f32(self.ops, &mut p);
                        let g = rd_f32(self.ops, &mut p);
                        let b = rd_f32(self.ops, &mut p);
                        let a = rd_f32(self.ops, &mut p);
                        ex.client.clear_color = [r, g, b, a];
                        gl.clear_color(r, g, b, a);
                    }
                    gl_opcode::CLEAR => {
                        let bits = rd_u8(self.ops, &mut p);
                        let mask = (if bits & 1 != 0 {
                            glow::COLOR_BUFFER_BIT
                        } else {
                            0
                        }) | (if bits & 2 != 0 {
                            glow::DEPTH_BUFFER_BIT
                        } else {
                            0
                        }) | (if bits & 4 != 0 {
                            glow::STENCIL_BUFFER_BIT
                        } else {
                            0
                        });
                        gl.clear(mask);
                    }
                    gl_opcode::ENABLE => {
                        let cap = rd_u16(self.ops, &mut p) as u32;
                        ex.client.upsert_cap(cap, true);
                        gl.enable(cap);
                    }
                    gl_opcode::DISABLE => {
                        let cap = rd_u16(self.ops, &mut p) as u32;
                        ex.client.upsert_cap(cap, false);
                        gl.disable(cap);
                    }
                    gl_opcode::DEPTH_FUNC => {
                        let f = rd_u16(self.ops, &mut p) as u32;
                        ex.client.depth_func = f;
                        gl.depth_func(f);
                    }
                    gl_opcode::DEPTH_MASK => {
                        let on = rd_u8(self.ops, &mut p) != 0;
                        ex.client.depth_mask = on;
                        gl.depth_mask(on);
                    }
                    gl_opcode::BLEND_FUNC => {
                        let src = rd_u16(self.ops, &mut p);
                        let dst = rd_u16(self.ops, &mut p);
                        ex.client.blend_func = (src as u32, dst as u32, src as u32, dst as u32);
                        gl.blend_func(src as u32, dst as u32);
                    }
                    gl_opcode::BLEND_FUNC_SEPARATE => {
                        let src_rgb = rd_u16(self.ops, &mut p);
                        let dst_rgb = rd_u16(self.ops, &mut p);
                        let src_a = rd_u16(self.ops, &mut p);
                        let dst_a = rd_u16(self.ops, &mut p);
                        ex.client.blend_func =
                            (src_rgb as u32, dst_rgb as u32, src_a as u32, dst_a as u32);
                        gl.blend_func_separate(
                            src_rgb as u32,
                            dst_rgb as u32,
                            src_a as u32,
                            dst_a as u32,
                        );
                    }
                    gl_opcode::BLEND_EQUATION_SEPARATE => {
                        let rgb = rd_u16(self.ops, &mut p);
                        let a = rd_u16(self.ops, &mut p);
                        ex.client.blend_equation = (rgb as u32, a as u32);
                        gl.blend_equation_separate(rgb as u32, a as u32);
                    }
                    gl_opcode::TEX_IMAGE_3D => {
                        let target = rd_u16(self.ops, &mut p);
                        let level = rd_u8(self.ops, &mut p) as i32;
                        let internal = rd_i32(self.ops, &mut p);
                        let w = rd_u32(self.ops, &mut p);
                        let h = rd_u32(self.ops, &mut p);
                        let d = rd_u32(self.ops, &mut p);
                        let format = rd_u16(self.ops, &mut p);
                        let ty = rd_u16(self.ops, &mut p);
                        let has_data = rd_u8(self.ops, &mut p);
                        let range = rd_u32(self.ops, &mut p);
                        let data = self.texture_bytes(has_data, range)?;
                        let tex = ex.client_bound_texture(target, "TEX_IMAGE_3D")?;
                        gl.bind_texture(target as u32, Some(tex));
                        gl.tex_image_3d(
                            target as u32,
                            level,
                            internal,
                            w as i32,
                            h as i32,
                            d as i32,
                            0,
                            format as u32,
                            ty as u32,
                            data.as_deref(),
                        );
                    }
                    gl_opcode::TEX_SUB_IMAGE_2D => {
                        let target = rd_u16(self.ops, &mut p);
                        let level = rd_u8(self.ops, &mut p) as i32;
                        let x = rd_i32(self.ops, &mut p);
                        let y = rd_i32(self.ops, &mut p);
                        let w = rd_u32(self.ops, &mut p);
                        let h = rd_u32(self.ops, &mut p);
                        let format = rd_u16(self.ops, &mut p);
                        let ty = rd_u16(self.ops, &mut p);
                        let has_data = rd_u8(self.ops, &mut p);
                        let range = rd_u32(self.ops, &mut p);
                        let mut data = self.texture_bytes(has_data, range)?;
                        let tex = ex.client_bound_texture(target, "TEX_SUB_IMAGE_2D")?;
                        if let Some(th) = ex.bound_texture(target as u32) {
                            ex.texture_cache.remove(&(th, target as u32, level));
                        }
                        if ex.unpack_flip_y {
                            if let Some(bytes) = data.as_mut() {
                                flip_rows_vertical(bytes, h);
                            }
                        }
                        let mut format = format;
                        if let Some((_nint, nfmt, bytes)) = expand_unsized_upload(
                            format as i32,
                            format as u32,
                            ty as u32,
                            data.as_deref(),
                            w,
                            h,
                            ex.unpack_alignment.max(0) as usize,
                        ) {
                            format = nfmt as u16;
                            data = Some(bytes);
                        }
                        gl.bind_texture(texture_bind_target(target as u32), Some(tex));
                        gl.tex_sub_image_2d(
                            target as u32,
                            level,
                            x,
                            y,
                            w as i32,
                            h as i32,
                            format as u32,
                            ty as u32,
                            if has_data != 0 {
                                glow::PixelUnpackData::Slice(data.as_deref().unwrap_or(&[]))
                            } else {
                                glow::PixelUnpackData::BufferOffset(0)
                            },
                        );
                    }
                    gl_opcode::RENDERBUFFER_CREATE => {
                        let handle = rd_u32(self.ops, &mut p);
                        ex.obj_renderbuffers.entry(handle).or_insert_with(|| {
                            gl.create_renderbuffer().expect("create_renderbuffer")
                        });
                    }
                    gl_opcode::BIND_RENDERBUFFER => {
                        let target = rd_u16(self.ops, &mut p);
                        let handle = rd_u32(self.ops, &mut p);
                        let rb = if handle == NULL_HANDLE {
                            None
                        } else {
                            Some(*ex.obj_renderbuffers.entry(handle).or_insert_with(|| {
                                gl.create_renderbuffer().expect("create_renderbuffer")
                            }))
                        };
                        if handle != NULL_HANDLE {
                            ex.client.rb_binds.retain(|(t, _)| *t != target as u32);
                            ex.client.rb_binds.push((target as u32, handle));
                        } else {
                            ex.client.rb_binds.retain(|(t, _)| *t != target as u32);
                        }
                        gl.bind_renderbuffer(target as u32, rb);
                    }
                    gl_opcode::RENDERBUFFER_STORAGE => {
                        let _handle = rd_u32(self.ops, &mut p);
                        let internal = rd_i32(self.ops, &mut p);
                        let w = rd_u32(self.ops, &mut p);
                        let h = rd_u32(self.ops, &mut p);
                        let _rb = ex
                            .bound_renderbuffer(glow::RENDERBUFFER)
                            .and_then(|rh| ex.obj_renderbuffers.get(&rh).copied())
                            .ok_or_else(|| anyhow!("RENDERBUFFER_STORAGE 无客户端绑定渲染缓冲"))?;
                        gl.renderbuffer_storage(
                            glow::RENDERBUFFER,
                            internal as u32,
                            w as i32,
                            h as i32,
                        );
                    }
                    gl_opcode::COLOR_MASK => {
                        let r = rd_u8(self.ops, &mut p);
                        let g = rd_u8(self.ops, &mut p);
                        let b = rd_u8(self.ops, &mut p);
                        let a = rd_u8(self.ops, &mut p);
                        ex.client.color_mask = [r != 0, g != 0, b != 0, a != 0];
                        gl.color_mask(r != 0, g != 0, b != 0, a != 0);
                    }
                    gl_opcode::UNIFORM_2I => {
                        let range = rd_u32(self.ops, &mut p);
                        let x = rd_i32(self.ops, &mut p);
                        let y = rd_i32(self.ops, &mut p);
                        let loc = self.uniform_loc(ex, &state, range)?;
                        gl.uniform_2_i32(loc.as_ref(), x, y);
                    }
                    gl_opcode::UNIFORM_3I => {
                        let range = rd_u32(self.ops, &mut p);
                        let x = rd_i32(self.ops, &mut p);
                        let y = rd_i32(self.ops, &mut p);
                        let z = rd_i32(self.ops, &mut p);
                        let loc = self.uniform_loc(ex, &state, range)?;
                        gl.uniform_3_i32(loc.as_ref(), x, y, z);
                    }
                    gl_opcode::UNIFORM_4I => {
                        let range = rd_u32(self.ops, &mut p);
                        let x = rd_i32(self.ops, &mut p);
                        let y = rd_i32(self.ops, &mut p);
                        let z = rd_i32(self.ops, &mut p);
                        let w = rd_i32(self.ops, &mut p);
                        let loc = self.uniform_loc(ex, &state, range)?;
                        gl.uniform_4_i32(loc.as_ref(), x, y, z, w);
                    }
                    gl_opcode::TEX_STORAGE_2D => {
                        let target = rd_u16(self.ops, &mut p);
                        let levels = rd_u8(self.ops, &mut p) as i32;
                        let internal = rd_i32(self.ops, &mut p);
                        let w = rd_u32(self.ops, &mut p);
                        let h = rd_u32(self.ops, &mut p);
                        gl.tex_storage_2d(
                            target as u32,
                            levels,
                            internal as u32,
                            w as i32,
                            h as i32,
                        );
                    }
                    gl_opcode::TEX_STORAGE_3D => {
                        let target = rd_u16(self.ops, &mut p);
                        let levels = rd_u8(self.ops, &mut p) as i32;
                        let internal = rd_i32(self.ops, &mut p);
                        let w = rd_u32(self.ops, &mut p);
                        let h = rd_u32(self.ops, &mut p);
                        let d = rd_u32(self.ops, &mut p);
                        gl.tex_storage_3d(
                            target as u32,
                            levels,
                            internal as u32,
                            w as i32,
                            h as i32,
                            d as i32,
                        );
                    }
                    gl_opcode::TEX_SUB_IMAGE_3D => {
                        let target = rd_u16(self.ops, &mut p);
                        let level = rd_u8(self.ops, &mut p) as i32;
                        let x = rd_i32(self.ops, &mut p);
                        let y = rd_i32(self.ops, &mut p);
                        let z = rd_i32(self.ops, &mut p);
                        let w = rd_u32(self.ops, &mut p);
                        let h = rd_u32(self.ops, &mut p);
                        let d = rd_u32(self.ops, &mut p);
                        let format = rd_u16(self.ops, &mut p);
                        let ty = rd_u16(self.ops, &mut p);
                        let has_data = rd_u8(self.ops, &mut p);
                        let range = rd_u32(self.ops, &mut p);
                        let data = self.texture_bytes(has_data, range)?;
                        let tex = ex.client_bound_texture(target, "TEX_SUB_IMAGE_3D")?;
                        gl.bind_texture(target as u32, Some(tex));
                        gl.tex_sub_image_3d(
                            target as u32,
                            level,
                            x,
                            y,
                            z,
                            w as i32,
                            h as i32,
                            d as i32,
                            format as u32,
                            ty as u32,
                            if has_data != 0 {
                                glow::PixelUnpackData::Slice(data.as_deref().unwrap_or(&[]))
                            } else {
                                glow::PixelUnpackData::BufferOffset(0)
                            },
                        );
                    }
                    gl_opcode::BIND_BUFFER_BASE => {
                        let target = rd_u16(self.ops, &mut p);
                        let index = rd_u32(self.ops, &mut p);
                        let handle = rd_u32(self.ops, &mut p);
                        let buf = if handle == NULL_HANDLE {
                            None
                        } else {
                            Some(
                                *ex.obj_buffers
                                    .entry(handle)
                                    .or_insert_with(|| gl.create_buffer().expect("create_buffer")),
                            )
                        };
                        gl.bind_buffer_base(target as u32, index, buf);
                    }
                    gl_opcode::DRAW_ARRAYS_INSTANCED => {
                        let mode = rd_u16(self.ops, &mut p);
                        let first = rd_i32(self.ops, &mut p);
                        let count = rd_i32(self.ops, &mut p);
                        let primcount = rd_i32(self.ops, &mut p);
                        if !(self.discard && self.draw_fb_is_output) {
                            gl.draw_arrays_instanced(mode as u32, first, count, primcount);
                        }
                    }
                    gl_opcode::DRAW_ELEMENTS_INSTANCED => {
                        let mode = rd_u16(self.ops, &mut p);
                        let count = rd_i32(self.ops, &mut p);
                        let ty = rd_u16(self.ops, &mut p);
                        let offset = rd_i32(self.ops, &mut p);
                        let primcount = rd_i32(self.ops, &mut p);
                        if !(self.discard && self.draw_fb_is_output) {
                            gl.draw_elements_instanced(
                                mode as u32,
                                count,
                                ty as u32,
                                offset,
                                primcount,
                            );
                        }
                    }
                    gl_opcode::VERTEX_ATTRIB_NFV => {
                        let index = rd_u32(self.ops, &mut p);
                        let nfloats = rd_u32(self.ops, &mut p);
                        let range = rd_u32(self.ops, &mut p);
                        let data = self.range_bytes(range)?;
                        let mut f = [0f32; 4];
                        for (i, chunk) in data.chunks(4).take(4).enumerate() {
                            if chunk.len() == 4 {
                                f[i] = f32::from_le_bytes(chunk.try_into().unwrap());
                            }
                        }
                        match nfloats {
                            1 => gl.vertex_attrib_1_f32(index, f[0]),
                            2 => gl.vertex_attrib_2_f32(index, f[0], f[1]),
                            3 => gl.vertex_attrib_3_f32(index, f[0], f[1], f[2]),
                            _ => gl.vertex_attrib_4_f32(index, f[0], f[1], f[2], f[3]),
                        }
                    }
                    gl_opcode::UNIFORM_BLOCK_BINDING => {
                        let program = rd_u32(self.ops, &mut p);
                        let block_index = rd_u32(self.ops, &mut p);
                        let binding = rd_u32(self.ops, &mut p);
                        let key = ex.program_key_for(gl, program)?;
                        match ex.program_cache.get(&key) {
                            Some(entry) => {
                                gl.uniform_block_binding(entry.program, block_index, binding);
                            }
                            None => bail!("gpu stream: program {program} 未编译，块绑定无处落"),
                        }
                    }
                    gl_opcode::BIND_ATTRIB_LOCATION => {
                        let program = rd_u32(self.ops, &mut p);
                        let index = rd_u32(self.ops, &mut p);
                        let name_range = rd_u32(self.ops, &mut p);
                        let name =
                            String::from_utf8_lossy(self.range_bytes(name_range)?).to_string();
                        ex.program_attrib_binds
                            .entry(program)
                            .or_default()
                            .push((index, name));
                    }
                    gl_opcode::BLEND_EQUATION => {
                        let eq = rd_u16(self.ops, &mut p) as u32;
                        ex.client.blend_equation = (eq, eq);
                        gl.blend_equation(eq);
                    }
                    gl_opcode::BLEND_COLOR => {
                        let r = rd_f32(self.ops, &mut p);
                        let g = rd_f32(self.ops, &mut p);
                        let b = rd_f32(self.ops, &mut p);
                        let a = rd_f32(self.ops, &mut p);
                        ex.client.blend_color = [r, g, b, a];
                        gl.blend_color(r, g, b, a);
                    }
                    gl_opcode::CULL_FACE => {
                        let mode = rd_u16(self.ops, &mut p) as u32;
                        ex.client.cull_face = mode;
                        gl.cull_face(mode);
                    }
                    gl_opcode::FRONT_FACE => {
                        let mode = rd_u16(self.ops, &mut p) as u32;
                        ex.client.front_face = mode;
                        gl.front_face(mode);
                    }
                    gl_opcode::CLEAR_DEPTH => {
                        let d = rd_f32(self.ops, &mut p);
                        ex.client.clear_depth = d;
                        gl.clear_depth_f32(d);
                    }
                    gl_opcode::CLEAR_STENCIL => {
                        let s = rd_i32(self.ops, &mut p);
                        ex.client.clear_stencil = s;
                        gl.clear_stencil(s);
                    }
                    gl_opcode::POLYGON_OFFSET => {
                        let factor = rd_f32(self.ops, &mut p);
                        let units = rd_f32(self.ops, &mut p);
                        ex.client.polygon_offset = (factor, units);
                        gl.polygon_offset(factor, units);
                    }
                    gl_opcode::SCISSOR => {
                        let x = rd_i32(self.ops, &mut p);
                        let y = rd_i32(self.ops, &mut p);
                        let w = rd_i32(self.ops, &mut p);
                        let h = rd_i32(self.ops, &mut p);
                        ex.client.scissor = Some([x, y, w, h]);
                        gl.scissor(x, y, w, h);
                    }
                    gl_opcode::STENCIL_FUNC => {
                        let func = rd_u16(self.ops, &mut p);
                        let reference = rd_i32(self.ops, &mut p);
                        let mask = rd_u32(self.ops, &mut p);
                        ex.client.stencil_func = (func as u32, reference, mask);
                        gl.stencil_func(func as u32, reference, mask);
                    }
                    gl_opcode::STENCIL_OP => {
                        let sfail = rd_u16(self.ops, &mut p);
                        let dpfail = rd_u16(self.ops, &mut p);
                        let dppass = rd_u16(self.ops, &mut p);
                        ex.client.stencil_op = (sfail as u32, dpfail as u32, dppass as u32);
                        gl.stencil_op(sfail as u32, dpfail as u32, dppass as u32);
                    }
                    gl_opcode::STENCIL_MASK => {
                        let m = rd_u32(self.ops, &mut p);
                        ex.client.stencil_mask = m;
                        gl.stencil_mask(m);
                    }
                    gl_opcode::DRAW_ARRAYS => {
                        let mode = rd_u16(self.ops, &mut p);
                        let first = rd_i32(self.ops, &mut p);
                        let count = rd_i32(self.ops, &mut p);
                        if trace {
                            eprintln!(
                                "       drawArrays mode={mode} first={first} count={count} scissor={} depth={} blend={} cull={}",
                                gl.is_enabled(glow::SCISSOR_TEST),
                                gl.is_enabled(glow::DEPTH_TEST),
                                gl.is_enabled(glow::BLEND),
                                gl.is_enabled(glow::CULL_FACE),
                            );
                            gl.draw_arrays(mode as u32, first, count);
                            let mut px = [0u8; 4];
                            gl.read_pixels(
                                960,
                                540,
                                1,
                                1,
                                glow::RGBA,
                                glow::UNSIGNED_BYTE,
                                glow::PixelPackData::Slice(&mut px),
                            );
                            eprintln!(
                                "       glError after draw = {:?} center={px:?}",
                                gl.get_error()
                            );
                            continue;
                        }
                        if !(self.discard && self.draw_fb_is_output) {
                            gl.draw_arrays(mode as u32, first, count);
                        }
                    }
                    gl_opcode::FRAMEBUFFER_RENDERBUFFER => {
                        let target = rd_u16(self.ops, &mut p);
                        let attachment = rd_u16(self.ops, &mut p);
                        let handle = rd_u32(self.ops, &mut p);
                        let rb = if handle == NULL_HANDLE {
                            None
                        } else {
                            Some(*ex.obj_renderbuffers.entry(handle).or_insert_with(|| {
                                gl.create_renderbuffer().expect("create_renderbuffer")
                            }))
                        };
                        gl.framebuffer_renderbuffer(
                            target as u32,
                            attachment as u32,
                            glow::RENDERBUFFER,
                            rb,
                        );
                    }
                    gl_opcode::SAMPLER_CREATE => {
                        let handle = rd_u32(self.ops, &mut p);
                        ex.obj_samplers
                            .entry(handle)
                            .or_insert_with(|| gl.create_sampler().expect("create_sampler"));
                    }
                    gl_opcode::SAMPLER_DELETE => {
                        let handle = rd_u32(self.ops, &mut p);
                        if let Some(smp) = ex.obj_samplers.remove(&handle) {
                            gl.delete_sampler(smp);
                        }
                    }
                    gl_opcode::SAMPLER_BIND => {
                        let unit = rd_u32(self.ops, &mut p);
                        let handle = rd_u32(self.ops, &mut p);
                        let smp =
                            if handle == NULL_HANDLE {
                                None
                            } else {
                                Some(*ex.obj_samplers.entry(handle).or_insert_with(|| {
                                    gl.create_sampler().expect("create_sampler")
                                }))
                            };
                        gl.bind_sampler(unit, smp);
                    }
                    gl_opcode::SAMPLER_PARAM_I => {
                        let handle = rd_u32(self.ops, &mut p);
                        let pname = rd_u16(self.ops, &mut p);
                        let value = rd_i32(self.ops, &mut p);
                        if let Some(smp) = ex.obj_samplers.get(&handle).copied() {
                            gl.sampler_parameter_i32(smp, pname as u32, value);
                        }
                    }
                    gl_opcode::SAMPLER_PARAM_F => {
                        let handle = rd_u32(self.ops, &mut p);
                        let pname = rd_u16(self.ops, &mut p);
                        let value = rd_f32(self.ops, &mut p);
                        if let Some(smp) = ex.obj_samplers.get(&handle).copied() {
                            gl.sampler_parameter_f32(smp, pname as u32, value);
                        }
                    }
                    gl_opcode::STENCIL_FUNC_SEPARATE => {
                        let face = rd_u16(self.ops, &mut p);
                        let func = rd_u16(self.ops, &mut p);
                        let reference = rd_i32(self.ops, &mut p);
                        let mask = rd_u32(self.ops, &mut p);
                        gl.stencil_func_separate(face as u32, func as u32, reference, mask);
                    }
                    gl_opcode::STENCIL_OP_SEPARATE => {
                        let face = rd_u16(self.ops, &mut p);
                        let sfail = rd_u16(self.ops, &mut p);
                        let dpfail = rd_u16(self.ops, &mut p);
                        let dppass = rd_u16(self.ops, &mut p);
                        gl.stencil_op_separate(
                            face as u32,
                            sfail as u32,
                            dpfail as u32,
                            dppass as u32,
                        );
                    }
                    gl_opcode::RENDERBUFFER_STORAGE_MS => {
                        let samples = rd_u32(self.ops, &mut p);
                        let internal = rd_i32(self.ops, &mut p);
                        let w = rd_u32(self.ops, &mut p);
                        let h = rd_u32(self.ops, &mut p);
                        let _rb = ex
                            .bound_renderbuffer(glow::RENDERBUFFER)
                            .and_then(|rh| ex.obj_renderbuffers.get(&rh).copied())
                            .ok_or_else(|| {
                                anyhow!("RENDERBUFFER_STORAGE_MS 无客户端绑定渲染缓冲")
                            })?;
                        gl.renderbuffer_storage_multisample(
                            glow::RENDERBUFFER,
                            samples as i32,
                            internal as u32,
                            w as i32,
                            h as i32,
                        );
                    }
                    gl_opcode::CLEAR_BUFFER_FV => {
                        let target = rd_u16(self.ops, &mut p);
                        let drawbuffer = rd_i32(self.ops, &mut p);
                        let r = rd_f32(self.ops, &mut p);
                        let g = rd_f32(self.ops, &mut p);
                        let b = rd_f32(self.ops, &mut p);
                        let a = rd_f32(self.ops, &mut p);
                        gl.clear_buffer_f32_slice(target as u32, drawbuffer as u32, &[r, g, b, a]);
                    }
                    gl_opcode::CLEAR_BUFFER_IV => {
                        let target = rd_u16(self.ops, &mut p);
                        let drawbuffer = rd_i32(self.ops, &mut p);
                        let x = rd_i32(self.ops, &mut p);
                        let y = rd_i32(self.ops, &mut p);
                        let z = rd_i32(self.ops, &mut p);
                        let w = rd_i32(self.ops, &mut p);
                        gl.clear_buffer_i32_slice(target as u32, drawbuffer as u32, &[x, y, z, w]);
                    }
                    gl_opcode::CLEAR_BUFFER_FI => {
                        let target = rd_u16(self.ops, &mut p);
                        let drawbuffer = rd_i32(self.ops, &mut p);
                        let depth = rd_f32(self.ops, &mut p);
                        let stencil = rd_i32(self.ops, &mut p);
                        gl.clear_buffer_depth_stencil(
                            target as u32,
                            drawbuffer as u32,
                            depth,
                            stencil,
                        );
                    }
                    gl_opcode::BIND_BUFFER_RANGE => {
                        let target = rd_u16(self.ops, &mut p);
                        let index = rd_u32(self.ops, &mut p);
                        let handle = rd_u32(self.ops, &mut p);
                        let offset = rd_i32(self.ops, &mut p);
                        let size = rd_i32(self.ops, &mut p);
                        let buf = if handle == NULL_HANDLE {
                            None
                        } else {
                            Some(
                                *ex.obj_buffers
                                    .entry(handle)
                                    .or_insert_with(|| gl.create_buffer().expect("create_buffer")),
                            )
                        };
                        gl.bind_buffer_range(target as u32, index, buf, offset, size);
                    }
                    gl_opcode::BLIT_FRAMEBUFFER => {
                        let sx0 = rd_i32(self.ops, &mut p);
                        let sy0 = rd_i32(self.ops, &mut p);
                        let sx1 = rd_i32(self.ops, &mut p);
                        let sy1 = rd_i32(self.ops, &mut p);
                        let dx0 = rd_i32(self.ops, &mut p);
                        let dy0 = rd_i32(self.ops, &mut p);
                        let dx1 = rd_i32(self.ops, &mut p);
                        let dy1 = rd_i32(self.ops, &mut p);
                        let mask = rd_u16(self.ops, &mut p);
                        let filter = rd_u16(self.ops, &mut p);
                        let mut gl_mask = 0u32;
                        if mask & 1 != 0 {
                            gl_mask |= glow::COLOR_BUFFER_BIT;
                        }
                        if mask & 2 != 0 {
                            gl_mask |= glow::DEPTH_BUFFER_BIT;
                        }
                        if mask & 4 != 0 {
                            gl_mask |= glow::STENCIL_BUFFER_BIT;
                        }
                        gl.blit_framebuffer(
                            sx0,
                            sy0,
                            sx1,
                            sy1,
                            dx0,
                            dy0,
                            dx1,
                            dy1,
                            gl_mask,
                            filter as u32,
                        );
                    }
                    gl_opcode::DRAW_ELEMENTS => {
                        let mode = rd_u16(self.ops, &mut p);
                        let count = rd_i32(self.ops, &mut p);
                        let ty = rd_u16(self.ops, &mut p);
                        let offset = rd_i32(self.ops, &mut p);
                        if !(self.discard && self.draw_fb_is_output) {
                            gl.draw_elements(mode as u32, count, ty as u32, offset);
                        }
                    }
                    other => bail!("gpu stream: 未知 opcode {other} @ {start}"),
                }
                if let Some(len) = gl_opcode::PAYLOAD_LEN[opcode as usize] {
                    let consumed = p - start - 1;
                    if consumed != len as usize {
                        bail!(
                            "gpu stream: opcode {opcode} payload 漂移（表 {len}，实消费 {consumed}）"
                        );
                    }
                }
                if let Some(t0) = op_t0 {
                    let ns = t0.elapsed().as_nanos() as u64;
                    if let Some(b) = self.probe.as_mut() {
                        b.add_op(opcode, ns);
                    }
                }
            }
        }
        Ok(state)
    }

    fn range_bytes(&self, range: u32) -> Result<&'a [u8]> {
        let r = self
            .ranges
            .get(range as usize)
            .ok_or_else(|| anyhow!("gpu stream: 坏 range {range}"))?;
        Ok(&self.bytes[r.start as usize..(r.start + r.len) as usize])
    }

    fn texture_bytes(&self, has_data: u8, range: u32) -> Result<Option<Vec<u8>>> {
        if has_data != 0 {
            Ok(Some(self.range_bytes(range)?.to_vec()))
        } else {
            Ok(None)
        }
    }

    fn range_str(&self, range: u32) -> Result<&'a str> {
        Ok(std::str::from_utf8(self.range_bytes(range)?).unwrap_or("?"))
    }

    fn tail_f32(&self, p: &mut usize, count: u32) -> Result<Vec<f32>> {
        if *p + count as usize * 4 > self.ops.len() {
            bail!("gpu stream: UNIFORM_NF 尾部越界");
        }
        let mut out = Vec::with_capacity(count as usize);
        for _ in 0..count {
            out.push(rd_f32(self.ops, p));
        }
        Ok(out)
    }

    fn tail_i32(&self, p: &mut usize, count: u32) -> Result<Vec<i32>> {
        if *p + count as usize * 4 > self.ops.len() {
            bail!("gpu stream: UNIFORM_NI 尾部越界");
        }
        let mut out = Vec::with_capacity(count as usize);
        for _ in 0..count {
            out.push(rd_i32(self.ops, p));
        }
        Ok(out)
    }

    fn attrib_loc(
        &self,
        ex: &mut GpuStreamExecutor,
        state: &ReplayState,
        name_range: u32,
    ) -> Result<Option<u32>> {
        let name = std::str::from_utf8(self.range_bytes(name_range)?)?;
        if let Some(idx) = name.strip_prefix("index:") {
            let loc: u32 = idx.parse()?;
            return Ok(Some(loc));
        }
        let key = state.program_key.as_ref().ok_or_else(|| {
            anyhow!(
                "attrib 命令出现在 USE_PROGRAM 之前（canvas={}）",
                self.target
            )
        })?;
        GpuStreamExecutor::resolve_attrib_on(ex, self.gl, key, name)
    }

    fn uniform_loc(
        &self,
        ex: &mut GpuStreamExecutor,
        state: &ReplayState,
        name_range: u32,
    ) -> Result<Option<glow::UniformLocation>> {
        let name = std::str::from_utf8(self.range_bytes(name_range)?)?;
        let key = state.program_key.as_ref().ok_or_else(|| {
            anyhow!(
                "uniform 命令出现在 USE_PROGRAM 之前（{name}，canvas={}）",
                self.target
            )
        })?;
        GpuStreamExecutor::resolve_uniform_on(ex, self.gl, key, name)
    }

    fn uniform_type(
        &self,
        ex: &mut GpuStreamExecutor,
        state: &ReplayState,
        name_range: u32,
    ) -> Result<Option<u32>> {
        let name = std::str::from_utf8(self.range_bytes(name_range)?)?;
        let key = state.program_key.as_ref().ok_or_else(|| {
            anyhow!(
                "uniform 命令出现在 USE_PROGRAM 之前（canvas={}）",
                self.target
            )
        })?;
        let types = &ex.entry(key)?.uniform_types;
        Ok(types.get(name).copied().or_else(|| {
            let base = name
                .strip_suffix(']')
                .and_then(|n| n.rsplit_once('['))
                .map(|(b, _)| b)?;
            types.get(base).copied()
        }))
    }
}

impl GpuStreamExecutor {
    fn program_key_for(&mut self, gl: &Arc<glow::Context>, pid: u32) -> Result<String> {
        if let Some(key) = self.program_key_by_pid.get(&pid) {
            return Ok(key.clone());
        }
        let (vid, fid) = self
            .program_shaders
            .get(&pid)
            .and_then(|s| Some((s.0?, s.1?)))
            .ok_or_else(|| anyhow!("gpu stream: program {pid} 缺 shader"))?;
        let vs = self
            .shader_src
            .get(&vid)
            .ok_or_else(|| anyhow!("gpu stream: program {pid} 缺 vs 源"))?;
        let fs = self
            .shader_src
            .get(&fid)
            .ok_or_else(|| anyhow!("gpu stream: program {pid} 缺 fs 源"))?;
        let base = format!("{}|{}", hash_bytes(vs), hash_bytes(fs));
        let binds = self
            .program_attrib_binds
            .get(&pid)
            .cloned()
            .unwrap_or_default();
        let key = if binds.is_empty() {
            base
        } else {
            let mut material = String::new();
            for (i, n) in &binds {
                material.push_str(&i.to_string());
                material.push('\u{1}');
                material.push_str(n);
                material.push('\u{2}');
            }
            format!("{base}|ab{}", hash_bytes(material.as_bytes()))
        };
        if !self.program_cache.contains_key(&key) {
            let vs_src = std::str::from_utf8(vs)?;
            let fs_src = std::str::from_utf8(fs)?;
            let entry = compile_program_entry(gl, vs_src, fs_src, &binds)?;
            self.program_cache.insert(key.clone(), entry);
        }
        self.program_key_by_pid.insert(pid, key.clone());
        Ok(key)
    }

    fn entry(&self, key: &str) -> Result<&ProgramEntry> {
        self.program_cache
            .get(key)
            .ok_or_else(|| anyhow!("program 缓存缺失（{key}）"))
    }

    pub(crate) fn resolve_attrib_on(
        &mut self,
        gl: &Arc<glow::Context>,
        key: &str,
        name: &str,
    ) -> Result<Option<u32>> {
        let real_name = match name.strip_prefix("index:") {
            Some(idx) => {
                let index: usize = idx.parse()?;
                let entry = self.entry(key)?;
                entry.attrib_names.get(index).cloned().ok_or_else(|| {
                    anyhow!(
                        "attrib 序号 {index} 超出扫描范围 {}",
                        entry.attrib_names.len()
                    )
                })?
            }
            None => name.to_string(),
        };
        if let Some(hit) = self.entry(key)?.attrib_loc.get(&real_name) {
            return Ok(*hit);
        }
        let program = self.entry(key)?.program;
        let loc = unsafe { gl.get_attrib_location(program, &real_name) };
        self.program_cache
            .get_mut(key)
            .unwrap()
            .attrib_loc
            .insert(real_name, loc);
        Ok(loc)
    }

    pub(crate) fn resolve_uniform_on(
        &mut self,
        gl: &Arc<glow::Context>,
        key: &str,
        name: &str,
    ) -> Result<Option<glow::UniformLocation>> {
        if let Some(hit) = self.entry(key)?.uniform_loc.get(name) {
            return Ok(hit.clone());
        }
        let program = self.entry(key)?.program;
        let loc = unsafe { gl.get_uniform_location(program, name) };
        self.program_cache
            .get_mut(key)
            .unwrap()
            .uniform_loc
            .insert(name.to_string(), loc.clone());
        Ok(loc)
    }
}

pub(crate) fn ensure_glsl_version(src: &str) -> String {
    if src.lines().any(|l| l.trim_start().starts_with("#version")) {
        return src.to_string();
    }
    format!("#version 100\n{src}")
}

fn compile_program_entry(
    gl: &Arc<glow::Context>,
    vs_src: &str,
    fs_src: &str,
    attrib_binds: &[(u32, String)],
) -> Result<ProgramEntry> {
    unsafe {
        let fs_src = if opencat_core::env::flag("OC_DEBUG_FS") {
            if fs_src.starts_with("#version 300") {
                "#version 300 es\nprecision mediump float;\nout vec4 ocDebugColor;\nvoid main(){ ocDebugColor = vec4(1.0, 0.0, 0.0, 1.0); }"
            } else {
                "void main(){ gl_FragColor = vec4(1.0, 0.0, 0.0, 1.0); }"
            }
        } else {
            fs_src
        };
        let compile = |ty: u32, src: &str| -> Result<glow::Shader> {
            let sh = gl
                .create_shader(ty)
                .map_err(|e| anyhow!("create_shader: {e}"))?;
            gl.shader_source(sh, &swiftshader_math(&ensure_glsl_version(src)));
            gl.compile_shader(sh);
            if !gl.get_shader_compile_status(sh) {
                let log = gl.get_shader_info_log(sh);
                bail!("shader 编译失败: {log}");
            }
            Ok(sh)
        };
        let vs = compile(glow::VERTEX_SHADER, vs_src)?;
        let fs = compile(glow::FRAGMENT_SHADER, fs_src)?;
        let program = gl
            .create_program()
            .map_err(|e| anyhow!("create_program: {e}"))?;
        gl.attach_shader(program, vs);
        gl.attach_shader(program, fs);
        gl.delete_shader(vs);
        gl.delete_shader(fs);
        for (index, name) in attrib_binds {
            gl.bind_attrib_location(program, *index, name);
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            let log = gl.get_program_info_log(program);
            bail!("program 链接失败: {log}");
        }
        let mut attrib_names = Vec::new();
        for i in 0..gl.get_active_attributes(program) {
            if let Some(a) = gl.get_active_attribute(program, i) {
                attrib_names.push(a.name);
            }
        }
        let mut uniform_types = HashMap::new();
        for i in 0..gl.get_active_uniforms(program) {
            if let Some(u) = gl.get_active_uniform(program, i) {
                if let Some(base) = u.name.strip_suffix("[0]") {
                    uniform_types.insert(base.to_string(), u.utype);
                }
                uniform_types.insert(u.name, u.utype);
            }
        }
        Ok(ProgramEntry {
            program,
            attrib_names,
            attrib_loc: HashMap::new(),
            uniform_loc: HashMap::new(),
            uniform_types,
        })
    }
}

const SW_MATH_PRELUDE: &str = "
uniform highp float oc_sw_z;
highp float oc_sw_m(highp float a, highp float b) { return a * b + oc_sw_z; }
highp float oc_sw_rne(highp float x) {
  highp float r = floor(x + 0.5);
  return (r - x == 0.5 && mod(r, 2.0) != 0.0) ? r - 1.0 : r;
}
highp float oc_sw_sin5(highp float z) {
  highp float z2 = oc_sw_m(z, z);
  return oc_sw_m(oc_sw_m(oc_sw_m(74.43888854980469, z2) + -41.169368743896484, z2) + 6.282308578491211, z);
}
highp float oc_sw_sin(highp float x) {
  highp float t = oc_sw_m(x, -0.15915493667125702) + 0.25;
  return oc_sw_sin5(0.25 - abs(t - oc_sw_rne(t)));
}
highp float oc_sw_cos(highp float x) {
  highp float t = oc_sw_m(x, 0.15915493667125702);
  return oc_sw_sin5(0.25 - abs(t - oc_sw_rne(t)));
}
highp vec2 oc_sw_sin(highp vec2 v) { return vec2(oc_sw_sin(v.x), oc_sw_sin(v.y)); }
highp vec3 oc_sw_sin(highp vec3 v) { return vec3(oc_sw_sin(v.x), oc_sw_sin(v.y), oc_sw_sin(v.z)); }
highp vec4 oc_sw_sin(highp vec4 v) { return vec4(oc_sw_sin(v.x), oc_sw_sin(v.y), oc_sw_sin(v.z), oc_sw_sin(v.w)); }
highp vec2 oc_sw_cos(highp vec2 v) { return vec2(oc_sw_cos(v.x), oc_sw_cos(v.y)); }
highp vec3 oc_sw_cos(highp vec3 v) { return vec3(oc_sw_cos(v.x), oc_sw_cos(v.y), oc_sw_cos(v.z)); }
highp vec4 oc_sw_cos(highp vec4 v) { return vec4(oc_sw_cos(v.x), oc_sw_cos(v.y), oc_sw_cos(v.z), oc_sw_cos(v.w)); }
highp float oc_sw_dot(highp float a, highp float b) { return oc_sw_m(a, b); }
highp float oc_sw_dot(highp vec2 a, highp vec2 b) { return oc_sw_m(a.y, b.y) + oc_sw_m(a.x, b.x); }
highp float oc_sw_dot(highp vec3 a, highp vec3 b) {
  return oc_sw_m(a.z, b.z) + (oc_sw_m(a.y, b.y) + oc_sw_m(a.x, b.x));
}
highp float oc_sw_dot(highp vec4 a, highp vec4 b) {
  return oc_sw_m(a.w, b.w) + (oc_sw_m(a.z, b.z) + (oc_sw_m(a.y, b.y) + oc_sw_m(a.x, b.x)));
}
";

fn swiftshader_math(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len() + SW_MATH_PRELUDE.len());
    let (mut last, mut i) = (0, 0);
    while i < bytes.len() {
        let start = i;
        if bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' {
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &src[start..i];
            if matches!(word, "sin" | "cos" | "dot") && src[i..].trim_start().starts_with('(') {
                out.push_str(&src[last..start]);
                out.push_str("oc_sw_");
                last = start;
            }
        } else {
            i += 1;
        }
    }
    if out.is_empty() {
        return src.to_string();
    }
    out.push_str(&src[last..]);
    let mut at = 0;
    let mut offset = 0;
    for line in out.split_inclusive('\n') {
        offset += line.len();
        let head = line.trim_start();
        if head.starts_with("#version") || head.starts_with("#extension") {
            at = offset;
        }
    }
    out.insert_str(at, SW_MATH_PRELUDE);
    out
}

fn expand_unsized_upload(
    internal: i32,
    format: u32,
    ty: u32,
    data: Option<&[u8]>,
    w: u32,
    h: u32,
    alignment: usize,
) -> Option<(i32, u32, Vec<u8>)> {
    const ALPHA: u32 = 0x1906;
    const RGB: u32 = 0x1907;
    const RGBA: u32 = 0x1908;
    const LUMINANCE: u32 = 0x1909;
    const LUMINANCE_ALPHA: u32 = 0x190A;
    const UNSIGNED_BYTE: u32 = 0x1401;
    if ty != UNSIGNED_BYTE {
        return None;
    }
    let channels = match format {
        ALPHA => 1usize,
        LUMINANCE => 1,
        LUMINANCE_ALPHA => 2,
        RGB => 3,
        _ => return None,
    };
    let src = data?;
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 {
        return None;
    }
    let align = if alignment == 0 { 4 } else { alignment };
    let row_raw = w * channels;
    let row_padded = (row_raw + align - 1) / align * align;
    let stride = if src.len() >= row_padded * h {
        row_padded
    } else if src.len() >= row_raw * h {
        row_raw
    } else {
        return None;
    };
    let mut out = vec![0u8; w * h * 4];
    for row in 0..h {
        let base = row * stride;
        for col in 0..w {
            let si = base + col * channels;
            let di = (row * w + col) * 4;
            match format {
                ALPHA => {
                    out[di] = 0;
                    out[di + 1] = 0;
                    out[di + 2] = 0;
                    out[di + 3] = src[si];
                }
                LUMINANCE => {
                    let l = src[si];
                    out[di] = l;
                    out[di + 1] = l;
                    out[di + 2] = l;
                    out[di + 3] = 255;
                }
                LUMINANCE_ALPHA => {
                    let l = src[si];
                    out[di] = l;
                    out[di + 1] = l;
                    out[di + 2] = l;
                    out[di + 3] = src[si + 1];
                }
                _ => {
                    out[di] = src[si];
                    out[di + 1] = src[si + 1];
                    out[di + 2] = src[si + 2];
                    out[di + 3] = 255;
                }
            }
        }
    }
    let _ = internal;
    Some((RGBA as i32, RGBA, out))
}

fn hash_bytes(bytes: &[u8]) -> String {
    const P: u64 = 0x1000_0000_01b3;
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut chunks = bytes.chunks_exact(8);
    for chunk in &mut chunks {
        let v = u64::from_le_bytes(chunk.try_into().unwrap());
        h = (h ^ v).wrapping_mul(P);
    }
    let rem = chunks.remainder();
    if !rem.is_empty() {
        let mut r = 0u64;
        for (i, &b) in rem.iter().enumerate() {
            r |= (b as u64) << (i * 8);
        }
        h = (h ^ r).wrapping_mul(P);
    }
    h ^= h >> 32;
    h = h.wrapping_mul(P);
    format!("{}:{h:016x}", bytes.len())
}

fn rd_u8(buf: &[u8], p: &mut usize) -> u8 {
    let v = buf[*p];
    *p += 1;
    v
}
fn rd_u16(buf: &[u8], p: &mut usize) -> u16 {
    let v = u16::from_le_bytes([buf[*p], buf[*p + 1]]);
    *p += 2;
    v
}
fn rd_u32(buf: &[u8], p: &mut usize) -> u32 {
    let v = u32::from_le_bytes([buf[*p], buf[*p + 1], buf[*p + 2], buf[*p + 3]]);
    *p += 4;
    v
}
fn rd_i32(buf: &[u8], p: &mut usize) -> i32 {
    rd_u32(buf, p) as i32
}
fn rd_f32(buf: &[u8], p: &mut usize) -> f32 {
    let v = f32::from_le_bytes([buf[*p], buf[*p + 1], buf[*p + 2], buf[*p + 3]]);
    *p += 4;
    v
}
