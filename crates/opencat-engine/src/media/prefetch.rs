use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use flume::{Sender, unbounded};
use opencat_core::cache::lru::BoundedLruCache;
use opencat_core::ir::RenderFrame;
use opencat_core::ir::asset_id::{AssetId, ResourceKind};
use opencat_core::ir::draw_types::ImageRef;
use opencat_core::media::{VideoColorMatrix, VideoFrameRequest};

use crate::media::video::{MediaContext, quantize_target_size};
use crate::media::video_cache::quantize_pts;
use crate::resource::loader::EngineLoader;

const DEFAULT_CACHE_FRAMES: usize = 32;
const DEFAULT_WAIT_MS: u64 = 5000;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct PrefetchKey {
    pub path: PathBuf,
    pub pts_quantized: u64,
    pub bucket: Option<(u32, u32)>,
}

impl PrefetchKey {
    pub fn new(path: &Path, resolved_time_secs: f64, bucket: Option<(u32, u32)>) -> Self {
        Self {
            path: path.to_path_buf(),
            pts_quantized: quantize_pts(resolved_time_secs),
            bucket,
        }
    }
}

#[derive(Clone)]
enum Entry {
    Ready(Arc<Vec<u8>>),
    Failed,
}

#[derive(Clone, Eq, Hash, PartialEq)]
struct RawHintKey {
    path: PathBuf,
    time_micros: u64,
    target: Option<(u32, u32)>,
}

struct Hint {
    path: PathBuf,
    time_micros: u64,
    target: Option<(u32, u32)>,
    color_matrix: Option<VideoColorMatrix>,
}

struct PoolInner {
    entries: BoundedLruCache<PrefetchKey, Entry>,
    pending: HashSet<PrefetchKey>,
    queued: HashSet<RawHintKey>,
}

pub struct VideoPrefetchPool {
    inner: Mutex<PoolInner>,
    ready: Condvar,
    workers: Vec<Sender<Hint>>,
    assignments: Mutex<HashMap<PathBuf, usize>>,
    cache_frames: usize,
    wait_budget: Duration,
    hints_sent: AtomicU64,
    hints_deduped: AtomicU64,
    pool_hits: AtomicU64,
    pool_misses: AtomicU64,
    pool_waits: AtomicU64,
    fallback_sync_decodes: AtomicU64,
    worker_decodes: AtomicU64,
    worker_failures: AtomicU64,
    worker_decode_us: AtomicU64,
}

impl VideoPrefetchPool {
    pub fn from_env() -> Option<Arc<Self>> {
        if std::env::var_os("OC_VIDEO_PREFETCH").is_some_and(|v| v == "0") {
            return None;
        }
        let workers = std::env::var("OC_VIDEO_PREFETCH_THREADS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|n| *n > 0)
            .unwrap_or_else(|| {
                std::thread::available_parallelism()
                    .map(|n| n.get())
                    .unwrap_or(2)
                    .min(4)
                    .max(2)
            });
        let cache_frames = std::env::var("OC_VIDEO_PREFETCH_FRAMES")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|n| *n > 0)
            .unwrap_or(DEFAULT_CACHE_FRAMES);
        let wait_budget = Duration::from_millis(
            std::env::var("OC_VIDEO_PREFETCH_WAIT_MS")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(DEFAULT_WAIT_MS),
        );
        Some(Self::spawn(workers, cache_frames, wait_budget))
    }

    pub fn spawn(workers: usize, cache_frames: usize, wait_budget: Duration) -> Arc<Self> {
        let (senders, receivers): (Vec<Sender<Hint>>, Vec<_>) = (0..workers)
            .map(|_| {
                let (tx, rx) = unbounded::<Hint>();
                (tx, rx)
            })
            .unzip();
        let pool = Arc::new(Self {
            inner: Mutex::new(PoolInner {
                entries: BoundedLruCache::new(cache_frames),
                pending: HashSet::new(),
                queued: HashSet::new(),
            }),
            ready: Condvar::new(),
            workers: senders,
            assignments: Mutex::new(HashMap::new()),
            cache_frames,
            wait_budget,
            hints_sent: AtomicU64::new(0),
            hints_deduped: AtomicU64::new(0),
            pool_hits: AtomicU64::new(0),
            pool_misses: AtomicU64::new(0),
            pool_waits: AtomicU64::new(0),
            fallback_sync_decodes: AtomicU64::new(0),
            worker_decodes: AtomicU64::new(0),
            worker_failures: AtomicU64::new(0),
            worker_decode_us: AtomicU64::new(0),
        });
        for (index, rx) in receivers.into_iter().enumerate() {
            let shared = Arc::clone(&pool);
            std::thread::Builder::new()
                .name(format!("oc-video-prefetch-{index}"))
                .spawn(move || {
                    let mut ctx = MediaContext::with_video_frame_cache(0);
                    while let Ok(hint) = rx.recv() {
                        shared.process_hint(&mut ctx, &hint);
                        while let Ok(hint) = rx.try_recv() {
                            shared.process_hint(&mut ctx, &hint);
                        }
                    }
                })
                .expect("failed to spawn video prefetch worker");
        }
        pool
    }

    fn worker_for(&self, path: &Path) -> Option<&Sender<Hint>> {
        if self.workers.is_empty() {
            return None;
        }
        let mut assignments = self.assignments.lock().unwrap();
        let index = match assignments.get(path) {
            Some(&index) => index,
            None => {
                let index = assignments.len() % self.workers.len();
                assignments.insert(path.to_path_buf(), index);
                index
            }
        };
        self.workers.get(index)
    }

    pub fn hint(
        &self,
        path: &Path,
        time_micros: u64,
        target: Option<(u32, u32)>,
        color_matrix: Option<VideoColorMatrix>,
    ) {
        let Some(worker) = self.worker_for(path) else {
            return;
        };
        let raw = RawHintKey {
            path: path.to_path_buf(),
            time_micros,
            target,
        };
        {
            let mut inner = self.inner.lock().unwrap();
            if !inner.queued.insert(raw.clone()) {
                self.hints_deduped.fetch_add(1, Ordering::Relaxed);
                return;
            }
        }
        self.hints_sent.fetch_add(1, Ordering::Relaxed);
        if worker
            .send(Hint {
                path: raw.path.clone(),
                time_micros,
                target,
                color_matrix,
            })
            .is_err()
        {
            self.inner.lock().unwrap().queued.remove(&raw);
        }
    }

    pub fn hint_render_frame(&self, render: &RenderFrame, loader: &EngineLoader) {
        for image_ref in &render.media.video_frames {
            let ImageRef::VideoFrame {
                asset_id,
                time_micros,
            } = image_ref
            else {
                continue;
            };
            let aid = AssetId::new(ResourceKind::Video, asset_id.clone());
            let Some(path) = loader.handle(&aid).and_then(|h| h.local_path()) else {
                continue;
            };
            self.hint(
                path,
                *time_micros,
                render.media.image_draw_sizes.get(image_ref).copied(),
                render.media.video_color_matrices.get(asset_id).copied(),
            );
        }
    }

    fn process_hint(&self, ctx: &mut MediaContext, hint: &Hint) {
        let raw = RawHintKey {
            path: hint.path.clone(),
            time_micros: hint.time_micros,
            target: hint.target,
        };
        let decoded = self.decode_hint(ctx, hint);
        let mut inner = self.inner.lock().unwrap();
        inner.queued.remove(&raw);
        if let Some((key, entry, weight)) = decoded {
            inner.pending.remove(&key);
            inner.entries.insert_with_weight(key, entry, weight);
        }
        self.ready.notify_all();
    }

    fn decode_hint(
        &self,
        ctx: &mut MediaContext,
        hint: &Hint,
    ) -> Option<(PrefetchKey, Entry, usize)> {
        let time_secs = hint.time_micros as f64 / 1_000_000.0;
        let info = ctx.video_info(&hint.path).ok()?;
        let bucket = quantize_target_size(hint.target, &info);
        let meta: opencat_core::probe::catalog::VideoInfoMeta = (&info).into();
        let resolved = VideoFrameRequest {
            composition_time_secs: time_secs.max(0.0),
            timing: Default::default(),
        }
        .resolve_time_secs(&meta);
        let key = PrefetchKey::new(&hint.path, resolved, bucket);
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.entries.get_cloned(&key).is_some() || !inner.pending.insert(key.clone()) {
                return None;
            }
        }
        if let Some(matrix) = hint.color_matrix {
            ctx.set_video_color_matrix(&hint.path, matrix);
        }
        let t0 = Instant::now();
        let result = ctx.frame_rgba_at_time_sized(&hint.path, time_secs, hint.target);
        self.worker_decode_us
            .fetch_add(t0.elapsed().as_micros() as u64, Ordering::Relaxed);
        match result {
            Ok((bitmap, _)) => {
                self.worker_decodes.fetch_add(1, Ordering::Relaxed);
                let weight = bitmap.data.len();
                Some((key, Entry::Ready(bitmap.data), weight))
            }
            Err(_) => {
                self.worker_failures.fetch_add(1, Ordering::Relaxed);
                Some((key, Entry::Failed, 1))
            }
        }
    }

    pub fn acquire(&self, key: &PrefetchKey) -> Option<Arc<Vec<u8>>> {
        let deadline = Instant::now() + self.wait_budget;
        let mut inner = self.inner.lock().unwrap();
        loop {
            match inner.entries.get_cloned(key) {
                Some(Entry::Ready(data)) => {
                    self.pool_hits.fetch_add(1, Ordering::Relaxed);
                    return Some(data);
                }
                Some(Entry::Failed) => {
                    self.pool_misses.fetch_add(1, Ordering::Relaxed);
                    return None;
                }
                None => {
                    if !inner.pending.contains(key) {
                        self.pool_misses.fetch_add(1, Ordering::Relaxed);
                        return None;
                    }
                }
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                self.pool_misses.fetch_add(1, Ordering::Relaxed);
                return None;
            };
            let (guard, wait_result) = self.ready.wait_timeout(inner, remaining).ok()?;
            self.pool_waits.fetch_add(1, Ordering::Relaxed);
            inner = guard;
            if wait_result.timed_out() {
                self.pool_misses.fetch_add(1, Ordering::Relaxed);
                return None;
            }
        }
    }

    pub fn store(&self, key: PrefetchKey, data: Arc<Vec<u8>>) {
        let mut inner = self.inner.lock().unwrap();
        inner.pending.remove(&key);
        let weight = data.len();
        inner
            .entries
            .insert_with_weight(key, Entry::Ready(data), weight);
        self.ready.notify_all();
    }

    pub fn note_fallback_decode(&self) {
        self.fallback_sync_decodes.fetch_add(1, Ordering::Relaxed);
    }

    pub fn log_stats(&self) {
        if !std::env::var_os("OC_VIDEO_PREFETCH_STATS").is_some_and(|v| v == "1") {
            return;
        }
        eprintln!(
            "[prefetch-pool] hints={} deduped={} hits={} misses={} waits={} fallback_sync={} worker_decodes={} worker_failures={} worker_decode_ms={} cache_frames={} workers={}",
            self.hints_sent.load(Ordering::Relaxed),
            self.hints_deduped.load(Ordering::Relaxed),
            self.pool_hits.load(Ordering::Relaxed),
            self.pool_misses.load(Ordering::Relaxed),
            self.pool_waits.load(Ordering::Relaxed),
            self.fallback_sync_decodes.load(Ordering::Relaxed),
            self.worker_decodes.load(Ordering::Relaxed),
            self.worker_failures.load(Ordering::Relaxed),
            self.worker_decode_us.load(Ordering::Relaxed) / 1000,
            self.cache_frames,
            self.workers.len(),
        );
    }
}
