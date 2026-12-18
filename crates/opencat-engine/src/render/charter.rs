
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
