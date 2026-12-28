//! Persistent multi-object group. Membership uses [`Object::parent`](crate::data::Object::parent).
//!
//! Children keep world-space transforms. The group itself is an invisible bounds frame whose
//! size is the tight union of its members at creation (and after explicit resize).
//!
//! When [`Group::clip`] is set, the front-most [`Payload::Path`](crate::data::Payload::Path)
//! child acts as a clipping mask for the remaining siblings (Clip Group).

use std::collections::HashSet;

use crate::ObjectId;
use crate::data::{Document, Payload};
use crate::math::Aabb;

/// Invisible container for one or more canvas objects.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub width: f32,
    pub height: f32,
    /// When `true`, the front-most Path child clips sibling contents (Clip Group).
    pub clip: bool,
}

impl Group {
    pub const MIN_EXTENT: f32 = 1.0;

    pub fn new(width: f32, height: f32) -> Self {
        Self {
            width: width.max(Self::MIN_EXTENT),
            height: height.max(Self::MIN_EXTENT),
            clip: false,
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

/// True when `id` is a group with clipping enabled.
pub fn is_clip_group(document: &Document, id: ObjectId) -> bool {
    matches!(
        document.object_payload(id),
        Some(Payload::Group(group)) if group.clip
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

/// Front-most Path child of a Clip Group (the mask). `None` when not a clip group or no path.
pub fn clip_mask_id(document: &Document, group_id: ObjectId) -> Option<ObjectId> {
    if !is_clip_group(document, group_id) {
        return None;
    }
    group_members(document, group_id).into_iter().rev().find(
        |&id| matches!(document.object_payload(id), Some(Payload::Path(path)) if path.is_valid()),
    )
}

/// Non-mask children of a Clip Group (back-to-front).
pub fn clip_content_ids(document: &Document, group_id: ObjectId) -> Vec<ObjectId> {
    let Some(mask) = clip_mask_id(document, group_id) else {
        return Vec::new();
    };
    group_members(document, group_id)
        .into_iter()
        .filter(|&id| id != mask)
        .collect()
}

/// Whether this group (or these members) can become a Clip Group: ≥1 valid Path and ≥1 other,
/// with no [`Payload::AnimatedImage`] member (animated objects must be extracted to a still image first).
pub fn can_clip_members(document: &Document, member_ids: &[ObjectId]) -> bool {
    let mut has_path = false;
    let mut has_content = false;
    for &id in member_ids {
        match document.object_payload(id) {
            Some(Payload::AnimatedImage(_)) => return false,
            Some(Payload::Path(path)) if path.is_valid() => {
                if has_path {
                    has_content = true;
                } else {
                    has_path = true;
                }
            }
            Some(Payload::Group(_)) => {
                if group_contains_animated_image(document, id) {
                    return false;
                }
                has_content = true;
            }
            Some(
                Payload::Image(_)
                | Payload::Svg(_)
                | Payload::Path(_)
                | Payload::Text(_)
                | Payload::Draw(_),
            ) => {
                has_content = true;
            }
            _ => {}
        }
    }
    has_path && has_content
}

fn group_contains_animated_image(document: &Document, group_id: ObjectId) -> bool {
    let mut stack = group_members(document, group_id);
    while let Some(id) = stack.pop() {
        match document.object_payload(id) {
            Some(Payload::AnimatedImage(_)) => return true,
            Some(Payload::Group(_)) => stack.extend(group_members(document, id)),
            _ => {}
        }
    }
    false
}

/// `ids` plus every descendant of a group in that list.
///
/// Frames are not walked. Nested groups are. Ids already present are not repeated.
pub fn expand_group_members(document: &Document, ids: &[ObjectId]) -> Vec<ObjectId> {
    let mut out = ids.to_vec();
    let mut index = 0;
    while index < out.len() {
        let id = out[index];
        if is_group(document, id) {
            for child in document.children(id) {
                if !out.contains(&child) {
                    out.push(child);
                }
            }
        }
        index += 1;
    }
    out
}

/// Collapses each id to its outermost group so a clip selects once.
///
/// Order follows the first time each promoted id appears. Objects that are not
/// inside a group stay as they are.
pub fn promote_to_outer_groups(
    document: &Document,
    ids: impl IntoIterator<Item = ObjectId>,
) -> Vec<ObjectId> {
    promote_in_scope(document, ids, None)
}

/// Walks up from `id` collecting enclosing [`Payload::Group`] ancestors, outermost first.
///
/// Excludes `id` itself and stops when reaching a non-group parent or `None`.
pub fn group_ancestors(document: &Document, id: ObjectId) -> Vec<ObjectId> {
    let mut ancestors = Vec::new();
    let mut current = id;
    let limit = document.stack_order().len().saturating_add(1);
    for _ in 0..limit {
        let Some(parent) = document.object(current).and_then(|o| o.parent()) else {
            break;
        };
        if is_group(document, parent) {
            if ancestors.contains(&parent) {
                break;
            }
            ancestors.push(parent);
            current = parent;
        } else {
            break;
        }
    }
    ancestors.reverse();
    ancestors
}

/// Chain of enclosing groups ending at `group_id` (`[outermost, ..., group_id]`).
///
/// Returns empty when `group_id` is not a live [`Payload::Group`].
pub fn group_chain(document: &Document, group_id: ObjectId) -> Vec<ObjectId> {
    if !is_group(document, group_id) {
        return Vec::new();
    }
    let mut chain = group_ancestors(document, group_id);
    chain.push(group_id);
    chain
}

/// True when `id` has `group_id` as a strict [`Payload::Group`] ancestor.
pub fn is_descendant_of_group(document: &Document, id: ObjectId, group_id: ObjectId) -> bool {
    group_ancestors(document, id).contains(&group_id)
}

/// True when `id` is `group_id` itself or any descendant inside its group tree.
pub fn is_in_group_subtree(document: &Document, id: ObjectId, group_id: ObjectId) -> bool {
    id == group_id || is_descendant_of_group(document, id, group_id)
}

/// Longest common prefix of [`group_ancestors`] across every attached target of `flow`.
///
/// Returns empty when `flow` has no attached targets or its targets do not share an
/// enclosing [`Payload::Group`].
pub(crate) fn flow_group_ancestors(document: &Document, flow: &crate::data::Flow) -> Vec<ObjectId> {
    let mut targets = flow.targets();
    let Some(first) = targets.next() else {
        return Vec::new();
    };
    let mut prefix = group_ancestors(document, first);
    for target in targets {
        let next = group_ancestors(document, target);
        let common = prefix
            .iter()
            .zip(next.iter())
            .take_while(|(a, b)| a == b)
            .count();
        prefix.truncate(common);
        if prefix.is_empty() {
            break;
        }
    }
    prefix
}

/// Resolves a hit object `id` to the selectable object at the active group `scope`.
///
/// - When `scope` is `None`: promotes to the outermost enclosing group (or `id` itself).
/// - When `scope` is `Some(active_group)`: returns `None` if `id` is outside `active_group`;
///   otherwise returns the direct child of `active_group` on the ancestor path from `id`
///   (either a leaf object or a nested subgroup directly inside `active_group`).
pub fn resolve_in_scope(
    document: &Document,
    id: ObjectId,
    scope: Option<ObjectId>,
) -> Option<ObjectId> {
    if let Some(Payload::Flow(flow)) = document.object_payload_ref(id) {
        if let Some(active_group) = scope
            && crate::data::is_node_group(document, active_group)
        {
            return crate::data::node_group::flow_in_edit_scope(document, id, active_group)
                .then_some(id);
        }
        let chain = flow_group_ancestors(document, flow);
        return match scope {
            None => Some(chain.first().copied().unwrap_or(id)),
            Some(active_group) => {
                let pos = chain.iter().position(|&g| g == active_group)?;
                Some(chain.get(pos + 1).copied().unwrap_or(id))
            }
        };
    }
    if let Some(active_group) = scope {
        if crate::data::is_node_group(document, active_group) {
            return (crate::data::nearest_node_group_parent(document, id) == Some(active_group))
                .then_some(id);
        }
    } else if let Some(group) = crate::data::outermost_node_group(document, id)
        && group != id
    {
        return Some(group);
    }
    let Some(active_group) = scope else {
        return Some(outermost_group(document, id).unwrap_or(id));
    };
    if !is_descendant_of_group(document, id, active_group) {
        return None;
    }
    let mut current = id;
    let limit = document.stack_order().len().saturating_add(1);
    for _ in 0..limit {
        let parent = document.object(current).and_then(|o| o.parent())?;
        if parent == active_group {
            return Some(current);
        }
        if is_group(document, parent) {
            current = parent;
        } else {
            return None;
        }
    }
    None
}

/// Marquee hits that the user can actually see.
///
/// Hidden node-group members stay in the spatial index at their world positions.
/// Promoting those hits would select the group while the drag is over other objects.
/// Drop anything [`shown_on_canvas`] rejects, then promote what remains.
pub fn select_in_scope(
    document: &Document,
    ids: impl IntoIterator<Item = ObjectId>,
    scope: Option<ObjectId>,
) -> Vec<ObjectId> {
    promote_in_scope(
        document,
        ids.into_iter()
            .filter(|id| crate::data::shown_on_canvas(document, *id, scope)),
        scope,
    )
}

/// Promotes `ids` to their selectable representatives inside `scope`, preserving first-seen order.
pub fn promote_in_scope(
    document: &Document,
    ids: impl IntoIterator<Item = ObjectId>,
    scope: Option<ObjectId>,
) -> Vec<ObjectId> {
    let mut out = Vec::new();
    for id in ids {
        let Some(resolved) = resolve_in_scope(document, id, scope) else {
            continue;
        };
        if !out.contains(&resolved) {
            out.push(resolved);
        }
    }
    out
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

/// Returns `true` when `group_id` is a `Group` with at least 2 direct children
/// composed solely of vector illustration objects (`Path`, `Draw`, `Line`, `Svg`)
/// or nested vector illustration groups.
pub fn is_vector_illustration_group(document: &Document, group_id: ObjectId) -> bool {
    if !matches!(document.object_payload_ref(group_id), Some(crate::data::Payload::Group(_))) {
        return false;
    }
    let children = document.children(group_id);
    if children.len() < 2 {
        return false;
    }
    children.iter().all(|&cid| match document.object_payload_ref(cid) {
        Some(
            crate::data::Payload::Path(_)
            | crate::data::Payload::Draw(_)
            | crate::data::Payload::Line(_)
            | crate::data::Payload::Svg(_),
        ) => true,
        Some(crate::data::Payload::Group(_)) => is_vector_illustration_group(document, cid),
        _ => false,
    })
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

/// Tight bounds for a group (visible mask bounds for a Clip Group, union of descendants
/// for a regular group) or any other object.
pub fn group_tight_aabb(document: &Document, id: ObjectId) -> Option<Aabb> {
    if is_clip_group(document, id)
        && let Some(mask_id) = clip_mask_id(document, id)
        && let Some(mask_aabb) = document.object_tight_aabb(mask_id)
    {
        return Some(mask_aabb);
    }
    if is_group(document, id) {
        let members = group_members(document, id);
        if members.is_empty() {
            return document.world_aabb(id);
        }
        return union_tight_aabb(document, &members);
    }
    document.object_tight_aabb(id)
}
