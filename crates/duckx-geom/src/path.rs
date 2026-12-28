//! Core editable path data structures: compound paths, subpaths, cubic anchors, and SVG path data.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use kurbo::{
    Affine, BezPath, CubicBez, Line, ParamCurve, ParamCurveArclen, ParamCurveArea, PathEl, Point,
    Vec2,
};
use serde::{Deserialize, Serialize};

/// Minimum handle offset length to be stored as non-None.
const HANDLE_EPS: f64 = 1e-4;

/// Fill rule determining interior regions for self-overlapping and compound paths.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FillRule {
    NonZero,
    #[default]
    EvenOdd,
}

/// Stroke endpoint cap style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StrokeCap {
    #[default]
    Butt,
    Round,
    Square,
}

/// Stroke corner join style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StrokeJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

/// How a path's stroke is aligned relative to closed contour boundaries.
///
/// Open contours always stroke centered regardless of alignment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StrokeAlign {
    #[default]
    Center,
    #[serde(alias = "inside")]
    Inner,
    #[serde(alias = "outside")]
    Outer,
}

/// How an anchor's incoming and outgoing handles relate during editing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnchorKind {
    #[default]
    Corner,
    Smooth,
}

/// Stable reference to a specific anchor inside a compound [`PathData`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AnchorRef {
    pub contour: usize,
    pub anchor: usize,
}

/// Cubic Bézier anchor with control handles stored as offsets from `anchor`.
///
/// `None` means the handle sits directly on the anchor.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "PathAnchorRepr", into = "PathAnchorRepr")]
pub struct PathAnchor {
    pub anchor: Point,
    pub handle_in: Option<Vec2>,
    pub handle_out: Option<Vec2>,
    pub kind: AnchorKind,
}

#[derive(Serialize, Deserialize)]
struct PathAnchorRepr {
    anchor: [f64; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    handle_in: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    handle_out: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "is_corner_kind")]
    kind: AnchorKind,
}

impl From<PathAnchorRepr> for PathAnchor {
    fn from(r: PathAnchorRepr) -> Self {
        Self {
            anchor: Point::new(r.anchor[0], r.anchor[1]),
            handle_in: r.handle_in.map(|v| Vec2::new(v[0], v[1])),
            handle_out: r.handle_out.map(|v| Vec2::new(v[0], v[1])),
            kind: r.kind,
        }
    }
}

impl From<PathAnchor> for PathAnchorRepr {
    fn from(a: PathAnchor) -> Self {
        Self {
            anchor: [a.anchor.x, a.anchor.y],
            handle_in: a.handle_in.map(|v| [v.x, v.y]),
            handle_out: a.handle_out.map(|v| [v.x, v.y]),
            kind: a.kind,
        }
    }
}

fn is_corner_kind(kind: &AnchorKind) -> bool {
    *kind == AnchorKind::Corner
}

impl PathAnchor {
    /// Creates a sharp corner anchor with no handles.
    pub const fn corner(anchor: Point) -> Self {
        Self {
            anchor,
            handle_in: None,
            handle_out: None,
            kind: AnchorKind::Corner,
        }
    }

    /// Creates an anchor with explicit handle offsets and infers `Smooth` if collinear.
    pub fn with_handles(anchor: Point, handle_in: Option<Vec2>, handle_out: Option<Vec2>) -> Self {
        let kind = match (handle_in, handle_out) {
            (Some(hi), Some(ho)) if are_opposite_collinear(hi, ho) => AnchorKind::Smooth,
            _ => AnchorKind::Corner,
        };
        Self {
            anchor,
            handle_in,
            handle_out,
            kind,
        }
    }

    pub const fn has_in(self) -> bool {
        self.handle_in.is_some()
    }

    pub const fn has_out(self) -> bool {
        self.handle_out.is_some()
    }

    /// Anchor plus each active handle tip in the same coordinate space.
    pub fn samples(self) -> impl Iterator<Item = Point> {
        let anchor = self.anchor;
        [self.handle_in, self.handle_out]
            .into_iter()
            .flatten()
            .map(move |offset| anchor + offset)
            .chain(std::iter::once(anchor))
    }

    /// Transforms anchor and handle vectors by `affine` (preserving linear part on offsets).
    pub fn transformed(self, affine: Affine) -> Self {
        let new_anchor = affine * self.anchor;
        let map_offset = |off: Vec2| {
            let tip = affine * (self.anchor + off);
            clean_offset(tip - new_anchor)
        };
        Self {
            anchor: new_anchor,
            handle_in: self.handle_in.and_then(map_offset),
            handle_out: self.handle_out.and_then(map_offset),
            kind: self.kind,
        }
    }

    /// Scales anchor and handle offsets independently along X and Y.
    pub fn scale_xy(self, sx: f64, sy: f64) -> Self {
        let scale_vec = |v: Vec2| Vec2::new(v.x * sx, v.y * sy);
        Self {
            anchor: Point::new(self.anchor.x * sx, self.anchor.y * sy),
            handle_in: self.handle_in.map(scale_vec),
            handle_out: self.handle_out.map(scale_vec),
            kind: self.kind,
        }
    }

    /// Reverses incoming and outgoing handles (used when reversing contour winding).
    pub const fn reversed(self) -> Self {
        Self {
            anchor: self.anchor,
            handle_in: self.handle_out,
            handle_out: self.handle_in,
            kind: self.kind,
        }
    }
}

/// One open or closed cubic Bézier contour inside a [`PathData`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SubPath {
    pub points: Vec<PathAnchor>,
    pub closed: bool,
}

impl SubPath {
    pub fn new(points: Vec<PathAnchor>, closed: bool) -> Self {
        Self { points, closed }
    }

    /// Valid contours have at least two anchor points.
    pub fn is_valid(&self) -> bool {
        self.points.len() >= 2
    }

    /// Number of Bézier/line segments in this contour.
    pub fn segment_count(&self) -> usize {
        let n = self.points.len();
        if n < 2 {
            0
        } else if self.closed {
            n
        } else {
            n - 1
        }
    }

    /// Segment `index` as a [`CubicBez`] (straight lines have control points on the anchors).
    pub fn segment(&self, index: usize) -> CubicBez {
        let n = self.points.len();
        let a = self.points[index % n];
        let b = self.points[(index + 1) % n];
        let c1 = a.handle_out.map_or(a.anchor, |o| a.anchor + o);
        let c2 = b.handle_in.map_or(b.anchor, |o| b.anchor + o);
        CubicBez::new(a.anchor, c1, c2, b.anchor)
    }

    /// True if segment `index` has no active control handles.
    pub fn segment_is_line(&self, index: usize) -> bool {
        let n = self.points.len();
        let a = self.points[index % n];
        let b = self.points[(index + 1) % n];
        !a.has_out() && !b.has_in()
    }

    /// Appends this contour's path elements into `out`.
    pub fn to_bezpath_into(&self, out: &mut BezPath) {
        let Some(first) = self.points.first() else {
            return;
        };
        out.move_to(first.anchor);
        for i in 0..self.segment_count() {
            let c = self.segment(i);
            if self.segment_is_line(i) {
                out.line_to(c.p3);
            } else {
                out.curve_to(c.p1, c.p2, c.p3);
            }
        }
        if self.closed {
            out.close_path();
        }
    }

    /// Signed area (closing open contours with a straight line).
    pub fn signed_area(&self) -> f64 {
        let mut area: f64 = (0..self.segment_count())
            .map(|i| self.segment(i).signed_area())
            .sum();
        if !self.closed
            && let (Some(first), Some(last)) = (self.points.first(), self.points.last())
        {
            area += Line::new(last.anchor, first.anchor).signed_area();
        }
        area
    }

    /// Reverses the vertex order and swaps incoming/outgoing handles.
    pub fn reverse(&mut self) {
        self.points.reverse();
        for pt in &mut self.points {
            *pt = pt.reversed();
        }
    }

    /// Returns a transformed copy of this contour.
    pub fn transformed(&self, affine: Affine) -> Self {
        Self {
            points: self
                .points
                .iter()
                .map(|pt| pt.transformed(affine))
                .collect(),
            closed: self.closed,
        }
    }

    /// Inserts one anchor that splits segment `index` at `t` while preserving the curve shape.
    pub fn split_segment(&mut self, index: usize, t: f64) -> bool {
        let count = self.points.len();
        let segments = self.segment_count();
        if index >= segments || !(0.0..=1.0).contains(&t) {
            return false;
        }
        let next = (index + 1) % count;
        let start = self.points[index].anchor;
        let end = self.points[next].anchor;
        if self.points[index].handle_out.is_none() && self.points[next].handle_in.is_none() {
            self.points
                .insert(index + 1, PathAnchor::corner(start.lerp(end, t)));
            return true;
        }
        let c1 = self.points[index].handle_out.map_or(start, |o| start + o);
        let c2 = self.points[next].handle_in.map_or(end, |o| end + o);
        let (left_out, point, right_in) = split_cubic(start, c1, c2, end, t);
        self.points[index].handle_out = clean_offset(left_out - start);
        self.points[next].handle_in = clean_offset(right_in - end);
        self.points.insert(index + 1, point);
        true
    }

    /// Drops handles on the chosen anchors so those points become corners.
    pub fn clear_handles(&mut self, indexes: &[usize]) -> bool {
        let mut changed = false;
        for &index in indexes {
            if let Some(point) = self.points.get_mut(index) {
                changed |= point.handle_in.is_some()
                    || point.handle_out.is_some()
                    || point.kind != AnchorKind::Corner;
                point.handle_in = None;
                point.handle_out = None;
                point.kind = AnchorKind::Corner;
            }
        }
        changed
    }

    /// Gives chosen anchors a handle toward each neighbor, one third of the way.
    pub fn curve_handles(&mut self, indexes: &[usize]) -> bool {
        let len = self.points.len();
        if len < 2 {
            return false;
        }
        let original = self.points.clone();
        let mut changed = false;
        for &index in indexes {
            if index >= len {
                continue;
            }
            let prev = if index > 0 {
                Some(index - 1)
            } else {
                self.closed.then_some(len - 1)
            };
            let next = if index + 1 < len {
                Some(index + 1)
            } else {
                self.closed.then_some(0)
            };
            let anchor = original[index].anchor;
            let point = &mut self.points[index];
            if point.handle_in.is_none()
                && let Some(prev) = prev
            {
                point.handle_in = third(original[prev].anchor, anchor);
                changed |= point.handle_in.is_some();
            }
            if point.handle_out.is_none()
                && let Some(next) = next
            {
                point.handle_out = third(original[next].anchor, anchor);
                changed |= point.handle_out.is_some();
            }
        }
        changed
    }

    /// Indices of sharp, straight-edge, non-collinear vertices eligible for corner rounding.
    pub fn sharp_corners(&self) -> Vec<usize> {
        let len = self.points.len();
        if len < 3 {
            return Vec::new();
        }
        let mut corners = Vec::new();
        for index in 0..len {
            let prev = if index > 0 {
                Some(index - 1)
            } else {
                self.closed.then_some(len - 1)
            };
            let next = if index + 1 < len {
                Some(index + 1)
            } else {
                self.closed.then_some(0)
            };
            let Some((prev, next)) = prev.zip(next) else {
                continue;
            };
            let curr = &self.points[index];
            if curr.handle_in.is_some() || curr.handle_out.is_some() {
                continue;
            }
            if self.points[prev].handle_out.is_some() || self.points[next].handle_in.is_some() {
                continue;
            }
            let Some(prev_dir) = unit(curr.anchor, self.points[prev].anchor) else {
                continue;
            };
            let Some(next_dir) = unit(curr.anchor, self.points[next].anchor) else {
                continue;
            };
            let dot = prev_dir.dot(next_dir).clamp(-1.0, 1.0);
            if (-0.999..=0.999).contains(&dot) {
                corners.push(index);
            }
        }
        corners
    }

    /// Replaces each chosen corner with the two ends of a circular fillet.
    ///
    /// Preserves curved segments adjacent to rounded corners and skips smooth 180° anchors
    /// without altering their handles. Returns the indexes of the points that stand in for
    /// the rounded corners.
    pub fn round_corners(&mut self, indexes: &[usize], radius: f64) -> Option<Vec<usize>> {
        if !radius.is_finite() || radius <= 0.0001 || self.points.len() < 3 {
            return None;
        }
        let original = self.points.clone();
        let len = original.len();
        let chosen: BTreeSet<usize> = indexes.iter().copied().filter(|&i| i < len).collect();
        if chosen.is_empty() {
            return None;
        }

        let mut planned: Vec<Option<PlannedFillet>> = vec![None; len];
        let mut any_fillet = false;
        for &index in &chosen {
            let prev_idx = if index > 0 {
                Some(index - 1)
            } else {
                self.closed.then_some(len - 1)
            };
            let next_idx = if index + 1 < len {
                Some(index + 1)
            } else {
                self.closed.then_some(0)
            };
            let Some((prev_idx, next_idx)) = prev_idx.zip(next_idx) else {
                continue;
            };
            let seg_in = self.segment(prev_idx);
            let seg_out = self.segment(index);
            let in_straight = self.segment_is_line(prev_idx);
            let out_straight = self.segment_is_line(index);
            if let Some(fillet) = plan_fillet(
                seg_in,
                in_straight,
                chosen.contains(&prev_idx),
                original[index].anchor,
                seg_out,
                out_straight,
                chosen.contains(&next_idx),
                radius,
            ) {
                planned[index] = Some(fillet);
                any_fillet = true;
            }
        }
        if !any_fillet {
            return None;
        }

        let mut next_points: Vec<PathAnchor> = Vec::with_capacity(len + chosen.len());
        let mut selected = Vec::new();
        let mut in_idx = vec![0usize; len];
        let mut out_idx = vec![0usize; len];
        for index in 0..len {
            if let Some(fillet) = planned[index] {
                let before_pos = next_points.len();
                next_points.push(PathAnchor {
                    anchor: fillet.before_anchor,
                    handle_in: None,
                    handle_out: fillet.before_handle_out,
                    kind: AnchorKind::Corner,
                });
                let after_pos = next_points.len();
                next_points.push(PathAnchor {
                    anchor: fillet.after_anchor,
                    handle_in: fillet.after_handle_in,
                    handle_out: None,
                    kind: AnchorKind::Corner,
                });
                in_idx[index] = before_pos;
                out_idx[index] = after_pos;
                selected.push(before_pos);
                selected.push(after_pos);
            } else {
                let pos = next_points.len();
                next_points.push(original[index]);
                in_idx[index] = pos;
                out_idx[index] = pos;
                if chosen.contains(&index) {
                    selected.push(pos);
                }
            }
        }
        if next_points.len() < 2 {
            return None;
        }

        for seg_idx in 0..self.segment_count() {
            let next = (seg_idx + 1) % len;
            let t0 = planned[seg_idx].map_or(0.0, |f| f.s_out);
            let t1 = planned[next].map_or(1.0, |f| f.s_in);
            if t0 > 0.0 || t1 < 1.0 {
                if self.segment_is_line(seg_idx) {
                    next_points[out_idx[seg_idx]].handle_out = None;
                    next_points[in_idx[next]].handle_in = None;
                } else if t1 > t0 + 1e-6 {
                    let trimmed = self.segment(seg_idx).subsegment(t0..t1);
                    next_points[out_idx[seg_idx]].handle_out =
                        clean_offset(trimmed.p1 - trimmed.p0);
                    next_points[in_idx[next]].handle_in = clean_offset(trimmed.p2 - trimmed.p3);
                } else {
                    next_points[out_idx[seg_idx]].handle_out = None;
                    next_points[in_idx[next]].handle_in = None;
                }
            }
        }

        self.points = next_points;
        Some(selected)
    }

    /// Resolves `corner_radius` in scaled coordinates so corners remain circular under non-uniform scale.
    pub fn with_rounded_corners(&self, corner_radius: f64, scale: Vec2) -> Self {
        if !corner_radius.is_finite() || corner_radius <= 0.0001 || self.points.len() < 3 {
            return self.clone();
        }
        let corners = self.sharp_corners();
        if corners.is_empty() {
            return self.clone();
        }
        let sx = if scale.x.is_finite() && scale.x.abs() > 1e-4 {
            scale.x.abs()
        } else {
            1.0
        };
        let sy = if scale.y.is_finite() && scale.y.abs() > 1e-4 {
            scale.y.abs()
        } else {
            1.0
        };
        let mut scratch = Self {
            points: self.points.iter().map(|pt| pt.scale_xy(sx, sy)).collect(),
            closed: self.closed,
        };
        if scratch.round_corners(&corners, corner_radius).is_some() {
            let inv_x = 1.0 / sx;
            let inv_y = 1.0 / sy;
            for pt in &mut scratch.points {
                *pt = pt.scale_xy(inv_x, inv_y);
            }
            scratch
        } else {
            self.clone()
        }
    }
}

/// Complete compound vector geometry: one or more contours plus a [`FillRule`].
///
/// Pure data with no document IDs or paint style, designed to be shared via `Arc<PathData>`
/// across render caches, hit-testing, Boolean ops, snapping, and future non-destructive vector nodes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PathData {
    pub subpaths: Vec<SubPath>,
    #[serde(default)]
    pub fill_rule: FillRule,
}

impl PathData {
    pub fn new(subpaths: Vec<SubPath>, fill_rule: FillRule) -> Self {
        Self {
            subpaths,
            fill_rule,
        }
    }

    pub fn single(subpath: SubPath, fill_rule: FillRule) -> Self {
        Self {
            subpaths: vec![subpath],
            fill_rule,
        }
    }

    /// Valid geometry has at least one contour and every contour has at least two anchors.
    pub fn is_valid(&self) -> bool {
        !self.subpaths.is_empty() && self.subpaths.iter().all(SubPath::is_valid)
    }

    /// True when the path contains multiple contours (such as outer shape + holes).
    pub fn is_compound(&self) -> bool {
        self.subpaths.len() > 1
    }

    pub fn subpath(&self, index: usize) -> Option<&SubPath> {
        self.subpaths.get(index)
    }

    pub fn subpath_mut(&mut self, index: usize) -> Option<&mut SubPath> {
        self.subpaths.get_mut(index)
    }

    /// Converts all valid contours into a single `kurbo::BezPath`.
    pub fn to_bezpath(&self) -> BezPath {
        let mut out = BezPath::new();
        for sp in &self.subpaths {
            if sp.is_valid() {
                sp.to_bezpath_into(&mut out);
            }
        }
        out
    }

    /// Converts a `kurbo::BezPath` into [`PathData`], elevating quadratic Béziers to cubics
    /// and dropping degenerate contours with fewer than two anchors.
    pub fn from_bezpath(path: &BezPath, fill_rule: FillRule) -> Self {
        let mut subpaths: Vec<SubPath> = Vec::new();
        let mut current: Option<SubPath> = None;

        let flush = |current: &mut Option<SubPath>, subpaths: &mut Vec<SubPath>| {
            if let Some(mut sp) = current.take() {
                if sp.closed && sp.points.len() > 2 {
                    let first_anchor = sp.points[0].anchor;
                    let last = sp.points[sp.points.len() - 1];
                    if last.anchor.distance(first_anchor) < 1e-4 && last.handle_out.is_none() {
                        if sp.points[0].handle_in.is_none() {
                            sp.points[0].handle_in = last.handle_in;
                        }
                        sp.points.pop();
                    }
                }
                if sp.is_valid() {
                    subpaths.push(sp);
                }
            }
        };

        for el in path.elements() {
            match *el {
                PathEl::MoveTo(p) => {
                    flush(&mut current, &mut subpaths);
                    current = Some(SubPath::new(vec![PathAnchor::corner(p)], false));
                }
                PathEl::LineTo(p) => {
                    if let Some(sp) = current.as_mut() {
                        sp.points.push(PathAnchor::corner(p));
                    } else {
                        current = Some(SubPath::new(vec![PathAnchor::corner(p)], false));
                    }
                }
                PathEl::QuadTo(q, p) => {
                    if let Some(sp) = current.as_mut()
                        && let Some(prev) = sp.points.last_mut()
                    {
                        let p0 = prev.anchor;
                        let c1 = p0 + (q - p0) * (2.0 / 3.0);
                        let c2 = p + (q - p) * (2.0 / 3.0);
                        prev.handle_out = clean_offset(c1 - p0);
                        let mut next = PathAnchor::corner(p);
                        next.handle_in = clean_offset(c2 - p);
                        sp.points.push(next);
                    }
                }
                PathEl::CurveTo(c1, c2, p) => {
                    if let Some(sp) = current.as_mut()
                        && let Some(prev) = sp.points.last_mut()
                    {
                        let p0 = prev.anchor;
                        prev.handle_out = clean_offset(c1 - p0);
                        let mut next = PathAnchor::corner(p);
                        next.handle_in = clean_offset(c2 - p);
                        sp.points.push(next);
                    }
                }
                PathEl::ClosePath => {
                    if let Some(sp) = current.as_mut() {
                        sp.closed = true;
                    }
                    flush(&mut current, &mut subpaths);
                }
            }
        }
        flush(&mut current, &mut subpaths);
        Self {
            subpaths,
            fill_rule,
        }
    }

    /// Returns a transformed copy of all contours.
    pub fn transformed(&self, affine: Affine) -> Self {
        Self {
            subpaths: self
                .subpaths
                .iter()
                .map(|sp| sp.transformed(affine))
                .collect(),
            fill_rule: self.fill_rule,
        }
    }

    /// Returns a copy with `corner_radius` applied per contour in `scale`-space.
    pub fn with_rounded_corners(&self, corner_radius: f64, scale: Vec2) -> Self {
        if !corner_radius.is_finite() || corner_radius <= 0.0001 {
            return self.clone();
        }
        Self {
            subpaths: self
                .subpaths
                .iter()
                .map(|sp| sp.with_rounded_corners(corner_radius, scale))
                .collect(),
            fill_rule: self.fill_rule,
        }
    }

    /// Combines multiple [`PathData`] values into a single compound [`PathData`].
    pub fn make_compound(
        paths: impl IntoIterator<Item = PathData>,
        fill_rule: FillRule,
    ) -> Option<Self> {
        let mut subpaths = Vec::new();
        for p in paths {
            for sp in p.subpaths {
                if sp.is_valid() {
                    subpaths.push(sp);
                }
            }
        }
        if subpaths.is_empty() {
            None
        } else {
            Some(Self {
                subpaths,
                fill_rule,
            })
        }
    }

    /// Splits a compound path into individual single-contour [`PathData`] objects.
    pub fn release_compound(&self) -> Vec<Self> {
        self.subpaths
            .iter()
            .filter(|sp| sp.is_valid())
            .cloned()
            .map(|sp| Self::single(sp, self.fill_rule))
            .collect()
    }

    /// Returns `true` when [`Self::merge_anchors`] would succeed on `anchors`.
    pub fn can_merge_anchors(&self, anchors: &[AnchorRef]) -> bool {
        self.clone().merge_anchors(anchors).is_some()
    }

    /// Merges adjacent anchors, closes an open contour from its endpoints, or welds two open contours.
    ///
    /// Returns the resulting merged [`AnchorRef`] positions on success, or `None` if nothing could merge.
    pub fn merge_anchors(&mut self, anchors: &[AnchorRef]) -> Option<Vec<AnchorRef>> {
        let mut unique: Vec<AnchorRef> = Vec::new();
        let mut seen: BTreeSet<(usize, usize)> = BTreeSet::new();
        for &a in anchors {
            let Some(sp) = self.subpaths.get(a.contour) else {
                continue;
            };
            if a.anchor < sp.points.len() && seen.insert((a.contour, a.anchor)) {
                unique.push(a);
            }
        }
        if unique.len() < 2 {
            return None;
        }

        // Case 1: Exactly two endpoints of the same open contour (>= 3 points) -> weld & close.
        if unique.len() == 2 && unique[0].contour == unique[1].contour {
            let contour = unique[0].contour;
            let sp = &mut self.subpaths[contour];
            let len = sp.points.len();
            let a = unique[0].anchor;
            let b = unique[1].anchor;
            let is_endpoints = (a == 0 && b == len - 1) || (b == 0 && a == len - 1);
            if !sp.closed && len >= 3 && is_endpoints {
                let first = sp.points[0];
                let last = sp.points[len - 1];
                let mid = Point::new(
                    (first.anchor.x + last.anchor.x) * 0.5,
                    (first.anchor.y + last.anchor.y) * 0.5,
                );
                sp.points[0] = PathAnchor::with_handles(mid, last.handle_in, first.handle_out);
                sp.points.pop();
                sp.closed = true;
                return Some(vec![AnchorRef { contour, anchor: 0 }]);
            }
        }

        // Case 2: Exactly two endpoints on two different open contours -> weld into one open contour.
        if unique.len() == 2 && unique[0].contour != unique[1].contour {
            let (lo_ref, hi_ref) = if unique[0].contour < unique[1].contour {
                (unique[0], unique[1])
            } else {
                (unique[1], unique[0])
            };
            let sp_lo = &self.subpaths[lo_ref.contour];
            let sp_hi = &self.subpaths[hi_ref.contour];
            let lo_is_end = lo_ref.anchor == 0 || lo_ref.anchor + 1 == sp_lo.points.len();
            let hi_is_end = hi_ref.anchor == 0 || hi_ref.anchor + 1 == sp_hi.points.len();
            if !sp_lo.closed && !sp_hi.closed && lo_is_end && hi_is_end {
                let mut sp_hi = self.subpaths.remove(hi_ref.contour);
                let sp_lo = &mut self.subpaths[lo_ref.contour];
                if lo_ref.anchor == 0 {
                    sp_lo.reverse();
                }
                if hi_ref.anchor + 1 == sp_hi.points.len() {
                    sp_hi.reverse();
                }
                let end_a = sp_lo.points.pop()?;
                let start_b = sp_hi.points.remove(0);
                let mid = Point::new(
                    (end_a.anchor.x + start_b.anchor.x) * 0.5,
                    (end_a.anchor.y + start_b.anchor.y) * 0.5,
                );
                let merged = PathAnchor::with_handles(mid, end_a.handle_in, start_b.handle_out);
                let merged_idx = sp_lo.points.len();
                sp_lo.points.push(merged);
                sp_lo.points.extend(sp_hi.points);
                return Some(vec![AnchorRef {
                    contour: lo_ref.contour,
                    anchor: merged_idx,
                }]);
            }
        }

        // Case 3: Contiguous runs of adjacent anchors within each contour (including closed wrap-around).
        let mut by_contour: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for a in unique {
            by_contour.entry(a.contour).or_default().push(a.anchor);
        }

        let mut merged_refs = Vec::new();
        for (contour, mut indexes) in by_contour {
            indexes.sort_unstable();
            indexes.dedup();
            let sp = &mut self.subpaths[contour];
            let len = sp.points.len();
            let min_pts = if sp.closed { 3 } else { 2 };
            if indexes.len() < 2 || len < min_pts {
                continue;
            }

            let mut runs: Vec<Vec<usize>> = Vec::new();
            for idx in indexes {
                if let Some(last_run) = runs.last_mut()
                    && *last_run.last().unwrap() + 1 == idx
                {
                    last_run.push(idx);
                } else {
                    runs.push(vec![idx]);
                }
            }

            let mut wrap_run: Option<Vec<usize>> = None;
            if sp.closed
                && runs.len() >= 2
                && runs.first().and_then(|r| r.first()) == Some(&0)
                && runs.last().and_then(|r| r.last()) == Some(&(len - 1))
            {
                let mut tail = runs.pop().unwrap();
                let head = runs.remove(0);
                tail.extend(head);
                wrap_run = Some(tail);
            }

            let linear_runs: Vec<Vec<usize>> = runs.into_iter().filter(|r| r.len() >= 2).collect();
            let removed_count: usize = linear_runs.iter().map(|r| r.len() - 1).sum::<usize>()
                + wrap_run.as_ref().map_or(0, |r| r.len() - 1);
            if removed_count == 0 || len.saturating_sub(removed_count) < min_pts {
                continue;
            }

            let collapse_run = |points: &[PathAnchor], run: &[usize]| -> PathAnchor {
                let mut sum_x = 0.0;
                let mut sum_y = 0.0;
                for &idx in run {
                    sum_x += points[idx].anchor.x;
                    sum_y += points[idx].anchor.y;
                }
                let n = run.len() as f64;
                let centroid = Point::new(sum_x / n, sum_y / n);
                let first = points[*run.first().unwrap()];
                let last = points[*run.last().unwrap()];
                PathAnchor::with_handles(centroid, first.handle_in, last.handle_out)
            };

            let mut skip: BTreeSet<usize> = BTreeSet::new();
            let mut run_starts: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
            if let Some(ref wr) = wrap_run {
                for &idx in wr {
                    skip.insert(idx);
                }
            }
            for run in &linear_runs {
                run_starts.insert(run[0], run.clone());
                for &idx in &run[1..] {
                    skip.insert(idx);
                }
            }

            let old_points = std::mem::take(&mut sp.points);
            let mut next_points = Vec::with_capacity(len - removed_count);
            if let Some(ref wr) = wrap_run {
                let out_idx = next_points.len();
                next_points.push(collapse_run(&old_points, wr));
                merged_refs.push(AnchorRef {
                    contour,
                    anchor: out_idx,
                });
            }
            for (idx, pt) in old_points.iter().enumerate() {
                if skip.contains(&idx) {
                    continue;
                }
                if let Some(run) = run_starts.get(&idx) {
                    let out_idx = next_points.len();
                    next_points.push(collapse_run(&old_points, run));
                    merged_refs.push(AnchorRef {
                        contour,
                        anchor: out_idx,
                    });
                } else {
                    next_points.push(*pt);
                }
            }
            sp.points = next_points;
        }

        if merged_refs.is_empty() {
            None
        } else {
            Some(merged_refs)
        }
    }

    /// Formats all contours as an SVG `d` attribute string (`M`, `L`, `C`, `Z`).
    pub fn to_svg_d(&self) -> String {
        let mut out = String::new();
        for sp in &self.subpaths {
            if !sp.is_valid() {
                continue;
            }
            if !out.is_empty() {
                out.push(' ');
            }
            let first = sp.points[0].anchor;
            let _ = write!(out, "M {:.4} {:.4}", first.x, first.y);
            for i in 0..sp.segment_count() {
                let c = sp.segment(i);
                if sp.segment_is_line(i) {
                    let _ = write!(out, " L {:.4} {:.4}", c.p3.x, c.p3.y);
                } else {
                    let _ = write!(
                        out,
                        " C {:.4} {:.4} {:.4} {:.4} {:.4} {:.4}",
                        c.p1.x, c.p1.y, c.p2.x, c.p2.y, c.p3.x, c.p3.y
                    );
                }
            }
            if sp.closed {
                out.push_str(" Z");
            }
        }
        out
    }

    /// Parses an SVG path `d` attribute string into [`PathData`], elevating quadratics and arcs
    /// to cubic Béziers via `kurbo`.
    pub fn from_svg_d(d: &str, fill_rule: FillRule) -> Result<Self, String> {
        let trimmed = d.trim();
        if trimmed.is_empty() {
            return Err("SVG path `d` string is empty".to_string());
        }
        let bez = BezPath::from_svg(trimmed).map_err(|e| format!("invalid SVG path `d`: {e}"))?;
        let data = Self::from_bezpath(&bez, fill_rule);
        if data.subpaths.is_empty() {
            return Err(
                "SVG path `d` produced no valid contours (need at least 2 anchors)".to_string(),
            );
        }
        Ok(data)
    }
}

fn clean_offset(offset: Vec2) -> Option<Vec2> {
    if !offset.x.is_finite() || !offset.y.is_finite() || offset.hypot() < HANDLE_EPS {
        None
    } else {
        Some(offset)
    }
}

fn are_opposite_collinear(a: Vec2, b: Vec2) -> bool {
    let la = a.hypot();
    let lb = b.hypot();
    if la < HANDLE_EPS || lb < HANDLE_EPS {
        return false;
    }
    let cross = a.cross(b);
    cross.abs() <= 1e-4 * la * lb && a.dot(b) < 0.0
}

fn split_cubic(p0: Point, c1: Point, c2: Point, p1: Point, t: f64) -> (Point, PathAnchor, Point) {
    let a = p0.lerp(c1, t);
    let b = c1.lerp(c2, t);
    let c = c2.lerp(p1, t);
    let d = a.lerp(b, t);
    let e = b.lerp(c, t);
    let at = d.lerp(e, t);
    (
        a,
        PathAnchor::with_handles(at, clean_offset(d - at), clean_offset(e - at)),
        c,
    )
}

fn unit(from: Point, to: Point) -> Option<Vec2> {
    let step = to - from;
    let span = step.hypot();
    if span < HANDLE_EPS {
        None
    } else {
        Some(step / span)
    }
}

fn third(toward: Point, anchor: Point) -> Option<Vec2> {
    let offset = toward - anchor;
    if offset.hypot() < HANDLE_EPS {
        None
    } else {
        Some(offset / 3.0)
    }
}

#[derive(Clone, Copy)]
struct PlannedFillet {
    s_in: f64,
    s_out: f64,
    before_anchor: Point,
    after_anchor: Point,
    before_handle_out: Option<Vec2>,
    after_handle_in: Option<Vec2>,
}

/// Unit tangent pointing backward from `seg.p3` into `seg`.
fn incoming_tangent(seg: CubicBez) -> Option<Vec2> {
    for candidate in [seg.p2 - seg.p3, seg.p1 - seg.p3, seg.p0 - seg.p3] {
        let len = candidate.hypot();
        if candidate.x.is_finite() && candidate.y.is_finite() && len >= HANDLE_EPS {
            return Some(candidate / len);
        }
    }
    None
}

/// Unit tangent pointing forward from `seg.p0` into `seg`.
fn outgoing_tangent(seg: CubicBez) -> Option<Vec2> {
    for candidate in [seg.p1 - seg.p0, seg.p2 - seg.p0, seg.p3 - seg.p0] {
        let len = candidate.hypot();
        if candidate.x.is_finite() && candidate.y.is_finite() && len >= HANDLE_EPS {
            return Some(candidate / len);
        }
    }
    None
}

/// Computes curve-aware fillet parameters for one corner vertex.
#[allow(clippy::too_many_arguments)]
fn plan_fillet(
    seg_in: CubicBez,
    in_straight: bool,
    prev_chosen: bool,
    corner: Point,
    seg_out: CubicBez,
    out_straight: bool,
    next_chosen: bool,
    radius: f64,
) -> Option<PlannedFillet> {
    let t_in = incoming_tangent(seg_in)?;
    let t_out = outgoing_tangent(seg_out)?;
    let dot = t_in.dot(t_out).clamp(-1.0, 1.0);
    if !(-0.999..=0.999).contains(&dot) {
        return None;
    }
    let angle = dot.acos();
    let tan_half = (angle * 0.5).tan();
    if tan_half.abs() < 1e-4 {
        return None;
    }
    let len_in = if in_straight {
        (seg_in.p3 - seg_in.p0).hypot()
    } else {
        seg_in.arclen(1e-2)
    };
    let len_out = if out_straight {
        (seg_out.p3 - seg_out.p0).hypot()
    } else {
        seg_out.arclen(1e-2)
    };
    if !len_in.is_finite() || len_in < 1e-3 || !len_out.is_finite() || len_out < 1e-3 {
        return None;
    }
    let max_in = len_in
        * if prev_chosen {
            if in_straight { 0.5 } else { 0.49 }
        } else if in_straight {
            1.0
        } else {
            0.99
        };
    let max_out = len_out
        * if next_chosen {
            if out_straight { 0.5 } else { 0.49 }
        } else if out_straight {
            1.0
        } else {
            0.99
        };
    let reach = (radius / tan_half).min(max_in).min(max_out);
    if reach < 1e-3 {
        return None;
    }
    let s_in = if in_straight {
        (1.0 - reach / len_in).clamp(0.0, 1.0)
    } else {
        seg_in
            .inv_arclen((len_in - reach).clamp(0.0, len_in), 1e-2)
            .clamp(0.005, 0.995)
    };
    let s_out = if out_straight {
        (reach / len_out).clamp(0.0, 1.0)
    } else {
        seg_out
            .inv_arclen(reach.clamp(0.0, len_out), 1e-2)
            .clamp(0.005, 0.995)
    };
    let before_anchor = if in_straight {
        corner + t_in * reach
    } else {
        seg_in.eval(s_in)
    };
    let after_anchor = if out_straight {
        corner + t_out * reach
    } else {
        seg_out.eval(s_out)
    };
    let effective = reach * tan_half;
    let handle_len = (4.0 / 3.0) * effective * ((std::f64::consts::PI - angle) * 0.25).tan();
    let before_dir = if in_straight {
        unit(before_anchor, corner)
    } else {
        incoming_tangent(seg_in.subsegment(0.0..s_in)).map(|v| -v)
    };
    let after_dir = if out_straight {
        unit(after_anchor, corner)
    } else {
        outgoing_tangent(seg_out.subsegment(s_out..1.0)).map(|v| -v)
    };
    Some(PlannedFillet {
        s_in,
        s_out,
        before_anchor,
        after_anchor,
        before_handle_out: before_dir.map(|d| d * handle_len),
        after_handle_in: after_dir.map(|d| d * handle_len),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(x: f64, y: f64) -> PathAnchor {
        PathAnchor::corner(Point::new(x, y))
    }

    #[test]
    fn merge_open_contour_endpoints_closes_contour_and_preserves_handles() {
        let mut p0 = pt(0.0, 0.0);
        p0.handle_out = Some(Vec2::new(10.0, 0.0));
        let p1 = pt(50.0, 40.0);
        let mut p2 = pt(4.0, 2.0);
        p2.handle_in = Some(Vec2::new(-5.0, 8.0));
        let mut data = PathData::single(SubPath::new(vec![p0, p1, p2], false), FillRule::EvenOdd);

        let merged = data
            .merge_anchors(&[
                AnchorRef {
                    contour: 0,
                    anchor: 0,
                },
                AnchorRef {
                    contour: 0,
                    anchor: 2,
                },
            ])
            .expect("endpoints of 3-pt open path should merge");

        assert_eq!(
            merged,
            vec![AnchorRef {
                contour: 0,
                anchor: 0
            }]
        );
        let sp = &data.subpaths[0];
        assert!(sp.closed);
        assert_eq!(sp.points.len(), 2);
        assert_eq!(sp.points[0].anchor, Point::new(2.0, 1.0));
        assert_eq!(sp.points[0].handle_in, Some(Vec2::new(-5.0, 8.0)));
        assert_eq!(sp.points[0].handle_out, Some(Vec2::new(10.0, 0.0)));
    }

    #[test]
    fn merge_rejects_two_point_open_contour_endpoints() {
        let data = PathData::single(
            SubPath::new(vec![pt(0.0, 0.0), pt(20.0, 0.0)], false),
            FillRule::EvenOdd,
        );
        assert!(!data.can_merge_anchors(&[
            AnchorRef {
                contour: 0,
                anchor: 0
            },
            AnchorRef {
                contour: 0,
                anchor: 1
            }
        ]));
    }

    #[test]
    fn merge_two_open_contours_welds_all_endpoint_combinations() {
        for (a_end, b_end) in [(1, 0), (0, 0), (1, 1), (0, 1)] {
            let mut sp_a = SubPath::new(vec![pt(0.0, 0.0), pt(10.0, 0.0)], false);
            sp_a.points[0].handle_out = Some(Vec2::new(2.0, 1.0));
            sp_a.points[1].handle_in = Some(Vec2::new(-2.0, -1.0));
            let mut sp_b = SubPath::new(vec![pt(12.0, 4.0), pt(30.0, 0.0)], false);
            sp_b.points[0].handle_out = Some(Vec2::new(3.0, 0.0));
            sp_b.points[1].handle_in = Some(Vec2::new(-3.0, 0.0));

            let mut data = PathData::new(vec![sp_a, sp_b], FillRule::EvenOdd);
            let merged = data
                .merge_anchors(&[
                    AnchorRef {
                        contour: 0,
                        anchor: a_end,
                    },
                    AnchorRef {
                        contour: 1,
                        anchor: b_end,
                    },
                ])
                .expect("two open contour endpoints should weld");

            assert_eq!(data.subpaths.len(), 1);
            assert!(!data.subpaths[0].closed);
            assert_eq!(data.subpaths[0].points.len(), 3);
            assert_eq!(
                merged,
                vec![AnchorRef {
                    contour: 0,
                    anchor: 1
                }]
            );
            let expected_mid_x = if a_end == 1 { 10.0 } else { 0.0 } * 0.5
                + if b_end == 0 { 12.0 } else { 30.0 } * 0.5;
            assert!((data.subpaths[0].points[1].anchor.x - expected_mid_x).abs() < 1e-9);
            assert!(data.subpaths[0].points[1].handle_in.is_some());
            assert!(data.subpaths[0].points[1].handle_out.is_some());
        }
    }

    #[test]
    fn merge_adjacent_and_wrap_around_points_on_closed_contour() {
        let mut p0 = pt(0.0, 0.0);
        p0.handle_out = Some(Vec2::new(4.0, 0.0));
        let p1 = pt(20.0, 0.0);
        let p2 = pt(20.0, 20.0);
        let mut p3 = pt(2.0, 20.0);
        p3.handle_in = Some(Vec2::new(0.0, -4.0));
        let mut data =
            PathData::single(SubPath::new(vec![p0, p1, p2, p3], true), FillRule::EvenOdd);

        let merged = data
            .merge_anchors(&[
                AnchorRef {
                    contour: 0,
                    anchor: 3,
                },
                AnchorRef {
                    contour: 0,
                    anchor: 0,
                },
            ])
            .expect("wrap-around pair should merge");

        assert_eq!(
            merged,
            vec![AnchorRef {
                contour: 0,
                anchor: 0
            }]
        );
        let sp = &data.subpaths[0];
        assert!(sp.closed);
        assert_eq!(sp.points.len(), 3);
        assert_eq!(sp.points[0].anchor, Point::new(1.0, 10.0));
        assert_eq!(sp.points[0].handle_in, Some(Vec2::new(0.0, -4.0)));
        assert_eq!(sp.points[0].handle_out, Some(Vec2::new(4.0, 0.0)));
    }

    #[test]
    fn merge_rejects_non_adjacent_interior_points() {
        let mut data = PathData::single(
            SubPath::new(
                vec![pt(0.0, 0.0), pt(10.0, 0.0), pt(10.0, 10.0), pt(0.0, 10.0)],
                true,
            ),
            FillRule::EvenOdd,
        );
        assert!(
            data.merge_anchors(&[
                AnchorRef {
                    contour: 0,
                    anchor: 0
                },
                AnchorRef {
                    contour: 0,
                    anchor: 2
                },
            ])
            .is_none()
        );
    }

    #[test]
    fn split_segment_keeps_straight_line_as_corner_and_preserves_curves() {
        let mut line = SubPath::new(vec![pt(0.0, 0.0), pt(20.0, 10.0)], false);
        assert!(line.split_segment(0, 0.5));
        assert_eq!(line.points.len(), 3);
        assert_eq!(line.points[1].anchor, Point::new(10.0, 5.0));
        assert_eq!(line.points[1].kind, AnchorKind::Corner);
        assert!(line.points[1].handle_in.is_none());
        assert!(line.points[1].handle_out.is_none());
        assert!(line.points[0].handle_out.is_none());
        assert!(line.points[2].handle_in.is_none());

        let mut curved_start = pt(0.0, 0.0);
        curved_start.handle_out = Some(Vec2::new(0.0, 10.0));
        let mut curved_end = pt(20.0, 0.0);
        curved_end.handle_in = Some(Vec2::new(0.0, 10.0));
        let mut curve = SubPath::new(vec![curved_start, curved_end], false);
        assert!(curve.split_segment(0, 0.5));
        assert_eq!(curve.points.len(), 3);
        assert!(curve.points[1].handle_in.is_some());
        assert!(curve.points[1].handle_out.is_some());
    }
}
