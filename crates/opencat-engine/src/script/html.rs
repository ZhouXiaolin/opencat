
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::{Value, json};

use crate::resource::fetch::{build_http_client, build_preload_runtime, download_bytes};
use crate::script::EngineJsContext;
use opencat_core::parse::ParsedComposition;
use opencat_core::parse::dom::DomElement;
use opencat_core::parse::html::{HtmlScript, parse_html, scope_composition_css};
use opencat_core::parse::hyperframes;
use opencat_core::script::dispatch::{binding_shim_js, dispatch_binding};
use opencat_core::script::js_context::JsContext;

pub fn parse_with_base_dir(input: &str, base_dir: Option<&Path>) -> Result<ParsedComposition> {
    let (extract, driver) = extract_html_with_base_dir(input, base_dir)?;
    opencat_core::parse::extract::from_extract(&extract, &driver, base_dir)
}

fn resolve_external(base_dir: &Path, url: &str) -> Result<String> {
    if url.starts_with("http://") || url.starts_with("https://") {
        fetch_remote_text(base_dir, url)
    } else {
        let path = base_dir.join(url);
        std::fs::read_to_string(&path)
            .with_context(|| format!("html: failed to read `{url}` ({})", path.display()))
    }
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &byte in bytes {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x00000100000001b3);
    }
    hash
}

fn cache_file_name(url: &str) -> String {
    let mut name: String = url
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if name.len() > 120 {
        let hash = fnv1a64(url.as_bytes());
        name.truncate(120);
        name.push_str(&format!("_{hash:016x}"));
    }
    name
}

fn global_oc_cache_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    if home.is_empty() {
        return None;
    }
    Some(
        PathBuf::from(home)
            .join(".opencat")
            .join("cache")
            .join("oc-cache"),
    )
}

fn cache_read_candidates(base_dir: &Path, rel: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(g) = global_oc_cache_dir() {
        out.push(g.join(rel.strip_prefix(".oc-cache").unwrap_or(rel)));
        out.push(g.join(rel));
    }
    out.push(base_dir.join(rel));
    out
}

fn cache_abs_path(base_dir: &Path, rel: &Path) -> PathBuf {
    cache_read_candidates(base_dir, rel)
        .into_iter()
        .find(|path| path.is_file())
        .unwrap_or_else(|| rel.to_path_buf())
}

fn cache_write_dir(base_dir: &Path, sub: &str) -> PathBuf {
    match global_oc_cache_dir() {
        Some(g) => g.join(sub),
        None => base_dir.join(".oc-cache").join(sub),
    }
}

fn fetch_remote_text(base_dir: &Path, url: &str) -> Result<String> {
    let (_, bytes) = fetch_remote_bytes(base_dir, url)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub(crate) fn fetch_remote_bytes(base_dir: &Path, url: &str) -> Result<(PathBuf, Vec<u8>)> {
    let rel = Path::new(".oc-cache")
        .join("net")
        .join(cache_file_name(url));
    for path in cache_read_candidates(base_dir, &rel) {
        if let Ok(bytes) = std::fs::read(&path) {
            return Ok((rel, bytes));
        }
    }
    let dir = cache_write_dir(base_dir, "net");
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("html: failed to create cache dir {}", dir.display()))?;
    let path = dir.join(cache_file_name(url));
    let client = build_http_client("html: failed to build http client")?;
    let rt = build_preload_runtime("html remote resources")?;
    let mut last: Option<anyhow::Error> = None;
    for _ in 0..3 {
        match rt.block_on(download_bytes(&client, url)) {
            Ok(bytes) => {
                std::fs::write(&path, &bytes)
                    .with_context(|| format!("html: failed to write cache {}", path.display()))?;
                return Ok((rel, bytes));
            }
            Err(err) => {
                last = Some(err);
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
        }
    }
    Err(last.expect("loop ran at least once"))
}

fn probe_video_dims(base: &Path, path: Option<&str>, url: Option<&str>) -> Option<(u32, u32)> {
    let meta = match (path, url) {
        (Some(p), _) => crate::probe::probe_video_path(&base.join(p)).ok()?,
        (None, Some(u)) if u.starts_with("http://") || u.starts_with("https://") => {
            let bytes = fetch_remote_bytes(base, u).ok().map(|(_, b)| b)?;
            crate::probe::probe_video(&bytes).ok()?
        }
        _ => return None,
    };
    Some((meta.width, meta.height))
}

fn inject_video_intrinsic_dims(root: &mut DomElement, base: &Path) {
    let mut cache: HashMap<String, Option<(u32, u32)>> = HashMap::new();
    inject_video_dims_walk(root, base, &mut cache);
}

fn inject_video_dims_walk(
    el: &mut DomElement,
    base: &Path,
    cache: &mut HashMap<String, Option<(u32, u32)>>,
) {
    if let DomElement::Video {
        path,
        url,
        intrinsic_width,
        intrinsic_height,
        ..
    } = el
        && (intrinsic_width.is_none() || intrinsic_height.is_none())
    {
        let key = path.clone().or_else(|| url.clone());
        if let Some(key) = key {
            let dims = match cache.get(&key) {
                Some(cached) => *cached,
                None => {
                    let dims = probe_video_dims(base, path.as_deref(), url.as_deref());
                    cache.insert(key.clone(), dims);
                    dims
                }
            };
            if let Some((w, h)) = dims {
                *intrinsic_width = Some(w);
                *intrinsic_height = Some(h);
            }
        }
    }
    if let Some(children) = el.children_mut() {
        for child in children.iter_mut() {
            inject_video_dims_walk(child, base, cache);
        }
    }
}

fn find_statement_end(s: &str) -> usize {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (i, c) in s.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None => match c {
                '"' | '\'' => quote = Some(c),
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                ';' if depth == 0 => return i,
                _ => {}
            },
        }
    }
    s.len()
}

fn expand_css_imports(base_dir: &Path, css: &str) -> Result<String> {
    let mut out = String::new();
    let mut rest = css;
    while let Some(at) = rest.find("@import") {
        rest = &rest[at + "@import".len()..];
        let end = find_statement_end(rest);
        let stmt = rest[..end].trim();
        let target = stmt
            .strip_prefix("url(")
            .and_then(|s| s.split(')').next())
            .unwrap_or(stmt)
            .trim()
            .trim_matches(|c| c == '"' || c == '\'');
        if !target.is_empty() {
            match resolve_external(base_dir, target) {
                Ok(text) => {
                    out.push('\n');
                    out.push_str(&text);
                }
                Err(err) => eprintln!("html: @import `{target}` 失败，跳过：{err:#}"),
            }
        }
        rest = &rest[end..];
    }
    Ok(out)
}

type FontFaceAsset = (String, PathBuf, Vec<u8>);

fn css_font_faces(
    base_dir: &Path,
    css: &str,
) -> Result<(Vec<FontFaceAsset>, Vec<String>)> {
    let sheet = opencat_core::css::CssStylesheet::parse(css)?;
    let declared: Vec<String> = sheet.font_faces.iter().map(|f| f.family.clone()).collect();
    let mut out: Vec<FontFaceAsset> = Vec::new();
    for face in &sheet.font_faces {
        let Some(url) = face.urls.iter().find(|u| {
            let lower = u.split(['?', '#']).next().unwrap_or(u).to_ascii_lowercase();
            !lower.ends_with(".woff")
        }) else {
            eprintln!("html: @font-face `{}` 只有 woff 源，跳过", face.family);
            continue;
        };
        let (rel, bytes) = if url.starts_with("http://") || url.starts_with("https://") {
            match fetch_remote_bytes(base_dir, url) {
                Ok((rel, bytes)) => (cache_abs_path(base_dir, &rel), bytes),
                Err(err) => {
                    eprintln!("html: @font-face `{}` 下载失败，跳过：{err:#}", face.family);
                    continue;
                }
            }
        } else {
            let rel = PathBuf::from(url);
            let bytes = std::fs::read(base_dir.join(&rel))
                .with_context(|| format!("html: failed to read font `{url}`"))?;
            (rel, bytes)
        };
        let is_woff2 = url
            .split(['?', '#'])
            .next()
            .unwrap_or(url)
            .to_ascii_lowercase()
            .ends_with(".woff2")
            || bytes.starts_with(b"wOF2");
        let (rel, bytes) = if is_woff2 {
            let name = format!("woff2-{}.ttf", cache_file_name(url));
            let cache_rel = PathBuf::from(".oc-cache/fonts").join(&name);
            let cached = cache_read_candidates(base_dir, &cache_rel)
                .into_iter()
                .find_map(|path| {
                    std::fs::read(&path)
                        .ok()
                        .filter(|cached| !cached.starts_with(b"wOF2"))
                        .map(|cached| (path, cached))
                });
            if let Some((cache_path, cached)) = cached {
                (cache_path, cached)
            } else {
                let decoded = opencat_core::fonts::decode_woff2_if_needed(bytes);
                if decoded.starts_with(b"wOF2") {
                    eprintln!("html: @font-face `{}` woff2 解码失败，跳过", face.family);
                    continue;
                }
                let dir = cache_write_dir(base_dir, "fonts");
                let cache_path = dir.join(&name);
                if let Err(err) = std::fs::create_dir_all(&dir)
                    .and_then(|_| std::fs::write(&cache_path, &decoded))
                {
                    eprintln!("html: woff2 缓存写盘失败：{err:#}");
                }
                (cache_path, decoded)
            }
        } else {
            let decoded = opencat_core::fonts::decode_woff2_if_needed(bytes);
            (rel, decoded)
        };
        if out.iter().all(|(f, p, _)| f != &face.family || *p != rel) {
            out.push((face.family.clone(), rel, bytes));
        }
    }
    let covers: Vec<bool> = out
        .iter()
        .map(|(_, _, bytes)| opencat_core::fonts::covers_basic_latin(bytes))
        .collect();
    let mut order: Vec<usize> = (0..out.len()).collect();
    order.sort_by_key(|i| (&out[*i].0, !covers[*i]));
    let sorted = order
        .into_iter()
        .map(|i| out[i].clone())
        .collect::<Vec<_>>();
    Ok((sorted, declared))
}

fn html_font_cache_path(file: &str, bytes: &[u8]) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let dir = home.join(".opencat").join("cache").join("html-fonts");
    let path = dir.join(file);
    if !path.exists()
        && std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, bytes)).is_err()
    {
        return None;
    }
    Some(path)
}

fn append_default_html_fonts(css: &str, mut faces: Vec<FontFaceAsset>, declared: &[String]) -> Vec<FontFaceAsset> {
    for face in crate::fonts::html_default_font_faces() {
        let family = face.family;
        if declared.iter().any(|d| d.eq_ignore_ascii_case(family)) {
            continue;
        }
        if !css.contains(family) {
            continue;
        }
        let Some(path) = html_font_cache_path(face.file, face.bytes) else {
            continue;
        };
        if faces.iter().all(|(f, p, _)| f != family || *p != path) {
            faces.push((family.to_string(), path, face.bytes.to_vec()));
        }
    }
    faces
}

const GOOGLE_FONT_CSS_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

const GOOGLE_FONT_SKIP_FAMILIES: [&str; 20] = [
    "sans-serif",
    "serif",
    "monospace",
    "cursive",
    "fantasy",
    "system-ui",
    "ui-sans-serif",
    "ui-serif",
    "ui-monospace",
    "ui-rounded",
    "emoji",
    "math",
    "fangsong",
    "-apple-system",
    "blinkmacsystemfont",
    "inherit",
    "initial",
    "unset",
    "revert",
    "revert-layer",
];

const GOOGLE_FONT_BUILTIN_FAMILIES: [&str; 2] = ["inter", "jetbrains mono"];

const FONT_ALIAS_CANONICAL: [(&str, &str); 69] = [
    ("inter", "Inter"),
    ("montserrat", "Montserrat"),
    ("outfit", "Outfit"),
    ("nunito", "Nunito"),
    ("oswald", "Oswald"),
    ("league gothic", "League Gothic"),
    ("archivo black", "Archivo Black"),
    ("space mono", "Space Mono"),
    ("ibm plex mono", "IBM Plex Mono"),
    ("jetbrains mono", "JetBrains Mono"),
    ("eb garamond", "EB Garamond"),
    ("playfair display", "Playfair Display"),
    ("source code pro", "Source Code Pro"),
    ("noto sans jp", "Noto Sans JP"),
    ("roboto", "Roboto"),
    ("open sans", "Open Sans"),
    ("lato", "Lato"),
    ("poppins", "Poppins"),
    ("helvetica neue", "Inter"),
    ("helvetica", "Inter"),
    ("arial", "Inter"),
    ("helvetica bold", "Inter"),
    ("futura", "Montserrat"),
    ("din alternate", "Montserrat"),
    ("arial black", "Montserrat"),
    ("bebas neue", "League Gothic"),
    ("courier new", "JetBrains Mono"),
    ("courier", "JetBrains Mono"),
    ("garamond", "EB Garamond"),
    ("noto sans japanese", "Noto Sans JP"),
    ("segoe ui", "Roboto"),
    ("sf pro", "Inter"),
    ("sf pro display", "Inter"),
    ("sf pro text", "Inter"),
    ("sf pro rounded", "Inter"),
    ("avenir", "Inter"),
    ("avenir next", "Inter"),
    ("lucida grande", "Inter"),
    ("geneva", "Inter"),
    ("optima", "Inter"),
    ("verdana", "Inter"),
    ("tahoma", "Inter"),
    ("trebuchet ms", "Inter"),
    ("calibri", "Inter"),
    ("candara", "Inter"),
    ("corbel", "Inter"),
    ("lucida sans", "Inter"),
    ("lucida sans unicode", "Inter"),
    ("noto sans", "Inter"),
    ("dejavu sans", "Inter"),
    ("liberation sans", "Inter"),
    ("sf mono", "JetBrains Mono"),
    ("menlo", "JetBrains Mono"),
    ("monaco", "JetBrains Mono"),
    ("consolas", "JetBrains Mono"),
    ("lucida console", "JetBrains Mono"),
    ("lucida sans typewriter", "JetBrains Mono"),
    ("andale mono", "JetBrains Mono"),
    ("dejavu sans mono", "JetBrains Mono"),
    ("liberation mono", "JetBrains Mono"),
    ("georgia", "EB Garamond"),
    ("palatino", "EB Garamond"),
    ("palatino linotype", "EB Garamond"),
    ("book antiqua", "EB Garamond"),
    ("cambria", "EB Garamond"),
    ("times", "EB Garamond"),
    ("times new roman", "EB Garamond"),
    ("dejavu serif", "EB Garamond"),
    ("liberation serif", "EB Garamond"),
];

fn font_alias_canonical(family: &str) -> Option<&'static str> {
    FONT_ALIAS_CANONICAL
        .iter()
        .find(|(key, _)| *key == family)
        .map(|(_, canonical)| *canonical)
}

fn inject_alias_local_faces(faces: &mut Vec<FontFaceAsset>, display: &str, canonical: &str) -> bool {
    let mut injected = false;
    for face in crate::fonts::html_default_font_faces() {
        if !face.family.eq_ignore_ascii_case(canonical) {
            continue;
        }
        let Some(path) = html_font_cache_path(face.file, face.bytes) else {
            continue;
        };
        if faces.iter().all(|(f, p, _)| f != display || *p != path) {
            faces.push((display.to_string(), path, face.bytes.to_vec()));
            injected = true;
        }
    }
    injected
}

fn fetch_google_font_css(base_dir: &Path, url: &str) -> Result<String> {
    let rel = Path::new(".oc-cache")
        .join("net")
        .join(cache_file_name(url));
    for path in cache_read_candidates(base_dir, &rel) {
        if let Ok(bytes) = std::fs::read(&path) {
            return Ok(String::from_utf8_lossy(&bytes).into_owned());
        }
    }
    let dir = cache_write_dir(base_dir, "net");
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("html: failed to create cache dir {}", dir.display()))?;
    let path = dir.join(cache_file_name(url));
    let client = reqwest::Client::builder()
        .user_agent(GOOGLE_FONT_CSS_USER_AGENT)
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .context("html: failed to build google fonts http client")?;
    let rt = build_preload_runtime("html google fonts")?;
    let mut last: Option<anyhow::Error> = None;
    for _ in 0..3 {
        let mut client_error = false;
        let result = rt.block_on(async {
            let resp = client
                .get(url)
                .header("Accept", "text/css,*/*;q=0.1")
                .send()
                .await
                .with_context(|| format!("failed to download asset from {url}"))?;
            let status = resp.status();
            if status.is_client_error() {
                client_error = true;
                return Err(anyhow::anyhow!(
                    "download failed for {url}: HTTP {}",
                    status.as_u16()
                ));
            }
            resp.error_for_status()?
                .bytes()
                .await
                .with_context(|| format!("failed to read downloaded bytes from {url}"))
        });
        match result {
            Ok(bytes) => {
                std::fs::write(&path, &bytes)
                    .with_context(|| format!("html: failed to write cache {}", path.display()))?;
                return Ok(String::from_utf8_lossy(&bytes).into_owned());
            }
            Err(err) => {
                if client_error {
                    return Err(err);
                }
                last = Some(err);
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
        }
    }
    Err(last.expect("loop ran at least once"))
}

fn google_css2_url(family: &str, weight: u16, italic: bool) -> String {
    let encoded = family
        .replace(' ', "+")
        .replace('"', "")
        .replace('\'', "");
    let axis = if italic {
        format!("ital,wght@1,{weight}")
    } else {
        format!("wght@{weight}")
    };
    format!("https://fonts.googleapis.com/css2?family={encoded}:{axis}")
}

fn hf_compat_enabled() -> bool {
    !opencat_core::env::value("OC_HF_COMPAT").is_some_and(|value| {
        matches!(value.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off")
    })
}

fn inject_google_fonts(
    base_dir: &Path,
    css_text: &str,
    html: &str,
    nested: &str,
    mut faces: Vec<FontFaceAsset>,
    mut declared: Vec<String>,
) -> (Vec<FontFaceAsset>, Vec<String>) {
    if !hf_compat_enabled() {
        return (faces, declared);
    }
    let mut family_values: Vec<String> = Vec::new();
    let mut weight_values: std::collections::BTreeSet<u16> = std::collections::BTreeSet::new();
    for text in [css_text, html, nested] {
        let (mentioned, weights) = opencat_core::css::css_font_mentions(text);
        family_values.extend(mentioned);
        weight_values.extend(weights);
    }
    let mut families: Vec<(String, String)> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for family in &family_values {
        let normalized = family.to_ascii_lowercase();
        if normalized.is_empty()
            || normalized.contains("var(")
            || GOOGLE_FONT_SKIP_FAMILIES.contains(&normalized.as_str())
            || declared.iter().any(|d| d.eq_ignore_ascii_case(family))
        {
            continue;
        }
        if seen.insert(normalized.clone()) {
            families.push((family.clone(), normalized));
        }
    }
    if family_values
        .iter()
        .any(|family| opencat_core::style::hf_generic_family_name(family))
        && !declared.iter().any(|d| d.eq_ignore_ascii_case("Inter"))
        && inject_alias_local_faces(&mut faces, "Inter", "Inter")
    {
        declared.push("Inter".to_string());
    }
    if families.is_empty() {
        return (faces, declared);
    }
    let mut weights: std::collections::BTreeSet<u16> = std::collections::BTreeSet::new();
    weights.insert(400);
    weights.insert(700);
    weights.extend(weight_values);
    let italic_needed = [css_text, html, nested].iter().any(|text| {
        let lower = text.to_ascii_lowercase();
        lower.contains("italic") || lower.contains("oblique")
    });
    let mut synth_css = String::new();
    for (display, normalized) in &families {
        let alias = font_alias_canonical(normalized)
            .filter(|canonical| !canonical.eq_ignore_ascii_case(display));
        if let Some(canonical) = alias
            && GOOGLE_FONT_BUILTIN_FAMILIES
                .iter()
                .any(|builtin| builtin.eq_ignore_ascii_case(canonical))
        {
            if inject_alias_local_faces(&mut faces, display, canonical)
                && !declared.iter().any(|d| d.eq_ignore_ascii_case(display))
            {
                declared.push(display.to_string());
            }
            continue;
        }
        let lookup = alias.unwrap_or(display.as_str());
        let builtin = GOOGLE_FONT_BUILTIN_FAMILIES
            .contains(&display.to_ascii_lowercase().as_str());
        let mut styles: Vec<bool> = Vec::new();
        if !builtin {
            styles.push(false);
        }
        if italic_needed {
            styles.push(true);
        }
        for italic in styles {
            for &weight in &weights {
                let url = google_css2_url(lookup, weight, italic);
                let css = match fetch_google_font_css(base_dir, &url) {
                    Ok(css) => css,
                    Err(err) => {
                        eprintln!(
                            "html: Google Fonts `{display}` {weight}{} 获取失败，跳过：{err:#}",
                            if italic { " italic" } else { "" }
                        );
                        break;
                    }
                };
                let blocks = opencat_core::css::font_face_blocks(&css);
                let latin_only = blocks.iter().any(|(_, _, flagged)| *flagged);
                for (_, block, is_latin) in &blocks {
                    if latin_only && !*is_latin {
                        continue;
                    }
                    synth_css.push_str(&opencat_core::css::rewrite_font_face_family(block, display));
                    synth_css.push('\n');
                }
            }
        }
    }
    if synth_css.is_empty() {
        return (faces, declared);
    }
    match css_font_faces(base_dir, &synth_css) {
        Ok((new_faces, new_declared)) => {
            for (family, path, bytes) in new_faces {
                if faces
                    .iter()
                    .all(|(f, p, _)| f != &family || *p != path)
                {
                    faces.push((family, path, bytes));
                }
            }
            for family in new_declared {
                let normalized = family.to_ascii_lowercase();
                if GOOGLE_FONT_BUILTIN_FAMILIES.contains(&normalized.as_str()) {
                    continue;
                }
                if !declared.iter().any(|d| d.eq_ignore_ascii_case(&family)) {
                    declared.push(family);
                }
            }
        }
        Err(err) => {
            eprintln!("html: Google Fonts 注入 CSS 解析失败，跳过：{err:#}");
        }
    }
    (faces, declared)
}

pub fn extract_html_with_base_dir(input: &str, base_dir: Option<&Path>) -> Result<(Value, String)> {
    let doc = parse_html(input, 30)?;
    let base = base_dir.unwrap_or_else(|| Path::new("."));

    let mut css_text = doc.css_text.clone();
    for link in &doc.links {
        if link.rel.eq_ignore_ascii_case("stylesheet") {
            css_text.push('\n');
            css_text.push_str(&resolve_external(base, &link.href)?);
        }
    }

    let meta = doc.meta.clone();

    let mut tree = doc
        .root
        .clone()
        .ok_or_else(|| anyhow::anyhow!("html: no composition root (data-composition-id)"))?;

    let mut scripts = doc.scripts.clone();
    let mut src_rewrites = std::collections::HashMap::new();
    let mut nested_font_text = String::new();
    let mut comp_offsets: Vec<(String, f64)> = composition_id(&tree)
        .map(|id| (id, 0.0))
        .into_iter()
        .collect();
    if !doc.composition_hosts.is_empty() {
        splice_nested_hosts(
            &mut tree,
            &mut css_text,
            &mut scripts,
            base,
            0.0,
            &mut src_rewrites,
            &mut comp_offsets,
            &mut nested_font_text,
        )?;
    }

    inject_video_intrinsic_dims(&mut tree, base);

    let imported = expand_css_imports(base, &css_text)?;
    css_text.push_str(&imported);
    let (css_fonts, declared_families) = css_font_faces(base, &css_text)?;
    let (css_fonts, declared_families) = inject_google_fonts(
        base,
        &css_text,
        input,
        &nested_font_text,
        css_fonts,
        declared_families,
    );
    let css_fonts = append_default_html_fonts(&css_text, css_fonts, &declared_families);

    let seed = json!({
        "meta": meta,
        "tree": tree,
        "css": css_text,
        "html": true,
        "head_meta": doc.head_meta,
    });

    let driver = build_html_driver(
        &scripts,
        base,
        &seed,
        doc.import_map.as_deref(),
        &src_rewrites,
        &comp_offsets,
    )?;
    if let Some(path) = std::env::var_os("OC_DUMP_DRIVER") {
        let _ = std::fs::write(&path, &driver);
    }

    let fallback_dirs: Vec<String> = crate::fonts::engine_font_fallback_dirs()
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let fallback_refs: Vec<&str> = fallback_dirs.iter().map(|s| s.as_str()).collect();
    let mut db = opencat_core::text::extend_font_db_with_dirs(
        &opencat_core::text::empty_font_db(),
        &fallback_refs,
    );
    for (family, _, bytes) in &css_fonts {
        opencat_core::fonts::load_css_face(&mut db, bytes.clone(), family);
    }
    let db = std::sync::Arc::new(db);
    let (mut extract, driver) = opencat_core::text::scope_font_db(
        &db,
        || -> Result<(Value, String)> {
            let ctx = EngineJsContext::new()?;
            ctx.eval(
            "globalThis.ctx = globalThis.ctx || {\
             global:{time:0, duration:0, frame:0}, current:{time:0, duration:0, frame:0}, \
             __currentCanvasTarget:'',\
             __targetRegistry:{visual:Object.create(null),canvas:Object.create(null),nonVisual:Object.create(null)}\
         };\
         globalThis.__opencatDrivers = globalThis.__opencatDrivers || Object.create(null);",
        )?;
            ctx.install_dispatcher(dispatch_binding)?;
            ctx.eval(&binding_shim_js())?;
            ctx.eval(
                "var __opencatOriginalRandom = Math.random;\
                 Math.random = function() {\
                   var seed = (typeof ctx !== 'undefined' && ctx && ctx.current) ? Number(ctx.current.frame || 0) : 0;\
                   return __util_random_seeded(seed + __opencatRandomCallIndex++);\
                 };\
                 globalThis.__opencatRandomCallIndex = 0;",
            )?;
            opencat_core::script::runtime::install_runtime(&ctx)?;
            crate::script::bridge::install_asset_bridge(&ctx, base);
            ctx.eval(&driver)?;
            for round in 0..64 {
                let _ = ctx.eval(&format!(
                    "if (globalThis.__ocVirtTimerAdvance) globalThis.__ocVirtTimerAdvance({});",
                    (round + 1) * 16
                ));
                ctx.run_microtasks();
                let pending = ctx.eval_json(
                "(function(){ return globalThis.__ocRafQueue ? globalThis.__ocRafQueue.length : 0; })()",
            )?;
                if pending.as_u64().unwrap_or(0) == 0 {
                    break;
                }
                ctx.eval("globalThis.__ocFlushRaf();")?;
            }
            ctx.run_microtasks();
            ctx.eval("if (globalThis.__ocFlushObservers) globalThis.__ocFlushObservers();")?;
            let extract = eval_json_string(&ctx, "globalThis.__ocHtmlExtract()")?;
            if let Some(path) = std::env::var_os("OC_DUMP_EXTRACT") {
                let _ = std::fs::write(&path, serde_json::to_string_pretty(&extract)?);
            }
            Ok((extract, driver))
        },
    )?;
    if !css_fonts.is_empty() {
        let faces: Vec<Value> = css_fonts
            .iter()
            .enumerate()
            .map(|(i, (family, rel, _))| {
                json!({
                    "id": format!("css-font-{i}"),
                    "family": family,
                    "path": rel.to_string_lossy().replace('\\', "/"),
                })
            })
            .collect();
        extract["fonts"] = json!({ "css": true, "faces": faces });
    }
    Ok((extract, driver))
}

fn splice_nested_hosts(
    root: &mut DomElement,
    css: &mut String,
    scripts: &mut Vec<HtmlScript>,
    base_dir: &Path,
    offset: f64,
    src_rewrites: &mut std::collections::HashMap<String, String>,
    comp_offsets: &mut Vec<(String, f64)>,
    font_text: &mut String,
) -> Result<()> {
    let mut hosts: Vec<NestedHost> = Vec::new();
    collect_hosts(root, &mut hosts);
    let mut taken: std::collections::HashSet<String> = std::collections::HashSet::new();
    collect_ids(root, &mut taken);
    for (host_id, src, start, host_duration, scope) in hosts {
        let text = resolve_external(base_dir, &src)?;
        font_text.push_str(&text);
        font_text.push('\n');
        let sub = opencat_core::parse::html::parse_html_prefixed_excluded(
            &text,
            30,
            &format!("{host_id}-"),
            &taken,
        )
        .with_context(|| format!("html: failed to parse nested composition `{src}`"))?;
        let mut sub_root = sub.root.clone().ok_or_else(|| {
            anyhow::anyhow!("html: nested composition `{src}` has no composition root")
        })?;
        let sub_offset = offset + start;
        let sub_comp_id = composition_id(&sub_root);
        if let Some(id) = &sub_comp_id {
            comp_offsets.push((id.clone(), sub_offset));
        }
        let sub_dir = match src.rfind('/') {
            Some(i) => &src[..i],
            None => "",
        };
        rewrite_asset_paths(&mut sub_root, sub_dir);
        shift_clip_starts(&mut sub_root, sub_offset);
        if let Some(host_duration) = host_duration
            && let DomElement::Div {
                data_duration: Some(dur),
                ..
            } = &mut sub_root
            && *dur < host_duration
        {
            *dur = host_duration;
        }
        splice_nested_hosts(
            &mut sub_root,
            css,
            scripts,
            base_dir,
            sub_offset,
            src_rewrites,
            comp_offsets,
            font_text,
        )?;
        for link in &sub.links {
            if link.rel.eq_ignore_ascii_case("stylesheet") {
                let href = rewrite_rel_path(&link.href, sub_dir);
                css.push('\n');
                css.push_str(&scope_composition_css(
                    &resolve_external(base_dir, &href)?,
                    &scope,
                ));
            }
        }
        css.push('\n');
        css.push_str(&scope_composition_css(
            &rewrite_css_asset_urls(&sub.css_text, sub_dir),
            &scope,
        ));
        for script in &sub.scripts {
            let mut script = script.clone();
            script.start += sub_offset;
            if !sub.id_renames.is_empty() {
                if let Some(code) = script.inline.as_mut() {
                    rewrite_id_selectors(code, &sub.id_renames);
                }
                if let (Some(src), false) = (&script.src, script.module) {
                    let norm = rewrite_rel_path(src, sub_dir);
                    if let Ok(code) = resolve_external(base_dir, &norm) {
                        let mut rewritten = code;
                        rewrite_id_selectors(&mut rewritten, &sub.id_renames);
                        src_rewrites.insert(norm.clone(), rewritten);
                        script.src = Some(norm);
                    }
                }
            }
            if let (Some(id), Some(code), false) =
                (&sub_comp_id, script.inline.as_mut(), script.module)
            {
                *code = wrap_scoped_composition_script(code, id);
            }
            scripts.push(script);
        }
        collect_ids(&sub_root, &mut taken);
        if let Some(host) = find_element_mut(root, &host_id)
            && let Some(children) = host.children_mut()
        {
            children.clear();
            children.push(sub_root);
        }
    }
    Ok(())
}

const SCOPED_COMPOSITION_PRELUDE: &str = r#"var __hfRoot = null;
var __hfFindRoot = function () {
    if (!__hfRoot) __hfRoot = __hfBaseDocument.querySelector(__hfRootSelector);
    return __hfRoot;
};
var __hfContains = function (node) {
    var root = __hfFindRoot();
    return !root || node === root || root.contains(node);
};
var __hfQueryAll = function (selector) {
    var root = __hfFindRoot();
    if (!root || typeof selector !== 'string') return __hfBaseDocument.querySelectorAll(selector);
    return Array.prototype.filter.call(__hfBaseDocument.querySelectorAll(selector), __hfContains);
};
var __hfQueryOne = function (selector) { return __hfQueryAll(selector)[0] || null; };
var __hfGetElementById = function (id) {
    var found = __hfBaseDocument.getElementById(id);
    if (found && __hfContains(found)) return found;
    var root = __hfFindRoot();
    if (!root) return found || null;
    if (root.id === String(id)) return root;
    return root.querySelector('[id="' + String(id).replace(/"/g, '\\"') + '"]') || null;
};
var __hfDocument = new Proxy(__hfBaseDocument, {
    get: function (target, prop) {
        if (prop === 'querySelector') return __hfQueryOne;
        if (prop === 'querySelectorAll') return __hfQueryAll;
        if (prop === 'getElementById') return __hfGetElementById;
        var value = Reflect.get(target, prop, target);
        return typeof value === 'function' ? value.bind(target) : value;
    },
});
var __hfResolveTarget = function (target) {
    if (typeof target === 'string') return __hfQueryAll(target);
    if (!Array.isArray(target)) return target;
    return target.reduce(function (acc, item) {
        if (typeof item === 'string') return acc.concat(Array.prototype.slice.call(__hfQueryAll(item)));
        acc.push(item);
        return acc;
    }, []);
};
var __hfScopedMethod = function (owner, original) {
    return function (target) {
        var args = Array.prototype.slice.call(arguments);
        args[0] = __hfResolveTarget(target);
        return original.apply(owner, args);
    };
};
var __hfScopeTimeline = function (tl) {
    if (tl) ['to', 'from', 'fromTo', 'set'].forEach(function (method) {
        if (typeof tl[method] === 'function') tl[method] = __hfScopedMethod(tl, tl[method]);
    });
    return tl;
};
var __hfGsap = !__hfBaseGsap ? __hfBaseGsap : new Proxy(__hfBaseGsap, {
    get: function (target, prop) {
        if (prop === 'timeline') {
            return function () { return __hfScopeTimeline(target.timeline.apply(target, arguments)); };
        }
        if (prop === 'to' || prop === 'from' || prop === 'fromTo' || prop === 'set') {
            return __hfScopedMethod(target, target[prop]);
        }
        if (prop === 'utils' && target.utils) {
            return new Proxy(target.utils, {
                get: function (utils, name) {
                    if (name === 'toArray') {
                        return function (first) {
                            var args = Array.prototype.slice.call(arguments);
                            args[0] = __hfResolveTarget(first);
                            return utils.toArray.apply(utils, args);
                        };
                    }
                    if (name === 'selector') {
                        return function (base) {
                            var root = (typeof base === 'string' ? __hfQueryOne(base) : base) || __hfFindRoot();
                            return function (selector) {
                                if (!root || typeof selector !== 'string') return [];
                                return Array.prototype.filter.call(__hfBaseDocument.querySelectorAll(selector), function (node) {
                                    return node === root || root.contains(node);
                                });
                            };
                        };
                    }
                    var value = Reflect.get(utils, name, utils);
                    return typeof value === 'function' ? value.bind(utils) : value;
                },
            });
        }
        var value = Reflect.get(target, prop, target);
        return typeof value === 'function' ? value.bind(target) : value;
    },
});
(function (document, gsap) {
"#;

fn wrap_scoped_composition_script(source: &str, comp_id: &str) -> String {
    let selector = format!(
        "[{}=\"{}\"]",
        hyperframes::attr::COMPOSITION_ID,
        comp_id.replace('\\', "\\\\").replace('"', "\\\"")
    );
    let mut out = String::with_capacity(source.len() + SCOPED_COMPOSITION_PRELUDE.len() + 256);
    out.push_str("(function () {\nvar __hfRootSelector = ");
    out.push_str(&serde_json::to_string(&selector).unwrap_or_default());
    out.push_str(";\nvar __hfBaseDocument = document;\n");
    out.push_str("var __hfBaseGsap = typeof gsap === 'undefined' ? window.gsap : gsap;\n");
    out.push_str(SCOPED_COMPOSITION_PRELUDE);
    out.push_str(source);
    out.push_str("\n}).call(window, __hfDocument, __hfGsap);\n})();\n");
    out
}

fn rewrite_rel_path(path: &str, sub_dir: &str) -> String {
    if path.starts_with("./") || path.starts_with("../") {
        let joined = if sub_dir.is_empty() {
            path.to_string()
        } else {
            format!("{sub_dir}/{path}")
        };
        module_key(&joined)
    } else {
        path.to_string()
    }
}

fn rewrite_css_asset_urls(css: &str, sub_dir: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(at) = rest.find("url(") {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 4..];
        let Some(close) = tail.find(')') else {
            out.push_str("url(");
            rest = tail;
            break;
        };
        let inner = tail[..close].trim();
        let unquoted = inner.trim_matches(|c| c == '\'' || c == '"');
        out.push_str("url(");
        if unquoted.starts_with("./") || unquoted.starts_with("../") {
            out.push_str(&rewrite_rel_path(unquoted, sub_dir));
        } else {
            out.push_str(inner);
        }
        out.push(')');
        rest = &tail[close + 1..];
    }
    out.push_str(rest);
    out
}

fn rewrite_id_selectors(code: &mut String, renames: &std::collections::HashMap<String, String>) {
    for (old, new) in renames {
        let needle = format!("#{old}");
        let mut out = String::with_capacity(code.len());
        let mut rest = code.as_str();
        while let Some(at) = rest.find(&needle) {
            out.push_str(&rest[..at]);
            let after = &rest[at + needle.len()..];
            let boundary = after
                .chars()
                .next()
                .is_none_or(|c| !matches!(c, 'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_'));
            if boundary {
                out.push('#');
                out.push_str(new);
            } else {
                out.push_str(&needle);
            }
            rest = after;
        }
        out.push_str(rest);
        *code = out;
    }
}

fn rewrite_asset_paths(el: &mut DomElement, sub_dir: &str) {
    let rewrite = |p: &mut Option<String>| {
        if let Some(path) = p {
            *path = rewrite_rel_path(path, sub_dir);
        }
    };
    match el {
        DomElement::Video { path, .. } => rewrite(path),
        DomElement::Image { path, .. } => rewrite(path),
        DomElement::Lottie { path, .. } => rewrite(path),
        DomElement::Audio { path, .. } => rewrite(path),
        _ => {}
    }
    if let Some(Some(style)) = el.inline_style_mut()
        && style.contains("url(")
    {
        *style = rewrite_css_asset_urls(style, sub_dir);
    }
    if let Some(children) = el.children_mut() {
        for child in children {
            rewrite_asset_paths(child, sub_dir);
        }
    }
}

fn shift_clip_starts(el: &mut DomElement, offset: f64) {
    if let DomElement::Div {
        data_start: Some(start),
        ..
    }
    | DomElement::Video {
        data_start: Some(start),
        ..
    } = el
    {
        *start += offset;
    }
    if let Some(children) = el.children_mut() {
        for child in children {
            shift_clip_starts(child, offset);
        }
    }
}

fn collect_ids(el: &DomElement, out: &mut std::collections::HashSet<String>) {
    let id = el.id();
    if !id.is_empty() {
        out.insert(id.to_string());
    }
    for child in el.children() {
        collect_ids(child, out);
    }
}

fn composition_id(el: &DomElement) -> Option<String> {
    el.html_attrs()
        .iter()
        .find(|(name, value)| name == hyperframes::attr::COMPOSITION_ID && !value.is_empty())
        .map(|(_, value)| value.clone())
}

type NestedHost = (String, String, f64, Option<f64>, String);

fn collect_hosts(el: &DomElement, out: &mut Vec<NestedHost>) {
    let attrs = el.html_attrs();
    let get = |key: &str| {
        attrs
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    };
    if let Some(src) = get(hyperframes::attr::COMPOSITION_SRC).filter(|src| !src.is_empty()) {
        let start = get(hyperframes::attr::START)
            .and_then(|value| value.trim().parse::<f64>().ok())
            .unwrap_or(0.0);
        let duration =
            get(hyperframes::attr::DURATION).and_then(|value| value.trim().parse::<f64>().ok());
        let scope = match get(hyperframes::attr::COMPOSITION_ID).filter(|id| !id.is_empty()) {
            Some(id) => format!(
                "[{}=\"{}\"]",
                hyperframes::attr::COMPOSITION_ID,
                id.replace('\\', "\\\\").replace('"', "\\\"")
            ),
            None => format!("#{}", el.id()),
        };
        out.push((el.id().to_string(), src.to_string(), start, duration, scope));
    }
    for child in el.children() {
        collect_hosts(child, out);
    }
}

fn find_element_mut<'a>(el: &'a mut DomElement, id: &str) -> Option<&'a mut DomElement> {
    if el.id() == id {
        return Some(el);
    }
    let children = el.children_mut()?;
    for child in children.iter_mut() {
        if let Some(hit) = find_element_mut(child, id) {
            return Some(hit);
        }
    }
    None
}

fn eval_json_string(ctx: &EngineJsContext, code: &str) -> Result<Value> {
    let wrapped = format!("JSON.stringify({code})");
    let raw = ctx.eval_json(&wrapped)?;
    let text = raw
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("html: expected a JSON string from `{code}`"))?;
    Ok(serde_json::from_str(text)?)
}

fn build_html_driver(
    scripts: &[HtmlScript],
    base_dir: &Path,
    seed: &Value,
    import_map: Option<&str>,
    src_rewrites: &std::collections::HashMap<String, String>,
    comp_offsets: &[(String, f64)],
) -> Result<String> {
    let mut body = String::new();
    let mut ext_idx = 0usize;
    let mut seen_src: Vec<&str> = Vec::new();
    let base_url_dir = format!(
        "file:///{}/",
        base_dir
            .to_string_lossy()
            .replace('\\', "/")
            .trim_start_matches('/')
    );
    let module_entries: Vec<(usize, &HtmlScript)> = scripts
        .iter()
        .enumerate()
        .filter(|(_, s)| s.module)
        .collect();
    let (module_sources, module_requires) =
        load_html_modules(&module_entries, base_dir, import_map)?;
    for (index, script) in scripts.iter().enumerate() {
        if script.module {
            let slot = module_entries
                .iter()
                .position(|(i, _)| *i == index)
                .and_then(|p| module_requires.get(p));
            if let Some(call) = slot {
                body.push_str(call);
                body.push('\n');
            }
            body.push_str("globalThis.__ocHtmlAfterScripts();\n");
            continue;
        }
        match (&script.src, &script.inline) {
            (Some(src), _) => {
                if seen_src.contains(&src.as_str()) {
                    continue;
                }
                seen_src.push(src);
                let code = match src_rewrites.get(src) {
                    Some(rewritten) => rewritten.clone(),
                    None => resolve_external(base_dir, src)?,
                };
                let script_url = format!(
                    "{}{}",
                    base_url_dir,
                    src.replace('\\', "/").trim_start_matches("./")
                );
                body.push_str(&format!(
                    "if (!globalThis.__ocExt{}) {{ globalThis.__ocExt{} = true; \
globalThis.__ocExtPhase = true;\nglobalThis.__ocHtmlSetCurrentScript({{ src: {}, tagName: 'SCRIPT', \
closest: function (sel) {{ return (globalThis.__ocDocument || document).querySelector(sel); }} }});\n\
(function (window, document, globalThis) {{\n{}\n}})(globalThis.__ocWindow || window, \
globalThis.__ocDocument || document, globalThis);\n\
globalThis.__ocExtPhase = false; }}\n",
                    ext_idx,
                    ext_idx,
                    serde_json::to_string(&script_url)?,
                    code
                ));
                body.push_str("globalThis.__ocHtmlAfterScripts();\n");
                ext_idx += 1;
            }
            (None, Some(code)) => {
                body.push_str(
                    "globalThis.__ocHtmlSetCurrentScript({ src: '', tagName: 'SCRIPT', \
closest: function (sel) { return document.querySelector(sel); } });\n",
                );
                body.push_str("(function(document){\n");
                body.push_str(&crate::script::omp::transform(code));
                body.push_str("\n})(globalThis.__ocDocument);\n");
                body.push_str("\nglobalThis.__ocHtmlAfterScripts();\n");
            }
            (None, None) => {}
        }
    }
    let trace_js = std::env::var_os("OC_TRACE_JS").is_some();
    let mut driver = String::new();
    driver.push_str(&format!("globalThis.__ocTraceJs = {trace_js};\n"));
    driver.push_str("var __ocHtmlInit = !globalThis.__ocHtmlPageInited;\n");
    driver.push_str("if (__ocHtmlInit) {\n");
    driver.push_str("\n;(function () {\n");
    let base_pathname = format!(
        "/{}",
        base_dir
            .to_string_lossy()
            .replace('\\', "/")
            .trim_start_matches('/')
    );
    driver.push_str(&format!(
        "    if (globalThis.__ocHtmlSetLocationFace) {{ globalThis.__ocHtmlSetLocationFace({href}, {path}); }}\n",
        href = serde_json::to_string(&format!("{}index.html", base_url_dir))?,
        path = serde_json::to_string(&base_pathname)?,
    ));
    driver.push_str("    globalThis.__ocHtmlResetFrame(");
    driver.push_str(&serde_json::to_string(seed)?);
    driver.push_str(");\n");
    if !module_sources.is_empty() {
        driver.push_str("    globalThis.__ocModuleSources = ");
        driver.push_str(&serde_json::to_string(&module_sources)?);
        driver.push_str(";\n");
    }
    let offsets: serde_json::Map<String, Value> = comp_offsets
        .iter()
        .map(|(id, offset)| (id.clone(), json!(offset)))
        .collect();
    driver.push_str("    globalThis.__ocCompOffsets = ");
    driver.push_str(&serde_json::to_string(&offsets)?);
    driver.push_str(";\n");
    driver.push_str(&body);
    driver.push_str("})();\n");
    driver.push_str("globalThis.__ocHtmlPageInited = true;\n");
    driver.push_str("globalThis.__ocHtmlExtractDone = true;\n");
    driver.push_str("}\n");
    driver.push_str("if (!__ocHtmlInit) globalThis.__ocHtmlBeginFrame();\n");
    driver.push_str("if (globalThis.__ocTraceJs) globalThis.__ocDfT0 = __ocWallMs();\n");
    if trace_js {
        driver.push_str("if (globalThis.__ocTraceJs && !globalThis.__ocProbeInstalled) { globalThis.__ocProbeInstalled = true; var __ocRawWrite = globalThis.__write_style_value; globalThis.__ocNWrite = 0; globalThis.__ocTrN = 0; globalThis.__write_style_value = function (id, k, v) { globalThis.__ocNWrite++; try { if (String(id) === 'thread' && globalThis.__ocTrN < 25) { globalThis.__ocTrN++; if (typeof __ocStderr === 'function') __ocStderr('[wtr-thread] #' + globalThis.__ocTrN + ' ' + k + '=' + String(v).slice(0, 90)); } } catch (e) {} return __ocRawWrite(id, k, v); }; }\n");
        driver.push_str("if (globalThis.__ocTraceJs && typeof globalThis.__ocNWrite === 'undefined') { globalThis.__ocNWrite = 0; globalThis.__ocNSeek = 0; }\n");
        driver.push_str("if (globalThis.__ocTraceJs && !globalThis.__ocRafProbe) { globalThis.__ocRafProbe = true; var __ocRawFlush = globalThis.__ocFlushRaf; globalThis.__ocFlushRaf = function () { var batch = globalThis.__ocRafQueue; globalThis.__ocRafQueue = []; var total = 0, parts = []; for (var i = 0; i < batch.length; i++) { var nm = String(batch[i].name || ('cb' + i)).slice(0, 20); var t0 = __ocWallMs(); try { batch[i](globalThis.__ocClockMs()); } catch (e) { if (typeof __ocStderr === 'function') __ocStderr('raf callback threw: ' + (e && e.stack || e)); } var dt = __ocWallMs() - t0; total += dt; var hit = false; for (var j = 0; j < parts.length; j++) if (parts[j][0] === nm) { parts[j][1] += dt; parts[j][2]++; hit = true; break; } if (!hit) parts.push([nm, dt, 1]); } var s = (globalThis.__ocRafStats = globalThis.__ocRafStats || []); s.push(total); if (s.length >= 30) { var sum = 0; for (var k = 0; k < s.length; k++) sum += s[k]; if (typeof __ocStderr === 'function') __ocStderr('[raf] 30f avg=' + (sum / s.length).toFixed(1) + 'ms last: ' + parts.map(function (p) { return p[0] + '=' + p[1].toFixed(1) + 'ms x' + p[2]; }).join(' ')); s.length = 0; } }; }\n");
        driver.push_str("if (globalThis.__ocTraceJs && !globalThis.__ocBeginProbe) { globalThis.__ocBeginProbe = true; var __ocRawBegin = globalThis.__ocHtmlBeginFrame; globalThis.__ocHtmlBeginFrame = function () { var t0 = __ocWallMs(); var r = __ocRawBegin.apply(this, arguments); var dt = __ocWallMs() - t0; globalThis.__ocBeginN = (globalThis.__ocBeginN || 0) + 1; if (globalThis.__ocBeginN % 30 === 1 || dt > 20) { if (typeof __ocStderr === 'function') __ocStderr('[beginFrame] call#' + globalThis.__ocBeginN + ' dt=' + dt.toFixed(1) + 'ms'); } return r; }; }\n");
        driver.push_str("if (globalThis.__ocTraceJs && globalThis.gsap && !globalThis.__ocWakeProbe) { globalThis.__ocWakeProbe = true; var __ocRawWake = globalThis.gsap.ticker.wake; globalThis.gsap.ticker.wake = function () { var t0 = __ocWallMs(); var r = __ocRawWake.apply(this, arguments); var dt = __ocWallMs() - t0; globalThis.__ocWakeN = (globalThis.__ocWakeN || 0) + 1; if (globalThis.__ocWakeN % 30 === 1 || dt > 20) { if (typeof __ocStderr === 'function') __ocStderr('[wake] call#' + globalThis.__ocWakeN + ' dt=' + dt.toFixed(1) + 'ms'); } return r; }; }\n");
    }
    driver.push_str(&format!(
        "globalThis.__ocOmpVerify = {};\n",
        std::env::var_os("OC_OMP_VERIFY").is_some()
    ));
    driver.push_str("if (globalThis.__ocOmpVerify && !globalThis.__ocOmpSampler) { globalThis.__ocOmpSampler = true; var __ocOmpS = (globalThis.__ocOmpSamples = { sin: [], cos: [], exp: [], hypot: [], fix: [] }); var __ocOmpCap = 1500; ['sin', 'cos', 'exp'].forEach(function (name) { var raw = Math[name]; var buf = __ocOmpS[name]; Math[name] = function (x) { var r = raw(x); if (buf.length < __ocOmpCap) { buf.push(x, r); } return r; }; }); var __ocRawH = Math.hypot; var __ocHbuf = __ocOmpS.hypot; Math.hypot = function (x, y) { var r = __ocRawH(x, y); if (__ocHbuf.length < __ocOmpCap * 3) { __ocHbuf.push(x, y, r); } return r; }; var __ocRawFix = Number.prototype.toFixed; Number.prototype.toFixed = function (d) { var r = __ocRawFix.apply(this, arguments); if (d === 3 && __ocOmpS.fix.length < __ocOmpCap * 2) { __ocOmpS.fix.push(this.valueOf(), r); } return r; }; }\n");
    driver.push_str("if (globalThis.__ocOmpVerify && globalThis.__ocOmpSamples && !globalThis.__ocOmpDumper) { globalThis.__ocOmpDumper = true; var __ocF64 = new Float64Array(1); var __ocU32 = new Uint32Array(__ocF64.buffer); globalThis.__ocOmpBits = function (v) { if (typeof v !== 'number' || !isFinite(v)) return String(v); __ocF64[0] = v; return __ocU32[1].toString(16) + '_' + __ocU32[0].toString(16); }; globalThis.__ocOmpDump = function () { var S = globalThis.__ocOmpSamples; var bits = globalThis.__ocOmpBits; ['sin', 'cos', 'exp'].forEach(function (name) { var buf = S[name]; for (var j = 0; j + 1 < buf.length; j += 2) { if (typeof __ocStderr === 'function') __ocStderr('[omp:' + name + '] ' + buf[j] + ' ' + bits(buf[j]) + ' ' + bits(buf[j + 1])); } S[name] = []; }); var hb = S.hypot; for (var j = 0; j + 2 < hb.length; j += 3) { if (typeof __ocStderr === 'function') __ocStderr('[omp:hypot] ' + hb[j] + ' ' + hb[j + 1] + ' ' + bits(hb[j]) + ' ' + bits(hb[j + 1]) + ' ' + bits(hb[j + 2])); } S.hypot = []; for (var j = 0; j + 1 < S.fix.length; j += 2) { if (typeof __ocStderr === 'function') __ocStderr('[omp:fix] ' + S.fix[j] + ' ' + S.fix[j + 1]); } S.fix = []; }; }\n");
    driver.push_str("if (globalThis.__ocOmpVerify && globalThis.__ocOmpSamples && globalThis.__ocOmpSamples.sin.length >= 1500 && globalThis.__ocOmpDump) { globalThis.__ocOmpDump(); }\n");
    let time_expr = "(globalThis.ctx && globalThis.ctx.current ? globalThis.ctx.current.time : 0)";
    driver.push_str("(function () {\n");
    driver.push_str("    var __ocTime = ");
    driver.push_str(time_expr);
    driver.push_str(";\n");
    driver.push_str("    globalThis.__ocSetClock(__ocTime);\n");
    driver.push_str("    globalThis.__ocSeekT = __ocTime;\n");
    driver.push_str("    (function () {\n");
    driver.push_str("        var __ocP = (typeof window === 'object' && window && window.__player) || null;\n");
    driver.push_str("        if (__ocP && typeof __ocP.renderSeek === 'function') { try { __ocP.renderSeek(__ocTime); } catch (e) { if (typeof __ocStderr === 'function') __ocStderr('[player] renderSeek threw: ' + (e && (e.stack || e))); } }\n");
    driver.push_str("    })();\n");
    driver.push_str("    if (!globalThis.__ocVtimePlayed) globalThis.__ocVtimePlayed = {};\n");
    driver.push_str("    if (globalThis.gsap) { if (!globalThis.__ocVtimeLag) { globalThis.__ocVtimeLag = true; try { globalThis.gsap.ticker.lagSmoothing(0); } catch (error) {} } try { globalThis.gsap.ticker.wake(); } catch (error) {} }\n");
    driver.push_str("    if (!globalThis.__ocSweepRegistries) globalThis.__ocSweepRegistries = function (__ocTick) {\n");
    driver.push_str(
        "        var reg = (typeof window === 'object' && window && window.__timelines) || {};\n",
    );
    driver.push_str("        var played = globalThis.__ocVtimePlayed;\n");
    driver.push_str("        var offs = globalThis.__ocCompOffsets || {};\n");
    driver.push_str("        var __ocNow = function () { return (globalThis.ctx && globalThis.ctx.current ? globalThis.ctx.current.time : 0); };\n");
    driver.push_str("        var __ocPlayAct = function (tl, at, id) {\n");
    driver.push_str("            try { tl.play(); } catch (error) {}\n");
    driver.push_str("            try { var late = Math.max(__ocNow() - at, 0); if (typeof tl.seek === 'function') { if (late > 0.0333333333) { var __ocStep = 1 / 30; var __ocSavedNow = (globalThis.ctx && globalThis.ctx.current) ? globalThis.ctx.current.time : 0; var __ocSavedClock = (typeof __ocClockMs === 'function') ? __ocClockMs() / 1000 : 0; for (var __ocSt = __ocStep; __ocSt < late - 1e-9; __ocSt += __ocStep) { var __ocT = at + __ocSt; if (globalThis.ctx && globalThis.ctx.current) globalThis.ctx.current.time = __ocT; if (typeof __ocSetClock === 'function') __ocSetClock(__ocT); try { globalThis.gsap.ticker.wake(); } catch (e) {} try { globalThis.__ocFlushRaf(); } catch (e) {} } if (globalThis.ctx && globalThis.ctx.current) globalThis.ctx.current.time = __ocSavedNow; if (typeof __ocSetClock === 'function') __ocSetClock(__ocSavedClock); } tl.seek(late, false); } } catch (error) { if (globalThis.__ocTraceJs && typeof __ocStderr === 'function') __ocStderr('[seek-err] ' + id + ' :: ' + (error && (error.stack || error.message || String(error)))); }\n");
    driver.push_str("            if (globalThis.__ocTraceJs && typeof __ocStderr === 'function') { var __ocLate = __ocNow() - at; __ocStderr('[act-play] ' + id + ' now=' + __ocNow().toFixed(3) + ' late=' + __ocLate.toFixed(3) + ' tltime=' + (typeof tl.time === 'function' ? tl.time().toFixed(3) : '?')); }\n");
    driver.push_str("        };\n");
    driver.push_str("        for (var id in reg) {\n");
    driver.push_str("            if (played[id]) continue;\n");
    driver.push_str("            var tl = reg[id];\n");
    driver.push_str("            if (!tl || typeof tl.play !== 'function') continue;\n");
    driver.push_str("            var at = Number(offs[id]) || 0;\n");
    driver.push_str("            if (at > 0 && __ocNow() < at - 1e-6) continue;\n");
    driver.push_str("            played[id] = true;\n");
    driver.push_str("            if (globalThis.__ocTraceJs && typeof __ocStderr === 'function') __ocStderr('[act] ' + id + ' at=' + at + ' now=' + __ocNow().toFixed(3));\n");
    driver.push_str("            __ocPlayAct(tl, at, id);\n");
    driver.push_str("        }\n");
    driver.push_str("        if (globalThis.__ocTraceJs && __ocTick && typeof __ocStderr === 'function') { var __regKeys = []; for (var rk in reg) __regKeys.push(rk); var __rootTl = reg['root']; __ocStderr('[tick] f=' + (globalThis.__ocNFrame || 0) + ' now=' + __ocNow().toFixed(3) + ' reg=[' + __regKeys.join(',') + '] rootTime=' + (__rootTl && typeof __rootTl.time === 'function' ? __rootTl.time().toFixed(3) : '?')); }\n");
    driver.push_str("    };\n");
    driver.push_str("    globalThis.__ocSweepRegistries(1);\n");
    driver.push_str("    if (globalThis.__ocTraceJs) { globalThis.__ocNFrame = (globalThis.__ocNFrame || 0) + 1; if (globalThis.__ocNFrame % 5 === 0) { (globalThis.__ocLogs = globalThis.__ocLogs || []).push('[jstrace] write5f=' + globalThis.__ocNWrite + ' t=' + Math.round(__ocTime * 1000)); globalThis.__ocNWrite = 0; } }\n");
    driver.push_str("    if (globalThis.__ocTraceJs && globalThis.__ocDfT0) { var __dfdt = __ocWallMs() - globalThis.__ocDfT0; globalThis.__ocDfN = (globalThis.__ocDfN || 0) + 1; globalThis.__ocDfSum = (globalThis.__ocDfSum || 0) + __dfdt; if (globalThis.__ocDfN % 30 === 0) { if (typeof __ocStderr === 'function') __ocStderr('[driver] 30f avg=' + (globalThis.__ocDfSum / globalThis.__ocDfN).toFixed(1) + 'ms'); globalThis.__ocDfN = 0; globalThis.__ocDfSum = 0; } }\n");
    driver.push_str("})();");
    Ok(driver)
}

fn load_html_modules(
    entries: &[(usize, &HtmlScript)],
    base_dir: &Path,
    import_map: Option<&str>,
) -> Result<(serde_json::Map<String, Value>, Vec<String>)> {
    let mut mapped: HashMap<String, String> = HashMap::new();
    if let Some(json) = import_map
        && let Ok(v) = serde_json::from_str::<Value>(json)
        && let Some(imports) = v.get("imports").and_then(|i| i.as_object())
    {
        for (k, val) in imports {
            if let Some(t) = val.as_str() {
                mapped.insert(k.clone(), t.to_string());
            }
        }
    }
    let mut require_stmts: Vec<String> = Vec::new();
    let mut queue: std::collections::VecDeque<(String, String)> = std::collections::VecDeque::new();
    for (slot, (_, script)) in entries.iter().enumerate() {
        let (key, source) = match &script.src {
            Some(src) => (module_key(src), resolve_external(base_dir, src)?),
            None => (
                format!("__inline_module_{slot}.mjs"),
                script.inline.clone().unwrap_or_default(),
            ),
        };
        require_stmts.push(format!(
            "globalThis.__ocRequire({});",
            serde_json::to_string(&key)?
        ));
        queue.push_back((key, source));
    }
    let mut raw: HashMap<String, String> = HashMap::new();
    let mut deps: HashMap<String, Vec<(String, Option<String>)>> = HashMap::new();
    let mut async_set: std::collections::HashSet<String> = std::collections::HashSet::new();
    while let Some((key, source)) = queue.pop_front() {
        if raw.contains_key(&key) {
            continue;
        }
        let transformed = opencat_core::parse::module_transform::transform(&source)?;
        let mut edges = Vec::new();
        for spec in &transformed.requires {
            let target = resolve_module_spec(spec, &key, &mapped);
            let next_key = target.as_ref().map(|t| module_key(t));
            if let Some(t) = target {
                let next_key = module_key(&t);
                let text = resolve_external(base_dir, &t)
                    .with_context(|| format!("html: module `{spec}` (from `{key}`)"))?;
                queue.push_back((next_key, text));
            }
            edges.push((spec.clone(), next_key));
        }
        if transformed.has_tla {
            async_set.insert(key.clone());
        }
        raw.insert(key.clone(), transformed.code);
        deps.insert(key, edges);
    }
    loop {
        let mut changed = false;
        for (key, edges) in &deps {
            if async_set.contains(key) {
                continue;
            }
            if edges
                .iter()
                .any(|(_, t)| t.as_ref().is_some_and(|k| async_set.contains(k)))
            {
                async_set.insert(key.clone());
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut sources: serde_json::Map<String, Value> = serde_json::Map::new();
    for (key, code) in &raw {
        let meta_url = serde_json::to_string(key)?;
        let mut code = code.replace("import.meta", &format!("({{ url: {meta_url} }})"));
        for (spec, target) in &deps[key] {
            let req_key = target.clone().unwrap_or_else(|| spec.clone());
            let from = format!("__ocRequire(\"{spec}\")");
            let to = if async_set.contains(&req_key) {
                format!("(await __ocRequireAsync(\"{req_key}\"))")
            } else {
                format!("__ocRequire(\"{req_key}\")")
            };
            code = code.replace(&from, &to);
        }
        if async_set.contains(key) {
            let key_json = serde_json::to_string(key)?;
            code = format!(
                "(globalThis.__ocModuleDone = globalThis.__ocModuleDone || {{}})[{key_json}] = (async () => {{\n{code}\n}})().catch(function (e) {{ if (typeof __ocStderr === 'function') __ocStderr('oc-tla: ' + (e && e.message)); }});"
            );
        }
        sources.insert(key.clone(), Value::String(code));
    }
    Ok((sources, require_stmts))
}

fn resolve_module_spec(
    spec: &str,
    from_key: &str,
    mapped: &HashMap<String, String>,
) -> Option<String> {
    let spec = spec.trim();
    if !spec.starts_with('.') {
        if let Some(t) = mapped.get(spec) {
            return Some(t.clone());
        }
        let mut best: Option<(usize, String)> = None;
        for (k, v) in mapped {
            if !k.ends_with('/') {
                continue;
            }
            let Some(rest) = spec.strip_prefix(k.as_str()) else {
                continue;
            };
            if best.as_ref().is_none_or(|(len, _)| k.len() > *len) {
                best = Some((k.len(), format!("{v}{rest}")));
            }
        }
        return best.map(|(_, t)| t);
    }
    let dir = match from_key.rfind('/') {
        Some(p) => &from_key[..p],
        None => "",
    };
    Some(if dir.is_empty() {
        spec.to_string()
    } else {
        format!("{dir}/{spec}")
    })
}

fn module_key(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    let posix = path.replace('\\', "/");
    for seg in posix.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}
