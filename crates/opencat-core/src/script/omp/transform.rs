
use std::borrow::Cow;

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    AssignmentOperator, AssignmentTarget, Expression, ForStatement, FunctionType, Program,
    SimpleAssignmentTarget, Statement,
};
use oxc_ast::{AstKind, CommentKind};
use oxc_parser::Parser;
use oxc_semantic::{IsGlobalReference, Scoping, Semantic, SemanticBuilder};
use oxc_span::{GetSpan, SourceType, Span};
use serde_json::Value as JsonValue;

fn span_text<'s>(source: &'s str, s: Span) -> &'s str {
    &source[s.start as usize..s.end as usize]
}


fn is_ident_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$'
}

fn matching_paren(src: &str, open: usize) -> Option<usize> {
    let b = src.as_bytes();
    let mut depth = 0usize;
    let mut i = open + 1;
    while i < b.len() {
        match b[i] {
            b'/' if i + 1 < b.len() && (b[i + 1] == b'/' || b[i + 1] == b'*') => {
                if b[i + 1] == b'/' {
                    while i < b.len() && b[i] != b'\n' {
                        i += 1;
                    }
                } else {
                    i += 2;
                    while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                        i += 1;
                    }
                    i += 1;
                }
            }
            b'\'' | b'"' => {
                let q = b[i];
                i += 1;
                while i < b.len() && b[i] != q {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            b'(' => depth += 1,
            b')' => {
                if depth == 0 {
                    return Some(i);
                }
                depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn parse_clause_list(inner: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for item in inner.split(',') {
        let name = item.trim();
        if name.is_empty() {
            if inner.trim().is_empty() {
                continue;
            }
            return None;
        }
        if !name.bytes().all(is_ident_byte) || name.as_bytes()[0].is_ascii_digit() {
            return None;
        }
        if out.iter().any(|n| n == name) {
            return None; // 同一子句内重复名单项
        }
        out.push(name.to_string());
    }
    Some(out)
}

#[derive(Default)]
pub(crate) struct Clauses {
    shared: Vec<String>,
    firstprivate: Vec<String>,
    private: Vec<String>,
    reductions: Vec<(String, Vec<String>)>,
    default_none: bool,
    schedule: Option<String>,
    collapse: Option<u64>,
    num_threads: Option<u64>,
}

fn parse_clauses(text: &str) -> Option<Clauses> {
    let b = text.as_bytes();
    let mut i = 0usize;
    let mut out = Clauses::default();
    let mut seen_default = false;
    let mut kinds: Vec<(String, u8)> = Vec::new();
    let push_names = |kinds: &mut Vec<(String, u8)>,
                          kind: u8,
                          slot: &mut Vec<String>,
                          names: Vec<String>|
     -> Option<()> {
        for n in names {
            if let Some((_, k)) = kinds.iter().find(|(x, _)| *x == n) {
                if *k != kind {
                    return None; // 跨类别重复
                }
                return Some(()); // 同类别重复子句合法（规范允许复现子句）
            }
            kinds.push((n.clone(), kind));
            slot.push(n);
        }
        Some(())
    };
    while i < b.len() {
        while i < b.len() && (b[i] as char).is_whitespace() {
            i += 1;
        }
        if i < b.len() && b[i] == b',' {
            i += 1; // 子句间可选逗号
            continue;
        }
        if i >= b.len() {
            break;
        }
        if !is_ident_byte(b[i]) || b[i].is_ascii_digit() {
            return None;
        }
        let name_start = i;
        while i < b.len() && is_ident_byte(b[i]) {
            i += 1;
        }
        let name = &text[name_start..i];
        let mut j = i;
        while j < b.len() && (b[j] as char).is_whitespace() {
            j += 1;
        }
        let mut inner: Option<&str> = None;
        if j < b.len() && b[j] == b'(' {
            let close = matching_paren(text, j)?;
            inner = Some(&text[j + 1..close]);
            i = close + 1;
        }
        match name {
            "shared" | "firstprivate" | "private" => {
                let names = parse_clause_list(inner?)?;
                let (kind, slot) = match name {
                    "shared" => (1u8, 0usize),
                    "firstprivate" => (2u8, 1usize),
                    _ => (3u8, 2usize),
                };
                let slot = match slot {
                    0 => &mut out.shared,
                    1 => &mut out.firstprivate,
                    _ => &mut out.private,
                };
                push_names(&mut kinds, kind, slot, names)?;
            }
            "default" => {
                if seen_default {
                    return None;
                }
                seen_default = true;
                match inner?.trim() {
                    "shared" => {}
                    "none" => out.default_none = true,
                    _ => return no("default(private/firstprivate) unsupported"),
                }
            }
            "schedule" => {
                let s = inner?;
                if s.contains(':') {
                    return no("schedule modifier (monotonic:/nonmonotonic:/simd:) unsupported");
                }
                let mut parts = s.split(',');
                let kind = parts.next().unwrap_or("").trim();
                if !matches!(kind, "static" | "dynamic" | "guided" | "auto" | "runtime") {
                    return no(format!("schedule kind `{kind}` unknown"));
                }
                let mut norm = kind.to_string();
                if let Some(chunk) = parts.next() {
                    let chunk = chunk.trim();
                    match chunk.parse::<u64>() {
                        Ok(v) if v > 0 => norm = format!("{kind},{v}"),
                        _ => return no(format!("schedule chunk `{chunk}` not a positive integer")),
                    }
                }
                if parts.next().is_some() || out.schedule.replace(norm).is_some() {
                    return None;
                }
            }
            "reduction" => {
                let s = inner?;
                let Some((op_raw, list_raw)) = s.split_once(':') else {
                    return no("reduction needs `op:list`");
                };
                let op = op_raw.trim().to_string();
                if !matches!(op.as_str(), "+" | "*") {
                    return no(format!("reduction op `{op}` unsupported"));
                }
                let Some(names) = parse_clause_list(list_raw.trim()) else {
                    return no("reduction variable list invalid");
                };
                if names.is_empty() {
                    return None;
                }
                for n in &names {
                    if kinds.iter().any(|(x, _)| x == n) {
                        return None;
                    }
                    kinds.push((n.clone(), 4));
                }
                if out.reductions.iter().any(|(o, _)| *o == op) {
                    let entry = out.reductions.iter_mut().find(|(o, _)| *o == op).unwrap();
                    entry.1.extend(names);
                } else {
                    out.reductions.push((op, names));
                }
            }
            "collapse" | "num_threads" => {
                let v = inner?.trim();
                let Ok(n) = v.parse::<u64>() else {
                    return no(format!("{name} value `{v}` not an integer"));
                };
                if n == 0 {
                    return no(format!("{name} value 0 invalid"));
                }
                if name == "collapse" {
                    if out.collapse.replace(n).is_some() {
                        return None;
                    }
                } else if out.num_threads.replace(n).is_some() {
                    return None;
                }
            }
            "lastprivate" | "linear" | "ordered" | "if" | "allocate" | "order" | "proc_bind"
            | "copyin" | "nowait" => return no(format!("clause `{name}` unsupported")),
            _ => return no(format!("clause `{name}` unknown")),
        }
    }
    Some(out)
}


const JS_GLOBAL_BUILTINS: &[&str] = &[
    "undefined",
    "NaN",
    "Infinity",
    "globalThis",
    "Object",
    "Function",
    "Boolean",
    "Symbol",
    "Error",
    "EvalError",
    "RangeError",
    "ReferenceError",
    "SyntaxError",
    "TypeError",
    "URIError",
    "AggregateError",
    "Number",
    "BigInt",
    "Math",
    "Date",
    "String",
    "RegExp",
    "Array",
    "Int8Array",
    "Uint8Array",
    "Uint8ClampedArray",
    "Int16Array",
    "Uint16Array",
    "Int32Array",
    "Uint32Array",
    "Float32Array",
    "Float64Array",
    "BigInt64Array",
    "BigUint64Array",
    "Map",
    "Set",
    "WeakMap",
    "WeakSet",
    "WeakRef",
    "FinalizationRegistry",
    "Promise",
    "Iterator",
    "AsyncIterator",
    "Generator",
    "AsyncGenerator",
    "Reflect",
    "Proxy",
    "JSON",
    "Atomics",
    "document",
    "window",
    "navigator",
    "location",
    "performance",
    "console",
    "requestAnimationFrame",
    "cancelAnimationFrame",
    "setTimeout",
    "setInterval",
    "clearTimeout",
    "clearInterval",
    "requestIdleCallback",
    "cancelIdleCallback",
    "alert",
    "fetch",
    "URL",
    "URLSearchParams",
    "TextEncoder",
    "TextDecoder",
    "AbortController",
    "Event",
    "CustomEvent",
    "Image",
    "ImageData",
    "Path2D",
    "DOMParser",
    "XMLSerializer",
    "screen",
    "history",
    "localStorage",
    "sessionStorage",
    "parseInt",
    "parseFloat",
    "isNaN",
    "isFinite",
    "decodeURI",
    "decodeURIComponent",
    "encodeURI",
    "encodeURIComponent",
    "eval",
    "queueMicrotask",
    "structuredClone",
    "crypto",
    "btoa",
    "atob",
    "require",
    "module",
    "exports",
];

pub(crate) struct LoopSite {
    pub clauses: Clauses,
    pub loop_src: String,
    pub loop_start: usize,
    pub loop_end: usize,
    pub levels: Vec<(String, String)>,
    pub free: Vec<String>,
    pub fn_srcs: Vec<(String, String)>,
    pub prng_candidates: Vec<String>,
    pub prng_inner_occ: Vec<String>,
    pub ctx_names: Vec<String>,
    pub annotation_line_end: usize,
    pub indent_start: usize,
    pub outer_header: String,
    pub loop_var: String,
    pub row_body: String,
    pub array_names: Vec<String>,
    pub array_rw_names: Vec<String>,
}

use std::cell::RefCell;

thread_local! {
    static REJECT: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn no<T>(msg: impl Into<String>) -> Option<T> {
    REJECT.with(|r| *r.borrow_mut() = Some(msg.into()));
    None
}

fn take_reject() -> String {
    REJECT
        .with(|r| r.borrow_mut().take())
        .unwrap_or_else(|| "unspecified".into())
}

fn line_of(source: &str, off: usize) -> usize {
    source[..off.min(source.len())]
        .bytes()
        .filter(|b| *b == b'\n')
        .count()
        + 1
}

fn analyze(source: &str) -> Option<Vec<LoopSite>> {
    let allocator = Allocator::new();
    let parsed = Parser::new(&allocator, source, SourceType::mjs()).parse();
    if parsed.diagnostics.has_errors() {
        return no("oxc parse diagnostics have errors");
    }
    let program = parsed.program;
    let semantic = SemanticBuilder::new()
        .with_build_nodes(true)
        .build(&program)
        .semantic;

    let mut sites = Vec::new();
    for comment in &program.comments {
        if comment.kind != CommentKind::Line {
            continue;
        }
        let cspan = comment.span;
        let text = span_text(source, cspan);
        let Some((rel, clauses_text)) = find_construct(text) else {
            continue;
        };
        if text[..rel].trim() != "//" {
            continue;
        }
        let line_start = source[..cspan.start as usize]
            .rfind('\n')
            .map_or(0, |p| p + 1);
        if !source[line_start..cspan.start as usize].trim().is_empty() {
            continue;
        }
        let Some(clauses) = parse_clauses(clauses_text) else {
            eprintln!(
                "[omp] annotation at line {} rejected: {}",
                line_of(source, cspan.start as usize),
                take_reject()
            );
            continue;
        };
        let Some(fs) = find_next_for(&semantic, cspan.end as usize, source) else {
            eprintln!(
                "[omp] annotation at line {} rejected: {}",
                line_of(source, cspan.start as usize),
                take_reject()
            );
            continue;
        };
        let annotation_line_end = source[cspan.end as usize..]
            .find('\n')
            .map_or(source.len(), |p| cspan.end as usize + p);
        let Some(site) = build_site(
            source,
            &program,
            &semantic,
            fs,
            clauses,
            annotation_line_end,
        ) else {
            eprintln!(
                "[omp] annotation at line {} rejected: {}",
                line_of(source, cspan.start as usize),
                take_reject()
            );
            continue;
        };
        sites.push(site);
    }
    Some(sites)
}

fn find_construct(text: &str) -> Option<(usize, &str)> {
    let rel = text.find("@omp parallel for")?;
    Some((rel, &text[rel + "@omp parallel for".len()..]))
}

fn find_next_for<'a>(
    semantic: &Semantic<'a>,
    after: usize,
    source: &str,
) -> Option<&'a ForStatement<'a>> {
    let mut best: Option<&'a ForStatement<'a>> = None;
    for node in semantic.nodes().iter() {
        let AstKind::ForStatement(fs) = node.kind() else {
            continue;
        };
        if (fs.span.start as usize) < after {
            continue;
        }
        let closer = match best {
            Some(b) => fs.span.start < b.span().start,
            None => true,
        };
        if closer {
            best = Some(fs);
        }
    }
    let Some(fs) = best else {
        return no("no canonical for-loop follows the annotation");
    };
    let between = &source[after..fs.span.start as usize];
    if !between.trim().is_empty() {
        return no("non-whitespace between annotation and loop");
    }
    Some(fs)
}

fn collect_levels(source: &str, fs: &ForStatement<'_>, out: &mut Vec<(String, String)>) -> bool {
    let (Some(init), Some(_test), Some(update)) = (&fs.init, &fs.test, &fs.update) else {
        return false;
    };
    let Statement::BlockStatement(block) = &fs.body else {
        return false;
    };
    let header = source[init.span().start as usize..update.span().end as usize].to_string();
    let body = source[block.span.start as usize + 1..block.span.end as usize - 1].to_string();
    out.push((header, body));
    let mut next: Option<&ForStatement<'_>> = None;
    for stmt in &block.body {
        match stmt {
            Statement::ForStatement(inner) => {
                if next.is_none() {
                    next = Some(inner);
                }
            }
            Statement::ForInStatement(_) | Statement::ForOfStatement(_) => return false,
            _ => {}
        }
    }
    match next {
        Some(inner) => collect_levels(source, inner, out),
        None => true,
    }
}

fn span_within(outer: Span, inner: Span) -> bool {
    outer.start <= inner.start && inner.end <= outer.end
}

fn push_unique(out: &mut Vec<String>, name: &str) {
    if !out.iter().any(|n| n == name) {
        out.push(name.to_string());
    }
}

fn free_idents_within(semantic: &Semantic<'_>, scoping: &Scoping, span: Span) -> Vec<String> {
    let mut out = Vec::new();
    for node in semantic.nodes().iter() {
        let AstKind::IdentifierReference(ident) = node.kind() else {
            continue;
        };
        if !span_within(span, ident.span) {
            continue;
        }
        if ident.is_global_reference(scoping) {
            if !JS_GLOBAL_BUILTINS.contains(&ident.name.as_str()) {
                push_unique(&mut out, &ident.name);
            }
            continue;
        }
        let resolved = ident
            .reference_id
            .get()
            .and_then(|rid| scoping.get_reference(rid).symbol_id());
        let Some(sym) = resolved else { continue };
        let decl_span = scoping.symbol_span(sym);
        if !span_within(span, decl_span) {
            push_unique(&mut out, &ident.name);
        }
    }
    out
}

fn bare_call_names(semantic: &Semantic<'_>, span: Span) -> Vec<String> {
    let mut out = Vec::new();
    for node in semantic.nodes().iter() {
        let AstKind::CallExpression(call) = node.kind() else {
            continue;
        };
        if !span_within(span, call.span) {
            continue;
        }
        if let Expression::Identifier(ident) = &call.callee {
            push_unique(&mut out, &ident.name);
        }
    }
    out
}

fn zero_arg_calls(semantic: &Semantic<'_>, span: Span) -> Vec<String> {
    let mut out = Vec::new();
    for node in semantic.nodes().iter() {
        let AstKind::CallExpression(call) = node.kind() else {
            continue;
        };
        if !span_within(span, call.span) || !call.arguments.is_empty() {
            continue;
        }
        if let Expression::Identifier(ident) = &call.callee {
            out.push(ident.name.to_string());
        }
    }
    out
}

fn ctx_user_names(semantic: &Semantic<'_>, scoping: &Scoping, span: Span) -> Vec<String> {
    let mut out = Vec::new();
    let is_ctx_receiver = |id: &oxc_ast::ast::IdentifierReference<'_>| -> bool {
        if id.is_global_reference(scoping) {
            return !JS_GLOBAL_BUILTINS.contains(&id.name.as_str());
        }
        let local = id
            .reference_id
            .get()
            .and_then(|rid| scoping.get_reference(rid).symbol_id())
            .map(|sym| span_within(span, scoping.symbol_span(sym)))
            .unwrap_or(false);
        !local
    };
    for node in semantic.nodes().iter() {
        match node.kind() {
            AstKind::CallExpression(call) => {
                if !span_within(span, call.span) {
                    continue;
                }
                if let Expression::StaticMemberExpression(sme) = &call.callee {
                    if let Expression::Identifier(id) = &sme.object {
                        if is_ctx_receiver(id) {
                            push_unique(&mut out, &id.name);
                        }
                    }
                }
            }
            AstKind::AssignmentExpression(ae) => {
                if !span_within(span, ae.span) || ae.operator != AssignmentOperator::Assign {
                    continue;
                }
                if let AssignmentTarget::StaticMemberExpression(sme) = &ae.left {
                    if sme.property.name.as_str() == "fillStyle" {
                        if let Expression::Identifier(id) = &sme.object {
                            if is_ctx_receiver(id) {
                                push_unique(&mut out, &id.name);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn resolved_decl_spans(
    semantic: &Semantic<'_>,
    scoping: &Scoping,
    span: Span,
    name: &str,
) -> Vec<Span> {
    let mut out = Vec::new();
    for node in semantic.nodes().iter() {
        let AstKind::IdentifierReference(ident) = node.kind() else {
            continue;
        };
        if ident.name.as_str() != name || !span_within(span, ident.span) {
            continue;
        }
        if ident.is_global_reference(scoping) {
            continue;
        }
        let Some(rid) = ident.reference_id.get() else {
            continue;
        };
        let Some(sym) = scoping.get_reference(rid).symbol_id() else {
            continue;
        };
        out.push(scoping.symbol_span(sym));
    }
    out
}

fn build_site(
    source: &str,
    _program: &Program<'_>,
    semantic: &Semantic<'_>,
    fs: &ForStatement<'_>,
    clauses: Clauses,
    annotation_line_end: usize,
) -> Option<LoopSite> {
    let scoping = semantic.scoping();
    let loop_span = fs.span;
    let mut levels = Vec::new();
    if !collect_levels(source, fs, &mut levels) {
        return no("non-canonical loop nest (init/test/update + block body required)");
    }

    let Some(inner_span) = innermost_body_span(fs) else {
        return no("innermost loop body is not a block");
    };

    let mut free = free_idents_within(semantic, scoping, loop_span);
    let mut fn_srcs: Vec<(String, String)> = Vec::new();
    let mut prng_candidates: Vec<String> = Vec::new();

    let mut queue: Vec<(String, Span)> = bare_call_names(semantic, loop_span)
        .into_iter()
        .map(|n| (n, loop_span))
        .collect();
    let zero_arg_in_loop = zero_arg_calls(semantic, loop_span);
    while let Some((name, ref_span)) = queue.first().cloned() {
        queue.remove(0);
        if fn_srcs.iter().any(|(n, _)| *n == name) || prng_candidates.contains(&name) {
            continue;
        }
        if ref_span == loop_span && zero_arg_in_loop.iter().any(|n| n == &name) {
            push_unique(&mut prng_candidates, &name);
            continue;
        }
        let decl = resolved_decl_spans(semantic, scoping, ref_span, &name)
            .into_iter()
            .find(|d| !span_within(loop_span, *d))
            .and_then(|d| function_decl_span(semantic, d));
        let Some(decl) = decl else {
            continue;
        };
        let src = span_text(source, decl).to_string();
        let fn_span = Span::new(decl.start, decl.end);
        for f in free_idents_within(semantic, scoping, fn_span) {
            push_unique(&mut free, &f);
        }
        for callee in bare_call_names(semantic, fn_span) {
            if !queue.iter().any(|(n, _)| *n == callee) {
                queue.push((callee, fn_span));
            }
        }
        push_unique_name(&mut fn_srcs, name, src);
        if fn_srcs.len() >= 64 {
            break;
        }
    }
    let fn_names: Vec<&str> = fn_srcs.iter().map(|(n, _)| n.as_str()).collect();
    free.retain(|n| !fn_names.contains(&n.as_str()));

    let prng_inner_occ: Vec<String> = zero_arg_calls(semantic, inner_span)
        .into_iter()
        .filter(|n| prng_candidates.contains(n))
        .collect();
    let ctx_names = ctx_user_names(semantic, scoping, loop_span);


    for node in semantic.nodes().iter() {
        let AstKind::CallExpression(call) = node.kind() else {
            continue;
        };
        if !span_within(loop_span, call.span) {
            continue;
        }
        let Expression::StaticMemberExpression(sme) = &call.callee else {
            continue;
        };
        let Expression::Identifier(obj) = &sme.object else {
            continue;
        };
        let prop = sme.property.name.as_str();
        if matches!(
            (obj.name.as_str(), prop),
            ("Math", "random") | ("Date", "now") | ("performance", "now")
        ) {
            return no(format!(
                "cross-row state: `{}.{prop}()` inside the loop",
                obj.name
            ));
        }
    }

    let mut array_writes: Vec<(Span, Span, Span, String, bool)> = Vec::new();
    let mut write_obj_spans: Vec<Span> = Vec::new();
    for node in semantic.nodes().iter() {
        match node.kind() {
            AstKind::AssignmentExpression(ae) => {
                if !span_within(loop_span, ae.span) {
                    continue;
                }
                let AssignmentTarget::ComputedMemberExpression(cme) = &ae.left else {
                    continue;
                };
                let Expression::Identifier(id) = &cme.object else {
                    continue;
                };
                let is_acc = ae.operator == AssignmentOperator::Addition;
                if !is_acc && ae.operator != AssignmentOperator::Assign {
                    return no(format!(
                        "compound write `{}[..] {}= ..` unsupported",
                        id.name,
                        ae.operator.as_str()
                    ));
                }
                if matches!(&ae.right, Expression::AssignmentExpression(_)) {
                    return no("chained array write `a[i] = b[j] = v` unsupported");
                }
                write_obj_spans.push(id.span);
                array_writes.push((
                    ae.span,
                    cme.expression.span(),
                    match &ae.right {
                        Expression::SequenceExpression(seq) => seq.span(),
                        expr => expr.span(),
                    },
                    id.name.to_string(),
                    is_acc,
                ));
            }
            AstKind::UpdateExpression(ue) => {
                if !span_within(loop_span, ue.span) {
                    continue;
                }
                if let SimpleAssignmentTarget::ComputedMemberExpression(cme) = &ue.argument {
                    if matches!(&cme.object, Expression::Identifier(_)) {
                        return no("`++`/`--` on an array element unsupported");
                    }
                }
            }
            _ => {}
        }
    }
    let mut array_names: Vec<String> = Vec::new();
    for (_, _, _, name, _) in &array_writes {
        push_unique(&mut array_names, name);
    }
    let mut array_rw_names: Vec<String> = Vec::new();
    for name in &array_names {
        for node in semantic.nodes().iter() {
            let AstKind::IdentifierReference(id) = node.kind() else {
                continue;
            };
            if id.name.as_str() != name
                || !span_within(loop_span, id.span)
                || write_obj_spans.contains(&id.span)
            {
                continue;
            }
            push_unique(&mut array_rw_names, name);
            break;
        }
    }
    let Statement::BlockStatement(outer_block) = &fs.body else {
        return no("loop body is not a block");
    };
    let body_start = outer_block.span.start as usize + 1;
    let body_end = outer_block.span.end as usize - 1;
    let mut row_body = source[body_start..body_end].to_string();
    let mut edits: Vec<(usize, usize, String)> = array_writes
        .iter()
        .map(|(span, expr, val, name, is_acc)| {
            let fname = if *is_acc { "__ocOmpAcc" } else { "__ocOmpSet" };
            (
                span.start as usize - body_start,
                span.end as usize - body_start,
                format!(
                    "{fname}({name}, {}, {})",
                    span_text(source, *expr),
                    span_text(source, *val)
                ),
            )
        })
        .collect();
    edits.sort_by(|a, b| b.0.cmp(&a.0));
    for (s, e, txt) in edits {
        row_body.replace_range(s..e, &txt);
    }
    let outer_header = levels[0].0.clone();
    let loop_var = outer_header
        .trim()
        .strip_prefix("let ")
        .and_then(|r| r.split_whitespace().next())
        .unwrap_or_default()
        .to_string();

    Some(LoopSite {
        clauses,
        loop_src: span_text(source, loop_span).to_string(),
        loop_start: loop_span.start as usize,
        loop_end: loop_span.end as usize,
        levels,
        free,
        fn_srcs,
        prng_candidates,
        prng_inner_occ,
        ctx_names,
        annotation_line_end,
        indent_start: source[..loop_span.start as usize]
            .rfind('\n')
            .map_or(0, |p| p + 1),
        outer_header,
        loop_var,
        row_body,
        array_names,
        array_rw_names,
    })
}

fn push_unique_name(out: &mut Vec<(String, String)>, name: String, src: String) {
    if !out.iter().any(|(n, _)| n == &name) {
        out.push((name, src));
    }
}

fn function_decl_span(semantic: &Semantic<'_>, decl: Span) -> Option<Span> {
    for node in semantic.nodes().iter() {
        let AstKind::Function(f) = node.kind() else {
            continue;
        };
        if f.r#type != FunctionType::FunctionDeclaration {
            continue;
        }
        if let Some(id) = &f.id {
            if id.span == decl {
                return Some(node.span());
            }
        }
    }
    None
}

fn innermost_body_span(fs: &ForStatement<'_>) -> Option<Span> {
    let mut cur = fs;
    loop {
        let Statement::BlockStatement(block) = &cur.body else {
            return None;
        };
        let mut next: Option<&ForStatement<'_>> = None;
        for stmt in &block.body {
            if let Statement::ForStatement(inner) = stmt {
                next = Some(inner);
                break;
            }
        }
        match next {
            Some(inner) => cur = inner,
            None => return Some(block.span),
        }
    }
}

fn build_skeleton(levels: &[(String, String)], prng_calls: &[String]) -> String {
    let mut count = String::from("var __ocOmpN = 0; ");
    let mut fill = String::from("var __ocOmpW = 0; ");
    for (header, _) in levels {
        count.push_str(&format!("for ({header}) {{ "));
        fill.push_str(&format!("for ({header}) {{ "));
    }
    count.push_str("__ocOmpN += 1; ");
    for c in prng_calls {
        fill.push_str(&format!("__ocOmpOut[__ocOmpW++] = {c}(); "));
    }
    let close = "} ".repeat(levels.len());
    count.push_str(&close);
    fill.push_str(&close);
    format!(
        "(function () {{ {count} var __ocOmpOut = new Float64Array(__ocOmpN); {fill} return __ocOmpOut; }})()"
    )
}


pub fn transform(source: &str) -> Cow<'_, str> {
    if !source.contains("@omp") {
        super::mark_route("explain", "@omp not found");
        return Cow::Borrowed(source);
    }
    let Some(sites) = analyze(source) else {
        let why = take_reject();
        super::mark_route("explain", &why);
        return Cow::Borrowed(source);
    };
    if sites.is_empty() {
        super::mark_route("explain", "every annotation rejected");
    }
    let mut out = String::with_capacity(source.len() + 1024);
    let mut cursor = 0usize;
    let mut changed = false;
    for site in &sites {
        let Some((wrapper, else_arm)) = build_wrapper(site) else {
            eprintln!(
                "[omp] loop at line {} rejected: {}",
                line_of(source, site.loop_start),
                take_reject()
            );
            let keep_end = site.annotation_line_end;
            if keep_end > cursor {
                out.push_str(&source[cursor..keep_end]);
                cursor = keep_end;
            }
            continue;
        };
        let indent = source[site.indent_start..site.loop_start].to_string();
        out.push_str(&source[cursor..site.indent_start]);
        out.push_str(&indent);
        out.push_str(&wrapper);
        out.push('\n');
        out.push_str(&source[site.indent_start..=site.loop_end]);
        out.push('\n');
        out.push_str(&indent);
        out.push_str("}\n");
        if let Some(arm) = else_arm {
            out.push_str(&indent);
            out.push_str(&arm);
            out.push('\n');
        }
        cursor = site.loop_end + 1;
        changed = true;
    }
    if !changed {
        return Cow::Borrowed(source);
    }
    out.push_str(&source[cursor..]);
    Cow::Owned(out)
}

fn build_ir(site: &LoopSite) -> Option<(JsonValue, String)> {
    let clauses = &site.clauses;
    let mut arg_names: Vec<String> = Vec::new();
    let push_cap = |out: &mut Vec<String>, n: &str| {
        if !out.iter().any(|x| x == n) {
            out.push(n.to_string());
        }
    };
    for n in &clauses.shared {
        push_cap(&mut arg_names, n);
    }
    for n in &clauses.firstprivate {
        push_cap(&mut arg_names, n);
    }
    let red_names: Vec<String> = clauses
        .reductions
        .iter()
        .flat_map(|(_, ns)| ns.iter().cloned())
        .collect();
    let is_red = |f: &str| red_names.iter().any(|x| x == f);
    if clauses.default_none {
        for f in &site.free {
            if !clauses.shared.contains(f)
                && !clauses.firstprivate.contains(f)
                && !clauses.private.contains(f)
                && !is_red(f)
            {
                return no(format!("default(none): free `{f}` not listed"));
            }
        }
    } else {
        for f in &site.free {
            if !clauses.private.contains(f) && !is_red(f) {
                push_cap(&mut arg_names, f);
            }
        }
    }
    for n in &site.prng_candidates {
        push_cap(&mut arg_names, n);
    }

    let mut captures = serde_json::Map::new();
    let mut prng_names: Vec<String> = Vec::new();
    for n in &arg_names {
        if site.array_names.iter().any(|a| a == n) {
            let kind = if site.array_rw_names.iter().any(|a| a == n) {
                "array_rw"
            } else {
                "array"
            };
            captures.insert(n.clone(), JsonValue::String(kind.into()));
        } else if site.ctx_names.iter().any(|c| c == n) {
            captures.insert(n.clone(), JsonValue::String("ctx".into()));
        } else if site.prng_candidates.iter().any(|p| p == n) {
            captures.insert(n.clone(), JsonValue::String("prng".into()));
            prng_names.push(n.clone());
        }
    }

    let fns = serde_json::Map::from_iter(
        site.fn_srcs
            .iter()
            .map(|(n, s)| (n.clone(), JsonValue::String(s.clone()))),
    );

    let skeleton = if prng_names.is_empty() {
        "null".to_string()
    } else {
        if site.prng_inner_occ.is_empty() {
            return no("prng captured but no inner call site recorded");
        }
        build_skeleton(&site.levels, &site.prng_inner_occ)
    };

    let mut fields_todo_reduction: Option<JsonValue> = None;
    if !clauses.reductions.is_empty() {
        fields_todo_reduction = Some(JsonValue::Array(
            clauses
                .reductions
                .iter()
                .map(|(op, names)| {
                    JsonValue::Array(vec![
                        JsonValue::String(op.clone()),
                        JsonValue::Array(
                            names.iter().map(|n| JsonValue::String(n.clone())).collect(),
                        ),
                    ])
                })
                .collect(),
        ));
    }
    let mut fields = vec![
        ("loop".to_string(), JsonValue::String(site.loop_src.clone())),
        ("fns".to_string(), JsonValue::Object(fns)),
        (
            "args".to_string(),
            JsonValue::Array(
                arg_names
                    .iter()
                    .map(|n| JsonValue::String(n.clone()))
                    .collect(),
            ),
        ),
        ("captures".to_string(), JsonValue::Object(captures)),
        (
            "header".to_string(),
            JsonValue::String(site.outer_header.clone()),
        ),
        ("var".to_string(), JsonValue::String(site.loop_var.clone())),
        ("body".to_string(), JsonValue::String(site.row_body.clone())),
    ];
    if let Some(red) = fields_todo_reduction {
        fields.push(("reduction".to_string(), red));
    }
    if !clauses.private.is_empty() {
        fields.push((
            "private".to_string(),
            JsonValue::Array(
                clauses
                    .private
                    .iter()
                    .map(|n| JsonValue::String(n.clone()))
                    .collect(),
            ),
        ));
    }
    if let Some(s) = &clauses.schedule {
        fields.push(("schedule".to_string(), JsonValue::String(s.clone())));
    }
    if let Some(n) = clauses.collapse {
        if n as usize > site.levels.len() {
            return no(format!(
                "collapse({n}) exceeds nest depth {}",
                site.levels.len()
            ));
        }
        fields.push(("collapse".to_string(), JsonValue::Number(n.into())));
    }
    if let Some(n) = clauses.num_threads {
        fields.push(("num_threads".to_string(), JsonValue::Number(n.into())));
    }
    Some((
        JsonValue::Object(serde_json::Map::from_iter(fields)),
        skeleton,
    ))
}

fn build_wrapper(site: &LoopSite) -> Option<(String, Option<String>)> {
    let (irobj, skeleton) = build_ir(site)?;
    let irjson = irobj.to_string();
    let args_part = if irobj
        .get("args")
        .and_then(|v| v.as_array())
        .map_or(true, |a| a.is_empty())
    {
        String::new()
    } else {
        let names: Vec<&str> = irobj["args"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        format!("{}, ", names.join(", "))
    };
    let red_vars: Vec<String> = irobj
        .get("reduction")
        .and_then(|v| v.as_array())
        .map(|rs| {
            rs.iter()
                .filter_map(|r| r.get(1).and_then(|l| l.as_array()))
                .flat_map(|l| l.iter().filter_map(|n| n.as_str().map(String::from)))
                .collect()
        })
        .unwrap_or_default();
    let (var_pre, take_expr) = if red_vars.is_empty() {
        (
            String::new(),
            format!("__ocOmpTake({irjson}, {args_part}{skeleton})"),
        )
    } else {
        (
            "var __ocOmpRed = false; ".to_string(),
            format!("(__ocOmpRed = __ocOmpTake({irjson}, {args_part}{skeleton})) !== false"),
        )
    };
    let head = format!(
        "{var_pre}if (!(typeof __ocOmpTake === 'function' && typeof globalThis.__ocOmpPrep === 'function' && globalThis.__ocOmpPrep({irjson}) && {take_expr})) {{"
    );
    let else_arm = if red_vars.is_empty() {
        None
    } else {
        let assigns = red_vars
            .iter()
            .enumerate()
            .map(|(k, v)| format!("{v} = __ocOmpRed[{k}];"))
            .collect::<Vec<_>>()
            .join(" ");
        Some(format!("else {{ {assigns} }}"))
    };
    Some((head, else_arm))
}
