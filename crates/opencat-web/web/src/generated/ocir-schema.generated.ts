

export const IR_MAGIC: [number, number, number, number] = [0x4f, 0x43, 0x49, 0x52];

export const IR_VERSION: number = 11;


export const IR_COMPRESSED_MAGIC: [number, number, number, number] = [0x4f, 0x43, 0x5a, 0x31];

export const IR_COMPRESSED_VERSION: number = 1;

export const CODEC_DEFLATE_RAW: number = 1;

export const CONTAINER_HEADER_LEN: number = 16;



export const SECTION = {
    OPS: 1,
    F32_POOL: 2,
    BYTES: 3,
    BYTE_RANGES: 4,
    STRINGS_UTF8: 5,
    STRING_RANGES: 6,
    PAINTS: 7,
    PATHS: 8,
    CHILDREN: 9,
    EFFECTS: 10,
    SUBTREES: 11,
    GENERATED_IMAGES: 12,
    GPU_STREAMS: 13,
} as const;

export type SectionId = (typeof SECTION)[keyof typeof SECTION];


export const OP = {
    SAVE: 0,
    SAVE_LAYER: 1,
    SAVE_BACKDROP_LAYER: 49,
    RESTORE: 2,
    RESTORE_TO_COUNT: 3,
    TRANSLATE: 4,
    SCALE: 5,
    ROTATE: 6,
    SKEW: 7,
    CONCAT: 8,
    SET_FILL_STYLE: 9,
    SET_STROKE_STYLE: 10,
    SET_LINE_WIDTH: 11,
    SET_LINE_CAP: 12,
    SET_LINE_JOIN: 13,
    SET_LINE_DASH: 14,
    CLEAR_LINE_DASH: 15,
    SET_GLOBAL_ALPHA: 16,
    SET_ANTI_ALIAS: 17,
    BEGIN_PATH: 18,
    PATH_OP: 19,
    FILL_PATH: 20,
    STROKE_PATH: 21,
    CLIP_PATH: 22,
    CLEAR: 23,
    PAINT: 24,
    RECT: 25,
    R_RECT: 26,
    D_RRECT: 27,
    OVAL: 28,
    CIRCLE: 29,
    ARC: 30,
    LINE: 31,
    POINTS: 32,
    DRAW_PATH: 33,
    IMAGE: 34,
    IMAGE_RECT: 35,
    RUNTIME_EFFECT: 36,
    REPLAY_RANGE: 37,
    DRAW_SUBTREE_PICTURE: 38,
    LOTTIE_RECT: 39,
    FILL_PATTERN: 50,
    STROKE_PATTERN: 52,
    FILL_OVAL_BATCH: 51,
    MASK_CLIP: 53,
    SET_STYLE_LINEAR_GRADIENT: 54,
    SET_STYLE_RADIAL_GRADIENT: 55,
    SET_BLEND_MODE: 56,
    BACKDROP_ROOT_START: 57,
    BACKDROP_ROOT_END: 58,
    PATH_MOVE_TO: 40,
    PATH_LINE_TO: 41,
    PATH_QUAD_TO: 42,
    PATH_CUBIC_TO: 43,
    PATH_CLOSE: 44,
    PATH_ADD_RECT: 45,
    PATH_ADD_RRECT: 46,
    PATH_ADD_OVAL: 47,
    PATH_ADD_ARC: 48,
} as const;

export type Opcode = (typeof OP)[keyof typeof OP];

export const OPCODE_PAYLOAD_LEN: readonly number[] = [0, 25, 0, 4, 8, 8, 12, 8, 36, 4, 4, 4, 4, 4, 12, 0, 4, 1, 0, 0, 0, 0, 2, 16, 4, 20, 52, 100, 20, 16, 29, 20, 16, 8, 25, 50, 32, 8, 12, 24, 8, 8, 16, 24, 0, 16, 20, 16, 24, 41, 61, 16, 62, 21, 25, 33, 1, 0, 0];

export const OPCODE_FIELDS: readonly (readonly { name: string; bytes: number }[])[] = [
    [], // 0
    [{ name: "flags", bytes: 1 }, { name: "bounds", bytes: 16 }, { name: "paint", bytes: 4 }, { name: "alpha", bytes: 4 }], // 1
    [], // 2
    [{ name: "count", bytes: 4 }], // 3
    [{ name: "x", bytes: 4 }, { name: "y", bytes: 4 }], // 4
    [{ name: "x", bytes: 4 }, { name: "y", bytes: 4 }], // 5
    [{ name: "degrees", bytes: 4 }, { name: "cx", bytes: 4 }, { name: "cy", bytes: 4 }], // 6
    [{ name: "sx", bytes: 4 }, { name: "sy", bytes: 4 }], // 7
    [{ name: "matrix", bytes: 36 }], // 8
    [{ name: "color", bytes: 4 }], // 9
    [{ name: "color", bytes: 4 }], // 10
    [{ name: "width", bytes: 4 }], // 11
    [{ name: "cap", bytes: 4 }], // 12
    [{ name: "join", bytes: 4 }], // 13
    [{ name: "start", bytes: 4 }, { name: "len", bytes: 4 }, { name: "phase", bytes: 4 }], // 14
    [], // 15
    [{ name: "alpha", bytes: 4 }], // 16
    [{ name: "enabled", bytes: 1 }], // 17
    [], // 18
    [], // 19
    [], // 20
    [], // 21
    [{ name: "anti_alias", bytes: 1 }, { name: "fill_type", bytes: 1 }], // 22
    [{ name: "color", bytes: 16 }], // 23
    [{ name: "paint", bytes: 4 }], // 24
    [{ name: "rect", bytes: 16 }, { name: "paint", bytes: 4 }], // 25
    [{ name: "rect", bytes: 16 }, { name: "radii", bytes: 32 }, { name: "paint", bytes: 4 }], // 26
    [{ name: "outer", bytes: 48 }, { name: "inner", bytes: 48 }, { name: "paint", bytes: 4 }], // 27
    [{ name: "rect", bytes: 16 }, { name: "paint", bytes: 4 }], // 28
    [{ name: "cx", bytes: 4 }, { name: "cy", bytes: 4 }, { name: "radius", bytes: 4 }, { name: "paint", bytes: 4 }], // 29
    [{ name: "rect", bytes: 16 }, { name: "start", bytes: 4 }, { name: "sweep", bytes: 4 }, { name: "use_center", bytes: 1 }, { name: "paint", bytes: 4 }], // 30
    [{ name: "x0", bytes: 4 }, { name: "y0", bytes: 4 }, { name: "x1", bytes: 4 }, { name: "y1", bytes: 4 }, { name: "paint", bytes: 4 }], // 31
    [{ name: "mode", bytes: 4 }, { name: "start", bytes: 4 }, { name: "len", bytes: 4 }, { name: "paint", bytes: 4 }], // 32
    [{ name: "path", bytes: 4 }, { name: "paint", bytes: 4 }], // 33
    [{ name: "tag", bytes: 1 }, { name: "id_slot", bytes: 12 }, { name: "x", bytes: 4 }, { name: "y", bytes: 4 }, { name: "paint", bytes: 4 }], // 34
    [{ name: "tag", bytes: 1 }, { name: "id_slot", bytes: 12 }, { name: "has_src", bytes: 1 }, { name: "src", bytes: 16 }, { name: "dst", bytes: 16 }, { name: "paint", bytes: 4 }], // 35
    [{ name: "effect", bytes: 4 }, { name: "uniforms", bytes: 4 }, { name: "children_start", bytes: 4 }, { name: "children_len", bytes: 4 }, { name: "dst", bytes: 16 }], // 36
    [{ name: "start_op", bytes: 4 }, { name: "op_len", bytes: 4 }], // 37
    [{ name: "subtree", bytes: 4 }, { name: "x", bytes: 4 }, { name: "y", bytes: 4 }], // 38
    [{ name: "bundle_id", bytes: 4 }, { name: "frame", bytes: 4 }, { name: "dst", bytes: 16 }], // 39
    [{ name: "x", bytes: 4 }, { name: "y", bytes: 4 }], // 40
    [{ name: "x", bytes: 4 }, { name: "y", bytes: 4 }], // 41
    [{ name: "cx", bytes: 4 }, { name: "cy", bytes: 4 }, { name: "x", bytes: 4 }, { name: "y", bytes: 4 }], // 42
    [{ name: "c1x", bytes: 4 }, { name: "c1y", bytes: 4 }, { name: "c2x", bytes: 4 }, { name: "c2y", bytes: 4 }, { name: "x", bytes: 4 }, { name: "y", bytes: 4 }], // 43
    [], // 44
    [{ name: "x", bytes: 4 }, { name: "y", bytes: 4 }, { name: "width", bytes: 4 }, { name: "height", bytes: 4 }], // 45
    [{ name: "x", bytes: 4 }, { name: "y", bytes: 4 }, { name: "width", bytes: 4 }, { name: "height", bytes: 4 }, { name: "radius", bytes: 4 }], // 46
    [{ name: "x", bytes: 4 }, { name: "y", bytes: 4 }, { name: "width", bytes: 4 }, { name: "height", bytes: 4 }], // 47
    [{ name: "x", bytes: 4 }, { name: "y", bytes: 4 }, { name: "width", bytes: 4 }, { name: "height", bytes: 4 }, { name: "start_angle", bytes: 4 }, { name: "sweep_angle", bytes: 4 }], // 48
    [{ name: "flags", bytes: 1 }, { name: "bounds", bytes: 16 }, { name: "paint", bytes: 4 }, { name: "alpha", bytes: 4 }, { name: "radii", bytes: 16 }], // 49
    [{ name: "path", bytes: 4 }, { name: "subtree", bytes: 4 }, { name: "tile", bytes: 16 }, { name: "transform", bytes: 24 }, { name: "opacity", bytes: 4 }, { name: "flags", bytes: 1 }, { name: "rasterize_at", bytes: 8 }], // 50
    [{ name: "rect_pool_start", bytes: 4 }, { name: "rect_len", bytes: 4 }, { name: "color_start", bytes: 4 }, { name: "color_len", bytes: 4 }], // 51
    [{ name: "path", bytes: 4 }, { name: "subtree", bytes: 4 }, { name: "tile", bytes: 16 }, { name: "transform", bytes: 24 }, { name: "opacity", bytes: 4 }, { name: "width", bytes: 4 }, { name: "cap", bytes: 1 }, { name: "join", bytes: 1 }, { name: "miter", bytes: 4 }], // 52
    [{ name: "subtree", bytes: 4 }, { name: "kind", bytes: 1 }, { name: "region", bytes: 16 }], // 53
    [{ name: "stroke", bytes: 1 }, { name: "start", bytes: 8 }, { name: "end", bytes: 8 }, { name: "pool_start", bytes: 4 }, { name: "len", bytes: 4 }], // 54
    [{ name: "stroke", bytes: 1 }, { name: "circles", bytes: 24 }, { name: "pool_start", bytes: 4 }, { name: "len", bytes: 4 }], // 55
    [{ name: "mode", bytes: 1 }], // 56
    [], // 57
    [], // 58
];


         export const GLOP = {
    SHADER_CREATE: 0,
    SHADER_SOURCE: 1,
    COMPILE_SHADER: 2,
    SHADER_DELETE: 3,
    PROGRAM_CREATE: 4,
    PROGRAM_ATTACH: 5,
    PROGRAM_LINK: 6,
    PROGRAM_DELETE: 7,
    PROGRAM_USE: 8,
    BUFFER_CREATE: 9,
    BUFFER_BIND: 10,
    BUFFER_DATA: 11,
    BUFFER_DATA_NULL: 12,
    BUFFER_DELETE: 13,
    VAO_CREATE: 14,
    VAO_BIND: 15,
    VAO_DELETE: 16,
    ATTRIB_ENABLE: 17,
    ATTRIB_DISABLE: 18,
    ATTRIB_POINTER: 19,
    ATTRIB_DIVISOR: 20,
    UNIFORM_1F: 21,
    UNIFORM_2F: 22,
    UNIFORM_3F: 23,
    UNIFORM_4F: 24,
    UNIFORM_1I: 25,
    UNIFORM_NF: 26,
    UNIFORM_NI: 27,
    UNIFORM_MATRIX_4F: 28,
    TEXTURE_CREATE: 29,
    TEXTURE_DELETE: 30,
    TEXTURE_ACTIVE: 31,
    TEXTURE_BIND: 32,
    TEX_PARAM_I: 33,
    TEX_PARAM_F: 34,
    TEX_IMAGE_2D: 35,
    GENERATE_MIPMAP: 36,
    PIXEL_STORE_I: 37,
    FRAMEBUFFER_CREATE: 38,
    FRAMEBUFFER_DELETE: 39,
    BIND_FRAMEBUFFER: 40,
    FRAMEBUFFER_TEXTURE_2D: 41,
    VIEWPORT: 42,
    CLEAR_COLOR: 43,
    CLEAR: 44,
    ENABLE: 45,
    DISABLE: 46,
    DEPTH_FUNC: 47,
    DEPTH_MASK: 48,
    BLEND_FUNC: 49,
    BLEND_EQUATION: 50,
    BLEND_COLOR: 51,
    CULL_FACE: 52,
    FRONT_FACE: 53,
    CLEAR_DEPTH: 54,
    CLEAR_STENCIL: 55,
    POLYGON_OFFSET: 56,
    DRAW_ARRAYS: 57,
    DRAW_ELEMENTS: 58,
    BLEND_FUNC_SEPARATE: 59,
    BLEND_EQUATION_SEPARATE: 60,
    TEX_IMAGE_3D: 61,
    TEX_SUB_IMAGE_2D: 62,
    RENDERBUFFER_CREATE: 64,
    BIND_RENDERBUFFER: 65,
    RENDERBUFFER_STORAGE: 66,
    FRAMEBUFFER_RENDERBUFFER: 67,
    COLOR_MASK: 68,
    UNIFORM_2I: 69,
    UNIFORM_3I: 70,
    UNIFORM_4I: 71,
    TEX_STORAGE_2D: 72,
    TEX_STORAGE_3D: 73,
    TEX_SUB_IMAGE_3D: 74,
    BIND_BUFFER_BASE: 75,
    DRAW_ARRAYS_INSTANCED: 76,
    DRAW_ELEMENTS_INSTANCED: 77,
    VERTEX_ATTRIB_NFV: 78,
    UNIFORM_BLOCK_BINDING: 79,
    BIND_ATTRIB_LOCATION: 80,
    SCISSOR: 81,
    STENCIL_FUNC: 82,
    STENCIL_OP: 83,
    STENCIL_MASK: 84,
    DRAW_BUFFERS: 85,
    SAMPLER_CREATE: 86,
    SAMPLER_DELETE: 87,
    SAMPLER_BIND: 88,
    SAMPLER_PARAM_I: 89,
    SAMPLER_PARAM_F: 90,
    STENCIL_FUNC_SEPARATE: 91,
    STENCIL_OP_SEPARATE: 92,
    RENDERBUFFER_STORAGE_MS: 93,
    CLEAR_BUFFER_FV: 94,
    CLEAR_BUFFER_IV: 95,
    CLEAR_BUFFER_FI: 96,
    BIND_BUFFER_RANGE: 97,
    BLIT_FRAMEBUFFER: 98,
} as const;

         export const GLOP_PAYLOAD_LEN: readonly number[] = [6, 8, 4, 4, 4, 8, 4, 4, 4, 4, 6, 8, 8, 4, 4, 4, 4, 4, 4, 16, 8, 8, 12, 16, 20, 8, -1, -1, -1, 4, 4, 1, 6, 8, 8, 24, 2, 6, 4, 4, 6, 14, 16, 16, 1, 2, 2, 2, 1, 4, 2, 16, 2, 2, 4, 4, 8, 10, 12, 8, 4, 28, 28, -1, 4, 6, 16, 8, 4, 12, 16, 20, 15, 19, 36, 10, 14, 16, 12, 12, 12, 16, 10, 6, 4, -1, 4, 4, 8, 10, 10, 12, 8, 16, 22, 22, 14, 18, 36] as const;



         export const WGPU_BACKEND_WEBGL2: number = 0;

         export const WGPU_BACKEND_WEBGPU: number = 1;

         export const WGPU = {
    BUFFER_CREATE: 0,
    TEXTURE_CREATE: 1,
    TEXTURE_VIEW_CREATE: 2,
    SAMPLER_CREATE: 3,
    BIND_GROUP_LAYOUT_CREATE: 4,
    BIND_GROUP_CREATE: 5,
    PIPELINE_LAYOUT_CREATE: 6,
    SHADER_MODULE_CREATE: 7,
    RENDER_PIPELINE_CREATE: 8,
    COMPUTE_PIPELINE_CREATE: 9,
    QUERY_SET_CREATE: 10,
    RENDER_BUNDLE_ENCODER_CREATE: 11,
    RESOURCE_DESTROY: 12,
    CANVAS_CONFIGURE: 13,
    CANVAS_GET_CURRENT_TEXTURE: 14,
    QUEUE_WRITE_BUFFER: 15,
    QUEUE_WRITE_TEXTURE: 16,
    QUEUE_SUBMIT: 17,
    ENC_BEGIN_RENDER_PASS: 18,
    ENC_COPY_BUFFER_TO_BUFFER: 19,
    ENC_COPY_TEXTURE_TO_TEXTURE: 20,
    ENC_COPY_TEXTURE_TO_BUFFER: 21,
    ENC_COPY_BUFFER_TO_TEXTURE: 22,
    ENC_FINISH: 23,
    PASS_SET_PIPELINE: 24,
    PASS_SET_BIND_GROUP: 25,
    PASS_SET_VERTEX_BUFFER: 26,
    PASS_SET_INDEX_BUFFER: 27,
    PASS_SET_VIEWPORT: 28,
    PASS_SET_SCISSOR_RECT: 29,
    PASS_SET_BLEND_CONSTANT: 30,
    PASS_SET_STENCIL_REFERENCE: 31,
    PASS_DRAW: 32,
    PASS_DRAW_INDEXED: 33,
    PASS_DRAW_INDIRECT: 34,
    PASS_DRAW_INDEXED_INDIRECT: 35,
    PASS_END: 36,
    ENC_BEGIN_COMPUTE_PASS: 37,
    PASS_DISPATCH_WORKGROUPS: 38,
    PASS_DISPATCH_WORKGROUPS_INDIRECT: 39,
    PASS_SET_BIND_GROUP_DYNAMIC: 40,
} as const;

         export const WGPU_PAYLOAD_LEN: readonly number[] = [8, 8, 12, 8, 8, 8, 8, 8, 8, 8, 8, 8, 4, 9, 12, 16, 16, -1, 12, 36, 8, 8, 8, 8, 8, 12, 20, 17, 28, 20, 20, 8, 20, 24, 16, 16, 4, 12, 16, 16, -1] as const;



export const PATH_OP_SUB = {
    MOVE_TO: 0,
    LINE_TO: 1,
    QUAD_TO: 2,
    CUBIC_TO: 3,
    CLOSE: 4,
    ADD_RECT: 5,
    ADD_RRECT: 6,
    ADD_OVAL: 7,
    ADD_ARC: 8,
} as const;

export const PATH_OP_F32_WIDTHS: readonly number[] = [2, 2, 4, 6, 0, 4, 5, 4, 6];

export type PathOpSub = (typeof PATH_OP_SUB)[keyof typeof PATH_OP_SUB];


export const LINE_CAP = { BUTT: 0, ROUND: 1, SQUARE: 2 } as const;
export type LineCap = (typeof LINE_CAP)[keyof typeof LINE_CAP];

export const LINE_JOIN = { MITER: 0, ROUND: 1, BEVEL: 2 } as const;
export type LineJoin = (typeof LINE_JOIN)[keyof typeof LINE_JOIN];

export const POINT_MODE = { POINTS: 0, LINES: 1, POLYGON: 2 } as const;
export type PointMode = (typeof POINT_MODE)[keyof typeof POINT_MODE];

export const PAINT_STYLE = { FILL: 0, STROKE: 1 } as const;
export type PaintStyle = (typeof PAINT_STYLE)[keyof typeof PAINT_STYLE];

export const STROKE_CAP = { BUTT: 0, ROUND: 1, SQUARE: 2 } as const;
export type StrokeCap = (typeof STROKE_CAP)[keyof typeof STROKE_CAP];

export const STROKE_JOIN = { MITER: 0, ROUND: 1, BEVEL: 2 } as const;
export type StrokeJoin = (typeof STROKE_JOIN)[keyof typeof STROKE_JOIN];

export const BLEND_MODE = {
    CLEAR: 0,
    SRC: 1,
    DST: 2,
    SRC_OVER: 3,
    DST_OVER: 4,
    SRC_IN: 5,
    DST_IN: 6,
    SRC_OUT: 7,
    DST_OUT: 8,
    SRC_A_TOP: 9,
    DST_A_TOP: 10,
    XOR: 11,
    PLUS: 12,
    MODULATE: 13,
    SCREEN: 14,
    OVERLAY: 15,
    DARKEN: 16,
    LIGHTEN: 17,
    COLOR_DODGE: 18,
    COLOR_BURN: 19,
    HARD_LIGHT: 20,
    SOFT_LIGHT: 21,
    DIFFERENCE: 22,
    EXCLUSION: 23,
    MULTIPLY: 24,
    HUE: 25,
    SATURATION: 26,
    COLOR: 27,
    LUMINOSITY: 28,
} as const;
export type BlendMode = (typeof BLEND_MODE)[keyof typeof BLEND_MODE];

export const TILE_MODE = { CLAMP: 0, REPEAT: 1, MIRROR: 2, DECAL: 3 } as const;
export type TileMode = (typeof TILE_MODE)[keyof typeof TILE_MODE];

export const BLUR_STYLE = { NORMAL: 0, INNER: 1, SOLID: 2, OUTER: 3 } as const;
export type BlurStyle = (typeof BLUR_STYLE)[keyof typeof BLUR_STYLE];

export const FILL_TYPE = { WINDING: 0, EVEN_ODD: 1 } as const;
export type FillType = (typeof FILL_TYPE)[keyof typeof FILL_TYPE];

export const IMAGE_REF_TAG = { STATIC: 0, VIDEO_FRAME: 1, GENERATED: 2, ENCODED: 3 } as const;
export type ImageRefTag = (typeof IMAGE_REF_TAG)[keyof typeof IMAGE_REF_TAG];

export const IMAGE_REF_ID_SLOT_BYTES = 12;

export type ImageRefSlotField = { name: string; bytes: number };

export const IMAGE_REF_SLOT_LAYOUT: Record<ImageRefTag, ImageRefSlotField[]> = {
  0: [{ name: 'string_id', bytes: 4 }, { name: 'time_micros', bytes: 8 }],
  1: [{ name: 'string_id', bytes: 4 }, { name: 'time_micros', bytes: 8 }],
  2: [{ name: 'generated_id', bytes: 8 }, { name: 'reserved', bytes: 4 }],
  3: [{ name: 'byte_range_id', bytes: 4 }, { name: 'reserved', bytes: 8 }],
};

export const CHILD_REF_KIND = { IMAGE: 0, PICTURE: 1, SHADER: 2, SUBTREE_PICTURE: 3 } as const;
export type ChildRefKind = (typeof CHILD_REF_KIND)[keyof typeof CHILD_REF_KIND];
