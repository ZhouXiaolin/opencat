use crate::fonts::FontManifest;
use crate::parse::composition::CompositionAudioSource;
use crate::parse::node::Node;

mod builder;

pub use builder::{build_font_resources, join_scripts, script_driver_from_decls};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeclaredScript {
    Inline(String),
    External { locator: String },
}

#[derive(Clone)]
pub struct HtmlBuildCtx {
    pub css: Option<std::sync::Arc<crate::css::CssEngine>>,
    pub manifest: crate::fonts::FontManifest,
    pub base_dir: Option<std::path::PathBuf>,
    pub html_frontend: bool,
    pub pseudo_rules: std::sync::Arc<Vec<crate::parse::html::PseudoRuleRaw>>,
}

#[derive(Debug, Clone)]
pub struct ParsedComposition {
    pub width: i32,
    pub height: i32,
    pub fps: i32,
    pub duration: f64,
    pub root: Node,
    pub script: Option<String>,
    pub audio_sources: Vec<CompositionAudioSource>,
    pub font_manifest: FontManifest,
    pub html_build: Option<std::sync::Arc<HtmlBuildCtx>>,
}

impl std::fmt::Debug for HtmlBuildCtx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HtmlBuildCtx")
            .field("css", &self.css.is_some())
            .field("manifest", &self.manifest)
            .field("base_dir", &self.base_dir)
            .field("html_frontend", &self.html_frontend)
            .field("pseudo_rules", &self.pseudo_rules.len())
            .finish()
    }
}
