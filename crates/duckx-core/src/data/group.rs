//! Persistent multi-object group. Membership uses [`Object::parent`](crate::data::Object::parent).
//!
//! Children keep world-space transforms. The group itself is an invisible bounds frame whose
//! size is the tight union of its members at creation (and after explicit resize).

use std::collections::HashSet;

use crate::ObjectId;
use crate::data::Document;
use crate::math::Aabb;

/// Invisible container for one or more canvas objects.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub width: f32,
    pub height: f32,
}

impl Group {
    pub const MIN_EXTENT: f32 = 1.0;

    pub fn new(width: f32, height: f32) -> Self {
        Self {
            width: width.max(Self::MIN_EXTENT),
            height: height.max(Self::MIN_EXTENT),
        }
    }

    pub fn set_frame_size(&mut self, width: f32, height: f32) {
        self.width = width.max(Self::MIN_EXTENT);
        self.height = height.max(Self::MIN_EXTENT);
    }
}

pub fn is_group(document: &Document, id: ObjectId) -> bool {
    matches!(
        document.object_payload(id),
        Some(crate::data::Payload::Group(_))
    )
}

/// Direct children of `group_id` in back-to-front order.
pub fn group_members(document: &Document, group_id: ObjectId) -> Vec<ObjectId> {
    if !is_group(document, group_id) {
        return Vec::new();
    }
    let mut members: Vec<(i32, ObjectId)> = document
        .children(group_id)
        .into_iter()
        .filter_map(|id| {
            let z = document.object(id)?.z_index();
            Some((z, id))
        })
        .collect();
    members.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.index().cmp(&b.1.index())));
    members.into_iter().map(|(_, id)| id).collect()
}

/// Walks up from `id` to the outermost [`Payload::Group`] ancestor, if any.
pub fn outermost_group(document: &Document, id: ObjectId) -> Option<ObjectId> {
    let mut current = id;
    let mut top = None;
    let limit = document.stack_order().len().saturating_add(1);
    for _ in 0..limit {
        let Some(parent) = document.object(current).and_then(|o| o.parent()) else {
            break;
        };
        if is_group(document, parent) {
            top = Some(parent);
            current = parent;
        } else {
            break;
        }
    }
    top
}

/// Collects `id` and every nested group/path under it for a replace/remove set.
pub fn collect_group_tree(document: &Document, id: ObjectId, out: &mut HashSet<ObjectId>) {
    if !out.insert(id) {
        return;
    }
    if is_group(document, id) {
        for child in document.children(id) {
            collect_group_tree(document, child, out);
        }
    }
}

/// Recursively collects leaf path ids under `ids`, expanding groups. Non-path leaves fail.
pub fn expand_to_path_ids(document: &Document, ids: &[ObjectId]) -> Option<Vec<ObjectId>> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for &id in ids {
        if !expand_paths_into(document, id, &mut out, &mut seen) {
            return None;
        }
    }
    (!out.is_empty()).then_some(out)
}

fn expand_paths_into(
    document: &Document,
    id: ObjectId,
    out: &mut Vec<ObjectId>,
    seen: &mut std::collections::HashSet<ObjectId>,
) -> bool {
    if !seen.insert(id) {
        return true;
    }
    match document.object_payload(id) {
        Some(crate::data::Payload::Group(_)) => {
            for child in group_members(document, id) {
                if !expand_paths_into(document, child, out, seen) {
                    return false;
                }
            }
            true
        }
        Some(crate::data::Payload::Path(path)) if path.is_valid() => {
            out.push(id);
            true
        }
        _ => false,
    }
}

/// Union of tight AABBs for `ids`. Returns `None` when empty or any id is missing bounds.
pub fn union_tight_aabb(document: &Document, ids: &[ObjectId]) -> Option<Aabb> {
    let mut union: Option<Aabb> = None;
    for &id in ids {
        let aabb = group_tight_aabb(document, id)?;
        union = Some(match union {
            Some(u) => Aabb {
                min: crate::math::Vec2::new(u.min.x.min(aabb.min.x), u.min.y.min(aabb.min.y)),
                max: crate::math::Vec2::new(u.max.x.max(aabb.max.x), u.max.y.max(aabb.max.y)),
            },
            None => aabb,
        });
    }
    union
}

/// Tight bounds for a group (union of descendants) or any other object.
pub fn group_tight_aabb(document: &Document, id: ObjectId) -> Option<Aabb> {
    if is_group(document, id) {
        let members = group_members(document, id);
        if members.is_empty() {
            return document.world_aabb(id);
        }
        return union_tight_aabb(document, &members);
    }
    document.object_tight_aabb(id)
}
