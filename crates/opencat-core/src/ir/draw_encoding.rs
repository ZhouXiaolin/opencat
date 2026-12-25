
use super::draw_op::*;
use super::draw_types::*;
use super::media_plan::FrameGeneratedImage;
use crate::canvas::paint::{
    BlendMode, BlurStyle, ColorFilterSpec, FillSpec, FilterChainSpec, FilterInput, FilterPrimKind,
    ImageFilterSpec, LightSpec, MaskFilterSpec, PaintSpec, PaintStyle, PathEffectSpec,
    ShaderSpec as PaintShaderSpec, StrokeCap, StrokeJoin, TileMode, TransferFn,
};
use crate::ir::RenderFrame;


pub const IR_MAGIC: [u8; 4] = *b"OCIR";

pub const IR_VERSION: u32 = 11;

pub mod section {
    pub const OPS: u32 = 1;
    pub const F32_POOL: u32 = 2;
    pub const BYTES: u32 = 3;
    pub const BYTE_RANGES: u32 = 4;
    pub const STRINGS_UTF8: u32 = 5;
    pub const STRING_RANGES: u32 = 6;
    pub const PAINTS: u32 = 7;
    pub const PATHS: u32 = 8;
    pub const CHILDREN: u32 = 9;
    pub const EFFECTS: u32 = 10;
    pub const SUBTREES: u32 = 11;
    pub const GENERATED_IMAGES: u32 = 12;
    pub const GPU_STREAMS: u32 = 13;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodeError(pub String);

impl std::fmt::Display for EncodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for EncodeError {}

pub mod opcode {
    pub const SAVE: u16 = 0;
    pub const SAVE_LAYER: u16 = 1;
    pub const RESTORE: u16 = 2;
    pub const RESTORE_TO_COUNT: u16 = 3;
    pub const TRANSLATE: u16 = 4;
    pub const SCALE: u16 = 5;
    pub const ROTATE: u16 = 6;
    pub const SKEW: u16 = 7;
    pub const CONCAT: u16 = 8;
    pub const SET_FILL_STYLE: u16 = 9;
    pub const SET_STROKE_STYLE: u16 = 10;
    pub const SET_LINE_WIDTH: u16 = 11;
    pub const SET_LINE_CAP: u16 = 12;
    pub const SET_LINE_JOIN: u16 = 13;
    pub const SET_LINE_DASH: u16 = 14;
    pub const CLEAR_LINE_DASH: u16 = 15;
    pub const SET_GLOBAL_ALPHA: u16 = 16;
    pub const SET_ANTI_ALIAS: u16 = 17;
    pub const BEGIN_PATH: u16 = 18;
    pub const PATH_OP: u16 = 19;
    pub const FILL_PATH: u16 = 20;
    pub const STROKE_PATH: u16 = 21;
    pub const CLIP_PATH: u16 = 22;
    pub const CLEAR: u16 = 23;
    pub const PAINT: u16 = 24;
    pub const RECT: u16 = 25;
    pub const R_RECT: u16 = 26;
    pub const D_RRECT: u16 = 27;
    pub const OVAL: u16 = 28;
    pub const CIRCLE: u16 = 29;
    pub const ARC: u16 = 30;
    pub const LINE: u16 = 31;
    pub const POINTS: u16 = 32;
    pub const DRAW_PATH: u16 = 33;
    pub const IMAGE: u16 = 34;
    pub const IMAGE_RECT: u16 = 35;
    pub const RUNTIME_EFFECT: u16 = 36;
    pub const REPLAY_RANGE: u16 = 37;
    pub const DRAW_SUBTREE_PICTURE: u16 = 38;
    pub const LOTTIE_RECT: u16 = 39;
    pub const SAVE_BACKDROP_LAYER: u16 = 49;

    pub const PATH_MOVE_TO: u16 = 0;
    pub const PATH_LINE_TO: u16 = 1;
    pub const PATH_QUAD_TO: u16 = 2;
    pub const PATH_CUBIC_TO: u16 = 3;
    pub const PATH_CLOSE: u16 = 4;
    pub const PATH_ADD_RECT: u16 = 5;
    pub const PATH_ADD_RRECT: u16 = 6;
    pub const PATH_ADD_OVAL: u16 = 7;
    pub const PATH_ADD_ARC: u16 = 8;

    pub const PATH_MOVE_TO_OP: u16 = 40;
    pub const PATH_LINE_TO_OP: u16 = 41;
    pub const PATH_QUAD_TO_OP: u16 = 42;
    pub const PATH_CUBIC_TO_OP: u16 = 43;
    pub const PATH_CLOSE_OP: u16 = 44;
    pub const PATH_ADD_RECT_OP: u16 = 45;
    pub const PATH_ADD_RRECT_OP: u16 = 46;
    pub const PATH_ADD_OVAL_OP: u16 = 47;
    pub const PATH_ADD_ARC_OP: u16 = 48;
    pub const FILL_PATTERN: u16 = 50;
    pub const STROKE_PATTERN: u16 = 52;
    pub const FILL_OVAL_BATCH: u16 = 51;
    pub const MASK_CLIP: u16 = 53;
    pub const SET_STYLE_LINEAR_GRADIENT: u16 = 54;
    pub const SET_STYLE_RADIAL_GRADIENT: u16 = 55;
    pub const SET_BLEND_MODE: u16 = 56;
    pub const BACKDROP_ROOT_START: u16 = 57;
    pub const BACKDROP_ROOT_END: u16 = 58;
    pub const SET_MATRIX_44: u16 = 59;

    pub struct OpField {
        pub name: &'static str,
        pub bytes: u16,
    }

    pub const OP_FIELDS: [&[OpField]; 60] = [
        &[],                                                             // 0  SAVE
        &[f("flags", 1), f("bounds", 16), f("paint", 4), f("alpha", 4)], // 1  SAVE_LAYER
        &[],                                                             // 2  RESTORE
        &[f("count", 4)],                                                // 3  RESTORE_TO_COUNT
        &[f("x", 4), f("y", 4)],                                         // 4  TRANSLATE
        &[f("x", 4), f("y", 4)],                                         // 5  SCALE
        &[f("degrees", 4), f("cx", 4), f("cy", 4)],                      // 6  ROTATE
        &[f("sx", 4), f("sy", 4)],                                       // 7  SKEW
        &[f("matrix", 36)],                                              // 8  CONCAT
        &[f("color", 4)],                                                // 9  SET_FILL_STYLE
        &[f("color", 4)],                                                // 10 SET_STROKE_STYLE
        &[f("width", 4)],                                                // 11 SET_LINE_WIDTH
        &[f("cap", 4)],                                                  // 12 SET_LINE_CAP
        &[f("join", 4)],                                                 // 13 SET_LINE_JOIN
        &[f("start", 4), f("len", 4), f("phase", 4)],                    // 14 SET_LINE_DASH
        &[],                                                             // 15 CLEAR_LINE_DASH
        &[f("alpha", 4)],                                                // 16 SET_GLOBAL_ALPHA
        &[f("enabled", 1)],                                              // 17 SET_ANTI_ALIAS
        &[],                                                             // 18 BEGIN_PATH
        &[],                                              // 19 PATH_OP (v5 only; unused in v6)
        &[],                                              // 20 FILL_PATH
        &[],                                              // 21 STROKE_PATH
        &[f("anti_alias", 1), f("fill_type", 1)],         // 22 CLIP_PATH
        &[f("color", 16)],                                // 23 CLEAR
        &[f("paint", 4)],                                 // 24 PAINT
        &[f("rect", 16), f("paint", 4)],                  // 25 RECT
        &[f("rect", 16), f("radii", 32), f("paint", 4)],  // 26 R_RECT
        &[f("outer", 48), f("inner", 48), f("paint", 4)], // 27 D_RRECT
        &[f("rect", 16), f("paint", 4)],                  // 28 OVAL
        &[f("cx", 4), f("cy", 4), f("radius", 4), f("paint", 4)], // 29 CIRCLE
        &[
            f("rect", 16),
            f("start", 4),
            f("sweep", 4),
            f("use_center", 1),
            f("paint", 4),
        ], // 30 ARC
        &[
            f("x0", 4),
            f("y0", 4),
            f("x1", 4),
            f("y1", 4),
            f("paint", 4),
        ], // 31 LINE
        &[f("mode", 4), f("start", 4), f("len", 4), f("paint", 4)], // 32 POINTS
        &[f("path", 4), f("paint", 4)],                   // 33 DRAW_PATH
        &[
            f("tag", 1),
            f("id_slot", 12),
            f("x", 4),
            f("y", 4),
            f("paint", 4),
        ], // 34 IMAGE
        &[
            f("tag", 1),
            f("id_slot", 12),
            f("has_src", 1),
            f("src", 16),
            f("dst", 16),
            f("paint", 4),
        ], // 35 IMAGE_RECT
        &[
            f("effect", 4),
            f("uniforms", 4),
            f("children_start", 4),
            f("children_len", 4),
            f("dst", 16),
        ], // 36 RUNTIME_EFFECT
        &[f("start_op", 4), f("op_len", 4)],              // 37 REPLAY_RANGE
        &[f("subtree", 4), f("x", 4), f("y", 4)],         // 38 DRAW_SUBTREE_PICTURE
        &[f("bundle_id", 4), f("frame", 4), f("dst", 16)], // 39 LOTTIE_RECT
        &[f("x", 4), f("y", 4)],                          // 40 PATH_MOVE_TO
        &[f("x", 4), f("y", 4)],                          // 41 PATH_LINE_TO
        &[f("cx", 4), f("cy", 4), f("x", 4), f("y", 4)],  // 42 PATH_QUAD_TO
        &[
            f("c1x", 4),
            f("c1y", 4),
            f("c2x", 4),
            f("c2y", 4),
            f("x", 4),
            f("y", 4),
        ], // 43 PATH_CUBIC_TO
        &[],                                              // 44 PATH_CLOSE
        &[f("x", 4), f("y", 4), f("width", 4), f("height", 4)], // 45 PATH_ADD_RECT
        &[
            f("x", 4),
            f("y", 4),
            f("width", 4),
            f("height", 4),
            f("radius", 4),
        ], // 46 PATH_ADD_RRECT
        &[f("x", 4), f("y", 4), f("width", 4), f("height", 4)], // 47 PATH_ADD_OVAL
        &[
            f("x", 4),
            f("y", 4),
            f("width", 4),
            f("height", 4),
            f("start_angle", 4),
            f("sweep_angle", 4),
        ], // 48 PATH_ADD_ARC
        &[
            f("flags", 1),
            f("bounds", 16),
            f("paint", 4),
            f("alpha", 4),
            f("radii", 16),
        ], // 49 SAVE_BACKDROP_LAYER
        &[
            f("path", 4),
            f("subtree", 4),
            f("tile", 16),
            f("transform", 24),
            f("opacity", 4),
            f("flags", 1),
            f("rasterize_at", 8),
        ], // 50 FILL_PATTERN
        &[
            f("rect_pool_start", 4),
            f("rect_len", 4),
            f("color_start", 4),
            f("color_len", 4),
        ], // 51 FILL_OVAL_BATCH (pools: rects→F32_POOL, colors→BYTES)
        &[
            f("path", 4),
            f("subtree", 4),
            f("tile", 16),
            f("transform", 24),
            f("opacity", 4),
            f("width", 4),
            f("cap", 1),
            f("join", 1),
            f("miter", 4),
        ], // 52 STROKE_PATTERN
        &[f("subtree", 4), f("kind", 1), f("region", 16)], // 53 MASK_CLIP
        &[
            f("stroke", 1),
            f("start", 8),
            f("end", 8),
            f("pool_start", 4),
            f("len", 4),
        ], // 54 SET_STYLE_LINEAR_GRADIENT
        &[
            f("stroke", 1),
            f("circles", 24),
            f("pool_start", 4),
            f("len", 4),
        ], // 55 SET_STYLE_RADIAL_GRADIENT
        &[f("mode", 1)],                                  // 56 SET_BLEND_MODE
        &[],                                              // 57 BACKDROP_ROOT_START
        &[],                                              // 58 BACKDROP_ROOT_END
        &[f("m", 64)],
    ];

    const fn f(name: &'static str, bytes: u16) -> OpField {
        OpField { name, bytes }
    }

    const fn fields_len(fields: &[OpField]) -> u16 {
        let mut sum = 0u16;
        let mut i = 0;
        while i < fields.len() {
            sum += fields[i].bytes;
            i += 1;
        }
        sum
    }

    const fn build_opcode_payload_len() -> [u16; OP_FIELDS.len()] {
        let mut out = [0u16; OP_FIELDS.len()];
        let mut i = 0;
        while i < OP_FIELDS.len() {
            out[i] = fields_len(OP_FIELDS[i]);
            i += 1;
        }
        out
    }

    pub const OPCODE_PAYLOAD_LEN: [u16; OP_FIELDS.len()] = build_opcode_payload_len();

    pub const MAX_OPCODE: u16 = SET_MATRIX_44;

    pub const PATH_OP_F32_WIDTHS: [u8; 9] = [2, 2, 4, 6, 0, 4, 5, 4, 6];
}


pub const IMAGE_REF_STATIC: u8 = 0;
pub const IMAGE_REF_VIDEO_FRAME: u8 = 1;
pub const IMAGE_REF_GENERATED: u8 = 2;
pub const IMAGE_REF_ENCODED: u8 = 3;

pub const IMAGE_REF_ID_SLOT_BYTES: u16 = 12;

pub struct ImageRefSlotField {
    pub name: &'static str,
    pub bytes: u16,
}

pub struct ImageRefTagSpec {
    pub name: &'static str,
    pub tag: u8,
    pub fields: &'static [ImageRefSlotField],
}

pub const IMAGE_REF_LAYOUT: &[ImageRefTagSpec] = &[
    ImageRefTagSpec {
        name: "STATIC",
        tag: IMAGE_REF_STATIC,
        fields: &[
            ImageRefSlotField {
                name: "string_id",
                bytes: 4,
            },
            ImageRefSlotField {
                name: "time_micros",
                bytes: 8,
            },
        ],
    },
    ImageRefTagSpec {
        name: "VIDEO_FRAME",
        tag: IMAGE_REF_VIDEO_FRAME,
        fields: &[
            ImageRefSlotField {
                name: "string_id",
                bytes: 4,
            },
            ImageRefSlotField {
                name: "time_micros",
                bytes: 8,
            },
        ],
    },
    ImageRefTagSpec {
        name: "GENERATED",
        tag: IMAGE_REF_GENERATED,
        fields: &[
            ImageRefSlotField {
                name: "generated_id",
                bytes: 8,
            },
            ImageRefSlotField {
                name: "reserved",
                bytes: 4,
            },
        ],
    },
    ImageRefTagSpec {
        name: "ENCODED",
        tag: IMAGE_REF_ENCODED,
        fields: &[
            ImageRefSlotField {
                name: "byte_range_id",
                bytes: 4,
            },
            ImageRefSlotField {
                name: "reserved",
                bytes: 8,
            },
        ],
    },
];


#[derive(Clone, Debug, Default)]
pub struct EncodedDrawSections {
    pub ops: Vec<u8>,
    pub subtrees: Vec<u8>,
    pub f32_pool: Vec<f32>,
    pub bytes: Vec<u8>,
    pub byte_ranges: Vec<TableRange>,
    pub strings_utf8: Vec<u8>,
    pub string_ranges: Vec<TableRange>,
}

pub fn encode_draw_sections(
    frame: &super::draw_frame::DrawOpFrame,
    scratch: &mut super::draw_frame::DrawFrameScratch,
) -> EncodedDrawSections {
    scratch.clear();

    scratch.f32_pool.extend_from_slice(&frame.f32_pool);

    let encoded_ops = &mut scratch.encoded_ops;
    let mut bytes_pool = frame.bytes.clone();
    for op in &frame.ops {
        encode_op(
            op,
            encoded_ops,
            &mut scratch.f32_pool,
            &mut bytes_pool,
            &frame.strings,
        );
    }
    let encoded_subtrees = &mut scratch.encoded_subtrees;
    write_u32(encoded_subtrees, frame.subtrees.len() as u32);
    for subtree in &frame.subtrees {
        let start = encoded_subtrees.len();
        write_u32(encoded_subtrees, 0);
        let body_start = encoded_subtrees.len();
        for op in subtree {
            encode_op(
                op,
                encoded_subtrees,
                &mut scratch.f32_pool,
                &mut bytes_pool,
                &frame.strings,
            );
        }
        let byte_len = (encoded_subtrees.len() - body_start) as u32;
        encoded_subtrees[start..start + 4].copy_from_slice(&byte_len.to_le_bytes());
    }
    let f32_pool_out = std::mem::take(&mut scratch.f32_pool);

    let strings_utf8 = &mut scratch.strings_utf8;
    let string_ranges = &mut scratch.string_ranges;
    for s in &frame.strings {
        let start = strings_utf8.len() as u32;
        let bytes = s.as_bytes();
        strings_utf8.extend_from_slice(bytes);
        string_ranges.push(TableRange {
            start,
            len: bytes.len() as u32,
        });
    }

    EncodedDrawSections {
        ops: std::mem::take(encoded_ops),
        subtrees: std::mem::take(encoded_subtrees),
        f32_pool: f32_pool_out,
        bytes: bytes_pool,
        byte_ranges: frame.byte_ranges.clone(),
        strings_utf8: std::mem::take(strings_utf8),
        string_ranges: std::mem::take(string_ranges),
    }
}

pub fn intern_image_strings(draw: &mut super::draw_frame::DrawOpFrame) {
    fn push_unique(strings: &mut Vec<String>, asset_id: &str) {
        if !strings.iter().any(|item| item == asset_id) {
            strings.push(asset_id.to_string());
        }
    }

    for op in &draw.ops {
        intern_image_strings_in_ops(&mut draw.strings, std::slice::from_ref(op));
    }
    for subtree in &draw.subtrees {
        intern_image_strings_in_ops(&mut draw.strings, subtree);
    }
    for child in &draw.children {
        if let RuntimeEffectChildRef::Image(image) = child {
            intern_image_ref(&mut draw.strings, image);
        }
    }

    fn intern_image_strings_in_ops(strings: &mut Vec<String>, ops: &[DrawOp]) {
        for op in ops {
            match op {
                DrawOp::Image { image, .. } | DrawOp::ImageRect { image, .. } => {
                    intern_image_ref(strings, image);
                }
                DrawOp::LottieRect { bundle_id, .. } => push_unique(strings, bundle_id),
                _ => {}
            }
        }
    }

    fn intern_image_ref(strings: &mut Vec<String>, image: &ImageRef) {
        match image {
            ImageRef::Static { asset_id } | ImageRef::VideoFrame { asset_id, .. } => {
                push_unique(strings, asset_id);
            }
            ImageRef::Generated { .. } | ImageRef::Encoded { .. } => {}
        }
    }
}


#[inline]
fn write_f32(buf: &mut Vec<u8>, v: f32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

#[inline]
fn write_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

#[inline]
fn write_u64(buf: &mut Vec<u8>, v: u64) {
    buf.extend_from_slice(&v.to_le_bytes());
}

#[inline]
fn write_u8(buf: &mut Vec<u8>, v: u8) {
    buf.push(v);
}

#[inline]
fn write_i32(buf: &mut Vec<u8>, v: i32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

#[inline]
fn write_op_header(buf: &mut Vec<u8>, op: u16) {
    debug_assert!(
        op <= opcode::MAX_OPCODE,
        "opcode {op} exceeds MAX_OPCODE ({}); must fit in a u8",
        opcode::MAX_OPCODE
    );
    buf.push(op as u8);
}

struct OpWriter<'a> {
    buf: &'a mut Vec<u8>,
    start: usize,
    opcode: u16,
}

impl<'a> OpWriter<'a> {
    fn new(buf: &'a mut Vec<u8>, opcode_id: u16) -> Self {
        let start = buf.len();
        write_op_header(buf, opcode_id);
        Self {
            buf,
            start,
            opcode: opcode_id,
        }
    }
}

impl Drop for OpWriter<'_> {
    fn drop(&mut self) {
        let written = self.buf.len() - self.start;
        let expected = 1 + opcode::OPCODE_PAYLOAD_LEN[self.opcode as usize] as usize;
        assert_eq!(
            written, expected,
            "OCIR payload drift: opcode {} wrote {} payload bytes (incl. header), \
             OP_FIELDS/OPCODE_PAYLOAD_LEN expects {}",
            self.opcode, written, expected
        );
    }
}

impl std::ops::Deref for OpWriter<'_> {
    type Target = Vec<u8>;

    fn deref(&self) -> &Vec<u8> {
        self.buf
    }
}

impl std::ops::DerefMut for OpWriter<'_> {
    fn deref_mut(&mut self) -> &mut Vec<u8> {
        self.buf
    }
}


#[inline]
fn encode_color_u8(c: ColorU8) -> u32 {
    (c.r as u32) | ((c.g as u32) << 8) | ((c.b as u32) << 16) | ((c.a as u32) << 24)
}

#[inline]
pub(crate) fn encode_line_cap(cap: LineCap) -> u32 {
    match cap {
        LineCap::Butt => 0,
        LineCap::Round => 1,
        LineCap::Square => 2,
    }
}

#[inline]
pub(crate) fn encode_line_join(join: LineJoin) -> u32 {
    match join {
        LineJoin::Miter => 0,
        LineJoin::Round => 1,
        LineJoin::Bevel => 2,
    }
}

#[inline]
pub(crate) fn encode_point_mode(mode: PointMode) -> u32 {
    match mode {
        PointMode::Points => 0,
        PointMode::Lines => 1,
        PointMode::Polygon => 2,
    }
}

#[inline]
fn write_rect4(buf: &mut Vec<u8>, r: Rect4) {
    write_f32(buf, r.x);
    write_f32(buf, r.y);
    write_f32(buf, r.width);
    write_f32(buf, r.height);
}

#[inline]
fn write_radii4(buf: &mut Vec<u8>, r: Radii4) {
    write_f32(buf, r.top_left);
    write_f32(buf, r.top_left_y);
    write_f32(buf, r.top_right);
    write_f32(buf, r.top_right_y);
    write_f32(buf, r.bottom_right);
    write_f32(buf, r.bottom_right_y);
    write_f32(buf, r.bottom_left);
    write_f32(buf, r.bottom_left_y);
}

#[inline]
fn write_drrect_spec(buf: &mut Vec<u8>, s: DRRectSpec) {
    write_rect4(buf, s.rect);
    write_radii4(buf, s.radii);
}

fn lookup_string_id(strings: &[String], s: &str) -> u32 {
    strings
        .iter()
        .position(|item| item == s)
        .expect("asset_id not found in frame.strings; ensure it is interned via DrawOpBuilder::intern_string")
        as u32
}


pub fn encode_ir_envelope(
    render_frame: &RenderFrame,
    scratch: &mut super::draw_frame::DrawFrameScratch,
) -> Result<Vec<u8>, EncodeError> {
    let sections = encode_draw_sections(&render_frame.draw, scratch);
    pack_ir_envelope(
        &render_frame.draw,
        &render_frame.media.generated_images,
        render_frame.gpu.as_ref(),
        &sections,
    )
}

pub fn pack_ir_envelope(
    draw: &super::draw_frame::DrawOpFrame,
    generated_images: &[FrameGeneratedImage],
    gpu: Option<&super::gpu_stream::GpuSection>,
    encoded: &EncodedDrawSections,
) -> Result<Vec<u8>, EncodeError> {
    let generated_images_section = encode_generated_images(generated_images);
    let gpu_streams_section = encode_gpu_streams(gpu);
    let section_payloads = [
        (section::OPS, encoded.ops.clone()),
        (section::SUBTREES, encoded.subtrees.clone()),
        (section::F32_POOL, encode_f32_slice(&encoded.f32_pool)),
        (section::BYTES, encoded.bytes.clone()),
        (section::BYTE_RANGES, encode_ranges(&encoded.byte_ranges)),
        (section::STRINGS_UTF8, encoded.strings_utf8.clone()),
        (
            section::STRING_RANGES,
            encode_ranges(&encoded.string_ranges),
        ),
        (section::PAINTS, encode_paints(&draw.paints)?),
        (section::PATHS, encode_paths(&draw.paths)),
        (
            section::CHILDREN,
            encode_children(&draw.children, &draw.strings)?,
        ),
        (section::EFFECTS, encode_effects(&draw.effects)),
        (section::GENERATED_IMAGES, generated_images_section),
        (section::GPU_STREAMS, gpu_streams_section),
    ];

    let header_len = 12 + section_payloads.len() * 12;
    let mut offsets = Vec::with_capacity(section_payloads.len());
    let mut cursor = header_len as u32;
    for (_, bytes) in &section_payloads {
        cursor = align4(cursor);
        offsets.push(cursor);
        cursor = cursor
            .checked_add(bytes.len() as u32)
            .ok_or_else(|| EncodeError("IR envelope too large".into()))?;
    }

    let mut out = Vec::with_capacity(cursor as usize);
    out.extend_from_slice(&IR_MAGIC);
    write_u32(&mut out, IR_VERSION);
    write_u32(&mut out, section_payloads.len() as u32);
    for ((id, bytes), offset) in section_payloads.iter().zip(offsets.iter()) {
        write_u32(&mut out, *id);
        write_u32(&mut out, *offset);
        write_u32(&mut out, bytes.len() as u32);
    }

    for ((_, bytes), offset) in section_payloads.iter().zip(offsets.iter()) {
        while out.len() < *offset as usize {
            out.push(0);
        }
        out.extend_from_slice(bytes);
    }

    Ok(out)
}

fn encode_generated_images(delta: &[FrameGeneratedImage]) -> Vec<u8> {
    let mut out = Vec::new();
    write_u32(&mut out, delta.len() as u32);
    for record in delta {
        write_u64(&mut out, record.id.0);
        write_u32(&mut out, record.width);
        write_u32(&mut out, record.height);
        write_bytes_with_len(&mut out, &record.rgba);
    }
    out
}

fn encode_gpu_streams(gpu: Option<&super::gpu_stream::GpuSection>) -> Vec<u8> {
    let mut out = Vec::new();
    match gpu {
        None => write_u32(&mut out, 0),
        Some(section) => {
            write_u32(&mut out, section.streams.len() as u32);
            for stream in &section.streams {
                write_u64(&mut out, stream.image_id.0);
                write_u32(&mut out, stream.target_id.len() as u32);
                out.extend_from_slice(stream.target_id.as_bytes());
                write_u32(&mut out, stream.width);
                write_u32(&mut out, stream.height);
                write_u8(&mut out, stream.backend as u8);
                write_u8(&mut out, stream.attrs.pack());
                write_u32(&mut out, stream.ops.ops.len() as u32);
                out.extend_from_slice(&stream.ops.ops);
                write_u32(&mut out, stream.ops.bytes.len() as u32);
                out.extend_from_slice(&stream.ops.bytes);
                write_u32(&mut out, stream.ops.byte_ranges.len() as u32);
                for range in &stream.ops.byte_ranges {
                    write_u32(&mut out, range.start);
                    write_u32(&mut out, range.len);
                }
            }
        }
    }
    out
}

fn encode_paints(paints: &[PaintSpec]) -> Result<Vec<u8>, EncodeError> {
    let mut out = Vec::new();
    write_u32(&mut out, paints.len() as u32);
    for paint in paints {
        let mut record = Vec::new();
        encode_paint(&mut record, paint)?;
        write_u32(&mut out, record.len() as u32);
        out.extend_from_slice(&record);
    }
    Ok(out)
}

fn encode_paint(out: &mut Vec<u8>, paint: &PaintSpec) -> Result<(), EncodeError> {
    encode_fill(out, &paint.fill);
    write_u8(out, encode_paint_style(paint.style));
    write_u8(out, if paint.anti_alias { 1 } else { 0 });
    write_u8(out, encode_blend_mode(paint.blend_mode));
    match &paint.stroke {
        Some(stroke) => {
            write_u8(out, 1);
            write_f32(out, stroke.width);
            write_u8(out, encode_stroke_cap(stroke.cap));
            write_u8(out, encode_stroke_join(stroke.join));
            write_f32(out, stroke.miter_limit);
        }
        None => write_u8(out, 0),
    }
    encode_optional(out, paint.image_filter.as_ref(), encode_image_filter)?;
    encode_optional(out, paint.color_filter.as_ref(), encode_color_filter)?;
    encode_optional(out, paint.mask_filter.as_ref(), encode_mask_filter)?;
    encode_optional(out, paint.path_effect.as_ref(), encode_path_effect)?;
    Ok(())
}

fn encode_fill(out: &mut Vec<u8>, fill: &FillSpec) {
    match fill {
        FillSpec::Solid(color) => {
            write_u8(out, 0);
            write_f32_array(out, color);
        }
        FillSpec::Shader(shader) => {
            write_u8(out, 1);
            encode_paint_shader(out, shader);
        }
    }
}

fn encode_paint_shader(out: &mut Vec<u8>, shader: &PaintShaderSpec) {
    match shader {
        PaintShaderSpec::LinearGradient {
            from,
            to,
            stops,
            colors,
            tile_mode,
            local_matrix,
            interpolate_premul,
        } => {
            write_u8(out, 0);
            write_u8(out, encode_tile_mode(*tile_mode));
            write_u8(out, *interpolate_premul as u8);
            write_f32_array(out, from);
            write_f32_array(out, to);
            write_f32_vec(out, stops);
            write_color_vec(out, colors);
            encode_optional_matrix(out, local_matrix);
        }
        PaintShaderSpec::RadialGradient {
            center,
            radius,
            stops,
            colors,
            tile_mode,
            local_matrix,
            interpolate_premul,
            focal,
        } => {
            write_u8(out, 1);
            write_u8(out, encode_tile_mode(*tile_mode));
            write_u8(out, *interpolate_premul as u8);
            write_f32_array(out, center);
            write_f32(out, *radius);
            write_f32_vec(out, stops);
            write_color_vec(out, colors);
            encode_optional_matrix(out, local_matrix);
            match focal {
                Some(f) => {
                    write_u8(out, 1);
                    write_f32_array(out, f);
                }
                None => write_u8(out, 0),
            }
        }
        PaintShaderSpec::Turbulence {
            base_frequency,
            num_octaves,
            seed,
            tile,
            origin,
        } => {
            write_u8(out, 2);
            write_f32_array(out, base_frequency);
            write_u32(out, *num_octaves);
            write_u32(out, *seed);
            match tile {
                Some(t) => {
                    write_u8(out, 1);
                    write_f32_array(out, t);
                }
                None => write_u8(out, 0),
            }
            write_f32_array(out, origin);
        }
        PaintShaderSpec::SweepGradient {
            center,
            start_angle_deg,
            end_angle_deg,
            stops,
            colors,
            tile_mode,
            interpolate_premul,
        } => {
            write_u8(out, 3);
            write_u8(out, encode_tile_mode(*tile_mode));
            write_u8(out, *interpolate_premul as u8);
            write_f32_array(out, center);
            write_f32(out, *start_angle_deg);
            write_f32(out, *end_angle_deg);
            write_f32_vec(out, stops);
            write_color_vec(out, colors);
        }
    }
}

fn encode_optional_matrix(out: &mut Vec<u8>, matrix: &Option<[f32; 9]>) {
    match matrix {
        Some(m) => {
            write_u8(out, 1);
            for v in m {
                write_f32(out, *v);
            }
        }
        None => write_u8(out, 0),
    }
}

fn encode_image_filter(out: &mut Vec<u8>, filter: &ImageFilterSpec) -> Result<(), EncodeError> {
    match filter {
        ImageFilterSpec::Blur {
            sigma_x,
            sigma_y,
            crop_rect,
            decal,
        } => {
            write_u8(out, 0);
            write_f32(out, *sigma_x);
            write_f32(out, *sigma_y);
            write_u8(out, u8::from(*decal));
            match crop_rect {
                Some(rect) => {
                    write_u8(out, 1);
                    write_f32(out, rect.x0 as f32);
                    write_f32(out, rect.y0 as f32);
                    write_f32(out, rect.x1 as f32);
                    write_f32(out, rect.y1 as f32);
                }
                None => write_u8(out, 0),
            }
        }
        ImageFilterSpec::DropShadow {
            dx,
            dy,
            sigma_x,
            sigma_y,
            color,
            keep_content,
        } => {
            write_u8(out, 1);
            write_f32(out, *dx);
            write_f32(out, *dy);
            write_f32(out, *sigma_x);
            write_f32(out, *sigma_y);
            write_f32_array(out, color);
            write_u8(out, if *keep_content { 1 } else { 0 });
        }
        ImageFilterSpec::ColorFilter(filter) => {
            write_u8(out, 2);
            encode_color_filter(out, filter)?;
        }
        ImageFilterSpec::Compose(outer, inner) => {
            write_u8(out, 3);
            encode_image_filter(out, outer)?;
            encode_image_filter(out, inner)?;
        }
        ImageFilterSpec::Chain(chains) => {
            write_u8(out, 4);
            write_u32(out, chains.len() as u32);
            for chain in chains {
                encode_filter_chain(out, chain)?;
            }
        }
    }
    Ok(())
}

fn encode_filter_chain(out: &mut Vec<u8>, chain: &FilterChainSpec) -> Result<(), EncodeError> {
    match chain.source_crop {
        Some(r) => {
            write_u8(out, 1);
            write_f32(out, r.x0 as f32);
            write_f32(out, r.y0 as f32);
            write_f32(out, r.x1 as f32);
            write_f32(out, r.y1 as f32);
        }
        None => write_u8(out, 0),
    }
    write_u16(out, chain.output);
    write_u32(out, chain.primitives.len() as u32);
    for p in &chain.primitives {
        match p.crop {
            Some(r) => {
                write_u8(out, 1);
                write_f32(out, r.x0 as f32);
                write_f32(out, r.y0 as f32);
                write_f32(out, r.x1 as f32);
                write_f32(out, r.y1 as f32);
            }
            None => write_u8(out, 0),
        }
        write_u8(out, p.srgb as u8);
        encode_filter_prim_kind(out, &p.kind)?;
    }
    Ok(())
}

fn encode_filter_input(out: &mut Vec<u8>, input: &FilterInput) {
    match input {
        FilterInput::SourceGraphic => write_u8(out, 0),
        FilterInput::SourceAlpha => write_u8(out, 1),
        FilterInput::Prim(i) => {
            write_u8(out, 2);
            write_u16(out, *i);
        }
    }
}

fn encode_transfer_fn(out: &mut Vec<u8>, f: &TransferFn) {
    match f {
        TransferFn::Identity => write_u8(out, 0),
        TransferFn::Table(v) => {
            write_u8(out, 1);
            write_f32_vec(out, v);
        }
        TransferFn::Discrete(v) => {
            write_u8(out, 2);
            write_f32_vec(out, v);
        }
        TransferFn::Linear { slope, intercept } => {
            write_u8(out, 3);
            write_f32(out, *slope);
            write_f32(out, *intercept);
        }
        TransferFn::Gamma {
            amplitude,
            exponent,
            offset,
        } => {
            write_u8(out, 4);
            write_f32(out, *amplitude);
            write_f32(out, *exponent);
            write_f32(out, *offset);
        }
    }
}

fn encode_light_spec(out: &mut Vec<u8>, light: &LightSpec) {
    match light {
        LightSpec::Distant { azimuth, elevation } => {
            write_u8(out, 0);
            write_f32(out, *azimuth);
            write_f32(out, *elevation);
        }
        LightSpec::Point { x, y, z } => {
            write_u8(out, 1);
            write_f32(out, *x);
            write_f32(out, *y);
            write_f32(out, *z);
        }
        LightSpec::Spot {
            x,
            y,
            z,
            points_at_x,
            points_at_y,
            points_at_z,
            specular_exponent,
            limiting_cone_angle,
        } => {
            write_u8(out, 2);
            write_f32(out, *x);
            write_f32(out, *y);
            write_f32(out, *z);
            write_f32(out, *points_at_x);
            write_f32(out, *points_at_y);
            write_f32(out, *points_at_z);
            write_f32(out, *specular_exponent);
            write_f32(out, *limiting_cone_angle);
        }
    }
}

fn encode_filter_prim_kind(out: &mut Vec<u8>, kind: &FilterPrimKind) -> Result<(), EncodeError> {
    match kind {
        FilterPrimKind::Blend { mode, in1, in2 } => {
            write_u8(out, 0);
            write_u8(out, encode_blend_mode(*mode));
            encode_filter_input(out, in1);
            encode_filter_input(out, in2);
        }
        FilterPrimKind::ColorMatrix { row_major, input } => {
            write_u8(out, 1);
            write_f32_array(out, row_major);
            encode_filter_input(out, input);
        }
        FilterPrimKind::ComponentTransfer { fns, input } => {
            write_u8(out, 2);
            for f in fns {
                encode_transfer_fn(out, f);
            }
            encode_filter_input(out, input);
        }
        FilterPrimKind::Composite { op, k, in1, in2 } => {
            write_u8(out, 3);
            write_u8(out, *op);
            write_f32_array(out, k);
            encode_filter_input(out, in1);
            encode_filter_input(out, in2);
        }
        FilterPrimKind::ConvolveMatrix {
            order,
            kernel,
            divisor,
            bias,
            target,
            kernel_unit_length,
            edge,
            preserve_alpha,
            input,
        } => {
            write_u8(out, 4);
            write_u32(out, order.0);
            write_u32(out, order.1);
            write_f32_vec(out, kernel);
            write_f32(out, *divisor);
            write_f32(out, *bias);
            write_i32(out, target.0);
            write_i32(out, target.1);
            write_f32(out, kernel_unit_length.0);
            write_f32(out, kernel_unit_length.1);
            write_u8(out, *edge);
            write_u8(out, *preserve_alpha as u8);
            encode_filter_input(out, input);
        }
        FilterPrimKind::DiffuseLighting {
            surface_scale,
            diffuse_constant,
            lighting_color,
            light,
            input,
        } => {
            write_u8(out, 5);
            write_f32(out, *surface_scale);
            write_f32(out, *diffuse_constant);
            write_f32_array(out, lighting_color);
            encode_light_spec(out, light);
            encode_filter_input(out, input);
        }
        FilterPrimKind::DisplacementMap {
            x_channel,
            y_channel,
            scale,
            input,
            in2,
        } => {
            write_u8(out, 6);
            write_u8(out, *x_channel);
            write_u8(out, *y_channel);
            write_f32(out, *scale);
            encode_filter_input(out, input);
            encode_filter_input(out, in2);
        }
        FilterPrimKind::DropShadow {
            dx,
            dy,
            sigma_x,
            sigma_y,
            color,
            input,
        } => {
            write_u8(out, 7);
            write_f32(out, *dx);
            write_f32(out, *dy);
            write_f32(out, *sigma_x);
            write_f32(out, *sigma_y);
            write_f32_array(out, color);
            encode_filter_input(out, input);
        }
        FilterPrimKind::Flood { color } => {
            write_u8(out, 8);
            write_f32_array(out, color);
        }
        FilterPrimKind::GaussianBlur {
            sigma_x,
            sigma_y,
            input,
        } => {
            write_u8(out, 9);
            write_f32(out, *sigma_x);
            write_f32(out, *sigma_y);
            encode_filter_input(out, input);
        }
        FilterPrimKind::Merge { inputs } => {
            write_u8(out, 10);
            write_u32(out, inputs.len() as u32);
            for input in inputs {
                encode_filter_input(out, input);
            }
        }
        FilterPrimKind::Morphology {
            erode,
            radius_x,
            radius_y,
            input,
        } => {
            write_u8(out, 11);
            write_u8(out, *erode as u8);
            write_f32(out, *radius_x);
            write_f32(out, *radius_y);
            encode_filter_input(out, input);
        }
        FilterPrimKind::Offset { dx, dy, input } => {
            write_u8(out, 12);
            write_f32(out, *dx);
            write_f32(out, *dy);
            encode_filter_input(out, input);
        }
        FilterPrimKind::SpecularLighting {
            surface_scale,
            specular_constant,
            specular_exponent,
            lighting_color,
            light,
            input,
        } => {
            write_u8(out, 13);
            write_f32(out, *surface_scale);
            write_f32(out, *specular_constant);
            write_f32(out, *specular_exponent);
            write_f32_array(out, lighting_color);
            encode_light_spec(out, light);
            encode_filter_input(out, input);
        }
        FilterPrimKind::Tile { input } => {
            write_u8(out, 14);
            encode_filter_input(out, input);
        }
        FilterPrimKind::Image { subtree } => {
            write_u8(out, 16);
            write_u32(out, *subtree);
        }
        FilterPrimKind::Turbulence {
            fractal,
            base_frequency,
            num_octaves,
            seed,
            stitch,
        } => {
            write_u8(out, 15);
            write_u8(out, *fractal as u8);
            write_f32_array(out, base_frequency);
            write_u32(out, *num_octaves);
            write_f32(out, *seed);
            write_u8(out, *stitch as u8);
        }
    }
    Ok(())
}

fn encode_color_filter(out: &mut Vec<u8>, filter: &ColorFilterSpec) -> Result<(), EncodeError> {
    match filter {
        ColorFilterSpec::Matrix(matrix) => {
            write_u8(out, 0);
            write_f32_array(out, matrix);
        }
        ColorFilterSpec::BlendColor { color, mode } => {
            write_u8(out, 1);
            write_f32_array(out, color);
            write_u8(out, encode_blend_mode(*mode));
        }
        ColorFilterSpec::LinearToSrgbGamma => write_u8(out, 2),
        ColorFilterSpec::SrgbToLinearGamma => write_u8(out, 3),
    }
    Ok(())
}

fn encode_mask_filter(out: &mut Vec<u8>, filter: &MaskFilterSpec) -> Result<(), EncodeError> {
    match filter {
        MaskFilterSpec::Blur {
            sigma,
            style,
            respect_ctm,
        } => {
            write_u8(out, 0);
            write_f32(out, *sigma);
            write_u8(out, encode_blur_style(*style));
            write_u8(out, if *respect_ctm { 1 } else { 0 });
        }
    }
    Ok(())
}

fn encode_path_effect(out: &mut Vec<u8>, effect: &PathEffectSpec) -> Result<(), EncodeError> {
    match effect {
        PathEffectSpec::Dash { intervals, phase } => {
            write_u8(out, 0);
            write_f32_vec(out, intervals);
            write_f32(out, *phase);
        }
    }
    Ok(())
}

fn encode_paths(paths: &[EncodedPath]) -> Vec<u8> {
    let mut out = Vec::new();
    write_u32(&mut out, paths.len() as u32);
    for path in paths {
        let mut record = Vec::new();
        write_u8(&mut record, encode_path_fill_type(path.fill_type));
        write_u32(&mut record, path.ops.len() as u32);
        for op in &path.ops {
            encode_section_path_op(&mut record, op);
        }
        write_u32(&mut out, record.len() as u32);
        out.extend_from_slice(&record);
    }
    out
}

fn encode_section_path_op(out: &mut Vec<u8>, op: &PathOp) {
    match op {
        PathOp::MoveTo { x, y } => {
            write_u16(out, 0);
            write_f32(out, *x);
            write_f32(out, *y);
        }
        PathOp::LineTo { x, y } => {
            write_u16(out, 1);
            write_f32(out, *x);
            write_f32(out, *y);
        }
        PathOp::QuadTo { cx, cy, x, y } => {
            write_u16(out, 2);
            write_f32(out, *cx);
            write_f32(out, *cy);
            write_f32(out, *x);
            write_f32(out, *y);
        }
        PathOp::CubicTo {
            c1x,
            c1y,
            c2x,
            c2y,
            x,
            y,
        } => {
            write_u16(out, 3);
            write_f32(out, *c1x);
            write_f32(out, *c1y);
            write_f32(out, *c2x);
            write_f32(out, *c2y);
            write_f32(out, *x);
            write_f32(out, *y);
        }
        PathOp::Close => write_u16(out, 4),
        PathOp::AddRect {
            x,
            y,
            width,
            height,
        } => {
            write_u16(out, 5);
            write_f32(out, *x);
            write_f32(out, *y);
            write_f32(out, *width);
            write_f32(out, *height);
        }
        PathOp::AddRRect {
            x,
            y,
            width,
            height,
            radius,
        } => {
            write_u16(out, 6);
            write_f32(out, *x);
            write_f32(out, *y);
            write_f32(out, *width);
            write_f32(out, *height);
            write_f32(out, *radius);
        }
        PathOp::AddOval {
            x,
            y,
            width,
            height,
        } => {
            write_u16(out, 7);
            write_f32(out, *x);
            write_f32(out, *y);
            write_f32(out, *width);
            write_f32(out, *height);
        }
        PathOp::AddArc {
            x,
            y,
            width,
            height,
            start_angle,
            sweep_angle,
        } => {
            write_u16(out, 8);
            write_f32(out, *x);
            write_f32(out, *y);
            write_f32(out, *width);
            write_f32(out, *height);
            write_f32(out, *start_angle);
            write_f32(out, *sweep_angle);
        }
    }
}

fn encode_children(
    children: &[RuntimeEffectChildRef],
    strings: &[String],
) -> Result<Vec<u8>, EncodeError> {
    let mut out = Vec::new();
    write_u32(&mut out, children.len() as u32);
    for child in children {
        let mut record = Vec::new();
        match child {
            RuntimeEffectChildRef::Image(image) => {
                write_u8(&mut record, 0);
                encode_image_ref(&mut record, image, strings)?;
            }
            RuntimeEffectChildRef::Picture(range) => {
                write_u8(&mut record, 1);
                write_u32(&mut record, range.start_op);
                write_u32(&mut record, range.op_len);
            }
            RuntimeEffectChildRef::SubtreePicture(subtree) => {
                write_u8(&mut record, 3);
                write_u32(&mut record, subtree.0);
            }
            RuntimeEffectChildRef::Shader(shader) => {
                write_u8(&mut record, 2);
                encode_ir_shader(&mut record, shader);
            }
        }
        write_u32(&mut out, record.len() as u32);
        out.extend_from_slice(&record);
    }
    Ok(out)
}

fn encode_image_ref(
    out: &mut Vec<u8>,
    image: &ImageRef,
    strings: &[String],
) -> Result<(), EncodeError> {
    encode_image_ref_slot(out, image, |s| lookup_string_id_checked(strings, s))
}

#[derive(Clone, Copy)]
enum ImageRefSlotValue {
    U32(u32),
    U64(u64),
}

fn encode_image_ref_slot(
    out: &mut Vec<u8>,
    image: &ImageRef,
    resolve_string: impl Fn(&str) -> Result<u32, EncodeError>,
) -> Result<(), EncodeError> {
    let (spec, values): (&ImageRefTagSpec, [(&str, ImageRefSlotValue); 2]) = match image {
        ImageRef::Static { asset_id } => (
            &IMAGE_REF_LAYOUT[IMAGE_REF_STATIC as usize],
            [
                ("string_id", ImageRefSlotValue::U32(resolve_string(asset_id)?)),
                ("time_micros", ImageRefSlotValue::U64(0)),
            ],
        ),
        ImageRef::VideoFrame {
            asset_id,
            time_micros,
        } => (
            &IMAGE_REF_LAYOUT[IMAGE_REF_VIDEO_FRAME as usize],
            [
                ("string_id", ImageRefSlotValue::U32(resolve_string(asset_id)?)),
                ("time_micros", ImageRefSlotValue::U64(*time_micros)),
            ],
        ),
        ImageRef::Generated { id } => (
            &IMAGE_REF_LAYOUT[IMAGE_REF_GENERATED as usize],
            [
                ("generated_id", ImageRefSlotValue::U64(id.0)),
                ("reserved", ImageRefSlotValue::U32(0)),
            ],
        ),
        ImageRef::Encoded { data } => (
            &IMAGE_REF_LAYOUT[IMAGE_REF_ENCODED as usize],
            [
                ("byte_range_id", ImageRefSlotValue::U32(data.0)),
                ("reserved", ImageRefSlotValue::U64(0)),
            ],
        ),
    };
    let declared: u16 = spec.fields.iter().map(|field| field.bytes).sum();
    if declared != IMAGE_REF_ID_SLOT_BYTES {
        return Err(EncodeError(format!(
            "ImageRef `{}` id-slot is {declared}B, expected {IMAGE_REF_ID_SLOT_BYTES}B",
            spec.name
        )));
    }
    write_u8(out, spec.tag);
    for field in spec.fields {
        let value = values
            .iter()
            .find(|(name, _)| *name == field.name)
            .map(|(_, value)| *value)
            .ok_or_else(|| {
                EncodeError(format!(
                    "ImageRef `{}` slot field `{}` missing",
                    spec.name, field.name
                ))
            })?;
        match (field.bytes, value) {
            (4, ImageRefSlotValue::U32(v)) => write_u32(out, v),
            (8, ImageRefSlotValue::U64(v)) => write_u64(out, v),
            _ => {
                return Err(EncodeError(format!(
                    "ImageRef `{}` slot field `{}` width mismatch",
                    spec.name, field.name
                )))
            }
        }
    }
    Ok(())
}

fn encode_ir_shader(out: &mut Vec<u8>, shader: &ShaderSpec) {
    match &shader.shader_type {
        ShaderType::LinearGradient { start, end, colors } => {
            write_u8(out, 0);
            write_f32(out, start.0);
            write_f32(out, start.1);
            write_f32(out, end.0);
            write_f32(out, end.1);
            encode_ir_gradient_colors(out, colors);
        }
        ShaderType::RadialGradient {
            center,
            radius,
            colors,
        } => {
            write_u8(out, 1);
            write_f32(out, center.0);
            write_f32(out, center.1);
            write_f32(out, *radius);
            encode_ir_gradient_colors(out, colors);
        }
    }
}

fn encode_ir_gradient_colors(out: &mut Vec<u8>, colors: &[(f32, [f32; 4])]) {
    write_u32(out, colors.len() as u32);
    for (stop, color) in colors {
        write_f32(out, *stop);
        write_f32_array(out, color);
    }
}

fn encode_effects(effects: &[EffectRef]) -> Vec<u8> {
    let mut out = Vec::new();
    write_u32(&mut out, effects.len() as u32);
    for effect in effects {
        write_u64(&mut out, effect.hash);
        write_bytes_with_len(&mut out, effect.sksl.as_bytes());
    }
    out
}

fn encode_optional<T>(
    out: &mut Vec<u8>,
    value: Option<&T>,
    encode: fn(&mut Vec<u8>, &T) -> Result<(), EncodeError>,
) -> Result<(), EncodeError> {
    match value {
        Some(value) => {
            write_u8(out, 1);
            encode(out, value)?;
        }
        None => write_u8(out, 0),
    }
    Ok(())
}

fn lookup_string_id_checked(strings: &[String], s: &str) -> Result<u32, EncodeError> {
    strings
        .iter()
        .position(|item| item == s)
        .map(|idx| idx as u32)
        .ok_or_else(|| EncodeError(format!("asset_id not interned in IR strings: {s}")))
}

fn encode_f32_slice(values: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 4);
    for value in values {
        write_f32(&mut out, *value);
    }
    out
}

fn encode_ranges(ranges: &[TableRange]) -> Vec<u8> {
    let mut out = Vec::with_capacity(ranges.len() * 8);
    for range in ranges {
        write_u32(&mut out, range.start);
        write_u32(&mut out, range.len);
    }
    out
}

fn write_color_vec(out: &mut Vec<u8>, colors: &[[f32; 4]]) {
    write_u32(out, colors.len() as u32);
    for color in colors {
        write_f32_array(out, color);
    }
}

fn write_f32_vec(out: &mut Vec<u8>, values: &[f32]) {
    write_u32(out, values.len() as u32);
    for value in values {
        write_f32(out, *value);
    }
}

fn write_f32_array<const N: usize>(out: &mut Vec<u8>, values: &[f32; N]) {
    for value in values {
        write_f32(out, *value);
    }
}

fn write_bytes_with_len(out: &mut Vec<u8>, bytes: &[u8]) {
    write_u32(out, bytes.len() as u32);
    out.extend_from_slice(bytes);
}

fn write_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn align4(value: u32) -> u32 {
    (value + 3) & !3
}

pub(crate) fn encode_paint_style(style: PaintStyle) -> u8 {
    match style {
        PaintStyle::Fill => 0,
        PaintStyle::Stroke => 1,
    }
}

pub(crate) fn encode_stroke_cap(cap: StrokeCap) -> u8 {
    match cap {
        StrokeCap::Butt => 0,
        StrokeCap::Round => 1,
        StrokeCap::Square => 2,
    }
}

pub(crate) fn encode_stroke_join(join: StrokeJoin) -> u8 {
    match join {
        StrokeJoin::Miter => 0,
        StrokeJoin::Round => 1,
        StrokeJoin::Bevel => 2,
    }
}

const BLEND_MODE_WIRE: [BlendMode; 29] = [
    BlendMode::Clear,
    BlendMode::Src,
    BlendMode::Dst,
    BlendMode::SrcOver,
    BlendMode::DstOver,
    BlendMode::SrcIn,
    BlendMode::DstIn,
    BlendMode::SrcOut,
    BlendMode::DstOut,
    BlendMode::SrcATop,
    BlendMode::DstATop,
    BlendMode::Xor,
    BlendMode::Plus,
    BlendMode::Modulate,
    BlendMode::Screen,
    BlendMode::Overlay,
    BlendMode::Darken,
    BlendMode::Lighten,
    BlendMode::ColorDodge,
    BlendMode::ColorBurn,
    BlendMode::HardLight,
    BlendMode::SoftLight,
    BlendMode::Difference,
    BlendMode::Exclusion,
    BlendMode::Multiply,
    BlendMode::Hue,
    BlendMode::Saturation,
    BlendMode::Color,
    BlendMode::Luminosity,
];

pub(crate) fn encode_blend_mode(mode: BlendMode) -> u8 {
    BLEND_MODE_WIRE.iter().position(|m| *m == mode).unwrap_or(3) as u8
}

pub(crate) fn decode_blend_mode(v: u8) -> Option<BlendMode> {
    BLEND_MODE_WIRE.get(v as usize).copied()
}

pub(crate) fn encode_tile_mode(mode: TileMode) -> u8 {
    match mode {
        TileMode::Clamp => 0,
        TileMode::Repeat => 1,
        TileMode::Mirror => 2,
        TileMode::Decal => 3,
    }
}

pub(crate) fn encode_blur_style(style: BlurStyle) -> u8 {
    match style {
        BlurStyle::Normal => 0,
        BlurStyle::Inner => 1,
        BlurStyle::Solid => 2,
        BlurStyle::Outer => 3,
    }
}

pub(crate) fn encode_path_fill_type(fill_type: FillType) -> u8 {
    match fill_type {
        FillType::Winding => 0,
        FillType::EvenOdd => 1,
    }
}



const fn ocir_str_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

const fn ocir_fields_match(opcode: u16, declared: &[(&str, u16)]) -> bool {
    let table = opcode::OP_FIELDS[opcode as usize];
    if table.len() != declared.len() {
        return false;
    }
    let mut i = 0;
    while i < table.len() {
        if !ocir_str_eq(table[i].name, declared[i].0) || table[i].bytes != declared[i].1 {
            return false;
        }
        i += 1;
    }
    true
}

macro_rules! ocir_field_bytes {
    (f32) => { 4u16 };
    (f32s2) => { 8u16 };
    (f32s6) => { 24u16 };
    (f32s9) => { 36u16 };
    (f32s16) => { 64u16 };
    (u32) => { 4u16 };
    (u8) => { 1u16 };
    (bool) => { 1u16 };
    (rect) => { 16u16 };
    (radii) => { 32u16 };
    (drrect) => { 48u16 };
    (coloru8) => { 4u16 };
    (colorf32) => { 16u16 };
}

macro_rules! ocir_write_field {
    ($w:expr, f32, $e:expr) => { write_f32($w, $e) };
    ($w:expr, f32s2, $e:expr) => { write_f32_array::<2>($w, $e) };
    ($w:expr, f32s6, $e:expr) => { write_f32_array::<6>($w, $e) };
    ($w:expr, f32s9, $e:expr) => { write_f32_array::<9>($w, $e) };
    ($w:expr, f32s16, $e:expr) => { write_f32_array::<16>($w, $e) };
    ($w:expr, u32, $e:expr) => { write_u32($w, $e) };
    ($w:expr, u8, $e:expr) => { write_u8($w, $e) };
    ($w:expr, bool, $e:expr) => { write_u8($w, u8::from($e)) };
    ($w:expr, rect, $e:expr) => { write_rect4($w, $e) };
    ($w:expr, radii, $e:expr) => { write_radii4($w, $e) };
    ($w:expr, drrect, $e:expr) => { write_drrect_spec($w, $e) };
    ($w:expr, coloru8, $e:expr) => { write_u32($w, encode_color_u8($e)) };
    ($w:expr, colorf32, $e:expr) => {{
        write_f32($w, $e.r);
        write_f32($w, $e.g);
        write_f32($w, $e.b);
        write_f32($w, $e.a);
    }};
}

macro_rules! ocir_regular_op {
    ($buf:expr, $opcode:path, { $( ($name:literal, $kind:ident, $e:expr) ),* $(,)? }) => {{
        const _: () = assert!(
            ocir_fields_match($opcode, &[ $( ($name, ocir_field_bytes!($kind)) ),* ]),
            concat!("OCIR field drift vs OP_FIELDS: opcode ", stringify!($opcode)),
        );
        #[allow(unused_mut, unused_variables)] // 零字段 op 只留 header，w 不读
        let mut w = OpWriter::new($buf, $opcode);
        $( ocir_write_field!(&mut w, $kind, $e); )*
    }};
}

fn encode_op(
    op: &DrawOp,
    buf: &mut Vec<u8>,
    f32_pool: &mut Vec<f32>,
    bytes_pool: &mut Vec<u8>,
    strings: &[String],
) {
    match op {
        DrawOp::Save => ocir_regular_op!(buf, opcode::SAVE, {}),

        DrawOp::SaveLayer {
            bounds,
            paint,
            alpha,
            backdrop,
        } => {
            let mut w = OpWriter::new(buf, opcode::SAVE_LAYER);
            let mut flags: u8 = 0;
            if bounds.is_some() {
                flags |= 0b01;
            }
            if paint.is_some() {
                flags |= 0b10;
            }
            if *backdrop {
                flags |= 0b100;
            }
            write_u8(&mut w, flags);
            if let Some(b) = bounds {
                write_rect4(&mut w, *b);
            } else {
                write_f32(&mut w, 0.0);
                write_f32(&mut w, 0.0);
                write_f32(&mut w, 0.0);
                write_f32(&mut w, 0.0);
            }
            write_u32(&mut w, paint.map(|p| p.0).unwrap_or(0));
            write_f32(&mut w, *alpha);
        }

        DrawOp::SaveBackdropLayer {
            bounds,
            radius,
            paint,
        } => {
            let mut w = OpWriter::new(buf, opcode::SAVE_BACKDROP_LAYER);
            let mut flags: u8 = 0;
            if bounds.is_some() {
                flags |= 0b01;
            }
            if paint.is_some() {
                flags |= 0b10;
            }
            write_u8(&mut w, flags);
            if let Some(b) = bounds {
                write_rect4(&mut w, *b);
            } else {
                write_f32(&mut w, 0.0);
                write_f32(&mut w, 0.0);
                write_f32(&mut w, 0.0);
                write_f32(&mut w, 0.0);
            }
            write_u32(&mut w, paint.map(|p| p.0).unwrap_or(0));
            write_f32(&mut w, 1.0);
            for r in radius {
                write_f32(&mut w, *r);
            }
        }

        DrawOp::BackdropRootStart => ocir_regular_op!(buf, opcode::BACKDROP_ROOT_START, {}),
        DrawOp::BackdropRootEnd => ocir_regular_op!(buf, opcode::BACKDROP_ROOT_END, {}),

        DrawOp::Restore => ocir_regular_op!(buf, opcode::RESTORE, {}),

        DrawOp::RestoreToCount { count } => ocir_regular_op!(buf, opcode::RESTORE_TO_COUNT, {
            ("count", u32, *count as u32),
        }),

        DrawOp::Translate { x, y } => ocir_regular_op!(buf, opcode::TRANSLATE, {
            ("x", f32, *x),
            ("y", f32, *y),
        }),

        DrawOp::Scale { x, y } => ocir_regular_op!(buf, opcode::SCALE, {
            ("x", f32, *x),
            ("y", f32, *y),
        }),

        DrawOp::Rotate { degrees, cx, cy } => ocir_regular_op!(buf, opcode::ROTATE, {
            ("degrees", f32, *degrees),
            ("cx", f32, *cx),
            ("cy", f32, *cy),
        }),

        DrawOp::Skew { sx, sy } => ocir_regular_op!(buf, opcode::SKEW, {
            ("sx", f32, *sx),
            ("sy", f32, *sy),
        }),

        DrawOp::Concat { matrix } => ocir_regular_op!(buf, opcode::CONCAT, {
            ("matrix", f32s9, matrix),
        }),

        DrawOp::SetMatrix44 { m } => ocir_regular_op!(buf, opcode::SET_MATRIX_44, {
            ("m", f32s16, m),
        }),

        DrawOp::SetFillStyle { color } => ocir_regular_op!(buf, opcode::SET_FILL_STYLE, {
            ("color", coloru8, *color),
        }),

        DrawOp::FillOvalBatch {
            rects,
            colors,
            count,
        } => {
            let mut w = OpWriter::new(buf, opcode::FILL_OVAL_BATCH);
            let c = *count as usize;
            let rect_off = f32_pool.len() as u32;
            f32_pool.extend_from_slice(&rects[..c * 4]);
            write_u32(&mut w, rect_off);
            write_u32(&mut w, (c * 4) as u32);
            let color_off = bytes_pool.len() as u32;
            bytes_pool.extend_from_slice(&colors[..c * 4]);
            write_u32(&mut w, color_off);
            write_u32(&mut w, (c * 4) as u32);
        }

        DrawOp::SetStrokeStyle { color } => ocir_regular_op!(buf, opcode::SET_STROKE_STYLE, {
            ("color", coloru8, *color),
        }),

        DrawOp::SetStyleLinearGradient {
            stroke,
            start,
            end,
            stops,
        } => ocir_regular_op!(buf, opcode::SET_STYLE_LINEAR_GRADIENT, {
            ("stroke", bool, *stroke),
            ("start", f32s2, start),
            ("end", f32s2, end),
            ("pool_start", u32, stops.start),
            ("len", u32, stops.len),
        }),

        DrawOp::SetStyleRadialGradient {
            stroke,
            start,
            end,
            stops,
        } => ocir_regular_op!(buf, opcode::SET_STYLE_RADIAL_GRADIENT, {
            ("stroke", bool, *stroke),
            ("circles", f32s6, &[start[0], start[1], start[2], end[0], end[1], end[2]]),
            ("pool_start", u32, stops.start),
            ("len", u32, stops.len),
        }),

        DrawOp::SetLineWidth { width } => ocir_regular_op!(buf, opcode::SET_LINE_WIDTH, {
            ("width", f32, *width),
        }),

        DrawOp::SetLineCap { cap } => ocir_regular_op!(buf, opcode::SET_LINE_CAP, {
            ("cap", u32, encode_line_cap(*cap)),
        }),

        DrawOp::SetLineJoin { join } => ocir_regular_op!(buf, opcode::SET_LINE_JOIN, {
            ("join", u32, encode_line_join(*join)),
        }),

        DrawOp::SetLineDash { intervals, phase } => ocir_regular_op!(buf, opcode::SET_LINE_DASH, {
            ("start", u32, intervals.start),
            ("len", u32, intervals.len),
            ("phase", f32, *phase),
        }),

        DrawOp::ClearLineDash => ocir_regular_op!(buf, opcode::CLEAR_LINE_DASH, {}),

        DrawOp::SetGlobalAlpha { alpha } => ocir_regular_op!(buf, opcode::SET_GLOBAL_ALPHA, {
            ("alpha", f32, *alpha),
        }),

        DrawOp::SetAntiAlias { enabled } => ocir_regular_op!(buf, opcode::SET_ANTI_ALIAS, {
            ("enabled", bool, *enabled),
        }),

        DrawOp::SetBlendMode { mode } => ocir_regular_op!(buf, opcode::SET_BLEND_MODE, {
            ("mode", u8, encode_blend_mode(*mode)),
        }),

        DrawOp::BeginPath => ocir_regular_op!(buf, opcode::BEGIN_PATH, {}),

        DrawOp::Path(path_op) => encode_path_op(buf, path_op),

        DrawOp::FillPath => ocir_regular_op!(buf, opcode::FILL_PATH, {}),

        DrawOp::StrokePath => ocir_regular_op!(buf, opcode::STROKE_PATH, {}),

        DrawOp::ClipPath {
            anti_alias,
            fill_type,
        } => ocir_regular_op!(buf, opcode::CLIP_PATH, {
            ("anti_alias", bool, *anti_alias),
            ("fill_type", u8, *fill_type as u8),
        }),

        DrawOp::Clear { color } => ocir_regular_op!(buf, opcode::CLEAR, {
            ("color", colorf32, color),
        }),

        DrawOp::Paint { paint } => ocir_regular_op!(buf, opcode::PAINT, {
            ("paint", u32, paint.0),
        }),

        DrawOp::Rect { rect, paint } => ocir_regular_op!(buf, opcode::RECT, {
            ("rect", rect, *rect),
            ("paint", u32, paint.0),
        }),

        DrawOp::RRect { rect, radii, paint } => ocir_regular_op!(buf, opcode::R_RECT, {
            ("rect", rect, *rect),
            ("radii", radii, *radii),
            ("paint", u32, paint.0),
        }),

        DrawOp::DRRect {
            outer,
            inner,
            paint,
        } => ocir_regular_op!(buf, opcode::D_RRECT, {
            ("outer", drrect, *outer),
            ("inner", drrect, *inner),
            ("paint", u32, paint.0),
        }),

        DrawOp::Oval { rect, paint } => ocir_regular_op!(buf, opcode::OVAL, {
            ("rect", rect, *rect),
            ("paint", u32, paint.0),
        }),

        DrawOp::Circle {
            cx,
            cy,
            radius,
            paint,
        } => ocir_regular_op!(buf, opcode::CIRCLE, {
            ("cx", f32, *cx),
            ("cy", f32, *cy),
            ("radius", f32, *radius),
            ("paint", u32, paint.0),
        }),

        DrawOp::Arc {
            rect,
            start,
            sweep,
            use_center,
            paint,
        } => ocir_regular_op!(buf, opcode::ARC, {
            ("rect", rect, *rect),
            ("start", f32, *start),
            ("sweep", f32, *sweep),
            ("use_center", bool, *use_center),
            ("paint", u32, paint.0),
        }),

        DrawOp::Line {
            x0,
            y0,
            x1,
            y1,
            paint,
        } => ocir_regular_op!(buf, opcode::LINE, {
            ("x0", f32, *x0),
            ("y0", f32, *y0),
            ("x1", f32, *x1),
            ("y1", f32, *y1),
            ("paint", u32, paint.0),
        }),

        DrawOp::Points {
            mode,
            points,
            paint,
        } => ocir_regular_op!(buf, opcode::POINTS, {
            ("mode", u32, encode_point_mode(*mode)),
            ("start", u32, points.start),
            ("len", u32, points.len),
            ("paint", u32, paint.0),
        }),

        DrawOp::DrawPath { path, paint } => ocir_regular_op!(buf, opcode::DRAW_PATH, {
            ("path", u32, path.0),
            ("paint", u32, paint.0),
        }),

        DrawOp::Image { image, x, y, paint } => {
            let mut w = OpWriter::new(buf, opcode::IMAGE);
            encode_image_ref_slot(&mut w, image, |s| Ok(lookup_string_id(strings, s)))
                .expect("OCIR image slot encoding failed (layout table drift)");
            write_f32(&mut w, *x);
            write_f32(&mut w, *y);
            write_u32(&mut w, paint.map(|p| p.0).unwrap_or(0xFFFF_FFFF));
        }

        DrawOp::ImageRect {
            image,
            src,
            dst,
            paint,
        } => {
            let mut w = OpWriter::new(buf, opcode::IMAGE_RECT);
            encode_image_ref_slot(&mut w, image, |s| Ok(lookup_string_id(strings, s)))
                .expect("OCIR image slot encoding failed (layout table drift)");
            write_u8(&mut w, if src.is_some() { 1 } else { 0 });
            if let Some(s) = src {
                write_rect4(&mut w, *s);
            } else {
                write_f32(&mut w, 0.0);
                write_f32(&mut w, 0.0);
                write_f32(&mut w, 0.0);
                write_f32(&mut w, 0.0);
            }
            write_rect4(&mut w, *dst);
            write_u32(&mut w, paint.map(|p| p.0).unwrap_or(0xFFFF_FFFF));
        }

        DrawOp::LottieRect {
            bundle_id,
            frame,
            dst,
        } => ocir_regular_op!(buf, opcode::LOTTIE_RECT, {
            ("bundle_id", u32, lookup_string_id(strings, bundle_id)),
            ("frame", f32, *frame),
            ("dst", rect, *dst),
        }),

        DrawOp::RuntimeEffect {
            effect,
            uniforms,
            children,
            dst,
        } => ocir_regular_op!(buf, opcode::RUNTIME_EFFECT, {
            ("effect", u32, effect.0),
            ("uniforms", u32, uniforms.0),
            ("children_start", u32, children.start),
            ("children_len", u32, children.len),
            ("dst", rect, *dst),
        }),

        DrawOp::ReplayRange { range } => ocir_regular_op!(buf, opcode::REPLAY_RANGE, {
            ("start_op", u32, range.start_op),
            ("op_len", u32, range.op_len),
        }),

        DrawOp::ReplaySubtreePicture { subtree, x, y } => ocir_regular_op!(buf, opcode::DRAW_SUBTREE_PICTURE, {
            ("subtree", u32, subtree.0),
            ("x", f32, *x),
            ("y", f32, *y),
        }),

        DrawOp::FillPattern {
            path,
            subtree,
            tile,
            pattern_transform,
            opacity,
            rasterize_at,
        } => {
            let mut w = OpWriter::new(buf, opcode::FILL_PATTERN);
            write_u32(&mut w, path.0);
            write_u32(&mut w, subtree.0);
            for v in [tile.x, tile.y, tile.width, tile.height] {
                write_f32(&mut w, v);
            }
            for v in pattern_transform {
                write_f32(&mut w, *v);
            }
            write_f32(&mut w, *opacity);
            write_u8(&mut w, u8::from(rasterize_at.is_some()));
            let [rx, ry] = rasterize_at.unwrap_or([0.0, 0.0]);
            write_f32(&mut w, rx);
            write_f32(&mut w, ry);
        }

        DrawOp::StrokePattern {
            path,
            subtree,
            tile,
            pattern_transform,
            opacity,
            stroke,
        } => ocir_regular_op!(buf, opcode::STROKE_PATTERN, {
            ("path", u32, path.0),
            ("subtree", u32, subtree.0),
            ("tile", rect, *tile),
            ("transform", f32s6, pattern_transform),
            ("opacity", f32, *opacity),
            ("width", f32, stroke.width),
            ("cap", u8, stroke.cap as u8),
            ("join", u8, stroke.join as u8),
            ("miter", f32, stroke.miter_limit),
        }),

        DrawOp::MaskClip {
            subtree,
            kind,
            region,
        } => ocir_regular_op!(buf, opcode::MASK_CLIP, {
            ("subtree", u32, subtree.0),
            ("kind", u8, *kind),
            ("region", rect, *region),
        }),

        DrawOp::DrawSubtreePicture { .. } => {
            unreachable!(
                "DrawOp::DrawSubtreePicture must be translated into ReplaySubtreePicture \
                 before binary encoding"
            );
        }
    }
}


fn encode_path_op(buf: &mut Vec<u8>, path_op: &PathOp) {
    match path_op {
        PathOp::MoveTo { x, y } => ocir_regular_op!(buf, opcode::PATH_MOVE_TO_OP, {
            ("x", f32, *x),
            ("y", f32, *y),
        }),
        PathOp::LineTo { x, y } => ocir_regular_op!(buf, opcode::PATH_LINE_TO_OP, {
            ("x", f32, *x),
            ("y", f32, *y),
        }),
        PathOp::QuadTo { cx, cy, x, y } => ocir_regular_op!(buf, opcode::PATH_QUAD_TO_OP, {
            ("cx", f32, *cx),
            ("cy", f32, *cy),
            ("x", f32, *x),
            ("y", f32, *y),
        }),
        PathOp::CubicTo {
            c1x,
            c1y,
            c2x,
            c2y,
            x,
            y,
        } => ocir_regular_op!(buf, opcode::PATH_CUBIC_TO_OP, {
            ("c1x", f32, *c1x),
            ("c1y", f32, *c1y),
            ("c2x", f32, *c2x),
            ("c2y", f32, *c2y),
            ("x", f32, *x),
            ("y", f32, *y),
        }),
        PathOp::Close => ocir_regular_op!(buf, opcode::PATH_CLOSE_OP, {}),
        PathOp::AddRect {
            x,
            y,
            width,
            height,
        } => ocir_regular_op!(buf, opcode::PATH_ADD_RECT_OP, {
            ("x", f32, *x),
            ("y", f32, *y),
            ("width", f32, *width),
            ("height", f32, *height),
        }),
        PathOp::AddRRect {
            x,
            y,
            width,
            height,
            radius,
        } => ocir_regular_op!(buf, opcode::PATH_ADD_RRECT_OP, {
            ("x", f32, *x),
            ("y", f32, *y),
            ("width", f32, *width),
            ("height", f32, *height),
            ("radius", f32, *radius),
        }),
        PathOp::AddOval {
            x,
            y,
            width,
            height,
        } => ocir_regular_op!(buf, opcode::PATH_ADD_OVAL_OP, {
            ("x", f32, *x),
            ("y", f32, *y),
            ("width", f32, *width),
            ("height", f32, *height),
        }),
        PathOp::AddArc {
            x,
            y,
            width,
            height,
            start_angle,
            sweep_angle,
        } => ocir_regular_op!(buf, opcode::PATH_ADD_ARC_OP, {
            ("x", f32, *x),
            ("y", f32, *y),
            ("width", f32, *width),
            ("height", f32, *height),
            ("start_angle", f32, *start_angle),
            ("sweep_angle", f32, *sweep_angle),
        }),
    }
}


