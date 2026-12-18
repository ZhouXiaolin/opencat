use opencat_core::cache::lru::BoundedLruCache;
use opencat_core::ir::GeneratedImageId;
use opencat_core::ir::asset_id::{AssetId, ResourceKind};
use opencat_core::ir::draw_frame::DrawOpFrame;
use opencat_core::ir::draw_types::ImageRef;
use opencat_core::ir::media_plan::FrameMediaPlan;
use skia_safe::{AlphaType, Canvas, ColorType, Data, Image, ImageInfo, RuntimeEffect, images};
use std::collections::HashMap;

use crate::media::MediaContext;
use crate::render::executor::{DrawError, EngineDrawExecutor, EnginePreparedFrameMedia};

pub trait GpuImageResolver {
    fn import(
        &mut self,
        id: crate::gpu::TextureId,
        width: u32,
        height: u32,
    ) -> anyhow::Result<Image>;

    fn debug_sample(&mut self, _image: &Image) -> Option<Vec<u8>> {
        None
    }
}

pub struct FrameExec<'a> {
    pub executor: &'a mut EngineDrawExecutor,
    pub media_ctx: &'a mut MediaContext,
    pub generated_cache: &'a mut BoundedLruCache<GeneratedImageId, Image>,
}


#[derive(Debug)]
pub enum MediaError {
    MissingImage {
        asset_id: String,
    },
    MissingVideo {
        asset_id: String,
    },
    MissingLottieBundle {
        bundle_id: String,
    },
    ImageDecodeFailed {
        asset_id: String,
        detail: String,
    },
    VideoFrameDecodeFailed {
        asset_id: String,
        detail: String,
    },
    GeneratedImageDecodeFailed {
        id: GeneratedImageId,
        detail: String,
    },
    RuntimeEffectCompileFailed {
        hash: u64,
        detail: String,
    },
}

impl std::fmt::Display for MediaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MediaError::MissingImage { asset_id } => {
                write!(f, "media error: missing image `{asset_id}`")
            }
            MediaError::MissingVideo { asset_id } => {
                write!(f, "media error: missing video `{asset_id}`")
            }
            MediaError::MissingLottieBundle { bundle_id } => {
                write!(f, "media error: missing Lottie bundle `{bundle_id}`")
            }
            MediaError::ImageDecodeFailed { asset_id, detail } => {
                write!(f, "media error: image `{asset_id}` decode failed: {detail}")
            }
            MediaError::VideoFrameDecodeFailed { asset_id, detail } => {
                write!(
                    f,
                    "media error: video frame `{asset_id}` decode failed: {detail}"
                )
            }
            MediaError::GeneratedImageDecodeFailed { id, detail } => {
                write!(
                    f,
                    "media error: generated image {id:?} decode failed: {detail}"
                )
            }
            MediaError::RuntimeEffectCompileFailed { hash, detail } => {
                write!(
                    f,
                    "media error: runtime effect {hash:#x} compile failed: {detail}"
                )
            }
        }
    }
}

impl std::error::Error for MediaError {}


#[derive(Debug)]
pub struct ConsumerError(Box<dyn std::error::Error + Send + Sync + 'static>);

impl std::fmt::Display for ConsumerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for ConsumerError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.0.source()
    }
}

impl From<anyhow::Error> for ConsumerError {
    fn from(err: anyhow::Error) -> Self {
        Self(err.into())
    }
}

impl From<DrawError> for ConsumerError {
    fn from(err: DrawError) -> Self {
        Self(Box::new(err))
    }
}

impl From<MediaError> for ConsumerError {
    fn from(err: MediaError) -> Self {
        Self(Box::new(err))
    }
}


fn validate_image_handles(
    plan: &FrameMediaPlan,
    loader: &crate::resource::loader::EngineLoader,
) -> Result<(), MediaError> {
    for image_ref in &plan.images {
        match image_ref {
            ImageRef::Static { asset_id } => {
                let aid = AssetId::new(ResourceKind::Image, asset_id.clone());
                if loader.handle(&aid).is_none() {
                    return Err(MediaError::MissingImage {
                        asset_id: asset_id.clone(),
                    });
                }
            }
            ImageRef::VideoFrame { .. } | ImageRef::Generated { .. } | ImageRef::Encoded { .. } => {
            }
        }
    }
    Ok(())
}

fn validate_video_handles(
    plan: &FrameMediaPlan,
    loader: &crate::resource::loader::EngineLoader,
) -> Result<(), MediaError> {
    for image_ref in &plan.video_frames {
        match image_ref {
            ImageRef::VideoFrame { asset_id, .. } => {
                let aid = AssetId::new(ResourceKind::Video, asset_id.clone());
                if loader.handle(&aid).is_none() {
                    return Err(MediaError::MissingVideo {
                        asset_id: asset_id.clone(),
                    });
                }
            }
            ImageRef::Static { .. } | ImageRef::Generated { .. } | ImageRef::Encoded { .. } => {}
        }
    }
    Ok(())
}

fn validate_lottie_handles(
    plan: &FrameMediaPlan,
    loader: &crate::resource::loader::EngineLoader,
) -> Result<(), MediaError> {
    for bundle_id in &plan.lottie_bundles {
        let aid = AssetId::new(ResourceKind::Lottie, bundle_id.clone());
        if loader.handle(&aid).is_none() {
            return Err(MediaError::MissingLottieBundle {
                bundle_id: bundle_id.clone(),
            });
        }
    }
    Ok(())
}

fn video_frame_alpha_type(has_alpha: bool) -> AlphaType {
    if has_alpha {
        AlphaType::Unpremul
    } else {
        AlphaType::Premul
    }
}

fn prepare_frame(
    plan: &FrameMediaPlan,
    loader: &crate::resource::loader::EngineLoader,
    video: &mut MediaContext,
    generated_cache: &mut BoundedLruCache<GeneratedImageId, Image>,
    mut gpu: Option<&mut dyn GpuImageResolver>,
) -> Result<EnginePreparedFrameMedia, ConsumerError> {
    let mut sk_images = Vec::new();
    let mut image_index = HashMap::new();
    let mut image_scales = Vec::new();

    for image_ref in &plan.images {
        match image_ref {
            ImageRef::Static { asset_id } => {
                let aid = AssetId::new(ResourceKind::Image, asset_id.clone());
                let handle = loader
                    .handle(&aid)
                    .ok_or_else(|| MediaError::MissingImage {
                        asset_id: asset_id.clone(),
                    })?;
                let path = handle
                    .local_path()
                    .ok_or_else(|| MediaError::ImageDecodeFailed {
                        asset_id: asset_id.clone(),
                        detail: "no local path for handle".into(),
                    })?;
                let target = plan.image_draw_sizes.get(image_ref).copied();
                let (sk_image, scale) = video.static_image_scaled(path, target).map_err(|e| {
                    MediaError::ImageDecodeFailed {
                        asset_id: asset_id.clone(),
                        detail: e.to_string(),
                    }
                })?;
                let idx = sk_images.len();
                sk_images.push(sk_image);
                image_scales.push(scale);
                image_index.insert(image_ref.clone(), idx);
            }
            ImageRef::VideoFrame { .. } | ImageRef::Generated { .. } | ImageRef::Encoded { .. } => {
            }
        }
    }

    for entry in &plan.encoded_images {
        let image_ref = ImageRef::Encoded { data: entry.data };
        let sk_image = video.encoded_image(entry.data, &entry.bytes).map_err(|e| {
            MediaError::ImageDecodeFailed {
                asset_id: format!("<encoded #{}>", entry.data.0),
                detail: e.to_string(),
            }
        })?;
        let idx = sk_images.len();
        sk_images.push(sk_image);
        image_scales.push((1.0, 1.0));
        image_index.insert(image_ref, idx);
    }

    for image_ref in &plan.video_frames {
        match image_ref {
            ImageRef::VideoFrame {
                asset_id,
                time_micros,
            } => {
                let aid = AssetId::new(ResourceKind::Video, asset_id.clone());
                let path = loader
                    .handle(&aid)
                    .and_then(|h| h.local_path())
                    .ok_or_else(|| MediaError::MissingVideo {
                        asset_id: asset_id.clone(),
                    })?;
                if let Some(&matrix) = plan.video_color_matrices.get(asset_id) {
                    video.set_video_color_matrix(path, matrix);
                }
                let target = plan.image_draw_sizes.get(image_ref).copied();
                let (frame, scale) = video
                    .frame_rgba_at_time_sized(path, *time_micros as f64 / 1_000_000.0, target)
                    .map_err(|e| MediaError::VideoFrameDecodeFailed {
                        asset_id: asset_id.clone(),
                        detail: e.to_string(),
                    })?;
                if opencat_core::env::flag("OC_TRACE_VIDEO") {
                    eprintln!(
                        "[video] {asset_id} t={} target={target:?} -> {}x{} scale={scale:?} bytes={}",
                        *time_micros as f64 / 1_000_000.0,
                        frame.width,
                        frame.height,
                        frame.data.len()
                    );
                }
                let info = ImageInfo::new(
                    (frame.width as i32, frame.height as i32),
                    ColorType::RGBA8888,
                    video_frame_alpha_type(frame.has_alpha),
                    None,
                );
                let sk_image = images::raster_from_data(
                    &info,
                    Data::new_copy(&frame.data),
                    frame.width as usize * 4,
                )
                .ok_or_else(|| MediaError::VideoFrameDecodeFailed {
                    asset_id: asset_id.clone(),
                    detail: "failed to create Skia image from decoded video frame".into(),
                })?;
                let idx = sk_images.len();
                sk_images.push(sk_image);
                image_scales.push(scale);
                image_index.insert(image_ref.clone(), idx);
            }
            ImageRef::Static { .. } | ImageRef::Generated { .. } | ImageRef::Encoded { .. } => {}
        }
    }

    for entry in &plan.generated_images {
        let image_ref = ImageRef::Generated { id: entry.id };
        if image_index.contains_key(&image_ref) {
            continue;
        }
        if let Some(handle) = entry.gpu {
            let resolver =
                gpu.as_deref_mut()
                    .ok_or_else(|| MediaError::GeneratedImageDecodeFailed {
                        id: entry.id,
                        detail: "plan carries a GPU image handle but the CPU pipeline \
                             is active (set OC_GPU_PIPELINE=0, or drop the handle)"
                            .into(),
                    })?;
            if opencat_core::env::flag("OC_TRACE_DRAW") {
                eprintln!(
                    "[import] generated {:?} {}x{} token={}",
                    entry.id, entry.width, entry.height, handle.token
                );
            }
            let id = crate::gpu::TextureId::from_raw(handle.token);
            let sk_image = resolver
                .import(id, entry.width, entry.height)
                .map_err(|e| MediaError::GeneratedImageDecodeFailed {
                    id: entry.id,
                    detail: format!("GPU texture import failed: {e}"),
                })?;
            if opencat_core::env::flag("OC_TRACE_DRAW") {
                let mut px = vec![0u8; 4 * 4];
                let _ = &mut px;
                eprintln!(
                    "[import] Skia 采样 @960,540 px={:?}",
                    resolver.debug_sample(&sk_image)
                );
            }
            let idx = sk_images.len();
            sk_images.push(sk_image);
            image_scales.push((1.0, 1.0));
            image_index.insert(image_ref, idx);
            continue;
        }
        let bytes = entry.width as usize * entry.height as usize * 4;
        let generated_enabled =
            !opencat_core::ablate::ablated(opencat_core::ablate::Ablation::GeneratedImages);
        let sk_image = if let Some(cached) = generated_enabled
            .then(|| generated_cache.get_cloned(&entry.id))
            .flatten()
        {
            cached
        } else {
            let info = ImageInfo::new(
                (entry.width as i32, entry.height as i32),
                ColorType::RGBA8888,
                AlphaType::Unpremul,
                None,
            );
            let src = images::raster_from_data(
                &info,
                Data::new_copy(&entry.rgba),
                entry.width as usize * 4,
            )
            .ok_or_else(|| MediaError::GeneratedImageDecodeFailed {
                id: entry.id,
                detail: "images::raster_from_data returned None".into(),
            })?;
            generated_cache.insert_with_weight(entry.id, src.clone(), bytes.max(1));
            src
        };
        let idx = sk_images.len();
        sk_images.push(sk_image);
        image_scales.push((1.0, 1.0));
        image_index.insert(image_ref, idx);
    }

    let mut runtime_effects = Vec::with_capacity(plan.runtime_effects.len());
    for effect_ref in &plan.runtime_effects {
        let effect = compile_runtime_effect_cached(effect_ref.hash, &effect_ref.sksl)?;
        runtime_effects.push(crate::render::executor::PreparedRuntimeEffect {
            effect,
            hash: effect_ref.hash,
            sksl: effect_ref.sksl.clone(),
        });
    }

    Ok(EnginePreparedFrameMedia {
        images: sk_images,
        image_index,
        runtime_effects,
        image_scales,
    })
}

thread_local! {
    static RUNTIME_EFFECT_CACHE: std::cell::RefCell<
        opencat_core::cache::lru::BoundedLruCache<u64, RuntimeEffect>,
    > = std::cell::RefCell::new(opencat_core::cache::lru::BoundedLruCache::new(128));
}

pub fn clear_runtime_effect_cache() {
    RUNTIME_EFFECT_CACHE.with(|c| {
        *c.borrow_mut() = opencat_core::cache::lru::BoundedLruCache::new(128);
    });
}

pub(crate) fn compile_runtime_effect_cached(
    hash: u64,
    sksl: &str,
) -> Result<RuntimeEffect, ConsumerError> {
    let compile = || {
        RuntimeEffect::make_for_shader(sksl, None).map_err(|e| {
            MediaError::RuntimeEffectCompileFailed {
                hash,
                detail: e.to_string(),
            }
        })
    };
    if opencat_core::ablate::ablated(opencat_core::ablate::Ablation::RuntimeEffects) {
        return Ok(compile()?);
    }
    RUNTIME_EFFECT_CACHE.with(|c| {
        let mut cache = c.borrow_mut();
        if let Some(hit) = cache.get_cloned(&hash) {
            return Ok(hit);
        }
        let effect = compile()?;
        cache.insert(hash, effect.clone());
        Ok(effect)
    })
}


pub fn execute_render_frame(
    draw: &mut DrawOpFrame,
    plan: &FrameMediaPlan,
    loader: &crate::resource::loader::EngineLoader,
    fexec: FrameExec<'_>,
    canvas: &Canvas,
) -> Result<(), ConsumerError> {
    execute_render_frame_with_gpu(draw, plan, loader, fexec, None, canvas)
}

pub fn execute_render_frame_with_gpu(
    draw: &mut DrawOpFrame,
    plan: &FrameMediaPlan,
    loader: &crate::resource::loader::EngineLoader,
    fexec: FrameExec<'_>,
    gpu: Option<&mut dyn GpuImageResolver>,
    canvas: &Canvas,
) -> Result<(), ConsumerError> {
    let FrameExec {
        executor,
        media_ctx,
        generated_cache,
    } = fexec;
    validate_image_handles(plan, loader)?;
    validate_video_handles(plan, loader)?;
    validate_lottie_handles(plan, loader)?;

    prefetch_frame_media(plan, loader, media_ctx);

    let prepared = prepare_frame(plan, loader, media_ctx, generated_cache, gpu)?;

    executor.ensure_lottie_animations(draw, |bundle_id| {
        let asset_id = AssetId::new(ResourceKind::Lottie, bundle_id.to_string());
        loader
            .handle(&asset_id)
            .and_then(|h| h.read_bytes().ok())
            .map(|c| c.into_owned())
    });
    executor.execute(draw, &prepared, canvas)?;
    Ok(())
}

fn prefetch_frame_media(
    plan: &FrameMediaPlan,
    loader: &crate::resource::loader::EngineLoader,
    media_ctx: &MediaContext,
) {
    for hint in plan.media_hints() {
        let aid = AssetId::new(ResourceKind::Video, hint.asset_id.to_string());
        let Some(path) = loader.handle(&aid).and_then(|h| h.local_path()) else {
            continue;
        };
        media_ctx.prefetch_video_micros(path, hint.time_micros, hint.draw_size, hint.color_matrix);
    }
}
