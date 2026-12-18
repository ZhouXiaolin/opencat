
use super::draw_types::TableRange;
use super::generated_image::GeneratedImageId;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuSection {
    pub streams: Vec<GpuStream>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GpuStream {
    pub image_id: GeneratedImageId,
    pub target_id: String,
    pub width: u32,
    pub height: u32,
    pub backend: GpuBackend,
    pub attrs: ContextAttrs,
    pub ops: GpuOpFrame,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum GpuBackend {
    #[default]
    WebGL2 = 0,
    WebGPU = 1,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ContextAttrs {
    pub alpha: bool,
    pub antialias: bool,
    pub premultiplied_alpha: bool,
    pub preserve_drawing_buffer: bool,
    pub depth: bool,
    pub stencil: bool,
}

impl ContextAttrs {
    pub fn pack(self) -> u8 {
        let mut bits = 0u8;
        if self.alpha {
            bits |= 1 << 0;
        }
        if self.antialias {
            bits |= 1 << 1;
        }
        if self.premultiplied_alpha {
            bits |= 1 << 2;
        }
        if self.preserve_drawing_buffer {
            bits |= 1 << 3;
        }
        if self.depth {
            bits |= 1 << 4;
        }
        if self.stencil {
            bits |= 1 << 5;
        }
        bits
    }

    pub fn unpack(bits: u8) -> Self {
        Self {
            alpha: bits & (1 << 0) != 0,
            antialias: bits & (1 << 1) != 0,
            premultiplied_alpha: bits & (1 << 2) != 0,
            preserve_drawing_buffer: bits & (1 << 3) != 0,
            depth: bits & (1 << 4) != 0,
            stencil: bits & (1 << 5) != 0,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuOpFrame {
    pub ops: Vec<u8>,
    pub bytes: Vec<u8>,
    pub byte_ranges: Vec<TableRange>,
}

impl GpuOpFrame {
    pub fn push_cmd(&mut self, opcode: u8, payload: &[u8]) {
        self.ops.push(opcode);
        self.ops.extend_from_slice(payload);
    }

    pub fn intern_bytes(&mut self, data: &[u8]) -> u32 {
        for (i, range) in self.byte_ranges.iter().enumerate() {
            let existing = &self.bytes[range.start as usize..(range.start + range.len) as usize];
            if existing.len() == data.len() && existing == data {
                return i as u32;
            }
        }
        let start = self.bytes.len() as u32;
        self.bytes.extend_from_slice(data);
        self.byte_ranges.push(TableRange {
            start,
            len: data.len() as u32,
        });
        (self.byte_ranges.len() - 1) as u32
    }
}

pub mod gl_opcode {
    pub const SHADER_CREATE: u8 = 0;
    pub const SHADER_SOURCE: u8 = 1;
    pub const COMPILE_SHADER: u8 = 2;
    pub const SHADER_DELETE: u8 = 3;
    pub const PROGRAM_CREATE: u8 = 4;
    pub const PROGRAM_ATTACH: u8 = 5;
    pub const PROGRAM_LINK: u8 = 6;
    pub const PROGRAM_DELETE: u8 = 7;
    pub const PROGRAM_USE: u8 = 8;

    pub const BUFFER_CREATE: u8 = 9;
    pub const BUFFER_BIND: u8 = 10;
    pub const BUFFER_DATA: u8 = 11;
    pub const BUFFER_DATA_NULL: u8 = 12;
    pub const BUFFER_DELETE: u8 = 13;

    pub const VAO_CREATE: u8 = 14;
    pub const VAO_BIND: u8 = 15;
    pub const VAO_DELETE: u8 = 16;
    pub const ATTRIB_ENABLE: u8 = 17;
    pub const ATTRIB_DISABLE: u8 = 18;
    pub const ATTRIB_POINTER: u8 = 19;
    pub const ATTRIB_DIVISOR: u8 = 20;

    pub const UNIFORM_1F: u8 = 21;
    pub const UNIFORM_2F: u8 = 22;
    pub const UNIFORM_3F: u8 = 23;
    pub const UNIFORM_4F: u8 = 24;
    pub const UNIFORM_1I: u8 = 25;
    pub const UNIFORM_NF: u8 = 26;
    pub const UNIFORM_NI: u8 = 27;
    pub const UNIFORM_MATRIX_4F: u8 = 28;

    pub const TEXTURE_CREATE: u8 = 29;
    pub const TEXTURE_DELETE: u8 = 30;
    pub const TEXTURE_ACTIVE: u8 = 31;
    pub const TEXTURE_BIND: u8 = 32;
    pub const TEX_PARAM_I: u8 = 33;
    pub const TEX_PARAM_F: u8 = 34;
    pub const TEX_IMAGE_2D: u8 = 35;
    pub const GENERATE_MIPMAP: u8 = 36;
    pub const PIXEL_STORE_I: u8 = 37;

    pub const FRAMEBUFFER_CREATE: u8 = 38;
    pub const FRAMEBUFFER_DELETE: u8 = 39;
    pub const BIND_FRAMEBUFFER: u8 = 40;
    pub const FRAMEBUFFER_TEXTURE_2D: u8 = 41;

    pub const VIEWPORT: u8 = 42;
    pub const CLEAR_COLOR: u8 = 43;
    pub const CLEAR: u8 = 44;
    pub const ENABLE: u8 = 45;
    pub const DISABLE: u8 = 46;
    pub const DEPTH_FUNC: u8 = 47;
    pub const DEPTH_MASK: u8 = 48;
    pub const BLEND_FUNC: u8 = 49;
    pub const BLEND_EQUATION: u8 = 50;
    pub const BLEND_COLOR: u8 = 51;
    pub const CULL_FACE: u8 = 52;
    pub const FRONT_FACE: u8 = 53;
    pub const CLEAR_DEPTH: u8 = 54;
    pub const CLEAR_STENCIL: u8 = 55;
    pub const POLYGON_OFFSET: u8 = 56;

    pub const DRAW_ARRAYS: u8 = 57;
    pub const DRAW_ELEMENTS: u8 = 58;

    pub const BLEND_FUNC_SEPARATE: u8 = 59;
    pub const BLEND_EQUATION_SEPARATE: u8 = 60;
    pub const TEX_IMAGE_3D: u8 = 61;
    pub const TEX_SUB_IMAGE_2D: u8 = 62;
    pub const RENDERBUFFER_CREATE: u8 = 64;
    pub const BIND_RENDERBUFFER: u8 = 65;
    pub const RENDERBUFFER_STORAGE: u8 = 66;
    pub const FRAMEBUFFER_RENDERBUFFER: u8 = 67;

    pub const COLOR_MASK: u8 = 68;
    pub const UNIFORM_2I: u8 = 69;
    pub const UNIFORM_3I: u8 = 70;
    pub const UNIFORM_4I: u8 = 71;
    pub const TEX_STORAGE_2D: u8 = 72;
    pub const TEX_STORAGE_3D: u8 = 73;
    pub const TEX_SUB_IMAGE_3D: u8 = 74;
    pub const BIND_BUFFER_BASE: u8 = 75;
    pub const DRAW_ARRAYS_INSTANCED: u8 = 76;
    pub const DRAW_ELEMENTS_INSTANCED: u8 = 77;
    pub const VERTEX_ATTRIB_NFV: u8 = 78;
    pub const UNIFORM_BLOCK_BINDING: u8 = 79;
    pub const BIND_ATTRIB_LOCATION: u8 = 80;
    pub const SCISSOR: u8 = 81;
    pub const STENCIL_FUNC: u8 = 82;
    pub const STENCIL_OP: u8 = 83;
    pub const STENCIL_MASK: u8 = 84;
    pub const DRAW_BUFFERS: u8 = 85;

    pub const SAMPLER_CREATE: u8 = 86;
    pub const SAMPLER_DELETE: u8 = 87;
    pub const SAMPLER_BIND: u8 = 88;
    pub const SAMPLER_PARAM_I: u8 = 89;
    pub const SAMPLER_PARAM_F: u8 = 90;

    pub const STENCIL_FUNC_SEPARATE: u8 = 91;
    pub const STENCIL_OP_SEPARATE: u8 = 92;
    pub const RENDERBUFFER_STORAGE_MS: u8 = 93;
    pub const CLEAR_BUFFER_FV: u8 = 94;
    pub const CLEAR_BUFFER_IV: u8 = 95;
    pub const CLEAR_BUFFER_FI: u8 = 96;
    pub const BIND_BUFFER_RANGE: u8 = 97;
    pub const BLIT_FRAMEBUFFER: u8 = 98;

    pub const MAX_OPCODE: u8 = BLIT_FRAMEBUFFER;

    pub const NAMES: &[(&str, u8)] = &[
        ("SHADER_CREATE", SHADER_CREATE),
        ("SHADER_SOURCE", SHADER_SOURCE),
        ("COMPILE_SHADER", COMPILE_SHADER),
        ("SHADER_DELETE", SHADER_DELETE),
        ("PROGRAM_CREATE", PROGRAM_CREATE),
        ("PROGRAM_ATTACH", PROGRAM_ATTACH),
        ("PROGRAM_LINK", PROGRAM_LINK),
        ("PROGRAM_DELETE", PROGRAM_DELETE),
        ("PROGRAM_USE", PROGRAM_USE),
        ("BUFFER_CREATE", BUFFER_CREATE),
        ("BUFFER_BIND", BUFFER_BIND),
        ("BUFFER_DATA", BUFFER_DATA),
        ("BUFFER_DATA_NULL", BUFFER_DATA_NULL),
        ("BUFFER_DELETE", BUFFER_DELETE),
        ("VAO_CREATE", VAO_CREATE),
        ("VAO_BIND", VAO_BIND),
        ("VAO_DELETE", VAO_DELETE),
        ("ATTRIB_ENABLE", ATTRIB_ENABLE),
        ("ATTRIB_DISABLE", ATTRIB_DISABLE),
        ("ATTRIB_POINTER", ATTRIB_POINTER),
        ("ATTRIB_DIVISOR", ATTRIB_DIVISOR),
        ("UNIFORM_1F", UNIFORM_1F),
        ("UNIFORM_2F", UNIFORM_2F),
        ("UNIFORM_3F", UNIFORM_3F),
        ("UNIFORM_4F", UNIFORM_4F),
        ("UNIFORM_1I", UNIFORM_1I),
        ("UNIFORM_NF", UNIFORM_NF),
        ("UNIFORM_NI", UNIFORM_NI),
        ("UNIFORM_MATRIX_4F", UNIFORM_MATRIX_4F),
        ("TEXTURE_CREATE", TEXTURE_CREATE),
        ("TEXTURE_DELETE", TEXTURE_DELETE),
        ("TEXTURE_ACTIVE", TEXTURE_ACTIVE),
        ("TEXTURE_BIND", TEXTURE_BIND),
        ("TEX_PARAM_I", TEX_PARAM_I),
        ("TEX_PARAM_F", TEX_PARAM_F),
        ("TEX_IMAGE_2D", TEX_IMAGE_2D),
        ("GENERATE_MIPMAP", GENERATE_MIPMAP),
        ("PIXEL_STORE_I", PIXEL_STORE_I),
        ("FRAMEBUFFER_CREATE", FRAMEBUFFER_CREATE),
        ("FRAMEBUFFER_DELETE", FRAMEBUFFER_DELETE),
        ("BIND_FRAMEBUFFER", BIND_FRAMEBUFFER),
        ("FRAMEBUFFER_TEXTURE_2D", FRAMEBUFFER_TEXTURE_2D),
        ("VIEWPORT", VIEWPORT),
        ("CLEAR_COLOR", CLEAR_COLOR),
        ("CLEAR", CLEAR),
        ("ENABLE", ENABLE),
        ("DISABLE", DISABLE),
        ("DEPTH_FUNC", DEPTH_FUNC),
        ("DEPTH_MASK", DEPTH_MASK),
        ("BLEND_FUNC", BLEND_FUNC),
        ("BLEND_EQUATION", BLEND_EQUATION),
        ("BLEND_COLOR", BLEND_COLOR),
        ("CULL_FACE", CULL_FACE),
        ("FRONT_FACE", FRONT_FACE),
        ("CLEAR_DEPTH", CLEAR_DEPTH),
        ("CLEAR_STENCIL", CLEAR_STENCIL),
        ("POLYGON_OFFSET", POLYGON_OFFSET),
        ("DRAW_ARRAYS", DRAW_ARRAYS),
        ("DRAW_ELEMENTS", DRAW_ELEMENTS),
        ("BLEND_FUNC_SEPARATE", BLEND_FUNC_SEPARATE),
        ("BLEND_EQUATION_SEPARATE", BLEND_EQUATION_SEPARATE),
        ("TEX_IMAGE_3D", TEX_IMAGE_3D),
        ("TEX_SUB_IMAGE_2D", TEX_SUB_IMAGE_2D),
        ("RENDERBUFFER_CREATE", RENDERBUFFER_CREATE),
        ("BIND_RENDERBUFFER", BIND_RENDERBUFFER),
        ("RENDERBUFFER_STORAGE", RENDERBUFFER_STORAGE),
        ("FRAMEBUFFER_RENDERBUFFER", FRAMEBUFFER_RENDERBUFFER),
        ("COLOR_MASK", COLOR_MASK),
        ("UNIFORM_2I", UNIFORM_2I),
        ("UNIFORM_3I", UNIFORM_3I),
        ("UNIFORM_4I", UNIFORM_4I),
        ("TEX_STORAGE_2D", TEX_STORAGE_2D),
        ("TEX_STORAGE_3D", TEX_STORAGE_3D),
        ("TEX_SUB_IMAGE_3D", TEX_SUB_IMAGE_3D),
        ("BIND_BUFFER_BASE", BIND_BUFFER_BASE),
        ("DRAW_ARRAYS_INSTANCED", DRAW_ARRAYS_INSTANCED),
        ("DRAW_ELEMENTS_INSTANCED", DRAW_ELEMENTS_INSTANCED),
        ("VERTEX_ATTRIB_NFV", VERTEX_ATTRIB_NFV),
        ("UNIFORM_BLOCK_BINDING", UNIFORM_BLOCK_BINDING),
        ("BIND_ATTRIB_LOCATION", BIND_ATTRIB_LOCATION),
        ("SCISSOR", SCISSOR),
        ("STENCIL_FUNC", STENCIL_FUNC),
        ("STENCIL_OP", STENCIL_OP),
        ("STENCIL_MASK", STENCIL_MASK),
        ("DRAW_BUFFERS", DRAW_BUFFERS),
        ("SAMPLER_CREATE", SAMPLER_CREATE),
        ("SAMPLER_DELETE", SAMPLER_DELETE),
        ("SAMPLER_BIND", SAMPLER_BIND),
        ("SAMPLER_PARAM_I", SAMPLER_PARAM_I),
        ("SAMPLER_PARAM_F", SAMPLER_PARAM_F),
        ("STENCIL_FUNC_SEPARATE", STENCIL_FUNC_SEPARATE),
        ("STENCIL_OP_SEPARATE", STENCIL_OP_SEPARATE),
        ("RENDERBUFFER_STORAGE_MS", RENDERBUFFER_STORAGE_MS),
        ("CLEAR_BUFFER_FV", CLEAR_BUFFER_FV),
        ("CLEAR_BUFFER_IV", CLEAR_BUFFER_IV),
        ("CLEAR_BUFFER_FI", CLEAR_BUFFER_FI),
        ("BIND_BUFFER_RANGE", BIND_BUFFER_RANGE),
        ("BLIT_FRAMEBUFFER", BLIT_FRAMEBUFFER),
    ];

    pub const PAYLOAD_LEN: [Option<u16>; (MAX_OPCODE as usize) + 1] = build_payload_len();

    const fn build_payload_len() -> [Option<u16>; (MAX_OPCODE as usize) + 1] {
        let mut table = [None; (MAX_OPCODE as usize) + 1];
        table[SHADER_CREATE as usize] = Some(6);
        table[SHADER_SOURCE as usize] = Some(8);
        table[COMPILE_SHADER as usize] = Some(4);
        table[SHADER_DELETE as usize] = Some(4);
        table[PROGRAM_CREATE as usize] = Some(4);
        table[PROGRAM_ATTACH as usize] = Some(8);
        table[PROGRAM_LINK as usize] = Some(4);
        table[PROGRAM_DELETE as usize] = Some(4);
        table[PROGRAM_USE as usize] = Some(4);
        table[BUFFER_CREATE as usize] = Some(4);
        table[BUFFER_BIND as usize] = Some(6);
        table[BUFFER_DATA as usize] = Some(8);
        table[BUFFER_DATA_NULL as usize] = Some(8);
        table[BUFFER_DELETE as usize] = Some(4);
        table[VAO_CREATE as usize] = Some(4);
        table[VAO_BIND as usize] = Some(4);
        table[VAO_DELETE as usize] = Some(4);
        table[ATTRIB_ENABLE as usize] = Some(4);
        table[ATTRIB_DISABLE as usize] = Some(4);
        table[ATTRIB_POINTER as usize] = Some(16);
        table[ATTRIB_DIVISOR as usize] = Some(8);
        table[UNIFORM_1F as usize] = Some(8);
        table[UNIFORM_2F as usize] = Some(12);
        table[UNIFORM_3F as usize] = Some(16);
        table[UNIFORM_4F as usize] = Some(20);
        table[UNIFORM_1I as usize] = Some(8);
        table[UNIFORM_NF as usize] = None;
        table[UNIFORM_NI as usize] = None;
        table[UNIFORM_MATRIX_4F as usize] = None;
        table[DRAW_BUFFERS as usize] = None;
        table[TEXTURE_CREATE as usize] = Some(4);
        table[TEXTURE_DELETE as usize] = Some(4);
        table[TEXTURE_ACTIVE as usize] = Some(1);
        table[TEXTURE_BIND as usize] = Some(6);
        table[TEX_PARAM_I as usize] = Some(8);
        table[TEX_PARAM_F as usize] = Some(8);
        table[TEX_IMAGE_2D as usize] = Some(24);
        table[GENERATE_MIPMAP as usize] = Some(2);
        table[PIXEL_STORE_I as usize] = Some(6);
        table[FRAMEBUFFER_CREATE as usize] = Some(4);
        table[FRAMEBUFFER_DELETE as usize] = Some(4);
        table[BIND_FRAMEBUFFER as usize] = Some(6);
        table[FRAMEBUFFER_TEXTURE_2D as usize] = Some(14);
        table[VIEWPORT as usize] = Some(16);
        table[CLEAR_COLOR as usize] = Some(16);
        table[CLEAR as usize] = Some(1);
        table[ENABLE as usize] = Some(2);
        table[DISABLE as usize] = Some(2);
        table[DEPTH_FUNC as usize] = Some(2);
        table[DEPTH_MASK as usize] = Some(1);
        table[BLEND_FUNC as usize] = Some(4);
        table[BLEND_EQUATION as usize] = Some(2);
        table[BLEND_COLOR as usize] = Some(16);
        table[CULL_FACE as usize] = Some(2);
        table[FRONT_FACE as usize] = Some(2);
        table[CLEAR_DEPTH as usize] = Some(4);
        table[CLEAR_STENCIL as usize] = Some(4);
        table[POLYGON_OFFSET as usize] = Some(8);
        table[DRAW_ARRAYS as usize] = Some(10);
        table[DRAW_ELEMENTS as usize] = Some(12);
        table[BLEND_FUNC_SEPARATE as usize] = Some(8);
        table[BLEND_EQUATION_SEPARATE as usize] = Some(4);
        table[TEX_IMAGE_3D as usize] = Some(28);
        table[TEX_SUB_IMAGE_2D as usize] = Some(28);
        table[RENDERBUFFER_CREATE as usize] = Some(4);
        table[BIND_RENDERBUFFER as usize] = Some(6);
        table[RENDERBUFFER_STORAGE as usize] = Some(16);
        table[FRAMEBUFFER_RENDERBUFFER as usize] = Some(8);
        table[COLOR_MASK as usize] = Some(4);
        table[UNIFORM_2I as usize] = Some(12);
        table[UNIFORM_3I as usize] = Some(16);
        table[UNIFORM_4I as usize] = Some(20);
        table[TEX_STORAGE_2D as usize] = Some(15);
        table[TEX_STORAGE_3D as usize] = Some(19);
        table[TEX_SUB_IMAGE_3D as usize] = Some(36);
        table[BIND_BUFFER_BASE as usize] = Some(10);
        table[DRAW_ARRAYS_INSTANCED as usize] = Some(14);
        table[DRAW_ELEMENTS_INSTANCED as usize] = Some(16);
        table[VERTEX_ATTRIB_NFV as usize] = Some(12);
        table[UNIFORM_BLOCK_BINDING as usize] = Some(12);
        table[BIND_ATTRIB_LOCATION as usize] = Some(12);
        table[SCISSOR as usize] = Some(16);
        table[STENCIL_FUNC as usize] = Some(10);
        table[STENCIL_OP as usize] = Some(6);
        table[STENCIL_MASK as usize] = Some(4);
        table[SAMPLER_CREATE as usize] = Some(4);
        table[SAMPLER_DELETE as usize] = Some(4);
        table[SAMPLER_BIND as usize] = Some(8);
        table[SAMPLER_PARAM_I as usize] = Some(10);
        table[SAMPLER_PARAM_F as usize] = Some(10);
        table[STENCIL_FUNC_SEPARATE as usize] = Some(12);
        table[STENCIL_OP_SEPARATE as usize] = Some(8);
        table[RENDERBUFFER_STORAGE_MS as usize] = Some(16);
        table[CLEAR_BUFFER_FV as usize] = Some(22);
        table[CLEAR_BUFFER_IV as usize] = Some(22);
        table[CLEAR_BUFFER_FI as usize] = Some(14);
        table[BIND_BUFFER_RANGE as usize] = Some(18);
        table[BLIT_FRAMEBUFFER as usize] = Some(36);

        table
    }
}

pub mod wgpu_opcode {
    pub const BUFFER_CREATE: u8 = 0;
    pub const TEXTURE_CREATE: u8 = 1;
    pub const TEXTURE_VIEW_CREATE: u8 = 2;
    pub const SAMPLER_CREATE: u8 = 3;
    pub const BIND_GROUP_LAYOUT_CREATE: u8 = 4;
    pub const BIND_GROUP_CREATE: u8 = 5;
    pub const PIPELINE_LAYOUT_CREATE: u8 = 6;
    pub const SHADER_MODULE_CREATE: u8 = 7;
    pub const RENDER_PIPELINE_CREATE: u8 = 8;
    pub const COMPUTE_PIPELINE_CREATE: u8 = 9;
    pub const QUERY_SET_CREATE: u8 = 10;
    pub const RENDER_BUNDLE_ENCODER_CREATE: u8 = 11;
    pub const RESOURCE_DESTROY: u8 = 12;

    pub const CANVAS_CONFIGURE: u8 = 13;
    pub const CANVAS_GET_CURRENT_TEXTURE: u8 = 14;

    pub const QUEUE_WRITE_BUFFER: u8 = 15;
    pub const QUEUE_WRITE_TEXTURE: u8 = 16;
    pub const QUEUE_SUBMIT: u8 = 17;

    pub const ENC_BEGIN_RENDER_PASS: u8 = 18;
    pub const ENC_COPY_BUFFER_TO_BUFFER: u8 = 19;
    pub const ENC_COPY_TEXTURE_TO_TEXTURE: u8 = 20;
    pub const ENC_COPY_TEXTURE_TO_BUFFER: u8 = 21;
    pub const ENC_COPY_BUFFER_TO_TEXTURE: u8 = 22;
    pub const ENC_FINISH: u8 = 23;

    pub const PASS_SET_PIPELINE: u8 = 24;
    pub const PASS_SET_BIND_GROUP: u8 = 25;
    pub const PASS_SET_VERTEX_BUFFER: u8 = 26;
    pub const PASS_SET_INDEX_BUFFER: u8 = 27;
    pub const PASS_SET_VIEWPORT: u8 = 28;
    pub const PASS_SET_SCISSOR_RECT: u8 = 29;
    pub const PASS_SET_BLEND_CONSTANT: u8 = 30;
    pub const PASS_SET_STENCIL_REFERENCE: u8 = 31;
    pub const PASS_DRAW: u8 = 32;
    pub const PASS_DRAW_INDEXED: u8 = 33;
    pub const PASS_DRAW_INDIRECT: u8 = 34;
    pub const PASS_DRAW_INDEXED_INDIRECT: u8 = 35;
    pub const PASS_END: u8 = 36;

    pub const ENC_BEGIN_COMPUTE_PASS: u8 = 37;
    pub const PASS_DISPATCH_WORKGROUPS: u8 = 38;
    pub const PASS_DISPATCH_WORKGROUPS_INDIRECT: u8 = 39;
    pub const PASS_SET_BIND_GROUP_DYNAMIC: u8 = 40;

    pub const MAX_OPCODE: u8 = PASS_SET_BIND_GROUP_DYNAMIC;

    pub const NAMES: &[(&str, u8)] = &[
        ("BUFFER_CREATE", BUFFER_CREATE),
        ("TEXTURE_CREATE", TEXTURE_CREATE),
        ("TEXTURE_VIEW_CREATE", TEXTURE_VIEW_CREATE),
        ("SAMPLER_CREATE", SAMPLER_CREATE),
        ("BIND_GROUP_LAYOUT_CREATE", BIND_GROUP_LAYOUT_CREATE),
        ("BIND_GROUP_CREATE", BIND_GROUP_CREATE),
        ("PIPELINE_LAYOUT_CREATE", PIPELINE_LAYOUT_CREATE),
        ("SHADER_MODULE_CREATE", SHADER_MODULE_CREATE),
        ("RENDER_PIPELINE_CREATE", RENDER_PIPELINE_CREATE),
        ("COMPUTE_PIPELINE_CREATE", COMPUTE_PIPELINE_CREATE),
        ("QUERY_SET_CREATE", QUERY_SET_CREATE),
        ("RENDER_BUNDLE_ENCODER_CREATE", RENDER_BUNDLE_ENCODER_CREATE),
        ("RESOURCE_DESTROY", RESOURCE_DESTROY),
        ("CANVAS_CONFIGURE", CANVAS_CONFIGURE),
        ("CANVAS_GET_CURRENT_TEXTURE", CANVAS_GET_CURRENT_TEXTURE),
        ("QUEUE_WRITE_BUFFER", QUEUE_WRITE_BUFFER),
        ("QUEUE_WRITE_TEXTURE", QUEUE_WRITE_TEXTURE),
        ("QUEUE_SUBMIT", QUEUE_SUBMIT),
        ("ENC_BEGIN_RENDER_PASS", ENC_BEGIN_RENDER_PASS),
        ("ENC_COPY_BUFFER_TO_BUFFER", ENC_COPY_BUFFER_TO_BUFFER),
        ("ENC_COPY_TEXTURE_TO_TEXTURE", ENC_COPY_TEXTURE_TO_TEXTURE),
        ("ENC_COPY_TEXTURE_TO_BUFFER", ENC_COPY_TEXTURE_TO_BUFFER),
        ("ENC_COPY_BUFFER_TO_TEXTURE", ENC_COPY_BUFFER_TO_TEXTURE),
        ("ENC_FINISH", ENC_FINISH),
        ("PASS_SET_PIPELINE", PASS_SET_PIPELINE),
        ("PASS_SET_BIND_GROUP", PASS_SET_BIND_GROUP),
        ("PASS_SET_VERTEX_BUFFER", PASS_SET_VERTEX_BUFFER),
        ("PASS_SET_INDEX_BUFFER", PASS_SET_INDEX_BUFFER),
        ("PASS_SET_VIEWPORT", PASS_SET_VIEWPORT),
        ("PASS_SET_SCISSOR_RECT", PASS_SET_SCISSOR_RECT),
        ("PASS_SET_BLEND_CONSTANT", PASS_SET_BLEND_CONSTANT),
        ("PASS_SET_STENCIL_REFERENCE", PASS_SET_STENCIL_REFERENCE),
        ("PASS_DRAW", PASS_DRAW),
        ("PASS_DRAW_INDEXED", PASS_DRAW_INDEXED),
        ("PASS_DRAW_INDIRECT", PASS_DRAW_INDIRECT),
        ("PASS_DRAW_INDEXED_INDIRECT", PASS_DRAW_INDEXED_INDIRECT),
        ("PASS_END", PASS_END),
        ("ENC_BEGIN_COMPUTE_PASS", ENC_BEGIN_COMPUTE_PASS),
        ("PASS_DISPATCH_WORKGROUPS", PASS_DISPATCH_WORKGROUPS),
        ("PASS_DISPATCH_WORKGROUPS_INDIRECT", PASS_DISPATCH_WORKGROUPS_INDIRECT),
        ("PASS_SET_BIND_GROUP_DYNAMIC", PASS_SET_BIND_GROUP_DYNAMIC),
    ];

    pub const PAYLOAD_LEN: [Option<u16>; (MAX_OPCODE as usize) + 1] = build_payload_len();

    const fn build_payload_len() -> [Option<u16>; (MAX_OPCODE as usize) + 1] {
        let mut table = [None; (MAX_OPCODE as usize) + 1];
        table[BUFFER_CREATE as usize] = Some(8);
        table[TEXTURE_CREATE as usize] = Some(8);
        table[TEXTURE_VIEW_CREATE as usize] = Some(12);
        table[SAMPLER_CREATE as usize] = Some(8);
        table[BIND_GROUP_LAYOUT_CREATE as usize] = Some(8);
        table[BIND_GROUP_CREATE as usize] = Some(8);
        table[PIPELINE_LAYOUT_CREATE as usize] = Some(8);
        table[SHADER_MODULE_CREATE as usize] = Some(8);
        table[RENDER_PIPELINE_CREATE as usize] = Some(8);
        table[COMPUTE_PIPELINE_CREATE as usize] = Some(8);
        table[QUERY_SET_CREATE as usize] = Some(8);
        table[RENDER_BUNDLE_ENCODER_CREATE as usize] = Some(8);
        table[RESOURCE_DESTROY as usize] = Some(4);
        table[CANVAS_CONFIGURE as usize] = Some(9);
        table[CANVAS_GET_CURRENT_TEXTURE as usize] = Some(12);
        table[QUEUE_WRITE_BUFFER as usize] = Some(16);
        table[QUEUE_WRITE_TEXTURE as usize] = Some(16); // dest+data+size+layout ranges
        table[QUEUE_SUBMIT as usize] = None;
        table[ENC_BEGIN_RENDER_PASS as usize] = Some(12);
        table[ENC_COPY_BUFFER_TO_BUFFER as usize] = Some(36);
        table[ENC_COPY_TEXTURE_TO_TEXTURE as usize] = Some(8);
        table[ENC_COPY_TEXTURE_TO_BUFFER as usize] = Some(8);
        table[ENC_COPY_BUFFER_TO_TEXTURE as usize] = Some(8);
        table[ENC_FINISH as usize] = Some(8);
        table[PASS_SET_PIPELINE as usize] = Some(8);
        table[PASS_SET_BIND_GROUP as usize] = Some(12);
        table[PASS_SET_VERTEX_BUFFER as usize] = Some(20); // pass+slot+buffer+u64 offset
        table[PASS_SET_INDEX_BUFFER as usize] = Some(17);
        table[PASS_SET_VIEWPORT as usize] = Some(28);
        table[PASS_SET_SCISSOR_RECT as usize] = Some(20);
        table[PASS_SET_BLEND_CONSTANT as usize] = Some(20);
        table[PASS_SET_STENCIL_REFERENCE as usize] = Some(8);
        table[PASS_DRAW as usize] = Some(20);
        table[PASS_DRAW_INDEXED as usize] = Some(24);
        table[PASS_DRAW_INDIRECT as usize] = Some(16);
        table[PASS_DRAW_INDEXED_INDIRECT as usize] = Some(16);
        table[PASS_END as usize] = Some(4);
        table[ENC_BEGIN_COMPUTE_PASS as usize] = Some(12);
        table[PASS_DISPATCH_WORKGROUPS as usize] = Some(16);
        table[PASS_DISPATCH_WORKGROUPS_INDIRECT as usize] = Some(16);
        table
    }
}
