
use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::{Result, anyhow};
use std::collections::HashSet;

use crate::style::NodeStyle;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FontSource {
    Path(PathBuf),
    Url(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontRole {
    Sans,
    Emoji,
    Mono,
}

impl FontRole {
    pub fn generic_family(self) -> Option<crate::style::GenericFamily> {
        match self {
            Self::Sans => Some(crate::style::GenericFamily::SansSerif),
            Self::Mono => Some(crate::style::GenericFamily::Monospace),
            Self::Emoji => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct FontFaceDecl {
    pub id: String,
    pub family: Option<String>,
    pub source: FontSource,
    pub role: Option<FontRole>,
}

#[derive(Debug, Clone, Default)]
pub struct FontManifest {
    pub default_face_id: Option<String>,
    pub faces: Vec<FontFaceDecl>,
    pub css_faces: bool,
}

impl FontManifest {
    pub fn is_empty(&self) -> bool {
        self.faces.is_empty()
    }

    pub fn build_family_index(&self) -> FontFamilyIndex {
        let mut index = FontFamilyIndex::default();
        for face in &self.faces {
            let family = face.family.clone().unwrap_or_else(|| face.id.clone());
            index.id_to_family.insert(face.id.clone(), family);
        }
        index
    }

    pub fn face_by_id(&self, id: &str) -> Option<&FontFaceDecl> {
        self.faces.iter().find(|f| f.id == id)
    }

    pub fn family_for_id<'a>(&'a self, index: &'a FontFamilyIndex, id: &str) -> Option<&'a str> {
        index.id_to_family.get(id).map(String::as_str)
    }

    pub fn default_family<'a>(&'a self, index: &'a FontFamilyIndex) -> Option<&'a str> {
        let id = self.default_face_id.as_deref()?;
        self.family_for_id(index, id)
    }

    pub fn apply_font_refs_to_style(&self, index: &FontFamilyIndex, style: &mut NodeStyle) {
        if style.use_document_default_font {
            if let Some(family) = self.default_family(index) {
                style.font_family = Some(family.to_string());
            }
        }
        if let Some(id) = style.font_face_id.take() {
            if let Some(family) = self.family_for_id(index, &id) {
                style.font_family = Some(family.to_string());
                if style.font_generic.is_none() {
                    style.font_generic = self
                        .face_by_id(&id)
                        .and_then(|face| face.role)
                        .and_then(FontRole::generic_family);
                }
            } else {
                style.font_face_id = Some(id);
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct FontFamilyIndex {
    pub id_to_family: HashMap<String, String>,
}

pub fn covers_basic_latin(bytes: &[u8]) -> bool {
    let Some(font) = swash::FontRef::from_index(bytes, 0) else {
        return false;
    };
    let map = font.charmap();
    ['A', 'a', '0'].iter().all(|c| map.map(*c) != 0)
}

pub fn decode_woff2_if_needed(bytes: Vec<u8>) -> Vec<u8> {
    const WOF2: &[u8; 4] = b"wOF2";
    if bytes.len() < 4 || &bytes[..4] != WOF2 {
        return bytes;
    }
    match woff2::convert_woff2_to_ttf(&mut std::io::Cursor::new(&bytes)) {
        Ok(ttf) => ttf,
        Err(err) => {
            eprintln!("fonts: woff2 decode failed, keeping raw bytes: {err}");
            bytes
        }
    }
}

pub fn load_faces_into_db(
    mut db: fontdb::Database,
    manifest: &FontManifest,
    bytes_by_id: &HashMap<String, Vec<u8>>,
) -> Result<(fontdb::Database, FontFamilyIndex)> {
    let mut index = FontFamilyIndex::default();

    for face in &manifest.faces {
        let bytes = bytes_by_id
            .get(&face.id)
            .ok_or_else(|| anyhow!("font `{}`: bytes not loaded", face.id))?;
        let family = face.family.clone().unwrap_or_else(|| face.id.clone());
        let bytes = decode_woff2_if_needed(bytes.clone());
        if manifest.css_faces {
            load_css_face(&mut db, bytes, &family);
        } else {
            db.load_font_data(bytes);
        }
        index.id_to_family.insert(face.id.clone(), family);
    }

    if manifest.css_faces {
    } else if let Some(default_id) = manifest.default_face_id.as_deref() {
        if let Some(family) = index.id_to_family.get(default_id) {
            db.set_sans_serif_family(family);
        }
    } else if let Some(face) = manifest
        .faces
        .iter()
        .find(|f| f.role == Some(FontRole::Sans))
    {
        if let Some(family) = index.id_to_family.get(&face.id) {
            db.set_sans_serif_family(family);
        }
    } else if let Some((_, family)) = index.id_to_family.iter().next() {
        db.set_sans_serif_family(family);
    }

    Ok((db, index))
}

pub fn load_css_face(db: &mut fontdb::Database, bytes: Vec<u8>, family: &str) {
    let ids = db.load_font_source(fontdb::Source::Binary(std::sync::Arc::new(bytes)));
    for id in ids {
        let Some(info) = db.face(id) else { continue };
        if info.families.iter().any(|(name, _)| name == family) {
            continue;
        }
        let mut info = info.clone();
        info.families.insert(
            0,
            (family.to_string(), fontdb::Language::English_UnitedStates),
        );
        db.remove_face(id);
        db.push_face_info(info);
    }
}

pub fn merge_faces_into_db(
    db: fontdb::Database,
    manifest: &FontManifest,
    bytes_by_id: &HashMap<String, Vec<u8>>,
) -> Result<(fontdb::Database, FontFamilyIndex)> {
    if manifest.is_empty() {
        return Ok((db, FontFamilyIndex::default()));
    }
    load_faces_into_db(db, manifest, bytes_by_id)
}

pub fn merge_document_over_base(
    base: &fontdb::Database,
    manifest: &FontManifest,
    bytes_by_face_id: &HashMap<String, Vec<u8>>,
) -> Result<(fontdb::Database, FontFamilyIndex)> {
    if manifest.is_empty() {
        return Ok((clone_font_db(base), FontFamilyIndex::default()));
    }

    let (mut db, index) = load_faces_into_db(fontdb::Database::new(), manifest, bytes_by_face_id)?;
    let mut families = family_names_in_db(&db);

    for face in base.faces() {
        if face
            .families
            .iter()
            .any(|(family, _)| families.contains(family))
        {
            continue;
        }
        match &face.source {
            fontdb::Source::Binary(data) => {
                db.load_font_data(data.as_ref().as_ref().to_vec());
            }
            fontdb::Source::File(path) => {
                let _ = db.load_font_file(path);
            }
            fontdb::Source::SharedFile(_path, data) => {
                db.load_font_data(data.as_ref().as_ref().to_vec());
            }
        }
        families = family_names_in_db(&db);
    }
    if manifest.css_faces {
        let sans = base.family_name(&fontdb::Family::SansSerif).to_string();
        if !sans.is_empty() {
            db.set_sans_serif_family(sans);
        }
    }

    Ok((db, index))
}

pub fn clone_font_db(db: &fontdb::Database) -> fontdb::Database {
    let mut next = fontdb::Database::new();
    for face in db.faces() {
        match &face.source {
            fontdb::Source::Binary(data) => {
                next.load_font_data(data.as_ref().as_ref().to_vec());
            }
            fontdb::Source::File(path) => {
                let _ = next.load_font_file(path);
            }
            fontdb::Source::SharedFile(_path, data) => {
                next.load_font_data(data.as_ref().as_ref().to_vec());
            }
        }
    }
    let sans = db.family_name(&fontdb::Family::SansSerif).to_string();
    if !sans.is_empty() {
        next.set_sans_serif_family(sans);
    }
    next
}

fn family_names_in_db(db: &fontdb::Database) -> HashSet<String> {
    db.faces()
        .flat_map(|face| face.families.iter().map(|(family, _)| family.clone()))
        .collect()
}

pub fn font_asset_id(source: &FontSource) -> String {
    match source {
        FontSource::Path(p) => format!("font:path:{}", p.to_string_lossy()),
        FontSource::Url(u) => format!("font:url:{u}"),
    }
}
