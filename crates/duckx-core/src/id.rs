//! Generational handles and content-addressed asset ids (ROADMAP 2.1).
//!
//! [`ObjectId`], [`LinkId`], and [`ConnectionId`] are slot + generation keys.
//! Removing a value bumps the generation, so a stale key never resolves to a
//! newer occupant of the same slot.
//!
//! [`AssetId`] is a 32-byte digest of asset bytes. It is not a slot key:
//! two inserts of the same bytes share one id, and undo must not clone pixels.

use std::fmt;
use std::hash::Hash;
use std::marker::PhantomData;
use std::num::NonZeroU32;

/// Slot index plus a generation that starts at 1.
///
/// Generation 0 is not a live id. `Option<GenerationalId>` stays 8 bytes
/// because the generation is [`NonZeroU32`].
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct GenerationalId {
    index: u32,
    generation: NonZeroU32,
}

impl GenerationalId {
    /// Builds an id from raw parts. Returns `None` when `generation` is 0.
    pub fn from_parts(index: u32, generation: u32) -> Option<Self> {
        Some(Self {
            index,
            generation: NonZeroU32::new(generation)?,
        })
    }

    pub fn index(self) -> u32 {
        self.index
    }

    pub fn generation(self) -> u32 {
        self.generation.get()
    }
}

impl fmt::Debug for GenerationalId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.index, self.generation)
    }
}

/// Key stored in an [`Arena`].
pub trait ArenaKey: Copy + Eq + Hash + fmt::Debug {
    fn from_raw(raw: GenerationalId) -> Self;
    fn raw(self) -> GenerationalId;
}

macro_rules! generational_key {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash)]
        pub struct $name(GenerationalId);

        impl $name {
            pub fn from_parts(index: u32, generation: u32) -> Option<Self> {
                Some(Self(GenerationalId::from_parts(index, generation)?))
            }

            pub fn index(self) -> u32 {
                self.0.index()
            }

            pub fn generation(self) -> u32 {
                self.0.generation()
            }
        }

        impl ArenaKey for $name {
            fn from_raw(raw: GenerationalId) -> Self {
                Self(raw)
            }

            fn raw(self) -> GenerationalId {
                self.0
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({:?})", stringify!($name), self.0)
            }
        }
    };
}

generational_key! {
    /// Identity of a canvas object. Lookup is O(1) in [`Arena<ObjectId, _>`].
    ObjectId
}

generational_key! {
    /// Identity of a visual link. A link carries no node data.
    LinkId
}

generational_key! {
    /// Identity of a node-graph connection. Distinct from [`LinkId`].
    ConnectionId
}

generational_key! {
    /// Identity of an object payload record. Pixel bytes stay in the asset store.
    PayloadId
}

/// Content digest of asset bytes (32 bytes). Not a generational slot key.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct AssetId([u8; 32]);

impl AssetId {
    pub const LEN: usize = 32;

    pub fn from_digest(digest: [u8; 32]) -> Self {
        Self(digest)
    }

    pub fn as_bytes(self) -> [u8; 32] {
        self.0
    }
}

impl fmt::Debug for AssetId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AssetId(")?;
        for byte in &self.0[..4] {
            write!(f, "{byte:02x}")?;
        }
        write!(f, "…)")
    }
}

impl fmt::Display for AssetId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in &self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
struct Slot<V> {
    /// Live key generation, or the next one to issue while vacant.
    generation: NonZeroU32,
    value: Option<V>,
    /// Vacant padding created while placing a higher index from a file.
    fresh: bool,
    /// Highest generation ever live here. A removal always moves past it.
    issued: NonZeroU32,
}

/// Generational arena. A key from one `K` cannot address an arena of another `K`.
#[derive(Clone, Debug)]
pub struct Arena<K, V> {
    slots: Vec<Slot<V>>,
    free: Vec<u32>,
    len: usize,
    _key: PhantomData<fn() -> K>,
}

impl<K, V> Default for Arena<K, V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K, V> Arena<K, V> {
    pub fn new() -> Self {
        Self {
            slots: Vec::new(),
            free: Vec::new(),
            len: 0,
            _key: PhantomData,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl<K: ArenaKey, V> Arena<K, V> {
    pub fn insert(&mut self, value: V) -> K {
        if let Some(index) = self.free.pop() {
            let slot = &mut self.slots[index as usize];
            debug_assert!(slot.value.is_none());
            debug_assert!(slot.fresh || slot.generation > slot.issued);
            slot.value = Some(value);
            slot.fresh = false;
            slot.issued = slot.generation;
            self.len += 1;
            return K::from_raw(GenerationalId {
                index,
                generation: slot.generation,
            });
        }

        let index = u32::try_from(self.slots.len()).expect("arena index exceeds u32");
        let generation = NonZeroU32::MIN;
        self.slots.push(Slot {
            generation,
            value: Some(value),
            fresh: false,
            issued: generation,
        });
        self.len += 1;
        K::from_raw(GenerationalId { index, generation })
    }

    pub fn get(&self, key: K) -> Option<&V> {
        let slot = self.slot(key)?;
        slot.value.as_ref()
    }

    pub fn get_mut(&mut self, key: K) -> Option<&mut V> {
        let slot = self.slot_mut(key)?;
        slot.value.as_mut()
    }

    pub fn contains(&self, key: K) -> bool {
        self.get(key).is_some()
    }

    /// Removes the value when `key` is still live. A stale key returns `None`
    /// and leaves the arena unchanged.
    pub fn remove(&mut self, key: K) -> Option<V> {
        let raw = key.raw();
        let slot = self.slots.get_mut(raw.index as usize)?;
        if slot.generation != raw.generation {
            return None;
        }
        let value = slot.value.take()?;
        self.len -= 1;
        match bump_generation(slot.issued) {
            Some(next) => {
                slot.generation = next;
                self.free.push(raw.index);
            }
            None => {
                // Generation cannot advance past u32::MAX. Leave the slot
                // vacant and off the free list so the last key stays dead.
            }
        }
        Some(value)
    }

    /// Puts `value` back under a key this slot issued before, while the slot is vacant.
    ///
    /// Undo uses it to bring the same generational id back, even after the
    /// index was reused and freed again in between. The next removal still
    /// moves past every generation the slot has issued.
    pub fn restore(&mut self, key: K, value: V) -> bool {
        let raw = key.raw();
        let Some(slot) = self.slots.get_mut(raw.index as usize) else {
            return false;
        };
        if slot.value.is_some() || slot.fresh || raw.generation > slot.issued {
            return false;
        }
        let Some(free_at) = self.free.iter().rposition(|index| *index == raw.index) else {
            return false;
        };
        self.free.swap_remove(free_at);
        slot.generation = raw.generation;
        slot.value = Some(value);
        slot.fresh = false;
        self.len += 1;
        true
    }

    /// Places `value` at `key`, creating vacant holes for a package load.
    ///
    /// A hole that has never held a value accepts the file's generation.
    /// A slot that was removed still requires [`Arena::restore`].
    pub fn insert_at(&mut self, key: K, value: V) -> bool {
        let raw = key.raw();
        let index = raw.index as usize;
        if index > 1_000_000 {
            return false;
        }
        while self.slots.len() <= index {
            let pad = self.slots.len() as u32;
            self.slots.push(Slot {
                generation: NonZeroU32::MIN,
                value: None,
                fresh: true,
                issued: NonZeroU32::MIN,
            });
            self.free.push(pad);
        }
        let slot = &mut self.slots[index];
        if slot.value.is_some() || (!slot.fresh && slot.generation != raw.generation) {
            return false;
        }
        let Some(free_at) = self.free.iter().rposition(|slot| *slot == raw.index) else {
            return false;
        };
        self.free.swap_remove(free_at);
        slot.generation = raw.generation;
        slot.value = Some(value);
        slot.fresh = false;
        slot.issued = slot.issued.max(raw.generation);
        self.len += 1;
        true
    }

    pub fn iter(&self) -> impl Iterator<Item = (K, &V)> {
        self.slots.iter().enumerate().filter_map(|(index, slot)| {
            let value = slot.value.as_ref()?;
            let key = K::from_raw(GenerationalId {
                index: index as u32,
                generation: slot.generation,
            });
            Some((key, value))
        })
    }

    fn slot(&self, key: K) -> Option<&Slot<V>> {
        let raw = key.raw();
        let slot = self.slots.get(raw.index as usize)?;
        (slot.generation == raw.generation).then_some(slot)
    }

    fn slot_mut(&mut self, key: K) -> Option<&mut Slot<V>> {
        let raw = key.raw();
        let slot = self.slots.get_mut(raw.index as usize)?;
        (slot.generation == raw.generation).then_some(slot)
    }
}

fn bump_generation(generation: NonZeroU32) -> Option<NonZeroU32> {
    let next = generation.get().checked_add(1)?;
    NonZeroU32::new(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_get_and_remove() {
        let mut objects: Arena<ObjectId, &str> = Arena::new();
        let id = objects.insert("rect");
        assert_eq!(id.index(), 0);
        assert_eq!(id.generation(), 1);
        assert_eq!(objects.get(id), Some(&"rect"));
        assert_eq!(objects.len(), 1);
        assert_eq!(objects.remove(id), Some("rect"));
        assert!(objects.is_empty());
        assert_eq!(objects.get(id), None);
        assert_eq!(objects.remove(id), None);
    }

    #[test]
    fn restore_revives_the_same_key_until_the_slot_is_reused() {
        let mut objects: Arena<ObjectId, &str> = Arena::new();
        let id = objects.insert("rect");
        assert_eq!(objects.remove(id), Some("rect"));
        assert!(objects.restore(id, "rect"));
        assert_eq!(objects.get(id), Some(&"rect"));
        assert_eq!(objects.remove(id), Some("rect"));
        let reused = objects.insert("other");
        assert!(!objects.restore(id, "rect"));
        assert_eq!(objects.get(reused), Some(&"other"));
    }

    #[test]
    fn restore_after_reuse_and_free_keeps_stale_keys_dead() {
        let mut objects: Arena<ObjectId, &str> = Arena::new();
        let old = objects.insert("old");
        objects.remove(old);
        let reused = objects.insert("reused");
        objects.remove(reused);
        assert!(objects.restore(old, "old"));
        assert_eq!(objects.get(old), Some(&"old"));
        assert_eq!(objects.get(reused), None);

        objects.remove(old);
        let next = objects.insert("next");
        assert_eq!(next.index(), old.index());
        assert!(next.generation() > reused.generation());
        assert_eq!(objects.get(old), None);
        assert_eq!(objects.get(reused), None);
        assert!(!objects.restore(ObjectId::from_parts(0, 99).unwrap(), "never issued"));
    }

    #[test]
    fn insert_at_keeps_the_file_id_and_leaves_holes_free() {
        let mut objects: Arena<ObjectId, &str> = Arena::new();
        let id = ObjectId::from_parts(2, 4).unwrap();
        assert!(objects.insert_at(id, "from-file"));
        assert_eq!(objects.get(id), Some(&"from-file"));
        let hole = objects.insert("hole");
        assert_ne!(hole, id);
        assert_eq!(objects.get(hole), Some(&"hole"));
        assert!(!objects.insert_at(id, "again"));
    }

    #[test]
    fn reused_slot_rejects_the_stale_key() {
        let mut links: Arena<LinkId, i32> = Arena::new();
        let first = links.insert(1);
        assert_eq!(links.remove(first), Some(1));
        let second = links.insert(2);
        assert_eq!(first.index(), second.index());
        assert_ne!(first.generation(), second.generation());
        assert_eq!(links.get(first), None);
        assert_eq!(links.get(second), Some(&2));
    }

    #[test]
    fn get_mut_updates_the_live_value() {
        let mut connections: Arena<ConnectionId, i32> = Arena::new();
        let id = connections.insert(4);
        *connections.get_mut(id).unwrap() = 9;
        assert_eq!(connections.get(id), Some(&9));
    }

    #[test]
    fn iter_skips_vacant_slots() {
        let mut objects: Arena<ObjectId, &'static str> = Arena::new();
        let a = objects.insert("a");
        let b = objects.insert("b");
        let c = objects.insert("c");
        objects.remove(b);
        let live: Vec<_> = objects.iter().map(|(_, value)| *value).collect();
        assert_eq!(live, ["a", "c"]);
        assert!(objects.contains(a));
        assert!(!objects.contains(b));
        assert!(objects.contains(c));
    }

    #[test]
    fn unknown_index_is_absent() {
        let objects: Arena<ObjectId, u8> = Arena::new();
        let key = ObjectId::from_parts(3, 1).unwrap();
        assert_eq!(objects.get(key), None);
        assert!(ObjectId::from_parts(0, 0).is_none());
    }

    #[test]
    fn saturated_generation_is_not_recycled() {
        let mut objects: Arena<ObjectId, &'static str> = Arena::new();
        let id = objects.insert("last");
        objects.slots[0].generation = NonZeroU32::MAX;
        objects.slots[0].issued = NonZeroU32::MAX;
        let saturated = ObjectId::from_raw(GenerationalId {
            index: 0,
            generation: NonZeroU32::MAX,
        });
        assert_eq!(objects.remove(saturated), Some("last"));
        assert!(objects.free.is_empty());
        let fresh = objects.insert("next");
        assert_eq!(fresh.index(), 1);
        assert_eq!(objects.get(id), None);
        assert_eq!(objects.get(saturated), None);
        assert_eq!(objects.get(fresh), Some(&"next"));
    }

    #[test]
    fn asset_id_is_the_digest_not_a_slot() {
        let digest = [7u8; 32];
        let id = AssetId::from_digest(digest);
        assert_eq!(id.as_bytes(), digest);
        assert_eq!(id, AssetId::from_digest(digest));
        assert_ne!(id, AssetId::from_digest([8u8; 32]));
        assert_eq!(
            id.to_string(),
            "0707070707070707070707070707070707070707070707070707070707070707"
        );
    }
}
