//! CSS 文本 → 展平规则库。
//!
//! lightningcss 解析后递归下钻 `@layer`/`@supports`（条件求值通过才保留），
//! 把所有样式规则摊平成 [`FlatRule`] 并保留层叠所需的三个键：layer 序号、
//! specificity（selectors crate 直接给出）、文档顺序。`@media` 对视频合成
//! 没有语义，跳过。`:root` 的自定义属性单独抽出作为全局变量表。

use std::collections::HashMap;

use super::cascade::{SelectorSplit, split_selector};
use lightningcss::properties::Property;
use lightningcss::properties::custom::{Token, TokenList, TokenOrValue};
use lightningcss::rules::{CssRule, supports::SupportsCondition};
use lightningcss::selector::{Component, Selector, SelectorList};
use lightningcss::stylesheet::{ParserOptions, PrinterOptions, StyleSheet};
use lightningcss::traits::{ParseWithOptions, ToCss};
use lightningcss::values::syntax::ParsedComponent;

/// 层叠顺序里 unlayered 规则的层号：CSS 规范里未分层规则排在所有
/// `@layer` 之上（后应用、获胜）。
pub const UNLAYERED: usize = usize::MAX;

pub struct CssStylesheet {
    pub rules: Vec<FlatRule>,
    pub marker_any: bool,
    /// `:root` 与 `@property initial-value` 提供的自定义属性
    /// （文档顺序，后者覆盖前者）。
    pub root_vars: HashMap<String, TokenList<'static>>,
    /// `@font-face` 声明（文档顺序）——html 通道的文档字体来源。
    pub font_faces: Vec<CssFontFace>,
    /// 顶层 `@layer` 名 → 层号（登记顺序即优先级顺序）。
    top_layers: HashMap<String, usize>,
}

/// 一条 `@font-face`：族名 + `src` 里的 url 候选（文档序，`local()` 不收）。
/// 字重/字形描述符不带：字体文件自身的 OS/2 元数据即选面依据（Google
/// Fonts 每个字重给独立的静态实例）。
pub struct CssFontFace {
    pub family: String,
    pub urls: Vec<String>,
}

/// 一条展平后的样式规则。
pub struct FlatRule {
    /// 文档顺序（同层同 specificity 时后者胜）。
    pub order: usize,
    /// `@layer` 序号；[`UNLAYERED`] 表示未分层。
    pub layer: usize,
    pub selectors: Vec<Selector<'static>>,
    pub splits: Vec<SelectorSplit>,
    pub declarations: Vec<Property<'static>>,
    pub important: Vec<Property<'static>>,
}

impl CssStylesheet {
    pub fn parse(css: &str) -> anyhow::Result<Self> {
        // lightningcss alpha.72 的 StyleSheet 借用输入（'i 贯穿规则、声明、
        // token）。alpha 阶段没有 into_owned()，这里泄漏输入文本换取
        // 'static：样式表与引擎同生命周期，文本体量是 KB 级，可接受。
        let owned: &'static str = Box::leak(css.to_string().into_boxed_str());
        // 错误恢复：浏览器按规范跳过非法规则继续解析（嵌套 composition 的
        // `<style>` 可能带 `@import`，拼进宿主级联后位置非法；页面里也常见
        // 实验语法）。严格模式下一条坏规则会让整帧渲染失败。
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
            root_vars: HashMap::new(),
            font_faces: Vec::new(),
            top_layers: HashMap::new(),
        };
        out.walk(&sheet.rules.0, UNLAYERED, None);
        out.marker_any = out
            .rules
            .iter()
            .any(|r| r.selectors.iter().any(crate::css::cascade::selector_has_marker));
        Ok(out)
    }

    /// `parent` 是外层样式规则的选择器（CSS 嵌套上下文）：内层 `&` 选择器
    /// 与 `NestedDeclarations` 都落到它头上。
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
                    // 嵌套层名按点路径登记（"a" 内的 "b" → "a.b"）；同层
                    // 复用同一层号，保证层内源顺序参与层叠。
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
                    // 视频合成没有媒体语义；debug 级日志帮助发现意外用法。
                    log::debug!("css: @media 规则在视频合成中无语义，已跳过");
                }
                CssRule::Property(prop) => {
                    // @property 的 initial-value 并入根变量表：tailwind 用
                    // 它给 --tw-shadow 等提供默认值。prop.name 已是 DashedIdent。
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
                // @keyframes 等在脚本动画模型之外，第一阶段不支持。
                _ => {}
            }
        }
    }

    /// 登记层名并返回其层号。顶层声明（父层为 UNLAYERED）按登记顺序分配
    /// 新号；嵌套层沿用父层号（暂不区分嵌套层的独立顺序）。
    fn layer_index(&mut self, path: &str, parent: usize) -> usize {
        if parent == UNLAYERED {
            let next = self.top_layers.len();
            *self.top_layers.entry(path.to_string()).or_insert(next)
        } else {
            parent
        }
    }
}

/// 求值器能力表：我们支持 color-mix 与 LAB 系颜色，因此
/// `@supports (color: color-mix(in oklab, ...))` 应当选中——这正是
/// tailwind v4 输出渐进增强分支的方式。其余浏览器能力探测一律视为
/// 不成立（如 `-webkit-hyphens`、`contain-intrinsic-size`）。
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

/// CSS 嵌套内层选择器：只支持纯 `&`（隐式嵌套声明块）；带后代组合器
/// 的嵌套选择器第一阶段不支持。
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

/// 过滤掉带组合器/伪元素等暂不支持结构的 selector 分支。
/// 返回空表示整条规则没有任何可匹配分支。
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
    // 组合器（后代/子/兄弟）由 cascade 的右到左匹配处理，这里只剔除
    // 静态合成里没有载体的伪元素/伪类分支。
    for comp in selector.iter_raw_match_order() {
        match comp {
            Component::PseudoElement(pe) => {
                if !matches!(pe, lightningcss::selector::PseudoElement::Marker) {
                    return false;
                }
            }
            // hover/active 等伪类在静态合成里无意义，分支作废；:root 由
            // parcel_selectors 的 Component::Root 表达，走默认分支放行。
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
                // 复杂 initial 值（Image/Transform 等）先序列化回字符串再按
                // token 流取出，仅在非常规 @property 中出现。TokenList 借用
                // 输入，泄漏这段小文本换 'static（与样式表同策略）。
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
