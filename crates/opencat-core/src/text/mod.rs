
use std::{
    cell::RefCell,
    hash::{Hash, Hasher},
    ops::Range,
    sync::{Arc, Mutex, OnceLock},
};

use cosmic_text::{
    Attrs, Buffer, Command, Fallback, FontSystem, Metrics, PlatformFallback, Shaping, SwashCache,
    SwashContent, Wrap,
};
use hashbrown::HashMap;

use crate::style::{ComputedTextStyle, GenericFamily, TextAlign, TextTransform, WordBreakMode};
use unicode_segmentation::UnicodeSegmentation;


#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextMeasurement {
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Debug)]
pub enum GlyphData {
    Outline(Vec<Command>, f32),
    ColorImage {
        rgba: Vec<u8>,
        width: u32,
        height: u32,
        placement_left: i32,
        placement_top: i32,
    },
}

#[derive(Clone, Debug)]
pub struct GlyphPosition {
    pub cache_key: u64,
    pub outline_key: u64,
    pub x: f32,
    pub y: f32,
    pub x_precise: f32,
    pub byte_range: Range<usize>,
}

#[derive(Clone, Debug)]
pub struct TextLine {
    pub y: f32,
    pub width: f32,
    pub positions: Vec<GlyphPosition>,
    pub line_height: f32,
}

#[derive(Clone, Debug)]
pub struct TextRasterization {
    pub glyphs: HashMap<u64, GlyphData>,
    pub lines: Vec<TextLine>,
    pub metrics: Option<FontTextMetrics>,
    pub line_height: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct FontTextMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub typo_ascent: f32,
    pub typo_descent: f32,
    pub x_height: f32,
    pub underline_offset: f32,
    pub strikeout_offset: f32,
    pub stroke_size: f32,
    pub subscript_offset: f32,
    pub superscript_offset: f32,
}


pub fn empty_font_db() -> fontdb::Database {
    fontdb::Database::new()
}

pub fn font_db_from_bytes(faces: &[Vec<u8>], sans_serif_family: &str) -> fontdb::Database {
    let mut db = empty_font_db();
    for data in faces {
        db.load_font_data(data.clone());
    }
    db.set_sans_serif_family(sans_serif_family);
    db
}

pub fn extend_font_db(db: &fontdb::Database, extra_faces: &[Vec<u8>]) -> fontdb::Database {
    let mut next = db.clone();
    for data in extra_faces {
        next.load_font_data(data.clone());
    }
    next
}

type FallbackFaceCache = std::collections::HashMap<Vec<String>, Vec<fontdb::FaceInfo>>;

static FALLBACK_FONT_FACES: OnceLock<Mutex<FallbackFaceCache>> = OnceLock::new();

fn fallback_font_face_cache() -> &'static Mutex<FallbackFaceCache> {
    FALLBACK_FONT_FACES.get_or_init(Default::default)
}

pub(crate) fn push_font_dirs_cached(db: &mut fontdb::Database, dirs: &[&str]) {
    let key: Vec<String> = dirs.iter().map(|d| (*d).to_string()).collect();
    let cached = fallback_font_face_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
        .cloned();
    let faces = match cached {
        Some(faces) => faces,
        None => {
            let faces = load_fallback_faces(&key);
            fallback_font_face_cache()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .entry(key)
                .or_insert_with(|| faces.clone());
            faces
        }
    };
    for face in faces {
        db.push_face_info(face);
    }
}

#[derive(serde::Deserialize, serde::Serialize)]
struct DiskFace {
    p: String,
    i: u32,
    f: Vec<String>,
    n: String,
    s: u8,
    w: u16,
    t: u16,
    m: bool,
}

#[derive(serde::Deserialize, serde::Serialize)]
struct DiskCache {
    v: u8,
    d: Vec<String>,
    i: Vec<(String, u64, i64)>,
    c: Vec<DiskFace>,
}

impl DiskFace {
    fn from_face_info(face: &fontdb::FaceInfo) -> Option<Self> {
        let fontdb::Source::File(path) = &face.source else {
            return None;
        };
        Some(Self {
            p: path.to_string_lossy().into_owned(),
            i: face.index,
            f: face.families.iter().map(|(name, _)| name.clone()).collect(),
            n: face.post_script_name.clone(),
            s: match face.style {
                fontdb::Style::Normal => 0,
                fontdb::Style::Italic => 1,
                fontdb::Style::Oblique => 2,
            },
            w: face.weight.0,
            t: face.stretch.to_number(),
            m: face.monospaced,
        })
    }

    fn to_face_info(&self) -> fontdb::FaceInfo {
        fontdb::FaceInfo {
            id: fontdb::ID::dummy(),
            source: fontdb::Source::File(self.p.clone().into()),
            index: self.i,
            families: self
                .f
                .iter()
                .map(|name| (name.clone(), fontdb::Language::English_UnitedStates))
                .collect(),
            post_script_name: self.n.clone(),
            style: match self.s {
                1 => fontdb::Style::Italic,
                2 => fontdb::Style::Oblique,
                _ => fontdb::Style::Normal,
            },
            weight: fontdb::Weight(self.w),
            stretch: match self.t {
                1 => fontdb::Stretch::UltraCondensed,
                2 => fontdb::Stretch::ExtraCondensed,
                3 => fontdb::Stretch::Condensed,
                4 => fontdb::Stretch::SemiCondensed,
                5 => fontdb::Stretch::Normal,
                6 => fontdb::Stretch::SemiExpanded,
                7 => fontdb::Stretch::Expanded,
                8 => fontdb::Stretch::ExtraExpanded,
                _ => fontdb::Stretch::UltraExpanded,
            },
            monospaced: self.m,
        }
    }
}

fn dir_font_files(
    dir: &std::path::Path,
    seen: &mut std::collections::HashSet<std::path::PathBuf>,
    out: &mut Vec<(String, u64, i64)>,
) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        let (path, file_type) = if file_type.is_symlink() {
            let Ok(stat) = std::fs::metadata(&path) else {
                continue;
            };
            if stat.is_symlink() {
                continue;
            }
            let Ok(canon) = std::fs::canonicalize(&path) else {
                continue;
            };
            if seen.contains(&canon) {
                continue;
            }
            seen.insert(canon.clone());
            (canon, stat.file_type())
        } else {
            if !seen.is_empty() {
                if seen.contains(&path) {
                    continue;
                }
                seen.insert(path.clone());
            }
            (path, file_type)
        };
        if file_type.is_file() {
            if matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("ttf") | Some("ttc") | Some("TTF") | Some("TTC") | Some("otf")
                    | Some("otc") | Some("OTF") | Some("OTC")
            ) && let Ok(md) = std::fs::metadata(&path)
            {
                let mtime = md
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(-1, |d| d.as_nanos() as i64);
                out.push((path.to_string_lossy().into_owned(), md.len(), mtime));
            }
        } else if file_type.is_dir() {
            dir_font_files(&path, seen, out);
        }
    }
}

fn load_fallback_faces(dirs: &[String]) -> Vec<fontdb::FaceInfo> {
    let mut files = Vec::new();
    for dir in dirs {
        dir_font_files(
            std::path::Path::new(dir),
            &mut std::collections::HashSet::new(),
            &mut files,
        );
    }
    files.sort();
    let mut fp = String::new();
    for dir in dirs {
        fp.push_str(dir);
        fp.push('\n');
    }
    for (p, s, m) in &files {
        fp.push_str(p);
        fp.push('\t');
        fp.push_str(&s.to_string());
        fp.push('\t');
        fp.push_str(&m.to_string());
        fp.push('\n');
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    fp.hash(&mut hasher);
    let cache_path = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(".opencat")
        .join("cache")
        .join(format!("fontdirs-{:016x}.json", hasher.finish()));
    if let Ok(raw) = std::fs::read(&cache_path)
        && let Ok(cache) = serde_json::from_slice::<DiskCache>(&raw)
        && cache.v == 1
        && cache.d.as_slice() == dirs
        && cache.i == files
    {
        return cache.c.iter().map(DiskFace::to_face_info).collect();
    }
    let mut scan = fontdb::Database::new();
    for dir in dirs {
        scan.load_fonts_dir(dir);
    }
    let faces: Vec<fontdb::FaceInfo> = scan.faces().cloned().collect();
    let mut disk = Vec::with_capacity(faces.len());
    let mut cacheable = true;
    for face in &faces {
        match DiskFace::from_face_info(face) {
            Some(entry) => disk.push(entry),
            None => {
                cacheable = false;
                break;
            }
        }
    }
    if cacheable
        && let Some(parent) = cache_path.parent()
        && std::fs::create_dir_all(parent).is_ok()
    {
        let cache = DiskCache {
            v: 1,
            d: dirs.to_vec(),
            i: files,
            c: disk,
        };
        if let Ok(json) = serde_json::to_vec(&cache) {
            let tmp = cache_path.with_extension(format!("json.{}.tmp", std::process::id()));
            if std::fs::write(&tmp, json).is_ok()
                && std::fs::rename(&tmp, &cache_path).is_err()
            {
                let _ = std::fs::remove_file(&tmp);
            }
        }
    }
    faces
}

pub fn extend_font_db_with_dirs(db: &fontdb::Database, dirs: &[&str]) -> fontdb::Database {
    let mut next = db.clone();
    push_font_dirs_cached(&mut next, dirs);
    next
}


thread_local! {
    static SCOPED_FONT_DB: RefCell<Option<Arc<fontdb::Database>>> = const { RefCell::new(None) };
}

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
    static SCRIPT_FALLBACK_DB: RefCell<Option<Arc<fontdb::Database>>> =
        const { RefCell::new(None) };
}

pub fn set_script_fallback_db(db: Arc<fontdb::Database>) {
    SCRIPT_FALLBACK_DB.with(|cell| *cell.borrow_mut() = Some(db));
}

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
    style.font_kerning.hash(&mut h);
    style.font_variant_ligatures_none.hash(&mut h);
    style.font_features.hash(&mut h);
    style.line_height.map(f32::to_bits).hash(&mut h);
    style.line_height_px.map(f32::to_bits).hash(&mut h);
    h.finish()
}

fn resolve_text_wrap(style: &ComputedTextStyle) -> Wrap {
    match style.word_break {
        WordBreakMode::BreakAll => Wrap::Glyph,
        WordBreakMode::BreakWord => Wrap::WordOrGlyph,
        WordBreakMode::Normal | WordBreakMode::KeepAll => {
            if style.overflow_wrap_break {
                Wrap::WordOrGlyph
            } else {
                Wrap::Word
            }
        }
    }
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
    style.font_kerning.hash(&mut h);
    style.font_variant_ligatures_none.hash(&mut h);
    style.font_features.hash(&mut h);
    style.line_height.map(f32::to_bits).hash(&mut h);
    style.line_height_px.map(f32::to_bits).hash(&mut h);
    match layout_width {
        Some(w) => {
            w.to_bits().hash(&mut h);
            1u8.hash(&mut h);
            match resolve_text_wrap(style) {
                Wrap::None => 0u8,
                Wrap::Glyph => 1u8,
                Wrap::Word => 2u8,
                Wrap::WordOrGlyph => 3u8,
            }
            .hash(&mut h);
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
        if let Some(c) = cell.borrow_mut().as_mut()
            && db_addr(&c.db) == addr
            && c.line.len() < SHAPE_CACHE_CAP
        {
            c.line.insert(key, val);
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
        if let Some(c) = cell.borrow_mut().as_mut()
            && db_addr(&c.db) == addr
            && c.text.len() < SHAPE_CACHE_CAP
        {
            c.text.insert(key, val);
        }
    });
}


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

fn text_prefers_emoji(text: &str) -> bool {
    text.chars()
        .any(|ch| is_emoji_presentation(ch) || ch == VARIATION_SELECTOR_16)
}

const SYMBOL_FALLBACK_RANGES: &[(u32, u32)] = &[(0x2300, 0x23FF), (0x2700, 0x27BF)];

fn is_symbol_fallback_char(cp: char) -> bool {
    let c = cp as u32;
    SYMBOL_FALLBACK_RANGES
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

fn text_needs_symbol_fallback(text: &str) -> bool {
    !text_prefers_emoji(text) && text.chars().any(is_symbol_fallback_char)
}

struct ShapingFallback {
    generic: Option<GenericFamily>,
    emoji_first: bool,
    symbol_fallback: bool,
}

const EMOJI_FALLBACK: &str = "Noto Color Emoji";
const SYMBOL_FALLBACK: &str = "Segoe UI Symbol";
const SANS_FIRST: &[&str] = &[
    "Arial",
    "Helvetica",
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
const SANS_FIRST_SYMBOL: &[&str] = &[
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
    SYMBOL_FALLBACK,
];
const SANS_FIRST_EMOJI: &[&str] = &[
    "Apple Color Emoji",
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
    "Apple Color Emoji",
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
    "Apple Color Emoji",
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
        match (self.generic, self.emoji_first, self.symbol_fallback) {
            (Some(GenericFamily::Monospace), true, _) => MONO_FIRST_EMOJI,
            (Some(GenericFamily::Monospace), false, _) => MONO_FIRST,
            (Some(GenericFamily::Serif), true, _) => SERIF_FIRST_EMOJI,
            (Some(GenericFamily::Serif), false, _) => SERIF_FIRST,
            (_, true, _) => SANS_FIRST_EMOJI,
            (_, false, true) => SANS_FIRST_SYMBOL,
            (_, false, false) => SANS_FIRST,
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

fn shape_font_db(db: &fontdb::Database, emoji_first: bool) -> fontdb::Database {
    let mut next = db.clone();
    if emoji_first {
        return next;
    }
    let ids: Vec<fontdb::ID> = next
        .faces()
        .filter(|face| {
            face.post_script_name.contains("Emoji")
                || face
                    .families
                    .iter()
                    .any(|(name, _)| name.contains("Emoji"))
        })
        .map(|face| face.id)
        .collect();
    for id in ids {
        next.remove_face(id);
    }
    next
}

struct FontSystemCache {
    db_ptr: usize,
    entries: Vec<(Option<GenericFamily>, bool, bool, FontSystem)>,
}

thread_local! {
    static FONT_SYSTEM_CACHE: RefCell<Option<FontSystemCache>> = const { RefCell::new(None) };
}

fn with_shape_font_system<R>(
    db: &fontdb::Database,
    generic: Option<GenericFamily>,
    emoji_first: bool,
    symbol_fallback: bool,
    f: impl FnOnce(&mut FontSystem) -> R,
) -> R {
    let ptr = db as *const fontdb::Database as usize;
    FONT_SYSTEM_CACHE.with(|cell| {
        if crate::ablate::ablated(crate::ablate::Ablation::FontSystem) {
            let mut system = FontSystem::new_with_locale_and_db_and_fallback(
                "en-US".to_string(),
                shape_font_db(db, emoji_first),
                ShapingFallback {
                    generic,
                    emoji_first,
                    symbol_fallback,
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
            .position(|(g, e, s, _)| *g == generic && *e == emoji_first && *s == symbol_fallback)
        {
            Some(i) => i,
            None => {
                let system = FontSystem::new_with_locale_and_db_and_fallback(
                    "en-US".to_string(),
                    shape_font_db(db, emoji_first),
                    ShapingFallback {
                        generic,
                        emoji_first,
                        symbol_fallback,
                    },
                );
                cache.entries.push((generic, emoji_first, symbol_fallback, system));
                cache.entries.len() - 1
            }
        };
        f(&mut cache.entries[idx].3)
    })
}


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
    if let Some(k) = cache_key
        && let Some(hit) = shape_cache_get_text(k, font_db)
    {
        return hit;
    }
    let attrs = text_attrs(style, font_db);
    let (measured_width, mut measured_height, line_height) = with_shape_font_system(
        font_db,
        style.font_generic,
        text_prefers_emoji(text),
        text_needs_symbol_fallback(text),
        |font_system| {
            let explicit = style.resolved_line_height_px().map(quantize_line_height);
            let mut buffer = Buffer::new(
                font_system,
                Metrics::new(style.text_px, explicit.unwrap_or((style.text_px * 1.2).max(1.0))),
            );
            buffer.set_wrap(resolve_text_wrap(style));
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

pub fn font_unit_advances(style: &ComputedTextStyle, font_db: &fontdb::Database) -> Option<(f32, f32)> {
    let mut style = style.clone();
    style.letter_spacing = 0.0;
    let attrs = text_attrs(&style, font_db);
    with_shape_font_system(
        font_db,
        style.font_generic,
        false,
        false,
        |font_system| {
            let mut buffer = Buffer::new(
                font_system,
                Metrics::new(style.text_px, (style.text_px * 1.2).max(1.0)),
            );
            buffer.set_size(None, None);
            buffer.set_text("0", &attrs, Shaping::Advanced, None);
            buffer.shape_until_scroll(font_system, false);
            let mut ch_advance = 0.0f32;
            let mut x_height = 0.0f32;
            for run in buffer.layout_runs() {
                ch_advance = ch_advance.max(run.line_w);
                if x_height <= 0.0
                    && let Some(glyph) = run.glyphs.first()
                {
                    let physical = glyph.physical((0.0, 0.0), 1.0);
                    if let Some(font) = font_system.get_font(
                        physical.cache_key.font_id,
                        physical.cache_key.font_weight,
                    ) {
                        x_height = font.as_swash().metrics(&[]).scale(style.text_px).x_height;
                    }
                }
            }
            (ch_advance > 0.0).then_some((ch_advance, x_height))
        },
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineMeasure {
    pub width: f32,
    pub baseline: f32,
    pub line_height: f32,
}

type MlCacheMap = HashMap<(usize, usize, usize), (usize, LineMeasure)>;

thread_local! {
    static ML_CACHE_ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static ML_CACHE: std::cell::RefCell<MlCacheMap> = std::cell::RefCell::default();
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
    if let Some(k) = cache_key
        && let Some(hit) = shape_cache_get_line(k, font_db)
    {
        return hit;
    }
    let attrs = text_attrs(style, font_db);
    let out = with_shape_font_system(
        font_db,
        style.font_generic,
        text_prefers_emoji(text),
        text_needs_symbol_fallback(text),
        |font_system| {
            let explicit = style.resolved_line_height_px().map(quantize_line_height);
            let mut buffer = Buffer::new(
                font_system,
                Metrics::new(style.text_px, explicit.unwrap_or((style.text_px * 1.2).max(1.0))),
            );
            buffer.set_size(None, None);
            buffer.set_text(&transformed, &attrs, Shaping::Advanced, None);
            buffer.shape_until_scroll(font_system, false);
            let line_height =
                shaped_line_height_px(font_system, &mut buffer, explicit, style.text_px);
            let mut out = LineMeasure {
                width: 0.0,
                baseline: line_height * 0.5,
                line_height,
            };
            if let Some(run) = buffer.layout_runs().next() {
                out.width = run.line_w;
                if let Some(glyph) = run.glyphs.first() {
                    let physical = glyph.physical((0.0, 0.0), 1.0);
                    if let Some(f) = font_system.get_font(
                        physical.cache_key.font_id,
                        physical.cache_key.font_weight,
                    ) {
                        out.baseline = run.line_top
                            + baseline_offset(f.as_swash(), style.text_px, run.line_height);
                    }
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

fn vertical_metrics(font: swash::FontRef) -> Option<(f32, f32, f32)> {
    if let Some(t) = font.table(swash::tag_from_bytes(b"OS/2"))
        && t.len() >= 78
    {
        let fs = u16::from_be_bytes([t[62], t[63]]);
        if fs & 0x80 != 0 {
            let asc = i16::from_be_bytes([t[68], t[69]]) as f32;
            let desc = -i16::from_be_bytes([t[70], t[71]]) as f32;
            let gap = i16::from_be_bytes([t[72], t[73]]) as f32;
            if asc + desc > 0.0 {
                return Some((asc, desc, gap));
            }
        }
    }
    if let Some(h) = font.table(swash::tag_from_bytes(b"hhea"))
        && h.len() >= 10
    {
        let asc = i16::from_be_bytes([h[4], h[5]]) as f32;
        let desc = -i16::from_be_bytes([h[6], h[7]]) as f32;
        let gap = i16::from_be_bytes([h[8], h[9]]) as f32;
        if asc + desc > 0.0 {
            return Some((asc, desc, gap));
        }
    }
    if let Some(t) = font.table(swash::tag_from_bytes(b"OS/2"))
        && t.len() >= 78
    {
        let asc = u16::from_be_bytes([t[74], t[75]]) as f32;
        let desc = u16::from_be_bytes([t[76], t[77]]) as f32;
        if asc + desc > 0.0 {
            let gap = font
                .table(swash::tag_from_bytes(b"hhea"))
                .filter(|h| h.len() >= 10)
                .map_or(0.0, |h| i16::from_be_bytes([h[8], h[9]]) as f32);
            return Some((asc, desc, gap));
        }
    }
    None
}

fn normal_line_height_px(font: swash::FontRef, size: f32) -> f32 {
    let raw = font.metrics(&[]);
    if raw.units_per_em > 0
        && let Some((asc, desc, gap)) = vertical_metrics(font)
    {
        return ((asc + desc + gap) / raw.units_per_em as f32 * size)
            .round()
            .max(1.0);
    }
    let m = raw.scale(size);
    (m.ascent + m.descent + m.leading).max(1.0)
}

fn baseline_offset(font: swash::FontRef, size: f32, line_height: f32) -> f32 {
    let raw = font.metrics(&[]);
    let upem = raw.units_per_em as f32;
    if upem <= 0.0 || upem.is_nan() {
        return line_height * 0.5;
    }
    let k = size / upem;
    if let Some((asc, desc, _)) = vertical_metrics(font) {
        return (line_height + asc * k - desc * k) * 0.5;
    }
    let m = raw.scale(size);
    (line_height + m.ascent - m.descent) * 0.5
}

fn quantize_line_height(v: f32) -> f32 {
    ((v * 64.0).round() / 64.0).max(1.0)
}

fn shaped_line_height_px(
    font_system: &mut FontSystem,
    buffer: &mut Buffer,
    explicit: Option<f32>,
    size: f32,
) -> f32 {
    if let Some(v) = explicit {
        let q = quantize_line_height(v);
        buffer.set_metrics(Metrics::new(size, q));
        return q;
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
        font_db,
        style.font_generic,
        text_prefers_emoji(&rendered),
        text_needs_symbol_fallback(&rendered),
        |font_system| {
            let explicit = style.resolved_line_height_px().map(quantize_line_height);
            let mut buffer = Buffer::new(
                font_system,
                Metrics::new(style.text_px, explicit.unwrap_or((style.text_px * 1.2).max(1.0))),
            );
            buffer.set_wrap(resolve_text_wrap(style));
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
                    let line_y = run
                        .glyphs
                        .first()
                        .and_then(|glyph| {
                            let physical = glyph.physical((0.0, 0.0), 1.0);
                            font_system
                                .get_font(
                                    physical.cache_key.font_id,
                                    physical.cache_key.font_weight,
                                )
                                .map(|f| {
                                    run.line_top
                                        + baseline_offset(
                                            f.as_swash(),
                                            style.text_px,
                                            run.line_height,
                                        )
                                })
                        })
                        .unwrap_or(run.line_y);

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


pub mod surface;


#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScriptTextBox {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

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

pub fn script_font_db() -> Arc<fontdb::Database> {
    font_db_for_script()
}

pub fn measure_script_text_width(text: &str, font_size: f32, scale_x: f32) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let line_height = font_size * 1.2;
    let metrics = Metrics::new(font_size, line_height);
    let font_db = font_db_for_script();
    let attrs = Attrs::new().family(cosmic_text::Family::SansSerif);
    with_shape_font_system(
        &font_db,
        None,
        text_prefers_emoji(text),
        text_needs_symbol_fallback(text),
        |font_system| {
            let mut buffer = Buffer::new(font_system, metrics);
            buffer.set_size(None, None);
            buffer.set_text(text, &attrs, Shaping::Advanced, None);
            buffer.shape_until_scroll(font_system, false);
            let mut width: f32 = 0.0;
            for run in buffer.layout_runs() {
                width = width.max(run.line_w);
            }
            (width * scale_x).max(0.0)
        },
    )
}


fn text_attrs<'a>(style: &'a ComputedTextStyle, db: &fontdb::Database) -> Attrs<'a> {
    let has_disk_face = |name: &str| {
        db.faces().any(|f| {
            matches!(f.source, fontdb::Source::File(_))
                && f.families
                    .iter()
                    .any(|(family, _)| family.eq_ignore_ascii_case(name))
        })
    };
    let system_ui_families: [&str; 5] = [
        ".SF NS",
        "SF Pro Text",
        "SF Pro",
        "System Font",
        ".AppleSystemUIFont",
    ];
    let installed = |name: &str| {
        if name.eq_ignore_ascii_case("-apple-system")
            || name.eq_ignore_ascii_case("blinkmacsystemfont")
        {
            return system_ui_families.iter().copied().any(|f| has_disk_face(f));
        }
        db.faces().any(|f| {
            f.families
                .iter()
                .any(|(family, _)| family.eq_ignore_ascii_case(name))
        })
    };
    let resolved = style
        .font_family
        .as_deref()
        .filter(|name| installed(name))
        .or_else(|| {
            style
                .font_stack
                .iter()
                .map(String::as_str)
                .find(|name| installed(name))
        });
    let family = match resolved {
        Some(name)
            if name.eq_ignore_ascii_case("-apple-system")
                || name.eq_ignore_ascii_case("blinkmacsystemfont") =>
        {
            system_ui_families
                .iter()
                .copied()
                .find(|f| has_disk_face(f))
                .map(cosmic_text::Family::Name)
                .unwrap_or(cosmic_text::Family::SansSerif)
        }
        Some(name) => cosmic_text::Family::Name(name),
        None => match style.font_generic {
            Some(crate::style::GenericFamily::Serif) => cosmic_text::Family::Serif,
            Some(crate::style::GenericFamily::Monospace) => cosmic_text::Family::Monospace,
            _ => cosmic_text::Family::SansSerif,
        },
    };
    let letter_spacing_em = if style.text_px > 0.0 {
        style.letter_spacing / style.text_px
    } else {
        0.0
    };
    let concrete = db.family_name(&family).to_string();
    let weight = family_face_weight(
        db,
        &concrete,
        chrome_query_weight(db, &concrete, style.font_weight.0),
    );
    let mut font_features = cosmic_text::FontFeatures::new();
    if !style.font_kerning {
        font_features.disable(cosmic_text::FeatureTag::KERNING);
    }
    if style.font_variant_ligatures_none {
        font_features.disable(cosmic_text::FeatureTag::STANDARD_LIGATURES);
        font_features.disable(cosmic_text::FeatureTag::CONTEXTUAL_LIGATURES);
        font_features.disable(cosmic_text::FeatureTag::DISCRETIONARY_LIGATURES);
        font_features.disable(cosmic_text::FeatureTag::CONTEXTUAL_ALTERNATES);
    }
    for f in &style.font_features {
        font_features.set(cosmic_text::FeatureTag::new(&f.to_bytes()), f.value);
    }
    Attrs::new()
        .family(family)
        .weight(cosmic_text::Weight(weight))
        .style(match style.font_style {
            crate::style::FontStyle::Normal => cosmic_text::Style::Normal,
            crate::style::FontStyle::Italic => cosmic_text::Style::Italic,
        })
        .letter_spacing(letter_spacing_em)
        .font_features(font_features)
}

#[derive(Clone)]
struct FamilyFaceInfo {
    weights: Vec<u16>,
    has_fvar: bool,
}

thread_local! {
    static FAMILY_FACE_CACHE: RefCell<Option<(usize, HashMap<String, FamilyFaceInfo>)>> =
        const { RefCell::new(None) };
}

fn family_face_info(db: &fontdb::Database, family_name: &str) -> FamilyFaceInfo {
    let addr = db_addr(db);
    let key = family_name.to_lowercase();
    let cached = FAMILY_FACE_CACHE.with(|cell| {
        let slot = cell.borrow();
        match slot.as_ref() {
            Some((a, map)) if *a == addr => map.get(&key).cloned(),
            _ => None,
        }
    });
    if let Some(info) = cached {
        return info;
    }
    let ids: Vec<fontdb::ID> = db
        .faces()
        .filter(|f| {
            f.families
                .iter()
                .any(|(n, _)| n.eq_ignore_ascii_case(family_name))
        })
        .map(|f| f.id)
        .collect();
    let weights: Vec<u16> = ids
        .iter()
        .filter_map(|id| db.face(*id))
        .map(|f| f.weight.0)
        .collect();
    let has_fvar = ids.iter().any(|id| face_has_fvar(db, *id));
    let info = FamilyFaceInfo { weights, has_fvar };
    FAMILY_FACE_CACHE.with(|cell| {
        let mut slot = cell.borrow_mut();
        let stale = match slot.as_ref() {
            Some((a, _)) => *a != addr,
            None => true,
        };
        if stale {
            *slot = Some((addr, HashMap::default()));
        }
        if let Some((_, map)) = slot.as_mut() {
            map.insert(key, info.clone());
        }
    });
    info
}

pub(crate) fn chrome_query_weight(db: &fontdb::Database, family_name: &str, weight: u16) -> u16 {
    if weight != 400 {
        return weight;
    }
    let family = &family_face_info(db, family_name).weights;
    if let Some(w) = family.iter().copied().filter(|w| (400..500).contains(w)).min() {
        return w;
    }
    if !family.contains(&400) && family.contains(&500) {
        return 500;
    }
    weight
}

fn family_face_weight(db: &fontdb::Database, family_name: &str, requested: u16) -> u16 {
    let info = family_face_info(db, family_name);
    if info.weights.contains(&requested) || info.has_fvar {
        return requested;
    }
    css_nearest_face_weight(&info.weights, requested)
}

fn css_nearest_face_weight(weights: &[u16], requested: u16) -> u16 {
    if (400..450).contains(&requested) && weights.contains(&500) {
        return 500;
    }
    if (450..=500).contains(&requested) && weights.contains(&400) {
        return 400;
    }
    if requested <= 500 {
        weights
            .iter()
            .filter(|w| **w <= requested)
            .min_by_key(|w| requested - **w)
            .or_else(|| weights.iter().min_by_key(|w| w.saturating_sub(requested)))
            .copied()
            .unwrap_or(requested)
    } else {
        css_face_weight_match(weights, requested)
    }
}

fn face_has_fvar(db: &fontdb::Database, id: fontdb::ID) -> bool {
    let mut has = false;
    db.with_face_data(id, |data, index| {
        has = sfnt_has_tag(data, index, b"fvar");
    });
    has
}

fn sfnt_has_tag(data: &[u8], index: u32, tag: &[u8; 4]) -> bool {
    let base = if data.starts_with(b"ttcf") && data.len() >= 12 {
        let count = u32::from_be_bytes([data[8], data[9], data[10], data[11]]) as usize;
        let slot = 12 + 4 * index as usize;
        if count > index as usize && slot + 4 <= data.len() {
            u32::from_be_bytes([
                data[slot],
                data[slot + 1],
                data[slot + 2],
                data[slot + 3],
            ]) as usize
        } else {
            0
        }
    } else {
        0
    };
    let sfnt = data.get(base..).unwrap_or(&[]);
    if sfnt.len() < 12 {
        return false;
    }
    let tables = u16::from_be_bytes([sfnt[4], sfnt[5]]) as usize;
    (0..tables).any(|i| {
        let p = 12 + i * 16;
        sfnt.len() >= p + 4 && &sfnt[p..p + 4] == tag
    })
}

fn css_face_weight_match(weights: &[u16], requested: u16) -> u16 {
    if let Some(w) = weights.iter().copied().filter(|w| *w >= requested).min() {
        return w;
    }
    weights
        .iter()
        .copied()
        .filter(|w| *w < requested)
        .max()
        .unwrap_or(requested)
}


pub fn glyph_cache_key(cache_key: &cosmic_text::CacheKey) -> u64 {
    let mut hasher = ahash::AHasher::default();
    cache_key.hash(&mut hasher);
    hasher.finish()
}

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
        TextTransform::Lowercase => text.to_lowercase(),
        TextTransform::Capitalize => {
            let mut out = String::with_capacity(text.len());
            let mut word_start = true;
            for ch in text.chars() {
                if ch.is_whitespace() {
                    word_start = true;
                    out.push(ch);
                } else if word_start {
                    word_start = false;
                    out.extend(ch.to_uppercase());
                } else {
                    out.push(ch);
                }
            }
            out
        }
    }
}

pub fn compute_line_x_shift(line_w: f32, container_w: f32, align: TextAlign) -> f32 {
    let free = (container_w - line_w).max(0.0);
    match align {
        TextAlign::Left => 0.0,
        TextAlign::Center => free * 0.5,
        TextAlign::Right => free,
    }
}

pub fn describe_grapheme_ranges(text: &str) -> Vec<Range<usize>> {
    UnicodeSegmentation::graphemes(text, true)
        .scan(0usize, |offset, grapheme| {
            let start = *offset;
            *offset += grapheme.len();
            Some(start..*offset)
        })
        .collect()
}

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

