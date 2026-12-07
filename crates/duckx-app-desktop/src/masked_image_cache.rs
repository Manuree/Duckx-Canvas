//! GPU cache of baked masked images, keyed by a caller-defined `K`.
//!
//! Owns textures (`window.drop_image` on replace / stale). Bake budget and
//! fingerprint hashing stay with the caller (Comic keeps its loop in
//! `images::sync_comic_panels`) so a second canvas consumer can share this
//! type without forcing a shared walker yet.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::sync::Arc;

use duckx_render::BakedMaskedImage;
use gpui::{RenderImage, Window};

use crate::images::upload_rgba;

/// GPU-resident masked image plus its bake AABB.
#[derive(Clone)]
pub struct CachedMaskedImage {
    pub texture: Arc<RenderImage>,
    pub aabb: (f32, f32, f32, f32),
}

struct Entry {
    image: CachedMaskedImage,
    fingerprint: u64,
}

/// GPU cache of baked masked images.
pub struct MaskedImageCache<K> {
    entries: HashMap<K, Entry>,
}

impl<K: Copy + Eq + Hash> MaskedImageCache<K> {
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }

    /// Return the texture when `fingerprint` matches. No upload.
    pub fn get_fresh(&self, key: &K, fingerprint: u64) -> Option<CachedMaskedImage> {
        self.entries
            .get(key)
            .and_then(|entry| (entry.fingerprint == fingerprint).then(|| entry.image.clone()))
    }

    /// Upload `baked`, replace any previous texture (`window.drop_image`).
    pub fn insert(
        &mut self,
        window: &mut Window,
        key: K,
        fingerprint: u64,
        baked: &BakedMaskedImage,
    ) -> Option<CachedMaskedImage> {
        let texture = upload_rgba(baked.width, baked.height, &baked.rgba)?;
        let image = CachedMaskedImage {
            texture,
            aabb: baked.aabb,
        };
        if let Some(old) = self.entries.insert(
            key,
            Entry {
                image: image.clone(),
                fingerprint,
            },
        ) {
            let _ = window.drop_image(old.image.texture);
        }
        Some(image)
    }

    /// `window.drop_image` every key not in `live`, then remove them. Returns `true` if any key was dropped.
    pub fn retain_live(&mut self, window: &mut Window, live: &HashSet<K>) -> bool {
        let stale: Vec<K> = self
            .entries
            .keys()
            .copied()
            .filter(|k| !live.contains(k))
            .collect();
        let removed = !stale.is_empty();
        for key in stale {
            if let Some(old) = self.entries.remove(&key) {
                let _ = window.drop_image(old.image.texture);
            }
        }
        removed
    }

    #[allow(dead_code)] // handy for single-key lookups outside map clones
    pub fn get(&self, key: &K) -> Option<&CachedMaskedImage> {
        self.entries.get(key).map(|e| &e.image)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&K, &CachedMaskedImage)> {
        self.entries.iter().map(|(k, e)| (k, &e.image))
    }
}

impl<K: Copy + Eq + Hash> Default for MaskedImageCache<K> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_cache_has_no_fresh_entries() {
        let cache = MaskedImageCache::<u32>::new();
        assert!(cache.get_fresh(&1, 99).is_none());
        assert!(cache.get(&1).is_none());
    }
}
