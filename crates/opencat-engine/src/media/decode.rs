use std::collections::HashMap;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Maximum number of distinct sws scaling contexts kept per decoder. Together
/// with `quantize_target_size` (16px buckets) this keeps memory bounded even
/// when target sizes drift over an animation.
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
        scaling::{context::Context as ScalingContext, flag::Flags as ScalingFlags},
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
    /// Source pixel format carries an alpha plane. Sources without one decode
    /// to RGBA with alpha == 255 on every pixel, so callers may treat the
    /// straight RGBA bytes as premultiplied without changing any byte.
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
    /// Author-asserted YUV→RGB matrix (`data-color-matrix`). Stream metadata
    /// is unreliable for capture-tool encodes (BT.601 data tagged BT.709), so
    /// when present this wins over the frame/codec-declared colorspace.
    color_matrix_override: Option<opencat_core::media::VideoColorMatrix>,
    current_pts_secs: f64,
    /// Previous request target. Frame-display semantics show the last source
    /// frame whose pts is <= target, so a forward-moving target occasionally
    /// needs one extra decoded frame; see `receive_until`.
    last_target_secs: f64,
    /// The DecodedFrame one after `current_source` (the next source frame in
    /// presentation order). Held so the next display frame is already decoded
    /// and the switch is exact under floor semantics.
    ahead_source: Option<ffmpeg::frame::Video>,
    ahead_pts_secs: f64,
    current_size: Option<(u32, u32)>,
    current_frame: Option<Arc<Vec<u8>>>,
    /// Last decoded source frame (pre-scale). Kept so that a same-time-but-
    /// different-size request can re-run sws without re-decoding.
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

        let input = format::input(path)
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
                ..Default::default()
            });
        }
        // WebM 的 VP8/VP9 透明通道走 BlockAdditional 旁路（容器标 `alpha_mode=1`），
        // ffmpeg 原生解码器丢弃它；libvpx 解码器才出 yuva420p。
        let alpha_decoder = (stream.metadata().get("alpha_mode") == Some("1"))
            .then(|| match codec_ctx.id() {
                codec::Id::VP9 => Some("libvpx-vp9"),
                codec::Id::VP8 => Some("libvpx"),
                _ => None,
            })
            .flatten()
            .and_then(ffmpeg::decoder::find_by_name);
        let has_alpha_plane = alpha_decoder.is_some();
        let decoder = match alpha_decoder {
            Some(codec) => codec_ctx.decoder().open_as(codec)?.video()?,
            None => codec_ctx.decoder().video()?,
        };

        let width = decoder.width();
        let height = decoder.height();
        let duration_secs = stream
            .duration()
            .checked_mul(time_base.numerator() as i64)
            .map(|duration_ticks| duration_ticks as f64 / time_base.denominator() as f64);
        let keyframe_pts_us = collect_video_keyframe_pts_us(path, stream_index, time_base)?;
        let source_format = if has_alpha_plane {
            Pixel::YUVA420P
        } else {
            decoder.format()
        };
        // The initial context is built with the effective matrix (author
        // override when present, else the stream's declared one) so the very
        // first frame already converts correctly (per-frame specs that
        // disagree with this fall back to the key-mismatch rebuild in
        // `scaler_for`). AVCodecContext colorspace is populated from the
        // container metadata by the demuxer/parser before the first decode.
        let initial_spec =
            ColorspaceSpec::effective(ColorspaceSpec::from_codec(&decoder), color_matrix_override);
        let mut scalers = VecDeque::with_capacity(MAX_SCALERS_PER_DECODER);
        scalers.push_back((
            (width, height, initial_spec),
            YuvRgbScaler::new(
                source_format,
                width,
                height,
                Pixel::RGBA,
                width,
                height,
                ScalingFlags::BILINEAR,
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

        // Same request time, different size: re-scale the cached source frame
        // in place (no decode work). This is the common path when a video is
        // shown at multiple sizes in the same composition frame, or when a
        // preceding path decoded the frame at source resolution.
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

        // Target inside the currently displayed frame's interval
        // [current_pts, next_pts): the floor frame is the current one, so
        // advance by decoding (or not) rather than seeking.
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
        self.last_target_secs = f64::NEG_INFINITY;
        self.current_size = None;
        self.current_frame = None;
        self.current_source = None;
        self.ahead_source = None;
        self.ahead_pts_secs = -1.0;
        self.eof = false;
        Ok(())
    }

    /// Bring `current_source` to the display frame for `target_secs` under
    /// browser `<video>` semantics: the last source frame whose pts is
    /// <= target. `should_seek` has already been applied by the caller, so
    /// either `current_source` is `None` (fresh/after seek) or its pts is
    /// <= target.
    ///
    /// Core expresses media time in microseconds, so `target_secs` arrives
    /// microsecond-quantized (clip-local 1/3 s → 0.333333) while source pts are
    /// exact rationals (8/24 s → 0.333333333…). A raw f64 floor would then drop
    /// back to the *previous* source frame at a nominal boundary; comparing both
    /// in the same microsecond unit keeps the exact boundary on the frame the
    /// browser shows.
    ///
    /// Invariant on return: `current_pts_secs` = floor(target); when
    /// `ahead_source` is present it is the immediate successor frame
    /// (`ahead_pts_secs > current_pts_secs`).
    fn decode_forward(&mut self, target_secs: f64, target_size: Option<(u32, u32)>) -> Result<()> {
        let target_micros = (target_secs * 1_000_000.0).round() as i64;
        // Rebuild from scratch when there is no current frame.
        if self.current_source.is_none() {
            let Some(first) = self.decode_next_frame()? else {
                return Ok(()); // stream empty
            };
            let pts = self.frame_pts_secs(&first);
            // Target at/before the first frame clamps to it; otherwise this is
            // the starting point and the loop below advances to the floor.
            self.set_current_source(first, pts);
            self.last_target_secs = target_secs;
        }

        loop {
            let ahead_ok =
                self.ahead_source.is_some() && self.ahead_pts_secs > self.current_pts_secs;
            if !ahead_ok {
                // Drain the decoder even after packet exhaustion: a
                // frame-threaded decoder can still hold frames that were not
                // delivered when its packets ran out. `decode_next_frame`
                // returns `None` only once the stream is truly drained.
                match self.decode_next_frame()? {
                    Some(frame) => {
                        let pts = self.frame_pts_secs(&frame);
                        if pts > self.current_pts_secs + 1e-9 {
                            self.ahead_source = Some(frame);
                            self.ahead_pts_secs = pts;
                        }
                        // Otherwise a duplicate/reordered frame: ignore and
                        // read further.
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
                // The successor's interval still contains the target: advance.
                let frame = self.ahead_source.take().expect("ahead confirmed present");
                let pts = self.ahead_pts_secs;
                self.ahead_source = None;
                self.ahead_pts_secs = -1.0;
                self.set_current_source(frame, pts);
                self.last_target_secs = target_secs;
                continue;
            }

            // The successor starts after the target: the current frame floors
            // it. Refresh the scaled output in case only the size changed.
            if let Some(source) = self.current_source.clone() {
                self.update_scaled_frame(&source, self.current_pts_secs, target_size)?;
            }
            self.last_target_secs = target_secs;
            return Ok(());
        }
    }

    /// Decode the next source frame in presentation order, reading packets as
    /// needed. Returns `None` once the stream is fully drained.
    fn decode_next_frame(&mut self) -> Result<Option<ffmpeg::frame::Video>> {
        let mut frame = ffmpeg::frame::Video::empty();
        loop {
            if self.decoder.receive_frame(&mut frame).is_ok() {
                // OC_DUMP_YUV=<dir>: dump the decoder's raw luma plane so the
                // decode stage can be compared against ffmpeg's own decode.
                if let Ok(dir) = std::env::var("OC_DUMP_YUV") {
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
                // Packets already drained and no more frames buffered.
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
                // OC_LOG_PACKETS=1: trace demuxer output to compare against
                // ffmpeg's own packet listing for the same file.
                if std::env::var("OC_LOG_PACKETS").is_ok() {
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

        // libvpx 的 alpha 解码直到出帧才报 yuva420p（参数里仍是 yuv420p）：
        // 源格式跟随实际帧，旧缩放器作废。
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
        // 参考渲染链（Chrome + hyperframes 帧提取）的素材每一帧都经过
        // BT.601 full-range yuv420p 的往返（SDR_JPEG_AS_BT601_FULL_RANGE_FILTER
        // + JPEG 编解码）。高频内容（颗粒噪声）的差异由 4:2:0 色度量化主导，
        // JPEG q2 的有损小一个量级，这里只复刻色彩往返。
        let packed = Arc::new(hf_roundtrip_frame(&rgba, out_w, out_h));
        // OC_DUMP_VIDEO=<dir>: dump every scaled frame so the decode output can
        // be compared against ffmpeg's own decode of the same file.
        if let Ok(dir) = std::env::var("OC_DUMP_VIDEO") {
            let _ = std::fs::create_dir_all(&dir);
            let name = format!("{:.4}_{}x{}.rgba", pts_secs, out_w, out_h);
            let _ = std::fs::write(std::path::Path::new(&dir).join(name), packed.as_slice());
        }
        self.current_frame = Some(packed);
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
            // LRU touch: move to back.
            if idx + 1 != self.scalers.len() {
                let entry = self.scalers.remove(idx).expect("index validated above");
                self.scalers.push_back(entry);
            }
        } else {
            let scaler = YuvRgbScaler::new(
                self.source_format,
                self.width,
                self.height,
                Pixel::RGBA,
                out_w,
                out_h,
                ScalingFlags::BILINEAR,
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

/// The YUV→RGB matrix a scaling context is built with. Streams decoded from
/// modern HD containers are BT.709; swscale's built-in default is the BT.601
/// family, which tints every converted pixel (~8/255 mean on a real HD frame
/// versus the matrix the container declares).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ColorspaceSpec {
    /// swscale built-in default (BT.601 coefficients, limited-range input) —
    /// the historical behavior for untagged streams.
    Default,
    /// BT.709 coefficients with the frame's declared range.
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

    /// Stream-level fallback for the initial context: the codec context
    /// carries the container metadata before the first frame decodes.
    fn from_codec(decoder: &ffmpeg::decoder::Video) -> Self {
        use ffmpeg::color::{Range, Space};
        match decoder.color_space() {
            Space::BT709 => ColorspaceSpec::BT709 {
                full_range: decoder.color_range() == Range::JPEG,
            },
            _ => ColorspaceSpec::Default,
        }
    }

    /// The spec a decode actually uses: the author-asserted matrix when
    /// present (stream tags are unreliable for capture encodes), otherwise
    /// the stream's declared colorspace.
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

/// A yuv→rgb scaling context built through the documented allocation
/// sequence — `sws_alloc_context` → AVOptions → `sws_setColorspaceDetails`
/// → `sws_init_context`.
///
/// `sws_getContext` cannot express a source matrix: it initializes the
/// context immediately with the BT.601 default coefficients, and calling
/// `sws_setColorspaceDetails` afterwards corrupts the pre-expanded conversion
/// tables on FFmpeg ≥7 (the conversion goes black), so the coefficients must
/// land before `sws_init_context`, exactly as the libswscale docs prescribe.
struct YuvRgbScaler {
    ptr: *mut ffmpeg::sys::SwsContext,
}

// The context is owned exclusively by the decoder that built it; swscale
// contexts are not thread-bound but the decode lanes never share one.
unsafe impl Send for YuvRgbScaler {}

impl YuvRgbScaler {
    #[allow(clippy::too_many_arguments)]
    fn new(
        src_format: Pixel,
        src_w: u32,
        src_h: u32,
        dst_format: Pixel,
        dst_w: u32,
        dst_h: u32,
        flags: ScalingFlags,
        spec: ColorspaceSpec,
    ) -> Result<Self> {
        use ffmpeg::sys;
        unsafe {
            let ptr = sys::sws_alloc_context();
            if ptr.is_null() {
                return Err(anyhow!("sws_alloc_context failed"));
            }
            // swscale AVOptions (`libswscale/options.c`): dimensions, formats,
            // rescale flags, and the source range. Names are NUL-terminated
            // via CStr literals.
            let set_opt = |ctx: *mut sys::SwsContext, name: &str, value: i64| {
                let cstr = std::ffi::CString::new(name).expect("option name");
                sys::av_opt_set_int(
                    ctx.cast(),
                    cstr.as_ptr(),
                    value,
                    0, // search flags: exact object only
                );
            };
            set_opt(ptr, "srcw", i64::from(src_w));
            set_opt(ptr, "srch", i64::from(src_h));
            let src_fmt: sys::AVPixelFormat = src_format.into();
            // bindgen's `AVPixelFormat` is a repr(C) int enum; the numeric id
            // feeds the "src_format" AVOption.
            set_opt(
                ptr,
                "src_format",
                i64::from(unsafe {
                    std::mem::transmute::<sys::AVPixelFormat, std::os::raw::c_int>(src_fmt)
                }),
            );
            set_opt(ptr, "dstw", i64::from(dst_w));
            set_opt(ptr, "dsth", i64::from(dst_h));
            let dst_fmt: sys::AVPixelFormat = dst_format.into();
            set_opt(
                ptr,
                "dst_format",
                i64::from(unsafe {
                    std::mem::transmute::<sys::AVPixelFormat, std::os::raw::c_int>(dst_fmt)
                }),
            );
            set_opt(ptr, "flags", i64::from(flags.bits()));
            // srcRange semantics (libswscale/swscale.h): 1 = jpeg/full, 0 =
            // mpeg/limited. Untagged sources keep the built-in default.
            if let ColorspaceSpec::BT709 { full_range } = spec {
                sys::sws_setColorspaceDetails(
                    ptr,
                    sys::sws_getCoefficients(sys::SWS_CS_ITU709),
                    i32::from(full_range),
                    sys::sws_getCoefficients(sys::SWS_CS_DEFAULT),
                    0, // RGBA destination is always full range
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
            Ok(Self { ptr })
        }
    }

    fn run(&mut self, input: &frame::Video, output: &mut frame::Video) -> Result<()> {
        unsafe {
            let rc = ffmpeg::sys::sws_scale(
                self.ptr,
                (*input.as_ptr()).data.as_ptr() as *const *const _,
                (*input.as_ptr()).linesize.as_ptr() as *const _,
                0,
                input.height() as std::os::raw::c_int,
                (*output.as_mut_ptr()).data.as_ptr(),
                (*output.as_mut_ptr()).linesize.as_ptr() as *mut _,
            );
            if rc < 0 {
                return Err(anyhow!("sws_scale failed: {rc}"));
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

/// 渲染收尾打印解码器缓存的开/重开/淘汰计数（`OC_VIDEO_DECODER_STATS=1`）。
pub fn log_decode_cache_stats() {
    if !std::env::var_os("OC_VIDEO_DECODER_STATS").is_some_and(|v| v == "1") {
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
    /// 跨素材驻留预算：最多保留多少素材的解码器组（0 = 不限）。超出时按
    /// 最久未用淘汰整组 lane，下次访问重开。
    max_assets: usize,
    last_used: HashMap<PathBuf, u64>,
    use_counter: u64,
    /// Per-asset author-asserted YUV→RGB matrices (`data-color-matrix`).
    color_matrix_overrides: HashMap<PathBuf, opencat_core::media::VideoColorMatrix>,
}

impl VideoDecodeCache {
    pub fn new() -> Self {
        Self::with_budget(4, 0)
    }

    pub fn with_max_lanes_per_asset(max_lanes_per_asset: usize) -> Self {
        Self::with_budget(max_lanes_per_asset, 0)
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

    /// Author-asserted YUV→RGB matrix for an asset (`data-color-matrix`).
    /// Lanes already open with a different override are dropped so the next
    /// decode re-opens with the declared conversion.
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
        // 有 LRU 戳但组内无 lane = 曾被预算淘汰过，这次 open 是重开。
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
                    // The lane predates the asset's `data-color-matrix`
                    // declaration; its scalers bake the wrong matrix, so
                    // re-open with the declared conversion.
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
        drop(decoders);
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
                // 保留 last_used 戳：它是「曾被淘汰过」的重开信号，重开时刷新。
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
    path: &Path,
    stream_index: usize,
    time_base: ffmpeg::util::rational::Rational,
) -> Result<Vec<u64>> {
    let mut input = format::input(path)
        .with_context(|| format!("failed to open video for keyframe scan: {}", path.display()))?;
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
            ..Default::default()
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

/// Floor-selection predicate for [`VideoDecoder::decode_forward`]. The successor
/// frame replaces the current frame when its pts, rounded to the same whole
/// microsecond grid core uses for targets, is still at or before the target.
///
/// Both sides are microsecond-quantized so an exact rational source boundary
/// (e.g. 8/24 s = 0.333333333…) is not dropped below a microsecond-rounded
/// target (0.333333) by a raw f64 comparison.
fn floor_advance(target_micros: i64, ahead_pts_secs: f64) -> bool {
    let ahead_micros = (ahead_pts_secs * 1_000_000.0).round() as i64;
    ahead_micros <= target_micros
}

/// 复刻 hyperframes 帧提取管线的色彩口径：RGB → BT.601 full-range yuv420p
/// （色度 2×2 box 下采样）→ 同矩阵还原。见 update_scaled_frame 里的调用点。
fn hf_extract_roundtrip(packed: &mut [u8], width: u32, height: u32) {
    let w = width as usize;
    let h = height as usize;
    let cw = w.div_ceil(2);
    let mut y_plane = vec![0u8; w * h];
    let mut u_plane = vec![0u8; cw * h.div_ceil(2)];
    let mut v_plane = vec![0u8; cw * h.div_ceil(2)];
    for y0 in (0..h).step_by(2) {
        for x0 in (0..w).step_by(2) {
            let mut sum_cb = 0.0f32;
            let mut sum_cr = 0.0f32;
            let mut n = 0.0f32;
            for dy in 0..2 {
                let yy = y0 + dy;
                if yy >= h {
                    break;
                }
                for dx in 0..2 {
                    let xx = x0 + dx;
                    if xx >= w {
                        continue;
                    }
                    let i = (yy * w + xx) * 4;
                    let (r, g, b) = (packed[i] as f32, packed[i + 1] as f32, packed[i + 2] as f32);
                    y_plane[yy * w + xx] = (0.299 * r + 0.587 * g + 0.114 * b)
                        .round()
                        .clamp(0.0, 255.0) as u8;
                    sum_cb += -0.168736 * r - 0.331264 * g + 0.5 * b;
                    sum_cr += 0.5 * r - 0.418688 * g - 0.081312 * b;
                    n += 1.0;
                }
            }
            let ci = (y0 / 2) * cw + x0 / 2;
            u_plane[ci] = ((sum_cb / n) + 128.0).round().clamp(0.0, 255.0) as u8;
            v_plane[ci] = ((sum_cr / n) + 128.0).round().clamp(0.0, 255.0) as u8;
        }
    }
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

fn hf_env_flag(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|value| value == "1")
}

fn hf_roundtrip_frame(frame: &ffmpeg::frame::Video, width: u32, height: u32) -> Vec<u8> {
    if hf_env_flag("OC_SKIP_VIDEO_ROUNDTRIP") {
        return pack_rgba(frame, width, height);
    }
    if hf_env_flag("OC_VIDEO_ROUNDTRIP_SCALAR") {
        let mut packed = pack_rgba(frame, width, height);
        hf_extract_roundtrip(&mut packed, width, height);
        return packed;
    }
    let w = width as usize;
    let h = height as usize;
    let mut out = vec![0u8; w * h * 4];
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            unsafe {
                hf_simd::hf_extract_roundtrip_packed_avx2(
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
    hf_simd::hf_extract_roundtrip_packed(frame.data(0), frame.stride(0), w, h, &mut out);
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

    #[inline(always)]
    fn y_scalar(r: u8, g: u8, b: u8) -> u8 {
        let (r, g, b) = (r as f32, g as f32, b as f32);
        rc(0.299 * r + 0.587 * g + 0.114 * b)
    }

    #[inline]
    fn scalar_block(
        src: &[u8],
        stride: usize,
        w: usize,
        h: usize,
        x0: usize,
        y0: usize,
        out: &mut [u8],
    ) {
        let mut sum_cb = 0.0f32;
        let mut sum_cr = 0.0f32;
        let mut n = 0.0f32;
        let mut ys = [0u8; 4];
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
                let (r, g, b) = (src[i], src[i + 1], src[i + 2]);
                ys[dy * 2 + dx] = y_scalar(r, g, b);
                let (rf, gf, bf) = (r as f32, g as f32, b as f32);
                sum_cb += -0.168736 * rf - 0.331264 * gf + 0.5 * bf;
                sum_cr += 0.5 * rf - 0.418688 * gf - 0.081312 * bf;
                n += 1.0;
            }
        }
        let u = rc((sum_cb / n) + 128.0);
        let v = rc((sum_cr / n) + 128.0);
        let cb = u as f32 - 128.0;
        let cr = v as f32 - 128.0;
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
                let yv = ys[dy * 2 + dx] as f32;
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
    fn y_of(r: F, g: F, b: F) -> U {
        let t = Simd::splat(0.299) * r + Simd::splat(0.587) * g;
        rounds(t + Simd::splat(0.114) * b)
    }

    #[inline(always)]
    fn cb_term(r: F, g: F, b: F) -> F {
        let t1 = Simd::splat(-0.168736) * r;
        let s = t1 - Simd::splat(0.331264) * g;
        s + Simd::splat(0.5) * b
    }

    #[inline(always)]
    fn cr_term(r: F, g: F, b: F) -> F {
        let t1 = Simd::splat(0.5) * r;
        let s = t1 - Simd::splat(0.418688) * g;
        s - Simd::splat(0.081312) * b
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
    fn blocks8(src: &[u8], stride: usize, w: usize, x0: usize, y0: usize, out: &mut [u8]) {
        let bytes0: Simd<u8, 64> = Simd::from_slice(&src[y0 * stride + x0 * 4..][..64]);
        let bytes1: Simd<u8, 64> = Simd::from_slice(&src[(y0 + 1) * stride + x0 * 4..][..64]);

        let f = |v: Simd<u8, 8>| v.cast::<u32>().cast::<f32>();
        let n8 = |v: U| v.cast::<u8>();

        let r00 = f(ch!(bytes0, 0));
        let g00 = f(ch!(bytes0, 1));
        let b00 = f(ch!(bytes0, 2));
        let r01 = f(ch!(bytes0, 4));
        let g01 = f(ch!(bytes0, 5));
        let b01 = f(ch!(bytes0, 6));
        let r10 = f(ch!(bytes1, 0));
        let g10 = f(ch!(bytes1, 1));
        let b10 = f(ch!(bytes1, 2));
        let r11 = f(ch!(bytes1, 4));
        let g11 = f(ch!(bytes1, 5));
        let b11 = f(ch!(bytes1, 6));

        let y00 = y_of(r00, g00, b00);
        let y01 = y_of(r01, g01, b01);
        let y10 = y_of(r10, g10, b10);
        let y11 = y_of(r11, g11, b11);

        let zero = Simd::splat(0.0);
        let mut scb = zero + cb_term(r00, g00, b00);
        scb = scb + cb_term(r01, g01, b01);
        scb = scb + cb_term(r10, g10, b10);
        scb = scb + cb_term(r11, g11, b11);
        let mut scr = zero + cr_term(r00, g00, b00);
        scr = scr + cr_term(r01, g01, b01);
        scr = scr + cr_term(r10, g10, b10);
        scr = scr + cr_term(r11, g11, b11);
        let u = rounds(scb * Simd::splat(0.25) + Simd::splat(128.0));
        let v = rounds(scr * Simd::splat(0.25) + Simd::splat(128.0));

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
    fn roundtrip_inner(src: &[u8], stride: usize, w: usize, h: usize, out: &mut [u8]) {
        for y0 in (0..h).step_by(2) {
            if y0 + 1 < h {
                let full_groups = w / 16;
                for g in 0..full_groups {
                    blocks8(src, stride, w, g * 16, y0, out);
                }
                let mut x0 = full_groups * 16;
                while x0 < w {
                    scalar_block(src, stride, w, h, x0, y0, out);
                    x0 += 2;
                }
            } else {
                let mut x0 = 0;
                while x0 < w {
                    scalar_block(src, stride, w, h, x0, y0, out);
                    x0 += 2;
                }
            }
        }
    }

    pub fn hf_extract_roundtrip_packed(
        src: &[u8],
        stride: usize,
        w: usize,
        h: usize,
        out: &mut [u8],
    ) {
        roundtrip_inner(src, stride, w, h, out);
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    pub unsafe fn hf_extract_roundtrip_packed_avx2(
        src: &[u8],
        stride: usize,
        w: usize,
        h: usize,
        out: &mut [u8],
    ) {
        roundtrip_inner(src, stride, w, h, out);
    }
}

/// Whether a source pixel format has an alpha plane. Formats without one
/// (e.g. `yuv420p`) decode to RGBA with alpha == 255, so downstream code can
/// read the straight bytes as premultiplied.
fn pixel_format_has_alpha(format: Pixel) -> bool {
    let Some(desc) = format.descriptor() else {
        return false;
    };
    // SAFETY: `descriptor()` returned a non-null descriptor from
    // `av_pix_fmt_desc_get`, which points at static FFmpeg format metadata.
    unsafe { (*desc.as_ptr()).flags & ffmpeg::sys::AV_PIX_FMT_FLAG_ALPHA as u64 != 0 }
}
