//! `path.set`, compound path operations, SVG-to-paths conversion, and pathfinder.

use std::collections::{BTreeSet, HashSet};

use duckx_geom::{AnchorRef, FillRule, PathData};

pub use duckx_pathops::PathfinderOp;

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Document, Payload, VectorPath};
use crate::math::{Transform2D, Vec2};
use crate::ops::history::ObjectDelta;
use crate::ops::{AlignKind, CommittedEdit, DistributeKind, OneShot, OpReject, OpResult};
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
        self.path.is_valid() && matches!(document.object_payload(self.id), Some(Payload::Path(_)))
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
        self.path.is_valid() && matches!(document.object_payload(self.id), Some(Payload::Path(_)))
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

pub(super) fn execute_set_path(
    session: &mut Session,
    id: ObjectId,
    path: VectorPath,
    reference: Option<(Vec2, Transform2D)>,
    coalesce: bool,
) -> OpResult<()> {
    let Some(Payload::Path(before_path)) = session.document.object_payload(id) else {
        return OpResult::Rejected(crate::ops::OpReject::PollFailed);
    };
    let Some(before_transform) = session.document.object(id).map(|object| object.transform())
    else {
        return OpResult::Rejected(crate::ops::OpReject::PollFailed);
    };
    let (ref_size, ref_transform) = reference.unwrap_or((before_path.size(), before_transform));
    let (path, after_transform) = place_path(path, ref_size, ref_transform);
    let after = Payload::Path(path);
    if after == Payload::Path(before_path.clone()) && after_transform == before_transform {
        return OpResult::Done(());
    }
    if coalesce
        && session.matches_single_burst(CommittedEdit::Path, id)
        && session
            .history
            .amend_path(id, after.clone(), before_transform, after_transform)
    {
        session.document.replace_payload(id, after);
        if after_transform != before_transform {
            session.document.set_transform(id, after_transform);
        }
        session.discard_redo();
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
    session.set_single_burst(CommittedEdit::Path, id, coalesce);
    OpResult::Done(())
}

/// Shifts `path` so its bounds minimum is the origin and moves `ref_transform`
/// so world positions stay put, including when scale is not 1.
fn place_path(
    path: VectorPath,
    ref_size: Vec2,
    ref_transform: Transform2D,
) -> (VectorPath, Transform2D) {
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
    (path, after_transform)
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
        ordered_valid_paths(document, &self.ids).is_some()
    }

    fn execute(self, session: &mut Session) -> OpResult<ObjectId> {
        let Some(ordered_ids) = ordered_valid_paths(&session.document, &self.ids) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let mut remove_set = HashSet::new();
        for &id in &self.ids {
            crate::data::collect_group_tree(&session.document, id, &mut remove_set);
        }
        for &id in &ordered_ids {
            remove_set.insert(id);
        }
        let remove_ids: Vec<ObjectId> = session
            .document
            .stack_order()
            .into_iter()
            .filter(|id| remove_set.contains(id))
            .collect();
        let Some(&front_id) = ordered_ids.last() else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Some(Payload::Path(front_path)) = session.document.object_payload(front_id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        // Prefer the selection's top-level parent (group's parent), not a leaf under a dying group.
        let front_parent = self
            .ids
            .iter()
            .rev()
            .find_map(|id| session.document.object(*id).map(|o| o.parent()))
            .flatten()
            .filter(|p| !remove_set.contains(p))
            .or_else(|| {
                session
                    .document
                    .object(front_id)
                    .and_then(|o| o.parent())
                    .filter(|p| !remove_set.contains(p))
            });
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
            world_geoms.push(
                path.resolved_geometry(obj.transform().scale)
                    .transformed(affine),
            );
        }

        let Some(compound_geom) = PathData::make_compound(world_geoms, self.fill_rule) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };

        let mut result = VectorPath::from_geometry(compound_geom);
        result.fill = front_path.fill.clone();
        result.stroke = front_path.stroke.clone();
        result.stroke_width = front_path.stroke_width;
        result.stroke_cap = front_path.stroke_cap;
        result.stroke_join = front_path.stroke_join;
        result.stroke_miter_limit = front_path.stroke_miter_limit;
        result.stroke_align = front_path.stroke_align;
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
            &remove_ids,
            vec![(front_name, result, new_transform, front_parent)],
            CommittedEdit::Path,
        );
        match created.into_iter().next() {
            Some(id) => OpResult::Done(id),
            None => OpResult::Rejected(OpReject::PollFailed),
        }
    }
}

/// Replaces path inputs with a pathfinder result in one undo step.
///
/// Accepts either:
/// - two or more `Payload::Path` objects (ordered by [`Document::stack_order`],
///   back-most first), or
/// - a single compound path, whose contours are expanded into pathfinder inputs
///   (back-most contour first) so Pathfinder works after Create Outline / Make Compound.
///
/// Unite, Intersect, and Exclude copy paint from the front-most input. Subtract copies
/// paint from the back-most input. Divide copies the front-most paint onto every fragment.
/// Trim and crop copy paint from the top-most input that covers each result. Crop skips
/// the front-most input, which is only the clip. Merge starts from trim faces and unions
/// faces that share a fill color. Same-fill union is not done in `duckx-pathops`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathfinderApply {
    pub op: PathfinderOp,
    pub ids: Vec<ObjectId>,
}

impl OneShot for PathfinderApply {
    type Output = Vec<ObjectId>;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        pathfinder_inputs(document, &self.ids).is_some()
    }

    fn execute(self, session: &mut Session) -> OpResult<Vec<ObjectId>> {
        let Some((remove_ids, world_geoms, paints)) =
            pathfinder_inputs(&session.document, &self.ids)
        else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let mut remove_set: HashSet<ObjectId> = remove_ids.iter().copied().collect();
        for &id in &self.ids {
            crate::data::collect_group_tree(&session.document, id, &mut remove_set);
        }
        let remove_ids: Vec<ObjectId> = session
            .document
            .stack_order()
            .into_iter()
            .filter(|id| remove_set.contains(id))
            .collect();

        let geoms = match duckx_pathops::pathfinder(self.op, &world_geoms, 0.0) {
            Ok(geoms) => geoms,
            Err(_) => return OpResult::Rejected(OpReject::PollFailed),
        };
        let geoms: Vec<PathData> = geoms.into_iter().filter(PathData::is_valid).collect();
        if geoms.is_empty() {
            return OpResult::Rejected(OpReject::PollFailed);
        }

        let pairs = match self.op {
            PathfinderOp::Merge => {
                let Some(pairs) = merge_same_fill(&world_geoms, geoms, &paints) else {
                    return OpResult::Rejected(OpReject::PollFailed);
                };
                pairs
            }
            PathfinderOp::Trim => geoms
                .into_iter()
                .map(|geometry| {
                    let source = face_source(&world_geoms, &geometry, false);
                    (geometry, source)
                })
                .collect(),
            PathfinderOp::Crop => geoms
                .into_iter()
                .map(|geometry| {
                    let source = face_source(&world_geoms, &geometry, true);
                    (geometry, source)
                })
                .collect(),
            other => {
                let source = paint_source_index(other, paints.len());
                geoms
                    .into_iter()
                    .map(|geometry| (geometry, source))
                    .collect()
            }
        };
        if pairs.is_empty() {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        let items = paint_items(pairs, &paints);

        let created =
            replace_objects_with_paths(session, &remove_ids, items, CommittedEdit::Pathfinder);
        if created.is_empty() {
            OpResult::Rejected(OpReject::PollFailed)
        } else {
            OpResult::Done(created)
        }
    }
}

/// Converts each path's stroke into a filled outline path. One undo step.
///
/// If a path has a visible fill, the original object keeps its fill (with stroke cleared)
/// and the outlined stroke is inserted immediately above it as `"<Name> Stroke"`.
/// If a path is stroke-only, it is converted in place. Paths with no stroke width are
/// left unchanged. At least one selected path must have a stroke.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineStroke {
    pub ids: Vec<ObjectId>,
}

impl OneShot for OutlineStroke {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        if self.ids.is_empty() {
            return false;
        }
        let mut seen = HashSet::new();
        let mut stroked = false;
        for &id in &self.ids {
            if !seen.insert(id) {
                return false;
            }
            match document.object_payload(id) {
                Some(Payload::Path(path)) if path.is_valid() => {
                    stroked |= path.stroke_width > 0.0;
                }
                _ => return false,
            }
        }
        stroked
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let wanted: HashSet<ObjectId> = self.ids.iter().copied().collect();
        let ordered: Vec<ObjectId> = session
            .document
            .stack_order()
            .into_iter()
            .filter(|id| wanted.contains(id))
            .collect();
        if ordered.len() != wanted.len() {
            return OpResult::Rejected(OpReject::PollFailed);
        }

        struct PlannedOutline {
            id: ObjectId,
            name: String,
            parent: Option<ObjectId>,
            before_path: VectorPath,
            before_transform: Transform2D,
            stroke_path: VectorPath,
            stroke_transform: Transform2D,
            preserve_fill: bool,
        }

        let mut planned = Vec::new();
        for id in ordered {
            let Some(object) = session.document.object(id) else {
                return OpResult::Rejected(OpReject::PollFailed);
            };
            let Some(Payload::Path(path)) = session.document.object_payload(id) else {
                return OpResult::Rejected(OpReject::PollFailed);
            };
            if path.stroke_width <= 0.0 {
                continue;
            }
            let before_transform = object.transform();
            let Some(outlined) = path.outline_stroke_geometry(before_transform.scale) else {
                return OpResult::Rejected(OpReject::PollFailed);
            };
            let mut next = VectorPath::from_geometry(outlined);
            next.fill = Some(path.stroke.clone());
            next.stroke = crate::Paint::TRANSPARENT;
            next.stroke_width = 0.0;
            next.url = path.url.clone();
            let (stroke_path, stroke_transform) = place_path(next, path.size(), before_transform);
            planned.push(PlannedOutline {
                id,
                name: object.name().to_string(),
                parent: object.parent(),
                preserve_fill: path.fill.as_ref().is_some_and(crate::Paint::is_visible),
                before_path: path.clone(),
                before_transform,
                stroke_path,
                stroke_transform,
            });
        }
        if planned.is_empty() {
            return OpResult::Rejected(OpReject::PollFailed);
        }

        let mut deltas = Vec::new();
        let mut resulting_ids = Vec::with_capacity(planned.len() * 2);
        let mut created_any = false;

        for item in planned {
            if item.preserve_fill {
                let mut fill_only = item.before_path.clone();
                fill_only.stroke = crate::Paint::TRANSPARENT;
                fill_only.stroke_width = 0.0;
                let before = Payload::Path(item.before_path);
                let after = Payload::Path(fill_only);
                if !session.document.replace_payload(item.id, after.clone()) {
                    return OpResult::Rejected(OpReject::PollFailed);
                }
                deltas.push(ObjectDelta::Payload {
                    id: item.id,
                    before,
                    after,
                });

                let Some(base_z) = session.document.object(item.id).map(|o| o.z_index()) else {
                    return OpResult::Rejected(OpReject::PollFailed);
                };
                let target_z = base_z.saturating_add(1);
                let stroke_name = format!("{} Stroke", item.name);
                let valid_parent = item.parent.filter(|p| session.document.object(*p).is_some());
                let Ok(stroke_id) = session.document.add_path(
                    stroke_name,
                    item.stroke_path,
                    item.stroke_transform,
                    valid_parent,
                ) else {
                    return OpResult::Rejected(OpReject::PollFailed);
                };

                // Shift live objects at or above `target_z` up by +1 so the outlined stroke sits
                // immediately above its source fill object.
                let to_shift: Vec<(ObjectId, i32)> = session
                    .document
                    .stack_order()
                    .into_iter()
                    .filter(|&oid| oid != stroke_id)
                    .filter_map(|oid| {
                        let z = session.document.object(oid)?.z_index();
                        (z >= target_z).then_some((oid, z))
                    })
                    .collect();
                for (oid, before_z) in to_shift {
                    let after_z = before_z.saturating_add(1);
                    session.document.set_z_index(oid, after_z);
                    deltas.push(ObjectDelta::ZIndex {
                        id: oid,
                        before: before_z,
                        after: after_z,
                    });
                }
                session.document.set_z_index(stroke_id, target_z);
                if let Some(state) = session.document.snapshot(stroke_id) {
                    session.document.retain_payload(&state.payload);
                    deltas.push(ObjectDelta::Add {
                        id: stroke_id,
                        state,
                    });
                }

                resulting_ids.push(item.id);
                resulting_ids.push(stroke_id);
                created_any = true;
            } else {
                let after = Payload::Path(item.stroke_path);
                let before = Payload::Path(item.before_path);
                if after == before && item.stroke_transform == item.before_transform {
                    resulting_ids.push(item.id);
                    continue;
                }
                if !session.document.replace_payload(item.id, after.clone()) {
                    return OpResult::Rejected(OpReject::PollFailed);
                }
                if item.stroke_transform != item.before_transform {
                    session
                        .document
                        .set_transform(item.id, item.stroke_transform);
                }
                deltas.push(ObjectDelta::Payload {
                    id: item.id,
                    before,
                    after,
                });
                if item.stroke_transform != item.before_transform {
                    deltas.push(ObjectDelta::Transform {
                        id: item.id,
                        before: item.before_transform,
                        after: item.stroke_transform,
                    });
                }
                resulting_ids.push(item.id);
            }
        }
        if deltas.is_empty() {
            return OpResult::Done(());
        }
        if created_any {
            session.select_set(resulting_ids);
        }
        session.commit(CommittedEdit::Path, deltas);
        session.clear_burst();
        OpResult::Done(())
    }
}

/// Live path ids in stack order, back-most first. `None` when any id is missing,
/// duplicated, not a valid path, or when fewer than two paths remain.
fn ordered_valid_paths(document: &Document, ids: &[ObjectId]) -> Option<Vec<ObjectId>> {
    let expanded = crate::data::expand_to_path_ids(document, ids)?;
    let mut wanted = HashSet::new();
    for id in expanded {
        if !wanted.insert(id) {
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

/// Pathfinder inputs: either 2+ path objects, or one compound path expanded by contour.
///
/// Returns `(remove_ids, world_geoms, paints)` with `world_geoms.len() >= 2`.
fn pathfinder_inputs(
    document: &Document,
    ids: &[ObjectId],
) -> Option<(Vec<ObjectId>, Vec<PathData>, Vec<InputPaint>)> {
    if let Some(ordered) = ordered_valid_paths(document, ids) {
        let mut world_geoms = Vec::with_capacity(ordered.len());
        let mut paints = Vec::with_capacity(ordered.len());
        for &id in &ordered {
            let object = document.object(id)?;
            let Payload::Path(path) = document.object_payload(id)? else {
                return None;
            };
            if !path.is_valid() {
                return None;
            }
            let affine = object.transform().to_affine(path.size());
            world_geoms.push(
                path.resolved_geometry(object.transform().scale)
                    .transformed(affine),
            );
            paints.push(InputPaint {
                name: object.name().to_string(),
                parent: object.parent(),
                path: path.clone(),
            });
        }
        return Some((ordered, world_geoms, paints));
    }

    // Single compound path → treat each contour as a pathfinder input.
    let expanded = crate::data::expand_to_path_ids(document, ids)?;
    if expanded.len() != 1 {
        return None;
    }
    let id = expanded[0];
    let object = document.object(id)?;
    let Payload::Path(path) = document.object_payload(id)? else {
        return None;
    };
    if !path.is_valid() || !path.is_compound() {
        return None;
    }
    let affine = object.transform().to_affine(path.size());
    let world = path
        .resolved_geometry(object.transform().scale)
        .transformed(affine);
    let parts = world.release_compound();
    if parts.len() < 2 {
        return None;
    }
    let paint = InputPaint {
        name: object.name().to_string(),
        parent: object.parent(),
        path: path.clone(),
    };
    let paints = vec![paint; parts.len()];
    Some((vec![id], parts, paints))
}

/// Back-most index is 0. Divide uses the front-most path for every fragment.
/// Trim, merge, and crop pick a source per face instead.
fn paint_source_index(op: PathfinderOp, len: usize) -> usize {
    match op {
        PathfinderOp::Subtract => 0,
        PathfinderOp::Unite
        | PathfinderOp::Intersect
        | PathfinderOp::Exclude
        | PathfinderOp::Divide
        | PathfinderOp::Trim
        | PathfinderOp::Merge
        | PathfinderOp::Crop => len - 1,
    }
}

#[derive(Clone)]
struct InputPaint {
    name: String,
    parent: Option<ObjectId>,
    path: VectorPath,
}

fn paint_items(
    pairs: Vec<(PathData, usize)>,
    paints: &[InputPaint],
) -> Vec<(String, VectorPath, Transform2D, Option<ObjectId>)> {
    pairs
        .into_iter()
        .enumerate()
        .map(|(index, (geometry, source))| {
            let paint = &paints[source];
            let mut path = VectorPath::from_geometry(geometry);
            copy_paint(&mut path, &paint.path);
            let shift = path.shift_to_origin();
            let name = if index == 0 {
                paint.name.clone()
            } else {
                format!("{} {}", paint.name, index + 1)
            };
            (
                name,
                path,
                Transform2D {
                    translation: shift,
                    ..Transform2D::IDENTITY
                },
                paint.parent,
            )
        })
        .collect()
}

fn face_source(world: &[PathData], face: &PathData, crop: bool) -> usize {
    let end = if crop {
        world.len().saturating_sub(1)
    } else {
        world.len()
    };
    if end == 0 {
        return 0;
    }
    if let Some(point) = interior_point(face) {
        let mut found = None;
        for (index, geom) in world.iter().enumerate().take(end) {
            if duckx_geom::hit::fill_contains(&geom.to_bezpath(), geom.fill_rule, point) {
                found = Some(index);
            }
        }
        if let Some(index) = found {
            return index;
        }
    }
    end - 1
}

fn interior_point(path: &PathData) -> Option<duckx_geom::Point> {
    use duckx_geom::{ParamCurve, Point};
    let bez = path.to_bezpath();
    for seg in bez.segments() {
        let start = seg.start();
        let end = seg.end();
        let dx = end.x - start.x;
        let dy = end.y - start.y;
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1e-8 {
            continue;
        }
        let mid = seg.eval(0.5);
        let nx = -dy / len;
        let ny = dx / len;
        for sign in [1.0, -1.0] {
            for dist in [0.5, 2.0, 8.0] {
                let point = Point::new(mid.x + nx * sign * dist, mid.y + ny * sign * dist);
                if duckx_geom::hit::fill_contains(&bez, path.fill_rule, point) {
                    return Some(point);
                }
            }
        }
    }
    None
}

/// Unions trim faces that share a fill. The kept paint is the front-most face in the group.
fn merge_same_fill(
    world: &[PathData],
    faces: Vec<PathData>,
    paints: &[InputPaint],
) -> Option<Vec<(PathData, usize)>> {
    let mut groups: Vec<(Option<crate::Paint>, Vec<PathData>, usize)> = Vec::new();
    for face in faces {
        let source = face_source(world, &face, false);
        let fill = paints[source].path.fill.clone();
        if let Some(group) = groups.iter_mut().find(|group| group.0 == fill) {
            group.1.push(face);
            if source > group.2 {
                group.2 = source;
            }
        } else {
            groups.push((fill, vec![face], source));
        }
    }
    let mut merged = Vec::with_capacity(groups.len());
    for (_, geoms, source) in groups {
        let geometry = if geoms.len() == 1 {
            geoms.into_iter().next()?
        } else {
            let united =
                duckx_pathops::boolean(duckx_pathops::BooleanOp::Union, &geoms, 0.0).ok()?;
            if !united.is_valid() {
                return None;
            }
            united
        };
        merged.push((geometry, source));
    }
    merged.sort_by_key(|(_, source)| *source);
    Some(merged)
}

fn copy_paint(dest: &mut VectorPath, src: &VectorPath) {
    dest.fill = src.fill.clone();
    dest.stroke = src.stroke.clone();
    dest.stroke_width = src.stroke_width;
    dest.stroke_cap = src.stroke_cap;
    dest.stroke_join = src.stroke_join;
    dest.stroke_miter_limit = src.stroke_miter_limit;
    dest.stroke_align = src.stroke_align;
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
                part.fill = path.fill.clone();
                part.stroke = path.stroke.clone();
                part.stroke_width = path.stroke_width;
                part.stroke_cap = path.stroke_cap;
                part.stroke_join = path.stroke_join;
                part.stroke_miter_limit = path.stroke_miter_limit;
                part.stroke_align = path.stroke_align;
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

/// Merges adjacent anchors, closes an open contour from its endpoints, or welds two open contours.
///
/// Returns the resulting merged [`AnchorRef`] positions in a single undo step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergePathPoints {
    pub id: ObjectId,
    pub points: Vec<AnchorRef>,
}

impl OneShot for MergePathPoints {
    type Output = Vec<AnchorRef>;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        matches!(
            document.object_payload(self.id),
            Some(Payload::Path(path)) if path.can_merge_anchors(&self.points)
        )
    }

    fn execute(self, session: &mut Session) -> OpResult<Vec<AnchorRef>> {
        let Some(Payload::Path(mut path)) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Some(merged) = path.merge_anchors(&self.points) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        if !path.is_valid() {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        match execute_set_path(session, self.id, path, None, false) {
            OpResult::Done(()) => OpResult::Done(merged),
            OpResult::Rejected(r) => OpResult::Rejected(r),
        }
    }
}

fn valid_anchor(path: &VectorPath, anchor: AnchorRef) -> bool {
    path.geometry
        .subpath(anchor.contour)
        .is_some_and(|sp| anchor.anchor < sp.points.len())
}

pub(super) fn unique_valid_anchors(path: &VectorPath, points: &[AnchorRef]) -> Vec<AnchorRef> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for &p in points {
        if valid_anchor(path, p) && seen.insert((p.contour, p.anchor)) {
            out.push(p);
        }
    }
    out
}

/// Aligns 2 or more anchors of a `Payload::Path` object along a world-space edge or center axis,
/// or pins `key_point` stationary and aligns all other selected anchors to its world coordinate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlignPathPoints {
    pub id: ObjectId,
    pub points: Vec<AnchorRef>,
    pub kind: AlignKind,
    pub key_point: Option<AnchorRef>,
}

impl OneShot for AlignPathPoints {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        let Some(Payload::Path(path)) = document.object_payload(self.id) else {
            return false;
        };
        let refs = unique_valid_anchors(&path, &self.points);
        match self.key_point {
            Some(kp) => {
                valid_anchor(&path, kp)
                    && if refs.contains(&kp) {
                        refs.len() >= 2
                    } else {
                        !refs.is_empty()
                    }
            }
            None => refs.len() >= 2,
        }
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(transform) = session.document.object(self.id).map(|o| o.transform()) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Some(Payload::Path(mut path)) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let refs = unique_valid_anchors(&path, &self.points);
        let pivot = path.size();
        let horizontal = matches!(
            self.kind,
            AlignKind::Left | AlignKind::CenterH | AlignKind::Right
        );
        let target = if let Some(kp) = self.key_point {
            if !valid_anchor(&path, kp) {
                return OpResult::Rejected(OpReject::PollFailed);
            }
            let has_other = if refs.contains(&kp) {
                refs.len() >= 2
            } else {
                !refs.is_empty()
            };
            if !has_other {
                return OpResult::Rejected(OpReject::PollFailed);
            }
            let local = path.geometry.subpaths[kp.contour].points[kp.anchor].anchor;
            let kw = transform.map_point(Vec2::new(local.x as f32, local.y as f32), pivot);
            if horizontal { kw.x } else { kw.y }
        } else {
            if refs.len() < 2 {
                return OpResult::Rejected(OpReject::PollFailed);
            }
            let mut min_x = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut min_y = f32::INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            for &a in &refs {
                let local = path.geometry.subpaths[a.contour].points[a.anchor].anchor;
                let w = transform.map_point(Vec2::new(local.x as f32, local.y as f32), pivot);
                min_x = min_x.min(w.x);
                max_x = max_x.max(w.x);
                min_y = min_y.min(w.y);
                max_y = max_y.max(w.y);
            }
            match self.kind {
                AlignKind::Left => min_x,
                AlignKind::CenterH => (min_x + max_x) * 0.5,
                AlignKind::Right => max_x,
                AlignKind::Top => min_y,
                AlignKind::CenterV => (min_y + max_y) * 0.5,
                AlignKind::Bottom => max_y,
            }
        };
        for a in refs {
            if Some(a) == self.key_point {
                continue;
            }
            let sp = &path.geometry.subpaths[a.contour];
            let local = sp.points[a.anchor].anchor;
            let mut w = transform.map_point(Vec2::new(local.x as f32, local.y as f32), pivot);
            if horizontal {
                w.x = target;
            } else {
                w.y = target;
            }
            let next_local = transform.unmap_point(w, pivot);
            let pt = &mut path.geometry.subpaths[a.contour].points[a.anchor];
            pt.anchor = duckx_geom::Point::new(f64::from(next_local.x), f64::from(next_local.y));
        }
        execute_set_path(session, self.id, path, None, false)
    }
}

/// Distributes 3 or more anchors of a `Payload::Path` evenly along world X or Y.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DistributePathPoints {
    pub id: ObjectId,
    pub points: Vec<AnchorRef>,
    pub kind: DistributeKind,
}

impl OneShot for DistributePathPoints {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        let Some(Payload::Path(path)) = document.object_payload(self.id) else {
            return false;
        };
        unique_valid_anchors(&path, &self.points).len() >= 3
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(transform) = session.document.object(self.id).map(|o| o.transform()) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Some(Payload::Path(mut path)) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let refs = unique_valid_anchors(&path, &self.points);
        if refs.len() < 3 {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        let pivot = path.size();
        let mut items: Vec<(AnchorRef, Vec2)> = refs
            .into_iter()
            .map(|a| {
                let local = path.geometry.subpaths[a.contour].points[a.anchor].anchor;
                let w = transform.map_point(Vec2::new(local.x as f32, local.y as f32), pivot);
                (a, w)
            })
            .collect();
        let horizontal = matches!(self.kind, DistributeKind::Horizontal);
        items.sort_by(|(ra, wa), (rb, wb)| {
            let coord_cmp = if horizontal {
                wa.x.total_cmp(&wb.x)
            } else {
                wa.y.total_cmp(&wb.y)
            };
            coord_cmp.then_with(|| (ra.contour, ra.anchor).cmp(&(rb.contour, rb.anchor)))
        });
        let n = items.len();
        let first_val = if horizontal {
            items[0].1.x
        } else {
            items[0].1.y
        };
        let last_val = if horizontal {
            items[n - 1].1.x
        } else {
            items[n - 1].1.y
        };
        let span = last_val - first_val;
        if span.abs() > 1e-4 {
            let denom = (n - 1) as f32;
            for (idx, (a, mut w)) in items.into_iter().enumerate().take(n - 1).skip(1) {
                let target = first_val + span * (idx as f32 / denom);
                if horizontal {
                    w.x = target;
                } else {
                    w.y = target;
                }
                let local = transform.unmap_point(w, pivot);
                let pt = &mut path.geometry.subpaths[a.contour].points[a.anchor];
                pt.anchor = duckx_geom::Point::new(f64::from(local.x), f64::from(local.y));
            }
        }
        execute_set_path(session, self.id, path, None, false)
    }
}

/// Replaces a `Payload::Svg` object with converted `VectorPath` objects in a single undo step.
#[derive(Clone, Debug, PartialEq)]
pub struct ConvertSvgToPaths {
    pub svg_id: ObjectId,
    pub items: Vec<(String, VectorPath, Transform2D)>,
}

/// One Text object and the path items that replace it.
#[derive(Clone, Debug, PartialEq)]
pub struct TextPathReplacement {
    pub text_id: ObjectId,
    pub items: Vec<(String, VectorPath, Transform2D)>,
}

/// Replaces one or more `Payload::Text` objects with converted vector paths
/// in a single undo step.
///
/// When `group_per_text` is `true`, any replacement that produces more than one
/// path (for example, a background path plus glyph outlines, or multi-color runs)
/// is wrapped inside a [`Group`](crate::data::Group).
#[derive(Clone, Debug, PartialEq)]
pub struct ConvertTextToPaths {
    pub replacements: Vec<TextPathReplacement>,
    pub group_per_text: bool,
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

impl OneShot for ConvertTextToPaths {
    type Output = Vec<ObjectId>;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        if self.replacements.is_empty() {
            return false;
        }
        let mut seen = HashSet::new();
        for replacement in &self.replacements {
            if !seen.insert(replacement.text_id) {
                return false;
            }
            if !matches!(
                document.object_payload(replacement.text_id),
                Some(Payload::Text(_))
            ) {
                return false;
            }
            if replacement.items.is_empty()
                || !replacement.items.iter().all(|(_, p, _)| p.is_valid())
            {
                return false;
            }
        }
        true
    }

    fn execute(self, session: &mut Session) -> OpResult<Vec<ObjectId>> {
        let mut remove_ids = Vec::with_capacity(self.replacements.len());
        let mut per_text_items = Vec::with_capacity(self.replacements.len());
        for replacement in self.replacements {
            let Some(text_obj) = session.document.object(replacement.text_id) else {
                return OpResult::Rejected(OpReject::PollFailed);
            };
            let parent = text_obj.parent();
            let text_name = text_obj.name().to_string();
            remove_ids.push(replacement.text_id);
            let mut items = Vec::with_capacity(replacement.items.len());
            for (name, mut path, mut transform) in replacement.items {
                let shift = path.shift_to_origin();
                if shift.x != 0.0 || shift.y != 0.0 {
                    let mapped = transform.map_vector(shift);
                    transform.translation.x += mapped.x;
                    transform.translation.y += mapped.y;
                }
                items.push((name, path, transform, parent));
            }
            per_text_items.push((text_name, parent, items));
        }

        if !self.group_per_text {
            let new_items = per_text_items
                .into_iter()
                .flat_map(|(_, _, items)| items)
                .collect();
            let created = replace_objects_with_paths(
                session,
                &remove_ids,
                new_items,
                CommittedEdit::TextToPaths,
            );
            return if created.is_empty() {
                OpResult::Rejected(OpReject::PollFailed)
            } else {
                OpResult::Done(created)
            };
        }

        let created = replace_texts_with_grouped_paths(
            session,
            &remove_ids,
            per_text_items,
            CommittedEdit::TextToPaths,
        );
        if created.is_empty() {
            OpResult::Rejected(OpReject::PollFailed)
        } else {
            OpResult::Done(created)
        }
    }
}

fn replace_texts_with_grouped_paths(
    session: &mut Session,
    remove_ids: &[ObjectId],
    per_text_items: Vec<(
        String,
        Option<ObjectId>,
        Vec<(String, VectorPath, Transform2D, Option<ObjectId>)>,
    )>,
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
    let mut top_level_created = Vec::with_capacity(per_text_items.len());
    for (text_name, parent, items) in per_text_items {
        let valid_parent = parent.filter(|p| session.document.object(*p).is_some());
        let mut rep_ids = Vec::with_capacity(items.len());
        for (name, path, transform, _) in items {
            if let Ok(id) = session
                .document
                .add_path(name, path, transform, valid_parent)
                && let Some(state) = session.document.snapshot(id)
            {
                deltas.push(ObjectDelta::Add { id, state });
                rep_ids.push(id);
            }
        }
        if rep_ids.is_empty() {
            continue;
        }
        if rep_ids.len() == 1 {
            top_level_created.push(rep_ids[0]);
            continue;
        }
        let Some(bounds) = crate::data::union_tight_aabb(&session.document, &rep_ids) else {
            top_level_created.extend(rep_ids);
            continue;
        };
        let width = (bounds.max.x - bounds.min.x).max(crate::data::Group::MIN_EXTENT);
        let height = (bounds.max.y - bounds.min.y).max(crate::data::Group::MIN_EXTENT);
        let group_transform = Transform2D {
            translation: Vec2::new(bounds.min.x, bounds.min.y),
            ..Transform2D::IDENTITY
        };
        let group_name = if text_name.trim().is_empty() {
            "Text Outline".to_string()
        } else {
            text_name
        };
        let Ok(group_id) = session.document.add_group(
            group_name,
            crate::data::Group::new(width, height),
            group_transform,
            valid_parent,
        ) else {
            top_level_created.extend(rep_ids);
            continue;
        };
        if let Some(group_state) = session.document.snapshot(group_id) {
            deltas.push(ObjectDelta::Add {
                id: group_id,
                state: group_state,
            });
        }
        for &child_id in &rep_ids {
            let before = session.document.object(child_id).and_then(|o| o.parent());
            if before == Some(group_id) {
                continue;
            }
            if session.document.set_parent(child_id, Some(group_id)).is_ok() {
                deltas.push(ObjectDelta::Parent {
                    id: child_id,
                    before,
                    after: Some(group_id),
                });
            }
        }
        top_level_created.push(group_id);
    }

    for delta in &deltas {
        if let Some(payload) = delta.retained_payload() {
            session.document.retain_payload(payload);
        }
    }
    let flows = crate::ops::delete::FlowDetach::capture(&session.document, &remove_set);
    for &id in remove_ids {
        session.remove_object(id);
    }
    flows.finish(&session.document, &mut deltas);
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

    if !top_level_created.is_empty() {
        session.select_set(top_level_created.iter().copied());
    }
    session.commit_held(edit, deltas);
    top_level_created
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
    let flows = crate::ops::delete::FlowDetach::capture(&session.document, &remove_set);
    for &id in remove_ids {
        session.remove_object(id);
    }
    flows.finish(&session.document, &mut deltas);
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
        assert_eq!(
            session.document().hit_test(Vec2::new(10.0, 10.0)),
            Some(compound_id)
        );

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
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::SvgToPaths)
        );
        assert!(session.undo());
        assert!(session.document().object(svg_id).is_some());
    }

    #[test]
    fn convert_text_to_paths_replaces_texts_in_one_undo_step() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let OpResult::Done(text_a) = session.exec(AddObject {
            name: "A".into(),
            object: NewObject::Text(crate::Text::new("A")),
            transform: Transform2D {
                translation: Vec2::new(10.0, 20.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add text a");
        };
        let OpResult::Done(text_b) = session.exec(AddObject {
            name: "B".into(),
            object: NewObject::Text(crate::Text::new("B")),
            transform: Transform2D {
                translation: Vec2::new(80.0, 20.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add text b");
        };

        let OpResult::Done(created) = session.exec(ConvertTextToPaths {
            group_per_text: false,
            replacements: vec![
                TextPathReplacement {
                    text_id: text_a,
                    items: vec![(
                        "Outline A".into(),
                        VectorPath::rectangle(20.0, 20.0, 0.0),
                        Transform2D {
                            translation: Vec2::new(10.0, 20.0),
                            ..Transform2D::IDENTITY
                        },
                    )],
                },
                TextPathReplacement {
                    text_id: text_b,
                    items: vec![
                        (
                            "Outline B1".into(),
                            VectorPath::rectangle(12.0, 12.0, 0.0),
                            Transform2D {
                                translation: Vec2::new(80.0, 20.0),
                                ..Transform2D::IDENTITY
                            },
                        ),
                        (
                            "Outline B2".into(),
                            VectorPath::rectangle(8.0, 8.0, 0.0),
                            Transform2D {
                                translation: Vec2::new(96.0, 24.0),
                                ..Transform2D::IDENTITY
                            },
                        ),
                    ],
                },
            ],
        }) else {
            panic!("convert text");
        };

        assert_eq!(created.len(), 3);
        assert!(session.document().object(text_a).is_none());
        assert!(session.document().object(text_b).is_none());
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::TextToPaths)
        );
        assert!(session.undo());
        assert!(session.document().object(text_a).is_some());
        assert!(session.document().object(text_b).is_some());
        for id in &created {
            assert!(session.document().object(*id).is_none());
        }
    }

    #[test]
    fn convert_text_to_paths_groups_multi_item_replacement_and_undoes_cleanly() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let OpResult::Done(text_id) = session.exec(crate::ops::AddObject {
            name: "Banner".into(),
            object: crate::ops::NewObject::Text(crate::data::Text::new("Hi")),
            transform: Transform2D {
                translation: Vec2::new(20.0, 30.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add text");
        };

        let OpResult::Done(created) = session.exec(ConvertTextToPaths {
            group_per_text: true,
            replacements: vec![TextPathReplacement {
                text_id,
                items: vec![
                    (
                        "Text Background".into(),
                        VectorPath::rectangle(120.0, 48.0, 8.0),
                        Transform2D {
                            translation: Vec2::new(20.0, 30.0),
                            ..Transform2D::IDENTITY
                        },
                    ),
                    (
                        "Text Outline".into(),
                        VectorPath::rectangle(40.0, 20.0, 0.0),
                        Transform2D {
                            translation: Vec2::new(60.0, 44.0),
                            ..Transform2D::IDENTITY
                        },
                    ),
                ],
            }],
        }) else {
            panic!("convert grouped text");
        };

        assert_eq!(created.len(), 1);
        let group_id = created[0];
        assert!(session.document().object(text_id).is_none());
        assert!(matches!(
            session.document().object_payload(group_id),
            Some(Payload::Group(_))
        ));
        let children = session.document().children(group_id);
        assert_eq!(children.len(), 2);
        assert_eq!(session.selection().active(), Some(group_id));
        assert_eq!(session.selection().len(), 1);

        assert!(session.undo());
        assert!(session.document().object(text_id).is_some());
        assert!(session.document().object(group_id).is_none());
        for child in &children {
            assert!(session.document().object(*child).is_none());
        }

        assert!(session.redo());
        assert!(session.document().object(text_id).is_none());
        assert!(session.document().object(group_id).is_some());
        assert_eq!(session.document().children(group_id).len(), 2);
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
        path.fill = Some(crate::Paint::Solid(fill));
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
            Some(Payload::Path(path)) => path.fill.as_ref().map(crate::Paint::representative_rgba),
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
    fn pathfinder_unite_accepts_single_compound_path() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let left = add_filled_rect(
            &mut session,
            "Left",
            60.0,
            60.0,
            Vec2::ZERO,
            crate::Rgba::BLACK,
            0.0,
        );
        let right = add_filled_rect(
            &mut session,
            "Right",
            60.0,
            60.0,
            Vec2::new(40.0, 0.0),
            crate::Rgba::BLACK,
            1.0,
        );
        let OpResult::Done(compound_id) = session.exec(MakeCompoundPath {
            ids: vec![left, right],
            fill_rule: duckx_geom::FillRule::NonZero,
        }) else {
            panic!("make compound");
        };
        assert!(session.document().object(left).is_none());
        assert!(session.document().object(right).is_none());
        let Payload::Path(compound) = session.document().object_payload(compound_id).unwrap()
        else {
            panic!("expected path");
        };
        assert!(compound.is_compound());

        let OpResult::Done(created) = session.exec(PathfinderApply {
            op: PathfinderOp::Unite,
            ids: vec![compound_id],
        }) else {
            panic!("unite compound");
        };
        assert_eq!(created.len(), 1);
        assert!(session.document().object(compound_id).is_none());
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::Pathfinder)
        );
        assert!(session.undo());
        assert!(session.document().object(compound_id).is_some());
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

    #[test]
    fn pathfinder_trim_paints_each_visible_face_from_the_top_path() {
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
            4.0,
        );
        let history_before = session.history().len();
        let OpResult::Done(created) = session.exec(PathfinderApply {
            op: PathfinderOp::Trim,
            ids: vec![back, front],
        }) else {
            panic!("trim");
        };
        assert_eq!(created.len(), 2);
        assert_eq!(session.history().len(), history_before + 1);
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::Pathfinder)
        );
        assert_eq!(
            session.document().hit_test(Vec2::new(10.0, 10.0)),
            Some(created[0])
        );
        assert_eq!(path_fill(&session, created[0]), Some(red));
        assert_eq!(
            session.document().hit_test(Vec2::new(50.0, 50.0)),
            Some(created[1])
        );
        assert_eq!(path_fill(&session, created[1]), Some(blue));
        assert_eq!(
            session.document().hit_test(Vec2::new(120.0, 120.0)),
            Some(created[1])
        );
        assert!(session.undo());
        assert!(session.document().object(back).is_some());
        assert!(session.document().object(front).is_some());
    }

    #[test]
    fn pathfinder_merge_unites_faces_that_share_a_fill() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let red = crate::Rgba::new(1.0, 0.0, 0.0, 1.0);
        let back = add_filled_rect(&mut session, "Back", 100.0, 100.0, Vec2::ZERO, red, 0.0);
        let front = add_filled_rect(
            &mut session,
            "Front",
            100.0,
            100.0,
            Vec2::new(50.0, 0.0),
            red,
            0.0,
        );
        let history_before = session.history().len();
        let OpResult::Done(created) = session.exec(PathfinderApply {
            op: PathfinderOp::Merge,
            ids: vec![back, front],
        }) else {
            panic!("merge");
        };
        assert_eq!(created.len(), 1);
        assert_eq!(session.history().len(), history_before + 1);
        assert_eq!(path_fill(&session, created[0]), Some(red));
        let Payload::Path(result) = session.document().object_payload(created[0]).unwrap() else {
            panic!("expected a path");
        };
        assert!((result.size().x - 150.0).abs() < 2.0);
        assert_eq!(
            session.document().hit_test(Vec2::new(10.0, 10.0)),
            Some(created[0])
        );
        assert_eq!(
            session.document().hit_test(Vec2::new(140.0, 10.0)),
            Some(created[0])
        );
        assert!(session.undo());
        assert_eq!(session.document().object_count(), 2);
    }

    #[test]
    fn pathfinder_crop_keeps_the_back_paint_inside_the_front() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let red = crate::Rgba::new(1.0, 0.0, 0.0, 1.0);
        let blue = crate::Rgba::new(0.0, 0.0, 1.0, 1.0);
        let back = add_filled_rect(&mut session, "Back", 100.0, 100.0, Vec2::ZERO, red, 2.0);
        let front = add_filled_rect(
            &mut session,
            "Front",
            100.0,
            100.0,
            Vec2::new(40.0, 0.0),
            blue,
            6.0,
        );
        let history_before = session.history().len();
        let OpResult::Done(created) = session.exec(PathfinderApply {
            op: PathfinderOp::Crop,
            ids: vec![front, back],
        }) else {
            panic!("crop");
        };
        assert_eq!(created.len(), 1);
        assert_eq!(session.history().len(), history_before + 1);
        assert_eq!(path_fill(&session, created[0]), Some(red));
        let Payload::Path(result) = session.document().object_payload(created[0]).unwrap() else {
            panic!("expected a path");
        };
        assert!((result.stroke_width - 2.0).abs() < 1e-4);
        assert!((result.size().x - 60.0).abs() < 2.0);
        assert_eq!(session.document().hit_test(Vec2::new(10.0, 50.0)), None);
        assert_eq!(
            session.document().hit_test(Vec2::new(50.0, 50.0)),
            Some(created[0])
        );
        assert_eq!(session.document().hit_test(Vec2::new(120.0, 50.0)), None);
        assert!(session.undo());
        assert_eq!(session.history().len(), history_before);
        assert!(session.document().object(back).is_some());
        assert!(session.document().object(front).is_some());
    }

    #[test]
    fn outline_stroke_turns_the_stroke_into_a_fill_in_one_step() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let red = crate::Rgba::new(1.0, 0.0, 0.0, 1.0);
        let blue = crate::Rgba::new(0.0, 0.0, 1.0, 1.0);
        let id = add_filled_rect(
            &mut session,
            "Box",
            100.0,
            40.0,
            Vec2::new(10.0, 20.0),
            blue,
            8.0,
        );
        let top_id = add_filled_rect(
            &mut session,
            "Top",
            20.0,
            20.0,
            Vec2::new(0.0, 0.0),
            blue,
            0.0,
        );
        let Payload::Path(mut path) = session.document().object_payload(id).unwrap().clone() else {
            panic!("expected a path");
        };
        path.stroke = crate::Paint::Solid(red);
        let OpResult::Done(()) = session.exec(SetPath {
            id,
            path,
            coalesce: false,
        }) else {
            panic!("set stroke");
        };
        let history_before = session.history().len();
        let OpResult::Done(()) = session.exec(OutlineStroke { ids: vec![id] }) else {
            panic!("outline");
        };
        assert_eq!(session.history().len(), history_before + 1);
        assert_eq!(session.history().last_edit(), Some(CommittedEdit::Path));
        assert!(session.document().object(id).is_some());

        // Original object keeps its blue fill with stroke cleared.
        let Payload::Path(fill_kept) = session.document().object_payload(id).unwrap() else {
            panic!("expected a path");
        };
        assert_eq!(fill_kept.fill, Some(crate::Paint::Solid(blue)));
        assert_eq!(fill_kept.stroke, crate::Paint::TRANSPARENT);
        assert!(fill_kept.stroke_width.abs() < 1e-4);

        // New outlined stroke object sits between Box and Top in z-order.
        let stroke_id = session.document().objects_by_name("Box Stroke")[0];
        let Payload::Path(stroke_out) = session.document().object_payload(stroke_id).unwrap() else {
            panic!("expected a path");
        };
        assert_eq!(stroke_out.fill, Some(crate::Paint::Solid(red)));
        assert_eq!(stroke_out.stroke, crate::Paint::TRANSPARENT);
        assert!(stroke_out.stroke_width.abs() < 1e-4);
        assert!(stroke_out.size().x > 100.0);
        let z_box = session.document().object(id).unwrap().z_index();
        let z_stroke = session.document().object(stroke_id).unwrap().z_index();
        let z_top = session.document().object(top_id).unwrap().z_index();
        assert!(z_box < z_stroke && z_stroke < z_top, "{z_box} < {z_stroke} < {z_top}");
        assert!(session.selection().contains(id));
        assert!(session.selection().contains(stroke_id));

        assert!(session.undo());
        assert!(session.document().objects_by_name("Box Stroke").is_empty());
        let Payload::Path(restored) = session.document().object_payload(id).unwrap() else {
            panic!("expected a path");
        };
        assert_eq!(restored.fill, Some(crate::Paint::Solid(blue)));
        assert!((restored.stroke_width - 8.0).abs() < 1e-4);

        assert!(session.redo());
        assert_eq!(session.document().objects_by_name("Box Stroke").len(), 1);

        // Stroke-only path converts in place without creating an extra object.
        let stroke_only_id = add_filled_rect(
            &mut session,
            "Ring",
            50.0,
            50.0,
            Vec2::new(100.0, 0.0),
            blue,
            6.0,
        );
        let Payload::Path(mut so) = session
            .document()
            .object_payload(stroke_only_id)
            .unwrap()
            .clone()
        else {
            panic!("expected a path");
        };
        so.fill = None;
        so.stroke = crate::Paint::Solid(red);
        assert!(session
            .exec(SetPath {
                id: stroke_only_id,
                path: so,
                coalesce: false,
            })
            .is_done());
        assert!(session
            .exec(OutlineStroke {
                ids: vec![stroke_only_id],
            })
            .is_done());
        assert!(session.document().objects_by_name("Ring Stroke").is_empty());
        let Payload::Path(so_out) = session.document().object_payload(stroke_only_id).unwrap() else {
            panic!("expected a path");
        };
        assert_eq!(so_out.fill, Some(crate::Paint::Solid(red)));
        assert!(so_out.size().x > 50.0);

        let bare = add_filled_rect(&mut session, "Bare", 40.0, 40.0, Vec2::ZERO, blue, 0.0);
        let history_before = session.history().len();
        assert!(matches!(
            session.exec(OutlineStroke { ids: vec![bare] }),
            OpResult::Rejected(OpReject::PollFailed)
        ));
        assert_eq!(session.history().len(), history_before);
    }

    #[test]
    fn outline_stroke_honors_inner_and_outer_alignment() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let red = crate::Rgba::new(1.0, 0.0, 0.0, 1.0);
        let blue = crate::Rgba::new(0.0, 0.0, 1.0, 1.0);

        // Inner stroke stays within 100x40 bounds while preserving blue fill.
        let inner_id = add_filled_rect(
            &mut session,
            "InnerBox",
            100.0,
            40.0,
            Vec2::new(10.0, 20.0),
            blue,
            8.0,
        );
        let Payload::Path(mut inner_path) =
            session.document().object_payload(inner_id).unwrap().clone()
        else {
            panic!("expected a path");
        };
        inner_path.stroke = crate::Paint::Solid(red);
        inner_path.stroke_align = crate::StrokeAlign::Inner;
        assert!(matches!(
            session.exec(SetPath {
                id: inner_id,
                path: inner_path,
                coalesce: false,
            }),
            OpResult::Done(())
        ));
        assert!(matches!(
            session.exec(OutlineStroke {
                ids: vec![inner_id],
            }),
            OpResult::Done(())
        ));
        let Payload::Path(inner_fill) = session.document().object_payload(inner_id).unwrap() else {
            panic!("expected a path");
        };
        assert_eq!(inner_fill.fill, Some(crate::Paint::Solid(blue)));
        let inner_stroke_id = session.document().objects_by_name("InnerBox Stroke")[0];
        let Payload::Path(inner_out) = session.document().object_payload(inner_stroke_id).unwrap()
        else {
            panic!("expected a path");
        };
        assert!((inner_out.size().x - 100.0).abs() < 0.25);
        assert!((inner_out.size().y - 40.0).abs() < 0.25);
        assert!(session.undo());
        let Payload::Path(restored_inner) = session.document().object_payload(inner_id).unwrap()
        else {
            panic!("expected a path");
        };
        assert_eq!(restored_inner.stroke_align, crate::StrokeAlign::Inner);

        // Outer stroke expands 100x40 by 8px on every side -> 116x56 while preserving blue fill.
        let outer_id = add_filled_rect(
            &mut session,
            "OuterBox",
            100.0,
            40.0,
            Vec2::new(200.0, 20.0),
            blue,
            8.0,
        );
        let Payload::Path(mut outer_path) =
            session.document().object_payload(outer_id).unwrap().clone()
        else {
            panic!("expected a path");
        };
        outer_path.stroke = crate::Paint::Solid(red);
        outer_path.stroke_align = crate::StrokeAlign::Outer;
        assert!(matches!(
            session.exec(SetPath {
                id: outer_id,
                path: outer_path,
                coalesce: false,
            }),
            OpResult::Done(())
        ));
        assert!(matches!(
            session.exec(OutlineStroke {
                ids: vec![outer_id],
            }),
            OpResult::Done(())
        ));
        let Payload::Path(outer_fill) = session.document().object_payload(outer_id).unwrap() else {
            panic!("expected a path");
        };
        assert_eq!(outer_fill.fill, Some(crate::Paint::Solid(blue)));
        let outer_stroke_id = session.document().objects_by_name("OuterBox Stroke")[0];
        let Payload::Path(outer_out) = session.document().object_payload(outer_stroke_id).unwrap()
        else {
            panic!("expected a path");
        };
        assert!((outer_out.size().x - 116.0).abs() < 0.25);
        assert!((outer_out.size().y - 56.0).abs() < 0.25);
    }

    #[test]
    fn merge_path_points_closes_open_path_and_undoes_cleanly() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let path = VectorPath::from_parts(
            vec![
                crate::data::PathPoint::corner(Vec2::new(0.0, 0.0)),
                crate::data::PathPoint::corner(Vec2::new(60.0, 0.0)),
                crate::data::PathPoint::corner(Vec2::new(4.0, 40.0)),
            ],
            false,
        );
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Open".into(),
            object: NewObject::Path(path),
            transform: Transform2D {
                translation: Vec2::new(20.0, 30.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add path");
        };
        let OpResult::Done(merged) = session.exec(MergePathPoints {
            id,
            points: vec![
                AnchorRef {
                    contour: 0,
                    anchor: 0,
                },
                AnchorRef {
                    contour: 0,
                    anchor: 2,
                },
            ],
        }) else {
            panic!("merge points");
        };
        assert_eq!(
            merged,
            vec![AnchorRef {
                contour: 0,
                anchor: 0
            }]
        );
        let Payload::Path(after) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert!(after.primary_closed());
        assert_eq!(after.primary_points().len(), 2);
        assert!(session.undo());
        let Payload::Path(restored) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert!(!restored.primary_closed());
        assert_eq!(restored.primary_points().len(), 3);
    }

    #[test]
    fn align_and_distribute_path_points_work_in_world_space_and_undo() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let path = VectorPath::from_parts(
            vec![
                crate::data::PathPoint::corner(Vec2::new(0.0, 0.0)),
                crate::data::PathPoint::corner(Vec2::new(20.0, 40.0)),
                crate::data::PathPoint::corner(Vec2::new(80.0, 10.0)),
                crate::data::PathPoint::corner(Vec2::new(80.0, 80.0)),
            ],
            false,
        );
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Poly".into(),
            object: NewObject::Path(path),
            transform: Transform2D {
                translation: Vec2::new(10.0, 10.0),
                rotation: std::f32::consts::FRAC_PI_4,
                scale: Vec2::new(1.5, 0.75),
            },
            parent: None,
        }) else {
            panic!("add path");
        };
        let pts = vec![
            AnchorRef {
                contour: 0,
                anchor: 0,
            },
            AnchorRef {
                contour: 0,
                anchor: 1,
            },
            AnchorRef {
                contour: 0,
                anchor: 2,
            },
        ];
        assert!(matches!(
            session.exec(AlignPathPoints {
                id,
                points: pts.clone(),
                kind: AlignKind::Top,
                key_point: None,
            }),
            OpResult::Done(())
        ));
        let obj = session.document().object(id).unwrap();
        let Payload::Path(aligned) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        let ys: Vec<f32> = [0, 1, 2]
            .into_iter()
            .map(|i| {
                let p = aligned.primary_points()[i].anchor;
                obj.transform().map_point(p, aligned.size()).y
            })
            .collect();
        assert!((ys[0] - ys[1]).abs() < 1e-3);
        assert!((ys[1] - ys[2]).abs() < 1e-3);

        assert!(matches!(
            session.exec(DistributePathPoints {
                id,
                points: pts,
                kind: DistributeKind::Horizontal,
            }),
            OpResult::Done(())
        ));
        let obj = session.document().object(id).unwrap();
        let Payload::Path(dist) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        let mut xs: Vec<f32> = [0, 1, 2]
            .into_iter()
            .map(|i| {
                let p = dist.primary_points()[i].anchor;
                obj.transform().map_point(p, dist.size()).x
            })
            .collect();
        xs.sort_by(f32::total_cmp);
        assert!(((xs[1] - xs[0]) - (xs[2] - xs[1])).abs() < 1e-3);
        assert!(session.undo());
        assert!(session.undo());
        let Payload::Path(orig) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert!((orig.primary_points()[1].anchor.y - 40.0).abs() < 1e-3);
    }

    #[test]
    fn align_path_points_to_key_point_keeps_key_stationary_and_undoes() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let path = VectorPath::from_parts(
            vec![
                crate::data::PathPoint::corner(Vec2::new(0.0, 0.0)),
                crate::data::PathPoint::corner(Vec2::new(35.0, 25.0)),
                crate::data::PathPoint::corner(Vec2::new(90.0, 70.0)),
            ],
            false,
        );
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Tri".into(),
            object: NewObject::Path(path),
            transform: Transform2D {
                translation: Vec2::new(15.0, 20.0),
                rotation: 0.35,
                scale: Vec2::new(1.2, 0.9),
            },
            parent: None,
        }) else {
            panic!("add path");
        };
        let key = AnchorRef {
            contour: 0,
            anchor: 1,
        };
        let tf_before = session.document().object(id).unwrap().transform();
        let Payload::Path(path_before) = session.document().object_payload(id).unwrap() else {
            panic!("path");
        };
        let key_world_before =
            tf_before.map_point(path_before.primary_points()[1].anchor, path_before.size());
        let orig_p0 =
            tf_before.map_point(path_before.primary_points()[0].anchor, path_before.size());

        let pts = vec![
            AnchorRef {
                contour: 0,
                anchor: 0,
            },
            key,
            AnchorRef {
                contour: 0,
                anchor: 2,
            },
        ];
        assert!(matches!(
            session.exec(AlignPathPoints {
                id,
                points: pts.clone(),
                kind: AlignKind::Left,
                key_point: Some(key),
            }),
            OpResult::Done(())
        ));
        let obj_after = session.document().object(id).unwrap();
        let Payload::Path(path_after) = session.document().object_payload(id).unwrap() else {
            panic!("path");
        };
        let xs: Vec<f32> = [0, 1, 2]
            .into_iter()
            .map(|i| {
                obj_after
                    .transform()
                    .map_point(path_after.primary_points()[i].anchor, path_after.size())
                    .x
            })
            .collect();
        let key_world_after = obj_after
            .transform()
            .map_point(path_after.primary_points()[1].anchor, path_after.size());
        assert!((key_world_after.x - key_world_before.x).abs() < 1e-3);
        assert!((key_world_after.y - key_world_before.y).abs() < 1e-3);
        assert!((xs[0] - key_world_before.x).abs() < 1e-3);
        assert!((xs[2] - key_world_before.x).abs() < 1e-3);

        assert!(session.undo());
        let obj_undo = session.document().object(id).unwrap();
        let Payload::Path(path_undo) = session.document().object_payload(id).unwrap() else {
            panic!("path");
        };
        let p0 = obj_undo
            .transform()
            .map_point(path_undo.primary_points()[0].anchor, path_undo.size());
        assert!((p0.x - orig_p0.x).abs() < 1e-3);
    }

    #[test]
    fn outline_compound_and_pathfinder_preserve_gradient_paints() {
        let linear = crate::Paint::Linear(crate::LinearGradient::from_angle(
            90.0,
            vec![
                crate::GradientStop::new(0.0, crate::Rgba::new(1.0, 0.0, 0.0, 1.0)),
                crate::GradientStop::new(1.0, crate::Rgba::new(0.0, 0.0, 1.0, 1.0)),
            ],
        ));
        let radial = crate::Paint::Radial(crate::RadialGradient::centered(vec![
            crate::GradientStop::new(0.0, crate::Rgba::new(1.0, 1.0, 0.0, 1.0)),
            crate::GradientStop::new(1.0, crate::Rgba::new(0.0, 0.0, 0.0, 1.0)),
        ]));

        // OutlineStroke copies gradient stroke to next.fill
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let mut p = VectorPath::rectangle(80.0, 40.0, 0.0);
        p.fill = Some(linear.clone());
        p.stroke = radial.clone();
        p.stroke_width = 6.0;
        let OpResult::Done(id) = session.exec(crate::ops::AddObject {
            name: "GradStroke".into(),
            object: crate::ops::NewObject::Path(p),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add path");
        };
        assert!(matches!(
            session.exec(OutlineStroke { ids: vec![id] }),
            OpResult::Done(())
        ));
        let Payload::Path(fill_kept) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert_eq!(fill_kept.fill, Some(linear.clone()));
        assert_eq!(fill_kept.stroke, crate::Paint::TRANSPARENT);
        let stroke_id = session.document().objects_by_name("GradStroke Stroke")[0];
        let Payload::Path(outlined) = session.document().object_payload(stroke_id).unwrap() else {
            panic!("expected path");
        };
        assert_eq!(outlined.fill, Some(radial.clone()));
        assert_eq!(outlined.stroke, crate::Paint::TRANSPARENT);

        // MakeCompoundPath preserves front-most gradient fill & stroke
        let mut back = VectorPath::rectangle(60.0, 60.0, 0.0);
        back.fill = Some(radial);
        let mut front = VectorPath::rectangle(60.0, 60.0, 0.0);
        front.fill = Some(linear.clone());
        front.stroke = crate::Paint::BLACK;
        front.stroke_width = 2.0;
        let OpResult::Done(id_back) = session.exec(crate::ops::AddObject {
            name: "Back".into(),
            object: crate::ops::NewObject::Path(back),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add back");
        };
        let OpResult::Done(id_front) = session.exec(crate::ops::AddObject {
            name: "Front".into(),
            object: crate::ops::NewObject::Path(front),
            transform: Transform2D {
                translation: Vec2::new(20.0, 20.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add front");
        };
        let OpResult::Done(compound_id) = session.exec(MakeCompoundPath {
            ids: vec![id_back, id_front],
            fill_rule: FillRule::EvenOdd,
        }) else {
            panic!("compound");
        };
        let Payload::Path(compound) = session.document().object_payload(compound_id).unwrap() else {
            panic!("expected compound path");
        };
        assert_eq!(compound.fill, Some(linear.clone()));

        // ReleaseCompoundPath keeps gradient fill on released parts
        let OpResult::Done(released_ids) = session.exec(ReleaseCompoundPath { id: compound_id }) else {
            panic!("release compound");
        };
        assert_eq!(released_ids.len(), 2);
        for rid in released_ids {
            let Payload::Path(part) = session.document().object_payload(rid).unwrap() else {
                panic!("expected part");
            };
            assert_eq!(part.fill, Some(linear.clone()));
        }
    }
}
