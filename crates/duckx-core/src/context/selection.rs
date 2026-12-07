//! Ordered selection with an active object (ROADMAP 2.3).
//!
//! Membership is O(1). Iteration follows selection order, oldest first.

use indexmap::IndexSet;

use crate::ObjectId;

/// Selected objects plus the one operators treat as active (and optional key object).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    order: IndexSet<ObjectId>,
    active: Option<ObjectId>,
    key: Option<ObjectId>,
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

    /// Optional Key Object used as a stationary anchor during multi-object alignment.
    pub fn key(&self) -> Option<ObjectId> {
        self.key
    }

    /// Sets or clears the Key Object.
    ///
    /// Setting `Some(id)` requires at least 2 selected objects and `id` to be selected.
    pub fn set_key(&mut self, id: Option<ObjectId>) -> bool {
        match id {
            Some(target) => {
                if self.order.len() < 2 || !self.order.contains(&target) {
                    return false;
                }
                if self.key == Some(target) {
                    return false;
                }
                self.key = Some(target);
                true
            }
            None => {
                if self.key.is_none() {
                    return false;
                }
                self.key = None;
                true
            }
        }
    }

    /// Toggles `id` as the Key Object (clears if already key; otherwise sets if eligible).
    pub fn toggle_key(&mut self, id: ObjectId) -> bool {
        if self.key == Some(id) {
            self.key = None;
            true
        } else {
            self.set_key(Some(id))
        }
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = ObjectId> + '_ {
        self.order.iter().copied()
    }

    /// Replaces the selection with a single object and makes it active.
    pub fn select_only(&mut self, id: ObjectId) {
        self.order.clear();
        self.order.insert(id);
        self.active = Some(id);
        self.key = None;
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
        if self.key == Some(id) || self.order.len() < 2 {
            self.key = None;
        }
        removed
    }

    pub fn clear(&mut self) {
        self.order.clear();
        self.active = None;
        self.key = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn oid(index: u32) -> ObjectId {
        ObjectId::from_parts(index, 1).unwrap()
    }

    #[test]
    fn key_object_requires_multi_selection_and_clears_on_shrink_or_replace() {
        let mut sel = Selection::new();
        let a = oid(0);
        let b = oid(1);
        let c = oid(2);

        sel.select_only(a);
        assert!(!sel.set_key(Some(a)));
        assert_eq!(sel.key(), None);

        sel.select_add(b);
        assert!(!sel.set_key(Some(c)));
        assert!(sel.set_key(Some(a)));
        assert_eq!(sel.key(), Some(a));
        assert!(!sel.set_key(Some(a)));

        assert!(sel.toggle_key(b));
        assert_eq!(sel.key(), Some(b));
        assert!(sel.toggle_key(b));
        assert_eq!(sel.key(), None);

        assert!(sel.set_key(Some(a)));
        sel.select_add(c);
        assert_eq!(sel.key(), Some(a));

        assert!(sel.deselect(a));
        assert_eq!(sel.key(), None);

        assert!(sel.set_key(Some(b)));
        assert!(sel.deselect(c));
        assert_eq!(sel.key(), None);

        sel.select_add(a);
        assert!(sel.set_key(Some(b)));
        sel.select_only(a);
        assert_eq!(sel.key(), None);

        sel.select_add(b);
        assert!(sel.set_key(Some(b)));
        sel.clear();
        assert_eq!(sel.key(), None);
    }
}
