//! Incremental AABB index (ROADMAP 2.6).
//!
//! Each object occupies one envelope. Moving or deleting an object updates
//! only that envelope. Viewport queries and hit tests read the tree instead
//! of scanning every object.

use std::collections::HashMap;

use rstar::{AABB, RTree, RTreeObject};

use crate::ObjectId;
use crate::math::{Aabb, Vec2};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Item {
    id: ObjectId,
    z: i32,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
}

impl Item {
    fn new(id: ObjectId, z: i32, aabb: Aabb) -> Self {
        let (min_x, max_x) = ordered(aabb.min.x, aabb.max.x);
        let (min_y, max_y) = ordered(aabb.min.y, aabb.max.y);
        Self {
            id,
            z,
            min_x,
            min_y,
            max_x,
            max_y,
        }
    }

    fn aabb(self) -> Aabb {
        Aabb {
            min: Vec2::new(self.min_x, self.min_y),
            max: Vec2::new(self.max_x, self.max_y),
        }
    }

    fn rank(&self) -> (i32, u32, u32) {
        (self.z, self.id.index(), self.id.generation())
    }
}

impl RTreeObject for Item {
    type Envelope = AABB<[f32; 2]>;

    fn envelope(&self) -> Self::Envelope {
        AABB::from_corners([self.min_x, self.min_y], [self.max_x, self.max_y])
    }
}

fn ordered(a: f32, b: f32) -> (f32, f32) {
    if a <= b { (a, b) } else { (b, a) }
}

fn envelope_of(aabb: Aabb) -> AABB<[f32; 2]> {
    let (min_x, max_x) = ordered(aabb.min.x, aabb.max.x);
    let (min_y, max_y) = ordered(aabb.min.y, aabb.max.y);
    AABB::from_corners([min_x, min_y], [max_x, max_y])
}

/// R-tree of object bounds, keyed by [`ObjectId`].
#[derive(Clone, Debug)]
pub struct SpatialIndex {
    tree: RTree<Item>,
    items: HashMap<ObjectId, Item>,
}

impl SpatialIndex {
    pub fn new() -> Self {
        Self {
            tree: RTree::new(),
            items: HashMap::new(),
        }
    }

    pub fn upsert(&mut self, id: ObjectId, z: i32, aabb: Aabb) {
        let item = Item::new(id, z, aabb);
        if let Some(old) = self.items.insert(id, item) {
            if old == item {
                return;
            }
            self.tree.remove(&old);
        }
        self.tree.insert(item);
    }

    pub fn remove(&mut self, id: ObjectId) {
        if let Some(old) = self.items.remove(&id) {
            self.tree.remove(&old);
        }
    }

    /// Objects whose bounds meet `bounds`, back-to-front.
    pub fn query(&self, bounds: Aabb) -> Vec<ObjectId> {
        let envelope = envelope_of(bounds);
        let mut hits: Vec<Item> = self
            .tree
            .locate_in_envelope_intersecting(&envelope)
            .copied()
            .filter(|item| item.aabb().intersects(bounds))
            .collect();
        hits.sort_by_key(Item::rank);
        hits.into_iter().map(|item| item.id).collect()
    }

    /// The front-most object whose bounds contain `point`.
    #[allow(dead_code)]
    pub fn hit_test(&self, point: Vec2) -> Option<ObjectId> {
        self.hits_at(point).into_iter().next()
    }

    /// Objects whose bounds contain `point`, front-most first.
    pub fn hits_at(&self, point: Vec2) -> Vec<ObjectId> {
        let envelope = AABB::from_point([point.x, point.y]);
        let mut hits: Vec<Item> = self
            .tree
            .locate_in_envelope_intersecting(&envelope)
            .copied()
            .filter(|item| item.aabb().contains(point))
            .collect();
        hits.sort_by_key(|b| std::cmp::Reverse(b.rank()));
        hits.into_iter().map(|item| item.id).collect()
    }
}

impl Default for SpatialIndex {
    fn default() -> Self {
        Self::new()
    }
}
