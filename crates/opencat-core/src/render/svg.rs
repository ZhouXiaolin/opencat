//! SVG 后端：`usvg::Tree` → DrawOp 序列。
//!
//! 解析交给 usvg（本地 resvg 检出，锚点 054ccf39），绘制侧把树遍历翻译成
//! DrawOp（PLAN §2/§3）。resvg 的 tiny-skia renderer 是移植参考：
//! 组语义按 `should_isolate` 分离，隔离组走 `SaveLayer`；形状遮罩走
//! `ClipPath`；滤镜/图案是 P2/P4 范围，遇到时降级（正常画内容，不套效果）。
//!
//! `EmitState.ts` 是执行端 CTM 的镜像：SaveLayer 的层界、渐变 user-space
//! 坐标推导等需要绝对矩阵时从它读，op 流里的 Concat 与它同步推进。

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

// ---------------------------------------------------------------------------
// Tree 加载与缓存
// ---------------------------------------------------------------------------

/// 内联 markup（`<svg inline>`）的树缓存：键是 (markup 内容哈希, 解析字
/// 体库身份)——同一图标每帧重建字符串，哈希稳定即命中，免逐帧重解析。
/// 文件文档（`<svg src>`）的树挂在宿主交回的
/// [`crate::svg_asset::SvgDocument`] 上，不走这里。
static INLINE_TREE_CACHE: OnceLock<Mutex<HashMap<(u64, usize), Arc<usvg::Tree>>>> = OnceLock::new();

/// scoped 文档库（core 文本栈的 fontdb 0.23）→ usvg 解析侧 fontdb 0.24
/// 的换轨缓存：键是 0.23 库的 Arc 指针，entry 同时持 0.23 克隆（指针不被
/// 释放复用）与 0.24 换轨产物——同一文档库只换轨一次。
static USVG_DB_CACHE: OnceLock<
    Mutex<HashMap<usize, (Arc<fontdb::Database>, Arc<usvg::fontdb::Database>)>>,
> = OnceLock::new();

static SYSTEM_FONT_DB: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();

fn system_font_db() -> Arc<usvg::fontdb::Database> {
    std::sync::Arc::clone(SYSTEM_FONT_DB.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        Arc::new(db)
    }))
}

/// 把 scoped 库的全部 face 字节复刻进 usvg 侧 0.24 库。fontdb 双版本并存
/// （0.23=cosmic-text 0.19，0.24=usvg 0.48），Arc 无法共享；换轨只取字节
/// （File 读盘、Binary 克隆，按来源去重），五个 generic 族注册名从 0.23
/// 侧镜像——两边对 `serif` 等兜底的解析一致。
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
    let mut opt = usvg::Options::default();
    // 外部 `<image href>` 只认宿主预读交回的字节。core 不读盘、不联网；
    // 缺席的引用让 usvg 丢弃该 image 节点（浏览器 404 语义）。
    opt.image_href_resolver = usvg::ImageHrefResolver {
        resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
        resolve_string: Box::new(move |href, opts| {
            let bytes = hrefs.get(href)?;
            image_kind_of(href, bytes, opts)
        }),
    };
    // 解析字体库：fork 版 usvg 在解析期就做文本布局（tree/text.rs convert
    // → layout_text + flatten），布局失败整个 `<text>` 节点被静默丢弃。
    // 库里没有的族不能只落系统字体——frame 渲染/resolve 都在 `scope_font_db`
    // 作用域内（pipeline/frame.rs），inline svg 必须借它看见文档 @font-face
    // （frame-md 手写标注 'Just Another Hand' 消失的根因）。作用域缺席时
    // （img 语义 parse_img、探测直调）回系统扫描：浏览器里 `<img>` svg
    // 本就隔离文档字体，系统字体是那边的正确口径。
    let scoped = crate::text::script_font_db();
    if text.contains("<text") || text.contains(":text") {
        opt.fontdb = if scoped.is_empty() {
            system_font_db()
        } else {
            usvg_db_of(&scoped)
        };
    }
    // 永不失败的 select_font：fork usvg 对族全 miss 丢整个 `<text>` 节点
    // （fonts_cache 无 entry → span 跳过，per-char fallback 根本不触发）。
    // default 查询 miss 后按浏览器口径补：栈内 generic 按声明序 → 注册
    // sans → 任一 face。Linear 流反正用 core 文本栈重排（svg_text 模块），
    // 这里只为布局存活与 flatten 产物正确。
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
    // 浏览器语义:`width="0" height="0"` 的根 svg 是合法的 defs 容器
    // (hyperframes 语料用它收集 filter defs)。usvg 拒绝非正尺寸——根标签
    // 宽高为 0 时按 1px 占位重试;显示面积由布局盒(0)驱动,树只承载
    // defs/path 引用。
    usvg::Tree::from_str(&patch_zero_size_root(text), &opt).ok()
}

/// 预读交回的编码字节 → usvg image kind。字节格式由魔数判定；文本形态
/// 按嵌套 svg 解析（SVG 规范：嵌套文档忽略其外部引用）。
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

/// 根 `<svg …>` 标签里 width/height 为 0 时替换为 1(引号双形态)。其余
/// 原样返回——重试只发生在首次解析失败之后,不影响正常形态。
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

/// 解析宿主交回的文档（markup + 外部引用字节）。缓存由
/// [`crate::svg_asset::SvgDocument`] 持有。
pub(crate) fn parse_document(
    markup: &str,
    hrefs: &HashMap<String, Arc<[u8]>>,
) -> Option<usvg::Tree> {
    parse_tree(markup, hrefs)
}

/// 解析内联 svg markup 并按内容哈希缓存。内联串没有文件语义：无
/// 外部引用（lucide/react 图标是自包含的）。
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

/// 把 style 属性里的 CSS 语法 `transform` 折成 SVG 1.1 属性语法。
///
/// usvg 的 transform 解析器只认 SVG 语法（无单位、无 `translate3d`），而
/// 脚本（gsap CSSPlugin）写进 style 的是 CSS 语法
/// （`translate(6597px, 904.5px) scale(1.03, 1.03)`）。不折算时 usvg 解析
/// 失败、整个 transform 被丢掉，元素落回用户坐标原点——codex `#send`
/// 的脉冲帧（`svgOrigin` 补间）里整组按钮跑到画布外消失。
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
            // SVG 1.1 属性语法表达不了 3D 与百分比平移，按 2D 投影丢弃。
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

/// svg 的 intrinsic 渲染尺寸（`tree.size()`，width/height/viewBox 归一后的
/// 画布尺寸；resvg CLI 输出 PNG 用同一尺寸）。
pub fn tree_size(tree: &usvg::Tree) -> (f32, f32) {
    let s = tree.size();
    (s.width(), s.height())
}

// ---------------------------------------------------------------------------
// 发射入口
// ---------------------------------------------------------------------------

/// 把整棵树画进 `builder`，视口映射到 `dst`（元素盒子，画布坐标）。
///
/// usvg 已把根 viewBox→viewport 的映射（含 preserveAspectRatio）编码进根
/// group 的 `abs_transform`，所以这里只做 tree.size()→dst 的盒子缩放。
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
    // svg 元素自身是视口：内容裁在盒子里（UA 样式的 overflow:hidden 语义）。
    // 作者显式 `overflow: visible` 时不裁（codex 的 `#typed` 层把 viewBox
    // 外的字形露在盒外）。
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

/// CTM 前乘 + 同步发出 Concat。DrawOp::Concat 的执行端按**列主序**读
/// （replay: `new_all(m0, m3, m6, m1, m4, m7, m2, m5, m8)`），与
/// ShaderSpec local_matrix 的行主序约定不同，见 executor/paint.rs。
fn concat(builder: &mut DrawOpBuilder, state: &mut EmitState, t: Transform) {
    state.ts = state.ts.pre_concat(t);
    builder.push(DrawOp::Concat {
        matrix: [t.sx, t.ky, 0.0, t.kx, t.sy, 0.0, t.tx, t.ty, 1.0],
    });
}

// ---------------------------------------------------------------------------
// 组与节点遍历（参考 resvg render.rs）
// ---------------------------------------------------------------------------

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
            // Linear 流走 core 文本栈（cosmic-text shaping + 本模块 SVG
            // 定位语义）；竖排/textPath 回退 usvg 布局（svg_text 模块）。
            svg_text::render_text(builder, state, text);
        }
    }
}

/// clipPath 的有效子形状数（resvg clip.rs draw_children 的同类集合：
/// Path/Text/Group；Image 等忽略）。Text 按展开后的 glyph 数计——多字形
/// 是 union 语义，必须走 mask 化路径（逐个 ClipPath 求交会剪成空集）。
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
    // 多子形状的 clipPath 转 mask（见 emit_clip）需要层载体（DstIn 挂在
    // SaveLayer 上），非隔离组此时也要走隔离路径。
    let mask_clip = group
        .clip_path()
        .is_some_and(|c| clip_shape_count(c.root()) > 1);
    // Save 先于组矩阵落盘：执行端 Restore 回滚到进组前的 CTM。若 Save 晚于
    // Concat，Restore 只能恢复到组矩阵生效后，矩阵会泄漏给后续兄弟
    // （use x=60 的兄弟叠加成 y=120→180 出界的实例教训）。隔离组的
    // SaveLayer 也一样隐含 save，必须吃在 Concat 前面。
    builder.push(DrawOp::Save);
    concat(builder, state, group.transform());

    if !group.should_isolate() && !mask_clip {
        // 非隔离组：clip 是唯一需要落盘的状态（几何裁剪，与 resvg 的
        // 隔离层路径相比少一次离屏，结果一致）。
        if let Some(clip) = group.clip_path() {
            emit_clip(builder, state, clip);
        }
        render_nodes(builder, state, group);
        builder.push(DrawOp::Restore);
        state.ts = outer_ts;
        return;
    }

    // 隔离组：SaveLayer{alpha, blend} → clip → mask → 内容 → Restore。
    // resvg 的层序是 内容→filter→clip→mask 后合成。无 filter 时 clip/mask
    // 在层内作用于内容（等价）。有 filter 时 clip/mask 必须作用于 filter
    // **输出**：filter 挂内层、clip/mask 留外层——clip 是活动状态会裁内层
    // 合成结果，mask 的 DstIn 在外层 Restore 时罩 filter 输出；组 blend/
    // 透明度也留外层（resvg 在最后应用）。
    // 载体 paint 的颜色 alpha 必须是 1：执行端把它当层合成 alpha 用，
    // 组透明度走独立的 `alpha` 字段（SaveLayer 语义见 replay.rs）。
    let mut paint = PaintSpec {
        fill: FillSpec::Solid([0.0, 0.0, 0.0, 1.0]),
        ..PaintSpec::default()
    };
    paint.blend_mode = convert_blend_mode(group.blend_mode());
    // SVG `<filter>`：链随层 paint 下发（层内容 = SourceGraphic）。
    // 多 filter 级联（`url(#a) url(#b)`）：前链输出即后链 SourceGraphic，
    // 后链的 source_crop 裁剪发生在后链入口，与 resvg 逐 filter 区域化
    // 求值一致。任一链挂不上（feImage 子树空等）则整组不挂 filter（同单链）。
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
            emit_mask(builder, state, mask);
        }
        let filter_id = builder.intern_paint(fpaint);
        builder.push(DrawOp::SaveLayer {
            bounds: None,
            paint: Some(filter_id),
            alpha: 1.0,
            backdrop: false,
        });
        render_nodes(builder, state, group);
        // 三个栈帧各弹一次：内外两层 + 组自身的 Save。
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
            emit_mask(builder, state, mask);
        }
        render_nodes(builder, state, group);
        // 两个栈帧各弹一次：SaveLayer 隐含 save，组自身的 Save 也要配平——
        // 少发一个会让组矩阵与 clip 泄漏给后续兄弟（nested-svg stroke 框被
        // 平移 (50,50) 的实例教训）。
        builder.push(DrawOp::Restore);
        builder.push(DrawOp::Restore);
    }
    state.ts = outer_ts;
}

// ---------------------------------------------------------------------------
// clip（形状遮罩 → ClipPath）
// ---------------------------------------------------------------------------

/// `<mask>` 的 emit：内容子树（user space，与使用处同系）+ kind + region
/// 随 `MaskClip` 下发；嵌套 mask（mask.mask()）展开为串联的多个 MaskClip
/// （resvg mask.rs：region 剪内容 → 内层 mask → type 混合，串联求交等价）。
fn emit_mask(builder: &mut DrawOpBuilder, state: &mut EmitState, mask: &usvg::Mask) {
    // mask 有内容才有遮罩意义；空 root 是"整元素遮没"（resvg 同），
    // 用空 clip 表达。空剪在 clip 坐标系之外也成立。
    if mask.root().children().is_empty() {
        emit_empty_clip(builder);
        return;
    }
    let subtree = builder
        .record_subtree(|b| {
            // mask 内容是 user space 坐标：子树从恒等开始，执行端离屏时
            // 会套当时的组 CTM（与 DrawPath 同一坐标系约定）。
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
        emit_mask(builder, state, inner);
    }
}

/// 把 clipPath 的形状逐个 `ClipPath`（求交）。子形状保留各自 fill-rule；
/// clip 内 stroke 无效、paint 颜色无关（resvg clip.rs 同语义）。
///
/// ClipPath 是活动 canvas 状态（Save/Restore 会把它一起弹掉），所以这里
/// 不用 Save 保护矩阵：先 concat clip.transform 供形状定标，ClipPath 落盘
/// （执行端按设备空间记录）后再 concat 逆矩阵把 CTM 抵消回去。
fn emit_clip(builder: &mut DrawOpBuilder, state: &mut EmitState, clip: &usvg::ClipPath) {
    let t = clip.transform();
    concat(builder, state, t);
    // 多子形状：SVG 语义是子形状 union（clip-rule 只管单个形状内部的
    // 自交），ClipPath op 串联是求交，表达不了——转 MaskClip(kind=alpha)。
    // resvg clip.rs 正是子形状以 Clear 擦同一张 coverage 后 apply_mask，
    // 与 mask 的 DstIn 管线同源位对齐。子形状 fill 默认黑（alpha=1），
    // alpha 直取即 coverage。单子形状仍走 ClipPath op（shapes/structure
    // 已对齐的边缘量化不受影响）。
    if clip_shape_count(clip.root()) > 1 {
        emit_clip_as_mask(builder, clip);
    } else if emit_clip_shapes(builder, state, clip.root()) == 0 {
        // clipPath 无有效子形状（invisible/空）：剪掉一切（resvg 同语义）。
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

/// 多子形状 clipPath → MaskClip：内容子树（user space）+ alpha 折算 +
/// region（子树 bbox 外扩 AA 裙边；coverage 实际形状由子树渲染决定）。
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
    // 空 bbox = 全剪（mask_push_tiny 的退化 region → 全 0 coverage）。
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

/// clip 内容只消费形状：走执行端 current_path（BeginPath+Path+ClipPath）。
/// 返回发出的形状数：0 表示 clipPath 无有效子形状（invisible/空），
/// 语义是剪掉一切（resvg 同：空 clip 覆盖图为全透明），调用方须补空剪。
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
                // usvg 已把 clip-rule 折进子形状的 fill.rule（resvg 同源）。
                builder.push(DrawOp::ClipPath {
                    anti_alias: true,
                    fill_type: fill_type(path.fill().map(|f| f.rule())),
                });
            }
            usvg::Node::Group(group) => {
                let outer = state.ts;
                let gt = group.transform();
                concat(builder, state, gt);
                // 带组属性的 clip 子形状（如 clip-path）被 usvg 包成组
                // （converter.rs convert_group）：先发内层 clip 再递归形状
                // ——ClipPath 全是 Intersect，与 resvg 的「子内容离屏套
                // 内层 clip 再合回」等价。
                if let Some(inner) = group.clip_path() {
                    emit_clip(builder, state, inner);
                }
                emitted += emit_clip_shapes(builder, state, group);
                // 逆矩阵必须落盘：ClipPath 是设备空间记录，组变换泄漏进
                // CTM 会缩放/旋转后续子形状的 clip（with-transform 实例）。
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

/// 全剪 clip：0×0 矩形（任何区域与它求交为空）。tiny 覆盖图路径与 skia
/// 空路径 clip 都符合「剪掉一切」语义。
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

// ---------------------------------------------------------------------------
// path 绘制（参考 resvg path.rs）
// ---------------------------------------------------------------------------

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
    // `<pattern>` 填充不走 PaintSpec（paint 是 intern 表，塞不下子树引用），
    // 用专用 FillPattern/StrokePattern op：tile 内容录成 picture recording。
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
    // 水平/垂直线段无法填充（resvg 同规则跳过）。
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
    // stroke pattern 的描边样式（width/cap/join/miter），与 stroke_paint
    // 同规则；opacity 取 stroke 不透明度（与 resvg stroke pattern 同源）。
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

/// `<pattern>` 填充/描边的 emit：tile 内容录成 picture recording（subtree），
/// 元数据（user space 归一后的 tile rect / patternTransform（含
/// transform-origin）/ opacity）随 op 下发。usvg 已把 units /
/// contentUnits / viewBox 全部折算进 rect 与 root（user space），引擎侧
/// 只需补运行时的 CTM 缩放（resvg render_pattern_pixmap 同式）。
/// `stroke` 为 `Some` 时发 StrokePattern（描边样式随 op 内联）。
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
            // tile 内容从 pattern 内容空间原点开始画（引擎离屏时再叠
            // scale(sx,sy)），子树 emit 不继承外层 CTM。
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
    // asAffine 序（tiny 0.12 from_row 对接序）：[sx ky kx sy tx ty]。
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

/// tiny-skia path 段 → PathOp。所有段都是绝对坐标（usvg 归一）。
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

/// 填充 paint；无 fill 或渐变缺 stop 时返回 None。
fn fill_paint(path: &usvg::Path, aa: bool) -> Option<PaintSpec> {
    fill_paint_of(path.fill()?, aa)
}

/// `usvg::Fill` → paint（text glyph 与 path 共用）。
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

/// `usvg::Stroke` → paint（text glyph 与 path 共用）。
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

/// paint → FillSpec。Pattern 是 P2 缺口（PLAN §3），返回 None 跳过该 paint。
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
                // SVG/resvg 插值在 unpremul 空间（与浏览器 CSS 渐变相反）。
                interpolate_premul: false,
            }))
        }
        usvg::Paint::RadialGradient(rg) => {
            let (stops, colors) = gradient_stops(rg.stops(), opacity)?;
            // 焦点圆 (fx, fy, fr)：usvg 已把缺省 fx/fy 归一化为 cx/cy、
            // fr 归一化为 0，与 cx/cy/r 同值时按普通 radial 处理。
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

/// tiny-skia Transform → ShaderSpec local_matrix（行主序直通，
/// executor/paint.rs 的 skia_matrix_from_row_major 按参数序展开）。
/// 单位阵返回 None 省一次换算。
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

// ---------------------------------------------------------------------------
// filter（P4：`<filter>` primitive 链 → FilterChainSpec）
// ---------------------------------------------------------------------------

/// `<filter>` → 扁平 primitive 表。`result` 名映射成下标随 `FilterInput::Prim`
/// 引用；usvg 解析器已把缺省 `in` 与悬空引用归一化为前驱 result，树里到达的
/// `Reference` 全部可解析（查不到时按规范兜底 SourceGraphic）。feImage 需要
/// 子树光栅化合成，首版整个 filter 降级返回 None（同未挂，无回归）。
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
                // 规范回退：无前驱用 SourceGraphic，否则前一个 primitive。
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
                // usvg 不暴露 kernelUnitLength（resvg 忽略之），恒 1。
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
                // feImage：引用子树独立成根（usvg 已把内/外链统一转换），按
                // 恒等 TS 录制（内容坐标 = 文档 user space，同 mask 子树约定；
                // 执行端离屏时不再套组 CTM，而是平移 -region.xy 像素化）。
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

/// feColorMatrix 四种 `type` 统一展开成 20 值行主序矩阵（Saturate/HueRotate/
/// LuminanceToAlpha 用 SVG 规范公式预展开，engine 只吃 Matrix 一种）。
fn color_matrix_values(kind: &usvg::filter::ColorMatrixKind) -> [f32; 20] {
    match kind {
        usvg::filter::ColorMatrixKind::Matrix(v) => {
            let mut m = [0.0f32; 20];
            m.copy_from_slice(v);
            m
        }
        usvg::filter::ColorMatrixKind::Saturate(s) => {
            let s = s.get();
            // | 0.213+0.787s  0.715-0.715s  0.072-0.072s 0 0 |
            // | 0.213-0.213s  0.715+0.285s  0.072-0.072s 0 0 |
            // | 0.213-0.213s  0.715-0.715s  0.072+0.928s 0 0 |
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
            // 规范 hueRotate 矩阵。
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
            // resvg 对 None 的语义是不截断；180°（cos=-1）在 skia 侧等价。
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

/// usvg Color + Opacity → 非预乘 [r,g,b,a]（0..1）。
fn rgba(c: usvg::Color, opacity: usvg::Opacity) -> [f32; 4] {
    [
        c.red as f32 / 255.0,
        c.green as f32 / 255.0,
        c.blue as f32 / 255.0,
        opacity.get(),
    ]
}

// ---------------------------------------------------------------------------
// image（参考 resvg image.rs）
// ---------------------------------------------------------------------------

fn render_image(builder: &mut DrawOpBuilder, state: &mut EmitState, image: &usvg::Image) {
    if !image.is_visible() {
        return;
    }
    match image.kind() {
        ImageKind::SVG(tree) => {
            // 嵌套 svg：root transform 已含摆放，直接递归。
            render_group(builder, state, tree.root());
        }
        ImageKind::JPEG(data)
        | ImageKind::PNG(data)
        | ImageKind::GIF(data)
        | ImageKind::WEBP(data) => {
            // Core 是纯协议层：编码字节原样进 bytes 表，解码与重采样归
            // engine（与 Static 通道同一分层）。resvg 端同构于
            // render_raster 的 fill_rect((0,0,natural_w,natural_h))，自然
            // 尺寸矩形铺在 image_ts 之后的局部空间，摆位全在 CTM 里。
            let data = builder.intern_bytes(data);
            let size = image.size();
            builder.push(DrawOp::ImageRect {
                image: ImageRef::Encoded { data },
                src: None,
                dst: Rect4 {
                    x: 0.0,
                    y: 0.0,
                    width: size.width() as f32,
                    height: size.height() as f32,
                },
                paint: None,
            });
        }
    }
}
