
use super::stylesheet::CssStylesheet;
use lightningcss::properties::Property;
use lightningcss::selector::{Combinator, Component, Selector};
use parcel_selectors::attr::{AttrSelectorOperator, ParsedCaseSensitivity};

pub struct AppliedDeclaration {
    pub property: Property<'static>,
    pub important: bool,
    pub layer: usize,
    pub specificity: u32,
    pub order: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct SelectorNode<'a> {
    pub tag: &'a str,
    pub id: &'a str,
    pub classes: &'a str,
    pub attrs: &'a [(String, String)],
    pub is_element: bool,
}

#[derive(Clone, Copy, Default)]
pub struct SelectorContext<'a> {
    pub ancestors: &'a [SelectorNode<'a>],
    pub prev_siblings: &'a [SelectorNode<'a>],
    pub tag_aliases: &'a [&'a str],
    pub subject_attrs: &'a [(String, String)],
    pub has_nodes: Option<&'a [HasNode<'a>]>,
    pub has_subject: Option<usize>,
    pub parent_font_px: Option<f32>,
    pub inherited_vars: Option<&'a super::CssVars>,
    pub tree_root: bool,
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

pub fn match_rules_ctx(
    sheet: &CssStylesheet,
    class_name: &str,
    element_id: &str,
    tag: &str,
    ctx: &SelectorContext<'_>,
) -> Vec<AppliedDeclaration> {
    match_rules_inner(sheet, class_name, element_id, tag, ctx, false)
}

pub fn match_marker_rules(
    sheet: &CssStylesheet,
    class_name: &str,
    element_id: &str,
    tag: &str,
    ctx: &SelectorContext<'_>,
) -> Vec<AppliedDeclaration> {
    match_rules_inner(sheet, class_name, element_id, tag, ctx, true)
}

fn match_rules_inner(
    sheet: &CssStylesheet,
    class_name: &str,
    element_id: &str,
    tag: &str,
    ctx: &SelectorContext<'_>,
    want_marker: bool,
) -> Vec<AppliedDeclaration> {
    if want_marker && !sheet.marker_any {
        return Vec::new();
    }
    let classes: ahash::HashSet<&str> = class_name.split_whitespace().collect();
    let mut out: Vec<AppliedDeclaration> = Vec::new();
    for rule in &sheet.rules {
        if !rule
            .selectors
            .iter()
            .zip(&rule.splits)
            .any(|(sel, split)| {
                selector_has_marker(sel) == want_marker
                    && subject_split_possible(split, &classes, element_id, tag, ctx.tag_aliases)
                    && selector_matches(split, &classes, element_id, tag, ctx)
            })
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

pub fn sort_and_dedup(out: Vec<AppliedDeclaration>) -> Vec<AppliedDeclaration> {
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

struct SubjectInfo<'a> {
    tags: Vec<&'a str>,
    id: &'a str,
    classes: &'a ahash::HashSet<&'a str>,
    attrs: &'a [(String, String)],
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

pub(crate) type SelectorSplit = (Vec<Vec<Component<'static>>>, Vec<Combinator>);

pub(crate) fn split_selector(selector: &Selector<'static>) -> SelectorSplit {
    let mut compounds: Vec<Vec<Component<'static>>> = Vec::new();
    let mut combinators: Vec<Combinator> = Vec::new();
    let mut current: Vec<Component<'static>> = Vec::new();
    for comp in selector.iter_raw_match_order() {
        match comp {
            Component::Combinator(c)
                if !matches!(
                    c,
                    Combinator::PseudoElement | Combinator::SlotAssignment | Combinator::Part
                ) =>
            {
                compounds.push(std::mem::take(&mut current));
                combinators.push(*c);
            }
            other => current.push((*other).clone()),
        }
    }
    compounds.push(current);
    (compounds, combinators)
}

fn subject_split_possible(
    split: &SelectorSplit,
    classes: &ahash::HashSet<&str>,
    element_id: &str,
    tag: &str,
    aliases: &[&str],
) -> bool {
    let Some(subject) = split.0.first() else {
        return true;
    };
    for comp in subject {
        match comp {
            Component::LocalName(name) => {
                let n: &str = name.lower_name.as_ref();
                let hit = tag == n
                    || (tag == "text" && n == "span")
                    || (tag == "image" && n == "img")
                    || aliases.contains(&n);
                if !hit {
                    return false;
                }
            }
            Component::ID(id) => {
                if element_id != id.0.as_ref() {
                    return false;
                }
            }
            Component::Class(name) => {
                if !classes.contains(name.0.as_ref()) {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

fn selector_matches(
    split: &SelectorSplit,
    classes: &ahash::HashSet<&str>,
    element_id: &str,
    tag: &str,
    ctx: &SelectorContext<'_>,
) -> bool {
    let (compounds, combinators) = split;
    let subject = subject_info(
        tag,
        element_id,
        classes,
        ctx.tag_aliases,
        ctx.subject_attrs,
        ctx.ancestors.is_empty(),
    );
    match_chain(compounds, combinators, 0, 0, &subject, ctx)
}

macro_rules! sibling_subject_info {
    ($info:ident, $prev:ident) => {
        let classes: ahash::HashSet<&str> = $prev.classes.split_whitespace().collect();
        let $info = SubjectInfo {
            tags: vec![$prev.tag],
            id: $prev.id,
            classes: &classes,
            attrs: $prev.attrs,
            is_root: false,
        };
    };
}

fn match_chain(
    compounds: &[Vec<Component<'static>>],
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
                    sibling_subject_info!(info, prev);
                    compound_matches_parts(&compounds[idx + 1], &info, None, ctx)
                        && idx + 1 == compounds.len() - 1
                })
        }
        Combinator::LaterSibling => {
            depth == 0
                && ctx.prev_siblings.iter().any(|prev| {
                    sibling_subject_info!(info, prev);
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
    parts: &[Component<'static>],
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
    let (compounds, combinators) = split_selector(selector);
    if compounds.len() > 1 {
        return sequence_matches(&compounds, &combinators, info, ctx);
    }
    let nth = nth_ctx(ctx);
    compound_matches_parts(compounds[0].as_slice(), info, Some(&nth), ctx)
}

fn sequence_matches(
    compounds: &[Vec<Component<'static>>],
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
                    sibling_subject_info!(info, prev);
                    compound_matches_parts(compounds[idx + 1].as_slice(), &info, None, ctx)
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
                    sibling_subject_info!(info, prev);
                    compound_matches_parts(compounds[idx + 1].as_slice(), &info, None, ctx)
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
    let (mut compounds, mut combinators) = split_selector(selector);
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
        if has_chain_at(&compounds, &combinators, 0, root, table) {
            return true;
        }
    }
    false
}

fn has_chain_at(
    compounds: &[Vec<Component<'static>>],
    combinators: &[Combinator],
    idx: usize,
    at: usize,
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
            .any(|c| has_chain_at(compounds, combinators, idx + 1, c, table)),
        Combinator::Descendant => descendant_at(node.child_start..node.child_end, table)
            .into_iter()
            .any(|d| has_chain_at(compounds, combinators, idx + 1, d, table)),
        Combinator::NextSibling | Combinator::LaterSibling => {
            let mut cur = node.next_sibling;
            let mut hit = false;
            while let Some(s) = cur {
                if has_chain_at(compounds, combinators, idx + 1, s, table) {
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
        AttrSelectorOperator::Includes => actual.split_whitespace().any(|word| cmp(word, value)),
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
    }
}

fn compound_matches_node(
    parts: &[Component<'static>],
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
