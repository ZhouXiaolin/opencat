
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use anyhow::{Result, bail};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct GeneratedImageId(pub u64);

impl GeneratedImageId {
    pub fn from_key(key: &str) -> Self {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut hasher);
        GeneratedImageId(hasher.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GpuImageHandle {
    pub token: u64,
}

#[derive(Clone, Debug)]
pub struct GeneratedImageEntry {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
}

impl GeneratedImageEntry {
    fn dimensions_match(&self, width: u32, height: u32) -> bool {
        self.width == width && self.height == height
    }
}

#[derive(Clone, Debug, Default)]
pub struct GeneratedImageTable {
    entries: HashMap<GeneratedImageId, GeneratedImageEntry>,
    last_seen: HashMap<GeneratedImageId, u64>,
    clock: u64,
    max_age_frames: u32,
    plan_refs: std::collections::HashSet<GeneratedImageId>,
}

impl GeneratedImageTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_max_age(max_age_frames: usize) -> Self {
        Self {
            entries: HashMap::new(),
            last_seen: HashMap::new(),
            clock: 0,
            max_age_frames: max_age_frames.min(u32::MAX as usize) as u32,
            plan_refs: Default::default(),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, id: &GeneratedImageId) -> Option<&GeneratedImageEntry> {
        self.entries.get(id)
    }

    pub fn advance_frame(&mut self, frame_index: u64) {
        self.clock = frame_index;
        for id in &self.plan_refs {
            if self.entries.contains_key(id) {
                self.last_seen.insert(*id, self.clock);
            }
        }
        let max_age = self.max_age_frames as u64;
        let dead: Vec<GeneratedImageId> = self
            .last_seen
            .iter()
            .filter(|(_, seen)| frame_index.saturating_sub(**seen) > max_age)
            .map(|(id, _)| *id)
            .collect();
        for id in dead {
            self.entries.remove(&id);
            self.last_seen.remove(&id);
        }
    }

    pub fn touch(&mut self, id: GeneratedImageId) {
        if self.entries.contains_key(&id) {
            self.last_seen.insert(id, self.clock);
        }
    }

    pub fn note_plan_refs(&mut self, ids: impl IntoIterator<Item = GeneratedImageId>) {
        self.plan_refs = ids.into_iter().collect();
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.last_seen.clear();
        self.clock = 0;
        self.plan_refs.clear();
    }

    pub fn insert(
        &mut self,
        id: GeneratedImageId,
        width: u32,
        height: u32,
        rgba: Arc<[u8]>,
    ) -> Result<()> {
        self.insert_impl(id, width, height, rgba, true)
    }

    pub fn insert_placeholder(
        &mut self,
        id: GeneratedImageId,
        width: u32,
        height: u32,
    ) -> Result<()> {
        self.insert_impl(id, width, height, Arc::from(Vec::new()), false)
    }

    fn insert_impl(
        &mut self,
        id: GeneratedImageId,
        width: u32,
        height: u32,
        rgba: Arc<[u8]>,
        validate_len: bool,
    ) -> Result<()> {
        if validate_len {
            let expected_len = width as usize * height as usize * 4;
            if rgba.len() != expected_len {
                bail!(
                    "generated image {id:?}: rgba length {} does not match {}x{} (expected {})",
                    rgba.len(),
                    width,
                    height,
                    expected_len
                );
            }
        }
        if let Some(existing) = self.entries.get(&id) {
            let dims_match = existing.dimensions_match(width, height);
            if dims_match && existing.rgba.as_ref() == rgba.as_ref() {
                self.last_seen.insert(id, self.clock);
                return Ok(());
            }
            bail!(GeneratedImageCollision {
                id,
                existing_width: existing.width,
                existing_height: existing.height,
                new_width: width,
                new_height: height,
                rgba_mismatch: dims_match,
            });
        }
        self.entries
            .insert(id, GeneratedImageEntry { width, height, rgba });
        self.last_seen.insert(id, self.clock);
        Ok(())
    }
}

#[derive(Debug)]
pub struct GeneratedImageCollision {
    pub id: GeneratedImageId,
    pub existing_width: u32,
    pub existing_height: u32,
    pub new_width: u32,
    pub new_height: u32,
    pub rgba_mismatch: bool,
}

impl fmt::Display for GeneratedImageCollision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.rgba_mismatch {
            write!(
                f,
                "generated image collision on {:?}: same {}x{} but RGBA content differs",
                self.id, self.existing_width, self.existing_height
            )
        } else {
            write!(
                f,
                "generated image collision on {:?}: existing {}x{} vs new {}x{}",
                self.id, self.existing_width, self.existing_height, self.new_width, self.new_height
            )
        }
    }
}

impl std::error::Error for GeneratedImageCollision {}
