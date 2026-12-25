
use std::collections::HashMap;

use super::cascade::{SelectorSplit, split_selector};
use lightningcss::properties::Property;
use lightningcss::properties::custom::{CustomPropertyName, Token, TokenList, TokenOrValue};
use lightningcss::rules::{CssRule, supports::SupportsCondition};
use lightningcss::selector::{Component, Selector, SelectorList};
use lightningcss::stylesheet::{ParserOptions, PrinterOptions, StyleSheet};
use lightningcss::traits::{ParseWithOptions, ToCss};
use lightningcss::values::syntax::ParsedComponent;

pub const UNLAYERED: usize = usize::MAX;

pub struct CssStylesheet {
    pub rules: Vec<FlatRule>,
    pub marker_any: bool,
    pub has_custom_props: bool,
    pub root_vars: HashMap<String, TokenList<'static>>,
    pub font_faces: Vec<CssFontFace>,
    top_layers: HashMap<String, usize>,
}

pub struct CssFontFace {
    pub family: String,
    pub urls: Vec<String>,
}

pub struct FlatRule {
    pub order: usize,
    pub layer: usize,
    pub selectors: Vec<Selector<'static>>,
    pub splits: Vec<SelectorSplit>,
    pub declarations: Vec<Property<'static>>,
    pub important: Vec<Property<'static>>,
}

impl CssStylesheet {
    pub fn parse(css: &str) -> anyhow::Result<Self> {
        let owned: &'static str = Box::leak(css.to_string().into_boxed_str());
        let sheet = StyleSheet::parse(
            owned,
            ParserOptions {
                error_recovery: true,
                ..ParserOptions::default()
            },
        )
        .map_err(|e| anyhow::anyhow!("CSS 解析失败: {e:?}"))?;
        let mut out = Self {
            rules: Vec::new(),
            marker_any: false,
            has_custom_props: false,
            root_vars: HashMap::new(),
            font_faces: Vec::new(),
            top_layers: HashMap::new(),
        };
        out.walk(&sheet.rules.0, UNLAYERED, None);
        out.marker_any = out
            .rules
            .iter()
            .any(|r| r.selectors.iter().any(crate::css::cascade::selector_has_marker));
        out.has_custom_props = out.rules.iter().any(|r| {
            r.declarations
                .iter()
                .chain(r.important.iter())
                .any(|p| matches!(p, Property::Custom(c) if matches!(c.name, CustomPropertyName::Custom(_))))
        });
        Ok(out)
    }

    fn walk(
        &mut self,
        rules: &[CssRule<'static>],
        layer: usize,
        parent: Option<&[Selector<'static>]>,
    ) {
        for rule in rules {
            match rule {
                CssRule::Style(style) => {
                    let selectors = match parent {
                        None => supported_selectors(&style.selectors),
                        Some(parent) => nested_selectors(&style.selectors, parent),
                    };
                    if !selectors.is_empty() {
                        self.rules.push(FlatRule {
                            order: self.rules.len(),
                            layer,
                            selectors: selectors.clone(),
                            splits: selectors
                                .iter()
                                .map(|sel| split_selector(sel))
                                .collect(),
                            declarations: style.declarations.declarations.clone(),
                            important: style.declarations.important_declarations.clone(),
                        });
                    }
                    self.walk(&style.rules.0, layer, Some(&selectors));
                }
                CssRule::NestedDeclarations(block) => {
                    let Some(parent) = parent else {
                        continue;
                    };
                    self.rules.push(FlatRule {
                        order: self.rules.len(),
                        layer,
                        selectors: parent.to_vec(),
                        splits: parent
                            .iter()
                            .map(|sel| split_selector(sel))
                            .collect(),
                        declarations: block.declarations.declarations.clone(),
                        important: block.declarations.important_declarations.clone(),
                    });
                }
                CssRule::LayerBlock(block) => {
                    let child_layer = match &block.name {
                        Some(name) => self.layer_index(&name.0.join("."), layer),
                        None => layer,
                    };
                    self.walk(&block.rules.0, child_layer, parent);
                }
                CssRule::LayerStatement(stmt) => {
                    for name in &stmt.names {
                        self.layer_index(&name.0.join("."), layer);
                    }
                }

                CssRule::Supports(supports) => {
                    if supports_condition_holds(&supports.condition) {
                        self.walk(&supports.rules.0, layer, parent);
                    }
                }
                CssRule::Media(_) => {
                    log::debug!("css: @media 规则在视频合成中无语义，已跳过");
                }
                CssRule::Property(prop) => {
                    if let Some(initial) = &prop.initial_value {
                        let tokens = parsed_component_to_tokens(initial);
                        let key = prop.name.0.trim_start_matches("--").to_string();
                        self.root_vars.insert(key, tokens);
                    }
                }
                CssRule::FontFace(face) => {
                    use lightningcss::rules::font_face::{FontFaceProperty, Source};
                    let mut family = None;
                    let mut urls = Vec::new();
                    for prop in &face.properties {
                        match prop {
                            FontFaceProperty::FontFamily(name) => {
                                family = name
                                    .to_css_string(PrinterOptions::default())
                                    .ok()
                                    .map(|s| s.trim_matches(|c| c == '"' || c == '\'').to_string());
                            }
                            FontFaceProperty::Source(sources) => {
                                for source in sources {
                                    if let Source::Url(src) = source {
                                        urls.push(src.url.url.to_string());
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    if let Some(family) = family.filter(|f| !f.is_empty())
                        && !urls.is_empty()
                    {
                        self.font_faces.push(CssFontFace { family, urls });
                    }
                }
                _ => {}
            }
        }
    }

    fn layer_index(&mut self, path: &str, parent: usize) -> usize {
        if parent == UNLAYERED {
            let next = self.top_layers.len();
            *self.top_layers.entry(path.to_string()).or_insert(next)
        } else {
            parent
        }
    }
}

fn supports_condition_holds(condition: &SupportsCondition) -> bool {
    match condition {
        SupportsCondition::Not(inner) => !supports_condition_holds(inner),
        SupportsCondition::And(list) => list.iter().all(supports_condition_holds),
        SupportsCondition::Or(list) => list.iter().any(supports_condition_holds),
        SupportsCondition::Declaration { value, .. } => {
            let v: &str = value.as_ref();
            v.contains("color-mix")
                || v.contains("oklab")
                || v.contains("oklch")
                || v.contains("lab(")
        }
        SupportsCondition::Selector(_) | SupportsCondition::Unknown(_) => false,
    }
}

fn nested_selectors(
    list: &SelectorList<'static>,
    parent: &[Selector<'static>],
) -> Vec<Selector<'static>> {
    let only_nesting = list.0.iter().all(|s| {
        s.iter_raw_match_order()
            .all(|c| matches!(c, Component::Nesting))
    });
    if only_nesting && !list.0.is_empty() {
        parent.to_vec()
    } else {
        Vec::new()
    }
}

fn supported_selectors(list: &SelectorList<'static>) -> Vec<Selector<'static>> {
    list.0
        .iter()
        .filter(|s| selector_is_supported(s))
        .cloned()
        .collect()
}

pub fn sheet_has_has_rules(sheet: &CssStylesheet) -> bool {
    sheet.rules.iter().any(|rule| {
        rule.selectors.iter().any(|sel| {
            sel.iter_raw_match_order()
                .any(|c| matches!(c, Component::Has(_)))
        })
    })
}

fn selector_is_supported(selector: &Selector<'static>) -> bool {
    for comp in selector.iter_raw_match_order() {
        match comp {
            Component::PseudoElement(pe) => {
                if !matches!(pe, lightningcss::selector::PseudoElement::Marker) {
                    return false;
                }
            }
            Component::NonTSPseudoClass(_) => return false,
            Component::Slotted(..) | Component::Part(..) | Component::Host(..) => return false,
            _ => {}
        }
    }
    true
}

fn parsed_component_to_tokens(comp: &ParsedComponent<'static>) -> TokenList<'static> {
    fn push(tokens: &mut Vec<TokenOrValue<'static>>, comp: &ParsedComponent<'static>) {
        match comp {
            ParsedComponent::TokenList(tl) => tokens.extend(tl.0.iter().cloned()),
            ParsedComponent::Length(l) => {
                if let lightningcss::values::length::Length::Value(unit) = l {
                    tokens.push(TokenOrValue::Length(unit.clone()));
                }
            }
            ParsedComponent::Percentage(p) => tokens.push(TokenOrValue::Token(Token::Percentage {
                has_sign: false,
                unit_value: p.0,
                int_value: None,
            })),
            ParsedComponent::Number(n) => tokens.push(TokenOrValue::Token(Token::Number {
                has_sign: *n < 0.0,
                value: *n,
                int_value: None,
            })),
            ParsedComponent::Color(c) => tokens.push(TokenOrValue::Color(c.clone())),
            other => {
                if let Ok(s) = other.to_css_string(PrinterOptions::default()) {
                    let leaked: &'static str = Box::leak(s.into_boxed_str());
                    if let Ok(tl) =
                        TokenList::parse_string_with_options(leaked, ParserOptions::default())
                    {
                        tokens.extend(tl.0.iter().cloned());
                    }
                }
            }
        }
    }
    let mut tokens = Vec::new();
    push(&mut tokens, comp);
    TokenList(tokens)
}
