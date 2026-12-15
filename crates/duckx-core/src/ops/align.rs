//! Multi-object and parent-frame alignment & spacing distribution operators.

use std::collections::HashSet;

use crate::ObjectId;
use crate::context::{Context, Selection};
use crate::data::{Document, Payload, expand_frame_members, group_tight_aabb, is_frame};
use crate::math::{Aabb, Transform2D, Vec2};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

const ALIGN_EPSILON: f32 = 1e-4;

/// Edge or center axis along which [`AlignObjects`] aligns selected units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignKind {
    Left,
    CenterH,
    Right,
    Top,
    CenterV,
    Bottom,
}

/// Axis along which [`DistributeObjects`] equalizes spacing between units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DistributeKind {
    Horizontal,
    Vertical,
}

/// Reference bounds that [`AlignObjects`] aligns against.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AlignTarget {
    /// Key Object if set on multi-select, else Selection bounds for >=2 units, else Parent Frame for 1 unit.
    #[default]
    Auto,
    /// Union tight bounds of all selected top-level units (>= 2 units).
    Selection,
    /// Specific anchor object that stays stationary while selected units align to it.
    KeyObject(ObjectId),
    /// Common ancestor `Frame` shared by all selected top-level units.
    ParentFrame,
}

/// Aligns selected objects (or single object inside a Frame) in one undo step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AlignObjects {
    pub kind: AlignKind,
    pub target: AlignTarget,
}

/// Aligns the specified objects (or single object inside a Frame) without reading or disturbing selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlignObjectIds {
    pub ids: Vec<ObjectId>,
    pub kind: AlignKind,
    pub target: AlignTarget,
}

/// Distributes 3 or more selected top-level units with equal spacing between their bounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DistributeObjects {
    pub kind: DistributeKind,
}

/// Distributes 3 or more specified top-level units without reading or disturbing selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DistributeObjectIds {
    pub ids: Vec<ObjectId>,
    pub kind: DistributeKind,
}

fn has_selected_ancestor(
    document: &Document,
    id: ObjectId,
    selected_set: &HashSet<ObjectId>,
) -> bool {
    let limit = document.object_count().saturating_add(1);
    let mut current = id;
    for _ in 0..limit {
        let Some(parent) = document.object(current).and_then(|obj| obj.parent()) else {
            return false;
        };
        if selected_set.contains(&parent) {
            return true;
        }
        current = parent;
    }
    false
}

/// Live objects from `ids` excluding descendants whose ancestor is also listed.
fn top_level_units_from_ids(document: &Document, ids: &[ObjectId]) -> Vec<ObjectId> {
    let mut ordered = Vec::with_capacity(ids.len());
    let mut selected_set = HashSet::with_capacity(ids.len());
    for &id in ids {
        if document.object(id).is_some() && selected_set.insert(id) {
            ordered.push(id);
        }
    }
    ordered
        .into_iter()
        .filter(|&id| !has_selected_ancestor(document, id, &selected_set))
        .collect()
}

fn unit_aabb(document: &Document, id: ObjectId) -> Option<Aabb> {
    group_tight_aabb(document, id)
}

fn collect_unit_aabbs_from_ids(document: &Document, ids: &[ObjectId]) -> Vec<(ObjectId, Aabb)> {
    top_level_units_from_ids(document, ids)
        .into_iter()
        .filter(|&id| !matches!(document.object_payload_ref(id), Some(Payload::Flow(_))))
        .filter_map(|id| unit_aabb(document, id).map(|aabb| (id, aabb)))
        .collect()
}

fn collect_unit_aabbs(document: &Document, selection: &Selection) -> Vec<(ObjectId, Aabb)> {
    let ids: Vec<ObjectId> = selection.iter().collect();
    collect_unit_aabbs_from_ids(document, &ids)
}

fn ancestor_frame(document: &Document, id: ObjectId) -> Option<ObjectId> {
    let limit = document.object_count().saturating_add(1);
    let mut current = id;
    for _ in 0..limit {
        let parent = document.object(current).and_then(|obj| obj.parent())?;
        if is_frame(document, parent) {
            return Some(parent);
        }
        current = parent;
    }
    None
}

/// Returns the shared ancestor `Frame` when every object in `ids` lives inside the same frame
/// (and that frame itself is not in `ids`).
pub fn common_parent_frame(document: &Document, ids: &[ObjectId]) -> Option<ObjectId> {
    let first = *ids.first()?;
    let frame = ancestor_frame(document, first)?;
    if ids.contains(&frame) {
        return None;
    }
    if ids
        .iter()
        .all(|&id| ancestor_frame(document, id) == Some(frame))
    {
        Some(frame)
    } else {
        None
    }
}

fn union_aabbs(units: &[(ObjectId, Aabb)]) -> Option<Aabb> {
    let mut iter = units.iter().map(|(_, aabb)| *aabb);
    let first = iter.next()?;
    Some(iter.fold(first, |acc, next| Aabb {
        min: Vec2::new(acc.min.x.min(next.min.x), acc.min.y.min(next.min.y)),
        max: Vec2::new(acc.max.x.max(next.max.x), acc.max.y.max(next.max.y)),
    }))
}

fn resolve_target_aabb_with_key(
    document: &Document,
    key_object: Option<ObjectId>,
    units: &[(ObjectId, Aabb)],
    target: AlignTarget,
) -> Option<(Aabb, Option<ObjectId>)> {
    match target {
        AlignTarget::Auto => {
            if units.len() >= 2 {
                if let Some(key) = key_object
                    && let Some((_, key_aabb)) = units.iter().find(|(id, _)| *id == key)
                {
                    return Some((*key_aabb, Some(key)));
                }
                return union_aabbs(units).map(|bounds| (bounds, None));
            }
            if units.len() == 1 {
                let frame = ancestor_frame(document, units[0].0)?;
                return Some((document.world_aabb(frame)?, None));
            }
            None
        }
        AlignTarget::Selection => {
            if units.len() < 2 {
                return None;
            }
            union_aabbs(units).map(|bounds| (bounds, None))
        }
        AlignTarget::KeyObject(key) => {
            let key_is_unit = units.iter().any(|(id, _)| *id == key);
            if units.len() < 2 && (units.is_empty() || key_is_unit) {
                return None;
            }
            let key_aabb = units
                .iter()
                .find(|(id, _)| *id == key)
                .map(|(_, aabb)| *aabb)
                .or_else(|| unit_aabb(document, key))?;
            Some((key_aabb, key_is_unit.then_some(key)))
        }
        AlignTarget::ParentFrame => {
            if units.is_empty() {
                return None;
            }
            let ids: Vec<ObjectId> = units.iter().map(|(id, _)| *id).collect();
            let frame = common_parent_frame(document, &ids)?;
            Some((document.world_aabb(frame)?, None))
        }
    }
}

fn resolve_target_aabb(
    document: &Document,
    selection: &Selection,
    units: &[(ObjectId, Aabb)],
    target: AlignTarget,
) -> Option<(Aabb, Option<ObjectId>)> {
    resolve_target_aabb_with_key(document, selection.key(), units, target)
}

/// Whether [`AlignObjects`] has a valid target for the current selection.
pub fn can_align_selection(
    document: &Document,
    selection: &Selection,
    target: AlignTarget,
) -> bool {
    let units = collect_unit_aabbs(document, selection);
    resolve_target_aabb(document, selection, &units, target).is_some()
}

/// Whether [`DistributeObjects`] can run on the current selection (requires `>= 3` top-level units).
pub fn can_distribute_selection(document: &Document, selection: &Selection) -> bool {
    collect_unit_aabbs(document, selection).len() >= 3
}

fn append_unit_shift(
    document: &Document,
    unit_id: ObjectId,
    delta: Vec2,
    seen: &mut HashSet<ObjectId>,
    moves: &mut Vec<(ObjectId, Transform2D, Transform2D)>,
) {
    if delta.x.abs() <= ALIGN_EPSILON && delta.y.abs() <= ALIGN_EPSILON {
        return;
    }
    for id in expand_frame_members(document, &[unit_id]) {
        if !seen.insert(id) {
            continue;
        }
        let Some(before) = document.object(id).map(|obj| obj.transform()) else {
            continue;
        };
        let mut after = before;
        after.translation = Vec2::new(
            before.translation.x + delta.x,
            before.translation.y + delta.y,
        );
        if after != before {
            moves.push((id, before, after));
        }
    }
}

fn plan_align_ids(
    document: &Document,
    ids: &[ObjectId],
    key_object: Option<ObjectId>,
    kind: AlignKind,
    target_mode: AlignTarget,
) -> Vec<(ObjectId, Transform2D, Transform2D)> {
    let units = collect_unit_aabbs_from_ids(document, ids);
    let Some((target, fixed_unit)) =
        resolve_target_aabb_with_key(document, key_object, &units, target_mode)
    else {
        return Vec::new();
    };
    let target_cx = (target.min.x + target.max.x) * 0.5;
    let target_cy = (target.min.y + target.max.y) * 0.5;

    let mut seen = HashSet::new();
    let mut moves = Vec::new();
    for (unit_id, aabb) in units {
        if Some(unit_id) == fixed_unit {
            continue;
        }
        let delta = match kind {
            AlignKind::Left => Vec2::new(target.min.x - aabb.min.x, 0.0),
            AlignKind::CenterH => Vec2::new(target_cx - (aabb.min.x + aabb.max.x) * 0.5, 0.0),
            AlignKind::Right => Vec2::new(target.max.x - aabb.max.x, 0.0),
            AlignKind::Top => Vec2::new(0.0, target.min.y - aabb.min.y),
            AlignKind::CenterV => Vec2::new(0.0, target_cy - (aabb.min.y + aabb.max.y) * 0.5),
            AlignKind::Bottom => Vec2::new(0.0, target.max.y - aabb.max.y),
        };
        append_unit_shift(document, unit_id, delta, &mut seen, &mut moves);
    }
    moves
}

fn plan_align(
    document: &Document,
    selection: &Selection,
    op: AlignObjects,
) -> Vec<(ObjectId, Transform2D, Transform2D)> {
    let ids: Vec<ObjectId> = selection.iter().collect();
    plan_align_ids(document, &ids, selection.key(), op.kind, op.target)
}

fn plan_distribute_ids(
    document: &Document,
    ids: &[ObjectId],
    kind: DistributeKind,
) -> Vec<(ObjectId, Transform2D, Transform2D)> {
    let units = collect_unit_aabbs_from_ids(document, ids);
    if units.len() < 3 {
        return Vec::new();
    }

    let mut sorted: Vec<(usize, ObjectId, Aabb)> = units
        .into_iter()
        .enumerate()
        .map(|(idx, (id, aabb))| (idx, id, aabb))
        .collect();

    match kind {
        DistributeKind::Horizontal => {
            sorted.sort_by(|a, b| {
                a.2.min
                    .x
                    .total_cmp(&b.2.min.x)
                    .then_with(|| a.2.max.x.total_cmp(&b.2.max.x))
                    .then_with(|| a.0.cmp(&b.0))
            });
        }
        DistributeKind::Vertical => {
            sorted.sort_by(|a, b| {
                a.2.min
                    .y
                    .total_cmp(&b.2.min.y)
                    .then_with(|| a.2.max.y.total_cmp(&b.2.max.y))
                    .then_with(|| a.0.cmp(&b.0))
            });
        }
    }

    let n = sorted.len();
    let mut seen = HashSet::new();
    let mut moves = Vec::new();

    match kind {
        DistributeKind::Horizontal => {
            let first_max = sorted[0].2.max.x;
            let last_min = sorted[n - 1].2.min.x;
            let middle_sum: f32 = sorted[1..n - 1]
                .iter()
                .map(|(_, _, aabb)| aabb.max.x - aabb.min.x)
                .sum();
            let gap = (last_min - first_max - middle_sum) / (n - 1) as f32;
            let mut cursor = first_max + gap;
            for &(_, unit_id, aabb) in &sorted[1..n - 1] {
                let dx = cursor - aabb.min.x;
                cursor += (aabb.max.x - aabb.min.x) + gap;
                append_unit_shift(document, unit_id, Vec2::new(dx, 0.0), &mut seen, &mut moves);
            }
        }
        DistributeKind::Vertical => {
            let first_max = sorted[0].2.max.y;
            let last_min = sorted[n - 1].2.min.y;
            let middle_sum: f32 = sorted[1..n - 1]
                .iter()
                .map(|(_, _, aabb)| aabb.max.y - aabb.min.y)
                .sum();
            let gap = (last_min - first_max - middle_sum) / (n - 1) as f32;
            let mut cursor = first_max + gap;
            for &(_, unit_id, aabb) in &sorted[1..n - 1] {
                let dy = cursor - aabb.min.y;
                cursor += (aabb.max.y - aabb.min.y) + gap;
                append_unit_shift(document, unit_id, Vec2::new(0.0, dy), &mut seen, &mut moves);
            }
        }
    }

    moves
}

fn plan_distribute(
    document: &Document,
    selection: &Selection,
    kind: DistributeKind,
) -> Vec<(ObjectId, Transform2D, Transform2D)> {
    let ids: Vec<ObjectId> = selection.iter().collect();
    plan_distribute_ids(document, &ids, kind)
}

fn commit_moves(
    session: &mut Session,
    edit_kind: CommittedEdit,
    moves: Vec<(ObjectId, Transform2D, Transform2D)>,
) -> OpResult<usize> {
    let mut deltas = Vec::with_capacity(moves.len());
    for (id, before, after) in moves {
        if session.document.set_transform(id, after) {
            deltas.push(ObjectDelta::Transform { id, before, after });
        }
    }
    if deltas.is_empty() {
        return OpResult::Rejected(OpReject::PollFailed);
    }
    let count = deltas.len();
    session.commit(edit_kind, deltas);
    OpResult::Done(count)
}

impl OneShot for AlignObjects {
    type Output = usize;

    fn poll(&self, document: &Document, context: &Context) -> bool {
        !plan_align(document, context.selection(), *self).is_empty()
    }

    fn execute(self, session: &mut Session) -> OpResult<usize> {
        let moves = plan_align(&session.document, session.context.selection(), self);
        if moves.is_empty() {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        commit_moves(session, CommittedEdit::Align, moves)
    }
}

impl OneShot for AlignObjectIds {
    type Output = usize;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        !plan_align_ids(document, &self.ids, None, self.kind, self.target).is_empty()
    }

    fn execute(self, session: &mut Session) -> OpResult<usize> {
        let moves = plan_align_ids(&session.document, &self.ids, None, self.kind, self.target);
        if moves.is_empty() {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        commit_moves(session, CommittedEdit::Align, moves)
    }
}

impl OneShot for DistributeObjects {
    type Output = usize;

    fn poll(&self, document: &Document, context: &Context) -> bool {
        !plan_distribute(document, context.selection(), self.kind).is_empty()
    }

    fn execute(self, session: &mut Session) -> OpResult<usize> {
        let moves = plan_distribute(&session.document, session.context.selection(), self.kind);
        if moves.is_empty() {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        commit_moves(session, CommittedEdit::Distribute, moves)
    }
}

impl OneShot for DistributeObjectIds {
    type Output = usize;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        !plan_distribute_ids(document, &self.ids, self.kind).is_empty()
    }

    fn execute(self, session: &mut Session) -> OpResult<usize> {
        let moves = plan_distribute_ids(&session.document, &self.ids, self.kind);
        if moves.is_empty() {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        commit_moves(session, CommittedEdit::Distribute, moves)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{Frame, VectorPath};
    use crate::ops::{AddObject, GroupObjects, NewObject, SetParents};

    fn add_rect(session: &mut Session, name: &str, x: f32, y: f32, w: f32, h: f32) -> ObjectId {
        let OpResult::Done(id) = session.exec(AddObject {
            name: name.into(),
            object: NewObject::Path(VectorPath::rectangle(w, h, 0.0)),
            transform: Transform2D {
                translation: Vec2::new(x, y),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add_rect failed");
        };
        id
    }

    fn aabb(session: &Session, id: ObjectId) -> Aabb {
        group_tight_aabb(session.document(), id).unwrap()
    }

    fn assert_close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-2,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn align_six_directions_selection_bounds_and_undo_redo() {
        let mut session = Session::new(Vec2::new(1000.0, 1000.0));
        let a = add_rect(&mut session, "a", 10.0, 20.0, 40.0, 20.0); // x: [10,50], y: [20,40]
        let b = add_rect(&mut session, "b", 110.0, 80.0, 60.0, 40.0); // x: [110,170], y: [80,120]
        session.select_set([a, b]);

        // Union: x [10, 170] (cx=90), y [20, 120] (cy=70)
        assert_eq!(
            session.exec(AlignObjects {
                kind: AlignKind::Left,
                target: AlignTarget::Auto,
            }),
            OpResult::Done(1)
        );
        assert_close(aabb(&session, a).min.x, 10.0);
        assert_close(aabb(&session, b).min.x, 10.0);
        assert_eq!(session.history().last_edit(), Some(CommittedEdit::Align));

        // Already left-aligned -> no-op rejected.
        assert_eq!(
            session.exec(AlignObjects {
                kind: AlignKind::Left,
                target: AlignTarget::Auto,
            }),
            OpResult::Rejected(OpReject::PollFailed)
        );

        assert!(session.undo());
        assert_close(aabb(&session, b).min.x, 110.0);
        assert!(session.redo());
        assert_close(aabb(&session, b).min.x, 10.0);

        // Reset via undo and test CenterH, Right, Top, CenterV, Bottom.
        assert!(session.undo());
        assert!(
            session
                .exec(AlignObjects {
                    kind: AlignKind::CenterH,
                    target: AlignTarget::Auto
                })
                .is_done()
        );
        assert_close(
            (aabb(&session, a).min.x + aabb(&session, a).max.x) * 0.5,
            90.0,
        );
        assert_close(
            (aabb(&session, b).min.x + aabb(&session, b).max.x) * 0.5,
            90.0,
        );

        assert!(session.undo());
        assert!(
            session
                .exec(AlignObjects {
                    kind: AlignKind::Right,
                    target: AlignTarget::Auto
                })
                .is_done()
        );
        assert_close(aabb(&session, a).max.x, 170.0);
        assert_close(aabb(&session, b).max.x, 170.0);

        assert!(session.undo());
        assert!(
            session
                .exec(AlignObjects {
                    kind: AlignKind::Top,
                    target: AlignTarget::Auto
                })
                .is_done()
        );
        assert_close(aabb(&session, a).min.y, 20.0);
        assert_close(aabb(&session, b).min.y, 20.0);

        assert!(session.undo());
        assert!(
            session
                .exec(AlignObjects {
                    kind: AlignKind::CenterV,
                    target: AlignTarget::Auto
                })
                .is_done()
        );
        assert_close(
            (aabb(&session, a).min.y + aabb(&session, a).max.y) * 0.5,
            70.0,
        );
        assert_close(
            (aabb(&session, b).min.y + aabb(&session, b).max.y) * 0.5,
            70.0,
        );

        assert!(session.undo());
        assert!(
            session
                .exec(AlignObjects {
                    kind: AlignKind::Bottom,
                    target: AlignTarget::Auto
                })
                .is_done()
        );
        assert_close(aabb(&session, a).max.y, 120.0);
        assert_close(aabb(&session, b).max.y, 120.0);
    }

    #[test]
    fn align_with_key_object_keeps_key_stationary() {
        let mut session = Session::new(Vec2::new(1000.0, 1000.0));
        let a = add_rect(&mut session, "a", 0.0, 0.0, 40.0, 20.0);
        let b = add_rect(&mut session, "b", 200.0, 100.0, 80.0, 40.0);
        let c = add_rect(&mut session, "c", 400.0, 250.0, 30.0, 30.0);
        session.select_set([a, b, c]);
        assert!(session.set_key_object(Some(b)));

        assert_eq!(
            session.exec(AlignObjects {
                kind: AlignKind::CenterH,
                target: AlignTarget::Auto,
            }),
            OpResult::Done(2)
        );
        // Key object b stays at [200, 280] (cx=240).
        assert_close(aabb(&session, b).min.x, 200.0);
        assert_close(aabb(&session, a).min.x, 220.0);
        assert_close(aabb(&session, c).min.x, 225.0);
    }

    #[test]
    fn align_single_and_multi_inside_parent_frame() {
        let mut session = Session::new(Vec2::new(1000.0, 1000.0));
        let OpResult::Done(frame) = session.exec(AddObject {
            name: "frame".into(),
            object: NewObject::Frame(Frame::new(400.0, 300.0)),
            transform: Transform2D {
                translation: Vec2::new(100.0, 50.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add frame");
        };
        let a = add_rect(&mut session, "a", 120.0, 70.0, 40.0, 20.0);
        let b = add_rect(&mut session, "b", 180.0, 90.0, 60.0, 30.0);
        assert!(
            session
                .exec(SetParents {
                    changes: vec![(a, Some(frame)), (b, Some(frame))],
                })
                .is_done()
        );

        // Single object inside Frame aligns to Frame center (x=300, y=200).
        session.select_only(a);
        assert!(can_align_selection(
            session.document(),
            session.selection(),
            AlignTarget::Auto
        ));
        assert!(
            session
                .exec(AlignObjects {
                    kind: AlignKind::CenterH,
                    target: AlignTarget::Auto,
                })
                .is_done()
        );
        assert_close(
            (aabb(&session, a).min.x + aabb(&session, a).max.x) * 0.5,
            300.0,
        );

        // Multiple objects inside same Frame with ParentFrame target align to Frame edges.
        session.select_set([a, b]);
        assert_eq!(
            common_parent_frame(session.document(), &[a, b]),
            Some(frame)
        );
        assert!(
            session
                .exec(AlignObjects {
                    kind: AlignKind::Right,
                    target: AlignTarget::ParentFrame,
                })
                .is_done()
        );
        assert_close(aabb(&session, a).max.x, 500.0);
        assert_close(aabb(&session, b).max.x, 500.0);

        // Selecting both Frame and its child skips child as separate unit so child isn't double-moved.
        let before_a = aabb(&session, a);
        let c = add_rect(&mut session, "c", 0.0, 0.0, 20.0, 20.0);
        session.select_set([frame, a, c]);
        assert!(
            session
                .exec(AlignObjects {
                    kind: AlignKind::Left,
                    target: AlignTarget::Auto,
                })
                .is_done()
        );
        // Frame moved from x=100 to x=0 (-100), so `a` inside frame shifted by -100 once (not twice).
        assert_close(aabb(&session, frame).min.x, 0.0);
        assert_close(aabb(&session, a).min.x, before_a.min.x - 100.0);
    }

    #[test]
    fn align_group_moves_all_members_rigidly() {
        let mut session = Session::new(Vec2::new(1000.0, 1000.0));
        let g1 = add_rect(&mut session, "g1", 10.0, 10.0, 20.0, 20.0);
        let g2 = add_rect(&mut session, "g2", 30.0, 20.0, 20.0, 20.0);
        session.select_set([g1, g2]);
        let OpResult::Done(group) = session.exec(GroupObjects { ids: vec![g1, g2] }) else {
            panic!("group failed");
        };
        let target_box = add_rect(&mut session, "target", 200.0, 10.0, 50.0, 30.0);
        session.select_set([group, target_box]);

        // Group bounds: x [10, 50], target_box: x [200, 250]. Align Right -> Group max.x = 250 (+200).
        assert!(
            session
                .exec(AlignObjects {
                    kind: AlignKind::Right,
                    target: AlignTarget::Auto,
                })
                .is_done()
        );
        assert_close(aabb(&session, g1).min.x, 210.0);
        assert_close(aabb(&session, g2).min.x, 230.0);
        assert_close(aabb(&session, group).max.x, 250.0);
    }

    #[test]
    fn align_rotated_object_uses_tight_aabb() {
        let mut session = Session::new(Vec2::new(1000.0, 1000.0));
        let OpResult::Done(rot) = session.exec(AddObject {
            name: "rot".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 20.0, 0.0)),
            transform: Transform2D {
                translation: Vec2::new(50.0, 50.0),
                rotation: std::f32::consts::FRAC_PI_2,
                scale: Vec2::new(1.0, 1.0),
            },
            parent: None,
        }) else {
            panic!("add rot");
        };
        let anchor = add_rect(&mut session, "anchor", 200.0, 10.0, 40.0, 40.0);
        session.select_set([anchor, rot]);
        assert!(session.set_key_object(Some(anchor)));

        assert!(
            session
                .exec(AlignObjects {
                    kind: AlignKind::Left,
                    target: AlignTarget::Auto,
                })
                .is_done()
        );
        assert_close(aabb(&session, rot).min.x, 200.0);
    }

    #[test]
    fn distribute_horizontal_and_vertical_equalizes_gaps_and_undoes() {
        let mut session = Session::new(Vec2::new(1000.0, 1000.0));
        // X intervals: [0, 20], [30, 60], [70, 90], [200, 240]
        // Total middle widths: 30 + 20 = 50; span from 20 to 200 = 180; gap = (180 - 50) / 3 = 130/3
        let a = add_rect(&mut session, "a", 0.0, 0.0, 20.0, 10.0);
        let b = add_rect(&mut session, "b", 30.0, 50.0, 30.0, 20.0);
        let c = add_rect(&mut session, "c", 70.0, 120.0, 20.0, 30.0);
        let d = add_rect(&mut session, "d", 200.0, 300.0, 40.0, 20.0);

        // < 3 objects rejected
        session.select_set([a, b]);
        assert!(!can_distribute_selection(
            session.document(),
            session.selection()
        ));
        assert_eq!(
            session.exec(DistributeObjects {
                kind: DistributeKind::Horizontal,
            }),
            OpResult::Rejected(OpReject::PollFailed)
        );

        session.select_set([a, b, c, d]);
        assert!(can_distribute_selection(
            session.document(),
            session.selection()
        ));
        assert_eq!(
            session.exec(DistributeObjects {
                kind: DistributeKind::Horizontal,
            }),
            OpResult::Done(2)
        );
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::Distribute)
        );

        let gap_ab = aabb(&session, b).min.x - aabb(&session, a).max.x;
        let gap_bc = aabb(&session, c).min.x - aabb(&session, b).max.x;
        let gap_cd = aabb(&session, d).min.x - aabb(&session, c).max.x;
        assert_close(gap_ab, 130.0 / 3.0);
        assert_close(gap_bc, 130.0 / 3.0);
        assert_close(gap_cd, 130.0 / 3.0);
        // Outermost stay pinned.
        assert_close(aabb(&session, a).min.x, 0.0);
        assert_close(aabb(&session, d).max.x, 240.0);

        assert!(session.undo());
        assert_close(aabb(&session, b).min.x, 30.0);
        assert_close(aabb(&session, c).min.x, 70.0);

        // Vertical distribute: Y intervals [0,10], [50,70], [120,150], [300,320]
        // span from 10 to 300 = 290, middle sum = 20 + 30 = 50 -> gap = 240 / 3 = 80
        assert!(
            session
                .exec(DistributeObjects {
                    kind: DistributeKind::Vertical,
                })
                .is_done()
        );
        assert_close(aabb(&session, b).min.y - aabb(&session, a).max.y, 80.0);
        assert_close(aabb(&session, c).min.y - aabb(&session, b).max.y, 80.0);
        assert_close(aabb(&session, d).min.y - aabb(&session, c).max.y, 80.0);
    }

    #[test]
    fn explicit_id_align_and_distribute_leave_selection_untouched() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let a = add_rect(&mut session, "a", 0.0, 0.0, 20.0, 20.0);
        let b = add_rect(&mut session, "b", 60.0, 40.0, 20.0, 20.0);
        let c = add_rect(&mut session, "c", 200.0, 10.0, 20.0, 20.0);
        session.clear_selection();

        assert_eq!(
            session.exec(AlignObjectIds {
                ids: vec![a, b],
                kind: AlignKind::Top,
                target: AlignTarget::Selection,
            }),
            OpResult::Done(1)
        );
        assert!(session.selection().is_empty());
        assert_close(aabb(&session, b).min.y, 0.0);

        assert!(session.undo());
        assert_close(aabb(&session, b).min.y, 40.0);

        assert_eq!(
            session.exec(DistributeObjectIds {
                ids: vec![a, b, c],
                kind: DistributeKind::Horizontal,
            }),
            OpResult::Done(1)
        );
        assert!(session.selection().is_empty());
        assert_close(aabb(&session, b).min.x, 100.0);
        assert!(session.undo());
        assert_close(aabb(&session, b).min.x, 60.0);
    }
}
