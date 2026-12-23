
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use tiny_skia_path::{PathSegment, Transform};
use usvg::ImageKind;

use crate::canvas::Rect;

use crate::canvas::paint::{
    BlendMode, FillSpec, FilterChainSpec, FilterInput, FilterPrimKind, FilterPrimSpec,
    ImageFilterSpec, LightSpec, PaintSpec, PaintStyle, PathEffectSpec, ShaderSpec, StrokeCap,
    StrokeJoin, StrokeSpec, TileMode, TransferFn,
};
use crate::ir::draw_op::{DrawOp, Rect4};
use crate::ir::draw_types::{EncodedPath, FillType, ImageRef, PathOp};
use crate::render::builder::DrawOpBuilder;

mod svg_text;


type InlineTreeMap = HashMap<(u64, usize), Arc<usvg::Tree>>;
type UsvgDbMap = HashMap<usize, (Arc<fontdb::Database>, Arc<usvg::fontdb::Database>)>;

static INLINE_TREE_CACHE: OnceLock<Mutex<InlineTreeMap>> = OnceLock::new();

static USVG_DB_CACHE: OnceLock<Mutex<UsvgDbMap>> = OnceLock::new();

static SYSTEM_FONT_DB: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();

fn system_font_db() -> Arc<usvg::fontdb::Database> {
    std::sync::Arc::clone(SYSTEM_FONT_DB.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        Arc::new(db)
    }))
}

fn usvg_db_of(doc: &Arc<fontdb::Database>) -> Arc<usvg::fontdb::Database> {
    let id = Arc::as_ptr(doc) as usize;
    if let Some((_, db)) = USVG_DB_CACHE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .ok()
        .and_then(|c| c.get(&id).cloned())
    {
        return db;
    }
    let mut db = usvg::fontdb::Database::new();
    let mut seen_files = std::collections::HashSet::new();
    let mut seen_bins = std::collections::HashSet::new();
    for face in doc.faces() {
        match &face.source {
            fontdb::Source::File(path) => {
                if seen_files.insert(path.clone()) {
                    db.load_font_file(path).ok();
                }
            }
            fontdb::Source::Binary(bytes) => {
                if seen_bins.insert(std::ptr::from_ref(bytes.as_ref())) {
                    db.load_font_data(bytes.as_ref().as_ref().to_vec());
                }
            }
            fontdb::Source::SharedFile(_, bytes) => {
                if seen_bins.insert(std::ptr::from_ref(bytes.as_ref())) {
                    db.load_font_data(bytes.as_ref().as_ref().to_vec());
                }
            }
        }
    }
    for family in [
        fontdb::Family::Serif,
        fontdb::Family::SansSerif,
        fontdb::Family::Monospace,
        fontdb::Family::Cursive,
        fontdb::Family::Fantasy,
    ] {
        let name = doc.family_name(&family).to_string();
        match family {
            fontdb::Family::Serif => db.set_serif_family(name),
            fontdb::Family::SansSerif => db.set_sans_serif_family(name),
            fontdb::Family::Monospace => db.set_monospace_family(name),
            fontdb::Family::Cursive => db.set_cursive_family(name),
            fontdb::Family::Fantasy => db.set_fantasy_family(name),
            _ => {}
        }
    }
    let db = Arc::new(db);
    if let Ok(mut c) = USVG_DB_CACHE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
    {
        c.insert(id, (doc.clone(), db.clone()));
    }
    db
}

fn parse_tree(text: &str, hrefs: &HashMap<String, Arc<[u8]>>) -> Option<usvg::Tree> {
    let mut opt = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
            resolve_string: Box::new(move |href, opts| {
                let bytes = hrefs.get(href)?;
                image_kind_of(href, bytes, opts)
            }),
        },
        ..Default::default()
    };
    let scoped = crate::text::script_font_db();
    if text.contains("<text") || text.contains(":text") {
        opt.fontdb = if scoped.is_empty() {
            system_font_db()
        } else {
            usvg_db_of(&scoped)
        };
    }
    opt.font_resolver = usvg::FontResolver {
        select_font: Box::new(|font, db| {
            let default = usvg::FontResolver::default_font_selector();
            default(font, db).or_else(|| {
                let generics: Vec<usvg::fontdb::Family> = font
                    .families()
                    .iter()
                    .filter_map(|f| match f {
                        usvg::FontFamily::Serif => Some(usvg::fontdb::Family::Serif),
                        usvg::FontFamily::SansSerif => Some(usvg::fontdb::Family::SansSerif),
                        usvg::FontFamily::Monospace => Some(usvg::fontdb::Family::Monospace),
                        _ => None,
                    })
                    .collect();
                for family in &generics {
                    let id = db.query(&usvg::fontdb::Query {
                        families: std::slice::from_ref(family),
                        ..Default::default()
                    });
                    if id.is_some() {
                        return id;
                    }
                }
                db.query(&usvg::fontdb::Query {
                    families: &[usvg::fontdb::Family::SansSerif],
                    ..Default::default()
                })
                .or_else(|| db.faces().next().map(|f| f.id))
            })
        }),
        select_fallback: usvg::FontResolver::default_fallback_selector(),
    };
    if let Ok(tree) = usvg::Tree::from_str(text, &opt) {
        return Some(tree);
    }
    usvg::Tree::from_str(&patch_zero_size_root(text), &opt).ok()
}

fn image_kind_of(href: &str, bytes: &[u8], opt: &usvg::Options) -> Option<ImageKind> {
    let bitmap = |kind: fn(Arc<Vec<u8>>) -> ImageKind| Some(kind(Arc::new(bytes.to_vec())));
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        return bitmap(ImageKind::PNG);
    }
    if bytes.starts_with(&[0xFF, 0xD8]) {
        return bitmap(ImageKind::JPEG);
    }
    if bytes.starts_with(b"GIF8") {
        return bitmap(ImageKind::GIF);
    }
    if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return bitmap(ImageKind::WEBP);
    }
    if std::str::from_utf8(bytes).is_ok_and(|text| text.trim_start().starts_with('<')) {
        return usvg::Tree::from_data_nested(bytes, opt)
            .ok()
            .map(ImageKind::SVG);
    }
    log::warn!("svg: `{href}` is not a PNG, JPEG, GIF, WebP or SVG image");
    None
}

fn patch_zero_size_root(text: &str) -> String {
    let Some(lt) = text.find("<svg") else {
        return text.to_string();
    };
    let name_end = lt + 4;
    if !text[name_end..]
        .chars()
        .next()
        .is_some_and(|c| c.is_whitespace() || c == '/' || c == '>')
    {
        return text.to_string();
    }
    let Some(rel) = text[name_end..].find('>') else {
        return text.to_string();
    };
    let head_end = name_end + rel;
    let root_attrs = &text[name_end..head_end];
    let has_zero = ["width", "height"].iter().any(|k| {
        root_attrs.contains(&format!("{k}=\"0\"")) || root_attrs.contains(&format!("{k}='0'"))
    });
    if !has_zero {
        return text.to_string();
    }
    let patched = root_attrs
        .replace("width=\"0\"", "width=\"1\"")
        .replace("width='0'", "width='1'")
        .replace("height=\"0\"", "height=\"1\"")
        .replace("height='0'", "height='1'");
    format!("{}{}{}", &text[..name_end], patched, &text[head_end..])
}

pub(crate) fn parse_document(
    markup: &str,
    hrefs: &HashMap<String, Arc<[u8]>>,
) -> Option<usvg::Tree> {
    parse_tree(markup, hrefs)
}

pub fn load_tree_markup(markup: &str) -> Option<Arc<usvg::Tree>> {
    use std::hash::{Hash, Hasher};
    let db = crate::text::script_font_db();
    let db_id = Arc::as_ptr(&db) as usize;
    let key = {
        let mut h = std::hash::DefaultHasher::new();
        markup.hash(&mut h);
        (h.finish(), db_id)
    };
    let cache = INLINE_TREE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(tree) = cache.lock().ok()?.get(&key) {
        return Some(tree.clone());
    }
    let normalized = normalize_style_transforms(markup);
    let tree = Arc::new(parse_tree(&normalized, &HashMap::new())?);
    cache.lock().ok()?.insert(key, tree.clone());
    Some(tree)
}

fn normalize_style_transforms(markup: &str) -> String {
    if !markup.contains("transform:") {
        return markup.to_string();
    }
    let mut out = String::with_capacity(markup.len());
    let mut rest = markup;
    while let Some(i) = rest.find("style=\"") {
        let (head, tail) = rest.split_at(i + "style=\"".len());
        out.push_str(head);
        let Some(end) = tail.find('"') else {
            out.push_str(tail);
            return out;
        };
        let (value, after) = tail.split_at(end);
        out.push_str(&rewrite_transform_decls(value));
        rest = after;
    }
    out.push_str(rest);
    out
}

fn rewrite_transform_decls(value: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut changed = false;
    for decl in value.split(';') {
        let Some((name, decl_value)) = decl.split_once(':') else {
            if !decl.trim().is_empty() {
                parts.push(decl.trim().to_string());
            }
            continue;
        };
        if !name.trim().eq_ignore_ascii_case("transform") {
            parts.push(format!("{}: {}", name.trim(), decl_value.trim()));
            continue;
        }
        let parsed = crate::css::parse_css_transform(decl_value.trim());
        match transforms_to_svg(&parsed) {
            Some(svg) => {
                parts.push(format!("transform: {svg}"));
                changed = true;
            }
            None => parts.push(format!("transform: {}", decl_value.trim())),
        }
    }
    if changed {
        parts.join("; ")
    } else {
        value.to_string()
    }
}

fn transforms_to_svg(transforms: &[crate::style::Transform]) -> Option<String> {
    use crate::style::Transform as T;
    let mut parts: Vec<String> = Vec::new();
    for t in transforms {
        match t {
            T::Translate { x, y } => parts.push(format!("translate({x} {y})")),
            T::TranslateX { value } => parts.push(format!("translate({value} 0)")),
            T::TranslateY { value } => parts.push(format!("translate(0 {value})")),
            T::Scale { value } => parts.push(format!("scale({value})")),
            T::ScaleX { value } => parts.push(format!("scale({value} 1)")),
            T::ScaleY { value } => parts.push(format!("scale(1 {value})")),
            T::RotateDeg { value } => parts.push(format!("rotate({value})")),
            T::SkewXDeg { value } => parts.push(format!("skewX({value})")),
            T::SkewYDeg { value } => parts.push(format!("skewY({value})")),
            T::SkewDeg { x, y } => parts.push(format!("skewX({x}) skewY({y})")),
            T::Rotate3 { .. }
            | T::TranslateZ { .. }
            | T::RotateXDeg { .. }
            | T::RotateYDeg { .. }
            | T::TranslateXPercent { .. }
            | T::TranslateYPercent { .. } => {}
        }
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

pub fn tree_size(tree: &usvg::Tree) -> (f32, f32) {
    let s = tree.size();
    (s.width(), s.height())
}


pub fn emit_svg(builder: &mut DrawOpBuilder, tree: &usvg::Tree, dst: Rect4, clip_overflow: bool) {
    if crate::env::flag("OC_SVG_TEXT_DEBUG") {
        fn walk(g: &usvg::Group, out: &mut Vec<String>) {
            for n in g.children() {
                match n {
                    usvg::Node::Text(t) => out.push(format!(
                        "Text({:?})",
                        t.chunks().iter().map(|c| c.text()).collect::<Vec<_>>()
                    )),
                    usvg::Node::Group(sub) => walk(sub, out),
                    usvg::Node::Path(_) => out.push("Path".into()),
                    usvg::Node::Image(_) => out.push("Image".into()),
                }
            }
        }
        let mut kinds = Vec::new();
        walk(tree.root(), &mut kinds);
        eprintln!("[svg] emit nodes: {:?}", kinds);
    }
    let (tw, th) = tree_size(tree);
    if tw <= 0.0 || th <= 0.0 || dst.width <= 0.0 || dst.height <= 0.0 {
        return;
    }
    let mut state = EmitState {
        ts: Transform::identity(),
    };
    builder.push(DrawOp::Save);
    if clip_overflow {
        builder.push(DrawOp::BeginPath);
        builder.push(DrawOp::Path(PathOp::AddRect {
            x: dst.x,
            y: dst.y,
            width: dst.width,
            height: dst.height,
        }));
        builder.push(DrawOp::ClipPath {
            anti_alias: true,
            fill_type: Default::default(),
        });
    }
    concat(builder, &mut state, {
        Transform::from_scale(dst.width / tw, dst.height / th).pre_translate(dst.x, dst.y)
    });
    render_group(builder, &mut state, tree.root());
    builder.push(DrawOp::Restore);
    if crate::env::flag("OC_SVG_DEBUG") {
        let ops = builder.ops_debug();
        eprintln!("[svg] emit done, {} ops total:", ops.len());
        for op in ops {
            eprintln!("  {:?}", op);
        }
        eprintln!("[svg] paints:");
        for (i, p) in builder.paints_debug().iter().enumerate() {
            eprintln!("  [{}] {:?}", i, p);
        }
        eprintln!("[svg] paths:");
        for (i, p) in builder.paths_debug().iter().enumerate() {
            eprintln!(
                "  [{}] fill={:?} first={:?} last={:?} n={}",
                i,
                p.fill_type,
                p.ops.first(),
                p.ops.last(),
                p.ops.len()
            );
        }
    }
}

struct EmitState {
    ts: Transform,
}

fn concat(builder: &mut DrawOpBuilder, state: &mut EmitState, t: Transform) {
    state.ts = state.ts.pre_concat(t);
    builder.push(DrawOp::Concat {
        matrix: [t.sx, t.ky, 0.0, t.kx, t.sy, 0.0, t.tx, t.ty, 1.0],
    });
}


fn render_nodes(builder: &mut DrawOpBuilder, state: &mut EmitState, parent: &usvg::Group) {
    for node in parent.children() {
        render_node(builder, state, node);
    }
}

fn render_node(builder: &mut DrawOpBuilder, state: &mut EmitState, node: &usvg::Node) {
    match node {
        usvg::Node::Group(group) => {
            render_group(builder, state, group);
        }
        usvg::Node::Path(path) => {
            render_path(builder, path);
        }
        usvg::Node::Image(image) => {
            render_image(builder, state, image);
        }
        usvg::Node::Text(text) => {
            svg_text::render_text(builder, state, text);
        }
    }
}

fn clip_shape_count(group: &usvg::Group) -> usize {
    group
        .children()
        .iter()
        .map(|n| match n {
            usvg::Node::Image(_) => 0,
            usvg::Node::Group(g) => clip_shape_count(g),
            usvg::Node::Text(t) => clip_shape_count(t.flattened()),
            usvg::Node::Path(_) => 1,
        })
        .sum()
}

fn render_group(builder: &mut DrawOpBuilder, state: &mut EmitState, group: &usvg::Group) {
    let outer_ts = state.ts;
    if crate::env::flag("OC_SVG_DEBUG") {
        eprintln!(
            "[svg] group ts={:?} isolate={} children={}",
            (
                group.transform().sx,
                group.transform().kx,
                group.transform().ky,
                group.transform().sy,
                group.transform().tx,
                group.transform().ty
            ),
            group.should_isolate(),
            group.children().len()
        );
    }
    let mask_clip = group
        .clip_path()
        .is_some_and(|c| clip_shape_count(c.root()) > 1);
    builder.push(DrawOp::Save);
    concat(builder, state, group.transform());

    if !group.should_isolate() && !mask_clip {
        if let Some(clip) = group.clip_path() {
            emit_clip(builder, state, clip);
        }
        render_nodes(builder, state, group);
        builder.push(DrawOp::Restore);
        state.ts = outer_ts;
        return;
    }

    let mut paint = PaintSpec {
        fill: FillSpec::Solid([0.0, 0.0, 0.0, 1.0]),
        ..PaintSpec::default()
    };
    paint.blend_mode = convert_blend_mode(group.blend_mode());
    let chains: Option<Vec<_>> = group
        .filters()
        .iter()
        .map(|f| emit_filter_chain(&mut *builder, f))
        .collect();
    let mut fpaint = PaintSpec {
        fill: FillSpec::Solid([0.0, 0.0, 0.0, 1.0]),
        ..PaintSpec::default()
    };
    let mut has_filter = false;
    if let Some(chains) = chains.filter(|c| !c.is_empty()) {
        fpaint.image_filter = Some(ImageFilterSpec::Chain(chains));
        has_filter = true;
    }
    if has_filter {
        let outer_id = builder.intern_paint(paint);
        builder.push(DrawOp::SaveLayer {
            bounds: None,
            paint: Some(outer_id),
            alpha: group.opacity().get(),
            backdrop: false,
        });
        if let Some(clip) = group.clip_path() {
            emit_clip(builder, state, clip);
        }
        if let Some(mask) = group.mask() {
            emit_mask(builder, mask);
        }
        let filter_id = builder.intern_paint(fpaint);
        builder.push(DrawOp::SaveLayer {
            bounds: None,
            paint: Some(filter_id),
            alpha: 1.0,
            backdrop: false,
        });
        render_nodes(builder, state, group);
        builder.push(DrawOp::Restore);
        builder.push(DrawOp::Restore);
        builder.push(DrawOp::Restore);
    } else {
        let paint_id = builder.intern_paint(paint);
        builder.push(DrawOp::SaveLayer {
            bounds: None,
            paint: Some(paint_id),
            alpha: group.opacity().get(),
            backdrop: false,
        });
        if let Some(clip) = group.clip_path() {
            emit_clip(builder, state, clip);
        }
        if let Some(mask) = group.mask() {
            emit_mask(builder, mask);
        }
        render_nodes(builder, state, group);
        builder.push(DrawOp::Restore);
        builder.push(DrawOp::Restore);
    }
    state.ts = outer_ts;
}


fn emit_mask(builder: &mut DrawOpBuilder, mask: &usvg::Mask) {
    if mask.root().children().is_empty() {
        emit_empty_clip(builder);
        return;
    }
    let subtree = builder
        .record_subtree(|b| {
            let mut sub_state = EmitState {
                ts: Transform::default(),
            };
            render_nodes(b, &mut sub_state, mask.root());
            Ok::<(), ()>(())
        })
        .expect("subtree recording cannot fail");
    let rect = mask.rect();
    builder.push(DrawOp::MaskClip {
        subtree,
        kind: match mask.kind() {
            usvg::MaskType::Luminance => 0,
            usvg::MaskType::Alpha => 1,
        },
        region: Rect4 {
            x: rect.x(),
            y: rect.y(),
            width: rect.width(),
            height: rect.height(),
        },
    });
    if let Some(inner) = mask.mask() {
        emit_mask(builder, inner);
    }
}

fn emit_clip(builder: &mut DrawOpBuilder, state: &mut EmitState, clip: &usvg::ClipPath) {
    let t = clip.transform();
    concat(builder, state, t);
    if clip_shape_count(clip.root()) > 1 {
        emit_clip_as_mask(builder, clip);
    } else if emit_clip_shapes(builder, state, clip.root()) == 0 {
        emit_empty_clip(builder);
    }
    match t.invert() {
        Some(inv) => concat(builder, state, inv),
        None => return, // 退化矩阵：clip 区域已不可信，别再叠加内层
    }
    if let Some(inner) = clip.clip_path() {
        emit_clip(builder, state, inner);
    }
}

fn emit_clip_as_mask(builder: &mut DrawOpBuilder, clip: &usvg::ClipPath) {
    let subtree = builder
        .record_subtree(|b| {
            let mut sub_state = EmitState {
                ts: Transform::default(),
            };
            render_nodes(b, &mut sub_state, clip.root());
            Ok::<(), ()>(())
        })
        .expect("subtree recording cannot fail");
    let r = clip.root().bounding_box();
    let (x, y, w, h) = (r.x() - 1.0, r.y() - 1.0, r.width() + 2.0, r.height() + 2.0);
    builder.push(DrawOp::MaskClip {
        subtree,
        kind: 1,
        region: Rect4 {
            x,
            y,
            width: w,
            height: h,
        },
    });
}

fn emit_clip_shapes(
    builder: &mut DrawOpBuilder,
    state: &mut EmitState,
    root: &usvg::Group,
) -> usize {
    let mut emitted = 0usize;
    for node in root.children() {
        match node {
            usvg::Node::Path(path) => {
                if !path.is_visible() {
                    continue;
                }
                let ops = path_ops(path.data());
                if ops.is_empty() {
                    continue;
                }
                emitted += 1;
                builder.push(DrawOp::BeginPath);
                for op in ops {
                    builder.push(DrawOp::Path(op));
                }
                builder.push(DrawOp::ClipPath {
                    anti_alias: true,
                    fill_type: fill_type(path.fill().map(|f| f.rule())),
                });
            }
            usvg::Node::Group(group) => {
                let outer = state.ts;
                let gt = group.transform();
                concat(builder, state, gt);
                if let Some(inner) = group.clip_path() {
                    emit_clip(builder, state, inner);
                }
                emitted += emit_clip_shapes(builder, state, group);
                if let Some(inv) = gt.invert() {
                    concat(builder, state, inv);
                }
                state.ts = outer;
            }
            usvg::Node::Text(text) => {
                emitted += emit_clip_shapes(builder, state, text.flattened());
            }
            usvg::Node::Image(_) => {}
        }
    }
    emitted
}

fn emit_empty_clip(builder: &mut DrawOpBuilder) {
    builder.push(DrawOp::BeginPath);
    builder.push(DrawOp::Path(PathOp::AddRect {
        x: 0.0,
        y: 0.0,
        width: 0.0,
        height: 0.0,
    }));
    builder.push(DrawOp::ClipPath {
        anti_alias: false,
        fill_type: Default::default(),
    });
}


fn render_path(builder: &mut DrawOpBuilder, path: &usvg::Path) {
    if !path.is_visible() {
        return;
    }
    if crate::env::flag("OC_SVG_DEBUG") {
        let t = path.abs_transform();
        eprintln!(
            "[svg] path visible={} fill?={} stroke_w={:?} abs=({},{},{},{},{},{}) bounds={:?}",
            path.is_visible(),
            path.fill().is_some(),
            path.stroke().map(|s| s.width().get()),
            t.sx,
            t.kx,
            t.ky,
            t.sy,
            t.tx,
            t.ty,
            path.data().bounds()
        );
    }
    let aa = path.rendering_mode().use_shape_antialiasing();
    let fill = fill_paint(path, aa);
    let stroke = stroke_paint(path, aa);
    let pattern_fill = path
        .fill()
        .filter(|f| matches!(f.paint(), usvg::Paint::Pattern(_)));
    let pattern_stroke = path
        .stroke()
        .filter(|s| s.width().get() > 0.0)
        .filter(|s| matches!(s.paint(), usvg::Paint::Pattern(_)));
    if fill.is_none() && stroke.is_none() && pattern_fill.is_none() && pattern_stroke.is_none() {
        return;
    }
    let can_fill = (fill.is_some() || pattern_fill.is_some())
        && path.data().bounds().width() > 0.0
        && path.data().bounds().height() > 0.0;
    let ops = path_ops(path.data());
    if ops.is_empty() {
        return;
    }
    let fill_type = fill_type(path.fill().map(|f| f.rule()));

    let emit = |builder: &mut DrawOpBuilder, spec: &PaintSpec| {
        let path_id = builder.intern_path(EncodedPath {
            fill_type,
            ops: ops.clone(),
        });
        let paint_id = builder.intern_paint(spec.clone());
        builder.push(DrawOp::DrawPath {
            path: path_id,
            paint: paint_id,
        });
    };
    let pattern_stroke_spec = pattern_stroke.map(|s| StrokeSpec {
        width: s.width().get(),
        cap: convert_cap(s.linecap()),
        join: convert_join(s.linejoin()),
        miter_limit: s.miterlimit().get(),
    });

    match path.paint_order() {
        usvg::PaintOrder::FillAndStroke => {
            if can_fill {
                if let Some(f) = pattern_fill {
                    emit_pattern(builder, path, f.paint(), f.opacity(), fill_type, None);
                } else {
                    emit(builder, fill.as_ref().unwrap());
                }
            }
            if let Some(ps) = pattern_stroke {
                emit_pattern(
                    builder,
                    path,
                    ps.paint(),
                    ps.opacity(),
                    fill_type,
                    pattern_stroke_spec,
                );
            } else if let Some(ref s) = stroke {
                emit(builder, s);
            }
        }
        usvg::PaintOrder::StrokeAndFill => {
            if let Some(ps) = pattern_stroke {
                emit_pattern(
                    builder,
                    path,
                    ps.paint(),
                    ps.opacity(),
                    fill_type,
                    pattern_stroke_spec,
                );
            } else if let Some(ref s) = stroke {
                emit(builder, s);
            }
            if can_fill {
                if let Some(f) = pattern_fill {
                    emit_pattern(builder, path, f.paint(), f.opacity(), fill_type, None);
                } else {
                    emit(builder, fill.as_ref().unwrap());
                }
            }
        }
    }
}

fn emit_pattern(
    builder: &mut DrawOpBuilder,
    path: &usvg::Path,
    paint: &usvg::Paint,
    opacity: usvg::Opacity,
    fill_type: FillType,
    stroke: Option<StrokeSpec>,
) {
    let usvg::Paint::Pattern(patt) = paint else {
        return;
    };
    let subtree = builder
        .record_subtree(|b| {
            let mut sub_state = EmitState {
                ts: Transform::default(),
            };
            render_nodes(b, &mut sub_state, patt.root());
            Ok::<(), ()>(())
        })
        .expect("subtree recording cannot fail");
    let t = patt.transform();
    let rect = patt.rect();
    let path_id = builder.intern_path(EncodedPath {
        fill_type,
        ops: path_ops(path.data()),
    });
    let pattern_transform = [t.sx, t.ky, t.kx, t.sy, t.tx, t.ty];
    let tile = Rect4 {
        x: rect.x(),
        y: rect.y(),
        width: rect.width(),
        height: rect.height(),
    };
    let opacity = opacity.get();
    if let Some(stroke) = stroke {
        builder.push(DrawOp::StrokePattern {
            path: path_id,
            subtree,
            tile,
            pattern_transform,
            opacity,
            stroke,
        });
    } else {
        builder.push(DrawOp::FillPattern {
            path: path_id,
            subtree,
            tile,
            pattern_transform,
            opacity,
            rasterize_at: None,
        });
    }
}

fn path_ops(data: &tiny_skia_path::Path) -> Vec<PathOp> {
    let mut ops = Vec::new();
    for seg in data.segments() {
        match seg {
            PathSegment::MoveTo(p) => ops.push(PathOp::MoveTo { x: p.x, y: p.y }),
            PathSegment::LineTo(p) => ops.push(PathOp::LineTo { x: p.x, y: p.y }),
            PathSegment::QuadTo(c, p) => ops.push(PathOp::QuadTo {
                cx: c.x,
                cy: c.y,
                x: p.x,
                y: p.y,
            }),
            PathSegment::CubicTo(c1, c2, p) => ops.push(PathOp::CubicTo {
                c1x: c1.x,
                c1y: c1.y,
                c2x: c2.x,
                c2y: c2.y,
                x: p.x,
                y: p.y,
            }),
            PathSegment::Close => ops.push(PathOp::Close),
        }
    }
    ops
}

fn fill_type(rule: Option<usvg::FillRule>) -> FillType {
    match rule {
        Some(usvg::FillRule::EvenOdd) => FillType::EvenOdd,
        _ => FillType::Winding,
    }
}

fn fill_paint(path: &usvg::Path, aa: bool) -> Option<PaintSpec> {
    fill_paint_of(path.fill()?, aa)
}

fn fill_paint_of(fill: &usvg::Fill, aa: bool) -> Option<PaintSpec> {
    let fill_spec = paint_to_fill(fill.paint(), fill.opacity())?;
    Some(PaintSpec {
        fill: fill_spec,
        style: PaintStyle::Fill,
        stroke: None,
        anti_alias: aa,
        blend_mode: BlendMode::SrcOver,
        image_filter: None,
        color_filter: None,
        mask_filter: None,
        path_effect: None,
    })
}

fn stroke_paint(path: &usvg::Path, aa: bool) -> Option<PaintSpec> {
    stroke_paint_of(path.stroke()?, aa)
}

fn stroke_paint_of(stroke: &usvg::Stroke, aa: bool) -> Option<PaintSpec> {
    if stroke.width().get() <= 0.0 {
        return None;
    }
    let fill_spec = paint_to_fill(stroke.paint(), stroke.opacity())?;
    let mut spec = PaintSpec {
        fill: fill_spec,
        style: PaintStyle::Stroke,
        stroke: Some(StrokeSpec {
            width: stroke.width().get(),
            cap: convert_cap(stroke.linecap()),
            join: convert_join(stroke.linejoin()),
            miter_limit: stroke.miterlimit().get(),
        }),
        anti_alias: aa,
        blend_mode: BlendMode::SrcOver,
        image_filter: None,
        color_filter: None,
        mask_filter: None,
        path_effect: None,
    };
    if let Some(dash) = stroke.dasharray() {
        spec.path_effect = Some(PathEffectSpec::Dash {
            intervals: dash.to_vec(),
            phase: stroke.dashoffset(),
        });
    }
    Some(spec)
}

fn paint_to_fill(paint: &usvg::Paint, opacity: usvg::Opacity) -> Option<FillSpec> {
    match paint {
        usvg::Paint::Color(c) => Some(FillSpec::Solid([
            c.red as f32 / 255.0,
            c.green as f32 / 255.0,
            c.blue as f32 / 255.0,
            opacity.get(),
        ])),
        usvg::Paint::LinearGradient(lg) => {
            let (stops, colors) = gradient_stops(lg.stops(), opacity)?;
            Some(FillSpec::Shader(ShaderSpec::LinearGradient {
                from: [lg.x1(), lg.y1()],
                to: [lg.x2(), lg.y2()],
                stops,
                colors,
                tile_mode: convert_spread(lg.spread_method()),
                local_matrix: ts_matrix(&lg.transform()),
                interpolate_premul: false,
            }))
        }
        usvg::Paint::RadialGradient(rg) => {
            let (stops, colors) = gradient_stops(rg.stops(), opacity)?;
            let focal = [rg.fx(), rg.fy(), rg.fr().get()];
            let is_trivial = focal[0] == rg.cx() && focal[1] == rg.cy() && focal[2] == 0.0;
            Some(FillSpec::Shader(ShaderSpec::RadialGradient {
                center: [rg.cx(), rg.cy()],
                radius: rg.r().get(),
                stops,
                colors,
                tile_mode: convert_spread(rg.spread_method()),
                local_matrix: ts_matrix(&rg.transform()),
                interpolate_premul: false,
                focal: if is_trivial { None } else { Some(focal) },
            }))
        }
        usvg::Paint::Pattern(_) => None,
    }
}

fn gradient_stops(
    stops: &[usvg::Stop],
    opacity: usvg::Opacity,
) -> Option<(Vec<f32>, Vec<[f32; 4]>)> {
    if stops.is_empty() {
        return None;
    }
    let mut offsets = Vec::with_capacity(stops.len());
    let mut colors = Vec::with_capacity(stops.len());
    for stop in stops {
        offsets.push(stop.offset().get());
        let c = stop.color();
        colors.push([
            c.red as f32 / 255.0,
            c.green as f32 / 255.0,
            c.blue as f32 / 255.0,
            stop.opacity().get() * opacity.get(),
        ]);
    }
    Some((offsets, colors))
}

fn convert_spread(spread: usvg::SpreadMethod) -> TileMode {
    match spread {
        usvg::SpreadMethod::Pad => TileMode::Clamp,
        usvg::SpreadMethod::Reflect => TileMode::Mirror,
        usvg::SpreadMethod::Repeat => TileMode::Repeat,
    }
}

fn convert_cap(cap: usvg::LineCap) -> StrokeCap {
    match cap {
        usvg::LineCap::Butt => StrokeCap::Butt,
        usvg::LineCap::Round => StrokeCap::Round,
        usvg::LineCap::Square => StrokeCap::Square,
    }
}

fn convert_join(join: usvg::LineJoin) -> StrokeJoin {
    match join {
        usvg::LineJoin::Miter | usvg::LineJoin::MiterClip => StrokeJoin::Miter,
        usvg::LineJoin::Round => StrokeJoin::Round,
        usvg::LineJoin::Bevel => StrokeJoin::Bevel,
    }
}

fn convert_blend_mode(mode: usvg::BlendMode) -> BlendMode {
    match mode {
        usvg::BlendMode::Normal => BlendMode::SrcOver,
        usvg::BlendMode::Multiply => BlendMode::Multiply,
        usvg::BlendMode::Screen => BlendMode::Screen,
        usvg::BlendMode::Overlay => BlendMode::Overlay,
        usvg::BlendMode::Darken => BlendMode::Darken,
        usvg::BlendMode::Lighten => BlendMode::Lighten,
        usvg::BlendMode::ColorDodge => BlendMode::ColorDodge,
        usvg::BlendMode::ColorBurn => BlendMode::ColorBurn,
        usvg::BlendMode::HardLight => BlendMode::HardLight,
        usvg::BlendMode::SoftLight => BlendMode::SoftLight,
        usvg::BlendMode::Difference => BlendMode::Difference,
        usvg::BlendMode::Exclusion => BlendMode::Exclusion,
        usvg::BlendMode::Hue => BlendMode::Hue,
        usvg::BlendMode::Saturation => BlendMode::Saturation,
        usvg::BlendMode::Color => BlendMode::Color,
        usvg::BlendMode::Luminosity => BlendMode::Luminosity,
        usvg::BlendMode::PlusLighter => BlendMode::Plus,
    }
}

fn ts_matrix(t: &Transform) -> Option<[f32; 9]> {
    let ident = Transform::identity();
    if t.sx == ident.sx
        && t.kx == ident.kx
        && t.ky == ident.ky
        && t.sy == ident.sy
        && t.tx == ident.tx
        && t.ty == ident.ty
    {
        return None;
    }
    Some([t.sx, t.kx, t.tx, t.ky, t.sy, t.ty, 0.0, 0.0, 1.0])
}


fn emit_filter_chain(
    builder: &mut DrawOpBuilder,
    filter: &usvg::filter::Filter,
) -> Option<FilterChainSpec> {
    let prims = filter.primitives();
    if prims.is_empty() {
        return None;
    }
    let mut results: HashMap<&str, u16> = HashMap::with_capacity(prims.len());
    for (i, p) in prims.iter().enumerate() {
        results.insert(p.result(), i as u16);
    }
    let resolve = |input: &usvg::filter::Input, idx: usize| -> FilterInput {
        match input {
            usvg::filter::Input::SourceGraphic => FilterInput::SourceGraphic,
            usvg::filter::Input::SourceAlpha => FilterInput::SourceAlpha,
            usvg::filter::Input::Reference(name) => results
                .get(name.as_str())
                .copied()
                .map(FilterInput::Prim)
                .unwrap_or(if idx == 0 {
                    FilterInput::SourceGraphic
                } else {
                    FilterInput::Prim((idx - 1) as u16)
                }),
        }
    };
    let mut primitives = Vec::with_capacity(prims.len());
    for (i, p) in prims.iter().enumerate() {
        let r = p.rect();
        let kind = match p.kind() {
            usvg::filter::Kind::Blend(fe) => FilterPrimKind::Blend {
                mode: convert_blend_mode(fe.mode()),
                in1: resolve(fe.input1(), i),
                in2: resolve(fe.input2(), i),
            },
            usvg::filter::Kind::ColorMatrix(fe) => FilterPrimKind::ColorMatrix {
                row_major: color_matrix_values(fe.kind()),
                input: resolve(fe.input(), i),
            },
            usvg::filter::Kind::ComponentTransfer(fe) => {
                let conv = |f: &usvg::filter::TransferFunction| match f {
                    usvg::filter::TransferFunction::Identity => TransferFn::Identity,
                    usvg::filter::TransferFunction::Table(v) => TransferFn::Table(v.clone()),
                    usvg::filter::TransferFunction::Discrete(v) => TransferFn::Discrete(v.clone()),
                    usvg::filter::TransferFunction::Linear { slope, intercept } => {
                        TransferFn::Linear {
                            slope: *slope,
                            intercept: *intercept,
                        }
                    }
                    usvg::filter::TransferFunction::Gamma {
                        amplitude,
                        exponent,
                        offset,
                    } => TransferFn::Gamma {
                        amplitude: *amplitude,
                        exponent: *exponent,
                        offset: *offset,
                    },
                };
                FilterPrimKind::ComponentTransfer {
                    fns: [
                        conv(fe.func_r()),
                        conv(fe.func_g()),
                        conv(fe.func_b()),
                        conv(fe.func_a()),
                    ],
                    input: resolve(fe.input(), i),
                }
            }
            usvg::filter::Kind::Composite(fe) => {
                let (op, k) = match fe.operator() {
                    usvg::filter::CompositeOperator::Over => (0u8, [0.0; 4]),
                    usvg::filter::CompositeOperator::In => (1, [0.0; 4]),
                    usvg::filter::CompositeOperator::Out => (2, [0.0; 4]),
                    usvg::filter::CompositeOperator::Atop => (3, [0.0; 4]),
                    usvg::filter::CompositeOperator::Xor => (4, [0.0; 4]),
                    usvg::filter::CompositeOperator::Lighter => (5, [0.0; 4]),
                    usvg::filter::CompositeOperator::Arithmetic { k1, k2, k3, k4 } => {
                        (6, [k1, k2, k3, k4])
                    }
                };
                FilterPrimKind::Composite {
                    op,
                    k,
                    in1: resolve(fe.input1(), i),
                    in2: resolve(fe.input2(), i),
                }
            }
            usvg::filter::Kind::ConvolveMatrix(fe) => {
                let m = fe.matrix();
                FilterPrimKind::ConvolveMatrix {
                    order: (m.columns(), m.rows()),
                    kernel: m.data().to_vec(),
                    divisor: fe.divisor().get(),
                    bias: fe.bias(),
                    target: (m.target_x() as i32, m.target_y() as i32),
                    kernel_unit_length: (1.0, 1.0),
                    edge: match fe.edge_mode() {
                        usvg::filter::EdgeMode::None => 0,
                        usvg::filter::EdgeMode::Duplicate => 1,
                        usvg::filter::EdgeMode::Wrap => 2,
                    },
                    preserve_alpha: fe.preserve_alpha(),
                    input: resolve(fe.input(), i),
                }
            }
            usvg::filter::Kind::DiffuseLighting(fe) => FilterPrimKind::DiffuseLighting {
                surface_scale: fe.surface_scale(),
                diffuse_constant: fe.diffuse_constant(),
                lighting_color: rgba(fe.lighting_color(), usvg::Opacity::ONE),
                light: light_spec(fe.light_source()),
                input: resolve(fe.input(), i),
            },
            usvg::filter::Kind::DisplacementMap(fe) => FilterPrimKind::DisplacementMap {
                x_channel: color_channel(fe.x_channel_selector()),
                y_channel: color_channel(fe.y_channel_selector()),
                scale: fe.scale(),
                input: resolve(fe.input1(), i),
                in2: resolve(fe.input2(), i),
            },
            usvg::filter::Kind::DropShadow(fe) => FilterPrimKind::DropShadow {
                dx: fe.dx(),
                dy: fe.dy(),
                sigma_x: fe.std_dev_x().get(),
                sigma_y: fe.std_dev_y().get(),
                color: rgba(fe.color(), fe.opacity()),
                input: resolve(fe.input(), i),
            },
            usvg::filter::Kind::Flood(fe) => FilterPrimKind::Flood {
                color: rgba(fe.color(), fe.opacity()),
            },
            usvg::filter::Kind::GaussianBlur(fe) => FilterPrimKind::GaussianBlur {
                sigma_x: fe.std_dev_x().get(),
                sigma_y: fe.std_dev_y().get(),
                input: resolve(fe.input(), i),
            },
            usvg::filter::Kind::Merge(fe) => FilterPrimKind::Merge {
                inputs: fe.inputs().iter().map(|i| resolve(i, 0)).collect(),
            },
            usvg::filter::Kind::Morphology(fe) => FilterPrimKind::Morphology {
                erode: matches!(fe.operator(), usvg::filter::MorphologyOperator::Erode),
                radius_x: fe.radius_x().get(),
                radius_y: fe.radius_y().get(),
                input: resolve(fe.input(), i),
            },
            usvg::filter::Kind::Offset(fe) => FilterPrimKind::Offset {
                dx: fe.dx(),
                dy: fe.dy(),
                input: resolve(fe.input(), i),
            },
            usvg::filter::Kind::SpecularLighting(fe) => FilterPrimKind::SpecularLighting {
                surface_scale: fe.surface_scale(),
                specular_constant: fe.specular_constant(),
                specular_exponent: fe.specular_exponent(),
                lighting_color: rgba(fe.lighting_color(), usvg::Opacity::ONE),
                light: light_spec(fe.light_source()),
                input: resolve(fe.input(), i),
            },
            usvg::filter::Kind::Tile(fe) => FilterPrimKind::Tile {
                input: resolve(fe.input(), i),
            },
            usvg::filter::Kind::Turbulence(fe) => FilterPrimKind::Turbulence {
                fractal: matches!(fe.kind(), usvg::filter::TurbulenceKind::FractalNoise),
                base_frequency: [fe.base_frequency_x().get(), fe.base_frequency_y().get()],
                num_octaves: fe.num_octaves(),
                seed: fe.seed() as f32,
                stitch: fe.stitch_tiles(),
            },
            usvg::filter::Kind::Image(fe) => {
                let subtree = builder
                    .record_subtree(|b| {
                        let mut sub_state = EmitState {
                            ts: Transform::default(),
                        };
                        render_nodes(b, &mut sub_state, fe.root());
                        Ok::<(), ()>(())
                    })
                    .expect("subtree recording cannot fail");
                FilterPrimKind::Image { subtree: subtree.0 }
            }
        };
        primitives.push(FilterPrimSpec {
            crop: Some(Rect::new(
                r.x() as f64,
                r.y() as f64,
                (r.x() + r.width()) as f64,
                (r.y() + r.height()) as f64,
            )),
            srgb: matches!(
                p.color_interpolation(),
                usvg::filter::ColorInterpolation::SRGB
            ),
            kind,
        });
    }
    Some(FilterChainSpec {
        output: (primitives.len() - 1) as u16,
        primitives,
        source_crop: {
            let fr = filter.rect();
            Some(Rect::new(
                fr.x() as f64,
                fr.y() as f64,
                (fr.x() + fr.width()) as f64,
                (fr.y() + fr.height()) as f64,
            ))
        },
    })
}

fn color_matrix_values(kind: &usvg::filter::ColorMatrixKind) -> [f32; 20] {
    match kind {
        usvg::filter::ColorMatrixKind::Matrix(v) => {
            let mut m = [0.0f32; 20];
            m.copy_from_slice(v);
            m
        }
        usvg::filter::ColorMatrixKind::Saturate(s) => {
            let s = s.get();
            [
                0.213 + 0.787 * s,
                0.715 - 0.715 * s,
                0.072 - 0.072 * s,
                0.0,
                0.0,
                0.213 - 0.213 * s,
                0.715 + 0.285 * s,
                0.072 - 0.072 * s,
                0.0,
                0.0,
                0.213 - 0.213 * s,
                0.715 - 0.715 * s,
                0.072 + 0.928 * s,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                1.0,
                0.0,
            ]
        }
        usvg::filter::ColorMatrixKind::HueRotate(deg) => {
            let rad = deg.to_radians();
            let (c, s) = (rad.cos(), rad.sin());
            [
                0.213 + c * 0.787 - s * 0.213,
                0.715 - c * 0.715 - s * 0.715,
                0.072 - c * 0.072 + s * 0.928,
                0.0,
                0.0,
                0.213 - c * 0.213 + s * 0.143,
                0.715 + c * 0.285 + s * 0.140,
                0.072 - c * 0.072 - s * 0.283,
                0.0,
                0.0,
                0.213 - c * 0.213 - s * 0.787,
                0.715 - c * 0.715 + s * 0.715,
                0.072 + c * 0.928 + s * 0.072,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                1.0,
                0.0,
            ]
        }
        usvg::filter::ColorMatrixKind::LuminanceToAlpha => [
            0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.2125,
            0.7154, 0.0721, 0.0, 0.0,
        ],
    }
}

fn light_spec(src: usvg::filter::LightSource) -> LightSpec {
    match src {
        usvg::filter::LightSource::DistantLight(l) => LightSpec::Distant {
            azimuth: l.azimuth,
            elevation: l.elevation,
        },
        usvg::filter::LightSource::PointLight(l) => LightSpec::Point {
            x: l.x,
            y: l.y,
            z: l.z,
        },
        usvg::filter::LightSource::SpotLight(l) => LightSpec::Spot {
            x: l.x,
            y: l.y,
            z: l.z,
            points_at_x: l.points_at_x,
            points_at_y: l.points_at_y,
            points_at_z: l.points_at_z,
            specular_exponent: l.specular_exponent.get(),
            limiting_cone_angle: l.limiting_cone_angle.unwrap_or(180.0),
        },
    }
}

fn color_channel(c: usvg::filter::ColorChannel) -> u8 {
    match c {
        usvg::filter::ColorChannel::R => 0,
        usvg::filter::ColorChannel::G => 1,
        usvg::filter::ColorChannel::B => 2,
        usvg::filter::ColorChannel::A => 3,
    }
}

fn rgba(c: usvg::Color, opacity: usvg::Opacity) -> [f32; 4] {
    [
        c.red as f32 / 255.0,
        c.green as f32 / 255.0,
        c.blue as f32 / 255.0,
        opacity.get(),
    ]
}


fn render_image(builder: &mut DrawOpBuilder, state: &mut EmitState, image: &usvg::Image) {
    if !image.is_visible() {
        return;
    }
    match image.kind() {
        ImageKind::SVG(tree) => {
            render_group(builder, state, tree.root());
        }
        ImageKind::JPEG(data)
        | ImageKind::PNG(data)
        | ImageKind::GIF(data)
        | ImageKind::WEBP(data) => {
            let data = builder.intern_bytes(data);
            let size = image.size();
            builder.push(DrawOp::ImageRect {
                image: ImageRef::Encoded { data },
                src: None,
                dst: Rect4 {
                    x: 0.0,
                    y: 0.0,
                    width: size.width(),
                    height: size.height(),
                },
                paint: None,
            });
        }
    }
}
