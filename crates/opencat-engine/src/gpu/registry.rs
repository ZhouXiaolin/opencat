
use std::any::Any;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use super::NativeTexture;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextureId(u64);

impl TextureId {
    pub fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    pub fn raw(self) -> u64 {
        self.0
    }
}

struct Entry {
    native: NativeTexture,
    _keepalive: Box<dyn Any + Send>,
}

#[derive(Default)]
pub struct TextureRegistry {
    entries: Mutex<HashMap<u64, Entry>>,
    next: AtomicU64,
}

impl TextureRegistry {
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            next: AtomicU64::new(1),
        }
    }

    pub fn publish(&self, native: NativeTexture, keepalive: Box<dyn Any + Send>) -> TextureId {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.entries
            .lock()
            .expect("texture registry poisoned")
            .insert(
                id,
                Entry {
                    native,
                    _keepalive: keepalive,
                },
            );
        TextureId(id)
    }

    pub fn resolve(&self, id: TextureId) -> Option<NativeTexture> {
        self.entries
            .lock()
            .expect("texture registry poisoned")
            .get(&id.0)
            .map(|entry| entry.native)
    }

    pub fn release(&self, id: TextureId) {
        let _ = self
            .entries
            .lock()
            .expect("texture registry poisoned")
            .remove(&id.0);
    }

    pub fn len(&self) -> usize {
        self.entries
            .lock()
            .expect("texture registry poisoned")
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
