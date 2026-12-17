use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock};

struct EnvCache {
    flags: Mutex<HashMap<&'static str, bool>>,
    pairs: Mutex<HashMap<(&'static str, &'static str), bool>>,
    values: Mutex<HashMap<&'static str, Option<String>>>,
}

static CACHE: OnceLock<EnvCache> = OnceLock::new();

fn cache() -> &'static EnvCache {
    CACHE.get_or_init(|| EnvCache {
        flags: Mutex::new(HashMap::new()),
        pairs: Mutex::new(HashMap::new()),
        values: Mutex::new(HashMap::new()),
    })
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

pub fn flag(name: &'static str) -> bool {
    let mut map = lock(&cache().flags);
    if let Some(hit) = map.get(name) {
        return *hit;
    }
    let present = std::env::var_os(name).is_some();
    map.insert(name, present);
    present
}

pub fn is(name: &'static str, value: &'static str) -> bool {
    let mut map = lock(&cache().pairs);
    if let Some(hit) = map.get(&(name, value)) {
        return *hit;
    }
    let result = std::env::var_os(name).is_some_and(|v| v == value);
    map.insert((name, value), result);
    result
}

pub fn value(name: &'static str) -> Option<String> {
    let mut map = lock(&cache().values);
    if let Some(hit) = map.get(name) {
        return hit.clone();
    }
    let result = std::env::var(name).ok();
    map.insert(name, result.clone());
    result
}