//! 渲染线程章程：离线渲染的线程/队列/缓存参数单点推导。输入只有静态事实
//! （腿、核数、帧尺寸），不读运行时负载——同一输入产出同样字节。MP4 渲染
//! 入口 [`init`] 定章并打日志，编码/解码/光栅各处经 [`current`] 取值；
//! 非 MP4 入口（PNG、预览）落到惰性缺省章（1080p、单 worker）。
//!
//! x264 线程基准（200 帧 1080p x264 fast 直测）：4 线程 ≈57 fps / 峰值
//! 714 MB，16 线程 ≈114 fps / 1019 MB，48 线程 ≈134 fps / 1774 MB。软腿
//! 渲染吞吐 ~19 fps、硬腿 ~31 fps，1080p 软腿 4 线程、硬腿 6 线程已把
//! 编码推出关键路径；4K 像素 ×4 按比例放大，上限 16（再多只推高 RSS）。
//! 解码线程按 `cpus / workers / 2` 钳到 [4,8]：下限 4 是实测需要——
//! workers ≥ 6 时按 cpus 折算会落到 2，h264 帧线程不足使解码重语料
//! （figma）墙钟 +14%~27%，而 kujira/vfx 对照证明 dec=4 无内存代价。

use std::sync::OnceLock;

static CHARTER: OnceLock<Charter> = OnceLock::new();
static DEFAULT_CHARTER: OnceLock<Charter> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leg {
    Vulkan,
    #[cfg(target_os = "macos")]
    Metal,
    CpuRaster,
}

impl Leg {
    pub fn as_str(self) -> &'static str {
        match self {
            Leg::Vulkan => "vulkan",
            #[cfg(target_os = "macos")]
            Leg::Metal => "metal",
            Leg::CpuRaster => "cpu-raster",
        }
    }

    pub fn detect() -> Self {
        if crate::gpu::requested() && !crate::gpu::angle::swiftshader_requested() {
            #[cfg(target_os = "macos")]
            {
                Leg::Metal
            }
            #[cfg(not(target_os = "macos"))]
            {
                Leg::Vulkan
            }
        } else {
            Leg::CpuRaster
        }
    }
}

const BASE_PIXELS: u64 = 1_920 * 1_080;

#[derive(Debug)]
pub struct Charter {
    pub leg: Leg,
    pub surface: (u32, u32),
    pub cpus: usize,
    pub workers: usize,
    pub encode_threads: u32,
    pub decode_threads: usize,
    pub media_frames_per_worker: usize,
    pub lanes_per_asset: usize,
    pub video_assets_budget: usize,
    pub gpu_q: usize,
    pub frame_q: usize,
    pub px_q: usize,
    pub encode_q: usize,
    pub lookahead: usize,
}

pub fn init(leg: Leg, width: u32, height: u32) -> &'static Charter {
    CHARTER.get_or_init(|| compute(leg, width, height))
}

pub fn current() -> &'static Charter {
    if let Some(charter) = CHARTER.get() {
        return charter;
    }
    DEFAULT_CHARTER.get_or_init(|| compute(Leg::detect(), 1920, 1080))
}

pub fn log(c: &Charter) {
    eprintln!(
        "[charter] leg={} workers={} surface={}x{} cpus={} enc={} dec={} media={}/{} budget={} q={}/{}/{}/{}/la{}",
        c.leg.as_str(),
        c.workers,
        c.surface.0,
        c.surface.1,
        c.cpus,
        c.encode_threads,
        c.decode_threads,
        c.media_frames_per_worker,
        c.lanes_per_asset,
        c.video_assets_budget,
        c.gpu_q,
        c.frame_q,
        c.px_q,
        c.encode_q,
        c.lookahead,
    );
}

fn env_parse<T: std::str::FromStr>(name: &str) -> Option<T> {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse::<T>().ok())
}

fn compute(leg: Leg, width: u32, height: u32) -> Charter {
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let gpu_leg = leg != Leg::CpuRaster;
    let workers = if gpu_leg {
        1
    } else {
        super::target::raster_workers_from_env(width, height)
    };
    let pixels = u64::from(width) * u64::from(height);
    let encode_threads = env_parse::<u32>("OC_X264_THREADS")
        .filter(|v| (1..=64).contains(v))
        .unwrap_or_else(|| auto_encode_threads(leg, pixels));
    let decode_threads = env_parse::<usize>("OC_DECODE_THREADS")
        .filter(|v| (1..=32).contains(v))
        .unwrap_or_else(|| (cpus / workers.max(1) / 2).clamp(4, 8));
    let media_frames_per_worker = env_parse::<usize>("OC_MEDIA_FRAME_CACHE")
        .filter(|v| (1..=512).contains(v))
        .unwrap_or_else(|| (64 / workers.max(1)).clamp(16, 64));
    let lanes_per_asset = env_parse::<usize>("OC_DECODE_LANES")
        .filter(|v| (1..=8).contains(v))
        .unwrap_or_else(|| (4usize.div_ceil(workers.max(1))).clamp(2, 4));
    let video_assets_budget = env_parse::<usize>("OC_VIDEO_DECODER_BUDGET")
        .unwrap_or(if gpu_leg { (workers + 2).max(12) } else { workers.min(4) });
    let frame_q = super::target::feed_depth("OC_FEED_FRAME_Q", 6);
    let px_q = super::target::feed_depth("OC_FEED_PX_Q", 6)
        .div_ceil(workers.max(1))
        .max(1);
    let encode_q = super::target::feed_depth("OC_FEED_ENCODE_Q", 3);
    let lookahead_base = super::target::feed_depth("OC_FEED_LOOKAHEAD", 4);
    let lookahead = if gpu_leg {
        lookahead_base
    } else {
        lookahead_base.max(workers + 2)
    };
    let gpu_q = frame_q.max(workers + 2).max(lookahead + 2);
    Charter {
        leg,
        surface: (width, height),
        cpus,
        workers,
        encode_threads,
        decode_threads,
        media_frames_per_worker,
        lanes_per_asset,
        video_assets_budget,
        gpu_q,
        frame_q,
        px_q,
        encode_q,
        lookahead,
    }
}

fn auto_encode_threads(leg: Leg, pixels: u64) -> u32 {
    let base = if leg != Leg::CpuRaster { 6 } else { 4 };
    let scaled = ((base as u64) * pixels).div_ceil(BASE_PIXELS) as u32;
    scaled.clamp(base, 16)
}

pub fn encode_threads() -> u32 {
    current().encode_threads
}

pub fn decode_threads() -> usize {
    current().decode_threads
}

pub fn media_frames_per_worker() -> usize {
    current().media_frames_per_worker
}

pub fn lanes_per_asset() -> usize {
    current().lanes_per_asset
}

pub fn video_assets_budget() -> usize {
    current().video_assets_budget
}

pub fn js_video_assets_budget() -> usize {
    env_parse::<usize>("OC_VIDEO_DECODER_BUDGET").unwrap_or(8)
}
