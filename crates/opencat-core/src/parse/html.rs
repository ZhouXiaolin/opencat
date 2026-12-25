
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use anyhow::Result;
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::tree_builder::{
    ElemName, ElementFlags, NodeOrText, QuirksMode, TreeSink,
};
use html5ever::{Attribute, LocalName, Namespace, ParseOpts, QualName, parse_document};
use serde_json::{Value, json};

use crate::parse::dom::{CssNodeInfo, DomElement};
use crate::parse::hyperframes;

#[derive(Debug, Clone)]
pub struct HtmlScript {
    pub src: Option<String>,
    pub inline: Option<String>,
    pub start: f64,
    pub module: bool,
}

#[derive(Debug, Clone)]
pub struct HtmlLink {
    pub rel: String,
    pub href: String,
}

#[derive(Debug, Clone)]
pub struct CompositionHost {
    pub id: String,
    pub src: String,
}

#[derive(Debug, Clone, Default)]
pub struct HtmlDocument {
    pub meta: Value,
    pub root: Option<DomElement>,
    pub css_text: String,
    pub scripts: Vec<HtmlScript>,
    pub links: Vec<HtmlLink>,
    pub import_map: Option<String>,
    pub head_meta: Vec<Vec<(String, String)>>,
    pub composition_hosts: Vec<CompositionHost>,
    pub protos: HashMap<String, hyperframes::ElementProtocol>,
    pub pseudo_rules: Vec<PseudoRuleRaw>,
    pub id_renames: HashMap<String, String>,
}


#[derive(Debug)]
enum SinkData {
    Document,
    Text(String),
    Comment,
    Element {
        name: QualName,
        attrs: Vec<Attribute>,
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
                let merged = index > 0 && merge_text_into(parent.borrow().children.get(index - 1), &text);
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
}

fn merge_text_into(prev: Option<&Handle>, text: &str) -> bool {
    let Some(prev) = prev else { return false };
    let mut prev_ref = prev.borrow_mut();
    match &mut prev_ref.data {
        SinkData::Text(slot) => {
            slot.push_str(text);
            true
        }
        _ => false,
    }
}

fn append_text(parent: &Handle, text: &str) {
    let merged = merge_text_into(parent.borrow().children.last(), text);
    if !merged {
        let node = Rc::new(RefCell::new(SinkNode {
            data: SinkData::Text(text.to_string()),
            children: Vec::new(),
            parent: Some(Rc::downgrade(parent)),
        }));
        parent.borrow_mut().children.push(node);
    }
}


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
    fn pairs(&self) -> Vec<(String, String)> {
        self.items
            .iter()
            .map(|a| (a.name.local.to_string(), a.value.to_string()))
            .collect()
    }
}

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

fn collapse_ws(text: &str, keep: bool) -> String {
    if keep {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut pending_ws = false;
    for ch in text.chars() {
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

enum Lowered {
    Element(Box<DomElement>),
    TextRun(String),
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
    id_prefix: String,
    rewrite_ids: HashSet<String>,
    renames: HashMap<String, String>,
    used_ids: HashSet<String>,
    hosts: Vec<CompositionHost>,
    protos: HashMap<String, hyperframes::ElementProtocol>,
    css_chunks: Vec<String>,
    scripts: Vec<HtmlScript>,
    links: Vec<HtmlLink>,
    import_map: Option<String>,
}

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

pub fn parse_html(input: &str, fps_default: i32) -> Result<HtmlDocument> {
    parse_html_prefixed(input, fps_default, "")
}

pub fn parse_html_prefixed(input: &str, fps_default: i32, id_prefix: &str) -> Result<HtmlDocument> {
    parse_html_prefixed_excluded(input, fps_default, id_prefix, &Default::default())
}

pub fn parse_html_prefixed_excluded(
    input: &str,
    fps_default: i32,
    id_prefix: &str,
    taken: &std::collections::HashSet<String>,
) -> Result<HtmlDocument> {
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
                        let items = lower_children(&k, &mut state)?;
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
                let items = lower_children(kid, &mut state)?;
                top.extend(assemble_children(items, &mut state, false, false));
            }
            _ => {
                lower_element(kid, &mut state)?;
            }
        }
    }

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
            if let DomElement::Div {
                style: inline_style,
                ..
            } = &mut root
                && let (Some(w), Some(h)) = (proto.width, proto.height)
            {
                let sizing = format!("width:{}px;height:{}px;position:relative", w, h);
                *inline_style = Some(match inline_style.take() {
                    Some(existing) => format!("{existing};{sizing}"),
                    None => sizing,
                });
            }
            let meta = json!({
                "width": proto.width.unwrap_or(1920.0) as i64,
                "height": proto.height.unwrap_or(1080.0) as i64,
                "fps": proto.fps.unwrap_or(fps_default as f64) as i64,
                "duration": proto.duration.unwrap_or(3.0),
            });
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

    let css_text = state.css_chunks.join("\n");
    let css_text = rewrite_css_ids(css_text, &state.rewrite_ids, &state.id_prefix);
    let css_text = match (&root, state.id_prefix.is_empty()) {
        (Some(root), false) => rewrite_document_selectors(css_text, root.id()),
        _ => css_text,
    };
    let pseudo_rules = extract_pseudo_rules(&css_text);
    let root = root.map(|r| apply_pseudo_rules(r, &pseudo_rules));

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

fn non_empty(classes: &str) -> Option<&str> {
    if classes.is_empty() {
        None
    } else {
        Some(classes)
    }
}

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

#[derive(Debug, Clone)]
pub struct PseudoRuleRaw {
    pub host: String,
    pub pseudo: &'static str,
    pub decls: String,
}

fn extract_pseudo_rules(css: &str) -> Vec<PseudoRuleRaw> {
    extract_pseudo_rules_with(css, false)
}

pub(crate) fn extract_pseudo_rules_lenient(css: &str) -> Vec<PseudoRuleRaw> {
    extract_pseudo_rules_with(css, true)
}

fn extract_pseudo_rules_with(css: &str, lenient: bool) -> Vec<PseudoRuleRaw> {
    let mut out = Vec::new();
    let mut from = 0usize;
    while let Some(brace) = css[from..].find('{') {
        let open = from + brace;
        let prelude_start = css[..open]
            .rfind(['}', ';'])
            .map(|i| i + 1)
            .unwrap_or(0);
        let prelude = &css[prelude_start..open];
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
            if ty == "importmap" {
                let text = collect_text(handle);
                if !text.trim().is_empty() {
                    state.import_map = Some(text);
                }
                return Ok(None);
            }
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

    let id = state.assign_id(view.get("id"));
    state.record_proto(&id, &view);

    let items = lower_children(handle, state)?;
    let has_element_children = items.iter().any(|i| matches!(i, Lowered::Element(_)));
    let inline = matches!(
        tag.as_str(),
        "span" | "a" | "b" | "i" | "em" | "strong" | "small" | "code" | "label"
    );
    let own_text = (!has_element_children).then(|| collect_inline_text(&items, pre, !inline));
    let children = assemble_children(items, state, pre, inline);

    let inline_style = view.get("style").map(str::to_string);
    let class = view.get("class").map(str::to_string);
    let proto = hyperframes::ElementProtocol::read(&view);
    let duration = proto.duration;

    let element = match tag.as_str() {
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
                intrinsic_width: None,
                intrinsic_height: None,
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
                    data_start: proto.start,
                    data_duration: proto.duration,
                    ua_tag: Some(tag),
                    attrs: view.pairs(),
                    children,
                }
            }
        }
    };
    Ok(Some(element))
}

fn lower_children(handle: &Handle, state: &mut LoweringState) -> Result<Vec<Lowered>> {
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
                text_acc.push_str(t);
                acc_dirty = true;
            }
            SinkData::Comment => {}
            SinkData::Element { .. } => {
                if tag_of(&kid).as_deref() == Some("br") {
                    if acc_dirty {
                        items.push(Lowered::TextRun(std::mem::take(&mut text_acc)));
                        acc_dirty = false;
                    }
                    items.push(Lowered::Break);
                    continue;
                }
                if tag_of(&kid).as_deref() == Some("template") {
                    for item in lower_children(&kid, state)? {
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
                    items.push(Lowered::Element(Box::new(el)));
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
            Lowered::Element(el) => out.push(*el),
            Lowered::TextRun(raw) => {
                let mut text = collapse_ws(&raw, pre);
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


fn harvest_declaration_vars(
    matched: &[crate::css::AppliedDeclaration],
    vars: &mut HashMap<String, String>,
) {
    use crate::css::literal_text;
    use lightningcss::properties::Property;
    use lightningcss::properties::custom::CustomPropertyName;

    let eval_ctx = crate::css::EvalContext::default();
    for applied in matched {
        if let Property::Custom(custom) = &applied.property
            && let CustomPropertyName::Custom(name) = &custom.name
            && let Some(text) = literal_text(&custom.value, &eval_ctx)
        {
            vars.insert(
                name.0.trim_start_matches("--").to_string(),
                text.trim().to_string(),
            );
        }
    }
}

fn is_svg_paint_property(prop: &lightningcss::properties::Property<'static>) -> bool {
    use lightningcss::properties::PropertyId;
    use lightningcss::traits::ToCss;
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
            | PropertyId::Opacity
            | PropertyId::FontFamily
            | PropertyId::FontSize
            | PropertyId::FontWeight
            | PropertyId::FontStyle
            | PropertyId::LetterSpacing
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

pub type HostAncestor = (String, String, String, Vec<(String, String)>);

pub struct SvgInnerPaintCtx {
    pub sheet: std::sync::Arc<crate::css::CssStylesheet>,
    pub host_ancestors: std::sync::Arc<Vec<HostAncestor>>,
}

pub(crate) fn inject_markup_paint(
    markup: &str,
    sheet: &crate::css::CssStylesheet,
    host_ancestors: &[HostAncestor],
) -> String {
    use crate::css::{SelectorContext, SelectorNode, literal_text, match_rules_ctx};
    use lightningcss::printer::PrinterOptions;
    use lightningcss::properties::PropertyId;

    let needs_vars = sheet.has_custom_props;
    let mut vars: HashMap<String, String> = HashMap::new();
    if needs_vars {
        let eval_ctx = crate::css::EvalContext::default();
        for (key, tokens) in &sheet.root_vars {
            if let Some(text) = literal_text(tokens, &eval_ctx) {
                vars.insert(key.clone(), text.trim().to_string());
            }
        }
        for (tag, id, class, attrs) in host_ancestors.iter().rev() {
            let ctx = SelectorContext {
                subject_attrs: attrs,
                ..SelectorContext::default()
            };
            let matched = match_rules_ctx(sheet, class, id, tag, &ctx);
            harvest_declaration_vars(&matched, &mut vars);
        }
    }

    let mut out = String::with_capacity(markup.len() + 128);
    let mut ancestors: Vec<HostAncestor> = host_ancestors.to_vec();
    let mut at_root = true;
    let bytes = markup.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'<' {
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
        if bytes[i + 1] == b'!' || bytes[i + 1] == b'?' {
            let next = markup[i..].find('>').map_or(markup.len(), |at| i + at + 1);
            out.push_str(&markup[i..next]);
            i = next;
            continue;
        }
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
            let matched = match_rules_ctx(sheet, &class, &id, &tag_lower, &ctx);
            if needs_vars {
                harvest_declaration_vars(&matched, &mut vars);
            }
            for applied in &matched {
                if !is_svg_paint_property(&applied.property) {
                    continue;
                }
                if at_root
                    && matches!(
                        applied.property.property_id(),
                        PropertyId::Opacity | PropertyId::Filter(..)
                    )
                {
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
                    if needs_vars {
                        decls.push_str(&crate::render::svg::substitute_var_refs(
                            &css, &vars, 0,
                        ));
                    } else {
                        decls.push_str(&css);
                    }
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
                ancestors.insert(0, (tag_lower, id, class, attrs));
            }
        }
        i = j;
    }
    out
}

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
