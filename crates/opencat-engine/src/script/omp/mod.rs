
pub use opencat_core::script::omp::{omp_prep, protocol, route, transform};

#[cfg(feature = "js-quickjs")]
pub mod rq_team;
pub mod team;
#[cfg(feature = "js-v8")]
pub mod v8_team;

use std::sync::Arc;

use serde_json::Value as JsonValue;

use opencat_core::script::recorder::MutationStore;

#[cfg(feature = "js-quickjs")]
use rq_team::global_team;
#[cfg(feature = "js-v8")]
use v8_team::global_team;

pub fn omp_take(
    store: &mut MutationStore,
    ir: &JsonValue,
    args: &[JsonValue],
    shared: Arc<[protocol::SharedBuf]>,
    prng: &[f64],
    writes: &mut Vec<protocol::IsolateWrite>,
    reds: &mut Vec<f64>,
) -> bool {
    opencat_core::script::omp::omp_take(
        global_team(),
        store,
        ir,
        args,
        shared,
        prng,
        writes,
        reds,
    )
}
