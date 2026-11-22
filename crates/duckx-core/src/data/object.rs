//! Canvas object record (ROADMAP 2.2).
//!
//! The object is the entity. Kind-specific fields live in a payload addressed
//! by [`PayloadId`]. The [`ObjectId`] itself is the arena key, not a field.

use crate::math::Transform2D;
use crate::{ObjectId, PayloadId};

/// One canvas entity.
#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    name: String,
    parent: Option<ObjectId>,
    transform: Transform2D,
    z_index: i32,
    payload: PayloadId,
    generation: u64,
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
        }
    }

    pub fn name(&self) -> &str {
        &self.name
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
