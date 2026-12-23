use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use skia_safe::{
    AlphaType, ColorType, CubicResampler, Data, Image, ImageInfo, Paint, Rect, SamplingOptions,
    images, surfaces,
};

use crate::media::decode::VideoDecodeCache;
use crate::media::realtime::VideoRealtimeDecoder;
use crate::media::video_cache::VideoFrameCache;

pub use crate::media::decode::VideoInfo;
pub use opencat_core::media::VideoFrameTiming;
pub(crate) use opencat_core::media::{TARGET_SIZE_ALIGN, quantize_bucket};

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VideoPreviewQuality {
    Scrubbing,
    Realtime,
    Exact,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoFrameRequest {
    pub composition_time_secs: f64,
    pub timing: VideoFrameTiming,
    pub quality: VideoPreviewQuality,
    pub target_size: Option<(u32, u32)>,
}

impl VideoFrameRequest {
    fn timeline_request(self) -> opencat_core::media::VideoFrameRequest {
        opencat_core::media::VideoFrameRequest {
            composition_time_secs: self.composition_time_secs,
            timing: self.timing,
        }
    }

    pub fn resolve_time_secs(self, info: &opencat_core::probe::catalog::VideoInfoMeta) -> f64 {
        self.timeline_request().resolve_time_secs(info)
    }

    pub fn is_visible(self) -> bool {
        self.timeline_request().is_visible()
    }
}

impl From<&VideoInfo> for opencat_core::probe::catalog::VideoInfoMeta {
    fn from(v: &VideoInfo) -> Self {
        Self {
            width: v.width,
            height: v.height,
            duration_micros: opencat_core::time::optional_secs_to_duration_micros(v.duration_secs),
            color_matrix: None,
        }
    }
}

const SVG_RASTER_MAX: u32 = 4096;
const SVG_RASTER_CACHE: usize = 16;

fn rasterize_svg_image(encoded: &[u8], target: Option<(u32, u32)>) -> Option<Image> {
    let (rgba, w, h) = crate::media::svg::rasterize_svg(encoded, target)?;
    let info = ImageInfo::new(
        (w as i32, h as i32),
        ColorType::RGBA8888,
        AlphaType::Premul,
        None,
    );
    images::raster_from_data(&info, Data::new_copy(&rgba), w as usize * 4)
        .filter(|img| img.width() == w as i32 && img.height() == h as i32)
}

pub(crate) fn quantize_target_size(
    requested: Option<(u32, u32)>,
    info: &VideoInfo,
) -> Option<(u32, u32)> {
    opencat_core::media::quantize_target_size(requested, (info.width, info.height))
}

pub struct VideoBitmap {
    pub data: Arc<Vec<u8>>,
    pub width: u32,
    pub height: u32,
    pub frame_cache_hit: bool,
    pub has_alpha: bool,
}

pub struct MediaContext {
    videos: VideoDecodeCache,
    static_images: HashMap<PathBuf, Image>,
    scaled_images: HashMap<(PathBuf, u32, u32), Image>,
    svg_sources: HashMap<PathBuf, Arc<[u8]>>,
    svg_rasters: opencat_core::cache::lru::BoundedLruCache<(PathBuf, u32, u32), Image>,
    encoded_images: HashMap<opencat_core::ir::draw_types::BytesRangeId, Image>,
    video_frame_cache: VideoFrameCache,
    video_preview_quality: VideoPreviewQuality,
    composition_fps: u32,
    realtime: Option<Arc<VideoRealtimeDecoder>>,
    prefetch: Option<Arc<crate::media::prefetch::VideoPrefetchPool>>,
}

impl MediaContext {
    pub fn new() -> Self {
        Self::with_media_caps(64, 4, crate::render::charter::video_assets_budget())
    }

    pub fn with_video_frame_cache(video_frames: usize) -> Self {
        Self::with_media_caps(
            video_frames,
            4,
            crate::render::charter::video_assets_budget(),
        )
    }

    pub fn with_media_caps(video_frames: usize, lanes_per_asset: usize, assets_budget: usize) -> Self {
        Self {
            videos: VideoDecodeCache::with_budget(lanes_per_asset, assets_budget),
            static_images: HashMap::new(),
            scaled_images: HashMap::new(),
            svg_sources: HashMap::new(),
            svg_rasters: opencat_core::cache::lru::BoundedLruCache::new(SVG_RASTER_CACHE),
            encoded_images: HashMap::new(),
            video_frame_cache: VideoFrameCache::new(video_frames),
            video_preview_quality: VideoPreviewQuality::Realtime,
            composition_fps: 30,
            realtime: None,
            prefetch: None,
        }
    }

    pub fn enable_realtime_decode(&mut self) {
        let decoder = VideoRealtimeDecoder::spawn(self.composition_fps, self.video_preview_quality);
        self.realtime = Some(Arc::new(decoder));
    }

    pub fn attach_prefetch_pool(&mut self, pool: Arc<crate::media::prefetch::VideoPrefetchPool>) {
        self.prefetch = Some(pool);
    }

    pub fn warmup_video(&self, path: &Path) {
        if let Some(decoder) = &self.realtime {
            decoder.warmup(path);
        }
    }

    pub fn prefetch_video_micros(
        &self,
        path: &Path,
        time_micros: u64,
        target_size: Option<(u32, u32)>,
        color_matrix: Option<opencat_core::media::VideoColorMatrix>,
    ) {
        if let Some(decoder) = &self.realtime {
            decoder.prefetch(path, time_micros as f64 / 1_000_000.0, target_size, color_matrix);
        }
        if let Some(pool) = &self.prefetch {
            pool.hint(path, time_micros, target_size, color_matrix);
        }
    }

    pub fn set_video_preview_quality(&mut self, quality: VideoPreviewQuality) {
        self.video_preview_quality = quality;
    }

    pub fn set_video_color_matrix(
        &mut self,
        path: &Path,
        matrix: opencat_core::media::VideoColorMatrix,
    ) {
        self.videos.set_color_matrix_override(path, matrix);
    }

    pub fn video_preview_quality(&self) -> VideoPreviewQuality {
        self.video_preview_quality
    }

    pub fn set_composition_fps(&mut self, fps: u32) {
        self.composition_fps = fps;
    }

    pub fn get_video_frame(
        &mut self,
        path: &Path,
        request: VideoFrameRequest,
    ) -> Result<(Arc<Vec<u8>>, u32, u32, bool)> {
        let info = self.video_info(path)?;
        let meta: opencat_core::probe::catalog::VideoInfoMeta = (&info).into();
        let target_time_micros = request.timeline_request().resolve_time_micros(&meta).0;
        let target_time_secs = request.resolve_time_secs(&meta);
        let scale_target = quantize_target_size(request.target_size, &info);
        let (out_w, out_h) = scale_target.unwrap_or((info.width, info.height));
        if let Some(frame) = self
            .realtime
            .as_ref()
            .and_then(|decoder| decoder.wait_for(path, target_time_secs))
        {
            return Ok((frame.data, frame.width, frame.height, true));
        }
        if !opencat_core::ablate::ablated(opencat_core::ablate::Ablation::VideoFrames)
            && let Some(cached) = self
                .video_frame_cache
                .get(path, target_time_secs, scale_target)
        {
            return Ok((cached, out_w, out_h, true));
        }
        let pool_key = self
            .prefetch
            .as_ref()
            .map(|_pool| {
                crate::media::prefetch::PrefetchKey::new(path, target_time_micros, scale_target)
            });
        if let (Some(pool), Some(key)) = (&self.prefetch, &pool_key) {
            if let Some(data) = pool.acquire(key) {
                return Ok((data, out_w, out_h, true));
            }
            pool.note_fallback_decode();
        }
        let data = self
            .videos
            .get_frame(path, target_time_secs, request.quality, scale_target)?;
        if let (Some(pool), Some(key)) = (&self.prefetch, &pool_key) {
            pool.store(key.clone(), data.clone());
        }
        if !opencat_core::ablate::ablated(opencat_core::ablate::Ablation::VideoFrames) {
            self.video_frame_cache
                .insert(path, target_time_secs, scale_target, data.clone());
        }
        Ok((data, out_w, out_h, false))
    }

    pub fn video_info(&mut self, path: &Path) -> Result<VideoInfo> {
        self.videos.info(path)
    }

    pub fn get_video_bitmap(
        &mut self,
        path: &Path,
        request: VideoFrameRequest,
    ) -> Result<VideoBitmap> {
        let (data, width, height, frame_cache_hit) = self.get_video_frame(path, request)?;
        let has_alpha = self.video_info(path)?.has_alpha;
        Ok(VideoBitmap {
            data,
            width,
            height,
            frame_cache_hit,
            has_alpha,
        })
    }

    pub fn frame_rgba_at_time_by_path(
        &mut self,
        path: &Path,
        time_secs: f64,
    ) -> Result<VideoBitmap> {
        self.frame_rgba_at_time_sized(path, time_secs, None)
            .map(|(bitmap, _)| bitmap)
    }

    pub fn frame_rgba_at_time_sized(
        &mut self,
        path: &Path,
        time_secs: f64,
        target: Option<(u32, u32)>,
    ) -> Result<(VideoBitmap, (f32, f32))> {
        let request = VideoFrameRequest {
            composition_time_secs: time_secs.max(0.0),
            timing: VideoFrameTiming::default(),
            quality: self.video_preview_quality,
            target_size: target,
        };
        let bitmap = self.get_video_bitmap(path, request)?;
        let info = self.video_info(path)?;
        let scale = (
            bitmap.width as f32 / info.width as f32,
            bitmap.height as f32 / info.height as f32,
        );
        Ok((bitmap, scale))
    }

    pub fn static_image_scaled(
        &mut self,
        path: &Path,
        target: Option<(u32, u32)>,
    ) -> Result<(Image, (f32, f32))> {
        let lazy = match self.static_images.get(path) {
            Some(image) => image.clone(),
            None => {
                let encoded = fs::read(path)
                    .with_context(|| format!("failed to read image bytes: {}", path.display()))?;
                let image = match Image::from_encoded(Data::new_copy(&encoded)) {
                    Some(image) => Some(image),
                    None => {
                        let image = rasterize_svg_image(&encoded, None);
                        if image.is_some() {
                            self.svg_sources
                                .insert(path.to_path_buf(), Arc::from(encoded));
                        }
                        image
                    }
                };
                let image =
                    image.ok_or_else(|| anyhow!("failed to decode image: {}", path.display()))?;
                self.static_images.insert(path.to_path_buf(), image.clone());
                image
            }
        };
        let (w0, h0) = (lazy.width() as u32, lazy.height() as u32);
        if let Some(svg) = self.svg_sources.get(path).cloned() {
            let Some((tw, th)) = target else {
                return Ok((lazy, (1.0, 1.0)));
            };
            let bucket = |v: u32| {
                v.div_ceil(TARGET_SIZE_ALIGN)
                    .clamp(1, SVG_RASTER_MAX / TARGET_SIZE_ALIGN)
                    * TARGET_SIZE_ALIGN
            };
            let (bw, bh) = (bucket(tw), bucket(th));
            if (bw, bh) == (w0, h0) {
                return Ok((lazy, (1.0, 1.0)));
            }
            let scale = (bw as f32 / w0 as f32, bh as f32 / h0 as f32);
            let key = (path.to_path_buf(), bw, bh);
            if let Some(cached) = self.svg_rasters.get_cloned(&key) {
                return Ok((cached, scale));
            }
            let image = rasterize_svg_image(&svg, Some((bw, bh))).ok_or_else(|| {
                anyhow!("failed to rasterize svg {}x{}: {}", bw, bh, path.display())
            })?;
            self.svg_rasters.insert(key, image.clone());
            return Ok((image, scale));
        }
        let Some((bw, bh)) = target.and_then(|(tw, th)| quantize_bucket(tw, th, w0, h0)) else {
            return Ok((lazy, (1.0, 1.0)));
        };
        let scale = (bw as f32 / w0 as f32, bh as f32 / h0 as f32);

        let key = (path.to_path_buf(), bw, bh);
        if let Some(cached) = self.scaled_images.get(&key) {
            return Ok((cached.clone(), scale));
        }
        let mut surface = surfaces::raster_n32_premul((bw as i32, bh as i32)).ok_or_else(|| {
            anyhow!(
                "failed to allocate {}x{} surface for {}",
                bw,
                bh,
                path.display()
            )
        })?;
        let sampling = SamplingOptions {
            use_cubic: true,
            cubic: CubicResampler::mitchell(),
            ..SamplingOptions::default()
        };
        surface.canvas().draw_image_rect_with_sampling_options(
            lazy,
            None,
            Rect::new(0.0, 0.0, bw as f32, bh as f32),
            sampling,
            &Paint::default(),
        );
        let shrunk = surface.image_snapshot();
        self.scaled_images.insert(key, shrunk.clone());
        Ok((shrunk, scale))
    }

    pub fn encoded_image(
        &mut self,
        key: opencat_core::ir::draw_types::BytesRangeId,
        encoded: &[u8],
    ) -> Result<Image> {
        if let Some(image) = self.encoded_images.get(&key) {
            return Ok(image.clone());
        }
        let img = image::load_from_memory(encoded).map_err(|e| {
            anyhow!(
                "failed to decode embedded image ({} bytes): {e}",
                encoded.len()
            )
        })?;
        let rgba = img.to_rgba8();
        let (w, h) = rgba.dimensions();
        let mut pix = vec![0_u8; (w as usize) * (h as usize) * 4];
        let (chunks, _) = pix.as_chunks_mut::<4>();
        for (p, d) in rgba.pixels().zip(chunks.iter_mut()) {
            let a = p.0[3] as f64 / 255.0;
            d[0] = (p.0[0] as f64 * a + 0.5) as u8;
            d[1] = (p.0[1] as f64 * a + 0.5) as u8;
            d[2] = (p.0[2] as f64 * a + 0.5) as u8;
            d[3] = p.0[3];
        }
        let info = ImageInfo::new(
            (w as i32, h as i32),
            ColorType::RGBA8888,
            AlphaType::Premul,
            None,
        );
        let image = images::raster_from_data(&info, Data::new_copy(&pix), w as usize * 4)
            .ok_or_else(|| anyhow!("failed to rasterize embedded image {}x{}", w, h))?;
        self.encoded_images.insert(key, image.clone());
        Ok(image)
    }
}

impl Default for MediaContext {
    fn default() -> Self {
        Self::new()
    }
}

