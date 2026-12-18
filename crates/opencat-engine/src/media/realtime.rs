
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use opencat_core::media::VideoColorMatrix;

use super::video::{MediaContext, VideoPreviewQuality};

const BEHIND_FRAMES: usize = 3;

const AHEAD_FRAMES: usize = 24;

const SEEK_RESET_SECS: f64 = 1.5;

const SEEK_RESET_US: i64 = (SEEK_RESET_SECS * 1_000_000.0) as i64;

const PRIME_TIMEOUT: Duration = Duration::from_millis(1200);

const WINDOW_BUDGET_BYTES: usize = 48 << 20;

const MAX_CATCH_UP_FRAMES: usize = 64;

const MAX_DECODE_SHARDS: usize = 1;

struct WindowParams {
    behind_frames: usize,
    ahead_frames: usize,
    budget_bytes: usize,
}

impl Default for WindowParams {
    fn default() -> Self {
        Self {
            behind_frames: BEHIND_FRAMES,
            ahead_frames: AHEAD_FRAMES,
            budget_bytes: WINDOW_BUDGET_BYTES,
        }
    }
}

pub struct CachedVideoFrame {
    pub data: Arc<Vec<u8>>,
    pub width: u32,
    pub height: u32,
}

struct WindowFrame {
    pts_us: i64,
    width: u32,
    height: u32,
    data: Arc<Vec<u8>>,
}

#[derive(Default)]
struct AssetWindow {
    frames: VecDeque<WindowFrame>,
    bytes: usize,
    target_us: i64,
    next_us: i64,
}

impl AssetWindow {
    fn covers(&self, time_us: i64, tolerance_us: i64) -> bool {
        self.frames
            .iter()
            .any(|f| (f.pts_us - time_us).abs() <= tolerance_us)
    }
}

struct WindowSet {
    assets: HashMap<PathBuf, AssetWindow>,
    frame_dur_us: i64,
    tolerance_us: i64,
    params: WindowParams,
}

struct Shared {
    window: Mutex<WindowSet>,
    ready: Condvar,
}

enum Command {
    Prefetch {
        path: PathBuf,
        time_secs: f64,
        target_size: Option<(u32, u32)>,
        color_matrix: Option<VideoColorMatrix>,
    },
    Warmup { path: PathBuf },
}

struct Hint {
    time_secs: f64,
    target_size: Option<(u32, u32)>,
}

struct Shard {
    shared: Arc<Shared>,
    tx: Sender<Command>,
}

pub struct VideoRealtimeDecoder {
    shards: Vec<Shard>,
    assignments: Mutex<HashMap<PathBuf, usize>>,
}

impl VideoRealtimeDecoder {
    pub fn spawn(fps: u32, quality: VideoPreviewQuality) -> Self {
        let count = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .min(MAX_DECODE_SHARDS);
        Self {
            shards: (0..count)
                .map(|index| Shard::spawn(fps, quality, index))
                .collect(),
            assignments: Mutex::new(HashMap::new()),
        }
    }

    fn shard_for(&self, path: &Path) -> Option<&Shard> {
        let mut assignments = self.assignments.lock().ok()?;
        let index = match assignments.get(path) {
            Some(&index) => index,
            None => {
                let index = assignments.len() % self.shards.len();
                assignments.insert(path.to_path_buf(), index);
                index
            }
        };
        self.shards.get(index)
    }

    pub fn warmup(&self, path: &Path) {
        if let Some(shard) = self.shard_for(path) {
            shard.warmup(path);
        }
    }

    pub fn prefetch(
        &self,
        path: &Path,
        time_secs: f64,
        target_size: Option<(u32, u32)>,
        color_matrix: Option<VideoColorMatrix>,
    ) {
        if let Some(shard) = self.shard_for(path) {
            shard.prefetch(path, time_secs, target_size, color_matrix);
        }
    }

    pub fn wait_for(&self, path: &Path, time_secs: f64) -> Option<CachedVideoFrame> {
        self.shard_for(path)?.wait_for(path, time_secs)
    }
}

impl Shard {
    fn spawn(fps: u32, quality: VideoPreviewQuality, index: usize) -> Self {
        Self::spawn_with(fps, quality, index, WindowParams::default())
    }

    fn spawn_with(
        fps: u32,
        quality: VideoPreviewQuality,
        index: usize,
        params: WindowParams,
    ) -> Self {
        let frame_dur_us = (1_000_000.0 / fps.max(1) as f64).round() as i64;
        let shared = Arc::new(Shared {
            window: Mutex::new(WindowSet {
                assets: HashMap::new(),
                frame_dur_us,
                tolerance_us: frame_dur_us / 2,
                params,
            }),
            ready: Condvar::new(),
        });
        let (tx, rx) = std::sync::mpsc::channel::<Command>();

        let worker_shared = Arc::clone(&shared);
        let _thread = std::thread::Builder::new()
            .name(format!("opencat-video-decode-{index}"))
            .spawn(move || {
                let mut ctx = MediaContext::with_video_frame_cache(0);
                ctx.set_composition_fps(fps);
                ctx.set_video_preview_quality(quality);

                let mut hints: HashMap<PathBuf, Hint> = HashMap::new();
                let mut hint_order: Vec<PathBuf> = Vec::new();
                while let Ok(command) = rx.recv() {
                    apply_command(&mut ctx, &mut hints, &mut hint_order, command);
                    while let Ok(command) = rx.try_recv() {
                        apply_command(&mut ctx, &mut hints, &mut hint_order, command);
                    }

                    for path in &hint_order {
                        let Some(hint) = hints.get(path) else {
                            continue;
                        };
                        for _ in 0..MAX_CATCH_UP_FRAMES {
                            if is_covered(&worker_shared, path, hint.time_secs) {
                                break;
                            }
                            if !pump_one(
                                &mut ctx,
                                &worker_shared,
                                path,
                                hint.time_secs,
                                hint.target_size,
                            ) {
                                break;
                            }
                        }
                    }

                    loop {
                        let mut worked = false;
                        for (path, hint) in &hints {
                            worked |= pump_one(
                                &mut ctx,
                                &worker_shared,
                                path,
                                hint.time_secs,
                                hint.target_size,
                            );
                        }
                        while let Ok(command) = rx.try_recv() {
                            apply_command(&mut ctx, &mut hints, &mut hint_order, command);
                        }
                        if !worked {
                            break;
                        }
                    }
                }
            })
            .expect("failed to spawn video decode thread");

        Self { shared, tx }
    }

    fn warmup(&self, path: &Path) {
        let _ = self.tx.send(Command::Warmup {
            path: path.to_path_buf(),
        });
    }

    fn prefetch(
        &self,
        path: &Path,
        time_secs: f64,
        target_size: Option<(u32, u32)>,
        color_matrix: Option<VideoColorMatrix>,
    ) {
        if let Ok(mut set) = self.shared.window.lock() {
            set.assets.entry(path.to_path_buf()).or_default();
        }
        let _ = self.tx.send(Command::Prefetch {
            path: path.to_path_buf(),
            time_secs,
            target_size,
            color_matrix,
        });
    }

    fn wait_for(&self, path: &Path, time_secs: f64) -> Option<CachedVideoFrame> {
        let time_us = (time_secs * 1_000_000.0).round() as i64;
        let deadline = Instant::now() + PRIME_TIMEOUT;
        let mut set = self.shared.window.lock().ok()?;
        set.assets.get(path)?;
        loop {
            if let Some(frame) = set.lookup(path, time_us) {
                return Some(frame);
            }
            let remaining = deadline.checked_duration_since(Instant::now())?;
            let (guard, _) = self.shared.ready.wait_timeout(set, remaining).ok()?;
            set = guard;
        }
    }
}

impl WindowSet {
    fn lookup(&self, path: &Path, time_us: i64) -> Option<CachedVideoFrame> {
        let asset = self.assets.get(path)?;
        let frame = asset
            .frames
            .iter()
            .find(|f| (f.pts_us - time_us).abs() <= self.tolerance_us)?;
        Some(CachedVideoFrame {
            data: Arc::clone(&frame.data),
            width: frame.width,
            height: frame.height,
        })
    }

    fn trim(&mut self, path: &Path) {
        let Some(asset) = self.assets.get_mut(path) else {
            return;
        };
        let behind_limit = asset.target_us - self.params.behind_frames as i64 * self.frame_dur_us;
        while let Some(front) = asset.frames.front() {
            if front.pts_us >= behind_limit {
                break;
            }
            asset.bytes -= front.data.len();
            asset.frames.pop_front();
        }
    }
}

fn apply_command(
    ctx: &mut MediaContext,
    hints: &mut HashMap<PathBuf, Hint>,
    hint_order: &mut Vec<PathBuf>,
    command: Command,
) {
    match command {
        Command::Warmup { path } => {
            let _ = ctx.frame_rgba_at_time_sized(&path, 0.0, None);
        }
        Command::Prefetch {
            path,
            time_secs,
            target_size,
            color_matrix,
        } => {
            if let Some(matrix) = color_matrix {
                ctx.set_video_color_matrix(&path, matrix);
            }
            hint_order.retain(|p| p != &path);
            hint_order.push(path.clone());
            hints.insert(
                path,
                Hint {
                    time_secs,
                    target_size,
                },
            );
        }
    }
}

fn is_covered(shared: &Arc<Shared>, path: &Path, time_secs: f64) -> bool {
    let time_us = (time_secs * 1_000_000.0).round() as i64;
    let Ok(set) = shared.window.lock() else {
        return false;
    };
    set.assets
        .get(path)
        .is_some_and(|asset| asset.covers(time_us, set.tolerance_us))
}

fn pump_one(
    ctx: &mut MediaContext,
    shared: &Arc<Shared>,
    path: &Path,
    time_secs: f64,
    target_size: Option<(u32, u32)>,
) -> bool {
    let target_us = (time_secs * 1_000_000.0).round() as i64;

    let (at_us, frame_dur_us) = {
        let Ok(mut set) = shared.window.lock() else {
            return false;
        };
        let frame_dur_us = set.frame_dur_us;
        let tolerance_us = set.tolerance_us;
        let ahead_frames = set.params.ahead_frames;
        let budget_bytes = set.params.budget_bytes;

        let filled = {
            let asset = set.assets.entry(path.to_path_buf()).or_default();

            if !asset.frames.is_empty() && (target_us - asset.target_us).abs() > SEEK_RESET_US {
                asset.frames.clear();
                asset.bytes = 0;
                asset.next_us = target_us;
            }
            asset.target_us = target_us;
            if asset.frames.is_empty() {
                asset.next_us = target_us;
            }

            let covered = asset.covers(target_us, tolerance_us);
            if !covered && (asset.next_us > target_us || target_us - asset.next_us > SEEK_RESET_US)
            {
                asset.next_us = target_us;
            }
            while asset.covers(asset.next_us, tolerance_us) {
                asset.next_us += frame_dur_us;
            }

            let ahead = asset
                .frames
                .iter()
                .filter(|f| f.pts_us >= target_us)
                .count();
            covered && (ahead >= ahead_frames || asset.bytes >= budget_bytes)
        };
        set.trim(path);
        if filled {
            return false;
        }
        let at_us = set.assets.get(path).map(|a| a.next_us).unwrap_or(target_us);
        (at_us, frame_dur_us)
    };

    let Ok((bitmap, _)) =
        ctx.frame_rgba_at_time_sized(path, at_us as f64 / 1_000_000.0, target_size)
    else {
        return false;
    };

    let Ok(mut set) = shared.window.lock() else {
        return false;
    };
    let Some(asset) = set.assets.get_mut(path) else {
        return false;
    };
    asset.bytes += bitmap.data.len();
    asset.frames.push_back(WindowFrame {
        pts_us: at_us,
        width: bitmap.width,
        height: bitmap.height,
        data: bitmap.data,
    });
    asset.next_us = at_us + frame_dur_us;
    set.trim(path);
    drop(set);
    shared.ready.notify_all();
    true
}
