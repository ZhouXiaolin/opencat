
pub mod animate;
pub mod bindings;
pub mod canvas_op;
pub mod dispatch;
pub mod helpers;
pub mod host;
pub mod js_context;
pub mod layout_probe;
pub mod mutations;
pub mod precomputed_host;
pub mod realm;
pub mod omp;
pub mod recorder;
pub mod runtime;
pub mod tree;

pub use canvas_op::CanvasOp;
pub use host::{ScriptDriverId, ScriptHost, ScriptTargetRegistry, driver_id_from_source};
pub use mutations::*;
pub use precomputed_host::PrecomputedScriptHost;
pub use realm::ScriptRealm;

use crate::ir::asset_id::{AssetId, ResourceKind};
use crate::style::{
    AlignItems, FlexDirection, JustifyContent, ObjectFit, Position, TextAlign,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptExternalRef {
    pub asset_id: AssetId,
    pub locator: String,
}

#[derive(Clone, Debug, Default)]
pub struct ScriptDriver {
    pub source: String,
    pub external: Option<ScriptExternalRef>,
    pub externals: Vec<ScriptExternalRef>,
    pub inline_fragments: Vec<String>,
}

impl ScriptDriver {
    pub fn from_source(source: &str) -> anyhow::Result<Self> {
        Ok(Self {
            source: source.to_string(),
            external: None,
            externals: Vec::new(),
            inline_fragments: Vec::new(),
        })
    }

    pub fn from_external(locator: impl Into<String>) -> Self {
        let locator = locator.into();
        let asset_id = asset_id_for_script_locator(&locator);
        let external = ScriptExternalRef {
            asset_id: asset_id.clone(),
            locator,
        };
        Self {
            source: String::new(),
            external: Some(external.clone()),
            externals: vec![external],
            inline_fragments: Vec::new(),
        }
    }

    pub fn from_pieces(inline_fragments: Vec<String>, external_locators: Vec<String>) -> Self {
        let externals: Vec<ScriptExternalRef> = external_locators
            .into_iter()
            .map(|locator| {
                let asset_id = asset_id_for_script_locator(&locator);
                ScriptExternalRef { asset_id, locator }
            })
            .collect();
        let external = externals.first().cloned();
        let key_material = externals
            .iter()
            .map(|e| e.asset_id.key.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let _ = key_material;
        Self {
            source: String::new(),
            external,
            externals,
            inline_fragments,
        }
    }

    pub fn cache_key(&self) -> u64 {
        self.driver_id().0
    }

    pub fn driver_id(&self) -> ScriptDriverId {
        if !self.externals.is_empty() {
            let key = self
                .externals
                .iter()
                .map(|e| e.asset_id.key.as_str())
                .collect::<Vec<_>>()
                .join("\0");
            driver_id_from_source(&key)
        } else if let Some(ext) = &self.external {
            driver_id_from_source(&ext.asset_id.key)
        } else {
            driver_id_from_source(&self.source)
        }
    }

    pub fn is_external_pending(&self) -> bool {
        !self.externals.is_empty() && self.source.is_empty()
    }

    pub fn resolve_with_host_texts(&mut self, texts: &std::collections::HashMap<String, String>) {
        if self.externals.is_empty() {
            return;
        }
        let mut parts = self.inline_fragments.clone();
        for ext in &self.externals {
            if let Some(t) = texts.get(&ext.asset_id.key) {
                parts.push(t.clone());
            } else {
                self.source.clear();
                return;
            }
        }
        self.source = parts.join("\n");
    }
}

pub fn asset_id_for_script_locator(locator: &str) -> AssetId {
    if locator.starts_with("http://") || locator.starts_with("https://") {
        AssetId::new(ResourceKind::Script, format!("script:url:{locator}"))
    } else {
        AssetId::new(ResourceKind::Script, format!("script:path:{locator}"))
    }
}

#[derive(Debug, Clone)]
pub struct ScriptTextSource {
    pub text: String,
    pub kind: ScriptTextSourceKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptTextSourceKind {
    TextNode,
}

pub fn position_from_name(name: &str) -> Option<Position> {
    match name {
        "relative" => Some(Position::Relative),
        "absolute" => Some(Position::Absolute),
        _ => None,
    }
}

pub fn flex_direction_from_name(name: &str) -> Option<FlexDirection> {
    match name {
        "row" => Some(FlexDirection::Row),
        "col" | "column" => Some(FlexDirection::Col),
        _ => None,
    }
}

pub fn justify_content_from_name(name: &str) -> Option<JustifyContent> {
    match name {
        "start" => Some(JustifyContent::Start),
        "center" => Some(JustifyContent::Center),
        "end" => Some(JustifyContent::End),
        "between" => Some(JustifyContent::Between),
        "around" => Some(JustifyContent::Around),
        "evenly" => Some(JustifyContent::Evenly),
        _ => None,
    }
}

pub fn align_items_from_name(name: &str) -> Option<AlignItems> {
    match name {
        "start" => Some(AlignItems::Start),
        "center" => Some(AlignItems::Center),
        "end" => Some(AlignItems::End),
        "stretch" => Some(AlignItems::Stretch),
        _ => None,
    }
}

pub fn object_fit_from_name(name: &str) -> Option<ObjectFit> {
    match name {
        "contain" => Some(ObjectFit::Contain),
        "cover" => Some(ObjectFit::Cover),
        "fill" => Some(ObjectFit::Fill),
        "none" => Some(ObjectFit::None),
        "scale-down" => Some(ObjectFit::ScaleDown),
        _ => None,
    }
}

pub fn text_align_from_name(name: &str) -> Option<TextAlign> {
    match name {
        "left" => Some(TextAlign::Left),
        "center" => Some(TextAlign::Center),
        "right" => Some(TextAlign::Right),
        _ => None,
    }
}
