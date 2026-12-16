pub mod paint;
pub mod path;
pub(crate) mod replay;

use opencat_core::ir::draw_frame::DrawOpFrame;
use opencat_core::ir::draw_types::ImageRef;
use skia_safe::{Canvas, Image, ImageInfo, Paint, PathBuilder, Rect, RuntimeEffect, Surface};

#[cfg(target_os = "linux")]
use skia_safe::skottie::Animation;
use std::collections::HashMap;
use std::path::Path;

/// Cached Lottie animation handle. A `()` placeholder keeps the cache field
/// (and the replay match arm that reads it) compiling when Skottie is off.
/// Keep the `target_os = "linux"` condition in sync with the `skottie`
/// feature on `skia-safe` in `Cargo.toml`.
#[cfg(target_os = "linux")]
pub(crate) type LottieAnimation = Animation;
#[cfg(not(target_os = "linux"))]
pub(crate) type LottieAnimation = ();

/// Statistics returned after a frame execution.
#[derive(Debug, Default)]
pub struct DrawStats {
    pub op_count: u32,
    pub cache_hits: u32,
}

/// Error type for draw execution failures.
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

/// Engine-side draw executor. Owns the current canvas state
/// and replays DrawOpFrame onto a skia_safe::Canvas.
pub struct EngineDrawExecutor {
    pub(crate) current_path: Option<PathBuilder>,
    pub(crate) current_fill_paint: Paint,
    pub(crate) current_stroke_paint: Paint,
    pub(crate) current_alpha: f32,
    pub(crate) compiled_pictures: HashMap<u64, skia_safe::Picture>,
    /// Native Lottie animations, keyed by bundle id. Stays empty when the
    /// `skottie` feature is off (e.g. macOS and Windows) — see [`Self::ensure_lottie_animations`].
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) lottie_cache: HashMap<String, LottieAnimation>,
    /// CSS `backdrop-filter` 两遍法：每个 `SaveBackdropLayer` 之前的 op 重放
    /// 录成的 picture（按出现顺序）。这版 Skia 的 `SaveLayerRec::backdrop`
    /// 嵌套在祖先层内会静默失效，改为层内 `draw_picture` + filter 打底。
    /// 仅在 `replay_frame` 内非空。
    pub(crate) backdrop_pictures: Vec<skia_safe::Picture>,
    /// 下一个待消费的 `backdrop_pictures` 槽位。
    pub(crate) backdrop_next: usize,
    /// 预录前缀期间为真：此时 `SaveBackdropLayer` 走原始 Skia 路径且不消费槽位。
    pub(crate) backdrop_building: bool,
    /// svg `<mask>` 的 coverage 栈（全帧 skia Image，rgb=0、a=coverage）。
    /// MaskClip 时折算入栈；所在层 Restore 前以 DstIn blend 画回层上——
    /// 全程 canvas API 无像素拷贝。
    pub(crate) mask_stack: Vec<skia_safe::Image>,
    /// 各 `SaveLayer` 入栈时的 mask_stack 长度基准；Restore 时 drain 到该
    /// 长度。只记 SaveLayer 不记 Save，多余的 Restore 不弹记录——emit 侧
    /// SaveLayer/Restore 历史配平不严格（1:2），按记录配对会整体错位。
    pub(crate) layer_marks: Vec<usize>,
    /// mask 子树重放深度：重放期间子树自己的 SaveLayer/Restore 不得触碰
    /// layer_marks（否则子树的配平 Restore 会弹掉主流程的层基准）。
    pub(crate) mask_replay: u32,
    /// 帧内挂接的 GPU 合成 context（裸指针）：瓦片等离屏面优先建 GPU 后端，
    /// 与主合成面同 context、快照即 GPU 纹理零拷贝贴回。由
    /// `VkRenderSession::execute_render` 在 `compositor.split()` 后挂接、块尾
    /// 撤下——借用期由挂接方保证（瓦片重放期间主 canvas 不被触碰）。
    /// `None`（CPU 会话/测试）时离屏面退回 CPU raster，语义不变。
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

    /// 在挂接的 GPU context 上建离屏面；未挂接（CPU 会话/测试）返回 `None`，
    /// 调用方退回 CPU raster。
    pub(crate) fn gpu_surface(&self, info: &ImageInfo) -> Option<Surface> {
        let ctx = unsafe { &mut *self.gpu_ctx? };
        // sample_count=0（解析 AA）：MSAA 8x 实测反而灾难性偏差（f545 mae
        // 7.5→31.9、p32 0.1%→39.6%，resolve 权重与位图语义不符）；解析 AA
        // 与 CPU raster 仅边缘过渡带小幅差（p32 0.1% vs 参考）。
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

/// Prepared frame media for executor consumption.
#[derive(Default)]
pub struct EnginePreparedFrameMedia {
    pub images: Vec<Image>,
    pub image_index: HashMap<ImageRef, usize>,
    pub runtime_effects: Vec<PreparedRuntimeEffect>,
    /// 与 `images` 平行的逐轴解码缩放比（解码宽高 / 声明原图宽高；16px 桶
    /// 逐轴对齐，两轴不等）。预缩小解码时重放按此把 `DrawOp::ImageRect` 的
    /// 声明坐标系 src 映射到解码像素，并补偿 `DrawOp::Image` 的自然尺寸语义；
    /// 缺省 (1.0, 1.0)（native/lazy，无缩放）。
    pub image_scales: Vec<(f32, f32)>,
}

/// 一个已编译的 runtime effect。`hash` 是宿主线程本地编译 memo 的键，
/// `sksl` 供分带编译使用（现无分带路径，保留字段供 memo 语义）。
pub struct PreparedRuntimeEffect {
    pub effect: RuntimeEffect,
    pub hash: u64,
    pub sksl: String,
}

impl From<RuntimeEffect> for PreparedRuntimeEffect {
    /// 测试与无 wire spec 的路径用（hash=0 不命中 memo）。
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

    /// Without Skottie there is no native Lottie renderer: leave the cache
    /// empty so [`crate::render::executor::replay`] skips `LottieRect` ops instead of
    /// pulling `skottie` into the binary.
    #[cfg(not(target_os = "linux"))]
    pub fn ensure_lottie_animations<P: Fn(&str) -> Option<Vec<u8>>>(
        &mut self,
        _draw: &DrawOpFrame,
        _resolve_bytes: P,
    ) {
    }

    pub fn evict_range(&mut self, fingerprint: u64) {
        self.compiled_pictures.remove(&fingerprint);
    }
}
