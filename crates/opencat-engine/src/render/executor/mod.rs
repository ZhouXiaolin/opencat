pub mod paint;
pub mod path;
pub(crate) mod replay;

use opencat_core::ir::draw_frame::DrawOpFrame;
use opencat_core::ir::draw_types::ImageRef;
use skia_safe::{Canvas, Image, ImageInfo, Paint, PathBuilder, Rect, RuntimeEffect, Surface};

#[cfg(target_os = "linux")]
use skia_safe::skottie::Animation;
use std::collections::HashMap;

#[cfg(target_os = "linux")]
pub(crate) type LottieAnimation = Animation;
#[cfg(not(target_os = "linux"))]
pub(crate) type LottieAnimation = ();

#[derive(Debug, Default)]
pub struct DrawStats {
    pub op_count: u32,
    pub cache_hits: u32,
}

#[derive(Debug)]
pub struct DrawError(pub String);

impl std::fmt::Display for DrawError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "DrawError: {}", self.0)
    }
}

impl std::error::Error for DrawError {}

pub(crate) struct TileOvalClip {
    pub(crate) rects: Vec<Rect>,
    pub(crate) depth: u32,
}

pub struct EngineDrawExecutor {
    pub(crate) current_path: Option<PathBuilder>,
    pub(crate) current_fill_paint: Paint,
    pub(crate) current_stroke_paint: Paint,
    pub(crate) current_alpha: f32,
    pub(crate) compiled_pictures: HashMap<u64, skia_safe::Picture>,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) lottie_cache: HashMap<String, LottieAnimation>,
    pub(crate) backdrop_pictures: Vec<skia_safe::Picture>,
    pub(crate) backdrop_next: usize,
    pub(crate) backdrop_building: bool,
    pub(crate) backdrop_skip_before: Option<usize>,
    pub(crate) mask_stack: Vec<skia_safe::Image>,
    pub(crate) layer_marks: Vec<usize>,
    pub(crate) mask_replay: u32,
    pub(crate) gpu_ctx: Option<*mut skia_safe::gpu::DirectContext>,
    pub(crate) probe_window: Option<skia_safe::Rect>,
    pub(crate) probe_stack: Vec<(usize, usize, usize, u8)>,
    pub(crate) probe_popped: Option<(usize, usize, u64, u8)>,
    pub(crate) probe_op_seq: usize,
    pub(crate) probe_on: bool,
    pub(crate) tile_oval_clip: Option<TileOvalClip>,
}

impl EngineDrawExecutor {
    pub fn new() -> Self {
        Self {
            current_path: None,
            current_fill_paint: Paint::default(),
            current_stroke_paint: Paint::default(),
            current_alpha: 1.0,
            compiled_pictures: HashMap::new(),
            lottie_cache: HashMap::new(),
            backdrop_pictures: Vec::new(),
            backdrop_next: 0,
            backdrop_building: false,
            backdrop_skip_before: None,
            mask_stack: Vec::new(),
            layer_marks: Vec::new(),
            mask_replay: 0,
            gpu_ctx: None,
            probe_window: None,
            probe_stack: Vec::new(),
            probe_popped: None,
            probe_op_seq: 0,
            probe_on: false,
            tile_oval_clip: None,
        }
    }

    pub(crate) fn gpu_surface(&self, info: &ImageInfo) -> Option<Surface> {
        let ctx = unsafe { &mut *self.gpu_ctx? };
        skia_safe::gpu::surfaces::render_target(
            ctx,
            skia_safe::gpu::Budgeted::Yes,
            info,
            None,
            skia_safe::gpu::SurfaceOrigin::TopLeft,
            None,
            None,
            None,
        )
    }

    pub fn begin_frame(&mut self) {
        self.compiled_pictures.clear();
        self.current_path = None;
        self.current_fill_paint = Paint::default();
        let mut sp = Paint::default();
        sp.set_style(skia_safe::paint::Style::Stroke);
        self.current_stroke_paint = sp;
        self.current_alpha = 1.0;
        self.mask_stack.clear();
        self.layer_marks.clear();
        self.mask_replay = 0;
        self.backdrop_skip_before = None;
        self.probe_stack.clear();
        self.probe_popped = None;
        self.probe_window = None;
        self.probe_op_seq = 0;
        self.tile_oval_clip = None;
    }
}

impl Default for EngineDrawExecutor {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Default)]
pub struct EnginePreparedFrameMedia {
    pub images: Vec<Image>,
    pub image_index: HashMap<ImageRef, usize>,
    pub runtime_effects: Vec<PreparedRuntimeEffect>,
    pub image_scales: Vec<(f32, f32)>,
}

pub struct PreparedRuntimeEffect {
    pub effect: RuntimeEffect,
    pub hash: u64,
    pub sksl: String,
}

impl From<RuntimeEffect> for PreparedRuntimeEffect {
    fn from(effect: RuntimeEffect) -> Self {
        Self {
            effect,
            hash: 0,
            sksl: String::new(),
        }
    }
}

impl EngineDrawExecutor {
    pub fn execute(
        &mut self,
        draw: &DrawOpFrame,
        media: &EnginePreparedFrameMedia,
        target: &Canvas,
    ) -> Result<DrawStats, DrawError> {
        self.begin_frame();
        replay::replay_frame(self, target, draw, media)
    }

    #[cfg(target_os = "linux")]
    pub fn ensure_lottie_animations<P: Fn(&str) -> Option<Vec<u8>>>(
        &mut self,
        draw: &DrawOpFrame,
        resolve_bytes: P,
    ) {
        use opencat_core::ir::draw_op::DrawOp;
        let bundle_ids: Vec<String> = draw
            .ops
            .iter()
            .chain(draw.subtrees.iter().flat_map(|s| s.iter()))
            .filter_map(|op| match op {
                DrawOp::LottieRect { bundle_id, .. } => Some(bundle_id.clone()),
                _ => None,
            })
            .filter(|id| !self.lottie_cache.contains_key(id))
            .collect();
        for bundle_id in bundle_ids {
            if let Some(bytes) = resolve_bytes(&bundle_id) {
                if let Ok(json) = std::str::from_utf8(&bytes) {
                    if let Some(anim) = Animation::from_str(json) {
                        self.lottie_cache.insert(bundle_id, anim);
                    }
                }
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    pub fn ensure_lottie_animations<P: Fn(&str) -> Option<Vec<u8>>>(
        &mut self,
        _draw: &DrawOpFrame,
        _resolve_bytes: P,
    ) {
    }

}
