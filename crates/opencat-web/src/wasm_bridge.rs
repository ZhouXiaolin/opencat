
use std::collections::HashMap;

use js_sys::Object;
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

use opencat_core::fonts::font_asset_id;
use opencat_core::ir::CompositionInfo;
use opencat_core::ir::RenderFrame;
use opencat_core::ir::draw_frame::DrawFrameScratch;
use opencat_core::ir::draw_types::ImageRef;
use opencat_core::ir::media_plan::FrameMediaPlan;
use opencat_core::lifecycle::{CompositionDraft, HostInputs, PrepareError, ResourceKind};
use opencat_core::pipeline::Pipeline;
use opencat_core::pipeline::default::DefaultPipeline;
use opencat_core::probe::catalog::ResourceRequests;
use opencat_core::script::js_context::JsContext;

use crate::js_context::WebJsContext;
use crate::media::WebAudio;

#[wasm_bindgen]
pub struct WebRenderer {
    pipeline: Option<DefaultPipeline<WebJsContext>>,
    info: Option<CompositionInfo>,
    scratch: DrawFrameScratch,
    audio: WebAudio,
    default_sans_sc: Option<Vec<u8>>,
    default_color_emoji: Option<Vec<u8>>,
    extra_fonts: Vec<Vec<u8>>,
}

#[wasm_bindgen]
impl WebRenderer {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Result<WebRenderer, JsValue> {
        #[cfg(feature = "profile")]
        tracing_wasm::set_as_global_default();
        console_error_panic_hook::set_once();

        let audio = WebAudio::new().map_err(|e| JsValue::from_str(&e.to_string()))?;
        Ok(Self {
            pipeline: None,
            info: None,
            scratch: DrawFrameScratch::default(),
            audio,
            default_sans_sc: None,
            default_color_emoji: None,
            extra_fonts: Vec::new(),
        })
    }

    #[wasm_bindgen]
    pub async fn open_design(&mut self, source: String) -> Result<String, JsValue> {
        let default_sans_sc = self.default_sans_sc.clone();
        let default_color_emoji = self.default_color_emoji.clone();
        let extra_fonts = self.extra_fonts.clone();

        let result = open_design_pipeline(
            &source,
            default_sans_sc.as_deref(),
            default_color_emoji.as_deref(),
            &extra_fonts,
        )
        .await;

        let (info, pipeline, catalog_json) = result?;
        self.info = Some(info);
        self.pipeline = Some(pipeline);
        Ok(catalog_json)
    }

    #[wasm_bindgen]
    pub fn build_frame_ir(&mut self, frame: u32) -> Result<JsValue, JsValue> {
        let pipeline = self.pipeline.as_mut().ok_or_else(|| {
            JsValue::from_str("build_frame_ir: no design opened; call open_design first")
        })?;

        let render = pipeline
            .render_frame(frame)
            .map_err(|e| JsValue::from_str(&format!("render_frame: {e}")))?;

        let mut render = RenderFrame {
            draw: render.draw,
            media: render.media,
            gpu: render.gpu,
        };

        {
            let gpu_ids: std::collections::HashSet<_> = render
                .draw
                .ops
                .iter()
                .filter_map(|op| match op {
                    opencat_core::ir::draw_op::DrawOp::Image {
                        image: opencat_core::ir::draw_types::ImageRef::Generated { id },
                        ..
                    }
                    | opencat_core::ir::draw_op::DrawOp::ImageRect {
                        image: opencat_core::ir::draw_types::ImageRef::Generated { id },
                        ..
                    } => Some(*id),
                    _ => None,
                })
                .collect();
            if !gpu_ids.is_empty() {
                render
                    .media
                    .generated_images
                    .retain(|g| g.gpu.is_none() || !gpu_ids.contains(&g.id));
            }
        }

        let plan_json = render.media.to_wire_json();

        let ocir = crate::consumer::encode_render_frame_envelope(&mut render, &mut self.scratch)
            .map_err(|e| JsValue::from_str(&e.0))?;

        let obj = Object::new();
        let ir_array = js_sys::Uint8Array::from(&ocir[..]);
        js_sys::Reflect::set(&obj, &JsValue::from_str("ir"), &ir_array)
            .map_err(|_| JsValue::from_str("build_frame_ir: failed to set ir"))?;
        js_sys::Reflect::set(
            &obj,
            &JsValue::from_str("mediaPlan"),
            &JsValue::from_str(&plan_json),
        )
        .map_err(|_| JsValue::from_str("build_frame_ir: failed to set mediaPlan"))?;
        js_sys::Reflect::set(
            &obj,
            &JsValue::from_str("frame"),
            &JsValue::from_f64(f64::from(frame)),
        )
        .map_err(|_| JsValue::from_str("build_frame_ir: failed to set frame"))?;

        Ok(JsValue::from(obj))
    }

    #[wasm_bindgen]
    pub fn get_frame_plan(&mut self, frame: u32) -> Result<String, JsValue> {
        let pipeline = self.pipeline.as_mut().ok_or_else(|| {
            JsValue::from_str("get_frame_plan: no design opened; call open_design first")
        })?;
        let render = pipeline
            .render_frame(frame)
            .map_err(|e| JsValue::from_str(&format!("get_frame_plan render: {e}")))?;
        Ok(render.media.to_wire_json())
    }

    pub async fn decode_audio_file(
        &mut self,
        asset_id: String,
        data: Vec<u8>,
    ) -> Result<(), JsValue> {
        self.audio
            .decode_file(&asset_id, &data)
            .await
            .map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn get_audio_samples(
        &self,
        asset_id: String,
        start_secs: f64,
        duration_secs: f64,
        target_rate: u32,
    ) -> String {
        match self.audio.get_pcm(&asset_id) {
            Some(pcm) => {
                let samples =
                    WebAudio::extract_samples(pcm, start_secs, duration_secs, target_rate);
                json!({
                    "sample_rate": pcm.sample_rate,
                    "channels": pcm.channels,
                    "samples": samples,
                })
                .to_string()
            }
            None => json!({
                "sample_rate": 0,
                "channels": 0,
                "samples": [],
            })
            .to_string(),
        }
    }

    pub fn play_audio_at(
        &mut self,
        asset_id: String,
        offset_secs: f64,
        duration_secs: f64,
    ) -> Result<(), JsValue> {
        self.audio
            .play_at(&asset_id, offset_secs, duration_secs)
            .map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn set_audio_volume(&self, volume: f32) {
        self.audio.set_volume(volume);
    }

    pub fn clear_audio_cache(&mut self) -> Result<(), JsValue> {
        self.audio = WebAudio::new().map_err(|e| JsValue::from_str(&e.to_string()))?;
        Ok(())
    }

    pub fn stop_audio(&mut self) -> Result<(), JsValue> {
        self.audio
            .stop_all()
            .map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn audio_context_time(&self) -> f64 {
        self.audio.current_time()
    }

    #[wasm_bindgen]
    pub fn audio_plan(&self) -> Result<String, JsValue> {
        let info = self.info.as_ref().ok_or_else(|| {
            JsValue::from_str("audio_plan: no design opened; call open_design first")
        })?;
        Ok(audio_plan_to_json(&info.audio_plan))
    }

    pub fn load_default_fonts(
        &mut self,
        sans_sc: Vec<u8>,
        color_emoji: Vec<u8>,
    ) -> Result<(), JsValue> {
        self.default_sans_sc = Some(sans_sc);
        self.default_color_emoji = Some(color_emoji);
        Ok(())
    }

    pub fn load_font_data(&mut self, bytes: Vec<u8>) -> Result<(), JsValue> {
        self.extra_fonts.push(bytes);
        Ok(())
    }
}

fn audio_plan_to_json(plan: &opencat_core::AudioPlan) -> String {
    let segments: Vec<Value> = plan
        .segments
        .iter()
        .map(|seg| {
            json!({
                "assetId": seg.asset.key,
                "startMicros": seg.start_micros().0,
                "endMicros": seg.end_micros().0,
                "durationMicros": seg.duration_micros().0,
            })
        })
        .collect();
    json!({ "segments": segments }).to_string()
}


fn js_err(v: &JsValue) -> String {
    v.as_string().unwrap_or_else(|| format!("{:?}", v))
}

async fn open_design_pipeline(
    source: &str,
    default_sans_sc: Option<&[u8]>,
    default_color_emoji: Option<&[u8]>,
    extra_fonts: &[Vec<u8>],
) -> Result<(CompositionInfo, DefaultPipeline<WebJsContext>, String), JsValue> {
    let catalog_json = crate::resource::wasm_api::preload_assets(source)
        .await
        .map_err(|e| JsValue::from_str(&format!("open_design preload: {}", js_err(&e))))?;

    let mut font_faces: Vec<Vec<u8>> = Vec::new();
    if let Some(sans_sc) = default_sans_sc {
        font_faces.push(sans_sc.to_vec());
    }
    if let Some(color_emoji) = default_color_emoji {
        font_faces.push(color_emoji.to_vec());
    }
    font_faces.extend(extra_fonts.iter().cloned());

    let parsed = crate::source::parse_source(source, &opencat_core::text::empty_font_db())
        .map_err(|e| JsValue::from_str(&format!("open_design parse: {e}")))?;
    let draft = CompositionDraft::from_parsed(parsed);
    let document_base = draft
        .parsed()
        .html_build
        .as_ref()
        .and_then(|ctx| ctx.base_dir.as_ref())
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let requests =
        opencat_core::parse::preflight::collect_resource_requests_from_parsed(draft.parsed());

    let probed = crate::resource::wasm_api::take_catalog()
        .ok_or_else(|| JsValue::from_str("open_design: no catalog from preload_assets"))?;

    opencat_core::text::set_script_fallback_db(std::sync::Arc::new(
        opencat_core::text::font_db_from_bytes(&font_faces, "Noto Sans SC"),
    ));
    let mut inputs = HostInputs::empty()
        .with_base_font_faces(font_faces)
        .with_sans_serif_family("Noto Sans SC");

    for req in draft.requirements().requests() {
        match req.kind {
            ResourceKind::Image => {
                match probed.images.get(&req.asset_id).copied() {
                    Some(meta) => {
                        inputs
                            .insert_image(req.asset_id.clone(), meta)
                            .map_err(prepare_js_err)?;
                    }
                    None => {
                        inputs
                            .insert_image(
                                req.asset_id.clone(),
                                opencat_core::probe::ImageMeta { width: 1, height: 1 },
                            )
                            .map_err(prepare_js_err)?;
                    }
                }
            }
            ResourceKind::Video => {
                if let Some(meta) = probed.videos.get(&req.asset_id).copied() {
                    inputs
                        .insert_video(req.asset_id.clone(), meta)
                        .map_err(prepare_js_err)?;
                }
            }
            ResourceKind::Audio => {
                inputs
                    .insert_audio(req.asset_id.clone())
                    .map_err(prepare_js_err)?;
            }
            ResourceKind::Lottie => {
                if let Some(meta) = probed.lotties.get(&req.asset_id).cloned() {
                    inputs
                        .insert_lottie(req.asset_id.clone(), meta)
                        .map_err(prepare_js_err)?;
                }
            }
            ResourceKind::Svg => {
                if let Some(doc) = probed.svgs.get(&req.asset_id).cloned() {
                    inputs
                        .insert_svg(req.asset_id.clone(), doc)
                        .map_err(prepare_js_err)?;
                }
            }
            ResourceKind::Font | ResourceKind::Script => {}
        }
    }

    for req in draft.requirements().requests() {
        if req.kind != ResourceKind::Script {
            continue;
        }
        let key = &req.asset_id.key;
        let text = if let Some(path) = key.strip_prefix("script:path:") {
            let bytes = crate::resource::asset_reader::read_path(path)
                .await
                .map_err(|e| {
                    JsValue::from_str(&format!("open_design script path `{path}`: {e}"))
                })?;
            String::from_utf8(bytes).map_err(|e| {
                JsValue::from_str(&format!("open_design script path `{path}` utf8: {e}"))
            })?
        } else if key.starts_with("script:url:") {
            let url = &key["script:url:".len()..];
            let bytes = crate::resource::fetch::fetch_bytes(url)
                .await
                .map_err(|e| JsValue::from_str(&format!("open_design script url `{url}`: {e}")))?;
            String::from_utf8(bytes).map_err(|e| {
                JsValue::from_str(&format!("open_design script url `{url}` utf8: {e}"))
            })?
        } else {
            continue;
        };
        web_sys::console::error_1(
            &format!("[script-inject] {} bytes={}", req.asset_id.key, text.len()).into(),
        );
        inputs
            .insert_script_text(req.asset_id.clone(), text)
            .map_err(prepare_js_err)?;
    }

    let font_bytes_by_face =
        crate::resource::font_store::get_manifest_bytes(&draft.parsed().font_manifest);
    for req in draft.requirements().requests() {
        if req.kind != ResourceKind::Font {
            continue;
        }
        let face_id = draft
            .parsed()
            .font_manifest
            .faces
            .iter()
            .find(|f| font_asset_id(&f.source) == req.asset_id.key)
            .map(|f| f.id.as_str());
        let Some(face_id) = face_id else {
            continue;
        };
        let Some(font_bytes) = font_bytes_by_face.get(face_id) else {
            continue;
        };
        inputs
            .insert_document_font(req.asset_id.clone(), font_bytes.clone())
            .map_err(prepare_js_err)?;
    }

    let prepared = draft.prepare(inputs).map_err(prepare_js_err)?;
    let ctx = <WebJsContext as JsContext>::new()
        .map_err(|e| JsValue::from_str(&format!("open_design js context: {e}")))?;
    let mut pipeline = prepared
        .open_pipeline(ctx)
        .map_err(|e| JsValue::from_str(&format!("open_design pipeline: {e}")))?;
    pipeline.set_document_base(&document_base);

    let info = pipeline.info().clone();
    Ok((info, pipeline, catalog_json))
}

fn prepare_js_err(err: PrepareError) -> JsValue {
    JsValue::from_str(&format!("open_design prepare: {err}"))
}
