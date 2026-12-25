
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct SvgDocument {
    markup: Arc<str>,
    refs: HashMap<String, Arc<[u8]>>,
    trees: Arc<Mutex<HashMap<usize, Option<Arc<usvg::Tree>>>>>,
}

impl SvgDocument {
    pub fn new(markup: impl Into<Arc<str>>, refs: HashMap<String, Arc<[u8]>>) -> Self {
        Self {
            markup: markup.into(),
            refs,
            trees: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn markup(&self) -> &str {
        &self.markup
    }

    pub fn tree(&self) -> Option<Arc<usvg::Tree>> {
        let db_id = Arc::as_ptr(&crate::text::script_font_db()) as usize;
        if let Ok(cache) = self.trees.lock()
            && let Some(tree) = cache.get(&db_id)
        {
            return tree.clone();
        }
        let tree = crate::render::svg::parse_document(&self.markup, &self.refs).map(Arc::new);
        if let Ok(mut cache) = self.trees.lock() {
            cache.insert(db_id, tree.clone());
        }
        tree
    }
}

impl std::fmt::Debug for SvgDocument {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SvgDocument")
            .field("markup_len", &self.markup.len())
            .field("refs", &self.refs.len())
            .finish()
    }
}

pub fn external_refs(markup: &str) -> Vec<String> {
    let refs = Mutex::new(Vec::new());
    let opt = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
            resolve_string: Box::new(|href, _| {
                if !href.starts_with("data:") && !href.starts_with('#') {
                    refs.lock().expect("svg refs").push(href.to_string());
                }
                None
            }),
        },
        ..Default::default()
    };
    let _ = usvg::Tree::from_str(markup, &opt);
    drop(opt);
    let mut refs = refs.into_inner().expect("svg refs");
    let mut seen = std::collections::HashSet::new();
    refs.retain(|href| seen.insert(href.clone()));
    refs
}

fn svg_text(bytes: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(bytes).ok()?;
    text.trim_start().starts_with('<').then_some(text)
}

thread_local! {
    static IMG_SCOPE_DB: std::sync::Arc<fontdb::Database> =
        std::sync::Arc::new(fontdb::Database::new());
}

fn with_img_font_scope<R>(f: impl FnOnce() -> R) -> R {
    let empty = IMG_SCOPE_DB.with(std::sync::Arc::clone);
    crate::text::scope_font_db(&empty, f)
}

pub fn svg_dims(bytes: &[u8]) -> Option<(u32, u32)> {
    with_img_font_scope(|| {
        let text = svg_text(bytes)?;
        let tree = crate::render::svg::load_tree_markup(text)?;
        let (w, h) = crate::render::svg::tree_size(&tree);
        (w > 0.0 && h > 0.0).then(|| (w.round() as u32, h.round() as u32))
    })
}

pub fn parse_img(bytes: &[u8]) -> Option<std::sync::Arc<usvg::Tree>> {
    with_img_font_scope(|| {
        let text = svg_text(bytes)?;
        crate::render::svg::load_tree_markup(text)
    })
}
