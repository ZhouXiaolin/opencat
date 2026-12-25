
pub mod protocol;
pub mod transform;

pub use transform::transform;

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use serde_json::Value as JsonValue;

use crate::canvas::paint::BlendMode;
use crate::ir::draw_op::{ColorU8, DrawOp};
use crate::script::canvas_op::CanvasOp;
use crate::script::recorder::{MutationRecorder, MutationStore};

pub trait OmpTeam {
    fn supports_shared(&self) -> bool {
        false
    }

    fn execute(
        &self,
        bundle: &protocol::Bundle,
        args_json: &Arc<str>,
        shared: Arc<[protocol::SharedBuf]>,
        prng: Arc<[f64]>,
        sched: &TeamSched,
    ) -> Result<Vec<protocol::RowOut>, String>;
}

pub struct TeamSched {
    pub r#static: bool,
    pub chunk: usize,
    pub num_threads: Option<usize>,
}

struct CacheEntry {
    poisoned: bool,
    iso: Option<Arc<protocol::Bundle>>,
}

#[derive(Clone, Copy)]
enum Schedule {
    Static,
    Dynamic(u32),
    Auto,
}

fn parse_schedule(ir: &JsonValue) -> Schedule {
    let Some(text) = ir.get("schedule").and_then(|v| v.as_str()) else {
        return Schedule::Auto;
    };
    let mut parts = text.split(',');
    let kind = parts.next().unwrap_or("").trim();
    let chunk = parts.next().and_then(|v| v.trim().parse::<u32>().ok());
    match (kind, chunk) {
        ("static", _) => Schedule::Static,
        ("dynamic", c) => Schedule::Dynamic(c.unwrap_or(1).max(1)),
        _ => Schedule::Auto,
    }
}

static CACHE: LazyLock<Mutex<HashMap<String, CacheEntry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn cache_lock() -> MutexGuard<'static, HashMap<String, CacheEntry>> {
    CACHE.lock().unwrap_or_else(|e| e.into_inner())
}

thread_local! {
    static ROUTE: RefCell<Option<&'static str>> = const { RefCell::new(None) };
}

fn mark_route(name: &'static str, why: &str) {
    ROUTE.with(|r| {
        let mut slot = r.borrow_mut();
        if *slot == Some(name) || (name == "explain" && slot.is_some()) {
            return;
        }
        *slot = Some(name);
        drop(slot);
        if crate::env::flag("OC_DEBUG_OMP") || crate::env::is("OC_OMP_ROUTE", "1") {
            eprintln!("[omp] route: {name} ({why})");
        }
    });
}

pub fn route() -> &'static str {
    ROUTE.with(|r| r.borrow().unwrap_or("explain"))
}

fn poison(key: &str, reason: &str) {
    let mut cache = cache_lock();
    if let Some(e) = cache.get_mut(key) {
        e.poisoned = true;
    }
    mark_route("degraded", reason);
    eprintln!("[omp] take failed, poisoned: {reason}");
}

pub fn omp_prep(ir: &JsonValue) -> bool {
    if crate::env::is("OC_OMP_DISABLE", "1") {
        mark_route("degraded", "OC_OMP_DISABLE=1");
        return false;
    }
    let key = ir.to_string();
    let mut cache = cache_lock();
    if let Some(e) = cache.get(&key) {
        return !e.poisoned;
    }
    match protocol::build_bundle(ir) {
        Ok(b) => {
            mark_route("isolate", "bundle built");
            cache.insert(
                key,
                CacheEntry {
                    poisoned: false,
                    iso: Some(Arc::new(b)),
                },
            );
            true
        }
        Err(e) => {
            cache.insert(
                key,
                CacheEntry {
                    poisoned: true,
                    iso: None,
                },
            );
            mark_route("degraded", &format!("bundle build failed: {e}"));
            eprintln!("[omp] bundle build failed, degraded: {e}");
            false
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn omp_take(
    team: &dyn OmpTeam,
    store: &mut MutationStore,
    ir: &JsonValue,
    args: &[JsonValue],
    shared: Arc<[protocol::SharedBuf]>,
    prng: &[f64],
    writes: &mut Vec<protocol::IsolateWrite>,
    reds: &mut Vec<f64>,
) -> bool {
    let key = ir.to_string();
    let iso = {
        let cache = cache_lock();
        let Some(entry) = cache.get(&key) else {
            return false;
        };
        if entry.poisoned {
            return false;
        }
        entry.iso.clone()
    };
    if let Some(bundle) = iso {
        if let Ok(f) = std::env::var("OC_OMP_DUMP_BUNDLE") {
            std::fs::write(&f, bundle.src.as_bytes()).ok();
        }
        return take_isolate(team, &key, ir, &bundle, args, shared, prng, store, writes, reds);
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn take_isolate(
    team: &dyn OmpTeam,
    key: &str,
    ir: &JsonValue,
    bundle: &Arc<protocol::Bundle>,
    args: &[JsonValue],
    shared: Arc<[protocol::SharedBuf]>,
    prng: &[f64],
    store: &mut MutationStore,
    writes: &mut Vec<protocol::IsolateWrite>,
    reds: &mut Vec<f64>,
) -> bool {
    if !team.supports_shared() && args.iter().any(|a| a.get("__ocOmpShared").is_some()) {
        poison(
            key,
            "team leg: TypedArray capture needs rebuild_shared (v8/worker leg)",
        );
        return false;
    }
    let n_args = ir
        .get("args")
        .and_then(|a| a.as_array())
        .map_or(0, |a| a.len());
    if args.len() != n_args {
        poison(key, "args length mismatch");
        return false;
    }
    let mut ctx_node_id: Option<String> = None;
    let mut ctx_alpha = 1.0f64;
    for (i, k) in bundle.kinds.iter().enumerate() {
        match *k {
            protocol::SlotKind::Array => {
                if args[i].get("__ocOmpArr").and_then(|v| v.as_u64()) != Some(i as u64) {
                    poison(key, &format!("array slot {i} token mismatch"));
                    return false;
                }
            }
            protocol::SlotKind::ArrayRw => {
                let snapshot_ok = args[i].get("__ocOmpShared").is_some() || args[i].is_array();
                if !snapshot_ok {
                    poison(
                        key,
                        &format!(
                            "rw array slot {i} needs a snapshot (shared descriptor or plain array)"
                        ),
                    );
                    return false;
                }
            }
            protocol::SlotKind::Ctx => {
                let Some(id) = args[i].get("__ocNodeId").and_then(|v| v.as_str()) else {
                    poison(key, &format!("ctx slot {i} missing __ocNodeId"));
                    return false;
                };
                ctx_node_id = Some(id.to_string());
                ctx_alpha = args[i]
                    .get("state")
                    .and_then(|s| s.get("globalAlpha"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(1.0);
            }
            _ => {}
        }
    }
    let args_json: Arc<str> = match serde_json::to_string(args) {
        Ok(s) => Arc::from(s.as_str()),
        Err(e) => {
            poison(key, &format!("args serialize: {e}"));
            return false;
        }
    };

    let num_threads = ir
        .get("num_threads")
        .and_then(|v| v.as_u64())
        .map(|v| v as usize)
        .or_else(|| {
            std::env::var("OC_OMP_NUM_THREADS")
                .ok()
                .and_then(|v| v.parse::<usize>().ok())
                .filter(|n| *n > 0)
        });
    let sched = match parse_schedule(ir) {
        Schedule::Static => TeamSched {
            r#static: true,
            chunk: 1,
            num_threads,
        },
        Schedule::Dynamic(c) => TeamSched {
            r#static: false,
            chunk: c as usize,
            num_threads,
        },
        Schedule::Auto => TeamSched {
            r#static: false,
            chunk: 1,
            num_threads,
        },
    };
    let trace_omp = crate::env::is("OC_OMP_TRACE", "1");
    let t0 = trace_omp.then(std::time::Instant::now);
    let slots = match team.execute(bundle, &args_json, shared, Arc::from(prng), &sched) {
        Ok(s) => s,
        Err(e) => {
            poison(key, &format!("isolate exec: {e}"));
            return false;
        }
    };
    let n_rows = slots.len();
    let red_ops: Vec<&str> = ir
        .get("reduction")
        .and_then(|v| v.as_array())
        .map(|rs| {
            rs.iter()
                .flat_map(|r| {
                    let op = r.get(0).and_then(|v| v.as_str()).unwrap_or("+");
                    let n = r.get(1).and_then(|v| v.as_array()).map_or(0, |a| a.len());
                    std::iter::repeat_n(op, n)
                })
                .collect()
        })
        .unwrap_or_default();
    let has_red = !red_ops.is_empty();
    if has_red && n_rows == 0 {
        return false;
    }
    let mut folds: Vec<Option<f64>> = vec![None; red_ops.len()];
    let total_ovals: usize = slots.iter().map(|r| r.ovals.len() / 7).sum();
    let mut oval_rects: Vec<f32> = Vec::with_capacity(total_ovals * 4);
    let mut oval_colors: Vec<u8> = Vec::with_capacity(total_ovals * 4);
    let mut oval_count = 0usize;
    for row in slots {
        for w in row.writes {
            if has_red && w.arg >= 1000 {
                let k = w.arg - 1000;
                if k >= folds.len() {
                    poison(key, "reduction slot out of range");
                    return false;
                }
                folds[k] = Some(match folds[k] {
                    None => w.val,
                    Some(v) => match red_ops[k] {
                        "*" => v * w.val,
                        _ => v + w.val,
                    },
                });
            } else {
                writes.push(w);
            }
        }
        for o in row.ovals.as_chunks::<7>().0 {
            let (cx, cy, r) = (o[0], o[1], o[2]);
            oval_rects.extend_from_slice(&[
                (cx - r) as f32,
                (cy - r) as f32,
                (r * 2.0) as f32,
                (r * 2.0) as f32,
            ]);
            oval_colors.extend_from_slice(&[o[3] as u8, o[4] as u8, o[5] as u8, o[6] as u8]);
            oval_count += 1;
        }
    }
    if has_red {
        if folds.iter().any(|f| f.is_none()) {
            poison(key, "reduction slot missing from row output");
            return false;
        }
        reds.extend(folds.into_iter().flatten());
    }
    if trace_omp {
        eprintln!(
            "[omp] isolate take wall: {:?} for {n_rows} rows × {} writes × {oval_count} ovals",
            t0.map(|t| t.elapsed()),
            writes.len()
        );
    }
    if oval_count == 0 {
        return true;
    }
    let Some(node_id) = ctx_node_id else {
        poison(key, "ovals without ctx slot");
        return false;
    };
    store.record_draw_op(&node_id, DrawOp::SetAntiAlias { enabled: true });
    store.record_draw_op(
        &node_id,
        DrawOp::SetGlobalAlpha {
            alpha: ctx_alpha.clamp(0.0, 1.0) as f32,
        },
    );
    store.record_draw_op(
        &node_id,
        DrawOp::SetBlendMode {
            mode: BlendMode::SrcOver,
        },
    );
    store.record_canvas_op(&node_id, CanvasOp::SetCtxFilter { sigma: 0.0 });
    store.record_canvas_op(
        &node_id,
        CanvasOp::SetShadow {
            color: ColorU8 {
                r: 0,
                g: 0,
                b: 0,
                a: 0,
            },
            blur: 0.0,
            dx: 0.0,
            dy: 0.0,
        },
    );
    store.record_fill_oval_batch(&node_id, oval_rects, oval_colors, oval_count);
    true
}
