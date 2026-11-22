//! Content-addressed byte store (ROADMAP 2.2).
//!
//! Each distinct byte string is stored once as `Arc<[u8]>`. Objects hold an
//! [`AssetId`] plus a retain count here, so copying an object increments the
//! count and leaves the pixel allocation in place.

use std::collections::HashMap;
use std::sync::Arc;

use sha2::{Digest, Sha256};

use crate::AssetId;

#[derive(Debug)]
struct AssetEntry {
    bytes: Arc<[u8]>,
    refs: usize,
}

/// Deduplicated assets owned by a [`crate::Document`](crate::data::Document).
#[derive(Debug, Default)]
pub struct AssetStore {
    entries: HashMap<AssetId, AssetEntry>,
}

impl AssetStore {
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Inserts `bytes`, or bumps the retain count when the digest already exists.
    ///
    /// The returned id matches [`content_digest`]. A repeat insert does not
    /// allocate a second pixel buffer.
    pub fn insert(&mut self, bytes: &[u8]) -> AssetId {
        let id = content_digest(bytes);
        match self.entries.entry(id) {
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                entry.get_mut().refs += 1;
            }
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(AssetEntry {
                    bytes: Arc::<[u8]>::from(bytes),
                    refs: 1,
                });
            }
        }
        id
    }

    /// Stores `bytes` without a retain. Package load calls [`AssetStore::retain`] per user.
    pub(crate) fn stage(&mut self, bytes: &[u8]) -> AssetId {
        let id = content_digest(bytes);
        self.entries.entry(id).or_insert_with(|| AssetEntry {
            bytes: Arc::<[u8]>::from(bytes),
            refs: 0,
        });
        id
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (AssetId, &Arc<[u8]>)> {
        self.entries.iter().map(|(id, entry)| (*id, &entry.bytes))
    }

    /// Increments the retain count of an asset that is already stored.
    pub fn retain(&mut self, id: AssetId) -> bool {
        match self.entries.get_mut(&id) {
            Some(entry) => {
                entry.refs += 1;
                true
            }
            None => false,
        }
    }

    /// Drops one retain. The byte buffer is removed when the count reaches 0.
    pub fn release(&mut self, id: AssetId) {
        let Some(entry) = self.entries.get_mut(&id) else {
            return;
        };
        entry.refs = entry.refs.saturating_sub(1);
        if entry.refs == 0 {
            self.entries.remove(&id);
        }
    }

    pub fn ref_count(&self, id: AssetId) -> usize {
        self.entries.get(&id).map(|entry| entry.refs).unwrap_or(0)
    }

    /// Clones the `Arc` handle. The byte buffer stays shared.
    pub fn get(&self, id: AssetId) -> Option<Arc<[u8]>> {
        self.entries.get(&id).map(|entry| Arc::clone(&entry.bytes))
    }
}

/// SHA-256 of `bytes`, stored as [`AssetId`].
pub fn content_digest(bytes: &[u8]) -> AssetId {
    let digest = Sha256::digest(bytes);
    let mut bytes = [0u8; 32];
    bytes.copy_from_slice(&digest);
    AssetId::from_digest(bytes)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn duplicate_bytes_share_one_allocation() {
        let mut store = AssetStore::new();
        let pixels = b"\x89PNG same-pixels";
        let first = store.insert(pixels);
        let ptr = Arc::as_ptr(&store.get(first).unwrap());
        let second = store.insert(pixels);
        assert_eq!(first, second);
        assert_eq!(store.len(), 1);
        assert_eq!(store.ref_count(first), 2);
        assert_eq!(Arc::as_ptr(&store.get(first).unwrap()), ptr);
        assert_eq!(&store.get(first).unwrap()[..], pixels);
    }

    #[test]
    fn distinct_bytes_get_distinct_ids() {
        let mut store = AssetStore::new();
        let a = store.insert(b"a");
        let b = store.insert(b"b");
        assert_ne!(a, b);
        assert_eq!(store.len(), 2);
    }

    #[test]
    fn release_drops_the_buffer_at_zero() {
        let mut store = AssetStore::new();
        let id = store.insert(b"once");
        let held = store.get(id).unwrap();
        assert_eq!(Arc::strong_count(&held), 2);
        store.release(id);
        assert!(store.get(id).is_none());
        assert_eq!(Arc::strong_count(&held), 1);
        assert!(!store.retain(id));
    }
}
