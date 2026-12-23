
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{Arc, Mutex},
};

use rayon::prelude::*;

use super::protocol::{Bundle, FrameEnv, JsWorker, RowOut, SharedBuf};

thread_local! {
    static WORKER: RefCell<Option<Box<dyn JsWorker>>> = const { RefCell::new(None) };
}

fn with_worker<R>(
    factory: &Arc<dyn Fn() -> Box<dyn JsWorker> + Send + Sync>,
    f: impl FnOnce(&mut dyn JsWorker) -> R,
) -> R {
    WORKER.with(|cell| {
        let mut w = match cell.borrow_mut().take() {
            Some(w) => w,
            None => factory(),
        };
        let r = f(w.as_mut());
        *cell.borrow_mut() = Some(w);
        r
    })
}

pub struct Team {
    factory: Arc<dyn Fn() -> Box<dyn JsWorker> + Send + Sync>,
    default_n: usize,
    pools: Mutex<HashMap<usize, Arc<rayon::ThreadPool>>>,
    shared: bool,
}

impl Team {
    pub fn new(n: usize, factory: impl Fn() -> Box<dyn JsWorker> + Send + Sync + 'static) -> Self {
        let factory: Arc<dyn Fn() -> Box<dyn JsWorker> + Send + Sync> = Arc::new(factory);
        let default_n = n.max(1);
        let mut pools = HashMap::new();
        pools.insert(default_n, Arc::new(build_pool(default_n)));
        Self {
            factory,
            default_n,
            pools: Mutex::new(pools),
            shared: false,
        }
    }

    pub fn with_shared(mut self, yes: bool) -> Self {
        self.shared = yes;
        self
    }

    fn pool(&self, n: usize) -> Arc<rayon::ThreadPool> {
        let mut pools = self.pools.lock().expect("team pools");
        pools
            .entry(n)
            .or_insert_with(|| Arc::new(build_pool(n)))
            .clone()
    }

    fn run<R: Send>(&self, n: usize, f: impl FnOnce(&mut dyn JsWorker) -> R + Send) -> R {
        let factory = self.factory.clone();
        self.pool(n).install(move || with_worker(&factory, f))
    }
}

fn build_pool(n: usize) -> rayon::ThreadPool {
    rayon::ThreadPoolBuilder::new()
        .num_threads(n)
        .thread_name(|i| format!("oc-omp-worker-{i}"))
        .stack_size(16 * 1024 * 1024)
        .build()
        .expect("build omp pool")
}

pub struct Schedule {
    pub r#static: bool,
    pub chunk: usize,
    pub num_threads: Option<usize>,
}

pub fn execute(
    team: &Team,
    bundle: &Bundle,
    args_json: &Arc<str>,
    shared: Arc<[SharedBuf]>,
    prng: Arc<[f64]>,
    sched: &Schedule,
) -> Result<Vec<RowOut>, String> {
    let nw = sched
        .num_threads
        .filter(|&k| k > 0)
        .unwrap_or(team.default_n);
    let ys = team.run(nw, {
        let bundle = bundle.clone();
        let env_args = args_json.clone();
        let env_shared = shared.clone();
        move |w| -> Result<Vec<f64>, String> {
            if w.eval_bundle(&bundle).is_err() {
                return Err("bundle eval failed".into());
            }
            let env = FrameEnv {
                args_json: env_args,
                shared: env_shared,
                prng: Arc::from(Vec::new()),
                stride: 0,
            };
            w.run_header(&bundle, &env)
        }
    })?;
    let n = ys.len();
    if n == 0 {
        return Ok(Vec::new());
    }
    if !prng.len().is_multiple_of(n) {
        return Err(format!(
            "prng count {} not divisible by {} rows",
            prng.len(),
            n
        ));
    }
    let stride = prng.len() / n;
    let ys = Arc::new(ys);

    let pool_n = nw.min(n);
    let rows: Result<Vec<RowOut>, String> = team.pool(pool_n).install(|| {
        let factory = team.factory.clone();
        let job = |ri: usize| {
            with_worker(&factory, |w| {
                run_one(w, bundle, args_json, &shared, &prng, stride, ri, ys[ri])
            })
        };
        let it = (0..n).into_par_iter();
        if sched.r#static {
            it.with_max_len(n.div_ceil(pool_n)).map(job).collect()
        } else if sched.chunk > 1 {
            it.with_min_len(sched.chunk).map(job).collect()
        } else {
            it.map(job).collect()
        }
    });

    rows
}

#[allow(clippy::too_many_arguments)]
fn run_one(
    w: &mut dyn JsWorker,
    bundle: &Bundle,
    args_json: &Arc<str>,
    shared: &Arc<[SharedBuf]>,
    prng: &Arc<[f64]>,
    stride: usize,
    row: usize,
    row_val: f64,
) -> Result<RowOut, String> {
    if w.eval_bundle(bundle).is_err() {
        return Err("bundle eval failed".into());
    }
    let env = FrameEnv {
        args_json: args_json.clone(),
        shared: shared.clone(),
        prng: prng.clone(),
        stride,
    };
    w.run_row(bundle, &env, row, row_val)
}

impl opencat_core::script::omp::OmpTeam for Team {
    fn supports_shared(&self) -> bool {
        self.shared
    }

    fn execute(
        &self,
        bundle: &Bundle,
        args_json: &Arc<str>,
        shared: Arc<[SharedBuf]>,
        prng: Arc<[f64]>,
        sched: &opencat_core::script::omp::TeamSched,
    ) -> Result<Vec<RowOut>, String> {
        execute(
            self,
            bundle,
            args_json,
            shared,
            prng,
            &Schedule {
                r#static: sched.r#static,
                chunk: sched.chunk,
                num_threads: sched.num_threads,
            },
        )
    }
}
