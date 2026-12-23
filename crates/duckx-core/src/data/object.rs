//! Canvas object record (ROADMAP 2.2).
//!
//! The object is the entity. Kind-specific fields live in a payload addressed
//! by [`PayloadId`]. The [`ObjectId`] itself is the arena key, not a field.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::math::Transform2D;
use crate::{ObjectId, PayloadId};

/// Mints a process-unique identity that survives save/load.
///
/// Frame sync matches members across documents by this key, so it must be
/// stable for the lifetime of an object and only change when the object is
/// duplicated or pasted as an independent copy.
pub(crate) fn new_object_key() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() as u64)
        .unwrap_or(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    format!("k{nanos:016x}{seq:08x}{pid:08x}")
}

/// One canvas entity.
#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    name: String,
    parent: Option<ObjectId>,
    transform: Transform2D,
    z_index: i32,
    payload: PayloadId,
    generation: u64,
    key: String,
    meta: BTreeMap<String, serde_json::Value>,
    /// Original imported filename for asset-backed objects. Survives rename.
    original_name: String,
}

impl Object {
    pub(crate) fn new(
        name: String,
        parent: Option<ObjectId>,
        transform: Transform2D,
        z_index: i32,
        payload: PayloadId,
    ) -> Self {
        Self {
            name,
            parent,
            transform,
            z_index,
            payload,
            generation: 1,
            key: new_object_key(),
            meta: BTreeMap::new(),
            original_name: String::new(),
        }
    }

    /// Replaces the generated key with one read from a package. An empty key
    /// leaves the generated identity in place.
    pub(crate) fn with_key(mut self, key: String) -> Self {
        self.set_key(key);
        self
    }

    pub(crate) fn with_meta(mut self, meta: BTreeMap<String, serde_json::Value>) -> Self {
        self.meta = meta;
        self
    }

    pub(crate) fn with_original_name(mut self, original_name: String) -> Self {
        self.original_name = original_name;
        self
    }

    pub(crate) fn set_key(&mut self, key: String) {
        if !key.is_empty() {
            self.key = key;
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Stable identity used to match frame members across documents.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// Original imported filename, when this object was created from a file.
    pub fn original_name(&self) -> &str {
        &self.original_name
    }

    pub(crate) fn set_original_name(&mut self, original_name: String) -> bool {
        if self.original_name == original_name {
            return false;
        }
        self.original_name = original_name;
        self.bump();
        true
    }

    /// Extension/plugin metadata attached to this object (namespaced by caller, e.g. `"plugin.myext"`).
    pub fn meta(&self) -> &BTreeMap<String, serde_json::Value> {
        &self.meta
    }

    pub fn meta_get(&self, key: &str) -> Option<&serde_json::Value> {
        self.meta.get(key)
    }

    pub(crate) fn set_meta(&mut self, key: String, value: Option<serde_json::Value>) -> bool {
        let changed = match value {
            Some(v) => {
                if self.meta.get(&key) == Some(&v) {
                    return false;
                }
                self.meta.insert(key, v);
                true
            }
            None => self.meta.remove(&key).is_some(),
        };
        if changed {
            self.bump();
        }
        changed
    }

    pub fn parent(&self) -> Option<ObjectId> {
        self.parent
    }

    pub fn transform(&self) -> Transform2D {
        self.transform
    }

    pub fn z_index(&self) -> i32 {
        self.z_index
    }

    pub fn payload(&self) -> PayloadId {
        self.payload
    }

    /// Bumps when this object's own fields change. Other objects keep theirs.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn set_generation(&mut self, generation: u64) {
        self.generation = generation;
    }

    pub(crate) fn set_name(&mut self, name: String) -> bool {
        if self.name == name {
            return false;
        }
        self.name = name;
        self.bump();
        true
    }

    pub(crate) fn set_parent(&mut self, parent: Option<ObjectId>) {
        if self.parent != parent {
            self.parent = parent;
            self.bump();
        }
    }

    pub(crate) fn bump_generation(&mut self) {
        self.bump();
    }

    pub(crate) fn set_z_index(&mut self, z_index: i32) {
        self.z_index = z_index;
    }

    /// Updates placement. A translation-only change keeps `generation` so a
    /// local-space tessellation cache can stay warm.
    pub(crate) fn set_transform(&mut self, transform: Transform2D) {
        if self.transform == transform {
            return;
        }
        let shape_changed = self.transform.rotation != transform.rotation
            || self.transform.scale != transform.scale;
        self.transform = transform;
        if shape_changed {
            self.bump();
        }
    }

    fn bump(&mut self) {
        self.generation = self.generation.saturating_add(1);
    }
}
