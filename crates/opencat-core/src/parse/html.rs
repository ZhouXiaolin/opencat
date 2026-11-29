//! HTML 前端（docs/html-align/DESIGN.md）：html5ever 解析 hyperframes
//! .html 工程，降级成 DomElement 种子 + 侧通道（css/scripts/links/meta）。
//!
//! core 把标准 HTML 文本解析成 `DomElement` 种子；HyperFrames 私有属性的
//! 词汇与解释集中在 `parse::hyperframes`。种子 JSON 交给 JS realm 物化成
//! 带 DOM API 的元素面，页面 `<script>` 在其上动态建 DOM，最终树由
//! `parse::extract` 装配。core 是确定性视频渲染器，不是浏览器内核。
//!
//! 降级规则（批次 A 语料近似，详见 DESIGN.md §文本降级）：
//! - 仅文本子节点 → 该元素直接承载 text（P/Span 按 UA 标签映射）；
//! - 混合内容 → 文本 run 包成合成 P（连续 run 合并）；
//! - 空白按 CSS 折叠语义压成单空格（`<pre>` 与 pre 类内联样式例外）。

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use anyhow::Result;
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::tree_builder::{
    ElemName, ElementFlags, NextParserState, NodeOrText, QuirksMode, TreeSink,
};
use html5ever::{Attribute, LocalName, Namespace, ParseOpts, QualName, parse_document};
use serde_json::{Value, json};

use crate::parse::dom::{CssNodeInfo, DomElement};
use crate::parse::hyperframes;

/// 页面 `<script>`：外链（src 相对工程根或远程 URL）或内联文本。
#[derive(Debug, Clone)]
pub struct HtmlScript {
    pub src: Option<String>,
    pub inline: Option<String>,
    /// 该脚本所属 composition 在全局时间轴上的起点（秒）。顶层文档为 0；
    /// 嵌套 composition 的脚本用它把主时间换成局部时间再驱动自己的
    /// timeline（engine 按段 seek，见 build_html_driver）。
    pub start: f64,
    /// `<script type="module">`：engine 端走模块图 BFS + oxc 降级装载
    /// （见 build_html_driver），不进 classic driver body。
    pub module: bool,
}

/// `<link>` 侧通道：stylesheet 的 href 交网络层，其余忽略。
#[derive(Debug, Clone)]
pub struct HtmlLink {
    pub rel: String,
    pub href: String,
}

/// HyperFrames 组合宿主：host 元素 id → 子工程文件路径。
#[derive(Debug, Clone)]
pub struct CompositionHost {
    pub id: String,
    pub src: String,
}

/// 一份 .html 的解析产物。
#[derive(Debug, Clone, Default)]
pub struct HtmlDocument {
    /// `{width,height,fps,duration}`（HyperFrames 合成尺寸/时长，含默认）。
    pub meta: Value,
    pub root: Option<DomElement>,
    /// `<style>` 文本按文档序拼接（head 与 body 内联均收）。
    pub css_text: String,
    pub scripts: Vec<HtmlScript>,
    pub links: Vec<HtmlLink>,
    /// `<script type="importmap">` 的 JSON 原文（取最后一个，浏览器语义：
    /// 多个 importmap 后者覆盖前者——这里语料只有一个，原文级合并不做）。
    pub import_map: Option<String>,
    /// `<head>` 内 `<meta>` 的属性对（文档序）。head 不产树节点，但
    /// document.head 的查询面要能看到 meta（`meta[name="theme-color"]`）。
    pub head_meta: Vec<Vec<(String, String)>>,
    pub composition_hosts: Vec<CompositionHost>,
    /// 元素 id → 协议属性（含根与嵌套宿主）。属性的唯一表示在扩展层
    /// （`parse::hyperframes::ElementProtocol`）。
    pub protos: HashMap<String, hyperframes::ElementProtocol>,
    /// `::before`/`::after` 伪元素规则（从 css_text 抽出，见
    /// [`extract_pseudo_rules`]）。dom 构建期对命中的宿主元素合成伪节点。
    pub pseudo_rules: Vec<PseudoRuleRaw>,
    /// 撞车改写的作者 id → 树内 id（只在嵌套子文档非空）。engine 拿它同步
    /// 子文档脚本文本里的 `#id` 选择器。
    pub id_renames: HashMap<String, String>,
}

// ── sink 层：html5ever TreeSink 的最小 Rc 树 ─────────────────────────

#[derive(Debug)]
enum SinkData {
    Document,
    Text(String),
    Comment,
    Element {
        name: QualName,
        attrs: Vec<Attribute>,
        /// `<template>`：内容根单独持有（get_template_contents 语义）。
        template_contents: Option<Handle>,
    },
}

#[derive(Debug)]
struct SinkNode {
    data: SinkData,
    children: Vec<Handle>,
    parent: Option<std::rc::Weak<RefCell<SinkNode>>>,
}

type Handle = Rc<RefCell<SinkNode>>;

/// [`TreeSink::ElemName`] 的 owned 载体：RefCell 借用跨不出调用帧，这里
/// 按值克隆 (ns, local)（Atom 克隆是引用计数）。
#[derive(Debug)]
struct OwnedElemName {
    ns: Namespace,
    local: LocalName,
}

impl ElemName for OwnedElemName {
    fn ns(&self) -> &Namespace {
        &self.ns
    }
    fn local_name(&self) -> &LocalName {
        &self.local
    }
}

fn sink_element(name: QualName, attrs: Vec<Attribute>, flags: ElementFlags) -> Handle {
    Rc::new(RefCell::new(SinkNode {
        data: SinkData::Element {
            template_contents: flags.template.then(|| {
                Rc::new(RefCell::new(SinkNode {
                    data: SinkData::Document,
                    children: Vec::new(),
                    parent: None,
                }))
            }),
            name,
            attrs,
        },
        children: Vec::new(),
        parent: None,
    }))
}

struct OpenCtHtmlSink {
    document: Handle,
}

impl TreeSink for OpenCtHtmlSink {
    type Handle = Handle;
    type Output = Handle;
    type ElemName<'a> = OwnedElemName;

    fn finish(self) -> Handle {
        self.document
    }

    fn parse_error(&self, msg: std::borrow::Cow<'static, str>) {
        log::debug!("html: 解析器恢复性报错（按规范容错继续）：{msg}");
    }

    fn get_document(&self) -> Handle {
        self.document.clone()
    }

    fn elem_name<'a>(&'a self, target: &'a Handle) -> OwnedElemName {
        let node = target.borrow();
        match &node.data {
            SinkData::Element { name, .. } => OwnedElemName {
                ns: name.ns.clone(),
                local: name.local.clone(),
            },
            _ => OwnedElemName {
                ns: Namespace::from("http://www.w3.org/1999/xhtml"),
                local: LocalName::from(""),
            },
        }
    }

    fn create_element(&self, name: QualName, attrs: Vec<Attribute>, flags: ElementFlags) -> Handle {
        sink_element(name, attrs, flags)
    }

    fn create_comment(&self, _text: StrTendril) -> Handle {
        Rc::new(RefCell::new(SinkNode {
            data: SinkData::Comment,
            children: Vec::new(),
            parent: None,
        }))
    }

    fn create_pi(&self, _target: StrTendril, _data: StrTendril) -> Handle {
        self.create_comment("".into())
    }

    fn append(&self, parent: &Handle, child: NodeOrText<Handle>) {
        match child {
            NodeOrText::AppendNode(node) => {
                node.borrow_mut().parent = Some(Rc::downgrade(parent));
                parent.borrow_mut().children.push(node);
            }
            NodeOrText::AppendText(text) => {
                append_text(parent, &text);
            }
        }
    }

    fn append_based_on_parent_node(
        &self,
        element: &Handle,
        prev_element: &Handle,
        child: NodeOrText<Handle>,
    ) {
        // foster parenting 通路：element 有父则插它前面，否则落 prev_element。
        let has_parent = element
            .borrow()
            .parent
            .as_ref()
            .and_then(std::rc::Weak::upgrade)
            .is_some();
        if has_parent {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(
        &self,
        _name: StrTendril,
        _public_id: StrTendril,
        _system_id: StrTendril,
    ) {
    }

    fn get_template_contents(&self, target: &Handle) -> Handle {
        let node = target.borrow();
        match &node.data {
            SinkData::Element {
                template_contents: Some(frag),
                ..
            } => frag.clone(),
            _ => target.clone(),
        }
    }

    fn same_node(&self, x: &Handle, y: &Handle) -> bool {
        Rc::ptr_eq(x, y)
    }

    fn set_quirks_mode(&self, _mode: QuirksMode) {}

    fn append_before_sibling(&self, sibling: &Handle, new_node: NodeOrText<Handle>) {
        let parent = sibling
            .borrow()
            .parent
            .as_ref()
            .and_then(std::rc::Weak::upgrade);
        let Some(parent) = parent else {
            // 兄弟无父（document 顶层的稀少路径）：按 append 到 document。
            self.append(&self.document.clone(), new_node);
            return;
        };
        let index = parent
            .borrow()
            .children
            .iter()
            .position(|c| Rc::ptr_eq(c, sibling));
        let Some(index) = index else {
            self.append(&parent, new_node);
            return;
        };
        match new_node {
            NodeOrText::AppendNode(node) => {
                node.borrow_mut().parent = Some(Rc::downgrade(&parent));
                parent.borrow_mut().children.insert(index, node);
            }
            NodeOrText::AppendText(text) => {
                // 与 append 同一合并语义：前一个兄弟是文本则续写。
                let merged = index > 0 && {
                    let mut guard = parent.borrow_mut();
                    match guard.children.get_mut(index - 1) {
                        Some(prev) => {
                            let mut prev_ref = prev.borrow_mut();
                            match &mut prev_ref.data {
                                SinkData::Text(slot) => {
                                    slot.push_str(&text);
                                    true
                                }
                                _ => false,
                            }
                        }
                        None => false,
                    }
                };
                if !merged {
                    let node = Rc::new(RefCell::new(SinkNode {
                        data: SinkData::Text(text.to_string()),
                        children: Vec::new(),
                        parent: Some(Rc::downgrade(&parent)),
                    }));
                    parent.borrow_mut().children.insert(index, node);
                }
            }
        }
    }

    fn add_attrs_if_missing(&self, target: &Handle, attrs: Vec<Attribute>) {
        let mut node = target.borrow_mut();
        let SinkData::Element { attrs: slot, .. } = &mut node.data else {
            return;
        };
        for attr in attrs {
            let key = attr.name.local.clone();
            if slot.iter().any(|a| a.name.local == key) {
                continue;
            }
            slot.push(attr);
        }
    }

    fn remove_from_parent(&self, target: &Handle) {
        let parent = target
            .borrow()
            .parent
            .as_ref()
            .and_then(std::rc::Weak::upgrade);
        if let Some(parent) = parent {
            parent
                .borrow_mut()
                .children
                .retain(|c| !Rc::ptr_eq(c, target));
            target.borrow_mut().parent = None;
        }
    }

    fn reparent_children(&self, node: &Handle, new_parent: &Handle) {
        let kids = std::mem::take(&mut node.borrow_mut().children);
        for kid in kids {
            kid.borrow_mut().parent = Some(Rc::downgrade(new_parent));
            new_parent.borrow_mut().children.push(kid);
        }
    }

    fn complete_script(&self, _node: &Handle) -> NextParserState {
        NextParserState::Continue
    }
}

fn append_text(parent: &Handle, text: &str) {
    let merged = {
        let mut guard = parent.borrow_mut();
        match guard.children.last_mut() {
            Some(last) => {
                let mut last_ref = last.borrow_mut();
                match &mut last_ref.data {
                    SinkData::Text(slot) => {
                        slot.push_str(text);
                        true
                    }
                    _ => false,
                }
            }
            None => false,
        }
    };
    if !merged {
        let node = Rc::new(RefCell::new(SinkNode {
            data: SinkData::Text(text.to_string()),
            children: Vec::new(),
            parent: Some(Rc::downgrade(parent)),
        }));
        parent.borrow_mut().children.push(node);
    }
}

// ── 降级层：sink 树 → DomElement 种子 ────────────────────────────────

/// 属性便捷视图（重复属性取首个，与浏览器一致）。
struct Attrs<'a> {
    items: &'a [Attribute],
}

impl Attrs<'_> {
    fn get(&self, name: &str) -> Option<&str> {
        self.items
            .iter()
            .find(|a| &*a.name.local == name)
            .map(|a| &*a.value)
    }
    fn f64(&self, name: &str) -> Option<f64> {
        self.get(name).and_then(|v| v.trim().parse().ok())
    }
    /// 全量属性（文档序）：属性选择器的匹配输入。
    fn pairs(&self) -> Vec<(String, String)> {
        self.items
            .iter()
            .map(|a| (a.name.local.to_string(), a.value.to_string()))
            .collect()
    }
}

/// 标准层只提供原始属性；协议语义（哪些属性、怎么解释）归扩展层。
impl hyperframes::AttrSource for Attrs<'_> {
    fn attr(&self, name: &str) -> Option<&str> {
        self.get(name)
    }
}

fn is_pre_tag(tag: &str) -> bool {
    matches!(tag, "pre" | "listing" | "textarea" | "plaintext")
}

fn has_pre_inline_style(style: Option<&str>) -> bool {
    style.is_some_and(|s| {
        let lower = s.to_ascii_lowercase();
        lower.split(';').any(|decl| {
            let Some((prop, value)) = decl.split_once(':') else {
                return false;
            };
            prop.trim() == "white-space" && value.trim().trim_start_matches('-').starts_with("pre")
        })
    })
}

/// CSS 折叠语义近似：连续空白序列 → 单空格；纯空白输入产出空串。
/// `keep`（pre 语境）原样保留。
fn collapse_ws(text: &str, keep: bool) -> String {
    if keep {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut pending_ws = false;
    for ch in text.chars() {
        // U+00A0（&nbsp;）是不可折叠空格：浏览器把它渲染成一个空格字形，
        // k3 的逐字 span 正用它占位，不能当空白折叠掉。
        if ch.is_whitespace() && ch != '\u{a0}' {
            pending_ws = !out.is_empty();
            continue;
        }
        if pending_ws {
            out.push(' ');
            pending_ws = false;
        }
        out.push(ch);
    }
    out
}

/// 降级过程中的子项。
enum Lowered {
    Element(DomElement),
    /// 文本 run（原始空白保留，折叠/裁剪在组装时按语境做）。
    TextRun(String),
    /// `<br>` 硬断点。
    Break,
}

const SKIP_TAGS: &[&str] = &["meta", "title", "head", "base", "noscript", "template"];
const CONTAINER_TAGS: &[&str] = &[
    "div",
    "section",
    "main",
    "header",
    "footer",
    "aside",
    "nav",
    "article",
    "figure",
    "figcaption",
    "ul",
    "ol",
    "li",
    "table",
    "thead",
    "tbody",
    "tr",
    "td",
    "th",
    "button",
    "form",
    "label",
    "a",
    "blockquote",
    "hr",
    "body",
    "html",
];

/// 文本承载标签 → CSS 层叠的 ua_tag。
fn text_bearing_tag(tag: &str) -> Option<&'static str> {
    const TAGS: &[&str] = &[
        "p", "h1", "h2", "h3", "h4", "h5", "h6", "span", "b", "strong", "i", "em", "u", "small",
        "mark", "code",
    ];
    TAGS.iter().find(|t| **t == tag).copied()
}

fn block_level_tag(tag: &str) -> bool {
    matches!(tag, "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
}

fn is_http_url(src: &str) -> bool {
    src.starts_with("http://")
        || src.starts_with("https://")
        || src.starts_with("data:")
        || src.starts_with("blob:")
}

struct LoweringState {
    synthetic: usize,
    /// 合成 id 前缀：嵌套 composition 的子文档用它避开宿主的 id 命名空间。
    id_prefix: String,
    /// 预扫描定死的改写集：与宿主已占 id 撞车的作者 id（子文档才有内容）。
    /// 命中者整文档一致改写成 `{id_prefix}{id}`——树内、CSS 选择器同步。
    rewrite_ids: HashSet<String>,
    /// 实际发生的改名（作者 id → 树内 id，首个分配为准）。子文档脚本文本
    /// 的 `#id` 选择器按它同步（engine `splice_nested_hosts` 消费）。
    renames: HashMap<String, String>,
    used_ids: HashSet<String>,
    hosts: Vec<CompositionHost>,
    protos: HashMap<String, hyperframes::ElementProtocol>,
    css_chunks: Vec<String>,
    scripts: Vec<HtmlScript>,
    links: Vec<HtmlLink>,
    /// `<script type="importmap">` 的 JSON 原文。
    import_map: Option<String>,
}

/// 文档里 `id="…"` 形态的作者 id 收集（预扫描输入：子文档全文）。
fn scan_authored_ids(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(pos) = rest.find("id=") {
        let after = &rest[pos + 3..];
        let bytes = after.as_bytes();
        let quote = match bytes.first() {
            Some(b @ (b'"' | b'\'')) => *b,
            _ => {
                rest = after;
                continue;
            }
        };
        let Some(end) = after[1..].find(quote as char) else {
            break;
        };
        let id = after[1..][..end].trim().to_string();
        if !id.is_empty() {
            out.push(id);
        }
        rest = &after[end + 1..];
    }
    out
}

impl LoweringState {
    fn assign_id(&mut self, authored: Option<&str>) -> String {
        if let Some(id) = authored.map(str::trim).filter(|s| !s.is_empty()) {
            // 嵌套 composition：预扫描撞车的作者 id 整文档一致改写成
            // `{prefix}{id}`（`id_prefix` 只在子文档非空，宿主文档零行为
            // 变化）。见 `parse_html_prefixed_excluded` 的文档注释。
            let final_id = if self.rewrite_ids.contains(id) {
                let mut candidate = format!("{}{}", self.id_prefix, id);
                let mut n = 1;
                while self.used_ids.contains(&candidate) {
                    candidate = format!("{}{}-{}", self.id_prefix, id, n);
                    n += 1;
                }
                self.renames
                    .entry(id.to_string())
                    .or_insert(candidate.clone());
                candidate
            } else {
                id.to_string()
            };
            if self.used_ids.insert(final_id.clone()) {
                return final_id;
            }
        }
        loop {
            self.synthetic += 1;
            let id = format!("{}hf-{}", self.id_prefix, self.synthetic);
            if self.used_ids.insert(id.clone()) {
                return id;
            }
        }
    }

    fn record_proto(&mut self, id: &str, view: &Attrs<'_>) {
        // 协议属性的读法只有一处（扩展层）：标准层不认识 hyperframes 词汇。
        let proto = hyperframes::ElementProtocol::read(view);
        if let Some(src) = proto.composition_src.clone() {
            self.hosts.push(CompositionHost {
                id: id.to_string(),
                src,
            });
        }
        self.protos.insert(id.to_string(), proto);
    }
}

/// 解析整份文档。`fps_default` 是 data-fps 缺席时的合成帧率。
pub fn parse_html(input: &str, fps_default: i32) -> Result<HtmlDocument> {
    parse_html_prefixed(input, fps_default, "")
}

/// 同 [`parse_html`]，但合成 id（`hf-N`/`hf-root`）带 `id_prefix`。
///
/// 嵌套 composition 会把子文档的树挂进宿主文档，两棵树共用一个 id 命名空间；
/// 每个文档的合成计数都从 1 开始，直接拼接会撞 id。作者 id 不受影响
/// （子文档脚本仍按原 id 查询自己的子树）。
pub fn parse_html_prefixed(input: &str, fps_default: i32, id_prefix: &str) -> Result<HtmlDocument> {
    parse_html_prefixed_excluded(input, fps_default, id_prefix, &Default::default())
}

/// 同 [`parse_html_prefixed`]，外加宿主侧已占 id 集：子文档里与已占集撞车
/// 的作者 id **整文档一致**改写成 `{id_prefix}{id}`——树内 id、CSS 文本里的
/// id 选择器（`#foo`）同步改写，子文档脚本的查询面按 composition 根收窄、
/// 查的是树内 face，语义不变。改写集在解析前预扫描定死（作者 id ∩ taken），
/// 分配顺序与单文档解析逐位一致；正常工程（无撞车）零改写、零行为变化。
///
/// 文档内重复的作者 id（原逻辑直接合成兜底）保持原语义。
pub fn parse_html_prefixed_excluded(
    input: &str,
    fps_default: i32,
    id_prefix: &str,
    taken: &std::collections::HashSet<String>,
) -> Result<HtmlDocument> {
    // 预扫描：标记里 `id="x"` 形态的作者 id ∩ taken → 改写集（CSS 的
    // `#x` 选择器在 css_text 出口统一改写，扫描不依赖顺序）。
    let rewrite: HashSet<String> = if id_prefix.is_empty() || taken.is_empty() {
        HashSet::new()
    } else {
        scan_authored_ids(input)
            .into_iter()
            .filter(|id| taken.contains(id))
            .collect()
    };

    let sink = OpenCtHtmlSink {
        document: Rc::new(RefCell::new(SinkNode {
            data: SinkData::Document,
            children: Vec::new(),
            parent: None,
        })),
    };
    let document = parse_document(sink, ParseOpts::default()).one(input);

    let mut state = LoweringState {
        synthetic: 0,
        id_prefix: id_prefix.to_string(),
        rewrite_ids: rewrite,
        renames: HashMap::new(),
        used_ids: Default::default(),
        hosts: Vec::new(),
        protos: HashMap::new(),
        css_chunks: Vec::new(),
        scripts: Vec::new(),
        links: Vec::new(),
        import_map: None,
    };

    // document → html → (head, body)。head 走同一 lower_element 通路摘取
    // 侧通道（style/script/link），meta/title 经 SKIP_TAGS 丢弃。
    let doc_children = document.borrow().children.clone();
    let html = doc_children
        .iter()
        .find(|c| tag_of(c).as_deref() == Some("html"));
    let html_kids = html
        .map(|h| h.borrow().children.clone())
        .unwrap_or_else(|| doc_children.clone());

    let mut top: Vec<DomElement> = Vec::new();
    let mut head_meta: Vec<Vec<(String, String)>> = Vec::new();
    for kid in &html_kids {
        match tag_of(kid).as_deref() {
            Some("head") => {
                let kids = kid.borrow().children.clone();
                for k in kids {
                    if tag_of(&k).as_deref() == Some("template") {
                        // 无 body 文档里首个 `<template>` 落 "in head" 插入
                        // 模式（hyperframes 子 composition 就是这种形态）：
                        // 内容按 body 语义展开成顶层树，脚本/样式侧通道
                        // 照常入袋。
                        let items = lower_children(&k, &mut state, false)?;
                        top.extend(assemble_children(items, &mut state, false, false));
                    } else if tag_of(&k).as_deref() == Some("meta") {
                        let node = k.borrow();
                        if let SinkData::Element { attrs, .. } = &node.data {
                            head_meta.push(
                                attrs
                                    .iter()
                                    .map(|a| (a.name.local.to_string(), a.value.to_string()))
                                    .collect(),
                            );
                        }
                    } else {
                        lower_element(&k, &mut state)?;
                    }
                }
            }
            Some("body") => {
                let items = lower_children(kid, &mut state, false)?;
                top.extend(assemble_children(items, &mut state, false, false));
            }
            _ => {
                lower_element(kid, &mut state)?;
            }
        }
    }

    // 根选择：顶层首个带 data-composition-id 的元素；否则合成根包裹全部。
    let root_id = top.iter().find_map(|el| {
        state
            .protos
            .get(el.id())
            .filter(|p| p.composition_id.is_some())
            .map(|_| el.id().to_string())
    });

    let (root, meta) = match root_id {
        Some(id) => {
            let mut root = top
                .iter()
                .find(|el| el.id() == id)
                .cloned()
                .expect("root id 来自同一列表");
            let proto = state.protos.get(&id).cloned().unwrap_or_default();
            // 画布尺寸兜底：data-width/height 烙进根内联样式（浏览器语义里
            // data-* 无样式效果，hyperframes 靠工程 CSS 定根尺寸；这里让根
            // 盒几何独立于工程 CSS 是否完备）。position:relative 让绝对定位
            // 子树锚定根盒（浏览器里锚定视口，几何等价：根在 0,0）。
            if let DomElement::Div {
                style: inline_style,
                ..
            } = &mut root
            {
                if let (Some(w), Some(h)) = (proto.width, proto.height) {
                    let sizing = format!("width:{}px;height:{}px;position:relative", w, h);
                    *inline_style = Some(match inline_style.take() {
                        Some(existing) => format!("{existing};{sizing}"),
                        None => sizing,
                    });
                }
            }
            let meta = json!({
                "width": proto.width.unwrap_or(1920.0) as i64,
                "height": proto.height.unwrap_or(1080.0) as i64,
                "fps": proto.fps.unwrap_or(fps_default as f64) as i64,
                "duration": proto.duration.unwrap_or(3.0),
            });
            // 顶层文档渲染整个 body：根 composition 之外的 body 级兄弟（字幕/
            // 媒体 clip）同样上屏，有兄弟时合成 body 根承载全部。子文档只挂
            // 内层根（hyperframes inlineSubCompositions 同语义）。
            let root = if state.id_prefix.is_empty() && top.len() > 1 {
                let children = top
                    .into_iter()
                    .map(|el| if el.id() == id { root.clone() } else { el })
                    .collect();
                DomElement::Div {
                    id: "hf-root".to_string(),
                    class: None,
                    style: None,
                    duration: None,
                    data_start: None,
                    data_duration: None,
                    ua_tag: None,
                    attrs: Vec::new(),
                    children,
                }
            } else {
                root
            };
            (Some(root), meta)
        }
        None => {
            let root = DomElement::Div {
                id: format!("{}hf-root", state.id_prefix),
                class: None,
                style: None,
                duration: None,
                data_start: None,
                data_duration: None,
                ua_tag: None,
                attrs: Vec::new(),
                children: top,
            };
            let meta = json!({
                "width": 1920,
                "height": 1080,
                "fps": fps_default,
                "duration": 3.0,
            });
            (Some(root), meta)
        }
    };

    // CSS 的 id 选择器（`#foo`）与改写后的树内 id 同步：只在改写集非空的
    // 子文档里发生，宿主文档零开销。匹配词边界——`#foot` 不吃 `#footer`
    // （改写集里的 id 都是完整 token）。
    let css_text = state.css_chunks.join("\n");
    let css_text = rewrite_css_ids(css_text, &state.rewrite_ids, &state.id_prefix);
    // 子文档（带前缀）的文档级裸选择器改指子文档根：hyperframes 挂载子
    // composition 时 `html`/`body`/`:root` 落到 composition 自己的盒，不改
    // 宿主 body（compositionScoping.ts 的 scopeRootSelectors）。宿主文档不动。
    let css_text = match (&root, state.id_prefix.is_empty()) {
        (Some(root), false) => rewrite_document_selectors(css_text, root.id()),
        _ => css_text,
    };
    // 伪元素规则在 css_text 定稿（含子文档 id 改写）后抽取：宿主选择器
    // 与树内 id 一致。命中宿主的伪节点在此**直接合成进树**（::before 首
    // 插 / ::after 尾插，声明走 inline style 通道）——下游 JSON/JSONL/
    // dom/布局/渲染全链按普通 Div 对待，零改动。
    let pseudo_rules = extract_pseudo_rules(&css_text);
    let mut root = root.map(|r| apply_pseudo_rules(r, &pseudo_rules));

    Ok(HtmlDocument {
        meta,
        root,
        css_text,
        pseudo_rules,
        scripts: state.scripts,
        links: state.links,
        import_map: state.import_map,
        head_meta,
        composition_hosts: state.hosts,
        protos: state.protos,
        id_renames: state.renames,
    })
}

/// 递归合成伪元素节点。同宿主同伪类型的多条规则按文档序合并声明
/// （`decls1;decls2`，inline 通道后者胜 = 级联源序语义）。
///
/// host 支持后代（空白）与子代（`>`）组合器：右起 compound 命中元素
/// 自身，其余沿祖先链回溯（`#f4-root .resp ul li::before` 的弹点）。
/// `content` 判定任一命中规则生成盒即合成（`content:none`/缺省的 reset
/// 规则天然不触发）；`content:"文本"` 只按生成空盒处理，文本本身在
/// dom 构建期由 [`crate::parse::dom`] 的伪子盒富化通道补 P 文本子节点。
fn apply_pseudo_rules(el: DomElement, rules: &[PseudoRuleRaw]) -> DomElement {
    fn walk(el: DomElement, rules: &[PseudoRuleRaw], path: &mut Vec<CssNodeInfo>) -> DomElement {
        let DomElement::Div {
            id,
            class,
            style,
            duration,
            data_start,
            data_duration,
            ua_tag,
            attrs,
            children,
        } = el
        else {
            return el;
        };

            let mut children = children;
            if !rules.is_empty() {
                let tag = ua_tag.as_deref().unwrap_or("div");
                let mut decls_before: Vec<String> = Vec::new();
                let mut decls_after: Vec<String> = Vec::new();
                for rule in rules {
                    if !pseudo_host_matches(&rule.host, &id, class.as_deref(), tag, path) {
                        continue;
                    }
                    if !content_generates_box(&rule.decls) {
                        continue;
                    }
                    if rule.pseudo == "::before" {
                        decls_before.push(rule.decls.clone());
                    } else {
                        decls_after.push(rule.decls.clone());
                    }
                }
                let mk = |kind: &str, decls: String| DomElement::Div {
                    id: format!("{id}{kind}"),
                    class: None,
                    style: Some(decls),
                    duration: None,
                    data_start: None,
                    data_duration: None,
                    ua_tag: None,
                    attrs: vec![("data-oc-pseudo".to_string(), kind.to_string())],
                    children: Vec::new(),
                };
                if !decls_before.is_empty() {
                    children.insert(0, mk("::before", decls_before.join(";")));
                }
                if !decls_after.is_empty() {
                    children.push(mk("::after", decls_after.join(";")));
                }
            }

            path.push(CssNodeInfo {
                tag: ua_tag.as_deref().unwrap_or("div").to_string(),
                id: id.clone(),
                classes: class.clone().unwrap_or_default(),
                attrs: Vec::new(),
                is_element: true,
            });
        let children = children.into_iter().map(|c| walk(c, rules, path)).collect();
        path.pop();
        DomElement::Div {
            id,
            class,
            style,
            duration,
            data_start,
            data_duration,
            ua_tag,
            attrs,
            children,
        }
    }
    let mut path = Vec::new();
    walk(el, rules, &mut path)
}

/// 宿主选择器匹配：尾部 compound 命中元素自身，前面的 compound 按组合器
/// 沿 `ancestors`（由外到内）右起回溯。空选择器、悬空组合器不命中。
pub(crate) fn pseudo_host_matches(
    host: &str,
    id: &str,
    class: Option<&str>,
    tag: &str,
    ancestors: &[crate::parse::dom::CssNodeInfo],
) -> bool {
    let host = host.trim();
    if host.is_empty() {
        return false;
    }
    // `>` 归一成独立 token，其余按空白切（`a>b` 与 `a > b` 等价）。
    let norm = host.replace('>', " > ");
    let tokens: Vec<&str> = norm.split_whitespace().collect();
    let Some(last) = tokens.last() else {
        return false;
    };
    if *last == ">" || !compound_matches(last, id, class, tag) {
        return false;
    }
    let mut cursor = ancestors.len();
    let mut i = tokens.len() - 1;
    while i > 0 {
        if tokens[i - 1] == ">" {
            if i < 2 || cursor == 0 {
                return false;
            }
            cursor -= 1;
            let a = &ancestors[cursor];
            if !compound_matches(tokens[i - 2], &a.id, non_empty(&a.classes), &a.tag) {
                return false;
            }
            i -= 2;
        } else {
            let mut found = false;
            while cursor > 0 {
                cursor -= 1;
                let a = &ancestors[cursor];
                if compound_matches(tokens[i - 1], &a.id, non_empty(&a.classes), &a.tag) {
                    found = true;
                    break;
                }
            }
            if !found {
                return false;
            }
            i -= 1;
        }
    }
    true
}

/// 空类串按无类处理（`compound_matches` 的 `None` 语义）。
fn non_empty(classes: &str) -> Option<&str> {
    if classes.is_empty() {
        None
    } else {
        Some(classes)
    }
}

/// 单个 compound（`#id`/`.a.b`/`tag`/`*` 混合）匹配：所有部分必须命中。
fn compound_matches(host: &str, id: &str, class: Option<&str>, tag: &str) -> bool {
    let classes: ahash::HashSet<&str> = class.unwrap_or("").split_whitespace().collect();
    let mut has_part = false;
    let mut rest = host;
    while !rest.is_empty() {
        let matched = match rest.as_bytes()[0] {
            b'*' => {
                rest = &rest[1..];
                has_part = true;
                true
            }
            b'#' => {
                let end = rest[1..]
                    .find(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))
                    .map(|i| i + 1)
                    .unwrap_or(rest.len());
                let hit = &rest[1..end] == id;
                rest = &rest[end..];
                has_part = true;
                hit
            }
            b'.' => {
                let end = rest[1..]
                    .find(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))
                    .map(|i| i + 1)
                    .unwrap_or(rest.len());
                let hit = classes.contains(&rest[1..end]);
                rest = &rest[end..];
                has_part = true;
                hit
            }
            c if c.is_ascii_alphanumeric() || c == b'_' => {
                let end = rest
                    .find(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))
                    .unwrap_or(rest.len());
                let hit = rest[..end].eq_ignore_ascii_case(tag);
                rest = &rest[end..];
                has_part = true;
                hit
            }
            _ => return false,
        };
        if !matched {
            return false;
        }
    }
    has_part
}

/// `content` 声明是否生成盒：引号值（`""`/`"x"`）生成；`none`/`normal`/
/// 缺省/函数值（`attr(..)` 等）不生成。取**首个** content 声明（语料的
/// 伪规则单值）。
fn content_generates_box(decls: &str) -> bool {
    let lower = decls.to_ascii_lowercase();
    let Some(pos) = lower.find("content:") else {
        return false;
    };
    let rest = &lower[pos + "content:".len()..];
    let end = rest.find([';', '}']).unwrap_or(rest.len());
    let value = rest[..end].trim();
    if value.len() >= 2
        && ((value.starts_with('"') && value.ends_with('"'))
            || (value.starts_with('\'') && value.ends_with('\'')))
    {
        return true;
    }
    !matches!(value, "" | "none" | "normal")
}

/// 一条 `::before`/`::after` 伪元素规则（文本级，声明原样留存）。
#[derive(Debug, Clone)]
pub struct PseudoRuleRaw {
    /// 宿主选择器（去尾 `::before`/`::after` 后的文本，如 `#ou-root`、
    /// `.resp ul li`）。dom 端匹配：简单复合（id/class/tag 单 compound）
    /// 精确匹配；带组合器/通配的形态不命中（语料里此类是无 `content`
    /// 的 box-sizing reset，天然不生成盒）。
    pub host: String,
    pub pseudo: &'static str,
    /// 声明块原文（`{`…`}` 内部，含尾 `}` 前）。走 inline style 通道。
    pub decls: String,
}

/// 从 css 文本抽出 `::before`/`::after` 规则（lightningcss 侧这些分支
/// 照旧被 supported_selectors 丢弃，此处是补充载体）。文本级扫描与
/// [`rewrite_document_selectors`] 同一骨架：`{` 前看 prelude，prelude 按
/// `,` 拆选择器列表，伪元素项单独抽出（宿主 + 声明块原文）。声明走
/// inline style 通道进伪节点，级联/绘制零改动。
///
/// 限制（语料核对后留档）：`content:none`/缺省在 dom 端拦下（不生成盒，
/// `#x *::before` 的 reset 规则因此天然跳过）；带组合器宿主（
/// `.resp ul li::before` 的弹点）不合成，挂账。
fn extract_pseudo_rules(css: &str) -> Vec<PseudoRuleRaw> {
    extract_pseudo_rules_with(css, false)
}

/// dom 构建期的宽松抽取：在 parse 期规则之外再认老式单冒号
/// `:before`/`:after`（CSS 2.1 语法，组件库样式表的常见写法，lil-gui
/// 即 `.title:before`）与 `::-webkit-slider-thumb`（range 拇指的作者
/// 自定义通道）。parse 期不用它——静态树上的单冒号规则历史行为是
/// 不合成，保持不动。
pub(crate) fn extract_pseudo_rules_lenient(css: &str) -> Vec<PseudoRuleRaw> {
    extract_pseudo_rules_with(css, true)
}

fn extract_pseudo_rules_with(css: &str, lenient: bool) -> Vec<PseudoRuleRaw> {
    let mut out = Vec::new();
    let mut from = 0usize;
    while let Some(brace) = css[from..].find('{') {
        let open = from + brace;
        // prelude：上一个 `}`/`;` 之后到 `{`。
        let prelude_start = css[..open]
            .rfind(|c| c == '}' || c == ';')
            .map(|i| i + 1)
            .unwrap_or(0);
        let prelude = &css[prelude_start..open];
        // 配对 `}`（字符串/注释里的花括号在语料声明里不出现，单层扫描够用）。
        let Some(close_rel) = css[open..].find('}') else {
            break;
        };
        let close = open + close_rel;
        let decls = css[open + 1..close].trim().to_string();
        from = close + 1;

        for item in prelude.split(',') {
            let sel = item.trim();
            let Some((host, pseudo)) = split_pseudo_selector(sel, lenient) else {
                continue;
            };
            out.push(PseudoRuleRaw {
                host: host.trim().to_string(),
                pseudo,
                decls: decls.clone(),
            });
        }
    }
    out
}

/// `sel` 以 `::before`/`::after` 结尾时返回 (宿主选择器, 伪元素名)。
/// 大小写不敏感（CSS 伪元素名不区分）。`lenient` 额外认老式单冒号
/// `:before`/`:after`（语料全是双冒号，单冒号形态与伪类选择器在文本级
/// 有歧义，仅 dom 构建期放宽）。
fn split_pseudo_selector(sel: &str, lenient: bool) -> Option<(&str, &'static str)> {
    let lower = sel.to_ascii_lowercase();
    if lower.ends_with("::after") {
        Some((&sel[..sel.len() - 7], "::after"))
    } else if lower.ends_with("::before") {
        Some((&sel[..sel.len() - 8], "::before"))
    } else if lenient && lower.ends_with("::-webkit-slider-thumb") {
        Some((&sel[..sel.len() - 22], "::-webkit-slider-thumb"))
    } else if lenient && lower.ends_with(":after") {
        Some((&sel[..sel.len() - 6], "::after"))
    } else if lenient && lower.ends_with(":before") {
        Some((&sel[..sel.len() - 7], "::before"))
    } else {
        None
    }
}

/// CSS 文本里的 id 选择器改写：`#old` → `#prefixold`。只在改写集非空时有
/// 差异。词边界 = 后随字符不是 ident 字符（字母/数字/`-`/`_`）。
fn rewrite_css_ids(css: String, rewrite: &HashSet<String>, prefix: &str) -> String {
    if rewrite.is_empty() || prefix.is_empty() {
        return css;
    }
    let mut out = css;
    for id in rewrite {
        let old = format!("#{id}");
        let new = format!("#{prefix}{id}");
        let mut start = 0;
        while let Some(pos) = out[start..].find(&old) {
            let at = start + pos;
            let after = at + old.len();
            let boundary = out[after..]
                .chars()
                .next()
                .map(|c| !(c.is_alphanumeric() || c == '-' || c == '_'))
                .unwrap_or(true);
            if boundary {
                out.replace_range(at..after, &new);
                start = at + new.len();
            } else {
                start = after;
            }
        }
    }
    out
}

/// 选择器列表里的裸 `html`/`body`/`:root` → `#root_id`。prelude = 上一个
/// `{`/`}`/`;` 之后到下一个 `{` 的文本；只有命中时才重组，其余字节不动。
/// 复合形态（`body .x`）不在覆盖面内（与 hyperframes 一致只认裸形态）。
fn rewrite_document_selectors(css: String, root_id: &str) -> String {
    let is_document = |s: &str| {
        let t = s.trim();
        ["html", "body", ":root"]
            .iter()
            .any(|k| t.eq_ignore_ascii_case(k))
    };
    let mut out = String::with_capacity(css.len());
    let mut from = 0;
    for (i, c) in css.char_indices() {
        match c {
            '{' => {
                let prelude = &css[from..i];
                let parts = split_selector_list(prelude);
                if parts.iter().any(|p| is_document(p)) {
                    let rebuilt: Vec<String> = parts
                        .iter()
                        .map(|p| {
                            if is_document(p) {
                                format!("#{root_id}")
                            } else {
                                p.trim().to_string()
                            }
                        })
                        .collect();
                    out.push_str(&rebuilt.join(", "));
                } else {
                    out.push_str(prelude);
                }
                out.push('{');
                from = i + 1;
            }
            '}' | ';' => {
                out.push_str(&css[from..=i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push_str(&css[from..]);
    out
}

/// 按顶层逗号切选择器列表（括号/方括号内的逗号不切）。
fn split_selector_list(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    for (i, c) in s.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&s[start..]);
    parts
}

/// 子 composition 样式作用域（hyperframes compiler `scopeCssToComposition`
/// 同语义）：每条样式规则的每个选择器前缀 `{scope} `（后代组合子），子文档
/// 样式只在宿主子树内生效——各场景同名类（variables 的 `.glass-card` 在
/// scene-02/04/06 各有定义）不再按源序互相覆盖。裸 `*` 保持全局；
/// `@keyframes`/`@font-face` 等体内与嵌套规则不动，`@media`/`@supports` 等
/// 分组体内照常收窄。改写过的 prelude 丢弃注释，其余字节不动。
pub fn scope_composition_css(css: &str, scope: &str) -> String {
    #[derive(Clone, Copy, PartialEq)]
    enum Block {
        Group,
        Style,
        Opaque,
    }
    let bytes = css.as_bytes();
    let mut out = String::with_capacity(css.len() + css.len() / 8);
    let mut stack: Vec<Block> = Vec::new();
    let (mut from, mut i) = (0, 0);
    while i < bytes.len() {
        match bytes[i] {
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i = css[i + 2..].find("*/").map_or(bytes.len(), |p| i + p + 4);
                continue;
            }
            q @ (b'"' | b'\'') => {
                i += 1;
                while i < bytes.len() && bytes[i] != q {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
            }
            b'{' => {
                let prelude = &css[from..i];
                // 分类用去注释视图：注释被扫描器跳过但不推进 from，紧贴
                // @规则 的注释会混进 prelude——`/* … */ @font-face` 被误判
                // 成样式规则加了作用域前缀，整条 @font-face 变非法 CSS
                // （Copernicus 断链的根因）。
                let mut plain = String::with_capacity(prelude.len());
                let mut rest = prelude;
                while let Some(p) = rest.find("/*") {
                    plain.push_str(&rest[..p]);
                    rest = rest[p + 2..].find("*/").map_or("", |q| &rest[p + q + 4..]);
                }
                plain.push_str(rest);
                let block = match plain.trim_start().strip_prefix('@') {
                    Some(at) => {
                        let name = at
                            .split(|c: char| !(c.is_alphanumeric() || c == '-'))
                            .next();
                        let group = ["media", "supports", "layer", "container"];
                        match name {
                            Some(n) if group.iter().any(|g| n.eq_ignore_ascii_case(g)) => {
                                Block::Group
                            }
                            _ => Block::Opaque,
                        }
                    }
                    None if matches!(stack.last(), None | Some(Block::Group)) => Block::Style,
                    None => Block::Opaque,
                };
                if block == Block::Style {
                    out.push_str(&scope_selector_list(prelude, scope));
                } else {
                    out.push_str(prelude);
                }
                out.push('{');
                stack.push(block);
                from = i + 1;
            }
            b'}' | b';' => {
                out.push_str(&css[from..=i]);
                if bytes[i] == b'}' {
                    stack.pop();
                }
                from = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    out.push_str(&css[from.min(css.len())..]);
    out
}

fn scope_selector_list(prelude: &str, scope: &str) -> String {
    let lead = &prelude[..prelude.len() - prelude.trim_start().len()];
    let mut clean = String::with_capacity(prelude.len());
    let mut rest = prelude;
    while let Some(p) = rest.find("/*") {
        clean.push_str(&rest[..p]);
        clean.push(' ');
        rest = rest[p + 2..].find("*/").map_or("", |q| &rest[p + q + 4..]);
    }
    clean.push_str(rest);
    let parts: Vec<String> = split_selector_list(&clean)
        .into_iter()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            if s == "*" {
                s.to_string()
            } else {
                format!("{scope} {s}")
            }
        })
        .collect();
    if parts.is_empty() {
        return prelude.to_string();
    }
    format!("{lead}{} ", parts.join(", "))
}

fn tag_of(handle: &Handle) -> Option<String> {
    let node = handle.borrow();
    match &node.data {
        SinkData::Element { name, .. } => Some(name.local.to_string().to_ascii_lowercase()),
        _ => None,
    }
}

/// 元素的降级入口：侧通道标签在任意层级被拦截；返回 None = 不产树节点。
fn lower_element(handle: &Handle, state: &mut LoweringState) -> Result<Option<DomElement>> {
    let (tag, attrs) = {
        let node = handle.borrow();
        match &node.data {
            SinkData::Element { name, attrs, .. } => {
                (name.local.to_string().to_ascii_lowercase(), attrs.clone())
            }
            _ => return Ok(None),
        }
    };

    // 侧通道（任意层级：嵌套 composition 的 style/script 都在 template 里）。
    match tag.as_str() {
        "style" => {
            let text = collect_text(handle);
            state.css_chunks.push(text);
            return Ok(None);
        }
        "script" => {
            let view = Attrs { items: &attrs };
            let ty = view
                .get("type")
                .map(|t| t.trim().to_ascii_lowercase())
                .unwrap_or_default();
            // importmap 是数据块：JSON 原文收进 import_map（engine 消费），
            // 不进执行序列（classic eval 对 JSON 报 SyntaxError）。
            if ty == "importmap" {
                let text = collect_text(handle);
                if !text.trim().is_empty() {
                    state.import_map = Some(text);
                }
                return Ok(None);
            }
            // HTML 规范:type 缺省 / text|application javascript 才是可执行
            // 脚本;其余数据块跳过（JSON-LD 等）。
            let is_js = ty.is_empty() || ty.ends_with("/javascript") || ty == "text/ecmascript";
            let is_module = ty == "module";
            if !is_js && !is_module {
                return Ok(None);
            }
            let src = view.get("src").map(str::to_string);
            let inline = if src.is_none() {
                let text = collect_text(handle);
                (!text.trim().is_empty()).then_some(text)
            } else {
                None
            };
            state.scripts.push(HtmlScript {
                src,
                inline,
                start: 0.0,
                module: is_module,
            });
            return Ok(None);
        }
        "link" => {
            let view = Attrs { items: &attrs };
            let rel = view.get("rel").unwrap_or_default().to_ascii_lowercase();
            if rel.split_whitespace().any(|r| r == "stylesheet")
                && let Some(href) = view.get("href").filter(|h| !h.is_empty())
            {
                state.links.push(HtmlLink {
                    rel,
                    href: href.to_string(),
                });
            }
            return Ok(None);
        }
        "br" => return Ok(None), // 断点只在父循环里有意义
        _ => {}
    }
    if SKIP_TAGS.contains(&tag.as_str()) {
        return Ok(None);
    }

    let view = Attrs { items: &attrs };
    let pre = is_pre_tag(&tag) || has_pre_inline_style(view.get("style"));

    // 协议属性记录 + id 分配（先于子树：合成 id 的计数顺序 = 文档序）。
    let id = state.assign_id(view.get("id"));
    state.record_proto(&id, &view);

    let items = lower_children(handle, state, pre)?;
    let has_element_children = items.iter().any(|i| matches!(i, Lowered::Element(_)));
    let inline = matches!(
        tag.as_str(),
        "span" | "a" | "b" | "i" | "em" | "strong" | "small" | "code" | "label"
    );
    let own_text = (!has_element_children).then(|| collect_inline_text(&items, pre, !inline));
    let children = assemble_children(items, state, pre, inline);

    let inline_style = view.get("style").map(str::to_string);
    let class = view.get("class").map(str::to_string);
    // 协议属性一次性读出（扩展层）：时间窗 / 媒体相位 / 着色矩阵。
    let proto = hyperframes::ElementProtocol::read(&view);
    let duration = proto.duration;

    let element = match tag.as_str() {
        // opencat 特色节点：timeline / transition。JSX 通道原生产出
        // DomElement::Timeline / Transition；标准 HTML 通道此前把它们降为
        // Div，使 dist 工程无法表达时间轴语义。在此补齐。<timeline> 的直接子
        // 是场景，其间可穿 <transition>；解析期 build_node 会展开为
        // Timeline 节点。`tl` 作为旧产物兼容别名保留。
        "timeline" | "tl" => DomElement::Timeline {
            id,
            class,
            style: inline_style,
            duration,
            attrs: view.pairs(),
            children,
        },
        "transition" => DomElement::Transition {
            from: view.get(hyperframes::attr::FROM).unwrap_or("").to_string(),
            to: view.get(hyperframes::attr::TO).unwrap_or("").to_string(),
            effect: view.get(hyperframes::attr::EFFECT).unwrap_or("cut").to_string(),
            duration: view.f64(hyperframes::attr::DURATION),
            direction: view.get(hyperframes::attr::DIRECTION).map(str::to_string),
            timing: view.get(hyperframes::attr::TIMING).map(str::to_string),
            damping: view.f64(hyperframes::attr::DAMPING).map(|v| v as f32),
            stiffness: view.f64(hyperframes::attr::STIFFNESS).map(|v| v as f32),
            mass: view.f64(hyperframes::attr::MASS).map(|v| v as f32),
            seed: view.f64(hyperframes::attr::SEED).map(|v| v as f32),
            hue_shift: view.f64(hyperframes::attr::HUE_SHIFT).map(|v| v as f32),
            mask_scale: view.f64(hyperframes::attr::MASK_SCALE).map(|v| v as f32),
        },
        "img" => DomElement::Image {
            id,
            class,
            style: inline_style,
            path: view
                .get("src")
                .filter(|s| !is_http_url(s))
                .map(str::to_string),
            url: view
                .get("src")
                .filter(|s| is_http_url(s))
                .map(str::to_string),
            query: None,
            query_count: None,
            aspect_ratio: None,
            // `width`/`height` 属性是 HTML 呈现提示：不影响 CSS 尺寸的优先级，
            // 只补素材没有的内在尺寸（`<img width="140">` 的 SVG 素材自带
            // 32px，缺这条就按 32px 排版，光标只剩一个点）。
            width: view.f64("width").map(|v| v as f32),
            height: view.f64("height").map(|v| v as f32),
            duration,
            attrs: view.pairs(),
        },
        "video" => {
            let src = video_source(handle, &view);
            DomElement::Video {
                id,
                class,
                style: inline_style,
                path: src.clone().filter(|s| !is_http_url(s)),
                url: src.filter(|s| is_http_url(s)),
                duration,
                data_start: proto.start,
                data_duration: proto.duration,
                data_media_start: proto.media_start,
                data_color_matrix: proto.color_matrix.clone(),
                hide_after_end: proto.hide_after_end,
                looping: view.get("loop").map(|v| v.is_empty() || v == "true"),
                attrs: view.pairs(),
                children,
            }
        }
        "audio" => {
            let src = audio_source(handle, &view);
            DomElement::Audio {
                id,
                attach: String::new(),
                path: src.clone().filter(|s| !is_http_url(s)),
                url: src.filter(|s| is_http_url(s)),
                duration,
                volume: view.f64(hyperframes::attr::VOLUME),
                attrs: view.pairs(),
            }
        }
        "canvas" => DomElement::Canvas {
            id,
            class,
            style: inline_style,
            duration,
            width: view.f64("width").map(|v| v as f32),
            height: view.f64("height").map(|v| v as f32),
            attrs: view.pairs(),
            children,
        },
        "svg" | "math" => DomElement::Svg {
            id,
            class,
            style: inline_style,
            src: String::new(),
            inline: Some(serialize_subtree(handle)),
            width: view.f64("width").map(|v| v as f32),
            height: view.f64("height").map(|v| v as f32),
            preserve_aspect_ratio: view.get("preserveAspectRatio").map(str::to_string),
            duration,
            attrs: view.pairs(),
        },
        _ => {
            // 文本承载标签：无元素子节点时直接承载 text；混合内容近似为
            // Div 承载（子项含合成 P），身份属性（id/class/style）保留。
            if let Some(tag_name) = text_bearing_tag(&tag)
                && let Some(text) = own_text
                && !text.is_empty()
            {
                if block_level_tag(&tag) {
                    DomElement::P {
                        id,
                        class,
                        style: inline_style,
                        text,
                        ua_tag: Some(tag_name.to_string()),
                        duration,
                        attrs: view.pairs(),
                    }
                } else {
                    DomElement::Span {
                        id,
                        class,
                        style: inline_style,
                        text,
                        ua_tag: Some(tag_name.to_string()),
                        duration,
                        attrs: view.pairs(),
                    }
                }
            } else {
                if !CONTAINER_TAGS.contains(&tag.as_str()) {
                    log::debug!("html: 未知标签 `<{tag}>` 按 Div 承载（id={id}）");
                }
                DomElement::Div {
                    id,
                    class,
                    style: inline_style,
                    duration,
                    // 可见窗协议（section/div 通用 fallback 路径）：k3 的
                    // 场景容器全走这里，clip window 语义靠它。
                    data_start: proto.start,
                    data_duration: proto.duration,
                    // 真标签名进级联（section/button/li… 的 tag 选择器）。
                    ua_tag: Some(tag),
                    // 原文属性进级联（`[data-composition-id="…"]` 等）。
                    attrs: view.pairs(),
                    children,
                }
            }
        }
    };
    Ok(Some(element))
}

/// 子节点降级：文本累积成 run，元素经 lower_element，`<br>` 成 Break，
/// template 内容透明展开。`pre` 语境（父元素 white-space:pre）保留原始空白。
fn lower_children(handle: &Handle, state: &mut LoweringState, pre: bool) -> Result<Vec<Lowered>> {
    let node = handle.borrow();
    let contents = match &node.data {
        SinkData::Element {
            template_contents: Some(frag),
            ..
        } => frag.clone(),
        _ => handle.clone(),
    };
    drop(node);

    let kids = contents.borrow().children.clone();
    let mut items: Vec<Lowered> = Vec::new();
    let mut text_acc = String::new();
    let mut acc_dirty = false;
    for kid in kids {
        match &kid.borrow().data {
            SinkData::Text(t) => {
                let chunk = if pre { t.clone() } else { t.clone() };
                text_acc.push_str(&chunk);
                acc_dirty = true;
            }
            SinkData::Comment => {}
            SinkData::Element { .. } => {
                if tag_of(&kid).as_deref() == Some("br") {
                    // 断点切开累积器：先 flush 已积累的 run，否则后续文本
                    // 续接到同一累积器，`needs<br>different` 粘成一词。
                    if acc_dirty {
                        items.push(Lowered::TextRun(std::mem::take(&mut text_acc)));
                        acc_dirty = false;
                    }
                    items.push(Lowered::Break);
                    continue;
                }
                // `<template>` 内容透明展开：hyperframes 把整个子 composition
                // 包在 template 里（浏览器里内容惰性，runtime importNode 克隆
                // 进宿主后才活）。html5ever 把内容放独立 fragment，本函数被
                // 传 template 句柄时走 template_contents——递归展开即可让
                // 树/样式/脚本三条侧通道都收到内容。
                if tag_of(&kid).as_deref() == Some("template") {
                    for item in lower_children(&kid, state, pre)? {
                        if acc_dirty {
                            items.push(Lowered::TextRun(std::mem::take(&mut text_acc)));
                            acc_dirty = false;
                            text_acc.clear();
                        }
                        items.push(item);
                    }
                    continue;
                }
                if let Some(el) = lower_element(&kid, state)? {
                    if acc_dirty {
                        items.push(Lowered::TextRun(std::mem::take(&mut text_acc)));
                        acc_dirty = false;
                        text_acc.clear();
                    }
                    items.push(Lowered::Element(el));
                }
            }
            SinkData::Document => {}
        }
    }
    if acc_dirty && !text_acc.is_empty() {
        items.push(Lowered::TextRun(text_acc));
    }
    Ok(items)
}

/// Lowered 列表 → DomElement 子项列表：文本 run 包合成 P（首位裁头、
/// 末位裁尾、纯空白丢弃；pre 语境原样），Break 成合成 P("\n")。
fn assemble_children(
    items: Vec<Lowered>,
    state: &mut LoweringState,
    pre: bool,
    inline: bool,
) -> Vec<DomElement> {
    let last = items.len().saturating_sub(1);
    let mut out = Vec::new();
    for (index, item) in items.into_iter().enumerate() {
        match item {
            Lowered::Element(el) => out.push(el),
            Lowered::TextRun(raw) => {
                let mut text = collapse_ws(&raw, pre);
                // 行内元素的首尾空白不能裁：`<span> token</span>` 的空格在浏览器
                // 里参与行内排版（k3 的「Every token」空格就在第二个 span 里）。
                // 块容器只裁首个 run 的头、末个 run 的尾（行首行尾）；与行内兄弟
                // 相邻的边界空白折成一个空格保留（`figma <span>motion</span>
                // works`），纯空白 run 同理成单空格——非行内流容器在 dom.rs
                // 丢弃它（flex/块子项之间的空白不产盒）。
                if !pre {
                    let keep_lead = inline || index != 0;
                    let keep_trail = inline || index != last;
                    let ws = |c: char| c.is_whitespace() && c != '\u{a0}';
                    if text.is_empty() {
                        if keep_lead && keep_trail && !raw.is_empty() {
                            text.push(' ');
                        }
                    } else {
                        if keep_lead && raw.starts_with(ws) {
                            text.insert(0, ' ');
                        }
                        if keep_trail && raw.ends_with(ws) {
                            text.push(' ');
                        }
                    }
                }
                if text.is_empty() {
                    continue;
                }
                let id = state.assign_id(None);
                out.push(DomElement::P {
                    id,
                    class: None,
                    style: None,
                    text,
                    ua_tag: None,
                    duration: None,
                    attrs: Vec::new(),
                });
            }
            Lowered::Break => {
                let id = state.assign_id(None);
                // ua_tag="br" 是行内流分行的标记（dom.rs `line_break`）：文本
                // "\n" 经 JS DOM 往返会被首尾空白裁剪吞掉，uaTag 原样回传。
                out.push(DomElement::P {
                    id,
                    class: None,
                    style: None,
                    text: "\n".to_string(),
                    ua_tag: Some("br".to_string()),
                    duration: None,
                    attrs: Vec::new(),
                });
            }
        }
    }
    out
}

/// 文本承载元素的自有文本：run 序列合并（首末裁剪，内部保单空格）。
/// `<br>` 段落分隔：每段独立折叠再以 '\n' 相接——`needs<br>different`
/// 的 br 前后无空白，兼作断行与词分隔，整段折叠会把它吃成粘连词；
/// '\n' 由 cosmic 排版当硬换行。
fn collect_inline_text(items: &[Lowered], keep_raw: bool, trim: bool) -> String {
    let mut segs: Vec<String> = vec![String::new()];
    for item in items {
        match item {
            Lowered::TextRun(raw) => segs.last_mut().unwrap().push_str(raw),
            Lowered::Break => segs.push(String::new()),
            Lowered::Element(_) => {}
        }
    }
    if segs.iter().all(String::is_empty) {
        return String::new();
    }
    let joined = if keep_raw {
        segs.join("\n")
    } else {
        segs.iter()
            .map(|seg| collapse_ws(seg, false))
            .collect::<Vec<_>>()
            .join("\n")
    };
    if trim {
        return joined.trim().to_string();
    }
    // 行内元素保留首尾空白（`<span> token</span>` / `<span>token </span>`
    // 的空格参与行内排版）：collapse_ws 把首尾空白折叠丢弃，这里按原串
    // 各补回一个空格。只认可折叠空白——`&nbsp;`（U+00A0）collapse_ws
    // 原样保留，不算，否则会多补一个普通空格。
    let foldable = |c: char| c.is_whitespace() && c != '\u{a0}';
    let mut text = joined;
    if items
        .first()
        .is_some_and(|i| matches!(i, Lowered::TextRun(raw) if raw.starts_with(foldable)))
    {
        text.insert(0, ' ');
    }
    if items
        .last()
        .is_some_and(|i| matches!(i, Lowered::TextRun(raw) if raw.ends_with(foldable)))
    {
        text.push(' ');
    }
    text
}

/// `<video>`/`<audio>` 的源：src 属性优先，其次首个 `<source>` 子元素。
fn video_source(handle: &Handle, view: &Attrs<'_>) -> Option<String> {
    if let Some(src) = view.get("src").filter(|s| !s.is_empty()) {
        return Some(src.to_string());
    }
    first_source_child(handle)
}

fn audio_source(handle: &Handle, view: &Attrs<'_>) -> Option<String> {
    if let Some(src) = view.get("src").filter(|s| !s.is_empty()) {
        return Some(src.to_string());
    }
    first_source_child(handle)
}

fn first_source_child(handle: &Handle) -> Option<String> {
    let kids = handle.borrow().children.clone();
    for kid in kids {
        if tag_of(&kid).as_deref() == Some("source") {
            let node = kid.borrow();
            if let SinkData::Element { attrs, .. } = &node.data {
                let view = Attrs { items: attrs };
                if let Some(src) = view.get("src").filter(|s| !s.is_empty()) {
                    return Some(src.to_string());
                }
            }
        }
    }
    None
}

/// SVG/math 子树回序列化（Foreign 内容属性名大小写已由 html5ever 修正），
/// 产出 usvg 可解析的近似 XML。
fn serialize_subtree(handle: &Handle) -> String {
    let node = handle.borrow();
    match &node.data {
        SinkData::Element { name, attrs, .. } => {
            let tag = name.local.to_string();
            let mut out = format!("<{}", xml_escape(&tag, true));
            for attr in attrs {
                let key = attr.name.local.to_string();
                out.push(' ');
                out.push_str(&xml_escape(&key, true));
                out.push_str("=\"");
                out.push_str(&xml_escape(&attr.value, false));
                out.push('"');
            }
            let kids = node.children.clone();
            drop(node);
            if kids.is_empty() {
                out.push_str("/>");
                return out;
            }
            out.push('>');
            for kid in kids {
                out.push_str(&serialize_subtree(&kid));
            }
            out.push_str(&format!("</{}>", xml_escape(&tag, true)));
            out
        }
        SinkData::Text(t) => xml_escape(t, false),
        _ => String::new(),
    }
}

fn xml_escape(text: &str, attr: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attr => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

// ---- SVG 内部元素的页面 CSS 绘制属性注入 -------------------------------

/// svg 绘制属性清单（与 `css/to_node_style.rs` 的 `svg_paint_css` 留底
/// 同一套）：只有这些值得往内部元素的 style 属性里注入。
fn is_svg_paint_property(prop: &lightningcss::properties::Property<'static>) -> bool {
    use lightningcss::properties::PropertyId;
    use lightningcss::traits::ToCss;
    // lightningcss 不认识的 SVG 表现属性落在 Custom(Unknown(…))：
    // text-anchor 决定文本布局的锚点（usvg 的 presentation 属性），
    // 不注入则逐字定位的标题按 start 排、字距错位。
    if let PropertyId::Custom(name) = prop.property_id()
        && let Ok(name) = name.to_css_string(lightningcss::printer::PrinterOptions::default())
        && name == "text-anchor"
    {
        return true;
    }
    matches!(
        prop.property_id(),
        PropertyId::Fill
            | PropertyId::FillRule
            | PropertyId::FillOpacity
            | PropertyId::Stroke
            | PropertyId::StrokeOpacity
            | PropertyId::StrokeWidth
            | PropertyId::StrokeLinecap
            | PropertyId::StrokeLinejoin
            | PropertyId::StrokeMiterlimit
            | PropertyId::StrokeDasharray
            | PropertyId::StrokeDashoffset
            // 不透明度也注入：语料用 CSS opacity:0 停驻「未画」基准态，
            // 脚本补间再按帧改写（内联/脚本写过的属性注入时跳过，见下）。
            | PropertyId::Opacity
            // 文本系：usvg 解析期做文本布局（font/字号/字重决定字形与
            // 排版），页面 CSS 的 `.wm text{font-family;font-weight;
            // font-size}` 不注入，`<text>` 落默认小字号——codex 字标
            // 「字母成一排小点」的根因。text-anchor 同为文本布局输入。
            | PropertyId::FontFamily
            | PropertyId::FontSize
            | PropertyId::FontWeight
            | PropertyId::FontStyle
            | PropertyId::LetterSpacing
            // CSS filter：usvg 把 presentation 属性的 filter 函数列表
            // （drop-shadow()/blur() 等）编译成 filter 链；不注入则白字
            // 落在白底上不可见（codex headline `#hl text{filter:drop-shadow…}`）。
            | PropertyId::Filter(..)
    )
}

fn markup_unescape(text: &str) -> String {
    text.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// svg 内部元素绘制注入的现场：样式表 + 宿主 DomElement 祖先链（近→远）。
/// build 期挂在 [`crate::parse::primitives::Svg`] 节点上，resolve 期在脚本
/// markup 覆盖落地之后再注入——覆盖 markup 由 JS 侧重序列化，不带页面层叠。
pub struct SvgInnerPaintCtx {
    pub sheet: std::sync::Arc<crate::css::CssStylesheet>,
    pub host_ancestors: std::sync::Arc<Vec<(String, String, String, Vec<(String, String)>)>>,
}

/// markup 单遍扫描：起始标签处解析 tag/id/class/属性表，跑级联匹配，把
/// 命中的绘制声明并进 style 属性后原样发出；其余文本逐字复制。祖先链
/// 供后代选择器回溯（`.pchart .pfill`）；兄弟链不追踪（语料近似，与
/// cascade 的 HTML 通道同口径）。
pub(crate) fn inject_markup_paint(
    markup: &str,
    sheet: &crate::css::CssStylesheet,
    host_ancestors: &[(String, String, String, Vec<(String, String)>)],
) -> String {
    use crate::css::{SelectorContext, SelectorNode, match_rules_ctx};
    use lightningcss::printer::PrinterOptions;
    use lightningcss::properties::PropertyId;

    let mut out = String::with_capacity(markup.len() + 128);
    let mut ancestors: Vec<(String, String, String, Vec<(String, String)>)> =
        host_ancestors.to_vec();
    // markup 的第一个绘制元素是 svg 根：根上页面 CSS 的 opacity 由渲染树
    // DisplayNode 层应用（见下方过滤），注入只服务子元素。
    let mut at_root = true;
    let bytes = markup.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            // 文本或 '<' 后的非标签残段：找到下一个 '<' 整段复制。
            let next = markup[i..].find('<').map_or(markup.len(), |at| i + at);
            out.push_str(&markup[i..next]);
            i = next;
            continue;
        }
        if markup[i..].starts_with("</") {
            let Some(end) = markup[i..].find('>') else {
                out.push_str(&markup[i..]);
                break;
            };
            out.push_str(&markup[i..=i + end]);
            i += end + 1;
            if !ancestors.is_empty() {
                ancestors.remove(0);
            }
            continue;
        }
        // `<!`/`<?`：原样复制整段。
        if bytes[i + 1] == b'!' || bytes[i + 1] == b'?' {
            let next = markup[i..].find('>').map_or(markup.len(), |at| i + at + 1);
            out.push_str(&markup[i..next]);
            i = next;
            continue;
        }
        // 起始标签：tag 名 + 属性表，直至 '>' 或 '/>'。
        let tag_start = i + 1;
        let mut j = tag_start;
        while j < bytes.len()
            && (bytes[j].is_ascii_alphanumeric()
                || bytes[j] == b'-'
                || bytes[j] == b'_'
                || bytes[j] == b':')
        {
            j += 1;
        }
        // 匹配用小写（HTML 通道约定）；序列化保留原文——SVG 是大小写敏感
        // 的 XML，linearGradient 小写后 usvg 拒绝解析。
        let tag = markup[tag_start..j].to_string();
        let tag_lower = tag.to_ascii_lowercase();
        let mut attrs: Vec<(String, String)> = Vec::new();
        let mut self_closing = false;
        loop {
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= bytes.len() {
                break;
            }
            if bytes[j] == b'>' {
                j += 1;
                break;
            }
            if bytes[j] == b'/' && markup[j..].starts_with("/>") {
                self_closing = true;
                j += 2;
                break;
            }
            let name_start = j;
            while j < bytes.len()
                && bytes[j] != b'='
                && bytes[j] != b'>'
                && !bytes[j].is_ascii_whitespace()
            {
                j += 1;
            }
            let name = &markup[name_start..j];
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'=' {
                j += 1;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < bytes.len() && (bytes[j] == b'"' || bytes[j] == b'\'') {
                    let quote = bytes[j];
                    j += 1;
                    let val_start = j;
                    while j < bytes.len() && bytes[j] != quote {
                        j += 1;
                    }
                    let value = markup_unescape(&markup[val_start..j]);
                    j = (j + 1).min(bytes.len());
                    attrs.push((name.to_string(), value));
                    continue;
                }
                let val_start = j;
                while j < bytes.len() && !bytes[j].is_ascii_whitespace() && bytes[j] != b'>' {
                    j += 1;
                }
                attrs.push((name.to_string(), markup_unescape(&markup[val_start..j])));
            } else if !name.is_empty() {
                attrs.push((name.to_string(), String::new()));
            } else {
                j += 1;
            }
        }

        let attr = |name: &str| {
            attrs
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_str())
        };
        let id = attr("id").unwrap_or("").to_string();
        let class = attr("class").unwrap_or("").to_string();

        if tag_lower != "style" && tag_lower != "script" {
            let classes: ahash::HashSet<&str> = class.split_whitespace().collect();
            let ancestor_nodes: Vec<SelectorNode<'_>> = ancestors
                .iter()
                .map(|(t, i, c, a)| SelectorNode {
                    tag: t,
                    id: i,
                    classes: c,
                    attrs: a,
                    is_element: true,
                })
                .collect();
            let ctx = SelectorContext {
                ancestors: &ancestor_nodes,
                query_container: None,
                ..SelectorContext::default()
            };
            // 现有 style 里的属性名（小写）：内联/脚本写过的属性优先于
            // 注入的样式表声明（与浏览器层叠一致），注入只补缺。
            let have: ahash::HashSet<String> = attrs
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("style"))
                .map(|(_, v)| {
                    v.split(';')
                        .filter_map(|d| d.split(':').next())
                        .map(|n| n.trim().to_ascii_lowercase())
                        .collect()
                })
                .unwrap_or_default();
            let mut decls = String::new();
            for applied in match_rules_ctx(sheet, &class, &id, &tag_lower, &ctx) {
                if !is_svg_paint_property(&applied.property) {
                    continue;
                }
                // 根元素的 opacity 不能注入：它由渲染树 DisplayNode 层承担
                // （CSS 声明与脚本 mutation 同层叠加，补间按帧生效）。注入
                // 进 markup 会被 usvg 读成 group opacity（内层 SaveLayer），
                // 与外层双重应用；且脚本对 svg 根的补间写在 store（根 face
                // 无 __svgNode，不走 markup 重写），永远推翻不了烤死的值
                // ——figma act9 光标的 opacity 恒 0 全黑即此。子元素没有
                // 渲染树节点，markup 注入是唯一通道，opacity 照旧。
                if at_root && matches!(applied.property.property_id(), PropertyId::Opacity) {
                    continue;
                }
                if let Ok(css) = applied
                    .property
                    .to_css_string(false, PrinterOptions::default())
                {
                    if let Some(name) = css.split(':').next() {
                        let name = name.trim().to_ascii_lowercase();
                        if have.contains(&name) {
                            continue;
                        }
                    }
                    decls.push_str(&css);
                    decls.push(';');
                }
            }
            if !decls.is_empty() {
                if let Some(existing) = attrs.iter_mut().find(|(k, _)| k == "style") {
                    if !existing.1.trim_end().ends_with(';') && !existing.1.is_empty() {
                        existing.1.push(';');
                    }
                    existing.1.push_str(&decls);
                } else {
                    attrs.push(("style".to_string(), decls));
                }
            }
            at_root = false;
        }

        // 重新序列化起始标签（属性值已按标记转义回去）。
        out.push('<');
        out.push_str(&tag);
        for (k, v) in &attrs {
            out.push(' ');
            out.push_str(k);
            out.push_str("=\"");
            out.push_str(&xml_escape(v, true));
            out.push('"');
        }
        if self_closing {
            out.push_str("/>");
        } else {
            out.push('>');
            if !self_closing {
                // 祖先链近→远（[0] = 父）：markup 扫描是外层先入栈，插入到
                // 链首才是「更近的祖先」。追加到尾部会让子选择器回溯方向
                // 反掉——两级以上选择器（作用域前缀 + 类）永不命中。
                ancestors.insert(0, (tag_lower, id, class, attrs));
            }
        }
        i = j;
    }
    out
}

/// 深度优先拼接元素子树的文本（含模板内容）。
fn collect_text(handle: &Handle) -> String {
    let mut out = String::new();
    let node = handle.borrow();
    if let SinkData::Text(t) = &node.data {
        return t.clone();
    }
    let contents = match &node.data {
        SinkData::Element {
            template_contents: Some(frag),
            ..
        } => frag.clone(),
        _ => handle.clone(),
    };
    drop(node);
    let frag_kids = contents.borrow().children.clone();
    for kid in frag_kids {
        out.push_str(&collect_text(&kid));
    }
    out
}
