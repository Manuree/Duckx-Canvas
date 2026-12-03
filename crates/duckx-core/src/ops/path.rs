//! `path.set`, compound path operations, SVG-to-paths conversion, and pathfinder.

use std::collections::HashSet;

use duckx_geom::{FillRule, PathData};

pub use duckx_pathops::PathfinderOp;

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Document, Payload, VectorPath};
use crate::math::{Transform2D, Vec2};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

/// Writes `path` onto `id` and shifts the local box so its bounds minimum is the origin.
///
/// Translation is adjusted so every point keeps the world position it had under the
/// previous box center, including when scale is not 1. One call is one undo step
/// unless `coalesce` is set and this session is still amending that object's path.
#[derive(Clone, Debug, PartialEq)]
pub struct SetPath {
    pub id: ObjectId,
    pub path: VectorPath,
    pub coalesce: bool,
}

impl OneShot for SetPath {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        self.path.is_valid()
            && matches!(document.object_payload(self.id), Some(Payload::Path(_)))
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        execute_set_path(session, self.id, self.path, None, self.coalesce)
    }
}

/// Writes `path` onto `id` relative to a captured `(base_size, base_transform)` gesture baseline.
///
/// Prevents cumulative translation drift during coalesced drags (such as corner rounding scrubs)
/// where each step regenerates `path` from an immutable gesture-start baseline.
#[derive(Clone, Debug, PartialEq)]
pub struct SetPathFromBase {
    pub id: ObjectId,
    pub path: VectorPath,
    pub base_size: Vec2,
    pub base_transform: Transform2D,
    pub coalesce: bool,
}

impl OneShot for SetPathFromBase {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        self.path.is_valid()
            && matches!(document.object_payload(self.id), Some(Payload::Path(_)))
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        execute_set_path(
            session,
            self.id,
            self.path,
            Some((self.base_size, self.base_transform)),
            self.coalesce,
        )
    }
}

fn execute_set_path(
    session: &mut Session,
    id: ObjectId,
    path: VectorPath,
    reference: Option<(Vec2, Transform2D)>,
    coalesce: bool,
) -> OpResult<()> {
    let Some(Payload::Path(before_path)) = session.document.object_payload(id) else {
        return OpResult::Rejected(crate::ops::OpReject::PollFailed);
    };
    let Some(before_transform) = session
        .document
        .object(id)
        .map(|object| object.transform())
    else {
        return OpResult::Rejected(crate::ops::OpReject::PollFailed);
    };
    let (ref_size, ref_transform) = reference.unwrap_or((before_path.size(), before_transform));
    let old_pivot = Vec2::new(ref_size.x * 0.5, ref_size.y * 0.5);
    let mut path = path;
    let shift = path.shift_to_origin();
    let new_pivot = Vec2::new(path.size().x * 0.5, path.size().y * 0.5);
    // `map_point` scales around the box center, then adds `translation`.
    // Moving the center by `pivot_delta` and the points by `shift` must
    // cancel, including when scale is not 1.
    let pivot_delta = Vec2::new(old_pivot.x - new_pivot.x, old_pivot.y - new_pivot.y);
    let rotated =
        ref_transform.map_vector(Vec2::new(shift.x - pivot_delta.x, shift.y - pivot_delta.y));
    let mut after_transform = ref_transform;
    after_transform.translation.x += pivot_delta.x + rotated.x;
    after_transform.translation.y += pivot_delta.y + rotated.y;
    let after = Payload::Path(path);
    if after == Payload::Path(before_path.clone()) && after_transform == before_transform {
        return OpResult::Done(());
    }
    if coalesce
        && session.path_burst == Some(id)
        && session
            .history
            .amend_path(id, after.clone(), before_transform, after_transform)
    {
        session.document.replace_payload(id, after);
        if after_transform != before_transform {
            session.document.set_transform(id, after_transform);
        }
        return OpResult::Done(());
    }
    if !session.document.replace_payload(id, after.clone()) {
        return OpResult::Rejected(crate::ops::OpReject::PollFailed);
    }
    if after_transform != before_transform {
        session.document.set_transform(id, after_transform);
    }
    let mut deltas = vec![ObjectDelta::Payload {
        id,
        before: Payload::Path(before_path),
        after,
    }];
    if after_transform != before_transform {
        deltas.push(ObjectDelta::Transform {
            id,
            before: before_transform,
            after: after_transform,
        });
    }
    session.commit(CommittedEdit::Path, deltas);
    session.path_burst = coalesce.then_some(id);
    OpResult::Done(())
}

/// Merges two or more selected `Payload::Path` objects into one compound `VectorPath`.
#[derive(Clone, Debug, PartialEq)]
pub struct MakeCompoundPath {
    pub ids: Vec<ObjectId>,
    pub fill_rule: FillRule,
}

impl OneShot for MakeCompoundPath {
    type Output = ObjectId;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        let mut unique = HashSet::new();
        let mut count = 0usize;
        for &id in &self.ids {
            if unique.insert(id) && matches!(document.object_payload(id), Some(Payload::Path(_))) {
                count += 1;
            }
        }
        count >= 2
    }

    fn execute(self, session: &mut Session) -> OpResult<ObjectId> {
        let wanted: HashSet<ObjectId> = self.ids.into_iter().collect();
        let ordered_ids: Vec<ObjectId> = session
            .document
            .stack_order()
            .into_iter()
            .filter(|id| {
                wanted.contains(id)
                    && matches!(session.document.object_payload(*id), Some(Payload::Path(_)))
            })
            .collect();
        if ordered_ids.len() < 2 {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        let Some(&front_id) = ordered_ids.last() else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Some(Payload::Path(front_path)) = session.document.object_payload(front_id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let front_parent = session.document.object(front_id).and_then(|o| o.parent());
        let front_name = session
            .document
            .object(front_id)
            .map(|o| o.name().to_string())
            .unwrap_or_else(|| "Compound Path".to_string());

        let mut world_geoms = Vec::with_capacity(ordered_ids.len());
        for &id in &ordered_ids {
            let Some(obj) = session.document.object(id) else {
                return OpResult::Rejected(OpReject::PollFailed);
            };
            let Some(Payload::Path(path)) = session.document.object_payload(id) else {
                return OpResult::Rejected(OpReject::PollFailed);
            };
            let affine = obj.transform().to_affine(path.size());
            world_geoms.push(path.resolved_geometry(obj.transform().scale).transformed(affine));
        }

        let Some(compound_geom) = PathData::make_compound(world_geoms, self.fill_rule) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };

        let mut result = VectorPath::from_geometry(compound_geom);
        result.fill = front_path.fill;
        result.stroke = front_path.stroke;
        result.stroke_width = front_path.stroke_width;
        result.stroke_cap = front_path.stroke_cap;
        result.stroke_join = front_path.stroke_join;
        result.stroke_miter_limit = front_path.stroke_miter_limit;
        result.border_dashed = front_path.border_dashed;
        result.border_dash_length = front_path.border_dash_length;
        result.border_dash_gap = front_path.border_dash_gap;
        result.url = front_path.url;
        let shift = result.shift_to_origin();
        let new_transform = Transform2D {
            translation: shift,
            ..Transform2D::IDENTITY
        };

        let created = replace_objects_with_paths(
            session,
            &ordered_ids,
            vec![(front_name, result, new_transform, front_parent)],
            CommittedEdit::Path,
        );
        match created.into_iter().next() {
            Some(id) => OpResult::Done(id),
            None => OpResult::Rejected(OpReject::PollFailed),
        }
    }
}

/// Replaces two or more `Payload::Path` objects with a pathfinder result in one undo step.
///
/// Ids are ordered by [`Document::stack_order`], back-most first, matching `duckx-pathops`.
/// Unite, Intersect, and Exclude copy paint from the front-most input. Subtract copies
/// paint from the back-most input. Divide copies the front-most paint onto every fragment.
/// The operator does not test which input covers each fragment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathfinderApply {
    pub op: PathfinderOp,
    pub ids: Vec<ObjectId>,
}

impl OneShot for PathfinderApply {
    type Output = Vec<ObjectId>;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        ordered_valid_paths(document, &self.ids).is_some()
    }

    fn execute(self, session: &mut Session) -> OpResult<Vec<ObjectId>> {
        let Some(ordered) = ordered_valid_paths(&session.document, &self.ids) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let style_id = ordered[paint_source_index(self.op, ordered.len())];
        let Some(style_object) = session.document.object(style_id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let parent = style_object.parent();
        let base_name = style_object.name().to_string();
        let Some(Payload::Path(style_path)) = session.document.object_payload(style_id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };

        let mut world_geoms = Vec::with_capacity(ordered.len());
        for &id in &ordered {
            let Some(object) = session.document.object(id) else {
                return OpResult::Rejected(OpReject::PollFailed);
            };
            let Some(Payload::Path(path)) = session.document.object_payload(id) else {
                return OpResult::Rejected(OpReject::PollFailed);
            };
            let affine = object.transform().to_affine(path.size());
            world_geoms.push(
                path.resolved_geometry(object.transform().scale)
                    .transformed(affine),
            );
        }

        let geoms = match duckx_pathops::pathfinder(self.op, &world_geoms, 0.0) {
            Ok(geoms) => geoms,
            Err(_) => return OpResult::Rejected(OpReject::PollFailed),
        };
        let geoms: Vec<PathData> = geoms.into_iter().filter(PathData::is_valid).collect();
        if geoms.is_empty() {
            return OpResult::Rejected(OpReject::PollFailed);
        }

        let items = geoms
            .into_iter()
            .enumerate()
            .map(|(index, geometry)| {
                let mut path = VectorPath::from_geometry(geometry);
                copy_paint(&mut path, &style_path);
                let shift = path.shift_to_origin();
                let name = if index == 0 {
                    base_name.clone()
                } else {
                    format!("{base_name} {}", index + 1)
                };
                (
                    name,
                    path,
                    Transform2D {
                        translation: shift,
                        ..Transform2D::IDENTITY
                    },
                    parent,
                )
            })
            .collect();

        let created =
            replace_objects_with_paths(session, &ordered, items, CommittedEdit::Pathfinder);
        if created.is_empty() {
            OpResult::Rejected(OpReject::PollFailed)
        } else {
            OpResult::Done(created)
        }
    }
}

/// Live path ids in stack order, back-most first. `None` when any id is missing,
/// duplicated, not a valid path, or when fewer than two paths remain.
fn ordered_valid_paths(document: &Document, ids: &[ObjectId]) -> Option<Vec<ObjectId>> {
    let mut wanted = HashSet::new();
    for &id in ids {
        let Some(Payload::Path(path)) = document.object_payload(id) else {
            return None;
        };
        if !path.is_valid() || !wanted.insert(id) {
            return None;
        }
    }
    if wanted.len() < 2 {
        return None;
    }
    let ordered: Vec<ObjectId> = document
        .stack_order()
        .into_iter()
        .filter(|id| wanted.contains(id))
        .collect();
    (ordered.len() == wanted.len()).then_some(ordered)
}

/// Back-most index is 0. Divide uses the front-most path for every fragment.
fn paint_source_index(op: PathfinderOp, len: usize) -> usize {
    match op {
        PathfinderOp::Subtract => 0,
        PathfinderOp::Unite
        | PathfinderOp::Intersect
        | PathfinderOp::Exclude
        | PathfinderOp::Divide => len - 1,
    }
}

fn copy_paint(dest: &mut VectorPath, src: &VectorPath) {
    dest.fill = src.fill;
    dest.stroke = src.stroke;
    dest.stroke_width = src.stroke_width;
    dest.stroke_cap = src.stroke_cap;
    dest.stroke_join = src.stroke_join;
    dest.stroke_miter_limit = src.stroke_miter_limit;
    dest.border_dashed = src.border_dashed;
    dest.border_dash_length = src.border_dash_length;
    dest.border_dash_gap = src.border_dash_gap;
    dest.url = src.url.clone();
}

/// Splits a compound `Payload::Path` into one object per contour in a single undo step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReleaseCompoundPath {
    pub id: ObjectId,
}

impl OneShot for ReleaseCompoundPath {
    type Output = Vec<ObjectId>;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        matches!(
            document.object_payload(self.id),
            Some(Payload::Path(path)) if path.is_compound()
        )
    }

    fn execute(self, session: &mut Session) -> OpResult<Vec<ObjectId>> {
        let Some(obj) = session.document.object(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let parent = obj.parent();
        let base_name = obj.name().to_string();
        let transform = obj.transform();
        let Some(Payload::Path(path)) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        if !path.is_compound() {
            return OpResult::Rejected(OpReject::PollFailed);
        }

        let affine = transform.to_affine(path.size());
        let world_geom = path.resolved_geometry(transform.scale).transformed(affine);
        let parts = world_geom.release_compound();
        if parts.len() < 2 {
            return OpResult::Rejected(OpReject::PollFailed);
        }

        let items = parts
            .into_iter()
            .enumerate()
            .map(|(idx, geom)| {
                let mut part = VectorPath::from_geometry(geom);
                part.fill = path.fill;
                part.stroke = path.stroke;
                part.stroke_width = path.stroke_width;
                part.stroke_cap = path.stroke_cap;
                part.stroke_join = path.stroke_join;
                part.stroke_miter_limit = path.stroke_miter_limit;
                part.border_dashed = path.border_dashed;
                part.border_dash_length = path.border_dash_length;
                part.border_dash_gap = path.border_dash_gap;
                let shift = part.shift_to_origin();
                let name = if idx == 0 {
                    base_name.clone()
                } else {
                    format!("{base_name} {}", idx + 1)
                };
                (
                    name,
                    part,
                    Transform2D {
                        translation: shift,
                        ..Transform2D::IDENTITY
                    },
                    parent,
                )
            })
            .collect();

        let created = replace_objects_with_paths(session, &[self.id], items, CommittedEdit::Path);
        if created.is_empty() {
            OpResult::Rejected(OpReject::PollFailed)
        } else {
            OpResult::Done(created)
        }
    }
}

/// Sets the [`FillRule`] (`EvenOdd` or `NonZero`) on a `Payload::Path` object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetPathFillRule {
    pub id: ObjectId,
    pub fill_rule: FillRule,
}

impl OneShot for SetPathFillRule {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        matches!(document.object_payload(self.id), Some(Payload::Path(_)))
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(Payload::Path(before_path)) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        if before_path.fill_rule() == self.fill_rule {
            return OpResult::Done(());
        }
        let mut after_path = before_path.clone();
        after_path.set_fill_rule(self.fill_rule);
        let after = Payload::Path(after_path);
        if !session.document.replace_payload(self.id, after.clone()) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        session.commit(
            CommittedEdit::Path,
            vec![ObjectDelta::Payload {
                id: self.id,
                before: Payload::Path(before_path),
                after,
            }],
        );
        OpResult::Done(())
    }
}

/// Replaces a `Payload::Svg` object with converted `VectorPath` objects in a single undo step.
#[derive(Clone, Debug, PartialEq)]
pub struct ConvertSvgToPaths {
    pub svg_id: ObjectId,
    pub items: Vec<(String, VectorPath, Transform2D)>,
}

impl OneShot for ConvertSvgToPaths {
    type Output = Vec<ObjectId>;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        matches!(document.object_payload(self.svg_id), Some(Payload::Svg(_)))
            && !self.items.is_empty()
            && self.items.iter().all(|(_, p, _)| p.is_valid())
    }

    fn execute(self, session: &mut Session) -> OpResult<Vec<ObjectId>> {
        let Some(svg_obj) = session.document.object(self.svg_id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let parent = svg_obj.parent();
        let items = self
            .items
            .into_iter()
            .map(|(name, mut path, mut transform)| {
                let shift = path.shift_to_origin();
                if shift.x != 0.0 || shift.y != 0.0 {
                    let mapped = transform.map_vector(shift);
                    transform.translation.x += mapped.x;
                    transform.translation.y += mapped.y;
                }
                (name, path, transform, parent)
            })
            .collect();
        let created =
            replace_objects_with_paths(session, &[self.svg_id], items, CommittedEdit::SvgToPaths);
        if created.is_empty() {
            OpResult::Rejected(OpReject::PollFailed)
        } else {
            OpResult::Done(created)
        }
    }
}

fn replace_objects_with_paths(
    session: &mut Session,
    remove_ids: &[ObjectId],
    new_items: Vec<(String, VectorPath, Transform2D, Option<ObjectId>)>,
    edit: CommittedEdit,
) -> Vec<ObjectId> {
    let remove_set: HashSet<ObjectId> = remove_ids.iter().copied().collect();
    let mut deltas = Vec::new();
    let mut parent_before = Vec::new();

    for &id in remove_ids {
        let Some(state) = session.document.snapshot(id) else {
            continue;
        };
        for child in session.document.children(id) {
            if !remove_set.contains(&child) {
                let p = session.document.object(child).and_then(|o| o.parent());
                parent_before.push((child, p));
            }
        }
        deltas.push(ObjectDelta::Remove { id, state });
    }
    for (conn_id, connection) in session.document.connections_touching(&remove_set) {
        deltas.push(ObjectDelta::Disconnect {
            id: conn_id,
            connection,
        });
    }

    // Add new objects BEFORE removing old ones so arena slots stay disjoint across undo/redo.
    let mut created = Vec::with_capacity(new_items.len());
    for (name, path, transform, parent) in new_items {
        let valid_parent = parent.filter(|p| session.document.object(*p).is_some());
        if let Ok(id) = session
            .document
            .add_path(name, path, transform, valid_parent)
            && let Some(state) = session.document.snapshot(id)
        {
            deltas.push(ObjectDelta::Add { id, state });
            created.push(id);
        }
    }

    for delta in &deltas {
        if let Some(payload) = delta.retained_payload() {
            session.document.retain_payload(payload);
        }
    }
    for &id in remove_ids {
        session.remove_object(id);
    }
    for (child, before) in parent_before {
        let after = session.document.object(child).and_then(|o| o.parent());
        if before != after {
            deltas.push(ObjectDelta::Parent {
                id: child,
                before,
                after,
            });
        }
    }

    if !created.is_empty() {
        session.select_set(created.iter().copied());
    }
    session.commit_held(edit, deltas);
    created
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{Transform2D, Vec2};
    use crate::ops::{AddObject, NewObject};
    use crate::session::Session;
    use crate::{PathPoint, VectorPath};

    #[test]
    fn a_point_outside_the_box_renormalizes_on_confirm_and_undoes() {
        let mut session = Session::new(Vec2::new(200.0, 200.0));
        let id = match session.exec(AddObject {
            name: "box".into(),
            object: NewObject::Path(VectorPath::rectangle(10.0, 10.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("add failed: {reason:?}"),
        };
        let generation = session.document().object(id).unwrap().generation();
        let mut path = match session.document().object_payload(id).unwrap() {
            Payload::Path(path) => path,
            other => panic!("expected a path, got {other:?}"),
        };
        let mut pts = path.primary_points();
        pts[0].anchor = Vec2::new(-4.0, 1.0);
        path.set_contour_points(0, pts, true);
        assert!(
            session
                .exec(SetPath {
                    id,
                    path,
                    coalesce: false,
                })
                .is_done()
        );
        let transform = session.document().object(id).unwrap().transform();
        assert!((transform.translation.x + 4.0).abs() < 1e-4);
        assert!((transform.translation.y - 0.0).abs() < 1e-4);
        let Payload::Path(path) = session.document().object_payload(id).unwrap() else {
            panic!("expected a path");
        };
        assert!((path.bounds().min.x).abs() < 1e-4);
        assert!((path.bounds().min.y).abs() < 1e-4);
        assert!(session.document().object(id).unwrap().generation() > generation);
        assert_eq!(session.history().last_edit(), Some(CommittedEdit::Path));
        assert!(session.undo());
        assert_eq!(
            session
                .document()
                .object(id)
                .unwrap()
                .transform()
                .translation,
            Vec2::ZERO
        );
        let Payload::Path(path) = session.document().object_payload(id).unwrap() else {
            panic!("expected a path");
        };
        assert_eq!(path.primary_points()[0].anchor, Vec2::new(0.0, 0.0));
    }

    #[test]
    fn a_scaled_point_keeps_its_world_position_when_bounds_change() {
        let mut session = Session::new(Vec2::new(200.0, 200.0));
        let id = match session.exec(AddObject {
            name: "box".into(),
            object: NewObject::Path(VectorPath::rectangle(10.0, 10.0, 0.0)),
            transform: Transform2D {
                scale: Vec2::new(2.0, 2.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("add failed: {reason:?}"),
        };
        let mut path = match session.document().object_payload(id).unwrap() {
            Payload::Path(path) => path,
            other => panic!("expected a path, got {other:?}"),
        };
        let moved = Vec2::new(-4.0, 1.0);
        let before = session
            .document()
            .object(id)
            .unwrap()
            .transform()
            .map_point(moved, path.size());
        let mut pts = path.primary_points();
        pts[0].anchor = moved;
        path.set_contour_points(0, pts, true);
        assert!(
            session
                .exec(SetPath {
                    id,
                    path,
                    coalesce: false,
                })
                .is_done()
        );
        let object = session.document().object(id).unwrap();
        let Payload::Path(path) = session.document().object_payload(id).unwrap() else {
            panic!("expected a path");
        };
        let after = object
            .transform()
            .map_point(path.primary_points()[0].anchor, path.size());
        assert!((after.x - before.x).abs() < 1e-3);
        assert!((after.y - before.y).abs() < 1e-3);
        assert!((after.x + 13.0).abs() < 1e-3);
        assert!((after.y + 3.0).abs() < 1e-3);
    }

    #[test]
    fn deleting_down_to_one_point_is_rejected() {
        let mut session = Session::new(Vec2::new(40.0, 40.0));
        let id = match session.exec(AddObject {
            name: "line".into(),
            object: NewObject::Path(
                VectorPath::try_new(
                    vec![
                        PathPoint::corner(Vec2::new(0.0, 0.0)),
                        PathPoint::corner(Vec2::new(8.0, 0.0)),
                    ],
                    false,
                )
                .unwrap(),
            ),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("add failed: {reason:?}"),
        };
        let short = VectorPath::from_parts(vec![PathPoint::corner(Vec2::ZERO)], false);
        assert!(matches!(
            session.exec(SetPath {
                id,
                path: short,
                coalesce: false,
            }),
            OpResult::Rejected(_)
        ));
        let Payload::Path(path) = session.document().object_payload(id).unwrap() else {
            panic!("expected a path");
        };
        assert_eq!(path.primary_points().len(), 2);
    }

    #[test]
    fn coalesced_style_edits_are_one_undo_step() {
        let mut session = Session::new(Vec2::new(40.0, 40.0));
        let id = match session.exec(AddObject {
            name: "line".into(),
            object: NewObject::Path(
                VectorPath::try_new(
                    vec![
                        PathPoint::corner(Vec2::ZERO),
                        PathPoint::corner(Vec2::new(8.0, 0.0)),
                    ],
                    false,
                )
                .unwrap(),
            ),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("add failed: {reason:?}"),
        };
        let before = session.history.len();
        for width in [1.0, 4.0] {
            let Payload::Path(mut path) = session.document().object_payload(id).unwrap() else {
                panic!("expected a path");
            };
            path.stroke_width = width;
            assert!(
                session
                    .exec(SetPath {
                        id,
                        path,
                        coalesce: true,
                    })
                    .is_done()
            );
        }
        assert_eq!(session.history.len(), before + 1);
        assert!(session.undo());
        let Payload::Path(path) = session.document().object_payload(id).unwrap() else {
            panic!("expected a path");
        };
        assert_eq!(path.stroke_width, 0.0);
    }

    #[test]
    fn coalesced_corner_radius_edits_keep_transform_and_undo_redo() {
        let mut session = Session::new(Vec2::new(100.0, 100.0));
        let initial_transform = Transform2D {
            translation: Vec2::new(12.0, 18.0),
            rotation: 0.25,
            scale: Vec2::new(2.0, 1.5),
        };
        let id = match session.exec(AddObject {
            name: "rect".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 20.0, 0.0)),
            transform: initial_transform,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("add failed: {reason:?}"),
        };
        let before_len = session.history().len();
        for radius in [6.0, 12.0] {
            let Payload::Path(mut path) = session.document().object_payload(id).unwrap() else {
                panic!("expected a path");
            };
            path.corner_radius = radius;
            assert!(
                session
                    .exec(SetPath {
                        id,
                        path,
                        coalesce: true,
                    })
                    .is_done()
            );
        }
        assert_eq!(session.history().len(), before_len + 1);
        assert_eq!(
            session.document().object(id).unwrap().transform(),
            initial_transform
        );
        let Payload::Path(edited) = session.document().object_payload(id).unwrap() else {
            panic!("expected a path");
        };
        assert!((edited.corner_radius - 12.0).abs() < 1e-4);

        assert!(session.undo());
        assert_eq!(
            session.document().object(id).unwrap().transform(),
            initial_transform
        );
        let Payload::Path(undone) = session.document().object_payload(id).unwrap() else {
            panic!("expected a path");
        };
        assert_eq!(undone.corner_radius, 0.0);

        assert!(session.redo());
        let Payload::Path(redone) = session.document().object_payload(id).unwrap() else {
            panic!("expected a path");
        };
        assert!((redone.corner_radius - 12.0).abs() < 1e-4);
    }

    #[test]
    fn make_release_compound_and_fill_rule_undo_cleanly() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let OpResult::Done(outer_id) = session.exec(AddObject {
            name: "Outer".into(),
            object: NewObject::Path(VectorPath::rectangle(100.0, 100.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add outer");
        };
        let OpResult::Done(inner_id) = session.exec(AddObject {
            name: "Inner".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: Transform2D {
                translation: Vec2::new(30.0, 30.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add inner");
        };

        let OpResult::Done(compound_id) = session.exec(MakeCompoundPath {
            ids: vec![outer_id, inner_id],
            fill_rule: FillRule::EvenOdd,
        }) else {
            panic!("make compound");
        };
        assert_eq!(session.document().object_count(), 1);
        assert_eq!(session.document().hit_test(Vec2::new(50.0, 50.0)), None);
        assert_eq!(session.document().hit_test(Vec2::new(10.0, 10.0)), Some(compound_id));

        assert!(
            session
                .exec(SetPathFillRule {
                    id: compound_id,
                    fill_rule: FillRule::NonZero,
                })
                .is_done()
        );
        // Same-direction rectangles under NonZero fill the hole center!
        assert_eq!(
            session.document().hit_test(Vec2::new(50.0, 50.0)),
            Some(compound_id)
        );

        let OpResult::Done(released) = session.exec(ReleaseCompoundPath { id: compound_id }) else {
            panic!("release compound");
        };
        assert_eq!(released.len(), 2);
        assert_eq!(session.document().object_count(), 2);

        // Undo release -> back to 1 compound path; undo fill rule; undo make compound -> back to 2 originals.
        assert!(session.undo());
        assert_eq!(session.document().object_count(), 1);
        assert!(session.undo());
        assert!(session.undo());
        assert_eq!(session.document().object_count(), 2);
        assert!(session.document().object(outer_id).is_some());
        assert!(session.document().object(inner_id).is_some());
    }

    #[test]
    fn convert_svg_to_paths_replaces_svg_in_one_undo_step() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let OpResult::Done(svg_id) = session.exec(AddObject {
            name: "Icon".into(),
            object: NewObject::Svg {
                bytes: b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 10'><rect width='10' height='10'/></svg>".to_vec(),
                width: 40.0,
                height: 40.0,
                color: crate::Rgba::BLACK,
                preserve_colors: true,
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add svg");
        };
        let OpResult::Done(created) = session.exec(ConvertSvgToPaths {
            svg_id,
            items: vec![(
                "Rect".into(),
                VectorPath::rectangle(40.0, 40.0, 0.0),
                Transform2D::IDENTITY,
            )],
        }) else {
            panic!("convert svg");
        };
        assert_eq!(created.len(), 1);
        assert!(session.document().object(svg_id).is_none());
        assert_eq!(session.history().last_edit(), Some(CommittedEdit::SvgToPaths));
        assert!(session.undo());
        assert!(session.document().object(svg_id).is_some());
    }

    #[test]
    fn repeated_set_path_from_base_does_not_drift_and_undoes_in_one_step() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let mut teardrop = VectorPath::try_new(
            vec![
                PathPoint {
                    anchor: Vec2::new(20.0, 20.0),
                    handle_in: Some(Vec2::new(-20.0, 20.0)),
                    handle_out: Some(Vec2::new(25.0, -20.0)),
                },
                PathPoint {
                    anchor: Vec2::new(80.0, 20.0),
                    handle_in: Some(Vec2::new(-25.0, -20.0)),
                    handle_out: Some(Vec2::new(20.0, 20.0)),
                },
                PathPoint::corner(Vec2::new(50.0, 100.0)),
            ],
            true,
        )
        .unwrap();
        let shift = teardrop.shift_to_origin();
        let initial_transform = Transform2D {
            translation: Vec2::new(120.0 + shift.x, 80.0 + shift.y),
            rotation: 0.35,
            scale: Vec2::new(1.5, 1.25),
        };
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Teardrop".into(),
            object: NewObject::Path(teardrop.clone()),
            transform: initial_transform,
            parent: None,
        }) else {
            panic!("add teardrop");
        };

        let base_size = teardrop.size();
        let expected_anchor0_world =
            initial_transform.map_point(teardrop.primary_points()[0].anchor, base_size);
        let history_before = session.history().len();

        for step in 1..=20 {
            let radius = if step == 20 { 0.0 } else { (step as f32) * 1.5 };
            let mut next = teardrop.clone();
            let _ = next.round_corners(&[2], radius);
            assert!(
                session
                    .exec(SetPathFromBase {
                        id,
                        path: next,
                        base_size,
                        base_transform: initial_transform,
                        coalesce: true,
                    })
                    .is_done()
            );

            let cur_transform = session.document().object(id).unwrap().transform();
            let Payload::Path(cur_path) = session.document().object_payload(id).unwrap() else {
                panic!("expected path");
            };
            let actual_anchor0_world =
                cur_transform.map_point(cur_path.primary_points()[0].anchor, cur_path.size());
            assert!(
                (actual_anchor0_world.x - expected_anchor0_world.x).abs() < 1e-3
                    && (actual_anchor0_world.y - expected_anchor0_world.y).abs() < 1e-3,
                "step {step} drifted: expected {expected_anchor0_world}, got {actual_anchor0_world}"
            );
        }

        // First edit committed 1 step and all subsequent updates amended it (last restored base).
        assert_eq!(session.history().len(), history_before + 1);

        // Apply a non-zero round again, then verify 1 undo restores exact original path & transform.
        let mut rounded = teardrop.clone();
        assert!(rounded.round_corners(&[2], 12.0).is_some());
        assert!(
            session
                .exec(SetPathFromBase {
                    id,
                    path: rounded,
                    base_size,
                    base_transform: initial_transform,
                    coalesce: true,
                })
                .is_done()
        );
        assert_eq!(session.history().len(), history_before + 1);
        assert!(session.undo());
        let restored_transform = session.document().object(id).unwrap().transform();
        let Payload::Path(restored_path) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert_eq!(restored_transform, initial_transform);
        assert_eq!(restored_path, teardrop);
    }

    fn add_filled_rect(
        session: &mut Session,
        name: &str,
        width: f32,
        height: f32,
        at: Vec2,
        fill: crate::Rgba,
        stroke_width: f32,
    ) -> ObjectId {
        let mut path = VectorPath::rectangle(width, height, 0.0);
        path.fill = Some(fill);
        path.stroke_width = stroke_width;
        let OpResult::Done(id) = session.exec(AddObject {
            name: name.into(),
            object: NewObject::Path(path),
            transform: Transform2D {
                translation: at,
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add {name}");
        };
        id
    }

    fn path_fill(session: &Session, id: ObjectId) -> Option<crate::Rgba> {
        match session.document().object_payload(id) {
            Some(Payload::Path(path)) => path.fill,
            other => panic!("expected a path, got {other:?}"),
        }
    }

    #[test]
    fn pathfinder_unite_is_one_undo_step_and_restores_ids() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let red = crate::Rgba::new(1.0, 0.0, 0.0, 1.0);
        let blue = crate::Rgba::new(0.0, 0.0, 1.0, 1.0);
        let back = add_filled_rect(&mut session, "Back", 100.0, 100.0, Vec2::ZERO, red, 1.0);
        let front = add_filled_rect(
            &mut session,
            "Front",
            100.0,
            100.0,
            Vec2::new(50.0, 0.0),
            blue,
            3.0,
        );
        let back_z = session.document().object(back).unwrap().z_index();
        let front_z = session.document().object(front).unwrap().z_index();
        assert!(back_z < front_z);
        let history_before = session.history().len();

        let OpResult::Done(created) = session.exec(PathfinderApply {
            op: PathfinderOp::Unite,
            ids: vec![front, back],
        }) else {
            panic!("unite");
        };
        assert_eq!(created.len(), 1);
        assert_eq!(session.document().object_count(), 1);
        assert!(session.document().object(back).is_none());
        assert!(session.document().object(front).is_none());
        assert_eq!(session.history().len(), history_before + 1);
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::Pathfinder)
        );
        assert_eq!(session.selection().iter().collect::<Vec<_>>(), created);
        assert_eq!(path_fill(&session, created[0]), Some(blue));
        let Payload::Path(result) = session.document().object_payload(created[0]).unwrap() else {
            panic!("expected a path");
        };
        assert!((result.stroke_width - 3.0).abs() < 1e-4);
        assert!((result.size().x - 150.0).abs() < 1.0);
        assert_eq!(
            session.document().hit_test(Vec2::new(10.0, 10.0)),
            Some(created[0])
        );
        assert_eq!(
            session.document().hit_test(Vec2::new(120.0, 10.0)),
            Some(created[0])
        );

        assert!(session.undo());
        assert_eq!(session.history().len(), history_before);
        assert!(session.document().object(back).is_some());
        assert!(session.document().object(front).is_some());
        assert_eq!(session.document().object(back).unwrap().z_index(), back_z);
        assert_eq!(session.document().object(front).unwrap().z_index(), front_z);
        let order = session.document().stack_order();
        let back_at = order.iter().position(|id| *id == back).unwrap();
        let front_at = order.iter().position(|id| *id == front).unwrap();
        assert!(back_at < front_at);

        assert!(session.redo());
        assert_eq!(session.document().object_count(), 1);
        assert!(session.document().object(back).is_none());
        assert!(session.document().object(front).is_none());
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::Pathfinder)
        );
        assert!(session.undo());
        assert_eq!(session.document().object(back).unwrap().z_index(), back_z);
        assert_eq!(session.document().object(front).unwrap().z_index(), front_z);
    }

    #[test]
    fn pathfinder_subtract_cuts_a_hole_and_undoes() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let red = crate::Rgba::new(1.0, 0.0, 0.0, 1.0);
        let blue = crate::Rgba::new(0.0, 0.0, 1.0, 1.0);
        let back = add_filled_rect(&mut session, "Back", 100.0, 100.0, Vec2::ZERO, red, 2.0);
        let front = add_filled_rect(
            &mut session,
            "Front",
            40.0,
            40.0,
            Vec2::new(30.0, 30.0),
            blue,
            8.0,
        );
        let history_before = session.history().len();
        let OpResult::Done(created) = session.exec(PathfinderApply {
            op: PathfinderOp::Subtract,
            ids: vec![front, back],
        }) else {
            panic!("subtract");
        };
        assert_eq!(created.len(), 1);
        assert_eq!(session.history().len(), history_before + 1);
        assert_eq!(path_fill(&session, created[0]), Some(red));
        let Payload::Path(result) = session.document().object_payload(created[0]).unwrap() else {
            panic!("expected a path");
        };
        assert!(result.contour_count() >= 2);
        assert!((result.stroke_width - 2.0).abs() < 1e-4);
        assert_eq!(
            session.document().hit_test(Vec2::new(10.0, 10.0)),
            Some(created[0])
        );
        assert_eq!(session.document().hit_test(Vec2::new(50.0, 50.0)), None);

        assert!(session.undo());
        assert!(session.document().object(back).is_some());
        assert!(session.document().object(front).is_some());
        assert!(session.redo());
        assert_eq!(session.document().hit_test(Vec2::new(50.0, 50.0)), None);
        assert_eq!(
            session.document().hit_test(Vec2::new(10.0, 10.0)),
            Some(created[0])
        );
        assert!(session.undo());
        assert!(session.document().object(back).is_some());
        assert!(session.document().object(front).is_some());
    }

    #[test]
    fn pathfinder_poll_rejects_one_path_and_non_path_inputs() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let only = add_filled_rect(
            &mut session,
            "Only",
            40.0,
            40.0,
            Vec2::ZERO,
            crate::Rgba::BLACK,
            0.0,
        );
        let history_before = session.history().len();
        assert!(matches!(
            session.exec(PathfinderApply {
                op: PathfinderOp::Unite,
                ids: vec![only],
            }),
            OpResult::Rejected(OpReject::PollFailed)
        ));
        assert_eq!(session.history().len(), history_before);
        assert!(session.document().object(only).is_some());

        let other = add_filled_rect(
            &mut session,
            "Other",
            40.0,
            40.0,
            Vec2::new(80.0, 0.0),
            crate::Rgba::BLACK,
            0.0,
        );
        let OpResult::Done(svg_id) = session.exec(AddObject {
            name: "Icon".into(),
            object: NewObject::Svg {
                bytes: b"<svg xmlns='http://www.w3.org/2000/svg'/>".to_vec(),
                width: 40.0,
                height: 40.0,
                color: crate::Rgba::BLACK,
                preserve_colors: true,
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add svg");
        };
        let history_before = session.history().len();
        assert!(matches!(
            session.exec(PathfinderApply {
                op: PathfinderOp::Unite,
                ids: vec![only, svg_id],
            }),
            OpResult::Rejected(OpReject::PollFailed)
        ));
        assert!(matches!(
            session.exec(PathfinderApply {
                op: PathfinderOp::Intersect,
                ids: vec![only, other, svg_id],
            }),
            OpResult::Rejected(OpReject::PollFailed)
        ));
        assert_eq!(session.history().len(), history_before);
        assert!(session.document().object(only).is_some());
        assert!(session.document().object(other).is_some());
        assert!(session.document().object(svg_id).is_some());
    }

    #[test]
    fn pathfinder_divide_yields_multiple_objects() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let red = crate::Rgba::new(1.0, 0.0, 0.0, 1.0);
        let blue = crate::Rgba::new(0.0, 0.0, 1.0, 1.0);
        let back = add_filled_rect(&mut session, "Back", 100.0, 100.0, Vec2::ZERO, red, 1.0);
        let front = add_filled_rect(
            &mut session,
            "Front",
            100.0,
            100.0,
            Vec2::new(40.0, 40.0),
            blue,
            5.0,
        );
        let back_z = session.document().object(back).unwrap().z_index();
        let front_z = session.document().object(front).unwrap().z_index();
        let history_before = session.history().len();
        let OpResult::Done(created) = session.exec(PathfinderApply {
            op: PathfinderOp::Divide,
            ids: vec![back, front],
        }) else {
            panic!("divide");
        };
        assert!(created.len() > 1);
        assert_eq!(session.document().object_count(), created.len());
        assert!(session.document().object(back).is_none());
        assert!(session.document().object(front).is_none());
        assert_eq!(session.history().len(), history_before + 1);
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::Pathfinder)
        );
        for id in &created {
            assert_eq!(path_fill(&session, *id), Some(blue));
            let Payload::Path(path) = session.document().object_payload(*id).unwrap() else {
                panic!("expected a path");
            };
            assert!((path.stroke_width - 5.0).abs() < 1e-4);
        }

        assert!(session.undo());
        assert_eq!(session.document().object(back).unwrap().z_index(), back_z);
        assert_eq!(session.document().object(front).unwrap().z_index(), front_z);
        assert!(session.redo());
        assert_eq!(session.document().object_count(), created.len());
        assert!(session.document().object(back).is_none());
    }

    #[test]
    fn pathfinder_empty_intersect_rejects_without_a_mutation() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let left = add_filled_rect(
            &mut session,
            "Left",
            40.0,
            40.0,
            Vec2::ZERO,
            crate::Rgba::BLACK,
            0.0,
        );
        let right = add_filled_rect(
            &mut session,
            "Right",
            40.0,
            40.0,
            Vec2::new(200.0, 0.0),
            crate::Rgba::BLACK,
            0.0,
        );
        let history_before = session.history().len();
        assert!(matches!(
            session.exec(PathfinderApply {
                op: PathfinderOp::Intersect,
                ids: vec![left, right],
            }),
            OpResult::Rejected(OpReject::PollFailed)
        ));
        assert_eq!(session.history().len(), history_before);
        assert_eq!(session.document().object_count(), 2);
        assert!(session.document().object(left).is_some());
        assert!(session.document().object(right).is_some());
    }
}
