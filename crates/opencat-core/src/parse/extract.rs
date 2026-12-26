
use anyhow::Result;
use serde_json::Value;
use std::path::{Path, PathBuf};

use crate::fonts::{FontFaceDecl, FontManifest, FontRole, FontSource};
use crate::parse::ParsedComposition;
use crate::parse::document::DeclaredScript;
use crate::parse::dom::{DomAudio, DomDocument, DomElement, composition_from_dom};

fn meta_f64(meta: &Value, key: &str, default: f64) -> f64 {
    meta.get(key).and_then(Value::as_f64).unwrap_or(default)
}

pub fn from_extract(
    extract: &Value,
    driver: &str,
    base_dir: Option<&Path>,
) -> Result<ParsedComposition> {
    let meta = extract.get("meta").cloned().unwrap_or(Value::Null);
    let font_manifest = font_manifest_from_extract(extract, &meta)?;
    let mut css_engine = match extract.get("css").and_then(Value::as_str) {
        Some(css_text) => Some(crate::css::CssEngine::from_css_text(
            css_text,
            crate::css::EvalContext {
                viewport: (
                    meta_f64(&meta, "width", 1920.0) as f32,
                    meta_f64(&meta, "height", 1080.0) as f32,
                ),
                query_container: None,
                rem_base: 16.0,
                em_base: 16.0,
                svg_filters: None,
            },
        )?),
        None => None,
    };

    let tree = extract
        .get("tree")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("html extract: missing `tree` array"))?;
    let mut doc = DomDocument {
        width: meta_f64(&meta, "width", 1920.0) as i32,
        height: meta_f64(&meta, "height", 1080.0) as i32,
        fps: meta_f64(&meta, "fps", 30.0) as i32,
        duration: meta_f64(&meta, "duration", 3.0),
        html_frontend: extract
            .get("html")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        ..DomDocument::default()
    };
    if let Some(css_text) = extract.get("css").and_then(Value::as_str) {
        doc.pseudo_rules = crate::parse::html::extract_pseudo_rules_lenient(css_text);
    }
    doc.audio = tree_audio_from_extract(extract)?;

    let mut tree = serde_json::from_value::<Vec<DomElement>>(Value::Array(tree.clone()))
        .map_err(|e| anyhow::anyhow!("html extract: bad `tree`: {e}"))?;
    crate::parse::dom::normalize_runtime_breaks(&mut tree);
    match tree.len() {
        0 => {}
        1 => doc.root = Some(tree.into_iter().next().expect("len == 1")),
        _ => anyhow::bail!("multiple root elements found"),
    }
    if !driver.is_empty() {
        doc.global_scripts
            .push(DeclaredScript::Inline(driver.to_string()));
    }
    if let Some(engine) = css_engine.as_mut() {
        let mut defs = std::collections::HashMap::new();
        collect_svg_blur_filters(doc.root.as_ref(), &mut defs);
        if !defs.is_empty() {
            engine.set_svg_filters(defs);
        }
    }

    composition_from_dom(doc, base_dir, Some(&font_manifest), css_engine.as_ref())
}

fn collect_svg_blur_filters(el: Option<&DomElement>, out: &mut std::collections::HashMap<String, (f32, f32)>) {
    let Some(el) = el else { return };
    if let DomElement::Svg {
        inline: Some(markup),
        ..
    } = el
    {
        parse_svg_blur_filters(markup, out);
    }
    match el {
        DomElement::Div { children, .. } | DomElement::Timeline { children, .. } => {
            for child in children {
                collect_svg_blur_filters(Some(child), out);
            }
        }
        _ => {}
    }
}

pub(crate) fn parse_svg_blur_filters(markup: &str, out: &mut std::collections::HashMap<String, (f32, f32)>) {
    let lower = markup.to_ascii_lowercase();
    let mut search = 0;
    while let Some(rel) = lower[search..].find("<fegaussianblur") {
        let start = search + rel;
        let Some(tag_end) = markup[start..].find('>') else {
            break;
        };
        let tag_lower = &lower[start..start + tag_end];
        search = start + tag_end;
        let Some(sd_rel) = tag_lower.find("stddeviation=") else {
            continue;
        };
        let value_start = start + sd_rel + "stddeviation=".len();
        let Some(value) = quoted_attr(&markup[value_start..]) else {
            continue;
        };
        let mut sigmas = value.split_whitespace().filter_map(|t| t.parse::<f32>().ok());
        let Some(sx) = sigmas.next() else { continue };
        let sy = sigmas.next().unwrap_or(sx);
        let Some(id) = filter_id_before(&lower, markup, start) else {
            continue;
        };
        out.entry(id)
            .or_insert_with(|| (sx.max(0.0), sy.max(0.0)));
    }
}

fn filter_id_before(lower: &str, markup: &str, pos: usize) -> Option<String> {
    let open = lower[..pos].rfind("<filter")?;
    let tag_end = markup[open..].find('>')?;
    let tag_lower = &lower[open..open + tag_end];
    let id_rel = tag_lower.find("id=")?;
    let id = quoted_attr(&markup[open + id_rel + "id=".len()..])?;
    if id.is_empty() {
        return None;
    }
    Some(id.to_string())
}

fn quoted_attr(s: &str) -> Option<&str> {
    let quote = s.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let end = s[1..].find(quote)?;
    Some(&s[1..1 + end])
}

fn tree_audio_from_extract(extract: &Value) -> Result<Vec<DomAudio>> {
    let items = extract.get("treeAudio").and_then(Value::as_array);
    let mut out = Vec::new();
    for item in items.into_iter().flatten() {
        let id = item
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let attach = item
            .get("attach")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let path = item.get("path").and_then(Value::as_str).map(str::to_string);
        let url = item.get("url").and_then(Value::as_str).map(str::to_string);
        let duration = item.get("duration").and_then(Value::as_f64);
        let volume = item.get("volume").and_then(Value::as_f64);
        out.push(DomAudio {
            id,
            attach,
            source: crate::parse::dom::parse_audio_source(path, url)?,
            duration,
            volume,
        });
    }
    Ok(out)
}

pub fn font_manifest_from_extract(extract: &Value, meta: &Value) -> Result<FontManifest> {
    let mut manifest = FontManifest::default();
    let fonts = match extract.get("fonts").or_else(|| meta.get("fonts")) {
        Some(fonts) => fonts,
        None => return Ok(manifest),
    };
    manifest.css_faces = fonts.get("css").and_then(Value::as_bool).unwrap_or(false);
    if let Some(default) = fonts.get("default").and_then(Value::as_str) {
        if default.is_empty() {
            anyhow::bail!("html fonts: `default` must be non-empty");
        }
        manifest.default_face_id = Some(default.to_string());
    }
    let faces = fonts
        .get("faces")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("html fonts: `faces` must be an array"))?;
    for face in faces {
        let id = face
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("html fonts: face is missing `id`"))?
            .to_string();
        if manifest.face_by_id(&id).is_some() {
            anyhow::bail!("html fonts: duplicate font id `{id}`");
        }
        let family = face
            .get("family")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let role = match face.get("role").and_then(Value::as_str) {
            None => None,
            Some("sans") => Some(FontRole::Sans),
            Some("mono") => Some(FontRole::Mono),
            Some("emoji") => Some(FontRole::Emoji),
            Some(other) => anyhow::bail!("html fonts: unknown role `{other}`"),
        };
        let source = match (
            face.get("path").and_then(Value::as_str),
            face.get("url").and_then(Value::as_str),
        ) {
            (Some(path), None) => {
                if path.is_empty() {
                    anyhow::bail!("html fonts `{id}`: path must be non-empty");
                }
                FontSource::Path(PathBuf::from(path))
            }
            (None, Some(url)) => FontSource::Url(url.to_string()),
            (Some(_), Some(_)) => anyhow::bail!("html fonts `{id}`: only one of path / url"),
            (None, None) => anyhow::bail!("html fonts `{id}`: needs path or url"),
        };
        manifest.faces.push(FontFaceDecl {
            id,
            family,
            source,
            role,
        });
    }
    if let Some(default) = manifest.default_face_id.as_deref()
        && manifest.face_by_id(default).is_none()
    {
        anyhow::bail!("html fonts: default `{default}` references an unknown face");
    }
    Ok(manifest)
}
