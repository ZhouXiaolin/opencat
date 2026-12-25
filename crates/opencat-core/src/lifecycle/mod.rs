
mod types;

pub use types::{
    CompositionDraft, HostInputs, HostRequirements, PrepareError, PreparedComposition,
    ResourceRequest,
};

pub use crate::ir::asset_id::ResourceKind;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use anyhow::Result;

use crate::ir::asset_id::{
    AssetId, asset_id_for_audio, asset_id_for_image, asset_id_for_lottie, asset_id_for_svg,
    asset_id_for_video,
};
use crate::fonts::{font_asset_id, merge_document_over_base};
use crate::parse::ParsedComposition;
use crate::parse::preflight::collect_resource_requests_from_parsed;
use crate::parse::primitives::LottieSource;
use crate::pipeline::DefaultPipeline;
use crate::probe::catalog::PreparedResourceCatalog;
use crate::script::ScriptDriver;
use crate::script::js_context::JsContext;

impl CompositionDraft {
    pub fn from_parsed(parsed: ParsedComposition) -> Self {
        let raw = collect_resource_requests_from_parsed(&parsed);
        let requirements = HostRequirements::from_raw(&parsed, &raw);
        Self {
            parsed,
            requirements,
        }
    }

    pub fn requirements(&self) -> &HostRequirements {
        &self.requirements
    }

    pub fn parsed(&self) -> &ParsedComposition {
        &self.parsed
    }

    pub fn prepare(self, inputs: HostInputs) -> Result<PreparedComposition, PrepareError> {
        prepare(self, inputs)
    }
}

impl HostRequirements {
    pub fn is_empty(&self) -> bool {
        self.requests.is_empty()
    }

    pub fn requests(&self) -> &[ResourceRequest] {
        &self.requests
    }

    fn from_raw(parsed: &ParsedComposition, raw: &crate::probe::catalog::ResourceRequests) -> Self {
        let mut requests = Vec::new();
        let mut seen = HashSet::new();

        for src in &raw.images {
            let Some(id) = asset_id_for_image(src) else {
                continue;
            };
            if !seen.insert(id.clone()) {
                continue;
            }
            requests.push(ResourceRequest {
                asset_id: id,
                kind: ResourceKind::Image,
            });
        }

        for src in &raw.videos {
            let id = asset_id_for_video(src);
            if !seen.insert(id.clone()) {
                continue;
            }
            requests.push(ResourceRequest {
                asset_id: id,
                kind: ResourceKind::Video,
            });
        }

        for src in &raw.audios {
            let Some(id) = asset_id_for_audio(src) else {
                continue;
            };
            if !seen.insert(id.clone()) {
                continue;
            }
            requests.push(ResourceRequest {
                asset_id: id,
                kind: ResourceKind::Audio,
            });
        }

        for req in &raw.lotties {
            let Some(id) = asset_id_for_lottie(&req.source) else {
                continue;
            };
            if matches!(req.source, LottieSource::Unset) {
                continue;
            }
            if !seen.insert(id.clone()) {
                continue;
            }
            requests.push(ResourceRequest {
                asset_id: id,
                kind: ResourceKind::Lottie,
            });
        }

        for src in &raw.svgs {
            let id = asset_id_for_svg(src);
            if !seen.insert(id.clone()) {
                continue;
            }
            requests.push(ResourceRequest {
                asset_id: id,
                kind: ResourceKind::Svg,
            });
        }

        for face in &parsed.font_manifest.faces {
            let id = AssetId::new(ResourceKind::Font, font_asset_id(&face.source));
            if !seen.insert(id.clone()) {
                continue;
            }
            requests.push(ResourceRequest {
                asset_id: id,
                kind: ResourceKind::Font,
            });
        }

        collect_script_requirements(&parsed.root, &mut requests, &mut seen);

        requests.sort_by(|a, b| {
            a.kind
                .cmp(&b.kind)
                .then_with(|| a.asset_id.key.cmp(&b.asset_id.key))
        });

        Self { requests }
    }
}

impl HostInputs {
    pub fn empty() -> Self {
        Self {
            base_font_faces: Vec::new(),
            font_fallback_dirs: Vec::new(),
            sans_serif_family: String::new(),
            monospace_family: String::new(),
            catalog: PreparedResourceCatalog::default(),
            document_fonts: HashMap::new(),
            script_texts: HashMap::new(),
            supplied: HashSet::new(),
            confirmed_absent: HashMap::new(),
        }
    }

    pub fn with_base_font_faces(mut self, faces: Vec<Vec<u8>>) -> Self {
        self.base_font_faces = faces;
        self
    }

    pub fn with_font_fallback_dirs(mut self, dirs: Vec<std::path::PathBuf>) -> Self {
        self.font_fallback_dirs = dirs;
        self
    }

    pub fn font_fallback_dirs(&self) -> &[std::path::PathBuf] {
        &self.font_fallback_dirs
    }

    pub fn base_font_faces(&self) -> &[Vec<u8>] {
        &self.base_font_faces
    }

    pub fn with_sans_serif_family(mut self, family: impl Into<String>) -> Self {
        self.sans_serif_family = family.into();
        self
    }

    pub fn sans_serif_family(&self) -> &str {
        &self.sans_serif_family
    }

    pub fn with_monospace_family(mut self, family: impl Into<String>) -> Self {
        self.monospace_family = family.into();
        self
    }

    pub fn monospace_family(&self) -> &str {
        &self.monospace_family
    }

    pub fn insert_image(
        &mut self,
        id: AssetId,
        meta: crate::probe::catalog::ImageMeta,
    ) -> Result<(), PrepareError> {
        self.record_supply(&id)?;
        self.catalog.images.insert(id, meta);
        Ok(())
    }

    pub fn insert_video(
        &mut self,
        id: AssetId,
        meta: crate::probe::catalog::VideoInfoMeta,
    ) -> Result<(), PrepareError> {
        self.record_supply(&id)?;
        self.catalog.videos.insert(id, meta);
        Ok(())
    }

    pub fn insert_audio(&mut self, id: AssetId) -> Result<(), PrepareError> {
        self.record_supply(&id)?;
        self.catalog.audios.insert(id);
        Ok(())
    }

    pub fn insert_lottie(
        &mut self,
        id: AssetId,
        meta: crate::lottie::LottieMeta,
    ) -> Result<(), PrepareError> {
        self.record_supply(&id)?;
        self.catalog.lotties.insert(id, meta);
        Ok(())
    }

    pub fn insert_document_font(
        &mut self,
        id: AssetId,
        bytes: impl Into<Vec<u8>>,
    ) -> Result<(), PrepareError> {
        self.record_supply(&id)?;
        self.document_fonts.insert(id, bytes.into());
        Ok(())
    }

    pub fn insert_script_text(
        &mut self,
        id: AssetId,
        text: impl Into<String>,
    ) -> Result<(), PrepareError> {
        self.record_supply(&id)?;
        self.script_texts.insert(id, text.into());
        Ok(())
    }

    pub fn insert_svg(
        &mut self,
        id: AssetId,
        document: crate::svg_asset::SvgDocument,
    ) -> Result<(), PrepareError> {
        self.record_supply(&id)?;
        self.catalog.svgs.insert(id, document);
        Ok(())
    }

    pub fn mark_absent(
        &mut self,
        id: AssetId,
        reason: impl Into<String>,
    ) -> Result<(), PrepareError> {
        self.record_supply(&id)?;
        self.confirmed_absent.insert(id, reason.into());
        Ok(())
    }

    fn record_supply(&mut self, id: &AssetId) -> Result<(), PrepareError> {
        if !self.supplied.insert(id.clone()) {
            return Err(PrepareError::DuplicateInput {
                asset_id: id.clone(),
            });
        }
        Ok(())
    }
}

impl PreparedComposition {
    #[allow(dead_code)]
    pub(crate) fn catalog(&self) -> &PreparedResourceCatalog {
        &self.catalog
    }

    pub fn parsed(&self) -> &ParsedComposition {
        &self.parsed
    }

    pub fn font_db(&self) -> &Arc<fontdb::Database> {
        &self.font_db
    }

    pub fn open_pipeline<S: JsContext>(self, scripts: S) -> Result<DefaultPipeline<S>> {
        DefaultPipeline::open_with_prepared_catalog(
            self.parsed,
            self.catalog,
            scripts,
            self.font_db,
        )
    }
}

pub fn prepare(
    draft: CompositionDraft,
    inputs: HostInputs,
) -> Result<PreparedComposition, PrepareError> {
    let CompositionDraft {
        mut parsed,
        requirements,
    } = draft;

    validate_inputs(&requirements, &inputs)?;

    let font_db = prepare_font_db(&parsed, &inputs)?;

    let mut catalog = inputs.catalog;
    for req in requirements.requests() {
        match req.kind {
            ResourceKind::Audio => {
                catalog.audios.insert(req.asset_id.clone());
            }
            ResourceKind::Image
            | ResourceKind::Video
            | ResourceKind::Lottie
            | ResourceKind::Font
            | ResourceKind::Script
            | ResourceKind::Svg => {}
        }
    }

    let script_texts_by_id: HashMap<String, String> = inputs
        .script_texts
        .iter()
        .map(|(id, text)| (id.key.clone(), text.clone()))
        .collect();
    parsed.root = inject_script_texts(parsed.root, &script_texts_by_id)?;

    Ok(PreparedComposition {
        parsed,
        catalog,
        font_db,
    })
}

fn prepare_font_db(
    parsed: &ParsedComposition,
    inputs: &HostInputs,
) -> Result<Arc<fontdb::Database>, PrepareError> {
    let manifest = &parsed.font_manifest;

    let base = if inputs.base_font_faces.is_empty() {
        crate::text::empty_font_db()
    } else {
        crate::text::font_db_from_bytes(&inputs.base_font_faces, &inputs.sans_serif_family)
    };

    if manifest.is_empty() {
        return Ok(Arc::new(extend_db_with_fallback_dirs(base, inputs)));
    }

    let mut bytes_by_face_id: HashMap<String, Vec<u8>> = HashMap::new();
    for face in &manifest.faces {
        let asset_id = AssetId::new(ResourceKind::Font, font_asset_id(&face.source));
        let Some(bytes) = inputs.document_fonts.get(&asset_id) else {
            return Err(PrepareError::MissingInput {
                asset_id,
                kind: ResourceKind::Font,
            });
        };
        if bytes.is_empty() {
            return Err(PrepareError::InvalidMetadata {
                asset_id,
                kind: ResourceKind::Font,
                reason: "empty font bytes; document font faces must be loadable".into(),
            });
        }
        {
            let mut probe = fontdb::Database::new();
            let before = probe.faces().count();
            probe.load_font_data(bytes.clone());
            if probe.faces().count() <= before {
                return Err(PrepareError::InvalidMetadata {
                    asset_id,
                    kind: ResourceKind::Font,
                    reason: "font bytes could not be loaded by fontdb".into(),
                });
            }
        }
        bytes_by_face_id.insert(face.id.clone(), bytes.clone());
    }

    let (db, _index) =
        merge_document_over_base(&base, manifest, &bytes_by_face_id).map_err(|err| {
            PrepareError::Internal {
                message: format!("font merge failed: {err}"),
            }
        })?;
    Ok(Arc::new(extend_db_with_fallback_dirs(db, inputs)))
}

fn extend_db_with_fallback_dirs(db: fontdb::Database, inputs: &HostInputs) -> fontdb::Database {
    let mut db = db;
    let dirs: Vec<String> = inputs
        .font_fallback_dirs
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let dir_refs: Vec<&str> = dirs.iter().map(|s| s.as_str()).collect();
    crate::text::push_font_dirs_cached(&mut db, &dir_refs);
    let mono = inputs.monospace_family();
    if !mono.is_empty()
        && db
            .faces()
            .any(|f| f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(mono)))
    {
        db.set_monospace_family(mono);
    }
    if db
        .faces()
        .any(|f| f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case("Arial")))
    {
        db.set_sans_serif_family("Arial");
    }
    db
}

fn validate_inputs(
    requirements: &HostRequirements,
    inputs: &HostInputs,
) -> Result<(), PrepareError> {
    let required: HashMap<&AssetId, ResourceKind> = requirements
        .requests()
        .iter()
        .map(|r| (&r.asset_id, r.kind))
        .collect();

    for id in inputs
        .supplied
        .iter()
        .chain(inputs.catalog.images.keys())
        .chain(
            inputs
                .catalog
                .videos
                .keys()
                .chain(inputs.catalog.audios.iter())
                .chain(inputs.catalog.lotties.keys())
                .chain(inputs.catalog.svgs.keys())
                .chain(inputs.document_fonts.keys())
                .chain(inputs.script_texts.keys()),
        )
    {
        if !required.contains_key(id) {
            return Err(PrepareError::UndeclaredInput {
                asset_id: id.clone(),
            });
        }
    }

    for req in requirements.requests() {
        match req.kind {
            ResourceKind::Image => {
                let Some(meta) = inputs.catalog.images.get(&req.asset_id) else {
                    if inputs.catalog.videos.contains_key(&req.asset_id)
                        || inputs.catalog.audios.contains(&req.asset_id)
                        || inputs.catalog.lotties.contains_key(&req.asset_id)
                        || inputs.catalog.svgs.contains_key(&req.asset_id)
                        || inputs.document_fonts.contains_key(&req.asset_id)
                    {
                        return Err(PrepareError::InvalidMetadata {
                            asset_id: req.asset_id.clone(),
                            kind: req.kind,
                            reason: "kind mismatch: image required but metadata is not image"
                                .into(),
                        });
                    }
                    return Err(absent_or_missing(&req.asset_id, req.kind, inputs));
                };
                if meta.width == 0 || meta.height == 0 {
                    return Err(PrepareError::InvalidMetadata {
                        asset_id: req.asset_id.clone(),
                        kind: req.kind,
                        reason: format!(
                            "zero dimensions ({}x{}); layout requires positive size",
                            meta.width, meta.height
                        ),
                    });
                }
            }
            ResourceKind::Video => {
                let Some(meta) = inputs.catalog.videos.get(&req.asset_id) else {
                    if inputs.catalog.images.contains_key(&req.asset_id)
                        || inputs.catalog.audios.contains(&req.asset_id)
                        || inputs.catalog.lotties.contains_key(&req.asset_id)
                        || inputs.catalog.svgs.contains_key(&req.asset_id)
                        || inputs.document_fonts.contains_key(&req.asset_id)
                    {
                        return Err(PrepareError::InvalidMetadata {
                            asset_id: req.asset_id.clone(),
                            kind: req.kind,
                            reason: "kind mismatch: video required but metadata is not video"
                                .into(),
                        });
                    }
                    return Err(absent_or_missing(&req.asset_id, req.kind, inputs));
                };
                if meta.width == 0 || meta.height == 0 {
                    return Err(PrepareError::InvalidMetadata {
                        asset_id: req.asset_id.clone(),
                        kind: req.kind,
                        reason: format!(
                            "zero dimensions ({}x{}); layout requires positive size",
                            meta.width, meta.height
                        ),
                    });
                }
            }
            ResourceKind::Audio => {
                if inputs.confirmed_absent.contains_key(&req.asset_id) {
                    return Err(absent_or_missing(&req.asset_id, req.kind, inputs));
                }
                if !inputs.catalog.audios.contains(&req.asset_id)
                    && !inputs.supplied.contains(&req.asset_id)
                {
                    return Err(absent_or_missing(&req.asset_id, req.kind, inputs));
                }
            }
            ResourceKind::Lottie => {
                let Some(meta) = inputs.catalog.lotties.get(&req.asset_id) else {
                    if inputs.catalog.images.contains_key(&req.asset_id)
                        || inputs.catalog.videos.contains_key(&req.asset_id)
                        || inputs.catalog.audios.contains(&req.asset_id)
                        || inputs.catalog.svgs.contains_key(&req.asset_id)
                        || inputs.document_fonts.contains_key(&req.asset_id)
                    {
                        return Err(PrepareError::InvalidMetadata {
                            asset_id: req.asset_id.clone(),
                            kind: req.kind,
                            reason: "kind mismatch: lottie required but metadata is not lottie"
                                .into(),
                        });
                    }
                    return Err(absent_or_missing(&req.asset_id, req.kind, inputs));
                };
                if meta.width == 0 || meta.height == 0 {
                    return Err(PrepareError::InvalidMetadata {
                        asset_id: req.asset_id.clone(),
                        kind: req.kind,
                        reason: format!(
                            "zero dimensions ({}x{}); layout requires positive size",
                            meta.width, meta.height
                        ),
                    });
                }
                if !meta.fps.is_finite() || meta.fps <= 0.0 {
                    return Err(PrepareError::InvalidMetadata {
                        asset_id: req.asset_id.clone(),
                        kind: req.kind,
                        reason: format!(
                            "invalid fps {}; timing requires positive finite fps",
                            meta.fps
                        ),
                    });
                }
                if !meta.in_frame.is_finite() || !meta.out_frame.is_finite() {
                    return Err(PrepareError::InvalidMetadata {
                        asset_id: req.asset_id.clone(),
                        kind: req.kind,
                        reason: "non-finite frame range".into(),
                    });
                }
                if meta.out_frame <= meta.in_frame {
                    return Err(PrepareError::InvalidMetadata {
                        asset_id: req.asset_id.clone(),
                        kind: req.kind,
                        reason: format!(
                            "invalid frame range [{}, {}]; out_frame must be greater than in_frame",
                            meta.in_frame, meta.out_frame
                        ),
                    });
                }
            }
            ResourceKind::Font => match inputs.document_fonts.get(&req.asset_id) {
                None => {
                    return Err(absent_or_missing(&req.asset_id, req.kind, inputs));
                }
                Some(bytes) if bytes.is_empty() => {
                    return Err(PrepareError::InvalidMetadata {
                        asset_id: req.asset_id.clone(),
                        kind: req.kind,
                        reason: "empty font bytes; document font faces must be loadable".into(),
                    });
                }
                Some(_) => {}
            },
            ResourceKind::Script => match inputs.script_texts.get(&req.asset_id) {
                None => {
                    return Err(absent_or_missing(&req.asset_id, req.kind, inputs));
                }
                Some(text) if text.is_empty() => {
                    return Err(PrepareError::InvalidMetadata {
                        asset_id: req.asset_id.clone(),
                        kind: req.kind,
                        reason: "empty script text; external scripts must be non-empty".into(),
                    });
                }
                Some(_) => {}
            },
            ResourceKind::Svg => {}
        }
    }

    Ok(())
}

fn absent_or_missing(id: &AssetId, kind: ResourceKind, inputs: &HostInputs) -> PrepareError {
    if let Some(reason) = inputs.confirmed_absent.get(id) {
        PrepareError::AbsentInput {
            asset_id: id.clone(),
            kind,
            reason: reason.clone(),
        }
    } else {
        PrepareError::MissingInput {
            asset_id: id.clone(),
            kind,
        }
    }
}

fn collect_script_requirements(
    root: &crate::parse::node::Node,
    requests: &mut Vec<ResourceRequest>,
    seen: &mut HashSet<AssetId>,
) {
    walk_script_drivers(root, &mut |driver: &ScriptDriver| {
        for ext in &driver.externals {
            if !seen.insert(ext.asset_id.clone()) {
                continue;
            }
            requests.push(ResourceRequest {
                asset_id: ext.asset_id.clone(),
                kind: ResourceKind::Script,
            });
        }
    });
}

fn inject_script_texts(
    root: crate::parse::node::Node,
    texts: &HashMap<String, String>,
) -> Result<crate::parse::node::Node, PrepareError> {
    walk_inject_scripts(root, texts)
}

fn walk_inject_scripts(
    node: crate::parse::node::Node,
    texts: &HashMap<String, String>,
) -> Result<crate::parse::node::Node, PrepareError> {
    use crate::parse::node::NodeKind;

    let mut kind = node.kind().clone();
    {
        let style = kind.style_mut();
        if let Some(driver) = style.script_driver.as_mut() {
            let mut next = (**driver).clone();
            if next.is_external_pending() {
                next.resolve_with_host_texts(texts);
                if next.source.is_empty() {
                    let missing = next
                        .externals
                        .iter()
                        .find(|e| !texts.contains_key(&e.asset_id.key))
                        .map(|e| e.asset_id.clone())
                        .unwrap_or_else(|| {
                            next.externals
                                .first()
                                .map(|e| e.asset_id.clone())
                                .unwrap_or_else(|| AssetId::new(ResourceKind::Script, "script:?"))
                        });
                    return Err(PrepareError::MissingInput {
                        asset_id: missing,
                        kind: ResourceKind::Script,
                    });
                }
            }
            *driver = std::sync::Arc::new(next);
        }
    }

    match &mut kind {
        NodeKind::Div(div) => {
            let children = div
                .children_ref()
                .iter()
                .cloned()
                .map(|c| walk_inject_scripts(c, texts))
                .collect::<Result<Vec<_>, _>>()?;
            div.set_children(children);
        }
        NodeKind::Video(video) => {
            let children = video
                .children_ref()
                .iter()
                .cloned()
                .map(|c| walk_inject_scripts(c, texts))
                .collect::<Result<Vec<_>, _>>()?;
            video.set_children(children);
        }
        NodeKind::Timeline(tl) => {
            tl.map_scene_nodes(|scene| {
                walk_inject_scripts(scene, texts).map_err(|e| anyhow::anyhow!(e))
            })
            .map_err(|err| PrepareError::Internal {
                message: err.to_string(),
            })?;
        }
        NodeKind::Canvas(canvas) => {
            let hidden = canvas
                .hidden_children_ref()
                .iter()
                .cloned()
                .map(|c| walk_inject_scripts(c, texts))
                .collect::<Result<Vec<_>, _>>()?;
            canvas.set_hidden_children(hidden);
        }
        NodeKind::Image(_)
        | NodeKind::Text(_)
        | NodeKind::Lottie(_)
        | NodeKind::Path(_)
        | NodeKind::Svg(_) => {}
    }

    Ok(crate::parse::node::Node::new(kind))
}

fn walk_script_drivers(node: &crate::parse::node::Node, f: &mut dyn FnMut(&ScriptDriver)) {
    use crate::parse::node::NodeKind;

    if let Some(driver) = node.style_ref().script_driver.as_deref() {
        f(driver);
    }

    match node.kind() {
        NodeKind::Div(div) => {
            for child in div.children_ref() {
                walk_script_drivers(child, f);
            }
        }
        NodeKind::Video(video) => {
            for child in video.children_ref() {
                walk_script_drivers(child, f);
            }
        }
        NodeKind::Timeline(tl) => {
            for segment in tl.segments() {
                match segment {
                    crate::parse::time::TimelineSegment::Scene { scene, .. } => {
                        walk_script_drivers(scene, f);
                    }
                    crate::parse::time::TimelineSegment::Transition { from, to, .. } => {
                        walk_script_drivers(from, f);
                        walk_script_drivers(to, f);
                    }
                }
            }
        }
        NodeKind::Canvas(canvas) => {
            for child in canvas.hidden_children_ref() {
                walk_script_drivers(child, f);
            }
        }
        NodeKind::Image(_)
        | NodeKind::Text(_)
        | NodeKind::Lottie(_)
        | NodeKind::Path(_)
        | NodeKind::Svg(_) => {}
    }
}
