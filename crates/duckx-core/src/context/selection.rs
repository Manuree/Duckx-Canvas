//! Ordered selection with an active object (ROADMAP 2.3).
//!
//! Membership is O(1). Iteration follows selection order, oldest first.

use indexmap::IndexSet;

use crate::ObjectId;

/// Selected objects plus the one operators treat as active.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    order: IndexSet<ObjectId>,
    active: Option<ObjectId>,
}

impl Selection {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn contains(&self, id: ObjectId) -> bool {
        self.order.contains(&id)
    }

    pub fn active(&self) -> Option<ObjectId> {
        self.active
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = ObjectId> + '_ {
        self.order.iter().copied()
    }

    /// Replaces the selection with a single object and makes it active.
    pub fn select_only(&mut self, id: ObjectId) {
        self.order.clear();
        self.order.insert(id);
        self.active = Some(id);
    }

    /// Adds `id` at the end of the order and makes it active.
    ///
    /// An id that is already selected moves to the end.
    pub fn select_add(&mut self, id: ObjectId) {
        self.order.shift_remove(&id);
        self.order.insert(id);
        self.active = Some(id);
    }

    /// Removes `id`. When it was active, the newest remaining object becomes active.
    pub fn deselect(&mut self, id: ObjectId) -> bool {
        let removed = self.order.shift_remove(&id);
        if self.active == Some(id) {
            self.active = self.order.iter().next_back().copied();
        }
        removed
    }

    pub fn clear(&mut self) {
        self.order.clear();
        self.active = None;
    }
}
