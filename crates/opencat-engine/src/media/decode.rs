use std::collections::HashMap;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

const MAX_SCALERS_PER_DECODER: usize = 4;

use crate::media::seek::{
    DecoderCursor, DecoderLaneSelection, nearest_keyframe_before, seek_threshold_secs,
    select_decoder_lane,
};
use anyhow::{Context, Result, anyhow};
use ffmpeg_next as ffmpeg;
use ffmpeg_next::threading::{Config, Type};
use ffmpeg_next::{
    ChannelLayout, codec, format, frame,
    software::{
        resampling::context::Context as ResamplingContext,
        scaling::flag::Flags as ScalingFlags,
    },
    util::format::{
        pixel::Pixel,
        sample::{Sample, Type as SampleType},
    },
};

pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
    pub duration_secs: Option<f64>,
    pub has_alpha: bool,
}

#[derive(Clone, Debug)]
pub struct AudioTrack {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
}

impl AudioTrack {
    pub fn new(sample_rate: u32, channels: u16, samples: Vec<f32>) -> Self {
        Self {
            sample_rate,
            channels,
            samples,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn sample_frames(&self) -> usize {
        self.samples.len() / self.channels as usize
    }
}

struct VideoDecoder {
    path: PathBuf,
    input: format::context::Input,
    decoder: ffmpeg::decoder::Video,
    scalers: VecDeque<((u32, u32, ColorspaceSpec), YuvRgbScaler)>,
    source_format: Pixel,
    stream_index: usize,
    time_base: ffmpeg::util::rational::Rational,
    width: u32,
    height: u32,
    duration_secs: Option<f64>,
    keyframe_pts_us: Vec<u64>,
    color_matrix_override: Option<opencat_core::media::VideoColorMatrix>,
    current_pts_secs: f64,
    scaled_pts_secs: f64,
    last_target_secs: f64,
    ahead_source: Option<ffmpeg::frame::Video>,
    ahead_pts_secs: f64,
    current_size: Option<(u32, u32)>,
    current_frame: Option<Arc<Vec<u8>>>,
    current_source: Option<ffmpeg::frame::Video>,
    eof: bool,
}

impl VideoDecoder {
    fn open(path: &Path) -> Result<Self> {
        Self::open_with_matrix(path, None)
    }

    fn open_with_matrix(
        path: &Path,
        color_matrix_override: Option<opencat_core::media::VideoColorMatrix>,
    ) -> Result<Self> {
        ffmpeg::init()?;

        let mut input = format::input(path)
            .with_context(|| format!("failed to open video: {}", path.display()))?;

        let stream = input
            .streams()
            .best(ffmpeg::media::Type::Video)
            .ok_or_else(|| anyhow!("no video stream in {}", path.display()))?;
        let stream_index = stream.index();
        let time_base = stream.time_base();

        let mut codec_ctx = ffmpeg::codec::context::Context::from_parameters(stream.parameters())?;
        let decode_threads = crate::render::charter::decode_threads();
        if decode_threads > 1 {
            codec_ctx.set_threading(Config {
                kind: Type::Frame,
                count: decode_threads,
            });
        }
        let codec_id = codec_ctx.id();
        let libvpx = match codec_id {
            codec::Id::VP9 => ffmpeg::decoder::find_by_name("libvpx-vp9"),
            codec::Id::VP8 => ffmpeg::decoder::find_by_name("libvpx"),
            _ => None,
        };
        let decoder = match libvpx {
            Some(codec) => codec_ctx.decoder().open_as(codec)?.video()?,
            None => codec_ctx.decoder().video()?,
        };
        let has_alpha_plane = stream
            .metadata()
            .iter()
            .any(|(key, value)| key.eq_ignore_ascii_case("alpha_mode") && value == "1")
            || pixel_format_has_alpha(decoder.format());

        let width = decoder.width();
        let height = decoder.height();
        let duration_secs = stream
            .duration()
            .checked_mul(time_base.numerator() as i64)
            .map(|duration_ticks| duration_ticks as f64 / time_base.denominator() as f64);
        let keyframe_pts_us = collect_video_keyframe_pts_us(&mut input, stream_index, time_base)?;
        let source_format = if has_alpha_plane {
            Pixel::YUVA420P
        } else {
            decoder.format()
        };
        let initial_spec =
            ColorspaceSpec::effective(ColorspaceSpec::from_codec(&decoder), color_matrix_override);
        let mut scalers = VecDeque::with_capacity(MAX_SCALERS_PER_DECODER);
        scalers.push_back((
            (width, height, initial_spec),
            YuvRgbScaler::new(
                source_format,
                width,
                height,
                width,
                height,
                ScalingFlags::BILINEAR | ScalingFlags::ACCURATE_RND,
                initial_spec,
            )?,
        ));

        Ok(Self {
            path: path.to_path_buf(),
            input,
            decoder,
            scalers,
            source_format,
            stream_index,
            time_base,
            width,
            height,
            duration_secs,
            keyframe_pts_us,
            color_matrix_override,
            current_pts_secs: -1.0,
            scaled_pts_secs: f64::NEG_INFINITY,
            last_target_secs: f64::NEG_INFINITY,
            ahead_source: None,
            ahead_pts_secs: -1.0,
            current_size: None,
            current_frame: None,
            current_source: None,
            eof: false,
        })
    }

    fn info(&self) -> VideoInfo {
        VideoInfo {
            width: self.width,
            height: self.height,
            duration_secs: self.duration_secs,
            has_alpha: pixel_format_has_alpha(self.source_format),
        }
    }

    fn get_frame_at_time(
        &mut self,
        target_secs: f64,
        quality: crate::media::VideoPreviewQuality,
        target_size: Option<(u32, u32)>,
    ) -> Result<Arc<Vec<u8>>> {
        let resolved_size = target_size.unwrap_or((self.width, self.height));
        let same_target =
            self.current_frame.is_some() && (self.last_target_secs - target_secs).abs() < 1e-9;
        let same_size = self.current_size == Some(resolved_size);
        self.last_target_secs = target_secs;

        if same_target && same_size {
            return Ok(self
                .current_frame
                .clone()
                .expect("current frame should exist"));
        }

        if same_target
            && !same_size
            && let Some(source) = self.current_source.clone()
        {
            let pts = self.current_pts_secs;
            self.update_scaled_frame(&source, pts, target_size)?;
            return Ok(self
                .current_frame
                .clone()
                .expect("scaled frame just produced"));
        }

        if self.should_seek_to_target(target_secs, quality) {
            self.seek_to_time(target_secs)?;
        }

        self.decode_forward(target_secs, target_size)?;

        self.current_frame
            .clone()
            .ok_or_else(|| anyhow!("failed to decode frame at {:.3}s", target_secs))
    }

    fn cursor(&self) -> DecoderCursor {
        DecoderCursor {
            has_frame: self.current_frame.is_some(),
            current_pts_secs: self.current_pts_secs,
        }
    }

    fn should_seek_to_target(
        &self,
        target_secs: f64,
        quality: crate::media::VideoPreviewQuality,
    ) -> bool {
        if self.current_frame.is_none() {
            return true;
        }

        if target_secs + 1e-9 < self.current_pts_secs {
            return true;
        }

        let forward_delta = target_secs - self.current_pts_secs;
        forward_delta > seek_threshold_secs(quality)
    }

    fn reopen(&mut self) -> Result<()> {
        *self = Self::open(&self.path)?;
        Ok(())
    }

    fn seek_to_time(&mut self, target_secs: f64) -> Result<()> {
        let target_us = (target_secs.max(0.0) * 1_000_000.0).round() as u64;
        let target_pts = nearest_keyframe_before(&self.keyframe_pts_us, target_us) as i64;
        if self.input.seek(target_pts, ..target_pts).is_err() {
            self.reopen()?;
            return Ok(());
        }

        self.decoder.flush();
        self.current_pts_secs = -1.0;
        self.scaled_pts_secs = f64::NEG_INFINITY;
        self.last_target_secs = f64::NEG_INFINITY;
        self.current_size = None;
        self.current_frame = None;
        self.current_source = None;
        self.ahead_source = None;
        self.ahead_pts_secs = -1.0;
        self.eof = false;
        Ok(())
    }

    fn decode_forward(&mut self, target_secs: f64, target_size: Option<(u32, u32)>) -> Result<()> {
        let target_micros = (target_secs * 1_000_000.0).round() as i64;
        if self.current_source.is_none() {
            let Some(first) = self.decode_next_frame()? else {
                return Ok(()); // stream empty
            };
            let pts = self.frame_pts_secs(&first);
            self.set_current_source(first, pts);
            self.last_target_secs = target_secs;
        }

        loop {
            let ahead_ok =
                self.ahead_source.is_some() && self.ahead_pts_secs > self.current_pts_secs;
            if !ahead_ok {
                match self.decode_next_frame()? {
                    Some(frame) => {
                        let pts = self.frame_pts_secs(&frame);
                        if pts > self.current_pts_secs + 1e-9 {
                            self.ahead_source = Some(frame);
                            self.ahead_pts_secs = pts;
                        }
                        continue;
                    }
                    None => {
                        self.eof = true;
                        if let Some(source) = self.current_source.clone() {
                            self.update_scaled_frame(
                                &source,
                                self.current_pts_secs,
                                target_size,
                            )?;
                        }
                        return Ok(());
                    }
                }
            }

            if floor_advance(target_micros, self.ahead_pts_secs) {
                let frame = self.ahead_source.take().expect("ahead confirmed present");
                let pts = self.ahead_pts_secs;
                self.ahead_source = None;
                self.ahead_pts_secs = -1.0;
                self.set_current_source(frame, pts);
                self.last_target_secs = target_secs;
                continue;
            }

            if let Some(source) = self.current_source.clone() {
                self.update_scaled_frame(&source, self.current_pts_secs, target_size)?;
            }
            self.last_target_secs = target_secs;
            return Ok(());
        }
    }

    fn decode_next_frame(&mut self) -> Result<Option<ffmpeg::frame::Video>> {
        let mut frame = ffmpeg::frame::Video::empty();
        loop {
            if self.decoder.receive_frame(&mut frame).is_ok() {
                if let Some(dir) = opencat_core::env::value("OC_DUMP_YUV") {
                    let _ = std::fs::create_dir_all(&dir);
                    let (w, h) = (frame.width() as usize, frame.height() as usize);
                    let stride = frame.stride(0);
                    let plane = frame.data(0);
                    let mut luma = Vec::with_capacity(w * h);
                    for y in 0..h {
                        luma.extend_from_slice(&plane[y * stride..y * stride + w]);
                    }
                    let name = format!("{:08.4}.y", self.frame_pts_secs(&frame));
                    let _ = std::fs::write(std::path::Path::new(&dir).join(name), luma);
                }
                return Ok(Some(frame));
            }

            if self.eof {
                return Ok(None);
            }

            match self.read_next_packet() {
                Some(packet) => self.decoder.send_packet(&packet)?,
                None => {
                    self.decoder.send_eof()?;
                    self.eof = true;
                }
            }
        }
    }

    fn frame_pts_secs(&self, frame: &ffmpeg::frame::Video) -> f64 {
        let pts = frame.pts().unwrap_or(0);
        pts as f64 * self.time_base.numerator() as f64 / self.time_base.denominator() as f64
    }

    fn read_next_packet(&mut self) -> Option<ffmpeg::codec::packet::Packet> {
        for (stream, packet) in self.input.packets() {
            if stream.index() == self.stream_index {
                if opencat_core::env::flag("OC_LOG_PACKETS") {
                    eprintln!(
                        "[pkt] {} tb={}/{} pts={:?} dts={:?} size={} flags={:?}",
                        self.path.display(),
                        self.time_base.numerator(),
                        self.time_base.denominator(),
                        packet.pts(),
                        packet.dts(),
                        packet.size(),
                        packet.flags()
                    );
                }
                return Some(packet);
            }
        }
        None
    }

    fn set_current_source(&mut self, frame: ffmpeg::frame::Video, pts_secs: f64) {
        self.current_pts_secs = pts_secs;
        self.current_source = Some(frame);
    }

    fn update_scaled_frame(
        &mut self,
        frame: &ffmpeg::frame::Video,
        pts_secs: f64,
        target_size: Option<(u32, u32)>,
    ) -> Result<()> {
        let (out_w, out_h) = target_size.unwrap_or((self.width, self.height));

        if self.current_frame.is_some()
            && (self.scaled_pts_secs - pts_secs).abs() < 1e-9
            && self.current_size == Some((out_w, out_h))
        {
            return Ok(());
        }

        if frame.format() != self.source_format {
            self.source_format = frame.format();
            self.scalers.clear();
        }
        let spec = ColorspaceSpec::effective(
            ColorspaceSpec::from_frame(frame),
            self.color_matrix_override,
        );
        let scaler = self.scaler_for(out_w, out_h, spec)?;
        let mut rgba = ffmpeg::frame::Video::new(Pixel::RGBA, out_w, out_h);
        scaler.run(frame, &mut rgba)?;
        self.current_pts_secs = pts_secs;
        self.current_size = Some((out_w, out_h));
        let packed = Arc::new(hf_roundtrip_frame(&rgba, out_w, out_h));
        if let Some(dir) = opencat_core::env::value("OC_DUMP_VIDEO") {
            let _ = std::fs::create_dir_all(&dir);
            let name = format!("{:.4}_{}x{}.rgba", pts_secs, out_w, out_h);
            let _ = std::fs::write(std::path::Path::new(&dir).join(name), packed.as_slice());
        }
        self.current_frame = Some(packed);
        self.scaled_pts_secs = pts_secs;
        Ok(())
    }

    fn scaler_for(
        &mut self,
        out_w: u32,
        out_h: u32,
        spec: ColorspaceSpec,
    ) -> Result<&mut YuvRgbScaler> {
        if let Some(idx) = self
            .scalers
            .iter()
            .position(|(key, _)| *key == (out_w, out_h, spec))
        {
            if idx + 1 != self.scalers.len() {
                let entry = self.scalers.remove(idx).expect("index validated above");
                self.scalers.push_back(entry);
            }
        } else {
            let scaler = YuvRgbScaler::new(
                self.source_format,
                self.width,
                self.height,
                out_w,
                out_h,
                ScalingFlags::BILINEAR | ScalingFlags::ACCURATE_RND,
                spec,
            )?;
            if self.scalers.len() >= MAX_SCALERS_PER_DECODER {
                self.scalers.pop_front();
            }
            self.scalers.push_back(((out_w, out_h, spec), scaler));
        }
        Ok(&mut self.scalers.back_mut().expect("scaler just pushed").1)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ColorspaceSpec {
    Default,
    BT709 { full_range: bool },
}

impl ColorspaceSpec {
    fn from_frame(frame: &frame::Video) -> Self {
        use ffmpeg::color::{Range, Space};
        match frame.color_space() {
            Space::BT709 => ColorspaceSpec::BT709 {
                full_range: frame.color_range() == Range::JPEG,
            },
            _ => ColorspaceSpec::Default,
        }
    }

    fn from_codec(decoder: &ffmpeg::decoder::Video) -> Self {
        use ffmpeg::color::{Range, Space};
        match decoder.color_space() {
            Space::BT709 => ColorspaceSpec::BT709 {
                full_range: decoder.color_range() == Range::JPEG,
            },
            _ => ColorspaceSpec::Default,
        }
    }

    fn effective(
        declared: ColorspaceSpec,
        override_matrix: Option<opencat_core::media::VideoColorMatrix>,
    ) -> Self {
        match override_matrix {
            Some(opencat_core::media::VideoColorMatrix::Bt601) => ColorspaceSpec::Default,
            Some(opencat_core::media::VideoColorMatrix::Bt709) => ColorspaceSpec::BT709 {
                full_range: matches!(declared, ColorspaceSpec::BT709 { full_range: true }),
            },
            None => declared,
        }
    }
}

struct YuvRgbScaler {
    ptr: *mut ffmpeg::sys::SwsContext,
    gbrap: Vec<u8>,
}

unsafe impl Send for YuvRgbScaler {}

impl YuvRgbScaler {
    fn new(
        src_format: Pixel,
        src_w: u32,
        src_h: u32,
        dst_w: u32,
        dst_h: u32,
        flags: ScalingFlags,
        spec: ColorspaceSpec,
    ) -> Result<Self> {
        use ffmpeg::sys;
        unsafe {
            let src_fmt: sys::AVPixelFormat = src_format.into();
            let ptr = sys::sws_getContext(
                src_w as std::os::raw::c_int,
                src_h as std::os::raw::c_int,
                src_fmt,
                dst_w as std::os::raw::c_int,
                dst_h as std::os::raw::c_int,
                sys::AVPixelFormat::AV_PIX_FMT_GBRAP,
                flags.bits() as std::os::raw::c_int,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            if ptr.is_null() {
                return Err(anyhow!("sws_getContext failed"));
            }
            if let ColorspaceSpec::BT709 { full_range } = spec {
                sys::sws_setColorspaceDetails(
                    ptr,
                    sys::sws_getCoefficients(sys::SWS_CS_ITU709),
                    i32::from(full_range),
                    sys::sws_getCoefficients(sys::SWS_CS_DEFAULT),
                    0, // GBRAP destination is always full range
                    0,
                    1 << 16, // contrast/saturation are 16.16 fixed point; 1<<16 == 1.0
                    1 << 16,
                );
            }
            let rc = sys::sws_init_context(ptr, std::ptr::null_mut(), std::ptr::null_mut());
            if rc < 0 {
                sys::sws_freeContext(ptr);
                return Err(anyhow!("sws_init_context failed: {rc}"));
            }
            Ok(Self {
                ptr,
                gbrap: Vec::new(),
            })
        }
    }

    fn run(&mut self, input: &frame::Video, output: &mut frame::Video) -> Result<()> {
        unsafe {
            let w = (*output.as_mut_ptr()).width as usize;
            let h = (*output.as_mut_ptr()).height as usize;
            if self.gbrap.len() < w * h * 4 {
                self.gbrap.resize(w * h * 4, 0);
            }
            let mut dst_data: [*mut u8; 4] = [std::ptr::null_mut(); 4];
            let mut dst_stride: [std::os::raw::c_int; 4] = [0; 4];
            for i in 0..4 {
                dst_data[i] = self.gbrap.as_mut_ptr().add(i * w * h);
                dst_stride[i] = w as std::os::raw::c_int;
            }
            let rc = ffmpeg::sys::sws_scale(
                self.ptr,
                (*input.as_ptr()).data.as_ptr() as *const *const _,
                (*input.as_ptr()).linesize.as_ptr() as *const _,
                0,
                input.height() as std::os::raw::c_int,
                dst_data.as_ptr(),
                dst_stride.as_ptr(),
            );
            if rc < 0 {
                return Err(anyhow!("sws_scale failed: {rc}"));
            }
            let out_data = (*output.as_mut_ptr()).data[0];
            let out_stride = (*output.as_mut_ptr()).linesize[0] as usize;
            let gp = self.gbrap.as_ptr();
            let bp = gp.add(w * h);
            let rp = bp.add(w * h);
            let ap = rp.add(w * h);
            for y in 0..h {
                let row = out_data.add(y * out_stride);
                let src = y * w;
                for x in 0..w {
                    let o = x * 4;
                    row.add(o).write_unaligned(*rp.add(src + x));
                    row.add(o + 1).write_unaligned(*gp.add(src + x));
                    row.add(o + 2).write_unaligned(*bp.add(src + x));
                    row.add(o + 3).write_unaligned(*ap.add(src + x));
                }
            }
        }
        Ok(())
    }
}

impl Drop for YuvRgbScaler {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { ffmpeg::sys::sws_freeContext(self.ptr) };
            self.ptr = std::ptr::null_mut();
        }
    }
}

static DECODE_CACHE_OPENS: AtomicU64 = AtomicU64::new(0);
static DECODE_CACHE_REOPENS: AtomicU64 = AtomicU64::new(0);
static DECODE_CACHE_EVICTIONS: AtomicU64 = AtomicU64::new(0);

pub fn log_decode_cache_stats() {
    if !opencat_core::env::is("OC_VIDEO_DECODER_STATS", "1") {
        return;
    }
    eprintln!(
        "[decode-cache] opens={} reopens={} evictions={}",
        DECODE_CACHE_OPENS.load(Ordering::Relaxed),
        DECODE_CACHE_REOPENS.load(Ordering::Relaxed),
        DECODE_CACHE_EVICTIONS.load(Ordering::Relaxed),
    );
}

pub struct VideoDecodeCache {
    decoders: HashMap<PathBuf, VecDeque<VideoDecoder>>,
    max_lanes_per_asset: usize,
    max_assets: usize,
    last_used: HashMap<PathBuf, u64>,
    use_counter: u64,
    color_matrix_overrides: HashMap<PathBuf, opencat_core::media::VideoColorMatrix>,
}

impl VideoDecodeCache {
    pub fn new() -> Self {
        Self::with_budget(4, 0)
    }

    pub fn with_budget(max_lanes_per_asset: usize, max_assets: usize) -> Self {
        Self {
            decoders: HashMap::new(),
            max_lanes_per_asset: max_lanes_per_asset.max(1),
            max_assets,
            last_used: HashMap::new(),
            use_counter: 0,
            color_matrix_overrides: HashMap::new(),
        }
    }

    pub fn set_color_matrix_override(
        &mut self,
        path: &Path,
        matrix: opencat_core::media::VideoColorMatrix,
    ) {
        if self.color_matrix_overrides.get(path) == Some(&matrix) {
            return;
        }
        self.color_matrix_overrides
            .insert(path.to_path_buf(), matrix);
        self.decoders.remove(path);
        self.last_used.remove(path);
    }

    fn override_for(&self, path: &Path) -> Option<opencat_core::media::VideoColorMatrix> {
        self.color_matrix_overrides.get(path).copied()
    }

    pub fn get_frame(
        &mut self,
        path: &Path,
        target_time_secs: f64,
        quality: crate::media::VideoPreviewQuality,
        target_size: Option<(u32, u32)>,
    ) -> Result<Arc<Vec<u8>>> {
        let path_buf = path.to_path_buf();
        let override_matrix = self.override_for(path);
        self.use_counter += 1;
        let stamp = self.use_counter;
        let reopens_after_evict = self.last_used.contains_key(path)
            && self.decoders.get(path).is_none_or(|d| d.is_empty());
        let decoders = self.decoders.entry(path_buf.clone()).or_default();
        let cursors: Vec<_> = decoders.iter().map(VideoDecoder::cursor).collect();
        let selection = select_decoder_lane(
            &cursors,
            target_time_secs,
            quality,
            self.max_lanes_per_asset,
        );

        let mut decoder = match selection {
            DecoderLaneSelection::Reuse(index) => {
                let lane = decoders
                    .remove(index)
                    .expect("selected decoder lane should exist");
                if lane.color_matrix_override == override_matrix {
                    lane
                } else {
                    DECODE_CACHE_OPENS.fetch_add(1, Ordering::Relaxed);
                    VideoDecoder::open_with_matrix(path, override_matrix)?
                }
            }
            DecoderLaneSelection::OpenNew => {
                DECODE_CACHE_OPENS.fetch_add(1, Ordering::Relaxed);
                if reopens_after_evict {
                    DECODE_CACHE_REOPENS.fetch_add(1, Ordering::Relaxed);
                }
                VideoDecoder::open_with_matrix(path, override_matrix)?
            }
        };

        let frame = decoder.get_frame_at_time(target_time_secs, quality, target_size)?;
        decoders.push_back(decoder);
        self.last_used.insert(path_buf, stamp);
        self.evict_over_budget(Some(path));
        Ok(frame)
    }

    pub fn info(&mut self, path: &Path) -> Result<VideoInfo> {
        self.use_counter += 1;
        let stamp = self.use_counter;
        if !self.decoders.contains_key(path) {
            let decoder = VideoDecoder::open_with_matrix(path, self.override_for(path))?;
            DECODE_CACHE_OPENS.fetch_add(1, Ordering::Relaxed);
            if self.last_used.contains_key(path) {
                DECODE_CACHE_REOPENS.fetch_add(1, Ordering::Relaxed);
            }
            let mut lanes = VecDeque::new();
            lanes.push_back(decoder);
            self.decoders.insert(path.to_path_buf(), lanes);
        }
        let info = Ok(self
            .decoders
            .get(path)
            .expect("video decoder should exist")
            .front()
            .expect("video decoder lane should exist")
            .info());
        self.last_used.insert(path.to_path_buf(), stamp);
        self.evict_over_budget(Some(path));
        info
    }

    fn evict_over_budget(&mut self, keep: Option<&Path>) {
        if self.max_assets == 0 || self.decoders.len() <= self.max_assets {
            return;
        }
        let mut order: Vec<(u64, PathBuf)> = self
            .decoders
            .keys()
            .map(|k| (self.last_used.get(k).copied().unwrap_or(0), k.clone()))
            .collect();
        order.sort_unstable();
        let mut excess = self.decoders.len() - self.max_assets;
        for (_, victim) in order {
            if excess == 0 {
                break;
            }
            if Some(victim.as_path()) == keep {
                continue;
            }
            if self.decoders.remove(&victim).is_some() {
                DECODE_CACHE_EVICTIONS.fetch_add(1, Ordering::Relaxed);
                excess -= 1;
            }
        }
    }
}

impl Default for VideoDecodeCache {
    fn default() -> Self {
        Self::new()
    }
}

fn collect_video_keyframe_pts_us(
    input: &mut format::context::Input,
    stream_index: usize,
    time_base: ffmpeg::util::rational::Rational,
) -> Result<Vec<u64>> {
    let mut keyframes = Vec::new();

    for (stream, packet) in input.packets() {
        if stream.index() != stream_index || !packet.is_key() {
            continue;
        }

        let pts = packet.pts().or_else(|| packet.dts()).unwrap_or(0);
        let pts_secs = pts as f64 * time_base.numerator() as f64 / time_base.denominator() as f64;
        let pts_us = (pts_secs.max(0.0) * 1_000_000.0).round() as u64;
        if keyframes
            .last()
            .is_none_or(|last| pts_us.saturating_sub(*last) > 1)
        {
            keyframes.push(pts_us);
        }
    }

    if keyframes.is_empty() {
        keyframes.push(0);
    }

    Ok(keyframes)
}

pub fn decode_audio_to_f32_stereo(path: &Path, target_rate: u32) -> Result<AudioTrack> {
    ffmpeg::init()?;

    let mut input = format::input(path)
        .with_context(|| format!("failed to open audio source: {}", path.display()))?;
    let stream = input
        .streams()
        .best(ffmpeg::media::Type::Audio)
        .ok_or_else(|| anyhow!("no audio stream in {}", path.display()))?;
    let stream_index = stream.index();

    let mut codec_ctx = codec::context::Context::from_parameters(stream.parameters())?;
    let decode_threads = crate::render::charter::decode_threads();
    if decode_threads > 1 {
        codec_ctx.set_threading(Config {
            kind: Type::Frame,
            count: decode_threads,
        });
    }
    let mut decoder = codec_ctx.decoder().audio()?;

    let src_layout = if decoder.channel_layout().is_empty() {
        ChannelLayout::default(decoder.channels() as i32)
    } else {
        decoder.channel_layout()
    };
    let mut resampler = ResamplingContext::get(
        decoder.format(),
        src_layout,
        decoder.rate(),
        Sample::F32(SampleType::Packed),
        ChannelLayout::STEREO,
        target_rate,
    )?;

    let mut samples = Vec::new();
    for (packet_stream, packet) in input.packets() {
        if packet_stream.index() != stream_index {
            continue;
        }

        decoder.send_packet(&packet)?;
        drain_audio_frames(&mut decoder, &mut resampler, &mut samples)?;
    }

    decoder.send_eof()?;
    drain_audio_frames(&mut decoder, &mut resampler, &mut samples)?;

    loop {
        let mut converted = frame::Audio::empty();
        match resampler.flush(&mut converted) {
            Ok(Some(_)) => append_packed_stereo_samples(&converted, &mut samples),
            Ok(None) => break,
            Err(ffmpeg::Error::OutputChanged) => break,
            Err(err) => return Err(err.into()),
        }
    }

    Ok(AudioTrack::new(target_rate, 2, samples))
}

fn drain_audio_frames(
    decoder: &mut ffmpeg::decoder::Audio,
    resampler: &mut ResamplingContext,
    output: &mut Vec<f32>,
) -> Result<()> {
    let mut decoded = frame::Audio::empty();
    while decoder.receive_frame(&mut decoded).is_ok() {
        let mut converted = frame::Audio::empty();
        resampler.run(&decoded, &mut converted)?;
        append_packed_stereo_samples(&converted, output);
    }
    Ok(())
}

fn append_packed_stereo_samples(frame: &frame::Audio, output: &mut Vec<f32>) {
    if frame.samples() == 0 {
        return;
    }

    match frame.format() {
        Sample::F32(SampleType::Packed) => {
            for &(left, right) in frame.plane::<(f32, f32)>(0) {
                output.push(left);
                output.push(right);
            }
        }
        other => {
            panic!("expected packed f32 stereo audio, got {:?}", other);
        }
    }
}

fn floor_advance(target_micros: i64, ahead_pts_secs: f64) -> bool {
    let ahead_micros = (ahead_pts_secs * 1_000_000.0).round() as i64;
    ahead_micros <= target_micros
}

fn hf_extract_roundtrip(
    y_plane: &[u8],
    u_plane: &[u8],
    v_plane: &[u8],
    packed: &mut [u8],
    width: u32,
    height: u32,
) {
    let w = width as usize;
    let h = height as usize;
    let cw = w.div_ceil(2);
    for yy in 0..h {
        let crow = (yy / 2) * cw;
        for xx in 0..w {
            let i = (yy * w + xx) * 4;
            let yv = y_plane[yy * w + xx] as f32;
            let cb = u_plane[crow + xx / 2] as f32 - 128.0;
            let cr = v_plane[crow + xx / 2] as f32 - 128.0;
            packed[i] = (yv + 1.402 * cr).round().clamp(0.0, 255.0) as u8;
            packed[i + 1] = (yv - 0.344136 * cb - 0.714136 * cr)
                .round()
                .clamp(0.0, 255.0) as u8;
            packed[i + 2] = (yv + 1.772 * cb).round().clamp(0.0, 255.0) as u8;
        }
    }
}

fn pack_rgba(frame: &ffmpeg::frame::Video, width: u32, height: u32) -> Vec<u8> {
    let stride = frame.stride(0);
    let row_bytes = width as usize * 4;
    let mut packed = Vec::with_capacity(row_bytes * height as usize);
    for y in 0..height as usize {
        let start = y * stride;
        packed.extend_from_slice(&frame.data(0)[start..start + row_bytes]);
    }
    packed
}

fn hf_env_flag(name: &'static str) -> bool {
    opencat_core::env::is(name, "1")
}

fn hf_yuv420_forward(
    frame: &ffmpeg::frame::Video,
    w: usize,
    h: usize,
) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    use ffmpeg::sys;
    let cw = w.div_ceil(2);
    let ch = h.div_ceil(2);
    let mut y_plane = vec![0u8; w * h];
    let mut u_plane = vec![0u8; cw * ch];
    let mut v_plane = vec![0u8; cw * ch];
    unsafe {
        let src_fmt: sys::AVPixelFormat = Pixel::RGBA.into();
        let dst_fmt: sys::AVPixelFormat = Pixel::YUV420P.into();
        let ctx = sys::sws_getContext(
            w as std::os::raw::c_int,
            h as std::os::raw::c_int,
            src_fmt,
            w as std::os::raw::c_int,
            h as std::os::raw::c_int,
            dst_fmt,
            sys::SwsFlags::SWS_POINT as std::os::raw::c_int,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        if ctx.is_null() {
            panic!("hf sws_getContext failed");
        }
        let rc = sys::sws_setColorspaceDetails(
            ctx,
            sys::sws_getCoefficients(sys::SWS_CS_ITU601),
            0,
            sys::sws_getCoefficients(sys::SWS_CS_ITU601),
            1,
            0,
            1 << 16,
            1 << 16,
        );
        if rc < 0 {
            sys::sws_freeContext(ctx);
            panic!("hf sws_setColorspaceDetails failed: {rc}");
        }
        let rc = sys::sws_init_context(ctx, std::ptr::null_mut(), std::ptr::null_mut());
        if rc < 0 {
            sys::sws_freeContext(ctx);
            panic!("hf sws_init_context failed: {rc}");
        }
        let src_data = [frame.data(0).as_ptr()];
        let src_stride = [frame.stride(0) as std::os::raw::c_int];
        let dst_data = [y_plane.as_mut_ptr(), u_plane.as_mut_ptr(), v_plane.as_mut_ptr()];
        let dst_stride = [
            w as std::os::raw::c_int,
            cw as std::os::raw::c_int,
            cw as std::os::raw::c_int,
        ];
        let rc = sys::sws_scale(
            ctx,
            src_data.as_ptr(),
            src_stride.as_ptr(),
            0,
            h as std::os::raw::c_int,
            dst_data.as_ptr(),
            dst_stride.as_ptr(),
        );
        sys::sws_freeContext(ctx);
        if rc < 0 {
            panic!("hf sws_scale failed: {rc}");
        }
    }
    (y_plane, u_plane, v_plane)
}

fn hf_roundtrip_frame(frame: &ffmpeg::frame::Video, width: u32, height: u32) -> Vec<u8> {
    if hf_env_flag("OC_SKIP_VIDEO_ROUNDTRIP") {
        return pack_rgba(frame, width, height);
    }
    let w = width as usize;
    let h = height as usize;
    let (y_plane, u_plane, v_plane) = hf_yuv420_forward(frame, w, h);
    if hf_env_flag("OC_VIDEO_ROUNDTRIP_SCALAR") {
        let mut packed = pack_rgba(frame, width, height);
        hf_extract_roundtrip(
            &y_plane,
            &u_plane,
            &v_plane,
            &mut packed,
            width,
            height,
        );
        return packed;
    }
    let mut out = vec![0u8; w * h * 4];
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            unsafe {
                hf_simd::hf_extract_roundtrip_packed_avx2(
                    &y_plane,
                    &u_plane,
                    &v_plane,
                    frame.data(0),
                    frame.stride(0),
                    w,
                    h,
                    &mut out,
                );
            }
            return out;
        }
    }
    hf_simd::hf_extract_roundtrip_packed(
        &y_plane,
        &u_plane,
        &v_plane,
        frame.data(0),
        frame.stride(0),
        w,
        h,
        &mut out,
    );
    out
}

mod hf_simd {
    use std::simd::num::{SimdFloat, SimdUint};
    use std::simd::{Simd, StdFloat, simd_swizzle};

    type F = Simd<f32, 8>;
    type U = Simd<u32, 8>;

    #[inline(always)]
    fn rc(x: f32) -> u8 {
        x.round().clamp(0.0, 255.0) as u8
    }

    #[inline]
    #[allow(clippy::too_many_arguments)]
    fn scalar_block(
        y_plane: &[u8],
        u_plane: &[u8],
        v_plane: &[u8],
        src: &[u8],
        stride: usize,
        w: usize,
        h: usize,
        x0: usize,
        y0: usize,
        out: &mut [u8],
    ) {
        let cw = w.div_ceil(2);
        let ci = (y0 / 2) * cw + x0 / 2;
        let cb = u_plane[ci] as f32 - 128.0;
        let cr = v_plane[ci] as f32 - 128.0;
        for dy in 0..2usize {
            let yy = y0 + dy;
            if yy >= h {
                break;
            }
            for dx in 0..2usize {
                let xx = x0 + dx;
                if xx >= w {
                    continue;
                }
                let i = yy * stride + xx * 4;
                let oi = (yy * w + xx) * 4;
                let yv = y_plane[yy * w + xx] as f32;
                out[oi] = rc(yv + 1.402 * cr);
                out[oi + 1] = rc(yv - 0.344136 * cb - 0.714136 * cr);
                out[oi + 2] = rc(yv + 1.772 * cb);
                out[oi + 3] = src[i + 3];
            }
        }
    }

    #[inline(always)]
    fn rounds(x: F) -> U {
        let c = x.simd_max(Simd::splat(0.0)).simd_min(Simd::splat(255.0));
        unsafe { c.round().to_int_unchecked::<u32>() }
    }

    #[inline(always)]
    fn recon(y: U, u: U, v: U) -> (U, U, U) {
        let yv = y.cast::<f32>();
        let cb = u.cast::<f32>() - Simd::splat(128.0);
        let cr = v.cast::<f32>() - Simd::splat(128.0);
        (
            rounds(yv + Simd::splat(1.402) * cr),
            rounds((yv - Simd::splat(0.344136) * cb) - Simd::splat(0.714136) * cr),
            rounds(yv + Simd::splat(1.772) * cb),
        )
    }

    macro_rules! ch {
        ($b:expr, $o:expr) => {
            simd_swizzle!(
                $b,
                $b,
                [$o, $o + 8, $o + 16, $o + 24, $o + 32, $o + 40, $o + 48, $o + 56]
            )
        };
    }

    #[inline(always)]
    fn pack_pairs(a: Simd<u8, 8>, b: Simd<u8, 8>) -> Simd<u8, 16> {
        simd_swizzle!(a, b, [0, 8, 1, 9, 2, 10, 3, 11, 4, 12, 5, 13, 6, 14, 7, 15])
    }

    #[inline(always)]
    fn pack_quads(a: Simd<u8, 16>, b: Simd<u8, 16>) -> Simd<u8, 32> {
        simd_swizzle!(
            a,
            b,
            [
                0, 1, 16, 17, 2, 3, 18, 19, 4, 5, 20, 21, 6, 7, 22, 23, 8, 9, 24, 25, 10, 11, 26, 27, 12, 13, 28, 29,
                14, 15, 30, 31
            ]
        )
    }

    #[inline(always)]
    fn pack_rows(a: Simd<u8, 32>, b: Simd<u8, 32>) -> Simd<u8, 64> {
        simd_swizzle!(
            a,
            b,
            [
                0, 1, 2, 3, 32, 33, 34, 35, 4, 5, 6, 7, 36, 37, 38, 39, 8, 9, 10, 11, 40, 41, 42, 43, 12, 13, 14, 15,
                44, 45, 46, 47, 16, 17, 18, 19, 48, 49, 50, 51, 20, 21, 22, 23, 52, 53, 54, 55, 24, 25, 26, 27, 56, 57,
                58, 59, 28, 29, 30, 31, 60, 61, 62, 63
            ]
        )
    }

    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn blocks8(
        y_plane: &[u8],
        u_plane: &[u8],
        v_plane: &[u8],
        src: &[u8],
        stride: usize,
        w: usize,
        x0: usize,
        y0: usize,
        out: &mut [u8],
    ) {
        let bytes0: Simd<u8, 64> = Simd::from_slice(&src[y0 * stride + x0 * 4..][..64]);
        let bytes1: Simd<u8, 64> = Simd::from_slice(&src[(y0 + 1) * stride + x0 * 4..][..64]);

        let n8 = |v: U| v.cast::<u8>();

        let yr0: Simd<u8, 16> = Simd::from_slice(&y_plane[y0 * w + x0..][..16]);
        let yr1: Simd<u8, 16> = Simd::from_slice(&y_plane[(y0 + 1) * w + x0..][..16]);
        let cw = w.div_ceil(2);
        let ci = (y0 / 2) * cw + x0 / 2;
        let u: U = Simd::from_slice(&u_plane[ci..][..8]).cast::<u32>();
        let v: U = Simd::from_slice(&v_plane[ci..][..8]).cast::<u32>();

        let y00: U = simd_swizzle!(yr0, yr0, [0, 2, 4, 6, 8, 10, 12, 14]).cast::<u32>();
        let y01: U = simd_swizzle!(yr0, yr0, [1, 3, 5, 7, 9, 11, 13, 15]).cast::<u32>();
        let y10: U = simd_swizzle!(yr1, yr1, [0, 2, 4, 6, 8, 10, 12, 14]).cast::<u32>();
        let y11: U = simd_swizzle!(yr1, yr1, [1, 3, 5, 7, 9, 11, 13, 15]).cast::<u32>();

        let (r0e, g0e, b0e) = recon(y00, u, v);
        let (r0o, g0o, b0o) = recon(y01, u, v);
        let (r1e, g1e, b1e) = recon(y10, u, v);
        let (r1o, g1o, b1o) = recon(y11, u, v);

        let ev0 = pack_quads(
            pack_pairs(n8(r0e), n8(g0e)),
            pack_pairs(n8(b0e), ch!(bytes0, 3)),
        );
        let od0 = pack_quads(
            pack_pairs(n8(r0o), n8(g0o)),
            pack_pairs(n8(b0o), ch!(bytes0, 7)),
        );
        let ev1 = pack_quads(
            pack_pairs(n8(r1e), n8(g1e)),
            pack_pairs(n8(b1e), ch!(bytes1, 3)),
        );
        let od1 = pack_quads(
            pack_pairs(n8(r1o), n8(g1o)),
            pack_pairs(n8(b1o), ch!(bytes1, 7)),
        );

        let row0 = pack_rows(ev0, od0);
        let row1 = pack_rows(ev1, od1);
        let ob0 = y0 * w * 4 + x0 * 4;
        let ob1 = (y0 + 1) * w * 4 + x0 * 4;
        out[ob0..ob0 + 64].copy_from_slice(&row0.to_array());
        out[ob1..ob1 + 64].copy_from_slice(&row1.to_array());
    }

    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn roundtrip_inner(
        y_plane: &[u8],
        u_plane: &[u8],
        v_plane: &[u8],
        src: &[u8],
        stride: usize,
        w: usize,
        h: usize,
        out: &mut [u8],
    ) {
        for y0 in (0..h).step_by(2) {
            if y0 + 1 < h {
                let full_groups = w / 16;
                for g in 0..full_groups {
                    blocks8(y_plane, u_plane, v_plane, src, stride, w, g * 16, y0, out);
                }
                let mut x0 = full_groups * 16;
                while x0 < w {
                    scalar_block(y_plane, u_plane, v_plane, src, stride, w, h, x0, y0, out);
                    x0 += 2;
                }
            } else {
                let mut x0 = 0;
                while x0 < w {
                    scalar_block(y_plane, u_plane, v_plane, src, stride, w, h, x0, y0, out);
                    x0 += 2;
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn hf_extract_roundtrip_packed(
        y_plane: &[u8],
        u_plane: &[u8],
        v_plane: &[u8],
        src: &[u8],
        stride: usize,
        w: usize,
        h: usize,
        out: &mut [u8],
    ) {
        roundtrip_inner(y_plane, u_plane, v_plane, src, stride, w, h, out);
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    pub unsafe fn hf_extract_roundtrip_packed_avx2(
        y_plane: &[u8],
        u_plane: &[u8],
        v_plane: &[u8],
        src: &[u8],
        stride: usize,
        w: usize,
        h: usize,
        out: &mut [u8],
    ) {
        roundtrip_inner(y_plane, u_plane, v_plane, src, stride, w, h, out);
    }
}

fn pixel_format_has_alpha(format: Pixel) -> bool {
    let Some(desc) = format.descriptor() else {
        return false;
    };
    unsafe { (*desc.as_ptr()).flags & ffmpeg::sys::AV_PIX_FMT_FLAG_ALPHA as u64 != 0 }
}
