//! Path point transform, deletion, extraction, and subpath paste operators.

use std::collections::{BTreeMap, BTreeSet};

use duckx_geom::hit::fill_contains;
use duckx_geom::{
    AnchorRef, BezPath, FillRule, ParamCurve, PathAnchor, PathData, Point, Rect, SubPath,
    Vec2 as GeomVec2,
};

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Document, Payload, VectorPath};
use crate::math::{Aabb, Transform2D, Vec2};
use crate::ops::path::{execute_set_path, unique_valid_anchors};
use crate::ops::{DeleteObjectIds, OneShot, OpReject, OpResult};
use crate::session::Session;
use crate::snap_source::ObjectSnapGeometry;

const MIN_HANDLE_LEN: f32 = 1e-4;
const MIN_SCALE_ABS: f32 = 1e-4;

/// Computes the world-space axis-aligned bounding box of all valid unique selected anchors.
pub fn path_points_world_aabb(
    path: &VectorPath,
    transform: Transform2D,
    points: &[AnchorRef],
) -> Option<Aabb> {
    let refs = unique_valid_anchors(path, points);
    if refs.is_empty() {
        return None;
    }
    let pivot = path.size();
    Aabb::from_points(refs.into_iter().map(|r| {
        let local = path.geometry.subpaths[r.contour].points[r.anchor].anchor;
        transform.map_point(Vec2::new(local.x as f32, local.y as f32), pivot)
    }))
}

/// Applies a world-space scale, rotation, and translation around `pivot_world` to the selected
/// anchors and their active Bézier handles.
///
/// Preserves `path.size()` (does not call `shift_to_origin`) so live preview callers keep a
/// stable pivot while dragging.
pub fn transform_path_points(
    path: &VectorPath,
    transform: Transform2D,
    points: &[AnchorRef],
    pivot_world: Vec2,
    scale: Vec2,
    rotation: f32,
    translation: Vec2,
) -> VectorPath {
    let refs = unique_valid_anchors(path, points);
    let mut next = path.clone();
    if refs.is_empty() {
        return next;
    }
    let pivot = path.size();
    let apply_world = |world: Vec2| -> Vec2 {
        let rel = Vec2::new(
            (world.x - pivot_world.x) * scale.x,
            (world.y - pivot_world.y) * scale.y,
        );
        let rot = rel.rotate(rotation);
        Vec2::new(
            pivot_world.x + rot.x + translation.x,
            pivot_world.y + rot.y + translation.y,
        )
    };
    let map_handle = |anchor_local: Vec2, new_anchor_local: Vec2, off: GeomVec2| -> Option<GeomVec2> {
        let tip_world = transform.map_point(
            Vec2::new(anchor_local.x + off.x as f32, anchor_local.y + off.y as f32),
            pivot,
        );
        let new_tip_world = apply_world(tip_world);
        let new_tip_local = transform.unmap_point(new_tip_world, pivot);
        let dx = new_tip_local.x - new_anchor_local.x;
        let dy = new_tip_local.y - new_anchor_local.y;
        if dx.hypot(dy) >= MIN_HANDLE_LEN {
            Some(GeomVec2::new(f64::from(dx), f64::from(dy)))
        } else {
            None
        }
    };
    for r in refs {
        let pt = &mut next.geometry.subpaths[r.contour].points[r.anchor];
        let anchor_local = Vec2::new(pt.anchor.x as f32, pt.anchor.y as f32);
        let anchor_world = transform.map_point(anchor_local, pivot);
        let new_anchor_world = apply_world(anchor_world);
        let new_anchor_local = transform.unmap_point(new_anchor_world, pivot);
        pt.handle_in = pt
            .handle_in
            .and_then(|off| map_handle(anchor_local, new_anchor_local, off));
        pt.handle_out = pt
            .handle_out
            .and_then(|off| map_handle(anchor_local, new_anchor_local, off));
        pt.anchor = Point::new(f64::from(new_anchor_local.x), f64::from(new_anchor_local.y));
    }
    next
}

/// Pure result of deleting anchors from a [`VectorPath`].
#[derive(Clone, Debug, PartialEq)]
pub enum DeletePointsOutcome {
    Updated(VectorPath),
    EmptyPath,
}

/// Deletes the specified anchors from `path`.
///
/// - Contours left with fewer than 2 anchors are removed.
/// - Closed contours left with exactly 2 anchors open into a 2-point segment, preserving the
///   surviving edge orientation when the closing edge (`last -> first`) survives.
/// - Returns `None` if no valid anchors were selected.
/// - Returns `Some(DeletePointsOutcome::EmptyPath)` if no valid contours remain.
pub fn delete_path_points_from(
    path: &VectorPath,
    points: &[AnchorRef],
) -> Option<DeletePointsOutcome> {
    let refs = unique_valid_anchors(path, points);
    if refs.is_empty() {
        return None;
    }
    let mut by_contour: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for r in refs {
        by_contour.entry(r.contour).or_default().push(r.anchor);
    }

    let mut next = path.clone();
    let mut drop_contours = Vec::new();
    for (contour, mut indexes) in by_contour {
        indexes.sort_unstable();
        indexes.dedup();
        let Some(sp) = next.geometry.subpaths.get_mut(contour) else {
            continue;
        };
        let orig_len = sp.points.len();
        let remaining = orig_len.saturating_sub(indexes.len());
        if remaining < 2 {
            drop_contours.push(contour);
            continue;
        }
        let was_closed = sp.closed;
        let removed: BTreeSet<usize> = indexes.iter().copied().collect();
        let surviving: Vec<usize> = (0..orig_len).filter(|i| !removed.contains(i)).collect();
        for index in indexes.into_iter().rev() {
            if index < sp.points.len() {
                sp.points.remove(index);
            }
        }
        if was_closed && remaining == 2 {
            sp.closed = false;
            // If the closing edge (orig_len - 1 -> 0) survived, swap so handles stay connected.
            if surviving.len() == 2 && surviving[0] == 0 && surviving[1] == orig_len - 1 {
                sp.points.swap(0, 1);
            }
        }
    }
    for contour in drop_contours.into_iter().rev() {
        if contour < next.geometry.subpaths.len() {
            next.geometry.subpaths.remove(contour);
        }
    }
    if next.geometry.subpaths.is_empty() || !next.is_valid() {
        Some(DeletePointsOutcome::EmptyPath)
    } else {
        Some(DeletePointsOutcome::Updated(next))
    }
}

/// Extracts selected anchors as world-space [`SubPath`]s suitable for copy/cut/paste.
///
/// - Full contour selected -> preserves `closed` and all handles.
/// - Contiguous run of `>= 2` anchors (wrap-aware on closed contours) -> open subpath with
///   dangling outer handles (`first.handle_in`, `last.handle_out`) cleared.
/// - Non-adjacent anchors on a contour -> single open corner subpath in contour order.
/// - Cross-contour single-point fallback (`>= 2` total selected) -> single open corner subpath.
/// - Fewer than 2 valid anchors total -> empty `Vec`.
pub fn extract_path_subpaths_world(
    path: &VectorPath,
    transform: Transform2D,
    points: &[AnchorRef],
) -> Vec<SubPath> {
    let refs = unique_valid_anchors(path, points);
    if refs.len() < 2 {
        return Vec::new();
    }
    let affine = transform.to_affine(path.size());
    let mut by_contour: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for r in &refs {
        by_contour.entry(r.contour).or_default().push(r.anchor);
    }

    let mut out = Vec::new();
    for (contour, mut sel) in by_contour {
        if sel.len() < 2 {
            continue;
        }
        sel.sort_unstable();
        sel.dedup();
        let Some(sp) = path.geometry.subpath(contour) else {
            continue;
        };
        let len = sp.points.len();
        if sel.len() == len {
            out.push(sp.transformed(affine));
            continue;
        }
        // Partition sorted indices into maximal contiguous runs.
        let mut runs: Vec<Vec<usize>> = Vec::new();
        for &idx in &sel {
            if let Some(last_run) = runs.last_mut()
                && last_run.last().is_some_and(|&prev| prev + 1 == idx)
            {
                last_run.push(idx);
            } else {
                runs.push(vec![idx]);
            }
        }
        // Merge wrap-around run for closed contours when both len-1 and 0 are selected.
        if sp.closed && runs.len() >= 2 {
            let wraps = runs.first().is_some_and(|r| r.first() == Some(&0))
                && runs.last().is_some_and(|r| r.last() == Some(&(len - 1)));
            if wraps {
                let first_run = runs.remove(0);
                if let Some(last_run) = runs.last_mut() {
                    last_run.extend(first_run);
                }
            }
        }
        let mut emitted = false;
        for run in runs {
            if run.len() < 2 {
                continue;
            }
            let mut pts: Vec<PathAnchor> = run.into_iter().map(|i| sp.points[i]).collect();
            if let Some(first) = pts.first_mut() {
                first.handle_in = None;
            }
            if let Some(last) = pts.last_mut() {
                last.handle_out = None;
            }
            out.push(SubPath::new(pts, false).transformed(affine));
            emitted = true;
        }
        if !emitted {
            let pts: Vec<PathAnchor> = sel
                .into_iter()
                .map(|i| PathAnchor::corner(sp.points[i].anchor))
                .collect();
            out.push(SubPath::new(pts, false).transformed(affine));
        }
    }

    // Cross-contour fallback: if every contour had only 1 selected point, join them as corners.
    if out.is_empty() && refs.len() >= 2 {
        let mut sorted = refs;
        sorted.sort_by_key(|r| (r.contour, r.anchor));
        let pts: Vec<PathAnchor> = sorted
            .into_iter()
            .map(|r| {
                let anchor = path.geometry.subpaths[r.contour].points[r.anchor].anchor;
                PathAnchor::corner(anchor)
            })
            .collect();
        out.push(SubPath::new(pts, false).transformed(affine));
    }
    out
}

/// Converts a world-space [`SubPath`] into local coordinates of a path with `(transform, pivot)`.
pub fn world_subpath_to_local(sp: &SubPath, transform: Transform2D, pivot: Vec2) -> SubPath {
    let map_pt = |p: Point| -> Vec2 {
        transform.unmap_point(Vec2::new(p.x as f32, p.y as f32), pivot)
    };
    let points = sp
        .points
        .iter()
        .map(|a| {
            let new_anchor_local = map_pt(a.anchor);
            let map_off = |off: GeomVec2| -> Option<GeomVec2> {
                let tip_local = map_pt(Point::new(a.anchor.x + off.x, a.anchor.y + off.y));
                let dx = tip_local.x - new_anchor_local.x;
                let dy = tip_local.y - new_anchor_local.y;
                if dx.hypot(dy) >= MIN_HANDLE_LEN {
                    Some(GeomVec2::new(f64::from(dx), f64::from(dy)))
                } else {
                    None
                }
            };
            PathAnchor {
                anchor: Point::new(f64::from(new_anchor_local.x), f64::from(new_anchor_local.y)),
                handle_in: a.handle_in.and_then(map_off),
                handle_out: a.handle_out.and_then(map_off),
                kind: a.kind,
            }
        })
        .collect();
    SubPath::new(points, sp.closed)
}

/// Scales, rotates, and translates selected anchors of a `Payload::Path` around a world pivot.
#[derive(Clone, Debug, PartialEq)]
pub struct TransformPathPoints {
    pub id: ObjectId,
    pub points: Vec<AnchorRef>,
    pub pivot_world: Option<Vec2>,
    pub scale: Vec2,
    pub rotation: f32,
    pub translation: Vec2,
}

impl OneShot for TransformPathPoints {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        let Some(Payload::Path(path)) = document.object_payload(self.id) else {
            return false;
        };
        if unique_valid_anchors(&path, &self.points).is_empty() {
            return false;
        }
        self.scale.x.is_finite()
            && self.scale.y.is_finite()
            && self.scale.x.abs() >= MIN_SCALE_ABS
            && self.scale.y.abs() >= MIN_SCALE_ABS
            && self.rotation.is_finite()
            && self.translation.x.is_finite()
            && self.translation.y.is_finite()
            && self
                .pivot_world
                .is_none_or(|p| p.x.is_finite() && p.y.is_finite())
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(transform) = session.document.object(self.id).map(|o| o.transform()) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Some(Payload::Path(path)) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let pivot_world = match self.pivot_world {
            Some(p) => p,
            None => {
                let Some(aabb) = path_points_world_aabb(&path, transform, &self.points) else {
                    return OpResult::Rejected(OpReject::PollFailed);
                };
                Vec2::new(
                    (aabb.min.x + aabb.max.x) * 0.5,
                    (aabb.min.y + aabb.max.y) * 0.5,
                )
            }
        };
        let next = transform_path_points(
            &path,
            transform,
            &self.points,
            pivot_world,
            self.scale,
            self.rotation,
            self.translation,
        );
        execute_set_path(session, self.id, next, None, false)
    }
}

/// Result returned by [`DeletePathPoints`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeletePathPointsResult {
    /// The path object was updated with the remaining points/contours.
    Updated,
    /// No valid contours remained, so the entire path object was deleted in one undo step.
    DeletedObject,
}

/// Deletes selected anchors from a `Payload::Path` object in a single undo step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeletePathPoints {
    pub id: ObjectId,
    pub points: Vec<AnchorRef>,
}

impl OneShot for DeletePathPoints {
    type Output = DeletePathPointsResult;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        let Some(Payload::Path(path)) = document.object_payload(self.id) else {
            return false;
        };
        delete_path_points_from(&path, &self.points).is_some()
    }

    fn execute(self, session: &mut Session) -> OpResult<DeletePathPointsResult> {
        let Some(Payload::Path(path)) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Some(outcome) = delete_path_points_from(&path, &self.points) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        match outcome {
            DeletePointsOutcome::Updated(next) => {
                match execute_set_path(session, self.id, next, None, false) {
                    OpResult::Done(()) => OpResult::Done(DeletePathPointsResult::Updated),
                    OpResult::Rejected(r) => OpResult::Rejected(r),
                }
            }
            DeletePointsOutcome::EmptyPath => {
                let delete = DeleteObjectIds { ids: vec![self.id] };
                match delete.execute(session) {
                    OpResult::Done(_) => OpResult::Done(DeletePathPointsResult::DeletedObject),
                    OpResult::Rejected(r) => OpResult::Rejected(r),
                }
            }
        }
    }
}

/// Appends one or more world-space [`SubPath`]s to a `Payload::Path` object in one undo step.
///
/// Returns the newly created [`AnchorRef`]s for every appended point.
#[derive(Clone, Debug, PartialEq)]
pub struct PastePathSubpaths {
    pub id: ObjectId,
    pub subpaths_world: Vec<SubPath>,
}

impl OneShot for PastePathSubpaths {
    type Output = Vec<AnchorRef>;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        matches!(document.object_payload(self.id), Some(Payload::Path(_)))
            && !self.subpaths_world.is_empty()
            && self.subpaths_world.iter().all(SubPath::is_valid)
    }

    fn execute(self, session: &mut Session) -> OpResult<Vec<AnchorRef>> {
        let Some(transform) = session.document.object(self.id).map(|o| o.transform()) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Some(Payload::Path(mut path)) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let pivot = path.size();
        let mut created = Vec::new();
        for sp_world in &self.subpaths_world {
            let local = world_subpath_to_local(sp_world, transform, pivot);
            let contour = path.geometry.subpaths.len();
            let count = local.points.len();
            path.geometry.subpaths.push(local);
            for anchor in 0..count {
                created.push(AnchorRef { contour, anchor });
            }
        }
        match execute_set_path(session, self.id, path, None, false) {
            OpResult::Done(()) => OpResult::Done(created),
            OpResult::Rejected(r) => OpResult::Rejected(r),
        }
    }
}

/// Extracts world-space snap geometries for the stationary parts of a [`VectorPath`] while
/// editing `exclude_points`.
///
/// Fully unselected contours emit their tight bounds, anchors, and segment midpoints (e.g.,
/// snapping `e` to `T` and `x` in a compound path). Partially selected contours emit only their
/// unselected anchors and midpoints between unselected anchors.
pub fn extract_sibling_path_snap_geometries(
    id: ObjectId,
    path: &VectorPath,
    transform: Transform2D,
    exclude_points: &[AnchorRef],
) -> Vec<ObjectSnapGeometry> {
    let excluded: BTreeSet<(usize, usize)> = unique_valid_anchors(path, exclude_points)
        .into_iter()
        .map(|r| (r.contour, r.anchor))
        .collect();
    let affine = transform.to_affine(path.size());
    let resolved = path.resolved_geometry(transform.scale);
    let mut out = Vec::new();
    for (contour_idx, raw_sp) in path.geometry.subpaths.iter().enumerate() {
        let len = raw_sp.points.len();
        if len == 0 {
            continue;
        }
        let excluded_count = (0..len)
            .filter(|&anchor_idx| excluded.contains(&(contour_idx, anchor_idx)))
            .count();
        if excluded_count == len {
            continue;
        }
        if excluded_count == 0 {
            let sp_src = resolved.subpaths.get(contour_idx).unwrap_or(raw_sp);
            let world_sp = sp_src.transformed(affine);
            let Some(tight) =
                PathData::single(world_sp.clone(), path.geometry.fill_rule).tight_bounds()
            else {
                continue;
            };
            let tight_aabb = Aabb {
                min: Vec2::new(tight.x0 as f32, tight.y0 as f32),
                max: Vec2::new(tight.x1 as f32, tight.y1 as f32),
            };
            let anchors = world_sp.points.iter().map(|pt| pt.anchor).collect();
            let edge_centers = (0..world_sp.segment_count())
                .map(|i| world_sp.segment(i).eval(0.5))
                .collect();
            out.push(ObjectSnapGeometry {
                id,
                tight_aabb,
                anchors,
                edge_centers,
                segments: Vec::new(),
            });
        } else {
            let world_sp = raw_sp.transformed(affine);
            let anchors: Vec<Point> = world_sp
                .points
                .iter()
                .enumerate()
                .filter_map(|(i, pt)| (!excluded.contains(&(contour_idx, i))).then_some(pt.anchor))
                .collect();
            let mut edge_centers = Vec::new();
            for i in 0..world_sp.segment_count() {
                let j = (i + 1) % len;
                if !excluded.contains(&(contour_idx, i)) && !excluded.contains(&(contour_idx, j)) {
                    edge_centers.push(world_sp.segment(i).eval(0.5));
                }
            }
            if let Some(tight_aabb) =
                Aabb::from_points(anchors.iter().map(|p| Vec2::new(p.x as f32, p.y as f32)))
            {
                out.push(ObjectSnapGeometry {
                    id,
                    tight_aabb,
                    anchors,
                    edge_centers,
                    segments: Vec::new(),
                });
            }
        }
    }
    out
}

fn path_has_visible_fill(path: &VectorPath) -> bool {
    path.fill.is_none_or(|c| c.a > 0.001)
}

/// Returns `true` when `world` lies inside the filled region formed by `contours` of `path`
/// under `path.geometry.fill_rule`.
pub fn path_contours_fill_contains(
    path: &VectorPath,
    transform: Transform2D,
    contours: &[usize],
    world: Vec2,
) -> bool {
    if !path_has_visible_fill(path) || contours.is_empty() {
        return false;
    }
    let unique: BTreeSet<usize> = contours
        .iter()
        .copied()
        .filter(|&c| c < path.geometry.subpaths.len())
        .collect();
    if unique.is_empty() {
        return false;
    }
    let subset = PathData {
        subpaths: unique
            .into_iter()
            .map(|c| path.geometry.subpaths[c].clone())
            .collect(),
        fill_rule: path.geometry.fill_rule,
    };
    let local = transform.unmap_point(world, path.size());
    let local_pt = Point::new(f64::from(local.x), f64::from(local.y));
    fill_contains(&subset.to_bezpath(), subset.fill_rule, local_pt)
}

/// Hit-tests `world` against the visible fill of `path` and returns the contour indices forming
/// the clicked glyph/shape (including immediate enclosed hole contours such as the counter in
/// `e`).
///
/// Returns `None` when the path has no visible fill, or when `world` lies outside the fill or
/// inside an unfilled hole.
pub fn hit_path_fill_contours(
    path: &VectorPath,
    transform: Transform2D,
    world: Vec2,
) -> Option<Vec<usize>> {
    if !path_has_visible_fill(path) || path.geometry.subpaths.is_empty() {
        return None;
    }
    let local = transform.unmap_point(world, path.size());
    let local_pt = Point::new(f64::from(local.x), f64::from(local.y));
    if !fill_contains(
        &path.geometry.to_bezpath(),
        path.geometry.fill_rule,
        local_pt,
    ) {
        return None;
    }

    struct ContourInfo {
        idx: usize,
        bez: BezPath,
        bounds: Rect,
        area: f64,
        sample: Point,
    }

    let infos: Vec<ContourInfo> = path
        .geometry
        .subpaths
        .iter()
        .enumerate()
        .filter_map(|(idx, sp)| {
            if sp.points.len() < 3 {
                return None;
            }
            let single = PathData::single(sp.clone(), FillRule::NonZero);
            let bounds = single.tight_bounds()?;
            let bez = single.to_bezpath();
            let area = sp.signed_area().abs();
            let sample = sp.points[0].anchor;
            Some(ContourInfo {
                idx,
                bez,
                bounds,
                area,
                sample,
            })
        })
        .collect();

    let encloses = |outer: &ContourInfo, inner: &ContourInfo| -> bool {
        outer.idx != inner.idx
            && inner.area < outer.area - 1e-4
            && inner.bounds.x0 >= outer.bounds.x0 - 1e-3
            && inner.bounds.x1 <= outer.bounds.x1 + 1e-3
            && inner.bounds.y0 >= outer.bounds.y0 - 1e-3
            && inner.bounds.y1 <= outer.bounds.y1 + 1e-3
            && fill_contains(&outer.bez, FillRule::NonZero, inner.sample)
    };

    let hits: Vec<&ContourInfo> = infos
        .iter()
        .filter(|info| fill_contains(&info.bez, FillRule::NonZero, local_pt))
        .collect();
    if hits.is_empty() {
        return None;
    }

    let minimal_hits: Vec<&ContourInfo> = hits
        .iter()
        .copied()
        .filter(|a| !hits.iter().any(|b| encloses(a, b)))
        .collect();

    let mut result: BTreeSet<usize> = minimal_hits.iter().map(|info| info.idx).collect();
    for outer in &minimal_hits {
        for hole in &infos {
            if !encloses(outer, hole) {
                continue;
            }
            if fill_contains(&hole.bez, FillRule::NonZero, local_pt) {
                continue;
            }
            let is_direct = !infos
                .iter()
                .any(|mid| encloses(outer, mid) && encloses(mid, hole));
            if is_direct {
                result.insert(hole.idx);
            }
        }
    }
    Some(result.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PathPoint;
    use crate::ops::{AddObject, NewObject};

    fn add_path_obj(session: &mut Session, path: VectorPath, transform: Transform2D) -> ObjectId {
        match session.exec(AddObject {
            name: "Path".into(),
            object: NewObject::Path(path),
            transform,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(r) => panic!("add path failed: {r:?}"),
        }
    }

    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-2, "{a} != {b}");
    }

    fn near_vec(a: Vec2, b: Vec2) {
        near(a.x, b.x);
        near(a.y, b.y);
    }

    #[test]
    fn scale_points_scales_anchors_and_handles_on_rotated_scaled_path_with_undo() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let path = VectorPath::try_new(
            vec![
                PathPoint {
                    anchor: Vec2::new(0.0, 0.0),
                    handle_in: None,
                    handle_out: Some(Vec2::new(10.0, 0.0)),
                },
                PathPoint {
                    anchor: Vec2::new(100.0, 0.0),
                    handle_in: Some(Vec2::new(-10.0, 0.0)),
                    handle_out: None,
                },
                PathPoint::corner(Vec2::new(100.0, 100.0)),
                PathPoint::corner(Vec2::new(0.0, 100.0)),
            ],
            true,
        )
        .unwrap();
        let xform = Transform2D {
            translation: Vec2::new(50.0, 40.0),
            rotation: std::f32::consts::FRAC_PI_4,
            scale: Vec2::new(1.5, 1.0),
        };
        let id = add_path_obj(&mut session, path.clone(), xform);
        let pivot = path.size();
        let refs = vec![
            AnchorRef {
                contour: 0,
                anchor: 0,
            },
            AnchorRef {
                contour: 0,
                anchor: 1,
            },
        ];
        let aabb = path_points_world_aabb(&path, xform, &refs).unwrap();
        let center = Vec2::new(
            (aabb.min.x + aabb.max.x) * 0.5,
            (aabb.min.y + aabb.max.y) * 0.5,
        );
        let unselected_before = xform.map_point(Vec2::new(100.0, 100.0), pivot);
        let p0_before = xform.map_point(Vec2::new(0.0, 0.0), pivot);
        let p0_tip_before = xform.map_point(Vec2::new(10.0, 0.0), pivot);

        let before_hist = session.history().len();
        assert!(
            session
                .exec(TransformPathPoints {
                    id,
                    points: refs,
                    pivot_world: Some(center),
                    scale: Vec2::new(2.0, 2.0),
                    rotation: 0.0,
                    translation: Vec2::ZERO,
                })
                .is_done()
        );
        assert_eq!(session.history().len(), before_hist + 1);

        let Payload::Path(after_path) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        let after_xform = session.document().object(id).unwrap().transform();
        let after_pivot = after_path.size();
        let pts = after_path.contour_points(0);

        let p0_expected = Vec2::new(
            center.x + (p0_before.x - center.x) * 2.0,
            center.y + (p0_before.y - center.y) * 2.0,
        );
        let p0_actual = after_xform.map_point(pts[0].anchor, after_pivot);
        near_vec(p0_actual, p0_expected);

        let tip_off = pts[0].handle_out.expect("handle_out preserved");
        let p0_tip_actual = after_xform.map_point(
            Vec2::new(pts[0].anchor.x + tip_off.x, pts[0].anchor.y + tip_off.y),
            after_pivot,
        );
        let p0_tip_expected = Vec2::new(
            center.x + (p0_tip_before.x - center.x) * 2.0,
            center.y + (p0_tip_before.y - center.y) * 2.0,
        );
        near_vec(p0_tip_actual, p0_tip_expected);

        // Unselected anchor stayed at exact world coordinate.
        let unselected_after = after_xform.map_point(pts[2].anchor, after_pivot);
        near_vec(unselected_after, unselected_before);

        assert!(session.undo());
        assert_eq!(session.document().object(id).unwrap().transform(), xform);
        let Payload::Path(restored) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert_eq!(restored, path);
    }

    #[test]
    fn rotate_points_leaves_unselected_points_stationary() {
        let path = VectorPath::rectangle(100.0, 100.0, 0.0);
        let xform = Transform2D::IDENTITY;
        let refs = vec![
            AnchorRef {
                contour: 0,
                anchor: 0,
            },
            AnchorRef {
                contour: 0,
                anchor: 1,
            },
        ];
        let pivot_world = Vec2::new(50.0, 0.0);
        let next = transform_path_points(
            &path,
            xform,
            &refs,
            pivot_world,
            Vec2::new(1.0, 1.0),
            std::f32::consts::FRAC_PI_2,
            Vec2::ZERO,
        );
        let pts = next.contour_points(0);
        near_vec(pts[0].anchor, Vec2::new(50.0, -50.0));
        near_vec(pts[1].anchor, Vec2::new(50.0, 50.0));
        near_vec(pts[2].anchor, Vec2::new(100.0, 100.0));
        near_vec(pts[3].anchor, Vec2::new(0.0, 100.0));
    }

    #[test]
    fn delete_triangle_point_opens_segment_and_preserves_closing_edge() {
        let path = VectorPath::try_new(
            vec![
                PathPoint {
                    anchor: Vec2::new(0.0, 0.0),
                    handle_in: Some(Vec2::new(5.0, 10.0)),
                    handle_out: None,
                },
                PathPoint::corner(Vec2::new(50.0, 0.0)),
                PathPoint {
                    anchor: Vec2::new(25.0, 40.0),
                    handle_in: None,
                    handle_out: Some(Vec2::new(-5.0, -10.0)),
                },
            ],
            true,
        )
        .unwrap();
        let DeletePointsOutcome::Updated(next) = delete_path_points_from(
            &path,
            &[AnchorRef {
                contour: 0,
                anchor: 1,
            }],
        )
        .unwrap() else {
            panic!("expected Updated");
        };
        assert!(!next.contour_closed(0));
        let pts = next.contour_points(0);
        assert_eq!(pts.len(), 2);
        // Surviving indices were (0, 2) -> swapped so edge 2 -> 0 stays connected.
        assert_eq!(pts[0].anchor, Vec2::new(25.0, 40.0));
        assert_eq!(pts[0].handle_out, Some(Vec2::new(-5.0, -10.0)));
        assert_eq!(pts[1].anchor, Vec2::new(0.0, 0.0));
        assert_eq!(pts[1].handle_in, Some(Vec2::new(5.0, 10.0)));
    }

    #[test]
    fn delete_rectangle_two_points_adjacent_and_opposite() {
        let rect = VectorPath::rectangle(100.0, 100.0, 0.0);
        // Remove adjacent [1, 2] -> surviving [0, 3] swapped to [3, 0] (open).
        let DeletePointsOutcome::Updated(adj) = delete_path_points_from(
            &rect,
            &[
                AnchorRef {
                    contour: 0,
                    anchor: 1,
                },
                AnchorRef {
                    contour: 0,
                    anchor: 2,
                },
            ],
        )
        .unwrap() else {
            panic!("expected Updated");
        };
        assert!(!adj.contour_closed(0));
        assert_eq!(adj.contour_points(0).len(), 2);
        assert_eq!(adj.contour_points(0)[0].anchor, Vec2::new(0.0, 100.0));
        assert_eq!(adj.contour_points(0)[1].anchor, Vec2::new(0.0, 0.0));

        // Remove opposite [0, 2] -> surviving [1, 3] (open).
        let DeletePointsOutcome::Updated(opp) = delete_path_points_from(
            &rect,
            &[
                AnchorRef {
                    contour: 0,
                    anchor: 0,
                },
                AnchorRef {
                    contour: 0,
                    anchor: 2,
                },
            ],
        )
        .unwrap() else {
            panic!("expected Updated");
        };
        assert!(!opp.contour_closed(0));
        assert_eq!(opp.contour_points(0).len(), 2);
        assert_eq!(opp.contour_points(0)[0].anchor, Vec2::new(100.0, 0.0));
        assert_eq!(opp.contour_points(0)[1].anchor, Vec2::new(0.0, 100.0));
    }

    #[test]
    fn delete_all_points_of_one_contour_keeps_other_and_full_delete_removes_object() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let outer = VectorPath::rectangle(100.0, 100.0, 0.0);
        let inner = VectorPath::rectangle(40.0, 40.0, 0.0);
        let compound = VectorPath::from_geometry(
            duckx_geom::PathData::make_compound(
                vec![outer.geometry, inner.geometry],
                duckx_geom::FillRule::EvenOdd,
            )
            .unwrap(),
        );
        let id = add_path_obj(&mut session, compound, Transform2D::IDENTITY);

        let inner_refs: Vec<AnchorRef> = (0..4)
            .map(|anchor| AnchorRef { contour: 1, anchor })
            .collect();
        assert_eq!(
            session.exec(DeletePathPoints {
                id,
                points: inner_refs,
            }),
            OpResult::Done(DeletePathPointsResult::Updated)
        );
        let Payload::Path(after) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert_eq!(after.contour_count(), 1);

        // Now delete all remaining points -> deletes object in one undo step.
        let outer_refs: Vec<AnchorRef> = (0..4)
            .map(|anchor| AnchorRef { contour: 0, anchor })
            .collect();
        assert_eq!(
            session.exec(DeletePathPoints {
                id,
                points: outer_refs,
            }),
            OpResult::Done(DeletePathPointsResult::DeletedObject)
        );
        assert!(session.document().object(id).is_none());

        assert!(session.undo());
        let Payload::Path(restored1) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert_eq!(restored1.contour_count(), 1);

        assert!(session.undo());
        let Payload::Path(restored2) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert_eq!(restored2.contour_count(), 2);
    }

    #[test]
    fn extract_subpaths_handles_full_wrap_run_non_adjacent_cross_contour_and_single() {
        let rect = VectorPath::try_new(
            vec![
                PathPoint {
                    anchor: Vec2::new(0.0, 0.0),
                    handle_in: Some(Vec2::new(0.0, 10.0)),
                    handle_out: Some(Vec2::new(10.0, 0.0)),
                },
                PathPoint::corner(Vec2::new(100.0, 0.0)),
                PathPoint::corner(Vec2::new(100.0, 100.0)),
                PathPoint {
                    anchor: Vec2::new(0.0, 100.0),
                    handle_in: Some(Vec2::new(10.0, 0.0)),
                    handle_out: Some(Vec2::new(0.0, -10.0)),
                },
            ],
            true,
        )
        .unwrap();

        // Fewer than 2 points -> empty.
        assert!(
            extract_path_subpaths_world(
                &rect,
                Transform2D::IDENTITY,
                &[AnchorRef {
                    contour: 0,
                    anchor: 0,
                }],
            )
            .is_empty()
        );

        // Full contour -> closed with handles.
        let full = extract_path_subpaths_world(
            &rect,
            Transform2D::IDENTITY,
            &(0..4)
                .map(|anchor| AnchorRef { contour: 0, anchor })
                .collect::<Vec<_>>(),
        );
        assert_eq!(full.len(), 1);
        assert!(full[0].closed);
        assert_eq!(full[0].points.len(), 4);

        // Wrap-around run {0, 3} -> single open subpath [3, 0] with outer handles cleared.
        let wrap = extract_path_subpaths_world(
            &rect,
            Transform2D::IDENTITY,
            &[
                AnchorRef {
                    contour: 0,
                    anchor: 0,
                },
                AnchorRef {
                    contour: 0,
                    anchor: 3,
                },
            ],
        );
        assert_eq!(wrap.len(), 1);
        assert!(!wrap[0].closed);
        assert_eq!(wrap[0].points[0].anchor, Point::new(0.0, 100.0));
        assert_eq!(wrap[0].points[0].handle_in, None);
        assert!(wrap[0].points[0].handle_out.is_some());
        assert_eq!(wrap[0].points[1].anchor, Point::new(0.0, 0.0));
        assert!(wrap[0].points[1].handle_in.is_some());
        assert_eq!(wrap[0].points[1].handle_out, None);

        // Non-adjacent {0, 2} -> open corner subpath.
        let non_adj = extract_path_subpaths_world(
            &rect,
            Transform2D::IDENTITY,
            &[
                AnchorRef {
                    contour: 0,
                    anchor: 0,
                },
                AnchorRef {
                    contour: 0,
                    anchor: 2,
                },
            ],
        );
        assert_eq!(non_adj.len(), 1);
        assert!(!non_adj[0].closed);
        assert_eq!(non_adj[0].points[0].handle_in, None);
        assert_eq!(non_adj[0].points[0].handle_out, None);

        // Cross-contour fallback.
        let compound = VectorPath::from_geometry(
            duckx_geom::PathData::make_compound(
                vec![
                    VectorPath::rectangle(10.0, 10.0, 0.0).geometry,
                    VectorPath::rectangle(20.0, 20.0, 0.0).geometry,
                ],
                duckx_geom::FillRule::EvenOdd,
            )
            .unwrap(),
        );
        let cross = extract_path_subpaths_world(
            &compound,
            Transform2D::IDENTITY,
            &[
                AnchorRef {
                    contour: 0,
                    anchor: 0,
                },
                AnchorRef {
                    contour: 1,
                    anchor: 2,
                },
            ],
        );
        assert_eq!(cross.len(), 1);
        assert!(!cross[0].closed);
        assert_eq!(cross[0].points.len(), 2);
    }

    #[test]
    fn paste_world_subpaths_into_rotated_scaled_path_preserves_world_positions() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let path = VectorPath::rectangle(100.0, 100.0, 0.0);
        let xform = Transform2D {
            translation: Vec2::new(30.0, 20.0),
            rotation: 0.5,
            scale: Vec2::new(2.0, 1.25),
        };
        let id = add_path_obj(&mut session, path, xform);
        let sp_world = SubPath::new(
            vec![
                PathAnchor::with_handles(
                    Point::new(200.0, 100.0),
                    None,
                    Some(GeomVec2::new(20.0, 0.0)),
                ),
                PathAnchor::with_handles(
                    Point::new(260.0, 140.0),
                    Some(GeomVec2::new(-10.0, -20.0)),
                    None,
                ),
            ],
            false,
        );
        let OpResult::Done(refs) = session.exec(PastePathSubpaths {
            id,
            subpaths_world: vec![sp_world],
        }) else {
            panic!("paste failed");
        };
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0].contour, 1);

        let Payload::Path(after) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        let after_xform = session.document().object(id).unwrap().transform();
        let pivot = after.size();
        let pasted = after.contour_points(1);
        near_vec(after_xform.map_point(pasted[0].anchor, pivot), Vec2::new(200.0, 100.0));
        let tip0 = Vec2::new(
            pasted[0].anchor.x + pasted[0].handle_out.unwrap().x,
            pasted[0].anchor.y + pasted[0].handle_out.unwrap().y,
        );
        near_vec(after_xform.map_point(tip0, pivot), Vec2::new(220.0, 100.0));
        near_vec(after_xform.map_point(pasted[1].anchor, pivot), Vec2::new(260.0, 140.0));

        assert!(session.undo());
        let Payload::Path(undone) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert_eq!(undone.contour_count(), 1);
    }

    #[test]
    fn extract_sibling_path_snap_geometries_splits_unselected_and_partial_contours() {
        let make_rect = |x0: f64, y0: f64, x1: f64, y1: f64| {
            SubPath::new(
                vec![
                    PathAnchor::corner(Point::new(x0, y0)),
                    PathAnchor::corner(Point::new(x1, y0)),
                    PathAnchor::corner(Point::new(x1, y1)),
                    PathAnchor::corner(Point::new(x0, y1)),
                ],
                true,
            )
        };
        let path = VectorPath::from_geometry(PathData {
            subpaths: vec![
                make_rect(0.0, 0.0, 20.0, 40.0),
                make_rect(40.0, 0.0, 60.0, 40.0),
                make_rect(80.0, 0.0, 100.0, 40.0),
            ],
            fill_rule: FillRule::NonZero,
        });
        let id = ObjectId::from_parts(7, 1).unwrap();
        // Select all of contour 1 ("e") -> contours 0 ("T") and 2 ("x") stay as snap siblings.
        let moving_e: Vec<AnchorRef> = (0..4)
            .map(|anchor| AnchorRef { contour: 1, anchor })
            .collect();
        let geoms =
            extract_sibling_path_snap_geometries(id, &path, Transform2D::IDENTITY, &moving_e);
        assert_eq!(geoms.len(), 2);
        near_vec(geoms[0].tight_aabb.min, Vec2::new(0.0, 0.0));
        near_vec(geoms[0].tight_aabb.max, Vec2::new(20.0, 40.0));
        assert_eq!(geoms[0].anchors.len(), 4);
        assert_eq!(geoms[0].edge_centers.len(), 4);
        near_vec(geoms[1].tight_aabb.min, Vec2::new(80.0, 0.0));
        near_vec(geoms[1].tight_aabb.max, Vec2::new(100.0, 40.0));

        // Partially select 2 points on contour 0 -> contour 0 yields only its 2 unselected anchors.
        let partial = [
            AnchorRef {
                contour: 0,
                anchor: 0,
            },
            AnchorRef {
                contour: 0,
                anchor: 1,
            },
        ];
        let geoms =
            extract_sibling_path_snap_geometries(id, &path, Transform2D::IDENTITY, &partial);
        assert_eq!(geoms.len(), 3);
        assert_eq!(geoms[0].anchors.len(), 2);
        assert_eq!(geoms[0].edge_centers.len(), 1);
    }

    #[test]
    fn hit_path_fill_contours_handles_holes_overlaps_and_transparent_fill() {
        let make_rect = |x0: f64, y0: f64, x1: f64, y1: f64| {
            SubPath::new(
                vec![
                    PathAnchor::corner(Point::new(x0, y0)),
                    PathAnchor::corner(Point::new(x1, y0)),
                    PathAnchor::corner(Point::new(x1, y1)),
                    PathAnchor::corner(Point::new(x0, y1)),
                ],
                true,
            )
        };
        // Compound path with an outer square + enclosed hole (like letter "e").
        let ring = VectorPath::from_geometry(PathData {
            subpaths: vec![
                make_rect(0.0, 0.0, 100.0, 100.0),
                make_rect(30.0, 30.0, 70.0, 70.0),
                make_rect(140.0, 0.0, 200.0, 100.0),
            ],
            fill_rule: FillRule::EvenOdd,
        });
        // Clicking the ring hits outer + hole together.
        assert_eq!(
            hit_path_fill_contours(&ring, Transform2D::IDENTITY, Vec2::new(10.0, 50.0)),
            Some(vec![0, 1])
        );
        // Clicking inside the hole returns None.
        assert_eq!(
            hit_path_fill_contours(&ring, Transform2D::IDENTITY, Vec2::new(50.0, 50.0)),
            None
        );
        assert!(path_contours_fill_contains(
            &ring,
            Transform2D::IDENTITY,
            &[0, 1],
            Vec2::new(10.0, 50.0)
        ));
        assert!(!path_contours_fill_contains(
            &ring,
            Transform2D::IDENTITY,
            &[0, 1],
            Vec2::new(50.0, 50.0)
        ));
        // Clicking the separate contour selects only that contour.
        assert_eq!(
            hit_path_fill_contours(&ring, Transform2D::IDENTITY, Vec2::new(160.0, 50.0)),
            Some(vec![2])
        );

        // Two overlapping rectangles (like T's crossbar + stem).
        let overlap = VectorPath::from_geometry(PathData {
            subpaths: vec![
                make_rect(0.0, 0.0, 100.0, 20.0),
                make_rect(40.0, 0.0, 60.0, 100.0),
            ],
            fill_rule: FillRule::NonZero,
        });
        assert_eq!(
            hit_path_fill_contours(&overlap, Transform2D::IDENTITY, Vec2::new(50.0, 10.0)),
            Some(vec![0, 1])
        );
        assert_eq!(
            hit_path_fill_contours(&overlap, Transform2D::IDENTITY, Vec2::new(10.0, 10.0)),
            Some(vec![0])
        );

        // Transparent fill disables fill hit-testing.
        let mut transparent = ring;
        transparent.fill = Some(crate::Rgba::new(0.0, 0.0, 0.0, 0.0));
        assert_eq!(
            hit_path_fill_contours(&transparent, Transform2D::IDENTITY, Vec2::new(10.0, 50.0)),
            None
        );
        assert!(!path_contours_fill_contains(
            &transparent,
            Transform2D::IDENTITY,
            &[0, 1],
            Vec2::new(10.0, 50.0)
        ));
    }
}
