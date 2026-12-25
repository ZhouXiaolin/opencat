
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
    let normalized;
    let text = if text.contains("pathLength") || text.contains("pathlength") {
        normalized = normalize_path_length_dashes(text);
        normalized.as_str()
    } else {
        text
    };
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

struct DashCssRule {
    tag: Option<String>,
    classes: Vec<String>,
    dasharray: Option<String>,
    dashoffset: Option<String>,
}

fn normalize_path_length_dashes(markup: &str) -> String {
    if !markup.contains("pathLength") && !markup.contains("pathlength") {
        return markup.to_string();
    }
    let css_rules = collect_dash_css_rules(markup);
    let mut out = String::with_capacity(markup.len());
    let mut rest = markup;
    loop {
        let Some(rel) = find_next_path_tag(rest) else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..rel]);
        let Some(end) = path_tag_span(&rest[rel..]) else {
            out.push_str(&rest[rel..]);
            break;
        };
        let tag = &rest[rel..rel + end];
        match rewrite_path_tag(tag, &css_rules) {
            Some(new_tag) => out.push_str(&new_tag),
            None => out.push_str(tag),
        }
        rest = &rest[rel + end..];
    }
    out
}

fn find_next_path_tag(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = 0;
    while i + 5 <= b.len() {
        if b[i] == b'<'
            && b[i + 1].eq_ignore_ascii_case(&b'p')
            && b[i + 2].eq_ignore_ascii_case(&b'a')
            && b[i + 3].eq_ignore_ascii_case(&b't')
            && b[i + 4].eq_ignore_ascii_case(&b'h')
        {
            let after = i + 5;
            if after >= b.len()
                || b[after].is_ascii_whitespace()
                || b[after] == b'>'
                || b[after] == b'/'
            {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn path_tag_span(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = 0;
    let mut quote = 0u8;
    while i < b.len() {
        let c = b[i];
        if quote != 0 {
            if c == quote {
                quote = 0;
            }
        } else if c == b'"' || c == b'\'' {
            quote = c;
        } else if c == b'>' {
            return Some(i + 1);
        }
        i += 1;
    }
    None
}

fn parse_tag_attrs(tag: &str) -> Vec<(String, String)> {
    let mut attrs = Vec::new();
    let chars: Vec<char> = tag.chars().collect();
    let n = chars.len();
    let mut i = 0;
    while i < n {
        if !chars[i].is_ascii_whitespace() {
            break;
        }
        i += 1;
    }
    while i < n {
        while i < n && chars[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= n || chars[i] == '>' {
            break;
        }
        if chars[i] == '/' {
            i += 1;
            continue;
        }
        let name_start = i;
        while i < n && chars[i] != '=' && chars[i] != '>' && !chars[i].is_ascii_whitespace() && chars[i] != '/'
        {
            i += 1;
        }
        let name: String = chars[name_start..i].iter().collect();
        let mut j = i;
        while j < n && chars[j].is_ascii_whitespace() {
            j += 1;
        }
        if j < n && chars[j] == '=' {
            j += 1;
            while j < n && chars[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < n && (chars[j] == '"' || chars[j] == '\'') {
                let q = chars[j];
                j += 1;
                let vs = j;
                while j < n && chars[j] != q {
                    j += 1;
                }
                let val: String = chars[vs..j].iter().collect();
                attrs.push((name, val));
                if j < n {
                    j += 1;
                }
                i = j;
            } else {
                let vs = j;
                while j < n && !chars[j].is_ascii_whitespace() && chars[j] != '>' {
                    j += 1;
                }
                let val: String = chars[vs..j].iter().collect();
                attrs.push((name, val));
                i = j;
            }
        } else {
            attrs.push((name, String::new()));
            i = name_start + 1;
        }
    }
    attrs
}

fn attr_get<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

fn rewrite_path_tag(tag: &str, css_rules: &[DashCssRule]) -> Option<String> {
    let attrs = parse_tag_attrs(tag);
    let path_length = attr_get(&attrs, "pathLength")?.trim().parse::<f64>().ok()?;
    if !(path_length > 0.0) {
        return None;
    }
    let d_raw = attr_get(&attrs, "d")?;
    let d = unescape_min(d_raw);
    let geom = path_data_length(&d)?;
    if !(geom > 0.0) {
        return None;
    }
    let ratio = geom / path_length;

    let style_raw = attr_get(&attrs, "style").unwrap_or("");
    let mut style_has_dasharray = false;
    let mut style_has_dashoffset = false;
    let mut new_style_parts: Vec<String> = Vec::new();
    if !style_raw.trim().is_empty() {
        for decl in style_raw.split(';') {
            let (name, value) = match decl.split_once(':') {
                Some((n, v)) => (n.trim().to_ascii_lowercase(), v),
                None => {
                    new_style_parts.push(decl.to_string());
                    continue;
                }
            };
            if name == "stroke-dasharray" {
                style_has_dasharray = true;
                new_style_parts.push(format!(
                    "stroke-dasharray: {}",
                    scale_dash_value(value.trim(), ratio)
                ));
            } else if name == "stroke-dashoffset" {
                style_has_dashoffset = true;
                new_style_parts.push(format!(
                    "stroke-dashoffset: {}",
                    scale_dash_value(value.trim(), ratio)
                ));
            } else {
                new_style_parts.push(decl.to_string());
            }
        }
    }

    let class_attr = attr_get(&attrs, "class").unwrap_or("");
    let classes: Vec<String> = class_attr
        .split_whitespace()
        .map(|c| c.to_string())
        .collect();
    let (css_dasharray, css_dashoffset) = match_dash_css(css_rules, "path", &classes);

    let mut add_dasharray = false;
    let mut add_dashoffset = false;
    let mut scaled_dasharray = String::new();
    let mut scaled_dashoffset = String::new();

    if !style_has_dasharray {
        if let Some(v) = attr_get(&attrs, "stroke-dasharray") {
            if !v.trim().is_empty() {
                scaled_dasharray = scale_dash_value(v.trim(), ratio);
                add_dasharray = true;
            }
        } else if let Some(v) = css_dasharray {
            if !v.trim().is_empty() && !v.trim().eq_ignore_ascii_case("none") {
                scaled_dasharray = scale_dash_value(v.trim(), ratio);
                add_dasharray = true;
            }
        }
    }
    if !style_has_dashoffset {
        if let Some(v) = attr_get(&attrs, "stroke-dashoffset") {
            if !v.trim().is_empty() {
                scaled_dashoffset = scale_dash_value(v.trim(), ratio);
                add_dashoffset = true;
            }
        } else if let Some(v) = css_dashoffset {
            if !v.trim().is_empty() && !v.trim().eq_ignore_ascii_case("none") {
                scaled_dashoffset = scale_dash_value(v.trim(), ratio);
                add_dashoffset = true;
            }
        }
    }

    if !add_dasharray && !add_dashoffset {
        if style_has_dasharray || style_has_dashoffset {
            let joined = new_style_parts.join(";");
            return Some(set_tag_style(tag, &joined));
        }
        return None;
    }

    let mut final_parts = new_style_parts;
    if final_parts.last().map(|s| s.trim().is_empty()).unwrap_or(false) && final_parts.len() > 1 {
        final_parts.pop();
    }
    if add_dasharray {
        final_parts.push(format!("stroke-dasharray: {scaled_dasharray}"));
    }
    if add_dashoffset {
        final_parts.push(format!("stroke-dashoffset: {scaled_dashoffset}"));
    }
    let joined = final_parts.join(";");
    let has_style_attr = attr_get(&attrs, "style").is_some();
    let new_tag = if has_style_attr {
        set_tag_style(tag, &joined)
    } else {
        insert_style_attr(tag, &joined)
    };
    Some(new_tag)
}

fn set_tag_style(tag: &str, new_style: &str) -> String {
    let chars: Vec<char> = tag.chars().collect();
    let n = chars.len();
    let mut i = 0;
    while i < n {
        while i < n && chars[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= n || chars[i] == '>' {
            break;
        }
        if chars[i] == '/' {
            i += 1;
            continue;
        }
        let name_start = i;
        while i < n && chars[i] != '=' && chars[i] != '>' && !chars[i].is_ascii_whitespace() && chars[i] != '/'
        {
            i += 1;
        }
        let name: String = chars[name_start..i].iter().collect();
        if name.eq_ignore_ascii_case("style") {
            let mut j = i;
            while j < n && chars[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < n && chars[j] == '=' {
                j += 1;
                while j < n && chars[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < n && (chars[j] == '"' || chars[j] == '\'') {
                    let q = chars[j];
                    j += 1;
                    let vs = j;
                    while j < n && chars[j] != q {
                        j += 1;
                    }
                    let mut out = String::with_capacity(tag.len() + new_style.len());
                    out.extend(chars[..vs].iter());
                    out.push_str(new_style);
                    out.extend(chars[j..].iter());
                    return out;
                }
            }
        }
        let mut j = i;
        while j < n && chars[j].is_ascii_whitespace() {
            j += 1;
        }
        if j < n && chars[j] == '=' {
            j += 1;
            while j < n && chars[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < n && (chars[j] == '"' || chars[j] == '\'') {
                let q = chars[j];
                j += 1;
                while j < n && chars[j] != q {
                    j += 1;
                }
                if j < n {
                    j += 1;
                }
                i = j;
            } else {
                while j < n && !chars[j].is_ascii_whitespace() && chars[j] != '>' {
                    j += 1;
                }
                i = j;
            }
        } else {
            i = name_start + 1;
        }
    }
    tag.to_string()
}

fn insert_style_attr(tag: &str, new_style: &str) -> String {
    let insert_at = if tag.trim_end().ends_with("/>") {
        tag.trim_end().len() - 2
    } else {
        match tag.trim_end().rfind('>') {
            Some(p) => p,
            None => tag.len(),
        }
    };
    let mut out = String::with_capacity(tag.len() + new_style.len() + 16);
    out.push_str(&tag[..insert_at]);
    out.push_str(&format!(" style=\"{new_style}\""));
    out.push_str(&tag[insert_at..]);
    out
}

fn scale_dash_value(value: &str, ratio: f64) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return value.to_string();
    }
    let chars: Vec<char> = value.chars().collect();
    let n = chars.len();
    let mut out = String::with_capacity(value.len());
    let mut i = 0;
    while i < n {
        let c = chars[i];
        let prev_ok = i == 0
            || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '.' || chars[i - 1] == '%');
        if (c == '-' || c == '+' || c == '.' || c.is_ascii_digit()) && prev_ok {
            let start = i;
            if c == '-' || c == '+' {
                i += 1;
            }
            while i < n && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            if i < n && (chars[i] == 'e' || chars[i] == 'E') {
                let save = i;
                i += 1;
                if i < n && (chars[i] == '-' || chars[i] == '+') {
                    i += 1;
                }
                if i < n && chars[i].is_ascii_digit() {
                    while i < n && chars[i].is_ascii_digit() {
                        i += 1;
                    }
                } else {
                    i = save;
                }
            }
            let num_str: String = chars[start..i].iter().collect();
            let unit_start = i;
            while i < n && (chars[i].is_alphabetic() || chars[i] == '%') {
                i += 1;
            }
            let unit: String = chars[unit_start..i].iter().collect();
            match num_str.parse::<f64>() {
                Ok(v) if unit.is_empty() || unit.eq_ignore_ascii_case("px") => {
                    out.push_str(&fmt_scaled(v * ratio));
                    out.push_str(&unit);
                }
                _ => {
                    out.push_str(&num_str);
                    out.push_str(&unit);
                }
            }
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

fn fmt_scaled(v: f64) -> String {
    if !v.is_finite() {
        return "0".to_string();
    }
    if v == v.trunc() && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        let mut s = format!("{:.6}", v);
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
        s
    }
}

fn collect_dash_css_rules(markup: &str) -> Vec<DashCssRule> {
    let mut rules = Vec::new();
    let mut rest = markup;
    while let Some(tag_at) = rest.find("<style") {
        let Some(gt) = rest[tag_at..].find('>') else {
            break;
        };
        let body_at = tag_at + gt + 1;
        let body_tail = &rest[body_at..];
        let Some(close) = body_tail.to_ascii_lowercase().find("</style>") else {
            break;
        };
        let body = &body_tail[..close];
        parse_dash_css_block(body, &mut rules);
        rest = &body_tail[close + "</style>".len()..];
    }
    rules
}

fn parse_dash_css_block(body: &str, rules: &mut Vec<DashCssRule>) {
    let body = strip_css_comments(body);
    for rule in body.split('}') {
        let Some(brace) = rule.find('{') else {
            continue;
        };
        let selector = &rule[..brace];
        let decls = &rule[brace + 1..];
        let mut dasharray = None;
        let mut dashoffset = None;
        for decl in decls.split(';') {
            let Some((name, value)) = decl.split_once(':') else {
                continue;
            };
            let name = name.trim().to_ascii_lowercase();
            let value = value.trim().to_string();
            if name == "stroke-dasharray" {
                dasharray = Some(value);
            } else if name == "stroke-dashoffset" {
                dashoffset = Some(value);
            }
        }
        if dasharray.is_none() && dashoffset.is_none() {
            continue;
        }
        for sel in selector.split(',') {
            let sel = sel.trim();
            if sel.is_empty() {
                continue;
            }
            if sel.contains('#')
                || sel.contains('[')
                || sel.contains(':')
                || sel.contains('>')
                || sel.contains('+')
                || sel.contains('~')
                || sel.contains(' ')
            {
                continue;
            }
            let mut tag = None;
            let mut classes = Vec::new();
            let mut valid = true;
            let mut chars = sel.chars().peekable();
            while let Some(c) = chars.next() {
                match c {
                    '.' => {
                        let mut name = String::new();
                        for nc in chars.by_ref() {
                            if nc == '.' || nc.is_alphanumeric() || nc == '-' || nc == '_' {
                                name.push(nc);
                            } else {
                                break;
                            }
                        }
                        if name.is_empty() {
                            valid = false;
                            break;
                        }
                        classes.push(name);
                    }
                    c if c.is_alphabetic() || c == '*' => {
                        if c == '*' {
                            valid = false;
                            break;
                        }
                        let mut name = String::new();
                        name.push(c);
                        for nc in chars.by_ref() {
                            if nc.is_alphanumeric() || nc == '-' || nc == '_' {
                                name.push(nc);
                            } else {
                                break;
                            }
                        }
                        tag = Some(name.to_lowercase());
                    }
                    _ => {
                        valid = false;
                        break;
                    }
                }
            }
            if !valid {
                continue;
            }
            rules.push(DashCssRule {
                tag,
                classes,
                dasharray: dasharray.clone(),
                dashoffset: dashoffset.clone(),
            });
        }
    }
}

fn strip_css_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        match rest[start..].find("*/") {
            Some(end) => rest = &rest[start + end + 2..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

fn match_dash_css(
    rules: &[DashCssRule],
    tag: &str,
    classes: &[String],
) -> (Option<String>, Option<String>) {
    let mut dasharray = None;
    let mut dashoffset = None;
    for rule in rules {
        if let Some(rt) = &rule.tag {
            if rt != tag {
                continue;
            }
        }
        if !rule.classes.iter().all(|c| classes.iter().any(|ec| ec == c)) {
            continue;
        }
        if rule.dasharray.is_some() {
            dasharray = rule.dasharray.clone();
        }
        if rule.dashoffset.is_some() {
            dashoffset = rule.dashoffset.clone();
        }
    }
    (dasharray, dashoffset)
}

fn unescape_min(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn path_data_length(d: &str) -> Option<f64> {
    let chars: Vec<char> = d.chars().collect();
    let n = chars.len();
    let mut i = 0;
    let mut total = 0.0;
    let mut cur = (0.0, 0.0);
    let mut sub_start = (0.0, 0.0);
    let mut prev_cubic: Option<(f64, f64)> = None;
    let mut prev_quad: Option<(f64, f64)> = None;
    let mut last_cmd = 0u8;
    let mut last_rel = false;

    while i < n {
        skip_path_sep(&chars, &mut i);
        if i >= n {
            break;
        }
        if chars[i].is_ascii_alphabetic() {
            let c = chars[i];
            last_rel = c.is_ascii_lowercase();
            last_cmd = match c.to_ascii_uppercase() {
                'M' => b'M',
                'L' => b'L',
                'H' => b'H',
                'V' => b'V',
                'C' => b'C',
                'S' => b'S',
                'Q' => b'Q',
                'T' => b'T',
                'A' => b'A',
                'Z' => b'Z',
                _ => return None,
            };
            i += 1;
        }
        if last_cmd == 0 {
            break;
        }
        if last_cmd == b'Z' {
            total += path_dist(cur, sub_start);
            cur = sub_start;
            prev_cubic = None;
            prev_quad = None;
            continue;
        }
        let mut first_set = true;
        loop {
            skip_path_sep(&chars, &mut i);
            if i >= n || chars[i].is_ascii_alphabetic() {
                break;
            }
            let cmd = if last_cmd == b'M' && !first_set { b'L' } else { last_cmd };
            let rel = last_rel;
            match cmd {
                b'M' | b'L' => {
                    let x = read_path_num(&chars, &mut i)?;
                    let y = read_path_num(&chars, &mut i)?;
                    let (mut x, mut y) = (x, y);
                    if rel {
                        x += cur.0;
                        y += cur.1;
                    }
                    if cmd == b'M' && first_set {
                        cur = (x, y);
                        sub_start = (x, y);
                    } else {
                        total += path_dist(cur, (x, y));
                        cur = (x, y);
                    }
                }
                b'H' => {
                    let mut x = read_path_num(&chars, &mut i)?;
                    if rel {
                        x += cur.0;
                    }
                    total += path_dist(cur, (x, cur.1));
                    cur = (x, cur.1);
                }
                b'V' => {
                    let mut y = read_path_num(&chars, &mut i)?;
                    if rel {
                        y += cur.1;
                    }
                    total += path_dist(cur, (cur.0, y));
                    cur = (cur.0, y);
                }
                b'C' => {
                    let x1 = read_path_num(&chars, &mut i)?;
                    let y1 = read_path_num(&chars, &mut i)?;
                    let x2 = read_path_num(&chars, &mut i)?;
                    let y2 = read_path_num(&chars, &mut i)?;
                    let x = read_path_num(&chars, &mut i)?;
                    let y = read_path_num(&chars, &mut i)?;
                    let (x1, y1, x2, y2, x, y) = if rel {
                        (x1 + cur.0, y1 + cur.1, x2 + cur.0, y2 + cur.1, x + cur.0, y + cur.1)
                    } else {
                        (x1, y1, x2, y2, x, y)
                    };
                    total += cubic_bezier_len(cur, (x1, y1), (x2, y2), (x, y));
                    prev_cubic = Some((x2, y2));
                    cur = (x, y);
                }
                b'S' => {
                    let x2 = read_path_num(&chars, &mut i)?;
                    let y2 = read_path_num(&chars, &mut i)?;
                    let x = read_path_num(&chars, &mut i)?;
                    let y = read_path_num(&chars, &mut i)?;
                    let (mut x2, mut y2, mut x, mut y) = (x2, y2, x, y);
                    if rel {
                        x2 += cur.0;
                        y2 += cur.1;
                        x += cur.0;
                        y += cur.1;
                    }
                    let ctrl1 = match prev_cubic {
                        Some((cx, cy)) => (2.0 * cur.0 - cx, 2.0 * cur.1 - cy),
                        None => cur,
                    };
                    total += cubic_bezier_len(cur, ctrl1, (x2, y2), (x, y));
                    prev_cubic = Some((x2, y2));
                    cur = (x, y);
                }
                b'Q' => {
                    let x1 = read_path_num(&chars, &mut i)?;
                    let y1 = read_path_num(&chars, &mut i)?;
                    let x = read_path_num(&chars, &mut i)?;
                    let y = read_path_num(&chars, &mut i)?;
                    let (x1, y1, x, y) = if rel {
                        (x1 + cur.0, y1 + cur.1, x + cur.0, y + cur.1)
                    } else {
                        (x1, y1, x, y)
                    };
                    total += quad_bezier_len(cur, (x1, y1), (x, y));
                    prev_quad = Some((x1, y1));
                    cur = (x, y);
                }
                b'T' => {
                    let x = read_path_num(&chars, &mut i)?;
                    let y = read_path_num(&chars, &mut i)?;
                    let (mut x, mut y) = (x, y);
                    if rel {
                        x += cur.0;
                        y += cur.1;
                    }
                    let ctrl = match prev_quad {
                        Some((cx, cy)) => (2.0 * cur.0 - cx, 2.0 * cur.1 - cy),
                        None => cur,
                    };
                    total += quad_bezier_len(cur, ctrl, (x, y));
                    prev_quad = Some(ctrl);
                    cur = (x, y);
                }
                b'A' => {
                    let rx = read_path_num(&chars, &mut i)?;
                    let ry = read_path_num(&chars, &mut i)?;
                    let x_rot = read_path_num(&chars, &mut i)?;
                    let f_a = read_path_num(&chars, &mut i)?;
                    let f_s = read_path_num(&chars, &mut i)?;
                    let x = read_path_num(&chars, &mut i)?;
                    let y = read_path_num(&chars, &mut i)?;
                    let (mut x, mut y) = (x, y);
                    if rel {
                        x += cur.0;
                        y += cur.1;
                    }
                    total += arc_len(cur, (x, y), rx, ry, x_rot, f_a, f_s);
                    prev_cubic = None;
                    prev_quad = None;
                    cur = (x, y);
                }
                _ => return None,
            }
            first_set = false;
        }
    }
    Some(total)
}

fn skip_path_sep(chars: &[char], i: &mut usize) {
    while *i < chars.len() && (chars[*i].is_ascii_whitespace() || chars[*i] == ',') {
        *i += 1;
    }
}

fn read_path_num(chars: &[char], i: &mut usize) -> Option<f64> {
    let n = chars.len();
    skip_path_sep(chars, i);
    let start = *i;
    if *i < n && (chars[*i] == '-' || chars[*i] == '+') {
        *i += 1;
    }
    let mut digits = false;
    while *i < n && chars[*i].is_ascii_digit() {
        *i += 1;
        digits = true;
    }
    if *i < n && chars[*i] == '.' {
        *i += 1;
        while *i < n && chars[*i].is_ascii_digit() {
            *i += 1;
            digits = true;
        }
    }
    if !digits {
        *i = start;
        return None;
    }
    if *i < n && (chars[*i] == 'e' || chars[*i] == 'E') {
        let save = *i;
        *i += 1;
        if *i < n && (chars[*i] == '-' || chars[*i] == '+') {
            *i += 1;
        }
        let mut ed = false;
        while *i < n && chars[*i].is_ascii_digit() {
            *i += 1;
            ed = true;
        }
        if !ed {
            *i = save;
        }
    }
    let s: String = chars[start..*i].iter().collect();
    s.parse().ok()
}

fn path_dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt()
}

fn cubic_bezier_len(p0: (f64, f64), p1: (f64, f64), p2: (f64, f64), p3: (f64, f64)) -> f64 {
    let segments = 24;
    let mut len = 0.0;
    let mut prev = p0;
    for s in 1..=segments {
        let t = s as f64 / segments as f64;
        let mt = 1.0 - t;
        let x = mt * mt * mt * p0.0
            + 3.0 * mt * mt * t * p1.0
            + 3.0 * mt * t * t * p2.0
            + t * t * t * p3.0;
        let y = mt * mt * mt * p0.1
            + 3.0 * mt * mt * t * p1.1
            + 3.0 * mt * t * t * p2.1
            + t * t * t * p3.1;
        len += path_dist(prev, (x, y));
        prev = (x, y);
    }
    len
}

fn quad_bezier_len(p0: (f64, f64), p1: (f64, f64), p2: (f64, f64)) -> f64 {
    let segments = 24;
    let mut len = 0.0;
    let mut prev = p0;
    for s in 1..=segments {
        let t = s as f64 / segments as f64;
        let mt = 1.0 - t;
        let x = mt * mt * p0.0 + 2.0 * mt * t * p1.0 + t * t * p2.0;
        let y = mt * mt * p0.1 + 2.0 * mt * t * p1.1 + t * t * p2.1;
        len += path_dist(prev, (x, y));
        prev = (x, y);
    }
    len
}

fn arc_len(
    p0: (f64, f64),
    p1: (f64, f64),
    rx: f64,
    ry: f64,
    x_rot_deg: f64,
    f_a: f64,
    f_s: f64,
) -> f64 {
    let chord = path_dist(p0, p1);
    if !(rx > 0.0) || !(ry > 0.0) || chord <= 0.0 {
        return chord;
    }
    let phi = x_rot_deg.to_radians();
    let cos_phi = phi.cos();
    let sin_phi = phi.sin();
    let x1p = cos_phi * (p0.0 - p1.0) / 2.0 + sin_phi * (p0.1 - p1.1) / 2.0;
    let y1p = -sin_phi * (p0.0 - p1.0) / 2.0 + cos_phi * (p0.1 - p1.1) / 2.0;
    let mut rx2 = rx;
    let mut ry2 = ry;
    let lambda = (x1p * x1p) / (rx2 * rx2) + (y1p * y1p) / (ry2 * ry2);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx2 *= s;
        ry2 *= s;
    }
    let num = (rx2 * rx2) * (ry2 * ry2) - (rx2 * rx2) * (y1p * y1p) - (ry2 * ry2) * (x1p * x1p);
    let den = (rx2 * rx2) * (y1p * y1p) + (ry2 * ry2) * (x1p * x1p);
    let co = if den == 0.0 {
        0.0
    } else {
        (num / den).max(0.0).sqrt()
    };
    let sign = if f_a != f_s { 1.0 } else { -1.0 };
    let cxp = sign * co * ((rx2 * y1p) / ry2);
    let cyp = sign * co * -((ry2 * x1p) / rx2);
    let cx = cos_phi * cxp - sin_phi * cyp + (p0.0 + p1.0) / 2.0;
    let cy = sin_phi * cxp + cos_phi * cyp + (p0.1 + p1.1) / 2.0;
    let angle = |ux: f64, uy: f64, vx: f64, vy: f64| -> f64 {
        let dot = ux * vx + uy * vy;
        let len = path_dist((0.0, 0.0), (ux, uy)) * path_dist((0.0, 0.0), (vx, vy));
        let cos = if len == 0.0 {
            1.0
        } else {
            (dot / len).clamp(-1.0, 1.0)
        };
        let mut a = cos.acos();
        if ux * vy - uy * vx < 0.0 {
            a = -a;
        }
        a
    };
    let theta1 = angle(1.0, 0.0, (x1p - cxp) / rx2, (y1p - cyp) / ry2);
    let mut d_theta = angle(
        (x1p - cxp) / rx2,
        (y1p - cyp) / ry2,
        (-x1p - cxp) / rx2,
        (-y1p - cyp) / ry2,
    );
    if f_s < 0.0 && d_theta > 0.0 {
        d_theta -= 2.0 * std::f64::consts::PI;
    } else if f_s >= 0.0 && d_theta < 0.0 {
        d_theta += 2.0 * std::f64::consts::PI;
    }
    let segments = 32;
    let mut len = 0.0;
    let mut prev = p0;
    for s in 1..=segments {
        let theta = theta1 + d_theta * (s as f64 / segments as f64);
        let x = cx + cos_phi * rx2 * theta.cos() - sin_phi * ry2 * theta.sin();
        let y = cy + sin_phi * rx2 * theta.cos() + cos_phi * ry2 * theta.sin();
        len += path_dist(prev, (x, y));
        prev = (x, y);
    }
    len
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
    let normalized = normalize_css_vars_and_units(markup);
    let normalized = normalize_style_transforms(&normalized);
    let tree = Arc::new(parse_tree(&normalized, &HashMap::new())?);
    cache.lock().ok()?.insert(key, tree.clone());
    Some(tree)
}

const CONTAINER_UNITS: [&str; 6] = ["cqmin", "cqmax", "cqw", "cqh", "vw", "vh"];

fn normalize_css_vars_and_units(markup: &str) -> String {
    if !markup.contains("var(")
        && !CONTAINER_UNITS.iter().any(|unit| markup.contains(unit))
    {
        return markup.to_string();
    }
    let viewport = root_viewport_size(markup);
    let vars = resolve_css_vars(collect_css_vars(markup));
    let mut out = String::with_capacity(markup.len());
    let mut rest = markup;
    loop {
        let style_tag = rest.find("<style");
        let style_attr = rest.find("style=\"");
        let take_attr = match (style_tag, style_attr) {
            (Some(tag_at), Some(attr_at)) => attr_at < tag_at,
            (None, Some(_)) => true,
            _ => false,
        };
        if take_attr {
            let Some(attr_at) = style_attr else {
                out.push_str(rest);
                break;
            };
            let (head, tail) = rest.split_at(attr_at + "style=\"".len());
            out.push_str(head);
            let Some(end) = tail.find('"') else {
                out.push_str(tail);
                break;
            };
            let (value, after) = tail.split_at(end);
            out.push_str(&rewrite_css_text(value, &vars, viewport));
            out.push('"');
            rest = &after[1..];
            continue;
        }
        let Some(tag_at) = style_tag else {
            out.push_str(rest);
            break;
        };
        let (head, tail) = rest.split_at(tag_at);
        out.push_str(head);
        let Some(gt) = tail.find('>') else {
            out.push_str(tail);
            break;
        };
        let body_at = tag_at + gt + 1;
        let (body_head, body_tail) = rest.split_at(body_at);
        out.push_str(body_head);
        let Some(close) = body_tail.to_ascii_lowercase().find("</style>") else {
            out.push_str(body_tail);
            break;
        };
        let (body, after) = body_tail.split_at(close);
        out.push_str(&rewrite_css_text(body, &vars, viewport));
        rest = &after["</style>".len()..];
    }
    out
}

fn rewrite_css_text(text: &str, vars: &HashMap<String, String>, viewport: (f32, f32)) -> String {
    let text = substitute_var_refs(text, vars, 0);
    if CONTAINER_UNITS.iter().any(|unit| text.contains(unit)) {
        rewrite_container_units(&text, viewport)
    } else {
        text
    }
}

fn collect_css_vars(markup: &str) -> HashMap<String, String> {
    let mut vars = HashMap::new();
    let mut rest = markup;
    while let Some(i) = rest.find("style=\"") {
        let (_, tail) = rest.split_at(i + "style=\"".len());
        let Some(end) = tail.find('"') else { break };
        let (value, after) = tail.split_at(end);
        harvest_css_vars(value, &mut vars);
        rest = &after[1..];
    }
    let mut rest = markup;
    while let Some(i) = rest.find("<style") {
        let (_, tail) = rest.split_at(i);
        let Some(gt) = tail.find('>') else { break };
        let (_, body_tail) = rest.split_at(i + gt + 1);
        let Some(close) = body_tail.to_ascii_lowercase().find("</style>") else {
            break;
        };
        let (body, after) = body_tail.split_at(close);
        harvest_css_vars(body, &mut vars);
        rest = &after["</style>".len()..];
    }
    vars
}

fn harvest_css_vars(text: &str, vars: &mut HashMap<String, String>) {
    for decl in text.split(';') {
        let Some((name, value)) = decl.split_once(':') else {
            continue;
        };
        let name = name.trim();
        if let Some(key) = name.strip_prefix("--") {
            vars.insert(key.to_string(), value.trim().to_string());
        }
    }
}

fn resolve_css_vars(vars: HashMap<String, String>) -> HashMap<String, String> {
    let mut resolved = vars.clone();
    for _ in 0..4 {
        let mut next = resolved.clone();
        for (key, value) in &vars {
            next.insert(key.clone(), substitute_var_refs(value, &vars, 0));
        }
        if next == resolved {
            break;
        }
        resolved = next;
    }
    resolved
}

pub(crate) fn substitute_var_refs(text: &str, vars: &HashMap<String, String>, depth: u8) -> String {
    if depth > 4 {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("var(") {
        out.push_str(&rest[..i]);
        let after = &rest[i + "var(".len()..];
        let Some(close) = matching_paren(after) else {
            out.push_str(after);
            return out;
        };
        let (inner, tail) = after.split_at(close);
        let (name, fallback) = match inner.split_once(',') {
            Some((name, fallback)) => (name.trim(), Some(fallback.trim())),
            None => (inner.trim(), None),
        };
        match vars.get(name.trim_start_matches("--")) {
            Some(value) => out.push_str(value),
            None => match fallback {
                Some(fallback) => out.push_str(&substitute_var_refs(fallback, vars, depth + 1)),
                None => {
                    out.push_str(&rest[i..]);
                    return out;
                }
            },
        }
        rest = &tail[1..];
    }
    out.push_str(rest);
    out
}

fn matching_paren(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => return Some(i),
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

fn root_viewport_size(markup: &str) -> (f32, f32) {
    let side = |tag: &str, name: &str| -> Option<f32> {
        let key = format!("{name}=\"");
        let at = tag.find(&key)? + key.len();
        let rest = &tag[at..];
        let close = rest.find('"')?;
        rest[..close]
            .trim()
            .trim_end_matches("px")
            .trim()
            .parse::<f32>()
            .ok()
    };
    let Some(start) = markup.find("<svg") else {
        return (1920.0, 1080.0);
    };
    let Some(end) = markup[start..].find('>') else {
        return (1920.0, 1080.0);
    };
    let tag = &markup[start..start + end];
    (
        side(tag, "width").filter(|v| *v > 0.0).unwrap_or(1920.0),
        side(tag, "height").filter(|v| *v > 0.0).unwrap_or(1080.0),
    )
}

fn rewrite_container_units(text: &str, viewport: (f32, f32)) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let starts_number = c.is_ascii_digit()
            || c == '.'
            || ((c == '+' || c == '-') && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit()));
        let detached = i == 0
            || !chars[i - 1].is_alphanumeric()
                && !matches!(chars[i - 1], '_' | '-' | '.' | '%' | '+');
        if starts_number && detached {
            let mut j = i + usize::from(matches!(c, '+' | '-'));
            while j < chars.len() && (chars[j].is_ascii_digit() || chars[j] == '.') {
                j += 1;
            }
            let mut k = j;
            while k < chars.len() && (chars[k].is_alphanumeric() || chars[k] == '%') {
                k += 1;
            }
            let unit: String = chars[j..k].iter().collect();
            let parsed: Option<f32> = chars[i..j].iter().collect::<String>().parse().ok();
            if let Some(px) = parsed.and_then(|value| container_unit_px(&unit, value, viewport)) {
                out.push_str(&format!("{px}px"));
                i = k;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

fn container_unit_px(unit: &str, value: f32, viewport: (f32, f32)) -> Option<f32> {
    let scale = match unit.to_ascii_lowercase().as_str() {
        "cqw" | "vw" => viewport.0,
        "cqh" | "vh" => viewport.1,
        "cqmin" => viewport.0.min(viewport.1),
        "cqmax" => viewport.0.max(viewport.1),
        _ => return None,
    };
    Some(value * scale / 100.0)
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
            T::Matrix3d { values } => {
                if !crate::geom::Mat4(*values).is_3d() {
                    parts.push(format!(
                        "matrix({} {} {} {} {} {})",
                        values[0], values[1], values[4], values[5], values[12], values[13]
                    ));
                }
            }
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

fn svg_root_tag(markup: &str) -> &str {
    let Some(start) = markup.find("<svg") else {
        return "";
    };
    let rest = &markup[start..];
    let mut quote = 0u8;
    for (i, &b) in rest.as_bytes().iter().enumerate() {
        if i < 4 {
            continue;
        }
        if quote != 0 {
            if b == quote {
                quote = 0;
            }
            continue;
        }
        match b {
            b'"' | b'\'' => quote = b,
            b'>' => return &rest[..i + 1],
            _ => {}
        }
    }
    rest
}

fn svg_attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let name = name.to_ascii_lowercase();
    let mut from = 0usize;
    while let Some(rel) = lower[from..].find(&name) {
        let at = from + rel;
        let prev_ok = at == 0 || !tag.as_bytes()[at - 1].is_ascii_alphanumeric();
        let after = &tag[at + name.len()..];
        let after = after.trim_start();
        if prev_ok && after.starts_with('=') {
            let val = after[1..].trim_start();
            let quote = val.as_bytes().first().copied().filter(|q| *q == b'"' || *q == b'\'');
            let owned;
            let raw = match quote {
                Some(q) => {
                    let inner = &val[1..];
                    let end = inner.find(q as char)?;
                    owned = inner[..end].to_string();
                    &owned
                }
                None => {
                    let end = val
                        .find(|c: char| c.is_whitespace())
                        .unwrap_or(val.len());
                    &val[..end]
                }
            };
            return Some(raw.to_string());
        }
        from = at + 1;
    }
    None
}

fn svg_aspect(value: Option<&str>) -> (u8, bool) {
    let mut x = 1usize;
    let mut y = 1usize;
    let mut slice = false;
    match value {
        None => {}
        Some(text) => {
            for tok in text.split_whitespace() {
                match tok.to_ascii_lowercase().as_str() {
                    "none" => return (0, false),
                    "meet" => slice = false,
                    "slice" => slice = true,
                    "xmin" => x = 0,
                    "xmid" => x = 1,
                    "xmax" => x = 2,
                    "ymin" => y = 0,
                    "ymid" => y = 1,
                    "ymax" => y = 2,
                    _ => {}
                }
            }
        }
    }
    ((x * 3 + y + 1) as u8, slice)
}

fn svg_view_box(markup: &str) -> Option<[f64; 4]> {
    let tag = svg_root_tag(markup);
    if tag.is_empty() {
        return None;
    }
    let raw = svg_attr(tag, "viewBox")?;
    let parts: Vec<&str> = raw.split_whitespace().collect();
    if parts.len() != 4 {
        return None;
    }
    let mut out = [0.0f64; 4];
    for (slot, part) in out.iter_mut().zip(parts) {
        *slot = part.parse().ok()?;
    }
    (out[2] > 0.0 && out[3] > 0.0).then_some(out)
}

fn vb_transform(vb: [f64; 4], w: f64, h: f64, aspect: (u8, bool)) -> (f64, f64, f64, f64) {
    let (sx0, sy0) = (w / vb[2], h / vb[3]);
    let (sx, sy) = if aspect.0 == 0 {
        (sx0, sy0)
    } else {
        let s = if aspect.1 { sx0.max(sy0) } else { sx0.min(sy0) };
        (s, s)
    };
    let x = -vb[0] * sx;
    let y = -vb[1] * sy;
    let ww = w - vb[2] * sx;
    let hh = h - vb[3] * sy;
    if aspect.0 == 0 {
        return (sx, sy, x, y);
    }
    let code = aspect.0 as usize;
    let x_part = (code - 1) / 3;
    let y_part = (code - 1) % 3;
    let tx = x + match x_part {
        0 => 0.0,
        1 => ww / 2.0,
        _ => ww,
    };
    let ty = y + match y_part {
        0 => 0.0,
        1 => hh / 2.0,
        _ => hh,
    };
    (sx, sy, tx, ty)
}


pub fn emit_svg(
    builder: &mut DrawOpBuilder,
    tree: &usvg::Tree,
    dst: Rect4,
    clip_overflow: bool,
    root_markup: &str,
) {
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
        let base = Transform::from_scale(dst.width / tw, dst.height / th).pre_translate(dst.x, dst.y);
        match svg_view_box(root_markup) {
            Some(vb) => {
                let aspect = svg_aspect(svg_attr(svg_root_tag(root_markup), "preserveAspectRatio").as_deref());
                let (isx, isy, itx, ity) = vb_transform(vb, tw as f64, th as f64, aspect);
                let (osx, osy, otx, oty) =
                    vb_transform(vb, dst.width as f64, dst.height as f64, aspect);
                if isx > 0.0 && isy > 0.0 {
                    let mx = osx / isx;
                    let my = osy / isy;
                    Transform::from_row(
                        mx as f32,
                        0.0,
                        0.0,
                        my as f32,
                        (otx - mx * itx + dst.x as f64) as f32,
                        (oty - my * ity + dst.y as f64) as f32,
                    )
                } else {
                    base
                }
            }
            None => base,
        }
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
