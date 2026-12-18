//! 纯计算文本测量与字形光栅化。不依赖 Skia/平台字体管理，用 cosmic-text + fontdb。

use std::{
    cell::RefCell,
    hash::{Hash, Hasher},
    ops::Range,
    sync::Arc,
};

use cosmic_text::{
    Attrs, Buffer, Command, Fallback, FontSystem, Metrics, PlatformFallback, Shaping, SwashCache,
    SwashContent,
};
use hashbrown::HashMap;

use crate::style::{ComputedTextStyle, GenericFamily, TextAlign, TextTransform};
use unicode_segmentation::UnicodeSegmentation;

// ── Types ──────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextMeasurement {
    pub width: f32,
    pub height: f32,
}

/// Backend-agnostic glyph data. Outline paths for regular text,
/// pre-rasterized RGBA bitmaps for color glyphs (e.g., emoji).
#[derive(Clone, Debug)]
pub enum GlyphData {
    /// Vector outline path commands in design units (unscaled).
    /// `upem` is the font's units-per-em for computing scale at draw time.
    Outline(Vec<Command>, f32),
    /// Pre-rasterized color bitmap (e.g., emoji glyphs)
    ColorImage {
        rgba: Vec<u8>,
        width: u32,
        height: u32,
        placement_left: i32,
        placement_top: i32,
    },
}

/// A positioned glyph reference into the deduplicated glyph map.
///
/// `cache_key` includes font_size + subpixel bins (used for glyph data lookup).
/// `outline_key` uses only (font_id, glyph_id) for shared shape caching.
#[derive(Clone, Debug)]
pub struct GlyphPosition {
    pub cache_key: u64,
    pub outline_key: u64,
    pub x: f32,
    pub y: f32,
    /// Unquantized x. cosmic-text bins `x` into 1/4px via CacheKey (see
    /// `LayoutGlyph::physical`); vectorial output (SVG) needs the raw f32.
    pub x_precise: f32,
    /// Byte range of the glyph within the original (transformed) text,
    /// used for text-unit override grouping.
    pub byte_range: Range<usize>,
}

/// Per-line layout metrics.
#[derive(Clone, Debug)]
pub struct TextLine {
    pub y: f32,
    pub width: f32,
    pub positions: Vec<GlyphPosition>,
    pub line_height: f32,
}

/// Complete text rasterization result with deduplicated glyph data.
///
/// Same glyph occurring multiple times in the text is stored only once
/// in `glyphs`. `lines` references glyphs by `cache_key`.
#[derive(Clone, Debug)]
pub struct TextRasterization {
    /// Deduplicated glyph data keyed by cache_key
    pub glyphs: HashMap<u64, GlyphData>,
    /// Lines with positioned glyphs
    pub lines: Vec<TextLine>,
    /// Vertical metrics of the font that actually shaped the first glyph
    /// (px domain; ascent positive, descent negative). Decoration
    /// underlines and baseline alignment hang off this — querying the
    /// family separately can pick a different face than shaping's
    /// fallback did.
    pub metrics: Option<FontTextMetrics>,
    pub line_height: f32,
}

/// Vertical font metrics for text decorations and baseline alignment.
/// Read from post/os2 via swash — the same tables usvg consults.
#[derive(Clone, Copy, Debug)]
pub struct FontTextMetrics {
    pub ascent: f32,
    pub descent: f32,
    /// OS/2 sTypoAscender/sTypoDescender in px, descent positive down.
    ///
    /// Browsers position canvas text (`textBaseline`) with these, not with the
    /// hhea ascent/descent above: Chromium's `top`/`middle`/`bottom` offsets
    /// are `typo_ascent`, `(typo_ascent - typo_descent) / 2` and
    /// `-typo_descent`. For a CJK face the two differ by ~0.28 em, which is
    /// a whole pixel of baseline at 12-16 px.
    pub typo_ascent: f32,
    pub typo_descent: f32,
    pub x_height: f32,
    /// Baseline to top-of-underline (post.underlinePosition, usually negative).
    pub underline_offset: f32,
    /// Baseline to top-of-strikeout (os2 yStrikeoutPosition).
    pub strikeout_offset: f32,
    /// Underline/strikeout stroke thickness (post.underlineThickness).
    pub stroke_size: f32,
    /// Baseline shift for `sub`/`super` (os2 ySubscriptYOffset /
    /// ySuperscriptYOffset; swash 不读这两项，usvg 同源直读 os2)。
    pub subscript_offset: f32,
    pub superscript_offset: f32,
}

// ── Font database ──────────────────────────────────────────────────────────

/// Empty database — default for core and web until the host loads fonts.
pub fn empty_font_db() -> fontdb::Database {
    fontdb::Database::new()
}

/// Build a database from raw font bytes and map generic `sans-serif` to `sans_serif_family`.
pub fn font_db_from_bytes(faces: &[Vec<u8>], sans_serif_family: &str) -> fontdb::Database {
    let mut db = empty_font_db();
    for data in faces {
        db.load_font_data(data.clone());
    }
    db.set_sans_serif_family(sans_serif_family);
    db
}

/// Append font bytes to a copy of `db`.
pub fn extend_font_db(db: &fontdb::Database, extra_faces: &[Vec<u8>]) -> fontdb::Database {
    let mut next = db.clone();
    for data in extra_faces {
        next.load_font_data(data.clone());
    }
    next
}

/// Load extra directories into a copy of `db`.
pub fn extend_font_db_with_dirs(db: &fontdb::Database, dirs: &[&str]) -> fontdb::Database {
    let mut next = db.clone();
    for dir in dirs {
        next.load_fonts_dir(dir);
    }
    next
}

// ── Per-render font db scope (script canvas text measure) ───────────────────

thread_local! {
    static SCOPED_FONT_DB: RefCell<Option<Arc<fontdb::Database>>> = const { RefCell::new(None) };
}

/// Run `f` while script bindings use this font database (e.g. `canvas.measureText`).
pub fn scope_font_db<R>(db: &Arc<fontdb::Database>, f: impl FnOnce() -> R) -> R {
    shape_cache_set_db(db);
    SCOPED_FONT_DB.with(|cell| {
        let prev = cell.borrow_mut().replace(db.clone());
        let out = f();
        *cell.borrow_mut() = prev;
        out
    })
}

thread_local! {
    /// 帧外脚本时机的兜底库。帧内求值有 `scope_font_db` 精确库；但脚本也会
    /// 在无 scope 的时机触达文本度量（parse 期顶层 `measureText`、session
    /// 泵里的 realm flush 回调），此时 scoped 查不到——宿主装载完字体后
    /// 经 [`set_script_fallback_db`] 注入，避免退回空库（cosmic-text 在
    /// 零 face 库上 shape 直接 panic，wasm trap 还会泄漏脚本桥的借用
    /// guard，后续所有 binding 报 already_borrowed）。
    static SCRIPT_FALLBACK_DB: RefCell<Option<Arc<fontdb::Database>>> =
        const { RefCell::new(None) };
}

/// 宿主注入帧外脚本度量的兜底字体库（engine: html 默认面+系统目录；
/// web: base faces）。幂等覆盖。
pub fn set_script_fallback_db(db: Arc<fontdb::Database>) {
    SCRIPT_FALLBACK_DB.with(|cell| *cell.borrow_mut() = Some(db));
}

/// `Arc` 共享的 scoped 字体库。clone 仅增加引用计数，脚本每次 `measureText` /
/// `fillText` 不再深拷贝整库。
fn font_db_for_script() -> Arc<fontdb::Database> {
    SCOPED_FONT_DB
        .with(|cell| cell.borrow().clone())
        .or_else(|| SCRIPT_FALLBACK_DB.with(|cell| cell.borrow().clone()))
        .unwrap_or_else(|| Arc::new(empty_font_db()))
}

const SHAPE_CACHE_CAP: usize = 8192;

struct ShapeCache {
    db: Arc<fontdb::Database>,
    line: HashMap<u64, LineMeasure>,
    text: HashMap<u64, TextMeasurement>,
}

thread_local! {
    static SHAPE_CACHE: RefCell<Option<ShapeCache>> = const { RefCell::new(None) };
}

fn shape_cache_set_db(db: &Arc<fontdb::Database>) {
    SHAPE_CACHE.with(|cell| {
        let mut slot = cell.borrow_mut();
        let stale = match slot.as_ref() {
            Some(cache) => !Arc::ptr_eq(&cache.db, db),
            None => true,
        };
        if stale {
            *slot = Some(ShapeCache {
                db: db.clone(),
                line: HashMap::default(),
                text: HashMap::default(),
            });
        }
    });
}

#[inline]
fn db_addr(db: &fontdb::Database) -> usize {
    db as *const fontdb::Database as usize
}

#[inline]
fn shape_cache_active(db: &fontdb::Database) -> bool {
    let addr = db_addr(db);
    SHAPE_CACHE.with(|cell| {
        cell.borrow()
            .as_ref()
            .is_some_and(|c| db_addr(&c.db) == addr)
    })
}

fn shape_line_key(transformed: &str, style: &ComputedTextStyle) -> u64 {
    use std::hash::Hasher;
    let mut h = ahash::AHasher::default();
    transformed.hash(&mut h);
    style.text_px.to_bits().hash(&mut h);
    style.font_family.hash(&mut h);
    style.font_stack.hash(&mut h);
    style.font_generic.hash(&mut h);
    style.font_weight.hash(&mut h);
    style.font_style.hash(&mut h);
    style.letter_spacing.to_bits().hash(&mut h);
    style.line_height.map(f32::to_bits).hash(&mut h);
    style.line_height_px.map(f32::to_bits).hash(&mut h);
    h.finish()
}

fn shape_text_key(transformed: &str, style: &ComputedTextStyle, layout_width: Option<f32>) -> u64 {
    use std::hash::Hasher;
    let mut h = ahash::AHasher::default();
    transformed.hash(&mut h);
    style.text_px.to_bits().hash(&mut h);
    style.font_family.hash(&mut h);
    style.font_stack.hash(&mut h);
    style.font_generic.hash(&mut h);
    style.font_weight.hash(&mut h);
    style.font_style.hash(&mut h);
    style.letter_spacing.to_bits().hash(&mut h);
    style.line_height.map(f32::to_bits).hash(&mut h);
    style.line_height_px.map(f32::to_bits).hash(&mut h);
    match layout_width {
        Some(w) => {
            w.to_bits().hash(&mut h);
            1u8.hash(&mut h);
        }
        None => 0u8.hash(&mut h),
    }
    h.finish()
}

#[inline]
fn shape_cache_get_line(key: u64, db: &fontdb::Database) -> Option<LineMeasure> {
    let addr = db_addr(db);
    SHAPE_CACHE.with(|cell| {
        cell.borrow()
            .as_ref()
            .filter(|c| db_addr(&c.db) == addr)
            .and_then(|c| c.line.get(&key).copied())
    })
}

#[inline]
fn shape_cache_put_line(key: u64, db: &fontdb::Database, val: LineMeasure) {
    let addr = db_addr(db);
    SHAPE_CACHE.with(|cell| {
        if let Some(c) = cell.borrow_mut().as_mut() {
            if db_addr(&c.db) == addr && c.line.len() < SHAPE_CACHE_CAP {
                c.line.insert(key, val);
            }
        }
    });
}

#[inline]
fn shape_cache_get_text(key: u64, db: &fontdb::Database) -> Option<TextMeasurement> {
    let addr = db_addr(db);
    SHAPE_CACHE.with(|cell| {
        cell.borrow()
            .as_ref()
            .filter(|c| db_addr(&c.db) == addr)
            .and_then(|c| c.text.get(&key).copied())
    })
}

#[inline]
fn shape_cache_put_text(key: u64, db: &fontdb::Database, val: TextMeasurement) {
    let addr = db_addr(db);
    SHAPE_CACHE.with(|cell| {
        if let Some(c) = cell.borrow_mut().as_mut() {
            if db_addr(&c.db) == addr && c.text.len() < SHAPE_CACHE_CAP {
                c.text.insert(key, val);
            }
        }
    });
}

// ── Fallback policy ────────────────────────────────────────────────────────

/// Codepoints with `Emoji_Presentation=Yes` (Unicode 15.1 `emoji-data.txt`, the
/// same property Chrome's ICU uses). These render as color emoji by default; a
/// text-presentation glyph requires an explicit `U+FE0F`… the inverse of what a
/// naive "emoji face first" fallback does to text-default symbols (`✳` U+2733,
/// `→` U+2192, `▏` U+258F are NOT in this set). Chromium source of truth:
/// unicode `Emoji` property data; extracted via `\p{Emoji_Presentation}`.
const EMOJI_PRESENTATION_RANGES: &[(u32, u32)] = &[
    (0x231A, 0x231B),
    (0x23E9, 0x23EC),
    (0x23F0, 0x23F0),
    (0x23F3, 0x23F3),
    (0x25FD, 0x25FE),
    (0x2614, 0x2615),
    (0x2648, 0x2653),
    (0x267F, 0x267F),
    (0x2693, 0x2693),
    (0x26A1, 0x26A1),
    (0x26AA, 0x26AB),
    (0x26BD, 0x26BE),
    (0x26C4, 0x26C5),
    (0x26CE, 0x26CE),
    (0x26D4, 0x26D4),
    (0x26EA, 0x26EA),
    (0x26F2, 0x26F3),
    (0x26F5, 0x26F5),
    (0x26FA, 0x26FA),
    (0x26FD, 0x26FD),
    (0x2705, 0x2705),
    (0x270A, 0x270B),
    (0x2728, 0x2728),
    (0x274C, 0x274C),
    (0x274E, 0x274E),
    (0x2753, 0x2755),
    (0x2757, 0x2757),
    (0x2795, 0x2797),
    (0x27B0, 0x27B0),
    (0x27BF, 0x27BF),
    (0x2B1B, 0x2B1C),
    (0x2B50, 0x2B50),
    (0x2B55, 0x2B55),
    (0x1F004, 0x1F004),
    (0x1F0CF, 0x1F0CF),
    (0x1F18E, 0x1F18E),
    (0x1F191, 0x1F19A),
    (0x1F1E6, 0x1F1FF),
    (0x1F201, 0x1F201),
    (0x1F21A, 0x1F21A),
    (0x1F22F, 0x1F22F),
    (0x1F232, 0x1F236),
    (0x1F238, 0x1F23A),
    (0x1F250, 0x1F251),
    (0x1F300, 0x1F320),
    (0x1F32D, 0x1F335),
    (0x1F337, 0x1F37C),
    (0x1F37E, 0x1F393),
    (0x1F3A0, 0x1F3CA),
    (0x1F3CF, 0x1F3D3),
    (0x1F3E0, 0x1F3F0),
    (0x1F3F4, 0x1F3F4),
    (0x1F3F8, 0x1F43E),
    (0x1F440, 0x1F440),
    (0x1F442, 0x1F4FC),
    (0x1F4FF, 0x1F53D),
    (0x1F54B, 0x1F54E),
    (0x1F550, 0x1F567),
    (0x1F57A, 0x1F57A),
    (0x1F595, 0x1F596),
    (0x1F5A4, 0x1F5A4),
    (0x1F5FB, 0x1F64F),
    (0x1F680, 0x1F6C5),
    (0x1F6CC, 0x1F6CC),
    (0x1F6D0, 0x1F6D2),
    (0x1F6D5, 0x1F6D8),
    (0x1F6DC, 0x1F6DF),
    (0x1F6EB, 0x1F6EC),
    (0x1F6F4, 0x1F6FC),
    (0x1F7E0, 0x1F7EB),
    (0x1F7F0, 0x1F7F0),
    (0x1F90C, 0x1F93A),
    (0x1F93C, 0x1F945),
    (0x1F947, 0x1F9FF),
    (0x1FA70, 0x1FA7C),
    (0x1FA80, 0x1FA8A),
    (0x1FA8E, 0x1FAC6),
    (0x1FAC8, 0x1FAC8),
    (0x1FACD, 0x1FADC),
    (0x1FADF, 0x1FAEA),
    (0x1FAEF, 0x1FAF8),
];

/// VARIATION SELECTOR-16 — appended to a text-presentation codepoint to force
/// emoji presentation (`✳︎` → colored emoji), exactly as Chrome treats it.
const VARIATION_SELECTOR_16: char = '\u{FE0F}';

fn is_emoji_presentation(cp: char) -> bool {
    let c = cp as u32;
    EMOJI_PRESENTATION_RANGES
        .binary_search_by(|(lo, hi)| {
            if c < *lo {
                std::cmp::Ordering::Greater
            } else if c > *hi {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

/// Does this text contain clusters a browser renders as color emoji (default
/// emoji presentation, or an explicit VS16)? Granularity is per text, matching
/// the shaper's per-run fallback list; mixed presentation+text-emoji strings
/// are a known approximation (both get the emoji-first list).
fn text_prefers_emoji(text: &str) -> bool {
    text.chars()
        .any(|ch| is_emoji_presentation(ch) || ch == VARIATION_SELECTOR_16)
}

/// cosmic-text fallback lists ordered for browser parity.
///
/// Chrome resolves a missing glyph by walking the CSS font stack, then its
/// generic tail (`monospace`/`sans-serif`/`serif`), with fontconfig's
/// preferences: a `'Courier New', monospace` tail metric-aliases to Liberation
/// Mono (the effective monospace), per-charset sorts put Liberation Sans ahead
/// of DejaVu Sans for `→`, and glyphs the aliased faces lack (`▾`/`✳`/`↵`/`◆`)
/// fall through to DejaVu Sans, fontconfig's default-family answer.
/// cosmic-text's fallback iterator tests glyph coverage as it walks the name
/// list, so encoding that preference as name order reproduces the browser.
///
/// The color-emoji face is hoisted to the front ONLY for texts that contain
/// default-emoji-presentation clusters or an explicit VS16 — hoisting it
/// unconditionally would capture text-presentation symbols (`✳`) as color
/// bitmaps, which is not what a browser does.
struct ShapingFallback {
    generic: Option<GenericFamily>,
    emoji_first: bool,
}

/// Common-list order segments; relative order inside a segment follows how
/// Chromium resolves uncovered glyphs on Linux. Sans: the requested stack's
/// generic tail hits fontconfig's sans preference (Noto ahead of
/// Liberation/DejaVu). Mono: a `'X', 'Courier New', monospace` stack never
/// reaches a real Courier — fontconfig metric-aliases it to Liberation Mono,
/// which is the effective monospace; glyphs it lacks (▾ ◆ ↵ ✳) go through the
/// per-character fallback, which fontconfig answers with the default family
/// (DejaVu Sans — `fc-match sans-serif:charset=<cp>`) before the leftover
/// mono faces. The six concrete lists below are spelled out literally: no
/// allocation, and unit tests assert exact browser parity.
const EMOJI_FALLBACK: &str = "Noto Color Emoji";
const SANS_FIRST: &[&str] = &[
    "Noto Sans",
    "Liberation Sans",
    "DejaVu Sans",
    "FreeSans",
    "DejaVu Sans Mono",
    "Liberation Mono",
    "Noto Sans Mono",
    "FreeMono",
    "Noto Sans Symbols",
    "Noto Sans Symbols2",
];
const SANS_FIRST_EMOJI: &[&str] = &[
    EMOJI_FALLBACK,
    "Noto Sans",
    "Liberation Sans",
    "DejaVu Sans",
    "FreeSans",
    "DejaVu Sans Mono",
    "Liberation Mono",
    "Noto Sans Mono",
    "FreeMono",
    "Noto Sans Symbols",
    "Noto Sans Symbols2",
];
const MONO_FIRST: &[&str] = &[
    "Liberation Mono",
    "DejaVu Sans",
    "DejaVu Sans Mono",
    "Noto Sans Mono",
    "FreeMono",
    "Liberation Sans",
    "Noto Sans",
    "FreeSans",
    "Noto Sans Symbols",
    "Noto Sans Symbols2",
];
const MONO_FIRST_EMOJI: &[&str] = &[
    EMOJI_FALLBACK,
    "Liberation Mono",
    "DejaVu Sans",
    "DejaVu Sans Mono",
    "Noto Sans Mono",
    "FreeMono",
    "Liberation Sans",
    "Noto Sans",
    "FreeSans",
    "Noto Sans Symbols",
    "Noto Sans Symbols2",
];
const SERIF_FIRST: &[&str] = &[
    "Noto Serif",
    "DejaVu Serif",
    "Liberation Serif",
    "Nimbus Roman",
    "FreeSerif",
    "Noto Sans",
    "Liberation Sans",
    "DejaVu Sans",
    "FreeSans",
    "DejaVu Sans Mono",
    "Liberation Mono",
    "Noto Sans Mono",
    "FreeMono",
    "Noto Sans Symbols",
    "Noto Sans Symbols2",
];
const SERIF_FIRST_EMOJI: &[&str] = &[
    EMOJI_FALLBACK,
    "Noto Serif",
    "DejaVu Serif",
    "Liberation Serif",
    "Nimbus Roman",
    "FreeSerif",
    "Noto Sans",
    "Liberation Sans",
    "DejaVu Sans",
    "FreeSans",
    "DejaVu Sans Mono",
    "Liberation Mono",
    "Noto Sans Mono",
    "FreeMono",
    "Noto Sans Symbols",
    "Noto Sans Symbols2",
];

const MONO_FORBIDDEN: &[&str] = &[
    ".LastResort",
    "PingFang SC",
    "PingFang TC",
    "PingFang HK",
    "Hiragino Sans",
    "Hiragino Sans GB",
    "Hiragino Kaku Gothic ProN",
    "Hiragino Kaku Gothic Pro",
    "Heiti SC",
    "Heiti TC",
    "Songti SC",
    "STHeiti",
    "Noto Sans SC",
    "Noto Sans TC",
    "Noto Sans JP",
    "Noto Sans KR",
    "Noto Sans CJK SC",
    "Noto Sans CJK TC",
    "Noto Sans CJK JP",
    "Noto Sans CJK KR",
    "Noto Serif SC",
    "Noto Serif TC",
    "Noto Serif JP",
    "Noto Serif KR",
    "Source Han Sans SC",
    "Source Han Sans TC",
    "Source Han Sans JP",
    "Source Han Sans KR",
    "Microsoft YaHei",
    "SimHei",
    "SimSun",
    "DengXian",
    "KaiTi",
    "FangSong",
    "Malgun Gothic",
    "AppleGothic",
    "Apple SD Gothic Neo",
    ".Apple SD Gothic NeoI",
    "Yu Gothic",
    "YuGothic",
    "Meiryo",
];

impl Fallback for ShapingFallback {
    fn common_fallback(&self) -> &'static [&'static str] {
        match (self.generic, self.emoji_first) {
            (Some(GenericFamily::Monospace), true) => MONO_FIRST_EMOJI,
            (Some(GenericFamily::Monospace), false) => MONO_FIRST,
            (Some(GenericFamily::Serif), true) => SERIF_FIRST_EMOJI,
            (Some(GenericFamily::Serif), false) => SERIF_FIRST,
            (_, true) => SANS_FIRST_EMOJI,
            (_, false) => SANS_FIRST,
        }
    }

    fn forbidden_fallback(&self) -> &'static [&'static str] {
        if self.generic == Some(GenericFamily::Monospace) {
            MONO_FORBIDDEN
        } else {
            PlatformFallback.forbidden_fallback()
        }
    }

    fn script_fallback(
        &self,
        script: unicode_script::Script,
        locale: &str,
    ) -> &'static [&'static str] {
        PlatformFallback.script_fallback(script, locale)
    }
}

/// Thread-local `FontSystem` cache.
///
/// Building a `FontSystem` deep-clones the whole `fontdb::Database` (~50µs on a
/// fontconfig-sized db). The shape helpers ran that clone on every text node,
/// every measure and every canvas `measureText` — hundreds of times per frame.
/// The db is immutable once prepared, so a cached system stays valid; the cache
/// keys on `(db address, generic, emoji_first)` and is dropped when the db
/// changes (a new composition / font set).
struct FontSystemCache {
    db_ptr: usize,
    entries: Vec<(Option<GenericFamily>, bool, FontSystem)>,
}

thread_local! {
    static FONT_SYSTEM_CACHE: RefCell<Option<FontSystemCache>> = const { RefCell::new(None) };
}

/// Run `f` with a cached `FontSystem` for `(db, generic, emoji_first)`.
fn with_shape_font_system<R>(
    db: &fontdb::Database,
    generic: Option<GenericFamily>,
    emoji_first: bool,
    f: impl FnOnce(&mut FontSystem) -> R,
) -> R {
    let ptr = db as *const fontdb::Database as usize;
    FONT_SYSTEM_CACHE.with(|cell| {
        if crate::ablate::ablated(crate::ablate::Ablation::FontSystem) {
            let mut system = FontSystem::new_with_locale_and_db_and_fallback(
                "en-US".to_string(),
                db.clone(),
                ShapingFallback {
                    generic,
                    emoji_first,
                },
            );
            return f(&mut system);
        }
        let mut slot = cell.borrow_mut();
        let cache = slot.get_or_insert_with(|| FontSystemCache {
            db_ptr: ptr,
            entries: Vec::new(),
        });
        if cache.db_ptr != ptr {
            cache.db_ptr = ptr;
            cache.entries.clear();
        }
        let idx = match cache
            .entries
            .iter()
            .position(|(g, e, _)| *g == generic && *e == emoji_first)
        {
            Some(i) => i,
            None => {
                let system = FontSystem::new_with_locale_and_db_and_fallback(
                    "en-US".to_string(),
                    db.clone(),
                    ShapingFallback {
                        generic,
                        emoji_first,
                    },
                );
                cache.entries.push((generic, emoji_first, system));
                cache.entries.len() - 1
            }
        };
        f(&mut cache.entries[idx].2)
    })
}

// ── Thread-local swash cache (rasterize_glyphs) ─────────────────────────────

thread_local! {
    static SWASH_CACHE: RefCell<Option<SwashCache>> = const { RefCell::new(None) };
}

fn with_swash_cache<R>(f: impl FnOnce(&mut SwashCache) -> R) -> R {
    SWASH_CACHE.with(|cell| {
        if crate::ablate::ablated(crate::ablate::Ablation::Swash) {
            let mut cache = SwashCache::new();
            return f(&mut cache);
        }
        let mut opt = cell.borrow_mut();
        if opt.is_none() {
            *opt = Some(SwashCache::new());
        }
        f(opt.as_mut().unwrap())
    })
}

// ── Measurement ────────────────────────────────────────────────────────────

/// 用 cosmic-text 测量文本占用的盒子尺寸。
pub fn measure_text(
    text: &str,
    style: &ComputedTextStyle,
    max_width: f32,
    allow_wrap: bool,
    font_db: &fontdb::Database,
) -> TextMeasurement {
    let layout_width = if allow_wrap && max_width.is_finite() && max_width > 0.0 {
        Some(max_width)
    } else {
        None
    };
    let transformed = apply_text_transform(text, style.text_transform);
    let cache_key = if shape_cache_active(font_db) {
        Some(shape_text_key(&transformed, style, layout_width))
    } else {
        None
    };
    if let Some(k) = cache_key {
        if let Some(hit) = shape_cache_get_text(k, font_db) {
            return hit;
        }
    }
    let attrs = text_attrs(style, font_db);
    let (measured_width, mut measured_height, line_height) = with_shape_font_system(
        &font_db,
        style.font_generic,
        text_prefers_emoji(text),
        |font_system| {
            let explicit = style.resolved_line_height_px();
            let mut buffer = Buffer::new(
                font_system,
                Metrics::new(style.text_px, explicit.unwrap_or((style.text_px * 1.2).max(1.0))),
            );
            buffer.set_size(layout_width, None);
            buffer.set_text(&transformed, &attrs, Shaping::Advanced, None);
            buffer.shape_until_scroll(font_system, false);
            let line_height =
                shaped_line_height_px(font_system, &mut buffer, explicit, style.text_px);

            let mut measured_width: f32 = 0.0;
            let mut measured_height: f32 = 0.0;
            for run in buffer.layout_runs() {
                measured_width = measured_width.max(run.line_w);
                measured_height = measured_height.max(run.line_top + run.line_height);
            }
            (measured_width, measured_height, line_height)
        },
    );
    if measured_height < line_height {
        measured_height = line_height;
    }

    let out = TextMeasurement {
        width: measured_width.max(1.0),
        height: measured_height.max(1.0),
    };
    if let Some(k) = cache_key {
        shape_cache_put_text(k, font_db, out);
    }
    out
}

/// 单行（不折行）文本的行盒度量，行内格式化（`layout::inline`）用。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineMeasure {
    /// 前进宽（含行尾空格）。
    pub width: f32,
    /// 基线距行盒顶：ascent + 半行距。与 `rasterize_glyphs` 同一 cosmic 排版，
    /// 同一字符串单独绘制时基线就落在行盒顶 + 此值。
    pub baseline: f32,
    pub line_height: f32,
}

thread_local! {
    static ML_CACHE_ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static ML_CACHE: std::cell::RefCell<HashMap<(usize, usize, usize), (usize, LineMeasure)>> =
        std::cell::RefCell::default();
}

pub(crate) struct MlCacheScope;

impl Drop for MlCacheScope {
    fn drop(&mut self) {
        ML_CACHE_ON.with(|c| c.set(false));
    }
}

pub(crate) fn ml_cache_begin() -> MlCacheScope {
    ML_CACHE.with(|c| c.borrow_mut().clear());
    ML_CACHE_ON.with(|c| c.set(true));
    MlCacheScope
}

pub(crate) fn measure_line_at(
    base: usize,
    start: usize,
    end: usize,
    text: &str,
    style: &ComputedTextStyle,
    font_db: &fontdb::Database,
) -> LineMeasure {
    if !ML_CACHE_ON.with(|c| c.get()) {
        return measure_line(text, style, font_db);
    }
    let sp = style as *const ComputedTextStyle as usize;
    if let Some((osp, lm)) = ML_CACHE.with(|c| c.borrow().get(&(base, start, end)).copied())
        && osp == sp
    {
        return lm;
    }
    let out = measure_line(text, style, font_db);
    ML_CACHE.with(|c| c.borrow_mut().insert((base, start, end), (sp, out)));
    out
}

/// 量单行文本的前进宽与行盒基线（不折行，不设宽度下限）。
pub fn measure_line(
    text: &str,
    style: &ComputedTextStyle,
    font_db: &fontdb::Database,
) -> LineMeasure {
    let transformed = apply_text_transform(text, style.text_transform);
    let cache_key = if shape_cache_active(font_db) {
        Some(shape_line_key(&transformed, style))
    } else {
        None
    };
    if let Some(k) = cache_key {
        if let Some(hit) = shape_cache_get_line(k, font_db) {
            return hit;
        }
    }
    let attrs = text_attrs(style, font_db);
    let out = with_shape_font_system(
        font_db,
        style.font_generic,
        text_prefers_emoji(text),
        |font_system| {
            let explicit = style.resolved_line_height_px();
            let mut buffer = Buffer::new(
                font_system,
                Metrics::new(style.text_px, explicit.unwrap_or((style.text_px * 1.2).max(1.0))),
            );
            buffer.set_size(None, None);
            buffer.set_text(&transformed, &attrs, Shaping::Advanced, None);
            buffer.shape_until_scroll(font_system, false);
            let line_height =
                shaped_line_height_px(font_system, &mut buffer, explicit, style.text_px);
            // 无字形的空行没有 ascent，基线退到行盒中线附近（只影响空 run）。
            let mut out = LineMeasure {
                width: 0.0,
                baseline: line_height * 0.5,
                line_height,
            };
            if let Some(run) = buffer.layout_runs().next() {
                out.width = run.line_w;
                if let Some(glyph) = run.glyphs.first() {
                    let baseline_shift = {
                        let physical = glyph.physical((0.0, 0.0), 1.0);
                        font_system
                            .get_font(
                                physical.cache_key.font_id,
                                physical.cache_key.font_weight,
                            )
                            .map(|f| baseline_rounding_px(f.as_swash(), style.text_px))
                            .unwrap_or(0.0)
                    };
                    out.baseline = run.line_y - run.line_top - baseline_shift;
                }
                out.line_height = run.line_height;
            }
            out
        },
    );
    if let Some(k) = cache_key {
        shape_cache_put_line(k, font_db, out);
    }
    out
}

// ── Glyph rasterization ────────────────────────────────────────────────────

/// os2 表的 ySubscriptYOffset / ySuperscriptYOffset（设计单位，i16 大端，
/// 偏移 16 / 24）。swash 不读这两项；缺表回退 usvg 同款通用值
/// （upem/0.2、upem/0.4，Inkscape/librsvg 同源）。
/// OS/2 `sTypoAscender`/`sTypoDescender` (font units); `None` when absent or
/// zeroed, in which case the hhea pair above is the only sane source.
fn os2_typo(font: swash::FontRef) -> Option<(i16, i16)> {
    let t = font.table(swash::tag_from_bytes(b"OS/2"))?;
    if t.len() < 72 {
        return None;
    }
    let asc = i16::from_be_bytes([t[68], t[69]]);
    let desc = i16::from_be_bytes([t[70], t[71]]);
    if asc == 0 && desc == 0 {
        return None;
    }
    Some((asc, desc))
}

fn os2_subsuper(font: swash::FontRef, upem: f32) -> (i16, i16) {
    const FALLBACK: fn(f32) -> (i16, i16) =
        |upem| ((upem / 0.2).round() as i16, (upem / 0.4).round() as i16);
    let Some(t) = font.table(swash::tag_from_bytes(b"OS/2")) else {
        return FALLBACK(upem);
    };
    if t.len() < 26 {
        return FALLBACK(upem);
    }
    (
        i16::from_be_bytes([t[16], t[17]]),
        i16::from_be_bytes([t[24], t[25]]),
    )
}

/// CSS `line-height: normal` line box, the way browsers size it: the face's
/// hhea ascent+descent+lineGap scaled to `size` and rounded to whole px.
/// Falls back to swash's own metrics (OS/2 typo preferred), then 1.2em.
fn normal_line_height_px(font: swash::FontRef, size: f32) -> f32 {
    let raw = font.metrics(&[]);
    if raw.units_per_em > 0
        && let Some(t) = font.table(swash::tag_from_bytes(b"hhea"))
        && t.len() >= 10
    {
        let asc = i16::from_be_bytes([t[4], t[5]]) as f32;
        let desc = i16::from_be_bytes([t[6], t[7]]) as f32;
        let gap = i16::from_be_bytes([t[8], t[9]]) as f32;
        return ((asc - desc + gap) / raw.units_per_em as f32 * size).round();
    }
    let m = raw.scale(size);
    (m.ascent + m.descent + m.leading).max(1.0)
}

/// Resolve the line-height for a shaped buffer. `explicit` wins; `None`
/// (CSS normal) is read off the face that actually shaped the first glyph,
/// then fed back through [`Buffer::set_metrics`] — shaping itself never
/// consumes the line-height, only the layout pass does.
fn shaped_line_height_px(
    font_system: &mut FontSystem,
    buffer: &mut Buffer,
    explicit: Option<f32>,
    size: f32,
) -> f32 {
    if let Some(v) = explicit {
        return v;
    }
    let mut lh = (size * 1.2).max(1.0);
    if let Some(run) = buffer.layout_runs().next()
        && let Some(glyph) = run.glyphs.first()
    {
        let physical = glyph.physical((0.0, 0.0), 1.0);
        if let Some(f) =
            font_system.get_font(physical.cache_key.font_id, physical.cache_key.font_weight)
        {
            lh = normal_line_height_px(f.as_swash(), size).max(1.0);
        }
    }
    buffer.set_metrics(Metrics::new(size, lh));
    lh
}

fn baseline_rounding_px(font: swash::FontRef, size: f32) -> f32 {
    let raw = font.metrics(&[]);
    let upem = raw.units_per_em as f32;
    if !(upem > 0.0) {
        return 0.0;
    }
    let k = size / upem;
    let a = raw.ascent as f32 * k;
    let d = raw.descent as f32 * k;
    let g = raw.leading as f32 * k;
    ((a - d) - (a.trunc() - d.trunc() - g.trunc())) * 0.5
}

/// Rasterize text into backend-agnostic glyph data.
/// Returns deduplicated glyphs keyed by `cache_key` and positioned per line.
pub fn rasterize_glyphs(
    text: &str,
    style: &ComputedTextStyle,
    max_width: f32,
    allow_wrap: bool,
    truncate: bool,
    font_db: &fontdb::Database,
) -> TextRasterization {
    let rendered = apply_text_transform(text, style.text_transform);
    if truncate && (!max_width.is_finite() || max_width <= 0.0) {
        return TextRasterization {
            glyphs: HashMap::default(),
            lines: Vec::new(),
            metrics: None,
            line_height: style.text_px * 1.2,
        };
    }

    let layout_width = if truncate || allow_wrap {
        if max_width.is_finite() && max_width > 0.0 {
            Some(max_width)
        } else {
            None
        }
    } else {
        None
    };

    let attrs = text_attrs(style, font_db);
    let (glyphs, lines, font_metrics, line_height) = with_shape_font_system(
        &font_db,
        style.font_generic,
        text_prefers_emoji(&rendered),
        |font_system| {
            let explicit = style.resolved_line_height_px();
            let mut buffer = Buffer::new(
                font_system,
                Metrics::new(style.text_px, explicit.unwrap_or((style.text_px * 1.2).max(1.0))),
            );
            buffer.set_size(layout_width, None);
            buffer.set_text(&rendered, &attrs, Shaping::Advanced, None);
            buffer.shape_until_scroll(font_system, false);
            let line_height =
                shaped_line_height_px(font_system, &mut buffer, explicit, style.text_px);

            let mut glyphs: HashMap<u64, GlyphData> = HashMap::default();
            let mut lines: Vec<TextLine> = Vec::new();
            let mut font_metrics: Option<FontTextMetrics> = None;

            with_swash_cache(|swash_cache| {
                for run in buffer.layout_runs() {
                    let mut positions: Vec<GlyphPosition> = Vec::new();
                    let baseline_shift = run
                        .glyphs
                        .first()
                        .and_then(|glyph| {
                            let physical = glyph.physical((0.0, 0.0), 1.0);
                            font_system
                                .get_font(
                                    physical.cache_key.font_id,
                                    physical.cache_key.font_weight,
                                )
                                .map(|f| baseline_rounding_px(f.as_swash(), style.text_px))
                        })
                        .unwrap_or(0.0);
                    let line_y = run.line_y - baseline_shift;

                    for glyph in run.glyphs {
                        let physical = glyph.physical((0.0, 0.0), 1.0);
                        if font_metrics.is_none()
                            && let Some(f) = font_system.get_font(
                                physical.cache_key.font_id,
                                physical.cache_key.font_weight,
                            )
                        {
                            let sw = f.as_swash();
                            let raw = sw.metrics(&[]);
                            let m = raw.scale(style.text_px);
                            let (sub_du, super_du) = os2_subsuper(sw, raw.units_per_em as f32);
                            let k = style.text_px / raw.units_per_em as f32;
                            let (typo_asc, typo_desc) = os2_typo(sw)
                                .map_or((m.ascent, m.descent), |(a, d)| {
                                    (a as f32 * k, -d as f32 * k)
                                });
                            font_metrics = Some(FontTextMetrics {
                                ascent: m.ascent,
                                descent: m.descent,
                                typo_ascent: typo_asc,
                                typo_descent: typo_desc,
                                x_height: m.x_height,
                                underline_offset: m.underline_offset,
                                strikeout_offset: m.strikeout_offset,
                                stroke_size: m.stroke_size,
                                subscript_offset: sub_du as f32 * k,
                                superscript_offset: super_du as f32 * k,
                            });
                        }
                        let ck = glyph_cache_key(&physical.cache_key);
                        let ok = glyph_outline_key(&physical.cache_key);

                        let x = physical.x as f32 + physical.cache_key.x_bin.as_float();
                        let y = line_y + physical.y as f32 + physical.cache_key.y_bin.as_float();

                        positions.push(GlyphPosition {
                            cache_key: ck,
                            outline_key: ok,
                            x,
                            y,
                            x_precise: glyph.x + glyph.font_size * glyph.x_offset,
                            byte_range: glyph.start..glyph.end,
                        });

                        if glyphs.contains_key(&ck) {
                            continue;
                        }

                        let swash_image = swash_cache.get_image(font_system, physical.cache_key);
                        if let Some(image) = swash_image
                            && image.content == SwashContent::Color
                        {
                            glyphs.insert(
                                ck,
                                GlyphData::ColorImage {
                                    rgba: image.data.clone(),
                                    width: image.placement.width,
                                    height: image.placement.height,
                                    placement_left: image.placement.left,
                                    placement_top: image.placement.top,
                                },
                            );
                            continue;
                        }

                        if let Some(commands) =
                            swash_cache.get_outline_commands(font_system, physical.cache_key)
                        {
                            let upem = font_system
                                .get_font(
                                    physical.cache_key.font_id,
                                    physical.cache_key.font_weight,
                                )
                                .map(|f| f.as_swash().metrics(&[]).units_per_em as f32)
                                .unwrap_or(1000.0);
                            glyphs.insert(ck, GlyphData::Outline(commands.to_vec(), upem));
                        }
                    }

                    lines.push(TextLine {
                        y: line_y,
                        width: run.line_w,
                        positions,
                        line_height: run.line_height,
                    });
                }
            });

            (glyphs, lines, font_metrics, line_height)
        },
    );

    TextRasterization {
        glyphs,
        lines,
        metrics: font_metrics,
        line_height,
    }
}

// ── Script offscreen surface (canvas drawText / getImageData capability) ───

pub mod surface;

// ── Script text measurement ────────────────────────────────────────────────

/// One element's box in the script-facing coordinate space: the union of the
/// glyph boxes whose byte ranges overlap the queried range.
///
/// SplitText needs boxes in exactly two places — line detection (one box per
/// top-level child) and CSSPlugin's transform-origin (the wrapper's size). The
/// renderer already computes glyph positions for the same text, so a box is
/// that same shaping run, aggregated per byte range. Nothing here is layout:
/// the box is glyph ink bounds, which is what `getBoundingClientRect` reports
/// for a text element in a browser too (a tight inline box).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScriptTextBox {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

/// Aggregate glyph boxes per byte range of `text`.
///
/// `origin` is where the shaped block's top-left sits on screen (the element's
/// laid-out position); `max_width`/`allow_wrap` mirror the renderer's shaping
/// inputs so line breaks land in the same places.
pub fn script_text_boxes(
    text: &str,
    style: &crate::style::ComputedTextStyle,
    origin: (f32, f32),
    max_width: f32,
    allow_wrap: bool,
    font_db: &fontdb::Database,
    ranges: &[std::ops::Range<usize>],
) -> Vec<ScriptTextBox> {
    if text.is_empty() || ranges.is_empty() {
        return vec![ScriptTextBox::default(); ranges.len()];
    }
    let raster = rasterize_glyphs(text, style, max_width, allow_wrap, false, font_db);
    let line_height = raster.line_height;
    let mut boxes = vec![ScriptTextBox::default(); ranges.len()];

    for line in &raster.lines {
        let line_x_shift = compute_line_x_shift(line.width, max_width, style.text_align);
        for pos in &line.positions {
            let Some(glyph) = raster.glyphs.get(&pos.cache_key) else {
                continue;
            };
            let abs_x = origin.0 + line_x_shift + pos.x;
            let abs_y = origin.1 + pos.y;
            let (gx, gy, gw, gh) = match glyph {
                GlyphData::Outline(commands, upem) => {
                    let unscale = *upem / style.text_px;
                    let draw_scale = style.text_px / *upem;
                    let (bx, by, bw, bh) = glyph_outline_bounds(commands, unscale);
                    (
                        abs_x + bx * draw_scale,
                        abs_y + by * draw_scale,
                        bw * draw_scale,
                        bh * draw_scale,
                    )
                }
                GlyphData::ColorImage {
                    width,
                    height,
                    placement_left,
                    placement_top,
                    ..
                } => (
                    abs_x + *placement_left as f32,
                    abs_y - *placement_top as f32,
                    *width as f32,
                    *height as f32,
                ),
            };
            for (index, range) in ranges.iter().enumerate() {
                if !ranges_overlap(pos.byte_range.clone(), range.clone()) {
                    continue;
                }
                let slot = &mut boxes[index];
                if slot.width == 0.0 && slot.height == 0.0 && slot.left == 0.0 && slot.top == 0.0 {
                    *slot = ScriptTextBox {
                        left: gx,
                        top: gy,
                        width: gw,
                        height: gh,
                    };
                } else {
                    let right = slot.left + slot.width;
                    let bottom = slot.top + slot.height;
                    let left = slot.left.min(gx);
                    let top = slot.top.min(gy);
                    slot.left = left;
                    slot.top = top;
                    slot.width = right.max(gx + gw) - left;
                    slot.height = bottom.max(gy + gh) - top;
                }
            }
        }
    }
    // A range with no ink (a space, a newline) still occupies a line box: the
    // browser reports the caret box. SplitText skips ranges whose box equals
    // `_emptyBounds`, and line detection needs the advance, so give such a
    // range the line's height at its start offset.
    for (index, slot) in boxes.iter_mut().enumerate() {
        if slot.width != 0.0 || slot.height != 0.0 {
            continue;
        }
        let start = ranges[index].start.min(text.len());
        let mut x = origin.0;
        let mut y = origin.1;
        for line in &raster.lines {
            let line_x_shift = compute_line_x_shift(line.width, max_width, style.text_align);
            let mut advance = 0.0f32;
            for pos in &line.positions {
                if pos.byte_range.start >= start {
                    break;
                }
                advance = pos.x;
            }
            if line.positions.iter().any(|p| p.byte_range.start >= start)
                || line.positions.is_empty()
            {
                x = origin.0 + line_x_shift + advance;
                y = origin.1 + line.y;
                break;
            }
        }
        *slot = ScriptTextBox {
            left: x,
            top: y,
            width: 0.0,
            height: line_height,
        };
    }
    boxes
}

/// Ink bounds of a glyph outline in em-scaled units, y flipped to screen space.
fn glyph_outline_bounds(commands: &[cosmic_text::Command], scale: f32) -> (f32, f32, f32, f32) {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut track = |x: f32, y: f32| {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    };
    for cmd in commands {
        match cmd {
            cosmic_text::Command::MoveTo(p) | cosmic_text::Command::LineTo(p) => {
                track(p.x * scale, -p.y * scale)
            }
            cosmic_text::Command::QuadTo(c, p) => {
                track(c.x * scale, -c.y * scale);
                track(p.x * scale, -p.y * scale);
            }
            cosmic_text::Command::CurveTo(c1, c2, p) => {
                track(c1.x * scale, -c1.y * scale);
                track(c2.x * scale, -c2.y * scale);
                track(p.x * scale, -p.y * scale);
            }
            cosmic_text::Command::Close => {}
        }
    }
    if min_x.is_infinite() {
        return (0.0, 0.0, 0.0, 0.0);
    }
    (min_x, min_y, max_x - min_x, max_y - min_y)
}

/// The font database a script binding should shape with.
pub fn script_font_db() -> Arc<fontdb::Database> {
    font_db_for_script()
}

/// Measure single-line text width for the script engine canvas API.
/// Uses the font database from [`scope_font_db`] when inside a render pass.
/// Returns 0.0 for empty strings.
pub fn measure_script_text_width(text: &str, font_size: f32, scale_x: f32) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let line_height = font_size * 1.2;
    let metrics = Metrics::new(font_size, line_height);
    let font_db = font_db_for_script();
    // Canvas API text carries no style object: default sans class, but still
    // keep emoji presentation parity for emoji-heavy canvas strings.
    let attrs = Attrs::new().family(cosmic_text::Family::SansSerif);
    with_shape_font_system(&font_db, None, text_prefers_emoji(text), |font_system| {
        let mut buffer = Buffer::new(font_system, metrics);
        buffer.set_size(None, None);
        buffer.set_text(text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(font_system, false);
        let mut width: f32 = 0.0;
        for run in buffer.layout_runs() {
            width = width.max(run.line_w);
        }
        (width * scale_x).max(0.0)
    })
}

// ── Helpers ────────────────────────────────────────────────────────────────

fn text_attrs<'a>(style: &'a ComputedTextStyle, db: &fontdb::Database) -> Attrs<'a> {
    // 字面族名不在字体库里时不能直接交给 cosmic——它会让未知族落到
    // 库里首个 face（可能是 CJK/符号字体，空格前进宽 ~1em，整行断开）。
    // 与浏览器一致：整条栈都缺时退到通用族。
    // 先试已解析的族名（字体清单 face），再按 CSS 族栈顺序找第一个
    // 装在字体库里的族——浏览器就是这么选的，k3 的
    // `"Inter","Helvetica Neue",Arial,sans-serif` 落到 Arial。
    let installed = |name: &str| {
        db.faces().any(|f| {
            f.families
                .iter()
                .any(|(family, _)| family.eq_ignore_ascii_case(name))
        })
    };
    let family = style
        .font_family
        .as_deref()
        .filter(|name| installed(name))
        .or_else(|| {
            style
                .font_stack
                .iter()
                .map(String::as_str)
                .find(|name| installed(name))
        })
        .map(cosmic_text::Family::Name)
        .unwrap_or(match style.font_generic {
            Some(crate::style::GenericFamily::Serif) => cosmic_text::Family::Serif,
            Some(crate::style::GenericFamily::Monospace) => cosmic_text::Family::Monospace,
            _ => cosmic_text::Family::SansSerif,
        });
    let letter_spacing_em = if style.text_px > 0.0 {
        style.letter_spacing / style.text_px
    } else {
        0.0
    };
    // 400 请求在族内有 (400,500) 中间权重 face 时按 Chrome 旧算法落它
    // （见 `chrome_query_weight`）；通用族由 fontdb 兜底，不走映射。
    let weight = match (&family, style.font_weight.0) {
        (cosmic_text::Family::Name(name), w) => chrome_query_weight(db, name, w),
        (_, w) => w,
    };
    Attrs::new()
        .family(family)
        .weight(cosmic_text::Weight(weight))
        .style(match style.font_style {
            crate::style::FontStyle::Normal => cosmic_text::Style::Normal,
            crate::style::FontStyle::Italic => cosmic_text::Style::Italic,
        })
        .letter_spacing(letter_spacing_em)
}

/// fontdb 0.24 按 CSS Fonts 4 的 `(400..450) && 族内有 500 → 500` 特判选
/// face；Chrome 实际用旧算法：400 请求落在族内第一个 >400 的 face。
/// figma 语料的 TT Norms Pro Normal `usWeightClass=450`——浏览器用它，
/// spec 算法跳 500（字宽 +1.2%，整行文字横向重影）。测量与绘制两侧都在
/// 查询前把 400 请求映射到族内 (400,500) 区间的最小权重，精确复刻。
pub(crate) fn chrome_query_weight(db: &fontdb::Database, family_name: &str, weight: u16) -> u16 {
    if weight != 400 {
        return weight;
    }
    db.faces()
        .filter(|f| {
            f.families
                .iter()
                .any(|(n, _)| n.eq_ignore_ascii_case(family_name))
        })
        .map(|f| f.weight.0)
        .filter(|w| *w > 400 && *w < 500)
        .min()
        .unwrap_or(weight)
}

/// Compute a stable u64 key from a cosmic-text CacheKey.
pub fn glyph_cache_key(cache_key: &cosmic_text::CacheKey) -> u64 {
    let mut hasher = ahash::AHasher::default();
    cache_key.hash(&mut hasher);
    hasher.finish()
}

/// Key for the outline path cache — only `(font_id, glyph_id)` matters for shape.
pub fn glyph_outline_key(cache_key: &cosmic_text::CacheKey) -> u64 {
    let mut hasher = ahash::AHasher::default();
    cache_key.font_id.hash(&mut hasher);
    cache_key.glyph_id.hash(&mut hasher);
    hasher.finish()
}

pub fn apply_text_transform(text: &str, transform: TextTransform) -> String {
    match transform {
        TextTransform::None => text.to_string(),
        TextTransform::Uppercase => text.to_uppercase(),
    }
}

pub fn compute_line_x_shift(line_w: f32, container_w: f32, align: TextAlign) -> f32 {
    // 剩余空间为负（内容溢出行盒，宽度揭示式打字机）时，CSS 的
    // center/right 都退化为 start 对齐——负位移会把字形推出溢出裁剪盒。
    let free = (container_w - line_w).max(0.0);
    match align {
        TextAlign::Left => 0.0,
        TextAlign::Center => free * 0.5,
        TextAlign::Right => free,
    }
}

/// Split text into grapheme-cluster byte ranges.
pub fn describe_grapheme_ranges(text: &str) -> Vec<Range<usize>> {
    UnicodeSegmentation::graphemes(text, true)
        .scan(0usize, |offset, grapheme| {
            let start = *offset;
            *offset += grapheme.len();
            Some(start..*offset)
        })
        .collect()
}

/// Split text into word byte ranges (graheme-based for CJK).
pub fn describe_text_unit_ranges(
    text: &str,
    granularity: crate::script::TextUnitGranularity,
) -> Vec<Range<usize>> {
    match granularity {
        crate::script::TextUnitGranularity::Grapheme => describe_grapheme_ranges(text),
        crate::script::TextUnitGranularity::Word => {
            if contains_cjk(text) {
                return describe_grapheme_ranges(text);
            }
            UnicodeSegmentation::split_word_bounds(text)
                .filter(|segment| !segment.is_empty())
                .scan(0usize, |offset, segment| {
                    let start = *offset;
                    *offset += segment.len();
                    Some(start..*offset)
                })
                .collect()
        }
    }
}

pub fn contains_cjk(text: &str) -> bool {
    text.chars().any(|ch| {
        matches!(
            ch as u32,
            0x3400..=0x4DBF
                | 0x4E00..=0x9FFF
                | 0xF900..=0xFAFF
                | 0x20000..=0x2A6DF
                | 0x2A700..=0x2B73F
                | 0x2B740..=0x2B81F
                | 0x2B820..=0x2CEAF
                | 0x3040..=0x309F
                | 0x30A0..=0x30FF
                | 0xAC00..=0xD7AF
        )
    })
}

pub fn ranges_overlap(a: Range<usize>, b: Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

// ── FontProvider trait ─────────────────────────────────────────────────────

pub trait FontProvider {
    fn font_db(&self) -> &fontdb::Database;
}

pub struct DefaultFontProvider {
    db: std::sync::Arc<fontdb::Database>,
}

impl DefaultFontProvider {
    pub fn new() -> Self {
        Self {
            db: std::sync::Arc::new(empty_font_db()),
        }
    }

    pub fn from_arc(db: std::sync::Arc<fontdb::Database>) -> Self {
        Self { db }
    }
}

impl Default for DefaultFontProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl FontProvider for DefaultFontProvider {
    fn font_db(&self) -> &fontdb::Database {
        &self.db
    }
}

// ── Tests ──────────────────────────────────────────────────────────────────
