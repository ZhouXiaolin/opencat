
mod cascade;
mod eval;
mod eval_units;
mod font_mentions;
mod property_semantics;
mod stylesheet;
mod to_node_style;
mod to_taffy;

pub use cascade::{
    AppliedDeclaration, HasNode, HasOwnedNode, SelectorContext, SelectorNode, match_rules_ctx,
};
pub use eval::VarSource;
pub use eval_units::to_px as css_text_to_px;
pub use font_mentions::{css_font_mentions, font_face_blocks, rewrite_font_face_family};
pub use property_semantics::{origin_px_to_fractions, parse_css_transform};
pub use stylesheet::{CssStylesheet, sheet_has_has_rules};
pub use to_node_style::{background_from_css, box_shadow_from_css};
pub(crate) use eval::literal_text;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use crate::style::NodeStyle;
use lightningcss::properties::Property;
use lightningcss::properties::contain::ContainerType;
use lightningcss::properties::custom::{CustomPropertyName, TokenList};

pub type CssVars = HashMap<String, lightningcss::properties::custom::TokenList<'static>>;

#[derive(Debug, Clone)]
pub struct EvalContext {
    pub viewport: (f32, f32),
    pub query_container: Option<(f32, f32)>,
    pub rem_base: f32,
    pub em_base: f32,
    pub svg_filters: Option<Arc<HashMap<String, (f32, f32)>>>,
}

impl Default for EvalContext {
    fn default() -> Self {
        Self {
            viewport: (1920.0, 1080.0),
            query_container: None,
            rem_base: 16.0,
            em_base: 16.0,
            svg_filters: None,
        }
    }
}

impl EvalContext {
    pub fn query_size(&self) -> (f32, f32) {
        self.query_container.unwrap_or(self.viewport)
    }
}

fn apply_declaration(
    style: &mut NodeStyle,
    taffy_style: &mut taffy::Style,
    property: &Property<'static>,
    vars: &mut HashMap<String, lightningcss::properties::custom::TokenList<'static>>,
    ctx: &EvalContext,
) {
    match property {
        Property::Custom(custom) if matches!(custom.name, CustomPropertyName::Custom(_)) => {
            if let CustomPropertyName::Custom(name) = &custom.name {
                let key = name.0.trim_start_matches("--").to_string();
                vars.insert(key, custom.value.clone());
            }
        }
        other => apply_value(style, taffy_style, other, &*vars, ctx),
    }
}

fn border_used_px(px: f32) -> f32 {
    if px <= 0.0 {
        0.0
    } else {
        px.floor().max(1.0)
    }
}

static WARN_SEEN: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

pub(crate) fn warn_dedup(message: String) {
    let seen = WARN_SEEN.get_or_init(|| Mutex::new(HashSet::new()));
    if seen
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(message.clone())
    {
        log::warn!("{message}");
    }
}

fn apply_value<V: VarSource + ?Sized>(
    style: &mut NodeStyle,
    taffy_style: &mut taffy::Style,
    property: &Property<'static>,
    vars: &V,
    ctx: &EvalContext,
) {
    match property {
        Property::ContainerType(kind) => {
            style.container_type = match kind {
                ContainerType::InlineSize => Some(crate::style::ContainerType::InlineSize),
                ContainerType::Size => Some(crate::style::ContainerType::Size),
                _ => None,
            };
        }
        Property::MaskImage(images, _) => {
            style.mask_image = to_node_style::mask_image_from_css(images.first());
        }
        Property::Mask(masks, _) => {
            style.mask_image =
                masks.first().and_then(to_node_style::mask_shorthand_from_css);
        }
        Property::Custom(cp) => to_node_style::apply_custom_property(style, cp, vars, ctx),
        other => {
            for typed in eval::resolve_to_typed(other, vars, ctx) {
                let is_layout = to_taffy::apply_property(taffy_style, &typed, ctx);
                if !is_layout || needs_node_style_pass(&typed) {
                    to_node_style::apply_property(style, &typed, ctx);
                }
                if is_layout {
                    to_node_style::sync_layout_from_taffy(style, taffy_style, &typed, ctx);
                }
            }
        }
    }
}

fn needs_node_style_pass(property: &Property<'static>) -> bool {
    matches!(
        property,
        Property::Display(_)
            | Property::Position(_)
            | Property::Overflow(_)
            | Property::OverflowX(_)
            | Property::OverflowY(_)
            | Property::Border(_)
            | Property::BorderWidth(_)
            | Property::BorderTopWidth(_)
            | Property::BorderRightWidth(_)
            | Property::BorderBottomWidth(_)
            | Property::BorderLeftWidth(_)
    )
}

#[derive(Debug)]
pub struct VarDeps {
    pub own: Arc<CssVars>,
    pub own_text: Vec<(String, String)>,
    decls: Vec<Property<'static>>,
    ctx: EvalContext,
    parent_font_px: Option<f32>,
}

impl VarDeps {
    fn capture(
        decls: &[&Property<'static>],
        root_vars: Option<&CssVars>,
        ctx: &EvalContext,
        parent_font_px: Option<f32>,
    ) -> Option<Self> {
        let mut own = root_vars.cloned().unwrap_or_default();
        for property in decls {
            if let Property::Custom(custom) = property
                && let CustomPropertyName::Custom(name) = &custom.name
            {
                own.insert(
                    name.0.trim_start_matches("--").to_string(),
                    custom.value.clone(),
                );
            }
        }
        let has_unparsed = decls
            .iter()
            .any(|p| matches!(p, Property::Unparsed(_)));
        if !has_unparsed && own.is_empty() {
            return None;
        }
        let decls: Vec<Property<'static>> = decls
            .iter()
            .filter(|p| {
                !matches!(p, Property::Custom(c) if matches!(c.name, CustomPropertyName::Custom(_)))
            })
            .map(|p| (*p).clone())
            .collect();
        let own_text = own
            .iter()
            .filter_map(|(key, tokens)| {
                let text = eval::literal_text(tokens, ctx)?;
                Some((format!("--{key}"), text.trim().to_string()))
            })
            .collect();
        Some(Self {
            own: Arc::new(own),
            own_text,
            decls,
            ctx: ctx.clone(),
            parent_font_px,
        })
    }
}

#[derive(Debug)]
pub struct VarLink {
    vars: Arc<CssVars>,
    parent: Option<Arc<VarLink>>,
    pub scripted: bool,
}

impl VarLink {
    pub fn push(parent: Option<Arc<VarLink>>, vars: Arc<CssVars>, scripted: bool) -> Arc<Self> {
        let scripted = scripted || parent.as_ref().is_some_and(|link| link.scripted);
        Arc::new(Self {
            vars,
            parent,
            scripted,
        })
    }

    pub fn flatten(&self) -> CssVars {
        let mut chain: Vec<&VarLink> = Vec::new();
        let mut link = Some(self);
        while let Some(current) = link {
            chain.push(current);
            link = current.parent.as_deref();
        }
        let mut out = CssVars::new();
        for current in chain.into_iter().rev() {
            for (key, value) in current.vars.iter() {
                out.insert(key.clone(), value.clone());
            }
        }
        out
    }
}

impl VarSource for VarLink {
    fn var(&self, key: &str) -> Option<&TokenList<'static>> {
        let mut link = Some(self);
        while let Some(current) = link {
            if let Some(value) = current.vars.get(key) {
                return Some(value);
            }
            link = current.parent.as_deref();
        }
        None
    }
}

pub fn parse_custom_value(name: &str, value: &str) -> Option<TokenList<'static>> {
    use lightningcss::properties::PropertyId;
    use lightningcss::traits::IntoOwned;
    let id = PropertyId::Custom(CustomPropertyName::Custom(
        lightningcss::values::ident::DashedIdent(name.to_string().into()),
    ));
    match Property::parse_string(
        id,
        value,
        lightningcss::stylesheet::ParserOptions::default(),
    ) {
        Ok(Property::Custom(custom)) => Some(custom.value.into_owned()),
        _ => None,
    }
}

pub fn replay_var_deps<V: VarSource + ?Sized>(style: &mut NodeStyle, deps: &VarDeps, vars: &V) {
    if deps.decls.is_empty() {
        return;
    }
    let (mut taffy_style, fp) = style
        .css_layout
        .take()
        .map(|layout| (layout.0, layout.1))
        .unwrap_or_else(|| (to_taffy::initial_style(), crate::style::CssLayoutFp::default()));
    style.transforms.clear();
    style.transforms_indep.clear();
    style.background_layers.clear();
    style.bg_position_list.clear();
    style.bg_repeat_list.clear();
    style.bg_size_list.clear();
    style.backdrop_filter.ops.clear();
    style.svg_paint_css = None;
    let mut ctx = deps.ctx.clone();
    let early = |p: &&Property<'static>| deps.parent_font_px.is_some() && is_font_size(p);
    if let Some(parent) = deps.parent_font_px {
        ctx.em_base = parent;
        for property in deps.decls.iter().filter(early) {
            apply_value(style, &mut taffy_style, property, vars, &ctx);
        }
        ctx.em_base = style.text_px.unwrap_or(parent);
    }
    for property in deps.decls.iter().filter(|p| !early(p)) {
        apply_value(style, &mut taffy_style, property, vars, &ctx);
    }
    to_node_style::apply_background_size_to_layers(style);
    style.css_layout = Some(crate::style::CssLayout(taffy_style, fp));
}

fn is_font_size(property: &Property<'static>) -> bool {
    match property {
        Property::FontSize(_) => true,
        Property::Unparsed(unparsed) => {
            unparsed.property_id == lightningcss::properties::PropertyId::FontSize
        }
        _ => false,
    }
}

fn apply_declarations(
    style: &mut NodeStyle,
    taffy_style: &mut taffy::Style,
    decls: &[&Property<'static>],
    vars: &mut HashMap<String, lightningcss::properties::custom::TokenList<'static>>,
    base: &EvalContext,
    parent_font_px: Option<f32>,
) {
    let mut ctx = base.clone();
    if let Some(parent) = parent_font_px {
        ctx.em_base = parent;
    }
    let early = |p: &Property<'static>| {
        matches!(p, Property::Custom(_)) || (parent_font_px.is_some() && is_font_size(p))
    };
    for property in decls.iter().filter(|p| early(p)) {
        apply_declaration(style, taffy_style, property, vars, &ctx);
    }
    if let Some(parent) = parent_font_px {
        ctx.em_base = style.text_px.unwrap_or(parent);
    }
    for property in decls.iter().filter(|p| !early(p)) {
        apply_declaration(style, taffy_style, property, vars, &ctx);
    }
}

fn parse_inline_block(css: &str) -> Option<lightningcss::declaration::DeclarationBlock<'static>> {
    let owned: &'static str = Box::leak(css.to_string().into_boxed_str());
    match lightningcss::declaration::DeclarationBlock::parse_string(
        owned,
        lightningcss::stylesheet::ParserOptions::default(),
    ) {
        Ok(block) => Some(block),
        Err(err) => {
            log::warn!("css: 内联 style 解析失败，已忽略：{err:?}");
            None
        }
    }
}

#[derive(Clone)]
pub struct CssEngine {
    sheet: Arc<CssStylesheet>,
    ctx: EvalContext,
}

impl CssEngine {
    pub fn sheet_arc(&self) -> Arc<CssStylesheet> {
        Arc::clone(&self.sheet)
    }

    pub fn viewport(&self) -> (f32, f32) {
        self.ctx.viewport
    }

    pub fn set_svg_filters(&mut self, defs: HashMap<String, (f32, f32)>) {
        self.ctx.svg_filters = Some(Arc::new(defs));
    }

    pub fn svg_filters(&self) -> Option<Arc<HashMap<String, (f32, f32)>>> {
        self.ctx.svg_filters.clone()
    }
}

const UA_CSS: &str = concat!(
    "h1 { font-size: 32px; font-weight: 700; }\n",
    "h2 { font-size: 24px; font-weight: 700; }\n",
    "h3 { font-size: 18.72px; font-weight: 700; }\n",
    "h4 { font-size: 16px; font-weight: 700; }\n",
    "h5 { font-size: 13.28px; font-weight: 700; }\n",
    "h6 { font-size: 10.72px; font-weight: 700; }\n",
    "b, strong { font-weight: 700; }\n",
    "i, em { font-style: italic; }\n",
    "u, ins { text-decoration: underline; }\n",
    "li { display: list-item; }\n",
    "ul { list-style-type: disc; }\n",
    "ol { list-style-type: decimal; }\n",
    "[hidden] { display: none; }\n",
    "input[type=range] { display: inline-block; width: 129px; height: 16px; ",
    "position: relative; background: linear-gradient(to right, #b9b9b9, #b9b9b9) ",
    "center / 100% 4px no-repeat; }\n",
);

fn ua_sheet() -> &'static CssStylesheet {
    use std::sync::OnceLock;
    static SHEET: OnceLock<CssStylesheet> = OnceLock::new();
    SHEET.get_or_init(|| CssStylesheet::parse(UA_CSS).expect("内置 UA 样式表解析失败"))
}

impl CssEngine {
    pub fn from_css_text(css: &str, ctx: EvalContext) -> anyhow::Result<Self> {
        Ok(Self {
            sheet: Arc::new(CssStylesheet::parse(css)?),
            ctx,
        })
    }

    pub fn compute_node_style_ctx(
        &self,
        class_name: &str,
        element_id: &str,
        tag: &str,
        ctx: &cascade::SelectorContext<'_>,
        inline_style: Option<&str>,
    ) -> (NodeStyle, CssVars) {
        let matched = if tag.is_empty() {
            Vec::new()
        } else {
            cascade::match_rules_ctx(&self.sheet, class_name, element_id, tag, ctx)
        };
        let mut ua = cascade::match_rules_ctx(ua_sheet(), class_name, element_id, tag, ctx);
        for decl in &mut ua {
            decl.layer = 0;
        }
        ua.extend(matched);
        let matched = cascade::sort_and_dedup(ua);
        let mut marker_decls = cascade::match_marker_rules(self.sheet.as_ref(), class_name, element_id, tag, ctx);
        marker_decls.extend(cascade::match_marker_rules(ua_sheet(), class_name, element_id, tag, ctx));
        let marker_decls = cascade::sort_and_dedup(marker_decls);
        let mut style = NodeStyle {
            id: element_id.to_string(),
            ..NodeStyle::default()
        };
        let mut taffy_style = to_taffy::initial_style();
        let mut vars = ctx
            .inherited_vars
            .cloned()
            .unwrap_or_else(|| self.sheet.root_vars.clone());

        let inline = inline_style.and_then(parse_inline_block);
        let decls: Vec<&Property<'static>> = matched
            .iter()
            .map(|decl| &decl.property)
            .chain(inline.iter().flat_map(|block| {
                block
                    .declarations
                    .iter()
                    .chain(block.important_declarations.iter())
            }))
            .collect();
        let eval_ctx = EvalContext {
            query_container: ctx.query_container,
            ..self.ctx.clone()
        };
        apply_declarations(
            &mut style,
            &mut taffy_style,
            &decls,
            &mut vars,
            &eval_ctx,
            ctx.parent_font_px,
        );
        for decl in &marker_decls {
            if let Property::Color(color) = &decl.property {
                style.marker_color = to_node_style::color_token(color);
            }
        }
        to_node_style::apply_background_size_to_layers(&mut style);
        style.css_layout = Some(crate::style::CssLayout::sourced(taffy_style));
        style.var_deps = VarDeps::capture(
            &decls,
            ctx.tree_root.then_some(&self.sheet.root_vars),
            &eval_ctx,
            ctx.parent_font_px,
        )
        .map(Arc::new);
        (style, vars)
    }

    pub fn apply_inline_style(
        &self,
        style: &mut NodeStyle,
        css: &str,
        parent_font_px: Option<f32>,
        vars: &mut CssVars,
    ) {
        let Some(block) = parse_inline_block(css) else {
            return;
        };
        let mut taffy_style = style
            .css_layout
            .take()
            .map(|layout| layout.0)
            .unwrap_or_else(to_taffy::initial_style);
        let decls: Vec<&Property<'static>> = block
            .declarations
            .iter()
            .chain(block.important_declarations.iter())
            .collect();
        apply_declarations(
            style,
            &mut taffy_style,
            &decls,
            vars,
            &self.ctx,
            parent_font_px,
        );
        to_node_style::apply_background_size_to_layers(style);
        style.css_layout = Some(crate::style::CssLayout::sourced(taffy_style));
    }
}
