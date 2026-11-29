//! 选择器匹配与层叠排序。
//!
//! 排序键按 CSS 层叠规范：`!important` > layer > specificity > 源顺序，
//! 全部升序、后者胜。specificity 直接取 selectors crate 的打包值
//! （class/attr 位与元素位不重叠，整数字典序等价于 (a,b,c) 字典序）。
//! unlayered 规则的层号是 usize::MAX，在层键里自然排到最高优先。
//!
//! 匹配语义（docs/html-align/DESIGN.md）：支持完整组合器链——后代（空格）、
//! 子（`>`）、相邻（`+`）、通用（`~`）——按右到左经典算法，需要节点在文档
//! 树里的祖先链与前部兄弟链上下文（[`SelectorContext`]）。伪元素/伪类仍
//! 在解析层被丢弃（stylesheet.rs `selector_is_supported`）。

use super::stylesheet::CssStylesheet;
use lightningcss::properties::Property;
use lightningcss::selector::{Combinator, Component, Selector};
use parcel_selectors::attr::{AttrSelectorOperator, ParsedCaseSensitivity};

/// 排序后的单条声明。
pub struct AppliedDeclaration {
    pub property: Property<'static>,
    pub important: bool,
    pub layer: usize,
    pub specificity: u32,
    pub order: usize,
}

/// 树位置信息：祖先/兄弟链上的一员（HTML 语义标签名 + id + class 串 +
/// 属性表）。属性表在 HTML 提取结果中有内容（`data-*` 等原文属性）；
/// 传空切片，属性选择器因此永不命中，行为与引入前一致。
#[derive(Clone, Copy, Debug)]
pub struct SelectorNode<'a> {
    pub tag: &'a str,
    pub id: &'a str,
    pub classes: &'a str,
    pub attrs: &'a [(String, String)],
    pub is_element: bool,
}

/// 一个节点的级联匹配上下文。空 context（全部缺省）时组合器永不命中，
/// 行为退化为旧的单 compound 匹配。
#[derive(Clone, Copy, Default)]
pub struct SelectorContext<'a> {
    /// 祖先链（近→远，[0] = 父）。
    pub ancestors: &'a [SelectorNode<'a>],
    /// 前部兄弟链（近→远，[0] = 紧邻前兄）。
    pub prev_siblings: &'a [SelectorNode<'a>],
    /// tag 别名：HTML 根节点同时匹配 html/body 规则。
    pub tag_aliases: &'a [&'a str],
    /// subject 节点自身的属性（`[data-*="…"]` 等；脚本新建节点为空）。
    pub subject_attrs: &'a [(String, String)],
    pub has_nodes: Option<&'a [HasNode<'a>]>,
    pub has_subject: Option<usize>,
    /// 父元素的计算字号：`em` 单位的求值基准（HTML 通道由 DOM 构建期的
    /// 字号栈给出；None 时 em 按 rem 基准）。
    pub parent_font_px: Option<f32>,
    /// 父元素的计算自定义属性表：自定义属性沿祖先链继承（HTML 通道由 DOM
    /// 构建期的变量栈给出；None 时以样式表根变量为起点）。
    pub inherited_vars: Option<&'a super::CssVars>,
    /// 树形层叠（HTML 通道）的根节点：根变量表归它所有，resolve 期的变量
    /// 继承链以它为底。无树上下文不建链。
    pub tree_root: bool,
    /// 最近尺寸查询容器的内容盒尺寸。CSS `cqw`/`cqh` 按它求值。
    /// 无尺寸查询容器时回退到合成视口。
    pub query_container: Option<(f32, f32)>,
    pub next_element_siblings: usize,
    pub next_same_tag: usize,
    pub has_children: bool,
    pub subject_tag: &'a str,
}

pub fn selector_has_marker(selector: &Selector<'static>) -> bool {
    selector
        .iter_raw_match_order()
        .any(|c| matches!(c, Component::PseudoElement(lightningcss::selector::PseudoElement::Marker)))
}

/// 带树上下文的命中收集。
pub fn match_rules_ctx(
    sheet: &CssStylesheet,
    class_name: &str,
    element_id: &str,
    tag: &str,
    ctx: &SelectorContext<'_>,
) -> Vec<AppliedDeclaration> {
    let classes: ahash::HashSet<&str> = class_name.split_whitespace().collect();
    let mut out: Vec<AppliedDeclaration> = Vec::new();
    for rule in &sheet.rules {
        if rule
            .selectors
            .iter()
            .all(|sel| selector_has_marker(sel) || !selector_matches(sel, &classes, element_id, tag, ctx))
        {
            continue;
        }
        let specificity = rule
            .selectors
            .iter()
            .map(|sel| sel.specificity())
            .max()
            .unwrap_or(0);
        for property in &rule.declarations {
            out.push(AppliedDeclaration {
                property: property.clone(),
                important: false,
                layer: rule.layer,
                specificity,
                order: rule.order,
            });
        }
        for property in &rule.important {
            out.push(AppliedDeclaration {
                property: property.clone(),
                important: true,
                layer: rule.layer,
                specificity,
                order: rule.order,
            });
        }
    }
    out.sort_by(|a, b| {
        (a.important, a.layer, a.specificity, a.order).cmp(&(
            b.important,
            b.layer,
            b.specificity,
            b.order,
        ))
    });
    sort_and_dedup(out)
}

pub fn match_marker_rules(
    sheet: &CssStylesheet,
    class_name: &str,
    element_id: &str,
    tag: &str,
    ctx: &SelectorContext<'_>,
) -> Vec<AppliedDeclaration> {
    let classes: ahash::HashSet<&str> = class_name.split_whitespace().collect();
    let mut out: Vec<AppliedDeclaration> = Vec::new();
    for rule in &sheet.rules {
        if rule
            .selectors
            .iter()
            .all(|sel| !selector_has_marker(sel) || !selector_matches(sel, &classes, element_id, tag, ctx))
        {
            continue;
        }
        let specificity = rule
            .selectors
            .iter()
            .map(|sel| sel.specificity())
            .max()
            .unwrap_or(0);
        for property in &rule.declarations {
            out.push(AppliedDeclaration {
                property: property.clone(),
                important: false,
                layer: rule.layer,
                specificity,
                order: rule.order,
            });
        }
        for property in &rule.important {
            out.push(AppliedDeclaration {
                property: property.clone(),
                important: true,
                layer: rule.layer,
                specificity,
                order: rule.order,
            });
        }
    }
    out.sort_by(|a, b| {
        (a.important, a.layer, a.specificity, a.order).cmp(&(
            b.important,
            b.layer,
            b.specificity,
            b.order,
        ))
    });
    sort_and_dedup(out)
}

/// 已按层叠键升序的声明做属性级去重；多张样式表（作者 + UA 兜底）合并后
/// 复用同一段排序管道。
pub fn sort_and_dedup(out: Vec<AppliedDeclaration>) -> Vec<AppliedDeclaration> {
    // 层叠去重：每个属性只保留排序后的胜者（后者胜）。width 这类单值
    // 字段重复写天然覆盖，但 box-shadow 这类列表字段是 push 语义，重复
    // 声明会把阴影叠加绘制。--tw-* 变量键不同、互不去重，仍按声明序进
    // vars；shorthand 与 longhand 是不同 id，各自去重后靠稳定排序的
    // 「先简写后长写」应用顺序保证覆盖。
    let mut kept: Vec<AppliedDeclaration> = Vec::with_capacity(out.len());
    for decl in out.into_iter().rev() {
        let pid = decl.property.property_id();
        if kept
            .iter()
            .any(|k: &AppliedDeclaration| k.property.property_id() == pid)
        {
            continue;
        }
        kept.push(decl);
    }
    kept.reverse();
    kept
}

/// 一个待匹配节点视图：subject 用（含别名与 text/image 对齐）。
struct SubjectInfo<'a> {
    tags: Vec<&'a str>,
    id: &'a str,
    classes: &'a ahash::HashSet<&'a str>,
    attrs: &'a [(String, String)],
    /// 文档根（`:root` 只命中它）。无树上下文每个节点都按根
    /// 处理——那里没有继承，`:root` 变量只能靠逐节点命中送达。
    is_root: bool,
}

fn subject_info<'a>(
    tag: &'a str,
    element_id: &'a str,
    classes: &'a ahash::HashSet<&'a str>,
    aliases: &'a [&'a str],
    attrs: &'a [(String, String)],
    is_root: bool,
) -> SubjectInfo<'a> {
    let mut tags = vec![tag];
    // 引擎节点名 → HTML 标签名对齐（text 在 DOM 里由 span 承载）。
    if tag == "text" {
        tags.push("span");
    }
    if tag == "image" {
        tags.push("img");
    }
    for alias in aliases {
        tags.push(alias);
    }
    SubjectInfo {
        tags,
        id: element_id,
        classes,
        attrs,
        is_root,
    }
}

/// 把 selector 的 match order 切成 compound 序列与连接组合器序列。
/// `iter_raw_match_order` 右到左：compounds[0] 是 subject。
fn split_selector<'a>(
    selector: &'a Selector<'static>,
) -> Option<(Vec<Vec<&'a Component<'static>>>, Vec<Combinator>)> {
    let mut compounds: Vec<Vec<&'a Component<'static>>> = Vec::new();
    let mut combinators: Vec<Combinator> = Vec::new();
    let mut current: Vec<&'a Component<'static>> = Vec::new();
    for comp in selector.iter_raw_match_order() {
        match comp {
            // 伪元素派生的内部组合器（::before 等在解析层已被丢弃）不算。
            Component::Combinator(c)
                if !matches!(
                    c,
                    Combinator::PseudoElement | Combinator::SlotAssignment | Combinator::Part
                ) =>
            {
                compounds.push(std::mem::take(&mut current));
                combinators.push(*c);
            }
            other => current.push(other),
        }
    }
    compounds.push(current);
    Some((compounds, combinators))
}

fn selector_matches(
    selector: &Selector<'static>,
    classes: &ahash::HashSet<&str>,
    element_id: &str,
    tag: &str,
    ctx: &SelectorContext<'_>,
) -> bool {
    let Some((compounds, combinators)) = split_selector(selector) else {
        return false;
    };
    let subject = subject_info(
        tag,
        element_id,
        classes,
        ctx.tag_aliases,
        ctx.subject_attrs,
        ctx.ancestors.is_empty(),
    );
    match_chain(&compounds, &combinators, 0, 0, &subject, ctx)
}

/// 右到左递归。`depth` = 当前 compound 的目标距 subject 的层数：
/// 0 = subject 本身，d ≥ 1 = ancestors[d-1]。后代组合器在祖先链上回溯，
/// 子组合器严格走父层；兄弟组合器只在 subject 层生效（祖先级兄弟链不
/// 追踪——语料近似，见 DESIGN.md）。
fn match_chain(
    compounds: &[Vec<&Component<'static>>],
    combinators: &[Combinator],
    idx: usize,
    depth: usize,
    subject: &SubjectInfo<'_>,
    ctx: &SelectorContext<'_>,
) -> bool {
    let matched = if depth == 0 {
        compound_matches_parts(&compounds[idx], subject, Some(&nth_ctx(ctx)), ctx)
    } else {
        ctx.ancestors.get(depth - 1).is_some_and(|node| {
            compound_matches_node(&compounds[idx], node, depth == ctx.ancestors.len(), ctx)
        })
    };
    if !matched {
        return false;
    }
    if idx == compounds.len() - 1 {
        return true;
    }
    match combinators[idx] {
        Combinator::Child => match_chain(compounds, combinators, idx + 1, depth + 1, subject, ctx),
        Combinator::Descendant => (depth + 1..=ctx.ancestors.len())
            .any(|d| match_chain(compounds, combinators, idx + 1, d, subject, ctx)),
        Combinator::NextSibling => {
            depth == 0
                && ctx.prev_siblings.first().is_some_and(|prev| {
                    let classes: ahash::HashSet<&str> = prev.classes.split_whitespace().collect();
                    let info = SubjectInfo {
                        tags: vec![prev.tag],
                        id: prev.id,
                        classes: &classes,
                        attrs: prev.attrs,
                        is_root: false,
                    };
                    compound_matches_parts(&compounds[idx + 1], &info, None, ctx)
                        && idx + 1 == compounds.len() - 1
                })
        }
        Combinator::LaterSibling => {
            depth == 0
                && ctx.prev_siblings.iter().any(|prev| {
                    let classes: ahash::HashSet<&str> = prev.classes.split_whitespace().collect();
                    let info = SubjectInfo {
                        tags: vec![prev.tag],
                        id: prev.id,
                        classes: &classes,
                        attrs: prev.attrs,
                        is_root: false,
                    };
                    compound_matches_parts(&compounds[idx + 1], &info, None, ctx)
                        && idx + 1 == compounds.len() - 1
                })
        }
        _ => false,
    }
}

fn nth_ctx(ctx: &SelectorContext<'_>) -> NthContext {
    NthContext {
        prev_element_siblings: ctx
            .prev_siblings
            .iter()
            .filter(|s| s.is_element)
            .count(),
        next_element_siblings: ctx.next_element_siblings,
        prev_same_tag: ctx
            .prev_siblings
            .iter()
            .filter(|s| s.is_element && s.tag == ctx.subject_tag)
            .count(),
        next_same_tag: ctx.next_same_tag,
        has_children: ctx.has_children,
    }
}

fn compound_matches_parts(
    parts: &[&Component<'static>],
    info: &SubjectInfo<'_>,
    nth: Option<&NthContext>,
    ctx: &SelectorContext<'_>,
) -> bool {
    parts.iter().all(|comp| match comp {
        Component::ExplicitUniversalType
        | Component::ExplicitAnyNamespace
        | Component::ExplicitNoNamespace => true,
        Component::PseudoElement(_) => true,
        Component::Combinator(Combinator::PseudoElement) => true,
        Component::LocalName(name) => {
            let n: &str = name.lower_name.as_ref();
            info.tags.iter().any(|t| *t == n)
        }
        Component::ID(id) => info.id == id.0.as_ref(),
        Component::Class(name) => info.classes.contains(name.0.as_ref()),
        Component::Root => info.is_root,
        Component::Negation(inner) => !inner.iter().any(|s| list_item_matches(s, info, ctx)),
        Component::Is(inner) | Component::Where(inner) => {
            inner.iter().any(|s| list_item_matches(s, info, ctx))
        }
        Component::Has(inner) => inner.iter().any(|s| has_relative_matches(s, ctx)),
        Component::Empty => nth.is_none_or(|n| !n.has_children),
        Component::Nth(data) if nth.is_some() => nth_matches(data, nth.unwrap()),
        Component::NthOf(_) => false,
        Component::AttributeInNoNamespaceExists { local_name, .. } => info
            .attrs
            .iter()
            .any(|(name, _)| name == local_name.as_ref()),
        Component::AttributeInNoNamespace {
            local_name,
            operator,
            value,
            case_sensitivity,
            never_matches,
        } => {
            // `i` 标志（以及 HTML 视为大小写不敏感的已知属性）按不敏感比。
            let insensitive = matches!(
                case_sensitivity,
                ParsedCaseSensitivity::AsciiCaseInsensitive
                    | ParsedCaseSensitivity::AsciiCaseInsensitiveIfInHtmlElementInHtmlDocument
            );
            !*never_matches
                && attr_value_matches(
                    info.attrs,
                    local_name.as_ref(),
                    *operator,
                    value.as_ref(),
                    insensitive,
                )
        }
        // 其余（带命名空间属性/:has 等）第一阶段不匹配。
        _ => false,
    })
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NthContext {
    pub prev_element_siblings: usize,
    pub next_element_siblings: usize,
    pub prev_same_tag: usize,
    pub next_same_tag: usize,
    pub has_children: bool,
}

fn list_item_matches(
    selector: &Selector<'static>,
    info: &SubjectInfo<'_>,
    ctx: &SelectorContext<'_>,
) -> bool {
    let Some((compounds, combinators)) = split_selector(selector) else {
        return false;
    };
    if compounds.len() > 1 {
        return sequence_matches(&compounds, &combinators, info, ctx);
    }
    let nth = nth_ctx(ctx);
    compound_matches_parts(compounds[0].as_slice(), info, Some(&nth), ctx)
}

fn sequence_matches(
    compounds: &[Vec<&Component<'static>>],
    combinators: &[Combinator],
    info: &SubjectInfo<'_>,
    ctx: &SelectorContext<'_>,
) -> bool {
    let nth = nth_ctx(ctx);
    if !compound_matches_parts(compounds[0].as_slice(), info, Some(&nth), ctx) {
        return false;
    }
    let mut depth = 0;
    for idx in 0..compounds.len() - 1 {
        match combinators[idx] {
            Combinator::Child => {
                depth += 1;
                let Some(node) = ctx.ancestors.get(depth - 1) else {
                    return false;
                };
                if !compound_matches_node(
                    compounds[idx + 1].as_slice(),
                    node,
                    depth == ctx.ancestors.len(),
                    ctx,
                ) {
                    return false;
                }
            }
            Combinator::Descendant => {
                let mut found = false;
                for d in depth + 1..=ctx.ancestors.len() {
                    if ctx.ancestors.get(d - 1).is_some_and(|node| {
                        compound_matches_node(
                            compounds[idx + 1].as_slice(),
                            node,
                            d == ctx.ancestors.len(),
                            ctx,
                        )
                    }) {
                        found = true;
                        depth = d;
                        break;
                    }
                }
                if !found {
                    return false;
                }
            }
            Combinator::NextSibling => {
                if depth != 0 {
                    return false;
                }
                let hit = ctx.prev_siblings.first().is_some_and(|prev| {
                    let classes: ahash::HashSet<&str> = prev.classes.split_whitespace().collect();
                    let prev_info = SubjectInfo {
                        tags: vec![prev.tag],
                        id: prev.id,
                        classes: &classes,
                        attrs: prev.attrs,
                        is_root: false,
                    };
                    compound_matches_parts(compounds[idx + 1].as_slice(), &prev_info, None, ctx)
                });
                if !hit {
                    return false;
                }
            }
            Combinator::LaterSibling => {
                if depth != 0 {
                    return false;
                }
                let hit = ctx.prev_siblings.iter().any(|prev| {
                    let classes: ahash::HashSet<&str> = prev.classes.split_whitespace().collect();
                    let prev_info = SubjectInfo {
                        tags: vec![prev.tag],
                        id: prev.id,
                        classes: &classes,
                        attrs: prev.attrs,
                        is_root: false,
                    };
                    compound_matches_parts(compounds[idx + 1].as_slice(), &prev_info, None, ctx)
                });
                if !hit {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

#[derive(Clone, Copy)]
pub struct HasNode<'a> {
    pub tag: &'a str,
    pub id: &'a str,
    pub classes: &'a str,
    pub attrs: &'a [(String, String)],
    pub child_start: usize,
    pub child_end: usize,
    pub next_sibling: Option<usize>,
    pub depth: usize,
}

#[derive(Clone, Debug)]
pub struct HasOwnedNode {
    pub tag: String,
    pub id: String,
    pub classes: String,
    pub attrs: Vec<(String, String)>,
    pub child_start: usize,
    pub child_end: usize,
    pub next_sibling: Option<usize>,
    pub depth: usize,
}

impl HasOwnedNode {
    pub fn borrow(&self) -> HasNode<'_> {
        HasNode {
            tag: &self.tag,
            id: &self.id,
            classes: &self.classes,
            attrs: &self.attrs,
            child_start: self.child_start,
            child_end: self.child_end,
            next_sibling: self.next_sibling,
            depth: self.depth,
        }
    }
}

fn has_relative_matches(selector: &Selector<'static>, ctx: &SelectorContext<'_>) -> bool {
    let Some(table) = ctx.has_nodes else {
        return false;
    };
    let Some((mut compounds, mut combinators)) = split_selector(selector) else {
        return false;
    };
    let mut lead = Combinator::Descendant;
    if combinators.len() == compounds.len() - 1
        && matches!(
            combinators.last(),
            Some(Combinator::Child | Combinator::NextSibling | Combinator::LaterSibling)
        )
        && compounds
            .last()
            .is_some_and(|c| c.iter().any(|comp| matches!(comp, Component::Scope)))
    {
        lead = *combinators.last().unwrap();
        compounds.pop();
        combinators.pop();
    }
    if compounds.is_empty() {
        return false;
    }
    let Some(subject) = ctx.has_subject else {
        return false;
    };
    let mut roots: Vec<usize> = match lead {
        Combinator::NextSibling | Combinator::LaterSibling => {
            let mut v = Vec::new();
            let mut cur = table[subject].next_sibling;
            while let Some(s) = cur {
                v.push(s);
                cur = table[s].next_sibling;
            }
            v
        }
        _ => (table[subject].child_start..table[subject].child_end).collect(),
    };
    for root in roots.drain(..) {
        if has_chain_at(&compounds, &combinators, 0, root, HasAnchor::Child, table) {
            return true;
        }
    }
    false
}

#[derive(Clone, Copy, PartialEq)]
enum HasAnchor {
    Child,
    Sibling,
}

fn has_chain_at(
    compounds: &[Vec<&Component<'static>>],
    combinators: &[Combinator],
    idx: usize,
    at: usize,
    kind: HasAnchor,
    table: &[HasNode<'_>],
) -> bool {
    let node = &table[at];
    let is_root = false;
    let info_classes = node.classes.split_whitespace().collect::<ahash::HashSet<&str>>();
    let info = SubjectInfo {
        tags: vec![node.tag],
        id: node.id,
        classes: &info_classes,
        attrs: node.attrs,
        is_root,
    };
    if !compound_matches_parts(compounds[idx].as_slice(), &info, None, &SelectorContext::default()) {
        return false;
    }
    if idx == compounds.len() - 1 {
        return true;
    }
    match combinators[idx] {
        Combinator::Child => (node.child_start..node.child_end)
            .any(|c| has_chain_at(compounds, combinators, idx + 1, c, HasAnchor::Child, table)),
        Combinator::Descendant => descendant_at(node.child_start..node.child_end, table)
            .into_iter()
            .any(|d| has_chain_at(compounds, combinators, idx + 1, d, HasAnchor::Child, table)),
        Combinator::NextSibling | Combinator::LaterSibling => {
            let mut cur = node.next_sibling;
            let mut hit = false;
            while let Some(s) = cur {
                if has_chain_at(compounds, combinators, idx + 1, s, HasAnchor::Child, table) {
                    hit = true;
                    break;
                }
                if combinators[idx] == Combinator::NextSibling {
                    break;
                }
                cur = table[s].next_sibling;
            }
            hit
        }
        _ => false,
    }
}

fn descendant_at(range: std::ops::Range<usize>, table: &[HasNode<'_>]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut stack: Vec<usize> = range.clone().rev().collect();
    while let Some(i) = stack.pop() {
        out.push(i);
        for c in (table[i].child_start..table[i].child_end).rev() {
            stack.push(c);
        }
    }
    out
}

fn nth_matches(data: &parcel_selectors::parser::NthSelectorData, n: &NthContext) -> bool {
    use parcel_selectors::parser::NthType;
    let total = n.prev_element_siblings + n.next_element_siblings + 1;
    let (pos, first, last, only) = match data.ty {
        NthType::Child => (
            n.prev_element_siblings + 1,
            n.prev_element_siblings == 0,
            n.next_element_siblings == 0,
            total == 1,
        ),
        NthType::LastChild => (
            n.next_element_siblings + 1,
            n.prev_element_siblings == 0,
            n.next_element_siblings == 0,
            total == 1,
        ),
        NthType::OnlyChild => return total == 1,
        NthType::OfType => (
            n.prev_same_tag + 1,
            n.prev_same_tag == 0,
            n.next_same_tag == 0,
            n.prev_same_tag + n.next_same_tag == 0,
        ),
        NthType::LastOfType => (
            n.next_same_tag + 1,
            n.prev_same_tag == 0,
            n.next_same_tag == 0,
            n.prev_same_tag + n.next_same_tag == 0,
        ),
        NthType::OnlyOfType => return n.prev_same_tag + n.next_same_tag == 0,
        NthType::Col | NthType::LastCol => return false,
    };
    if data.is_function {
        let d = pos as i32 - data.b;
        if data.a == 0 {
            return d == 0;
        }
        d % data.a == 0 && d / data.a >= 0
    } else {
        match data.ty {
            NthType::Child | NthType::OfType => first,
            NthType::LastChild | NthType::LastOfType => last,
            _ => only,
        }
    }
}

/// 属性选择器求值：大小写不敏感时先把两侧都小写化（ASCII 足够——属性
/// 选择器的大小写语义就定义在 ASCII 上）。
/// 属性选择器求值：大小写不敏感时把两侧都小写化（属性值的大小写语义就
/// 定义在 ASCII 上，`eq_ignore_ascii_case` 足够）。
fn attr_value_matches(
    attrs: &[(String, String)],
    name: &str,
    operator: AttrSelectorOperator,
    value: &str,
    insensitive: bool,
) -> bool {
    let Some((_, actual)) = attrs.iter().find(|(n, _)| n == name) else {
        return false;
    };
    let cmp = |a: &str, b: &str| {
        if insensitive {
            a.eq_ignore_ascii_case(b)
        } else {
            a == b
        }
    };
    match operator {
        AttrSelectorOperator::Equal => cmp(actual, value),
        // `~=`：空格分词的任一 token 相等。
        AttrSelectorOperator::Includes => actual.split_whitespace().any(|word| cmp(word, value)),
        // `|=`：相等或以 `value-` 开头（语言子标签）。
        AttrSelectorOperator::DashMatch => {
            cmp(actual, value) || {
                let mut prefix = String::with_capacity(value.len() + 1);
                prefix.push_str(value);
                prefix.push('-');
                if insensitive {
                    actual
                        .to_ascii_lowercase()
                        .starts_with(&prefix.to_ascii_lowercase())
                } else {
                    actual.starts_with(&prefix)
                }
            }
        }
        AttrSelectorOperator::Prefix => {
            if insensitive {
                actual
                    .to_ascii_lowercase()
                    .starts_with(&value.to_ascii_lowercase())
            } else {
                actual.starts_with(value)
            }
        }
        AttrSelectorOperator::Suffix => {
            if insensitive {
                actual
                    .to_ascii_lowercase()
                    .ends_with(&value.to_ascii_lowercase())
            } else {
                actual.ends_with(value)
            }
        }
        AttrSelectorOperator::Substring => {
            if insensitive {
                actual
                    .to_ascii_lowercase()
                    .contains(&value.to_ascii_lowercase())
            } else {
                actual.contains(value)
            }
        }
        _ => false,
    }
}

fn compound_matches_node(
    parts: &[&Component<'static>],
    node: &SelectorNode<'_>,
    is_root: bool,
    ctx: &SelectorContext<'_>,
) -> bool {
    let classes: ahash::HashSet<&str> = node.classes.split_whitespace().collect();
    let info = SubjectInfo {
        tags: vec![node.tag],
        id: node.id,
        classes: &classes,
        attrs: node.attrs,
        is_root,
    };
    compound_matches_parts(parts, &info, None, ctx)
}
