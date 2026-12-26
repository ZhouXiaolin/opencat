use std::collections::{BTreeSet, HashSet};

use lightningcss::declaration::DeclarationBlock;
use lightningcss::properties::font::{AbsoluteFontWeight, FontFamily, FontWeight};
use lightningcss::properties::{Property, PropertyId};
use lightningcss::rules::font_face::FontFaceProperty;
use lightningcss::rules::CssRule;
use lightningcss::stylesheet::{ParserOptions, PrinterOptions, StyleSheet};
use lightningcss::traits::{Parse, ToCss};

fn parse_sheet(css: &str) -> Option<StyleSheet<'_>> {
    let options = ParserOptions { error_recovery: true, ..ParserOptions::default() };
    StyleSheet::parse(css, options).ok()
}

fn weight_number(value: &FontWeight) -> Option<u16> {
    match value {
        FontWeight::Absolute(AbsoluteFontWeight::Weight(number)) => {
            Some((((*number as u32).clamp(100, 900) + 50) / 100 * 100) as u16)
        }
        FontWeight::Absolute(AbsoluteFontWeight::Normal) => Some(400),
        FontWeight::Absolute(AbsoluteFontWeight::Bold) => Some(700),
        FontWeight::Bolder | FontWeight::Lighter => None,
    }
}

fn family_name(item: &FontFamily) -> Option<String> {
    let text = item.to_css_string(PrinterOptions::default()).ok()?;
    let cleaned = text.trim().trim_matches(|c| c == '"' || c == '\'').trim();
    (!cleaned.is_empty()).then(|| cleaned.to_string())
}

#[derive(Default)]
struct FontMentions {
    families: Vec<String>,
    seen: HashSet<String>,
    weights: BTreeSet<u16>,
}

impl FontMentions {
    fn push_family(&mut self, name: &str) {
        let key = name.to_ascii_lowercase();
        if !key.is_empty() && self.seen.insert(key) { self.families.push(name.to_string()); }
    }

    fn push_list(&mut self, list: &[FontFamily]) {
        for item in list {
            if let Some(name) = family_name(item) { self.push_family(&name); }
        }
    }

    fn push_weight(&mut self, value: &FontWeight) {
        if let Some(weight) = weight_number(value) { self.weights.insert(weight); }
    }

    fn declarations(&mut self, block: &DeclarationBlock) {
        for property in block.declarations.iter().chain(block.important_declarations.iter()) {
            match property {
                Property::FontFamily(list) => self.push_list(list),
                Property::FontWeight(value) => self.push_weight(value),
                Property::Font(font) => {
                    self.push_list(&font.family);
                    self.push_weight(&font.weight);
                }
                _ => {}
            }
        }
    }

    fn rules(&mut self, rules: &[CssRule]) {
        for rule in rules {
            match rule {
                CssRule::Style(style) => {
                    self.declarations(&style.declarations);
                    self.rules(&style.rules.0);
                }
                CssRule::Media(rule) => self.rules(&rule.rules.0),
                _ => {}
            }
        }
    }

    fn scan(&mut self, lower: &str, text: &str, needle: &str, family: bool) {
        let mut search = 0;
        while let Some(hit) = lower[search..].find(needle) {
            let at = search + hit;
            search = at + needle.len();
            let after = text[search..].trim_start();
            if !after.starts_with([':', '=']) { continue; }
            let rest = after[1..].trim_start();
            let value = if rest.starts_with(['"', '\'']) {
                let quote = rest.as_bytes()[0];
                let end = rest[1..].find(quote as char).unwrap_or(rest.len() - 1);
                rest[1..1 + end].trim()
            } else {
                let stops: &[u8] = if family { b";}{\n\"'" } else { b";}{\n\"'," };
                let mut end = 0;
                while end < rest.len() && !stops.contains(&rest.as_bytes()[end]) { end += 1; }
                rest[..end].trim()
            };
            if value.is_empty() { continue; }
            let id = if family { PropertyId::FontFamily } else { PropertyId::FontWeight };
            if let Ok(property) = Property::parse_string(id, value, ParserOptions::default()) {
                match property {
                    Property::FontFamily(list) => self.push_list(&list),
                    Property::FontWeight(weight) => self.push_weight(&weight),
                    _ => {}
                }
            }
        }
    }

    fn scan_text(&mut self, text: &str) {
        let lower = text.to_ascii_lowercase();
        for needle in ["font-family", "fontfamily", "font-weight", "fontweight", "weight"] {
            self.scan(&lower, text, needle, !needle.ends_with("weight"));
        }
    }
}

pub fn css_font_mentions(text: &str) -> (Vec<String>, BTreeSet<u16>) {
    let mut mentions = FontMentions::default();
    if let Some(sheet) = parse_sheet(text) { mentions.rules(&sheet.rules.0); }
    mentions.scan_text(text);
    (mentions.families, mentions.weights)
}

fn collect_font_face_blocks(rules: &[CssRule], css: &str, out: &mut Vec<(String, String, bool)>) {
    for rule in rules {
        if let CssRule::FontFace(face) = rule {
            let Ok(block) = face.to_css_string(PrinterOptions::default()) else { continue };
            let mut family = String::new();
            for property in &face.properties {
                if let FontFaceProperty::FontFamily(name) = property
                    && let Some(mention) = family_name(name)
                {
                    family = mention;
                    break;
                }
            }
            let mut offset = 0;
            for _ in 0..face.loc.line {
                offset += css[offset..].find('\n').map_or(0, |position| position + 1);
            }
            for _ in 0..face.loc.column.saturating_sub(1) {
                offset += css[offset..].chars().next().map_or(0, char::len_utf8);
            }
            let is_latin = css[..offset.min(css.len())].trim_end().ends_with("/* latin */");
            out.push((family, block, is_latin));
        }
    }
}

pub fn font_face_blocks(css: &str) -> Vec<(String, String, bool)> {
    let Some(sheet) = parse_sheet(css) else { return Vec::new() };
    let mut out = Vec::new();
    collect_font_face_blocks(&sheet.rules.0, css, &mut out);
    out
}

pub fn rewrite_font_face_family(block: &str, family: &str) -> String {
    let quoted: &'static str = Box::leak(format!("{family:?}").into_boxed_str());
    let Ok(value) = FontFamily::parse_string(quoted) else { return block.to_string() };
    let Some(mut sheet) = parse_sheet(block) else { return block.to_string() };
    for rule in &mut sheet.rules.0 {
        if let CssRule::FontFace(face) = rule {
            for property in &mut face.properties {
                if matches!(property, FontFaceProperty::FontFamily(_)) {
                    *property = FontFaceProperty::FontFamily(value.clone());
                }
            }
            if let Ok(text) = face.to_css_string(PrinterOptions::default()) { return text; }
        }
    }
    block.to_string()
}