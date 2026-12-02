//! Object payloads (ROADMAP 2.2).
//!
//! A payload is the kind-specific record. Image bytes and text strings stay
//! behind shared handles ([`crate::AssetId`] and [`std::sync::Arc`]) so a
//! history step does not clone the buffer.

use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

use crate::AssetId;
use crate::math::Vec2;

/// Straight sRGB color in `0..=1`. Core has no theme type of its own.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const TRANSPARENT: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };
    pub const BLACK: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    };

    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }
}

/// Horizontal alignment of a text object's lines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

impl TextAlign {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "left" => Some(Self::Left),
            "center" => Some(Self::Center),
            "right" => Some(Self::Right),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
        }
    }
}

/// Cubic Bézier control, stored as an offset from its anchor.
///
/// `None` is a corner: the handle sits on the anchor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathPoint {
    pub anchor: Vec2,
    pub handle_in: Option<Vec2>,
    pub handle_out: Option<Vec2>,
}

/// One cubic path in local space. `translation` on the object is the origin.
///
/// Fresh constructors place anchors in `0..width` by `0..height`. A path with
/// fewer than two points is rejected when the document stores it.
#[derive(Clone, Debug, PartialEq)]
pub struct VectorPath {
    pub points: Vec<PathPoint>,
    pub closed: bool,
    /// Non-destructive corner fillet radius applied to sharp straight-edge vertices at render time.
    pub corner_radius: f32,
    /// `None` keeps the canvas accent fill. `Some` is the chosen color, including transparent.
    pub fill: Option<Rgba>,
    pub stroke: Rgba,
    pub stroke_width: f32,
    pub border_dashed: bool,
    pub border_dash_length: f32,
    pub border_dash_gap: f32,
}

/// Quarter-circle cubic constant. Four of these cubics approximate an ellipse.
const KAPPA: f32 = 0.552_284_8;

impl PathPoint {
    pub fn corner(anchor: Vec2) -> Self {
        Self {
            anchor,
            handle_in: None,
            handle_out: None,
        }
    }

    /// Anchor plus each handle that is actually off the anchor.
    pub fn samples(self) -> impl Iterator<Item = Vec2> {
        let anchor = self.anchor;
        [self.handle_in, self.handle_out]
            .into_iter()
            .flatten()
            .map(move |offset| Vec2::new(anchor.x + offset.x, anchor.y + offset.y))
            .chain(std::iter::once(anchor))
    }
}

impl VectorPath {
    /// `None` when `points` has fewer than two anchors.
    pub fn try_new(points: Vec<PathPoint>, closed: bool) -> Option<Self> {
        if points.len() < 2 {
            return None;
        }
        Some(Self::bare(points, closed))
    }

    /// Build a path without checking the point count. Callers that store it
    /// still reject fewer than two points.
    pub fn from_parts(points: Vec<PathPoint>, closed: bool) -> Self {
        Self::bare(points, closed)
    }

    fn bare(points: Vec<PathPoint>, closed: bool) -> Self {
        Self {
            points,
            closed,
            corner_radius: 0.0,
            fill: None,
            stroke: Rgba::TRANSPARENT,
            stroke_width: 0.0,
            border_dashed: false,
            border_dash_length: 6.0,
            border_dash_gap: 6.0,
        }
    }

    /// Four-corner closed rectangle with non-destructive `corner_radius`.
    ///
    /// Sharp corners stay as the four base vertices so `corner_radius` can be
    /// adjusted freely without distorting the box geometry.
    pub fn rectangle(width: f32, height: f32, corner_radius: f32) -> Self {
        let width = finite_extent(width);
        let height = finite_extent(height);
        let mut path = Self::bare(
            vec![
                PathPoint::corner(Vec2::new(0.0, 0.0)),
                PathPoint::corner(Vec2::new(width, 0.0)),
                PathPoint::corner(Vec2::new(width, height)),
                PathPoint::corner(Vec2::new(0.0, height)),
            ],
            true,
        );
        path.corner_radius = if corner_radius.is_finite() {
            corner_radius.max(0.0)
        } else {
            0.0
        };
        path
    }

    /// Inscribed ellipse. Four cubic anchors sit on the edge midpoints.
    pub fn ellipse(width: f32, height: f32) -> Self {
        let width = finite_extent(width);
        let height = finite_extent(height);
        let rx = width * 0.5;
        let ry = height * 0.5;
        let kx = KAPPA * rx;
        let ky = KAPPA * ry;
        Self::bare(
            vec![
                PathPoint {
                    anchor: Vec2::new(rx, 0.0),
                    handle_in: Some(Vec2::new(-kx, 0.0)),
                    handle_out: Some(Vec2::new(kx, 0.0)),
                },
                PathPoint {
                    anchor: Vec2::new(width, ry),
                    handle_in: Some(Vec2::new(0.0, -ky)),
                    handle_out: Some(Vec2::new(0.0, ky)),
                },
                PathPoint {
                    anchor: Vec2::new(rx, height),
                    handle_in: Some(Vec2::new(kx, 0.0)),
                    handle_out: Some(Vec2::new(-kx, 0.0)),
                },
                PathPoint {
                    anchor: Vec2::new(0.0, ry),
                    handle_in: Some(Vec2::new(0.0, ky)),
                    handle_out: Some(Vec2::new(0.0, -ky)),
                },
            ],
            true,
        )
    }

    /// Regular polygon stretched so its bounds are `width` by `height`.
    ///
    /// `sides` is clamped to `3..=64`. The result has no handles.
    pub fn polygon(sides: u32, width: f32, height: f32) -> Self {
        let sides = sides.clamp(3, 64);
        let width = finite_extent(width);
        let height = finite_extent(height);
        let mut raw = Vec::with_capacity(sides as usize);
        for index in 0..sides {
            let theta =
                -std::f32::consts::FRAC_PI_2 + index as f32 * std::f32::consts::TAU / sides as f32;
            raw.push(Vec2::new(theta.cos(), theta.sin()));
        }
        let min_x = raw
            .iter()
            .map(|point| point.x)
            .fold(f32::INFINITY, f32::min);
        let min_y = raw
            .iter()
            .map(|point| point.y)
            .fold(f32::INFINITY, f32::min);
        let max_x = raw
            .iter()
            .map(|point| point.x)
            .fold(f32::NEG_INFINITY, f32::max);
        let max_y = raw
            .iter()
            .map(|point| point.y)
            .fold(f32::NEG_INFINITY, f32::max);
        let span_x = (max_x - min_x).max(f32::EPSILON);
        let span_y = (max_y - min_y).max(f32::EPSILON);
        Self::bare(
            raw.into_iter()
                .map(|point| {
                    PathPoint::corner(Vec2::new(
                        (point.x - min_x) / span_x * width,
                        (point.y - min_y) / span_y * height,
                    ))
                })
                .collect(),
            true,
        )
    }

    /// Drop handles on the chosen anchors so those points become corners.
    pub fn clear_handles(&mut self, indexes: &[usize]) -> bool {
        let mut changed = false;
        for index in indexes {
            if let Some(point) = self.points.get_mut(*index) {
                changed |= point.handle_in.is_some() || point.handle_out.is_some();
                point.handle_in = None;
                point.handle_out = None;
            }
        }
        changed
    }

    /// Give chosen anchors a handle toward each neighbor, one third of the way.
    pub fn curve_handles(&mut self, indexes: &[usize]) -> bool {
        let len = self.points.len();
        if len < 2 {
            return false;
        }
        let original: Vec<PathPoint> = self.points.clone();
        let mut changed = false;
        for index in indexes.iter().copied() {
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

    /// Replace each chosen corner with the two ends of a circular fillet.
    ///
    /// Returns the indexes of the points that stand in for the rounded corners.
    /// `radius` of zero leaves the path alone.
    pub fn round_corners(&mut self, indexes: &[usize], radius: f32) -> Option<Vec<usize>> {
        if radius <= 0.0001 || self.points.len() < 3 {
            return None;
        }
        let original = self.points.clone();
        let len = original.len();
        let chosen: std::collections::BTreeSet<usize> = indexes
            .iter()
            .copied()
            .filter(|index| *index < len)
            .collect();
        if chosen.is_empty() {
            return None;
        }
        let mut next_points: Vec<PathPoint> = Vec::with_capacity(len + chosen.len());
        let mut selected = Vec::new();
        let mut changed = false;
        let mut previous_rounded = false;
        let mut rounded_first = false;
        let mut rounded_last = false;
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
            let fillet = if chosen.contains(&index) {
                prev.zip(next).and_then(|(prev, next)| {
                    let prev_len = length(delta(original[prev].anchor, original[index].anchor));
                    let next_len = length(delta(original[index].anchor, original[next].anchor));
                    let max_prev = if chosen.contains(&prev) {
                        prev_len * 0.5
                    } else {
                        prev_len
                    };
                    let max_next = if chosen.contains(&next) {
                        next_len * 0.5
                    } else {
                        next_len
                    };
                    fillet(
                        original[prev].anchor,
                        original[index].anchor,
                        original[next].anchor,
                        radius,
                        max_prev,
                        max_next,
                    )
                })
            } else {
                None
            };
            if let Some((before, after)) = fillet {
                if let Some(previous) = next_points.last_mut() {
                    previous.handle_out = None;
                }
                selected.push(next_points.len());
                next_points.push(before);
                selected.push(next_points.len());
                next_points.push(after);
                previous_rounded = true;
                rounded_first |= index == 0;
                rounded_last |= index + 1 == len;
                changed = true;
            } else {
                let mut point = original[index];
                if previous_rounded {
                    point.handle_in = None;
                    previous_rounded = false;
                }
                if chosen.contains(&index) {
                    selected.push(next_points.len());
                }
                next_points.push(point);
            }
        }
        if !changed || next_points.len() < 2 {
            return None;
        }
        if self.closed
            && rounded_first
            && let Some(last) = next_points.last_mut()
        {
            last.handle_out = None;
        }
        if self.closed
            && rounded_last
            && let Some(first) = next_points.first_mut()
        {
            first.handle_in = None;
        }
        self.points = next_points;
        Some(selected)
    }

    /// Indices of sharp, straight-edge, non-collinear vertices eligible for [`Self::corner_radius`].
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
            let dot = (prev_dir.x * next_dir.x + prev_dir.y * next_dir.y).clamp(-1.0, 1.0);
            if (-0.999..=0.999).contains(&dot) {
                corners.push(index);
            }
        }
        corners
    }

    /// True when this path has at least one sharp corner that [`Self::corner_radius`] can round.
    pub fn has_roundable_corners(&self) -> bool {
        !self.sharp_corners().is_empty()
    }

    /// Local-space points with [`Self::corner_radius`] applied to [`Self::sharp_corners`].
    ///
    /// Rounds in `scale`-space so corners stay circular under non-uniform `transform.scale`,
    /// then maps the resulting points back into local coordinates.
    pub fn resolved_points(&self, scale: Vec2) -> Cow<'_, [PathPoint]> {
        if !self.corner_radius.is_finite() || self.corner_radius <= 0.0001 || self.points.len() < 3
        {
            return Cow::Borrowed(&self.points);
        }
        let corners = self.sharp_corners();
        if corners.is_empty() {
            return Cow::Borrowed(&self.points);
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
        let scaled = self
            .points
            .iter()
            .map(|pt| scale_path_point(*pt, sx, sy))
            .collect();
        let mut scratch = Self::from_parts(scaled, self.closed);
        if scratch
            .round_corners(&corners, self.corner_radius)
            .is_some()
        {
            let inv_x = 1.0 / sx;
            let inv_y = 1.0 / sy;
            for pt in &mut scratch.points {
                *pt = scale_path_point(*pt, inv_x, inv_y);
            }
            Cow::Owned(scratch.points)
        } else {
            Cow::Borrowed(&self.points)
        }
    }

    /// Axis-aligned bounds of anchors and handle endpoints.
    pub fn bounds(&self) -> crate::math::Aabb {
        crate::math::Aabb::from_points(self.points.iter().flat_map(|point| point.samples()))
            .unwrap_or(crate::math::Aabb {
                min: Vec2::ZERO,
                max: Vec2::ZERO,
            })
    }

    /// Width and height of [`Self::bounds`].
    pub fn size(&self) -> Vec2 {
        let bounds = self.bounds();
        Vec2::new(bounds.width().max(0.0), bounds.height().max(0.0))
    }

    /// Shifts anchors so the bounds minimum is `(0, 0)`. Handle offsets are unchanged.
    ///
    /// Returns the local shift that was subtracted from each anchor.
    pub fn shift_to_origin(&mut self) -> Vec2 {
        let min = self.bounds().min;
        if !min.x.is_finite() || !min.y.is_finite() || (min.x == 0.0 && min.y == 0.0) {
            return Vec2::ZERO;
        }
        for point in &mut self.points {
            point.anchor.x -= min.x;
            point.anchor.y -= min.y;
        }
        min
    }

    /// Inserts one anchor that splits segment `index` at `t` and keeps the curve.
    pub fn split_segment(&mut self, index: usize, t: f32) -> bool {
        let count = self.points.len();
        let segments = if self.closed {
            count
        } else {
            count.saturating_sub(1)
        };
        if index >= segments || !(0.0..=1.0).contains(&t) {
            return false;
        }
        let next = (index + 1) % count;
        let start = self.points[index].anchor;
        let end = self.points[next].anchor;
        let control_out = self.points[index]
            .handle_out
            .map(|offset| Vec2::new(start.x + offset.x, start.y + offset.y))
            .unwrap_or(start);
        let control_in = self.points[next]
            .handle_in
            .map(|offset| Vec2::new(end.x + offset.x, end.y + offset.y))
            .unwrap_or(end);
        let (left_out, point, right_in) = split_cubic(start, control_out, control_in, end, t);
        self.points[index].handle_out = handle_offset(start, left_out);
        self.points[next].handle_in = handle_offset(end, right_in);
        self.points.insert(index + 1, point);
        true
    }
}

fn handle_offset(anchor: Vec2, tip: Vec2) -> Option<Vec2> {
    let offset = Vec2::new(tip.x - anchor.x, tip.y - anchor.y);
    if offset.x.hypot(offset.y) < 1e-3 {
        None
    } else {
        Some(offset)
    }
}

fn lerp(a: Vec2, b: Vec2, t: f32) -> Vec2 {
    Vec2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}

/// Splits one cubic at `t`. Returns the left control tip, the new anchor, and the right control tip.
fn split_cubic(p0: Vec2, c1: Vec2, c2: Vec2, p1: Vec2, t: f32) -> (Vec2, PathPoint, Vec2) {
    let a = lerp(p0, c1, t);
    let b = lerp(c1, c2, t);
    let c = lerp(c2, p1, t);
    let d = lerp(a, b, t);
    let e = lerp(b, c, t);
    let at = lerp(d, e, t);
    (
        a,
        PathPoint {
            anchor: at,
            handle_in: handle_offset(at, d),
            handle_out: handle_offset(at, e),
        },
        c,
    )
}

fn finite_extent(value: f32) -> f32 {
    if value.is_finite() { value.abs() } else { 0.0 }
}

fn delta(from: Vec2, to: Vec2) -> Vec2 {
    Vec2::new(to.x - from.x, to.y - from.y)
}

fn length(vector: Vec2) -> f32 {
    vector.x.hypot(vector.y)
}

fn scale(vector: Vec2, factor: f32) -> Vec2 {
    Vec2::new(vector.x * factor, vector.y * factor)
}

fn third(toward: Vec2, anchor: Vec2) -> Option<Vec2> {
    let offset = delta(anchor, toward);
    if length(offset) < 1e-4 {
        None
    } else {
        Some(scale(offset, 1.0 / 3.0))
    }
}

fn unit(from: Vec2, to: Vec2) -> Option<Vec2> {
    let step = delta(from, to);
    let span = length(step);
    if span < 1e-4 {
        None
    } else {
        Some(scale(step, 1.0 / span))
    }
}

fn scale_path_point(point: PathPoint, sx: f32, sy: f32) -> PathPoint {
    let scale_vec = |v: Vec2| Vec2::new(v.x * sx, v.y * sy);
    PathPoint {
        anchor: scale_vec(point.anchor),
        handle_in: point.handle_in.map(scale_vec),
        handle_out: point.handle_out.map(scale_vec),
    }
}

/// Circular fillet of a corner. Handles point back toward the original corner.
fn fillet(
    prev: Vec2,
    corner: Vec2,
    next: Vec2,
    radius: f32,
    max_prev: f32,
    max_next: f32,
) -> Option<(PathPoint, PathPoint)> {
    let prev_dir = unit(corner, prev)?;
    let next_dir = unit(corner, next)?;
    let dot = (prev_dir.x * next_dir.x + prev_dir.y * next_dir.y).clamp(-1.0, 1.0);
    if !(-0.999..=0.999).contains(&dot) {
        return None;
    }
    let angle = dot.acos();
    let tan_half = (angle * 0.5).tan();
    if tan_half.abs() < 1e-4 {
        return None;
    }
    let reach = (radius / tan_half)
        .min(max_prev)
        .min(max_next)
        .min(length(delta(corner, prev)))
        .min(length(delta(corner, next)));
    if reach < 1e-3 {
        return None;
    }
    let effective = reach * tan_half;
    let handle = (4.0 / 3.0) * effective * ((std::f32::consts::PI - angle) * 0.25).tan();
    let start = Vec2::new(corner.x + prev_dir.x * reach, corner.y + prev_dir.y * reach);
    let end = Vec2::new(corner.x + next_dir.x * reach, corner.y + next_dir.y * reach);
    let back_start = unit(start, corner).map(|direction| scale(direction, handle));
    let back_end = unit(end, corner).map(|direction| scale(direction, handle));
    Some((
        PathPoint {
            anchor: start,
            handle_in: None,
            handle_out: back_start,
        },
        PathPoint {
            anchor: end,
            handle_in: back_end,
            handle_out: None,
        },
    ))
}

/// Persisted floating Picture-in-Picture window state for an [`Image`] object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PipState {
    pub position: Vec2,
    pub scale: f32,
    pub opacity: f32,
    pub locked: bool,
    pub flipped_h: bool,
}

impl PipState {
    pub const MIN_SCALE: f32 = 0.1;
    pub const MAX_SCALE: f32 = 8.0;
    pub const MIN_OPACITY: f32 = 0.1;
    pub const MAX_OPACITY: f32 = 1.0;

    /// Clamps coordinates, scale, and opacity to valid finite ranges.
    pub fn sanitized(self) -> Self {
        let x = if self.position.x.is_finite() {
            self.position.x
        } else {
            0.0
        };
        let y = if self.position.y.is_finite() {
            self.position.y
        } else {
            0.0
        };
        let scale = if self.scale.is_finite() {
            self.scale.clamp(Self::MIN_SCALE, Self::MAX_SCALE)
        } else {
            1.0
        };
        let opacity = if self.opacity.is_finite() {
            self.opacity.clamp(Self::MIN_OPACITY, Self::MAX_OPACITY)
        } else {
            1.0
        };
        Self {
            position: Vec2::new(x, y),
            scale,
            opacity,
            locked: self.locked,
            flipped_h: self.flipped_h,
        }
    }
}

impl Default for PipState {
    fn default() -> Self {
        Self {
            position: Vec2::ZERO,
            scale: 1.0,
            opacity: 1.0,
            locked: false,
            flipped_h: false,
        }
    }
}

/// Image placement data. Decoded pixels live in the asset store under `asset`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Image {
    pub asset: AssetId,
    pub width: f32,
    pub height: f32,
    pub pip_state: Option<PipState>,
}

/// Embedded SVG vector graphic. Raw UTF-8 SVG bytes live in [`crate::AssetStore`] under `asset`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Svg {
    pub asset: AssetId,
    pub width: f32,
    pub height: f32,
    /// Tint color applied when `preserve_colors` is `false`.
    pub color: Rgba,
    /// When `true`, renders the SVG with its embedded fill/stroke colors.
    /// When `false`, tints all rendered alpha with `color`.
    pub preserve_colors: bool,
}

/// One freehand ink stroke in local space of its owning [`Draw`] layer.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawStroke {
    pub points: Vec<Vec2>,
    pub color: Rgba,
    pub width: f32,
    pub dashed: bool,
    pub dash_length: f32,
    pub dash_gap: f32,
}

/// Freehand ink layer storing one or more strokes in local coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct Draw {
    pub strokes: Vec<DrawStroke>,
    pub size: Vec2,
    pub default_stroke: Rgba,
    pub default_width: f32,
    pub default_dashed: bool,
    pub default_dash_length: f32,
    pub default_dash_gap: f32,
}

impl Draw {
    /// Builds a normalized [`Draw`] layer from a single stroke and returns `(draw, world_translation)`.
    ///
    /// Returns `None` if `stroke.points` is empty.
    pub fn from_stroke(stroke: DrawStroke) -> Option<(Self, Vec2)> {
        if stroke.points.is_empty() {
            return None;
        }
        let mut draw = Self {
            default_stroke: stroke.color,
            default_width: stroke.width.clamp(0.0, MAX_STROKE_WIDTH),
            default_dashed: stroke.dashed,
            default_dash_length: stroke.dash_length.clamp(MIN_DASH_EXTENT, MAX_DASH_EXTENT),
            default_dash_gap: stroke.dash_gap.clamp(MIN_DASH_EXTENT, MAX_DASH_EXTENT),
            strokes: vec![stroke],
            size: Vec2::new(1.0, 1.0),
        };
        let shift = draw.normalize();
        Some((draw, shift))
    }

    /// Shifts all stroke points so their bounds (expanded by max half-stroke-width) start at `(0, 0)`,
    /// updates `self.size`, and returns the subtracted local shift.
    pub fn normalize(&mut self) -> Vec2 {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut max_hw = 0.0_f32;
        let mut any = false;
        for stroke in &self.strokes {
            let hw = if stroke.width.is_finite() {
                stroke.width.max(0.0) * 0.5
            } else {
                0.0
            };
            max_hw = max_hw.max(hw);
            for pt in &stroke.points {
                if pt.x.is_finite() && pt.y.is_finite() {
                    min_x = min_x.min(pt.x);
                    min_y = min_y.min(pt.y);
                    max_x = max_x.max(pt.x);
                    max_y = max_y.max(pt.y);
                    any = true;
                }
            }
        }
        if !any {
            self.size = Vec2::new(1.0, 1.0);
            return Vec2::ZERO;
        }
        let pad = max_hw.max(0.5);
        let shift = Vec2::new(min_x - pad, min_y - pad);
        if shift.x.abs() > 1e-6 || shift.y.abs() > 1e-6 {
            for stroke in &mut self.strokes {
                for pt in &mut stroke.points {
                    pt.x -= shift.x;
                    pt.y -= shift.y;
                }
            }
        }
        self.size = Vec2::new(
            ((max_x - min_x) + 2.0 * pad).max(1.0),
            ((max_y - min_y) + 2.0 * pad).max(1.0),
        );
        shift
    }

    /// Updates `default_stroke` and recolors all existing strokes.
    pub fn set_stroke_color(&mut self, color: Rgba) {
        self.default_stroke = color;
        for stroke in &mut self.strokes {
            stroke.color = color;
        }
    }

    /// Shifts `default_width` to `next_width` and applies the delta to each stroke.
    pub fn adjust_stroke_width(&mut self, next_width: f32) {
        let clamped = next_width.clamp(0.0, MAX_STROKE_WIDTH);
        let delta = clamped - self.default_width;
        self.default_width = clamped;
        for stroke in &mut self.strokes {
            stroke.width = (stroke.width + delta).clamp(0.0, MAX_STROKE_WIDTH);
        }
        let _ = self.normalize();
    }

    /// Toggles dashed rendering across `default_dashed` and all existing strokes.
    pub fn set_dashed(&mut self, dashed: bool) {
        self.default_dashed = dashed;
        for stroke in &mut self.strokes {
            stroke.dashed = dashed;
        }
    }

    /// Updates dash segment length across `default_dash_length` and all existing strokes.
    pub fn set_dash_length(&mut self, length: f32) {
        let length = length.clamp(MIN_DASH_EXTENT, MAX_DASH_EXTENT);
        self.default_dash_length = length;
        for stroke in &mut self.strokes {
            stroke.dash_length = length;
        }
    }

    /// Updates dash gap across `default_dash_gap` and all existing strokes.
    pub fn set_dash_gap(&mut self, gap: f32) {
        let gap = gap.clamp(MIN_DASH_EXTENT, MAX_DASH_EXTENT);
        self.default_dash_gap = gap;
        for stroke in &mut self.strokes {
            stroke.dash_gap = gap;
        }
    }
}

/// Straight line or arrow segment defined by two endpoints in local space.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub from: Vec2,
    pub to: Vec2,
    pub stroke: Rgba,
    pub stroke_width: f32,
    pub stroke_dashed: bool,
    pub stroke_dash_length: f32,
    pub stroke_dash_gap: f32,
    pub arrow_start: bool,
    pub arrow_end: bool,
    pub arrow_size_ratio: f32,
}

impl Line {
    pub const DEFAULT_ARROW_SIZE_RATIO: f32 = 6.0;
    pub const MIN_ARROW_SIZE_RATIO: f32 = 0.1;
    pub const MAX_ARROW_SIZE_RATIO: f32 = 64.0;

    /// Builds a normalized [`Line`] from two world endpoints and returns `(line, world_translation)`.
    pub fn from_endpoints(
        from_world: Vec2,
        to_world: Vec2,
        stroke: Rgba,
        stroke_width: f32,
    ) -> (Self, Vec2) {
        let min_x = from_world.x.min(to_world.x);
        let min_y = from_world.y.min(to_world.y);
        let line = Self {
            from: Vec2::new(from_world.x - min_x, from_world.y - min_y),
            to: Vec2::new(to_world.x - min_x, to_world.y - min_y),
            stroke,
            stroke_width: if stroke_width.is_finite() {
                stroke_width.clamp(0.0, MAX_STROKE_WIDTH)
            } else {
                0.0
            },
            stroke_dashed: false,
            stroke_dash_length: 6.0,
            stroke_dash_gap: 6.0,
            arrow_start: false,
            arrow_end: false,
            arrow_size_ratio: Self::DEFAULT_ARROW_SIZE_RATIO,
        };
        (line, Vec2::new(min_x, min_y))
    }

    pub fn size(&self) -> Vec2 {
        Vec2::new(
            (self.to.x - self.from.x).abs(),
            (self.to.y - self.from.y).abs(),
        )
    }

    /// World-space `(from, to)` endpoints mapped through `transform`.
    pub fn world_endpoints(&self, transform: crate::math::Transform2D) -> (Vec2, Vec2) {
        let size = self.size();
        (
            transform.map_point(self.from, size),
            transform.map_point(self.to, size),
        )
    }

    /// Updates local endpoints and `transform.translation` from world endpoints while preserving
    /// `transform.rotation` and non-zero `transform.scale`.
    pub fn set_world_endpoints(
        &mut self,
        transform: &mut crate::math::Transform2D,
        world_from: Vec2,
        world_to: Vec2,
    ) {
        let center = Vec2::new(
            (world_from.x + world_to.x) * 0.5,
            (world_from.y + world_to.y) * 0.5,
        );
        let half_from =
            Vec2::new(world_from.x - center.x, world_from.y - center.y).rotate(-transform.rotation);
        let sx = if transform.scale.x.is_finite() && transform.scale.x.abs() > 1e-6 {
            transform.scale.x
        } else {
            transform.scale.x = 1.0;
            1.0
        };
        let sy = if transform.scale.y.is_finite() && transform.scale.y.abs() > 1e-6 {
            transform.scale.y
        } else {
            transform.scale.y = 1.0;
            1.0
        };
        let local_half = Vec2::new(half_from.x / sx, half_from.y / sy);
        let new_size = Vec2::new((local_half.x * 2.0).abs(), (local_half.y * 2.0).abs());
        let pivot = Vec2::new(new_size.x * 0.5, new_size.y * 0.5);
        self.from = Vec2::new(pivot.x + local_half.x, pivot.y + local_half.y);
        self.to = Vec2::new(pivot.x - local_half.x, pivot.y - local_half.y);
        transform.translation = Vec2::new(center.x - pivot.x, center.y - pivot.y);
    }

    pub fn set_stroke_width(&mut self, width: f32) {
        if width.is_finite() {
            self.stroke_width = width.clamp(0.0, MAX_STROKE_WIDTH);
        }
    }

    pub fn set_dash_length(&mut self, length: f32) {
        if length.is_finite() {
            self.stroke_dash_length = length.clamp(MIN_DASH_EXTENT, MAX_DASH_EXTENT);
        }
    }

    pub fn set_dash_gap(&mut self, gap: f32) {
        if gap.is_finite() {
            self.stroke_dash_gap = gap.clamp(MIN_DASH_EXTENT, MAX_DASH_EXTENT);
        }
    }

    pub fn set_arrow_size_ratio(&mut self, ratio: f32) {
        if ratio.is_finite() {
            self.arrow_size_ratio =
                ratio.clamp(Self::MIN_ARROW_SIZE_RATIO, Self::MAX_ARROW_SIZE_RATIO);
        }
    }
}

/// Inline style override covering a UTF-8 byte range `start..end` within [`Text::content`].
///
/// Only non-`None` fields override the base style on [`Text`].
#[derive(Clone, Debug, PartialEq)]
pub struct TextSpan {
    pub start: usize,
    pub end: usize,
    pub color: Option<Rgba>,
    pub weight: Option<f32>,
    pub italic: Option<bool>,
    pub strikethrough: Option<bool>,
}

impl TextSpan {
    fn style_only(&self) -> Self {
        Self {
            start: 0,
            end: 0,
            color: self.color,
            weight: self.weight,
            italic: self.italic,
            strikethrough: self.strikethrough,
        }
    }

    fn is_empty_style(&self) -> bool {
        self.color.is_none()
            && self.weight.is_none()
            && self.italic.is_none()
            && self.strikethrough.is_none()
    }

    fn same_style(&self, other: &Self) -> bool {
        self.color == other.color
            && opt_f32_eq(self.weight, other.weight)
            && self.italic == other.italic
            && self.strikethrough == other.strikethrough
    }
}

/// Resolved inline style run covering a contiguous UTF-8 byte range `start..end`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextRunStyle {
    pub start: usize,
    pub end: usize,
    pub color: Rgba,
    pub weight: f32,
    pub italic: bool,
    pub strikethrough: bool,
}

fn opt_f32_eq(a: Option<f32>, b: Option<f32>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-4,
        (None, None) => true,
        _ => false,
    }
}

fn floor_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn ceil_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

/// Editable text box. `content` is shared so undo stores another `Arc`, not a copy of the string.
///
/// `width` and `height` are the local box before transform scale. Height grows
/// to fit hard line breaks and never shrinks on its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub content: Arc<str>,
    pub width: f32,
    pub height: f32,
    pub font_family: Option<Arc<str>>,
    pub font_size: f32,
    pub line_height: f32,
    pub color: Rgba,
    pub fill: Rgba,
    pub stroke: Rgba,
    pub stroke_width: f32,
    pub border_dashed: bool,
    pub border_dash_length: f32,
    pub border_dash_gap: f32,
    pub corner_radius: f32,
    pub padding: f32,
    /// 400 is regular, 500 is medium, 700 is bold.
    pub weight: f32,
    pub italic: bool,
    pub strikethrough: bool,
    pub align: TextAlign,
    /// Non-overlapping, sorted inline formatting overrides in UTF-8 byte offsets.
    pub spans: Vec<TextSpan>,
}

impl Text {
    pub const DEFAULT_WIDTH: f32 = 150.0;
    pub const DEFAULT_HEIGHT: f32 = 50.0;
    pub const DEFAULT_FONT_SIZE: f32 = 24.0;
    pub const DEFAULT_LINE_HEIGHT: f32 = 30.0;

    /// A box with the legacy default typography: medium weight, transparent chrome, 2px padding.
    pub fn new(content: impl AsRef<str>) -> Self {
        let mut text = Self {
            content: Arc::from(content.as_ref()),
            width: Self::DEFAULT_WIDTH,
            height: Self::DEFAULT_HEIGHT,
            font_family: None,
            font_size: Self::DEFAULT_FONT_SIZE,
            line_height: Self::DEFAULT_LINE_HEIGHT,
            color: Rgba::BLACK,
            fill: Rgba::TRANSPARENT,
            stroke: Rgba::TRANSPARENT,
            stroke_width: 0.0,
            border_dashed: false,
            border_dash_length: 6.0,
            border_dash_gap: 6.0,
            corner_radius: 0.0,
            padding: 2.0,
            weight: 500.0,
            italic: false,
            strikethrough: false,
            align: TextAlign::Left,
            spans: Vec::new(),
        };
        text.ensure_height_for_content();
        text
    }

    /// Height that fits `line_count` hard line breaks, padding included.
    pub fn height_for_lines(line_count: usize, line_height: f32, padding: f32) -> f32 {
        let line_count = line_count.max(1) as f32;
        let vertical_padding = padding.max(0.0) * 1.2;
        (line_count * line_height.max(0.0) + vertical_padding).max(8.0)
    }

    /// Shrinks or grows the box so it tightly wraps hard lines.
    ///
    /// `max_line_width` is the widest shaped line in world units, before padding.
    /// Width adds the same horizontal padding the canvas uses for wrapping, plus
    /// 2px of slack so a fitted line does not soft-wrap. Height follows
    /// [`Self::height_for_lines`] and may shrink a box the user made taller.
    /// Empty `content` is one placeholder line (`"Text"`).
    pub fn fit_bounds(&mut self, max_line_width: f32) {
        let line_count = if self.content.is_empty() {
            1
        } else {
            self.content.split('\n').count().max(1)
        };
        let horizontal_padding = self.padding.max(0.0) * 2.0;
        self.width =
            (max_line_width.max(0.0).ceil() + 2.0 + horizontal_padding).max(MIN_FRAME_EXTENT);
        self.height = Self::height_for_lines(line_count, self.line_height, self.padding);
    }

    /// Grows `height` when hard `\n` lines no longer fit. A taller box stays tall.
    pub fn ensure_height_for_content(&mut self) {
        let line_count = if self.content.is_empty() {
            1
        } else {
            self.content.split('\n').count().max(1)
        };
        let needed = Self::height_for_lines(line_count, self.line_height, self.padding);
        if needed > self.height {
            self.height = needed;
        }
    }

    pub fn set_content(&mut self, content: impl AsRef<str>) {
        self.content = Arc::from(content.as_ref());
        self.normalize_spans();
        self.ensure_height_for_content();
    }

    /// Replaces `range` (UTF-8 byte offsets) with `replacement`, adjusting inline spans in lockstep.
    ///
    /// Inserted text inherits the inline style at the insertion point (or just before the caret).
    pub fn splice_content(&mut self, range: Range<usize>, replacement: &str) {
        let start = floor_char_boundary(&self.content, range.start);
        let end = ceil_char_boundary(&self.content, range.end).max(start);
        let inherited = if start < end {
            self.span_style_at(start)
        } else if start > 0 {
            self.span_style_before(start)
        } else {
            self.span_style_at(0)
        };
        let delta = replacement.len() as isize - (end - start) as isize;
        let mut next_spans = Vec::with_capacity(self.spans.len() + 2);
        for span in &self.spans {
            if span.end <= start {
                next_spans.push(span.clone());
            } else if span.start >= end {
                next_spans.push(TextSpan {
                    start: (span.start as isize + delta) as usize,
                    end: (span.end as isize + delta) as usize,
                    ..*span
                });
            } else {
                if span.start < start {
                    next_spans.push(TextSpan {
                        start: span.start,
                        end: start,
                        ..*span
                    });
                }
                if span.end > end {
                    next_spans.push(TextSpan {
                        start: (end as isize + delta) as usize,
                        end: (span.end as isize + delta) as usize,
                        ..*span
                    });
                }
            }
        }
        if !replacement.is_empty() && !inherited.is_empty_style() {
            next_spans.push(TextSpan {
                start,
                end: start + replacement.len(),
                ..inherited
            });
        }
        let mut next =
            String::with_capacity(self.content.len() - (end - start) + replacement.len());
        next.push_str(&self.content[..start]);
        next.push_str(replacement);
        next.push_str(&self.content[end..]);
        self.content = Arc::from(next);
        self.spans = next_spans;
        self.normalize_spans();
        self.ensure_height_for_content();
    }

    fn span_style_at(&self, offset: usize) -> TextSpan {
        self.spans
            .iter()
            .rev()
            .find(|span| span.start <= offset && offset < span.end)
            .map(TextSpan::style_only)
            .unwrap_or_else(empty_text_span)
    }

    fn span_style_before(&self, offset: usize) -> TextSpan {
        self.spans
            .iter()
            .rev()
            .find(|span| span.start < offset && offset <= span.end)
            .map(TextSpan::style_only)
            .unwrap_or_else(empty_text_span)
    }

    /// Normalizes `spans`: clamps to UTF-8 char boundaries, resolves overlaps, strips
    /// overrides equal to the base style, and merges adjacent spans with identical styles.
    pub fn normalize_spans(&mut self) {
        let len = self.content.len();
        if len == 0 || self.spans.is_empty() {
            self.spans.clear();
            return;
        }
        let clamped: Vec<TextSpan> = self
            .spans
            .iter()
            .filter_map(|span| {
                let start = floor_char_boundary(&self.content, span.start);
                let end = ceil_char_boundary(&self.content, span.end).max(start);
                (start < end).then_some(TextSpan {
                    start,
                    end,
                    ..*span
                })
            })
            .collect();
        if clamped.is_empty() {
            self.spans.clear();
            return;
        }
        let mut cuts = Vec::with_capacity(clamped.len() * 2 + 2);
        cuts.push(0);
        cuts.push(len);
        for span in &clamped {
            cuts.push(span.start);
            cuts.push(span.end);
        }
        cuts.sort_unstable();
        cuts.dedup();

        let mut normalized: Vec<TextSpan> = Vec::new();
        for pair in cuts.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if a >= b {
                continue;
            }
            let mut merged = empty_text_span();
            for span in &clamped {
                if span.start <= a && b <= span.end {
                    if span.color.is_some() {
                        merged.color = span.color;
                    }
                    if span.weight.is_some() {
                        merged.weight = span.weight;
                    }
                    if span.italic.is_some() {
                        merged.italic = span.italic;
                    }
                    if span.strikethrough.is_some() {
                        merged.strikethrough = span.strikethrough;
                    }
                }
            }
            if merged.color == Some(self.color) {
                merged.color = None;
            }
            if merged
                .weight
                .is_some_and(|w| (w - self.weight).abs() < 1e-4)
            {
                merged.weight = None;
            }
            if merged.italic == Some(self.italic) {
                merged.italic = None;
            }
            if merged.strikethrough == Some(self.strikethrough) {
                merged.strikethrough = None;
            }
            if merged.is_empty_style() {
                continue;
            }
            merged.start = a;
            merged.end = b;
            if let Some(last) = normalized.last_mut()
                && last.end == a
                && last.same_style(&merged)
            {
                last.end = b;
            } else {
                normalized.push(merged);
            }
        }
        self.spans = normalized;
    }

    fn mutate_range_spans(&mut self, range: Range<usize>, mut apply: impl FnMut(&mut TextSpan)) {
        let len = self.content.len();
        let start = floor_char_boundary(&self.content, range.start);
        let end = ceil_char_boundary(&self.content, range.end).max(start);
        if start >= end || len == 0 {
            return;
        }
        self.normalize_spans();
        let mut cuts = Vec::with_capacity(self.spans.len() * 2 + 4);
        cuts.push(0);
        cuts.push(start);
        cuts.push(end);
        cuts.push(len);
        for span in &self.spans {
            cuts.push(span.start);
            cuts.push(span.end);
        }
        cuts.sort_unstable();
        cuts.dedup();

        let mut next = Vec::with_capacity(cuts.len());
        for pair in cuts.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if a >= b {
                continue;
            }
            let mut span = self
                .spans
                .iter()
                .find(|s| s.start <= a && b <= s.end)
                .map(TextSpan::style_only)
                .unwrap_or_else(empty_text_span);
            span.start = a;
            span.end = b;
            if a >= start && b <= end {
                apply(&mut span);
            }
            if !span.is_empty_style() {
                next.push(span);
            }
        }
        self.spans = next;
        self.normalize_spans();
    }

    /// Sets the text color on a byte range, promoting to the base color if covering the full text.
    pub fn set_range_color(&mut self, range: Range<usize>, color: Rgba) {
        let start = floor_char_boundary(&self.content, range.start);
        let end = ceil_char_boundary(&self.content, range.end).max(start);
        if start == 0 && end == self.content.len() && !self.content.is_empty() {
            self.set_all_color(color);
            return;
        }
        self.mutate_range_spans(start..end, |span| span.color = Some(color));
    }

    /// Sets the font weight on a byte range, promoting to the base weight if covering the full text.
    pub fn set_range_weight(&mut self, range: Range<usize>, weight: f32) {
        let start = floor_char_boundary(&self.content, range.start);
        let end = ceil_char_boundary(&self.content, range.end).max(start);
        if start == 0 && end == self.content.len() && !self.content.is_empty() {
            self.set_all_weight(weight);
            return;
        }
        self.mutate_range_spans(start..end, |span| span.weight = Some(weight));
    }

    /// Sets italic on a byte range, promoting to the base italic flag if covering the full text.
    pub fn set_range_italic(&mut self, range: Range<usize>, italic: bool) {
        let start = floor_char_boundary(&self.content, range.start);
        let end = ceil_char_boundary(&self.content, range.end).max(start);
        if start == 0 && end == self.content.len() && !self.content.is_empty() {
            self.set_all_italic(italic);
            return;
        }
        self.mutate_range_spans(start..end, |span| span.italic = Some(italic));
    }

    /// Sets strikethrough on a byte range, promoting to the base flag if covering the full text.
    pub fn set_range_strikethrough(&mut self, range: Range<usize>, strikethrough: bool) {
        let start = floor_char_boundary(&self.content, range.start);
        let end = ceil_char_boundary(&self.content, range.end).max(start);
        if start == 0 && end == self.content.len() && !self.content.is_empty() {
            self.set_all_strikethrough(strikethrough);
            return;
        }
        self.mutate_range_spans(start..end, |span| span.strikethrough = Some(strikethrough));
    }

    /// Updates the base text color and clears per-range color overrides.
    pub fn set_all_color(&mut self, color: Rgba) {
        self.color = color;
        for span in &mut self.spans {
            span.color = None;
        }
        self.normalize_spans();
    }

    /// Updates the base font weight and clears per-range weight overrides.
    pub fn set_all_weight(&mut self, weight: f32) {
        self.weight = weight;
        for span in &mut self.spans {
            span.weight = None;
        }
        self.normalize_spans();
    }

    /// Updates the base italic flag and clears per-range italic overrides.
    pub fn set_all_italic(&mut self, italic: bool) {
        self.italic = italic;
        for span in &mut self.spans {
            span.italic = None;
        }
        self.normalize_spans();
    }

    /// Updates the base strikethrough flag and clears per-range strikethrough overrides.
    pub fn set_all_strikethrough(&mut self, strikethrough: bool) {
        self.strikethrough = strikethrough;
        for span in &mut self.spans {
            span.strikethrough = None;
        }
        self.normalize_spans();
    }

    /// Returns contiguous styled runs covering `0..self.content.len()`.
    pub fn resolved_runs(&self) -> Vec<TextRunStyle> {
        let len = self.content.len();
        if len == 0 {
            return Vec::new();
        }
        if self.spans.is_empty() {
            return vec![TextRunStyle {
                start: 0,
                end: len,
                color: self.color,
                weight: self.weight,
                italic: self.italic,
                strikethrough: self.strikethrough,
            }];
        }
        let mut runs = Vec::with_capacity(self.spans.len() * 2 + 1);
        let mut cursor = 0usize;
        for span in &self.spans {
            let start = floor_char_boundary(&self.content, span.start).max(cursor);
            let end = ceil_char_boundary(&self.content, span.end).max(start);
            if start >= end {
                continue;
            }
            if start > cursor {
                runs.push(TextRunStyle {
                    start: cursor,
                    end: start,
                    color: self.color,
                    weight: self.weight,
                    italic: self.italic,
                    strikethrough: self.strikethrough,
                });
            }
            runs.push(TextRunStyle {
                start,
                end,
                color: span.color.unwrap_or(self.color),
                weight: span.weight.unwrap_or(self.weight),
                italic: span.italic.unwrap_or(self.italic),
                strikethrough: span.strikethrough.unwrap_or(self.strikethrough),
            });
            cursor = end;
        }
        if cursor < len {
            runs.push(TextRunStyle {
                start: cursor,
                end: len,
                color: self.color,
                weight: self.weight,
                italic: self.italic,
                strikethrough: self.strikethrough,
            });
        }
        runs
    }

    /// Resolved color at the start of `range`, falling back to `self.color`.
    pub fn range_color(&self, range: Range<usize>) -> Rgba {
        let offset = floor_char_boundary(&self.content, range.start);
        self.resolved_runs()
            .into_iter()
            .find(|run| run.start <= offset && offset < run.end)
            .map(|run| run.color)
            .unwrap_or(self.color)
    }

    fn range_all(&self, range: Range<usize>, pred: impl Fn(&TextRunStyle) -> bool) -> bool {
        let start = floor_char_boundary(&self.content, range.start);
        let end = ceil_char_boundary(&self.content, range.end).max(start);
        if start >= end {
            return false;
        }
        let mut matched = false;
        for run in self.resolved_runs() {
            if run.end <= start || run.start >= end {
                continue;
            }
            matched = true;
            if !pred(&run) {
                return false;
            }
        }
        matched
    }

    /// True iff `range` is non-empty and every character in `range` is bold (`weight >= 650.0`).
    pub fn range_is_bold(&self, range: Range<usize>) -> bool {
        self.range_all(range, |run| run.weight >= 650.0)
    }

    /// True iff `range` is non-empty and every character in `range` is italic.
    pub fn range_is_italic(&self, range: Range<usize>) -> bool {
        self.range_all(range, |run| run.italic)
    }

    /// True iff `range` is non-empty and every character in `range` has strikethrough.
    pub fn range_is_strikethrough(&self, range: Range<usize>) -> bool {
        self.range_all(range, |run| run.strikethrough)
    }

    /// Keeps the current line-height ratio while changing the font size.
    pub fn set_font_size(&mut self, font_size: f32) {
        let ratio = if self.font_size > 0.0 {
            self.line_height / self.font_size
        } else {
            Self::DEFAULT_LINE_HEIGHT / Self::DEFAULT_FONT_SIZE
        };
        self.font_size = font_size.clamp(6.0, 1024.0);
        self.line_height = (self.font_size * ratio).clamp(1.0, 2048.0);
        self.ensure_height_for_content();
    }
}

fn empty_text_span() -> TextSpan {
    TextSpan {
        start: 0,
        end: 0,
        color: None,
        weight: None,
        italic: None,
        strikethrough: None,
    }
}

const MIN_FRAME_EXTENT: f32 = 8.0;
pub(crate) const MIN_FONT_SIZE: f32 = 6.0;
pub(crate) const MAX_FONT_SIZE: f32 = 1024.0;
pub(crate) const MIN_LINE_HEIGHT: f32 = 1.0;
pub(crate) const MAX_LINE_HEIGHT: f32 = 2048.0;
pub(crate) const MAX_TEXT_PADDING: f32 = 256.0;
pub(crate) const MAX_CORNER_RADIUS: f32 = 512.0;
const MAX_STROKE_WIDTH: f32 = 255.0;
const MIN_DASH_EXTENT: f32 = 1.0;
const MAX_DASH_EXTENT: f32 = 256.0;

/// How a canvas object responds to interactive resize handles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeMode {
    /// Resizing updates `Transform2D::scale` directly (e.g., `VectorPath`, `Image`).
    TransformScale,
    /// Resizing updates the payload's frame `(width, height)` in world units and
    /// normalizes `Transform2D::scale` to unit magnitude so inner content layout
    /// (text wrapping, auto-grow, UI controls) stays in true world units without
    /// scaling authored content metrics unless `Ctrl` is held.
    FrameBounds,
}

fn scale_border_style(
    stroke_width: &mut f32,
    border_dashed: bool,
    dash_length: &mut f32,
    dash_gap: &mut f32,
    factor: f32,
) {
    *stroke_width = (*stroke_width * factor).clamp(0.0, MAX_STROKE_WIDTH);
    if border_dashed {
        *dash_length = (*dash_length * factor).clamp(MIN_DASH_EXTENT, MAX_DASH_EXTENT);
        *dash_gap = (*dash_gap * factor).clamp(MIN_DASH_EXTENT, MAX_DASH_EXTENT);
    }
}

/// Kind-specific data addressed by [`crate::PayloadId`].
#[derive(Clone, Debug, PartialEq)]
pub enum Payload {
    Path(VectorPath),
    Image(Image),
    Svg(Svg),
    Text(Text),
    CodeBlock(crate::data::CodeBlock),
    Markdown(crate::data::Markdown),
    Bookmark(crate::data::Bookmark),
    TodoList(crate::data::TodoList),
    ScheduledTasks(crate::data::ScheduledTasks),
    CopyFiles(crate::data::CopyFiles),
    AsciiArtboard(crate::data::AsciiArtboard),
    ComicGrid(crate::data::ComicGrid),
    Frame(crate::data::Frame),
    Draw(Draw),
    Line(Line),
    Node(crate::data::NodePayload),
}

impl Payload {
    pub fn size(&self) -> Vec2 {
        match self {
            Payload::Path(path) => path.size(),
            Payload::Image(image) => Vec2::new(image.width, image.height),
            Payload::Svg(svg) => Vec2::new(svg.width, svg.height),
            Payload::Text(text) => Vec2::new(text.width, text.height),
            Payload::CodeBlock(code) => Vec2::new(code.width, code.height),
            Payload::Markdown(md) => Vec2::new(md.width, md.height),
            Payload::Bookmark(bm) => Vec2::new(bm.width, bm.height),
            Payload::TodoList(todo) => Vec2::new(todo.width, todo.height),
            Payload::ScheduledTasks(grid) => Vec2::new(grid.width, grid.height),
            Payload::CopyFiles(cf) => Vec2::new(cf.width, cf.height),
            Payload::AsciiArtboard(ascii) => ascii.size(),
            Payload::ComicGrid(grid) => grid.size(),
            Payload::Frame(frame) => Vec2::new(frame.width, frame.height),
            Payload::Draw(draw) => Vec2::new(draw.size.x.max(1.0), draw.size.y.max(1.0)),
            Payload::Line(line) => line.size(),
            Payload::Node(node) => Vec2::new(node.width, node.height),
        }
    }

    pub fn asset_id(&self) -> Option<AssetId> {
        match self {
            Payload::Path(_)
            | Payload::Text(_)
            | Payload::CodeBlock(_)
            | Payload::Markdown(_)
            | Payload::Bookmark(_)
            | Payload::TodoList(_)
            | Payload::ScheduledTasks(_)
            | Payload::CopyFiles(_)
            | Payload::AsciiArtboard(_)
            | Payload::ComicGrid(_)
            | Payload::Frame(_)
            | Payload::Draw(_)
            | Payload::Line(_)
            | Payload::Node(_) => None,
            Payload::Image(image) => Some(image.asset),
            Payload::Svg(svg) => Some(svg.asset),
        }
    }

    /// Visits every [`AssetId`] referenced by this payload (may repeat if shared across panels).
    pub fn for_each_asset(&self, f: &mut impl FnMut(AssetId)) {
        match self {
            Payload::Image(image) => f(image.asset),
            Payload::Svg(svg) => f(svg.asset),
            Payload::ComicGrid(grid) => grid.for_each_asset(f),
            Payload::Frame(_)
            | Payload::Path(_)
            | Payload::Text(_)
            | Payload::CodeBlock(_)
            | Payload::Markdown(_)
            | Payload::Bookmark(_)
            | Payload::TodoList(_)
            | Payload::ScheduledTasks(_)
            | Payload::CopyFiles(_)
            | Payload::AsciiArtboard(_)
            | Payload::Draw(_)
            | Payload::Line(_)
            | Payload::Node(_) => {}
        }
    }

    /// Declares whether resizing mutates `Transform2D::scale` or payload frame bounds.
    pub fn resize_mode(&self) -> ResizeMode {
        match self {
            Payload::Path(_)
            | Payload::Image(_)
            | Payload::Svg(_)
            | Payload::Draw(_)
            | Payload::Line(_) => ResizeMode::TransformScale,
            Payload::Text(_)
            | Payload::CodeBlock(_)
            | Payload::Markdown(_)
            | Payload::Bookmark(_)
            | Payload::TodoList(_)
            | Payload::ScheduledTasks(_)
            | Payload::CopyFiles(_)
            | Payload::AsciiArtboard(_)
            | Payload::ComicGrid(_)
            | Payload::Frame(_)
            | Payload::Node(_) => ResizeMode::FrameBounds,
        }
    }

    /// Whether this object kind exposes interactive corner/edge resize handles.
    pub fn supports_resize(&self) -> bool {
        !matches!(self, Payload::Bookmark(_))
    }

    /// Whether this object kind currently supports interactive rotation.
    ///
    /// `Text`, `CodeBlock`, `Markdown`, `Bookmark`, `TodoList`, `ScheduledTasks`,
    /// `AsciiArtboard`, `ComicGrid`, and `Node` rotation is locked.
    pub fn supports_rotation(&self) -> bool {
        match self {
            Payload::Path(_)
            | Payload::Image(_)
            | Payload::Svg(_)
            | Payload::Draw(_)
            | Payload::Line(_) => true,
            Payload::Text(_)
            | Payload::CodeBlock(_)
            | Payload::Markdown(_)
            | Payload::Bookmark(_)
            | Payload::TodoList(_)
            | Payload::ScheduledTasks(_)
            | Payload::CopyFiles(_)
            | Payload::AsciiArtboard(_)
            | Payload::ComicGrid(_)
            | Payload::Frame(_)
            | Payload::Node(_) => false,
        }
    }

    /// Updates the local frame dimensions for [`ResizeMode::FrameBounds`] objects.
    pub fn set_frame_size(&mut self, width: f32, height: f32) {
        match self {
            Payload::Text(text) => {
                text.width = width.max(MIN_FRAME_EXTENT);
                text.height = height.max(MIN_FRAME_EXTENT);
            }
            Payload::CodeBlock(code) => {
                code.width = width.max(crate::data::CodeBlock::MIN_WIDTH);
                code.height = height.max(crate::data::CodeBlock::MIN_HEIGHT);
            }
            Payload::Markdown(md) => {
                md.width = width.max(crate::data::Markdown::MIN_WIDTH);
                md.height = height.max(crate::data::Markdown::MIN_HEIGHT);
            }
            Payload::Bookmark(bm) => {
                bm.width = width.max(crate::data::Bookmark::MIN_WIDTH);
                bm.height = height.max(crate::data::Bookmark::MIN_HEIGHT);
            }
            Payload::TodoList(todo) => todo.set_frame_size(width, height),
            Payload::ScheduledTasks(grid) => grid.set_frame_size(width, height),
            Payload::CopyFiles(cf) => cf.set_frame_size(width, height),
            Payload::AsciiArtboard(ascii) => ascii.set_frame_size(width, height),
            Payload::ComicGrid(grid) => grid.set_frame_size(width, height),
            Payload::Frame(frame) => frame.set_frame_size(width, height),
            Payload::Node(node) => node.set_frame_size(width, height),
            Payload::Path(_)
            | Payload::Image(_)
            | Payload::Svg(_)
            | Payload::Draw(_)
            | Payload::Line(_) => {}
        }
    }

    /// Proportionally scales authored content and border/corner style parameters.
    ///
    /// Called only while `Ctrl` is held during an interactive scale drag.
    pub fn scale_parameters(&mut self, factor: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        match self {
            Payload::Path(path) => {
                if path.has_roundable_corners() && path.corner_radius > 0.0 {
                    path.corner_radius =
                        (path.corner_radius * factor).clamp(0.0, MAX_CORNER_RADIUS);
                }
                scale_border_style(
                    &mut path.stroke_width,
                    path.border_dashed,
                    &mut path.border_dash_length,
                    &mut path.border_dash_gap,
                    factor,
                );
            }
            Payload::Text(text) => {
                let line_ratio = if text.font_size > 0.0 {
                    text.line_height / text.font_size
                } else {
                    Text::DEFAULT_LINE_HEIGHT / Text::DEFAULT_FONT_SIZE
                };
                text.font_size = (text.font_size * factor).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
                text.line_height =
                    (text.font_size * line_ratio).clamp(MIN_LINE_HEIGHT, MAX_LINE_HEIGHT);
                text.padding = (text.padding * factor).clamp(0.0, MAX_TEXT_PADDING);
                text.corner_radius = (text.corner_radius * factor).clamp(0.0, MAX_CORNER_RADIUS);
                scale_border_style(
                    &mut text.stroke_width,
                    text.border_dashed,
                    &mut text.border_dash_length,
                    &mut text.border_dash_gap,
                    factor,
                );
            }
            Payload::CodeBlock(code) => code.scale_metrics(factor),
            Payload::Markdown(md) => md.scale_metrics(factor),
            Payload::Bookmark(bm) => bm.scale_metrics(factor),
            Payload::TodoList(todo) => todo.scale_metrics(factor),
            Payload::ScheduledTasks(grid) => grid.scale_metrics(factor),
            Payload::CopyFiles(cf) => cf.scale_metrics(factor),
            Payload::AsciiArtboard(ascii) => ascii.scale_metrics(factor),
            Payload::ComicGrid(grid) => grid.scale_metrics(factor),
            Payload::Frame(frame) => frame.scale_metrics(factor),
            Payload::Node(node) => node.scale_metrics(factor),
            Payload::Draw(draw) => {
                scale_border_style(
                    &mut draw.default_width,
                    draw.default_dashed,
                    &mut draw.default_dash_length,
                    &mut draw.default_dash_gap,
                    factor,
                );
                for stroke in &mut draw.strokes {
                    scale_border_style(
                        &mut stroke.width,
                        stroke.dashed,
                        &mut stroke.dash_length,
                        &mut stroke.dash_gap,
                        factor,
                    );
                }
            }
            Payload::Line(line) => {
                scale_border_style(
                    &mut line.stroke_width,
                    line.stroke_dashed,
                    &mut line.stroke_dash_length,
                    &mut line.stroke_dash_gap,
                    factor,
                );
            }
            Payload::Image(_) | Payload::Svg(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-4, "{a} != {b}");
    }

    #[test]
    fn text_fit_bounds_wraps_the_measured_line_and_can_shrink() {
        let mut text = Text::new("Hi\nWorld");
        text.width = 400.0;
        text.height = 200.0;
        text.fit_bounds(72.0);
        near(text.width, 72.0_f32.ceil() + 2.0 + text.padding * 2.0);
        near(
            text.height,
            Text::height_for_lines(2, text.line_height, text.padding),
        );
        assert!(text.height < 200.0);
    }

    #[test]
    fn empty_text_fit_bounds_is_one_line() {
        let mut text = Text::new("");
        text.width = 400.0;
        text.height = 200.0;
        text.fit_bounds(40.0);
        near(text.width, 40.0_f32.ceil() + 2.0 + text.padding * 2.0);
        near(
            text.height,
            Text::height_for_lines(1, text.line_height, text.padding),
        );
    }

    #[test]
    fn sharp_rectangle_is_four_corners() {
        let path = VectorPath::rectangle(30.0, 20.0, 0.0);
        assert!(path.closed);
        assert_eq!(path.points.len(), 4);
        assert!(
            path.points
                .iter()
                .all(|point| point.handle_in.is_none() && point.handle_out.is_none())
        );
        let size = path.size();
        near(size.x, 30.0);
        near(size.y, 20.0);
        assert_eq!(path.points[0].anchor, Vec2::new(0.0, 0.0));
        assert_eq!(path.points[2].anchor, Vec2::new(30.0, 20.0));
    }

    #[test]
    fn rounded_rectangle_resolves_quarter_circles_inside_the_box() {
        let path = VectorPath::rectangle(40.0, 20.0, 100.0);
        assert!(path.closed);
        assert_eq!(path.points.len(), 4);
        near(path.corner_radius, 100.0);
        assert!(path.has_roundable_corners());
        let resolved = path.resolved_points(Vec2::new(1.0, 1.0));
        assert!(resolved.len() > 4);
        assert!(
            resolved
                .iter()
                .any(|point| point.handle_in.is_some() || point.handle_out.is_some())
        );
        let size = path.size();
        near(size.x, 40.0);
        near(size.y, 20.0);
        for point in resolved.iter().flat_map(|point| point.samples()) {
            assert!(point.x >= -1e-4 && point.x <= 40.0 + 1e-4);
            assert!(point.y >= -1e-4 && point.y <= 20.0 + 1e-4);
        }
    }

    #[test]
    fn resolved_points_keeps_circular_corners_under_non_uniform_scale() {
        let path = VectorPath::rectangle(100.0, 100.0, 20.0);
        let resolved = path.resolved_points(Vec2::new(3.0, 1.0));
        assert_eq!(resolved.len(), 8);
        let scaled: Vec<Vec2> = resolved
            .iter()
            .map(|pt| Vec2::new(pt.anchor.x * 3.0, pt.anchor.y * 1.0))
            .collect();
        near(scaled[0].x, 0.0);
        near(scaled[0].y, 20.0);
        near(scaled[1].x, 20.0);
        near(scaled[1].y, 0.0);
        near(scaled[2].x, 280.0);
        near(scaled[2].y, 0.0);
        near(scaled[3].x, 300.0);
        near(scaled[3].y, 20.0);
    }

    #[test]
    fn ellipse_has_no_roundable_corners_and_ignores_corner_radius() {
        let mut path = VectorPath::ellipse(40.0, 20.0);
        path.corner_radius = 12.0;
        assert!(!path.has_roundable_corners());
        assert_eq!(
            path.resolved_points(Vec2::new(1.0, 1.0)).as_ref(),
            &path.points
        );
    }

    #[test]
    fn polygon_and_mixed_paths_only_round_sharp_straight_corners() {
        let mut hex = VectorPath::polygon(6, 40.0, 40.0);
        assert_eq!(hex.sharp_corners(), vec![0, 1, 2, 3, 4, 5]);
        hex.corner_radius = 4.0;
        assert_eq!(hex.resolved_points(Vec2::new(1.0, 1.0)).len(), 12);

        let mut poly = VectorPath::try_new(
            vec![
                PathPoint::corner(Vec2::new(0.0, 20.0)),
                PathPoint::corner(Vec2::ZERO),
                PathPoint::corner(Vec2::new(20.0, 0.0)),
            ],
            false,
        )
        .unwrap();
        assert_eq!(poly.sharp_corners(), vec![1]);
        poly.corner_radius = 5.0;
        assert_eq!(poly.resolved_points(Vec2::new(1.0, 1.0)).len(), 4);

        let mut mixed = VectorPath::try_new(
            vec![
                PathPoint {
                    anchor: Vec2::new(0.0, 40.0),
                    handle_in: None,
                    handle_out: Some(Vec2::new(0.0, -10.0)),
                },
                PathPoint::corner(Vec2::ZERO),
                PathPoint::corner(Vec2::new(40.0, 0.0)),
                PathPoint::corner(Vec2::new(40.0, 40.0)),
            ],
            true,
        )
        .unwrap();
        // Vertex 0 has handle_out, vertex 1 has prev.handle_out != None, vertex 3 has next=0.handle_in=None & prev=2.handle_out=None
        assert_eq!(mixed.sharp_corners(), vec![2, 3]);
        mixed.corner_radius = 6.0;
        let resolved = mixed.resolved_points(Vec2::new(1.0, 1.0));
        assert_eq!(resolved[0].handle_out, Some(Vec2::new(0.0, -10.0)));
        assert_eq!(resolved.len(), 6);
    }

    #[test]
    fn ellipse_uses_four_cubic_midpoints() {
        let path = VectorPath::ellipse(20.0, 10.0);
        assert!(path.closed);
        assert_eq!(path.points.len(), 4);
        assert!(
            path.points
                .iter()
                .all(|point| point.handle_in.is_some() && point.handle_out.is_some())
        );
        let right = path
            .points
            .iter()
            .find(|point| (point.anchor.x - 20.0).abs() < 1e-4)
            .unwrap();
        near(right.anchor.y, 5.0);
        let size = path.size();
        near(size.x, 20.0);
        near(size.y, 10.0);
    }

    #[test]
    fn polygon_clamps_sides_and_fills_the_box() {
        let hex = VectorPath::polygon(6, 30.0, 18.0);
        assert!(hex.closed);
        assert_eq!(hex.points.len(), 6);
        assert!(hex.points.iter().all(|point| point.handle_in.is_none()));
        let size = hex.size();
        near(size.x, 30.0);
        near(size.y, 18.0);
        assert_eq!(VectorPath::polygon(1, 10.0, 10.0).points.len(), 3);
        assert_eq!(VectorPath::polygon(200, 10.0, 10.0).points.len(), 64);
    }

    #[test]
    fn size_includes_handle_endpoints_and_short_paths_are_rejected() {
        let path = VectorPath::from_parts(
            vec![
                PathPoint {
                    anchor: Vec2::new(2.0, 2.0),
                    handle_in: Some(Vec2::new(-5.0, 0.0)),
                    handle_out: None,
                },
                PathPoint::corner(Vec2::new(4.0, 3.0)),
            ],
            false,
        );
        let size = path.size();
        near(size.x, 7.0);
        near(size.y, 1.0);
        assert!(VectorPath::try_new(vec![PathPoint::corner(Vec2::ZERO)], false).is_none());
    }

    #[test]
    fn shift_to_origin_moves_anchors_and_keeps_handle_offsets() {
        let mut path = VectorPath::try_new(
            vec![
                PathPoint {
                    anchor: Vec2::new(3.0, 4.0),
                    handle_out: Some(Vec2::new(1.0, -2.0)),
                    handle_in: None,
                },
                PathPoint::corner(Vec2::new(8.0, 6.0)),
            ],
            false,
        )
        .unwrap();
        let shift = path.shift_to_origin();
        near(shift.x, 3.0);
        near(shift.y, 2.0);
        near(path.points[0].anchor.x, 0.0);
        near(path.points[0].anchor.y, 2.0);
        assert_eq!(path.points[0].handle_out, Some(Vec2::new(1.0, -2.0)));
        near(path.bounds().min.x, 0.0);
        near(path.bounds().min.y, 0.0);
    }

    #[test]
    fn splitting_a_line_keeps_both_halves_straight() {
        let mut path = VectorPath::try_new(
            vec![
                PathPoint::corner(Vec2::ZERO),
                PathPoint::corner(Vec2::new(10.0, 0.0)),
            ],
            false,
        )
        .unwrap();
        assert!(path.split_segment(0, 0.5));
        assert_eq!(path.points.len(), 3);
        near(path.points[1].anchor.x, 5.0);
        near(path.points[1].anchor.y, 0.0);
        for point in &path.points {
            near(point.anchor.y, 0.0);
            if let Some(offset) = point.handle_in {
                near(offset.y, 0.0);
            }
            if let Some(offset) = point.handle_out {
                near(offset.y, 0.0);
            }
        }
    }

    #[test]
    fn corner_clears_handles_and_curve_adds_thirds() {
        let mut path = VectorPath::try_new(
            vec![
                PathPoint::corner(Vec2::ZERO),
                PathPoint {
                    anchor: Vec2::new(10.0, 0.0),
                    handle_in: Some(Vec2::new(-2.0, 1.0)),
                    handle_out: Some(Vec2::new(2.0, 1.0)),
                },
                PathPoint::corner(Vec2::new(10.0, 12.0)),
            ],
            false,
        )
        .unwrap();
        assert!(path.clear_handles(&[1]));
        assert!(path.points[1].handle_in.is_none());
        assert!(path.points[1].handle_out.is_none());
        assert!(path.curve_handles(&[1]));
        let incoming = path.points[1].handle_in.unwrap();
        let outgoing = path.points[1].handle_out.unwrap();
        near(incoming.x, (0.0 - 10.0) / 3.0);
        near(incoming.y, 0.0);
        near(outgoing.x, 0.0);
        near(outgoing.y, (12.0 - 0.0) / 3.0);
    }

    #[test]
    fn a_right_angle_rounds_into_two_points() {
        let mut path = VectorPath::try_new(
            vec![
                PathPoint::corner(Vec2::new(0.0, 40.0)),
                PathPoint::corner(Vec2::ZERO),
                PathPoint::corner(Vec2::new(40.0, 0.0)),
            ],
            false,
        )
        .unwrap();
        let selected = path.round_corners(&[1], 10.0).unwrap();
        assert_eq!(path.points.len(), 4);
        assert_eq!(selected, vec![1, 2]);
        near(path.points[1].anchor.x, 0.0);
        near(path.points[1].anchor.y, 10.0);
        near(path.points[2].anchor.x, 10.0);
        near(path.points[2].anchor.y, 0.0);
        assert!(path.points[1].handle_out.is_some());
        assert!(path.points[2].handle_in.is_some());
    }

    #[test]
    fn text_range_styles_split_merge_and_query() {
        let red = Rgba::new(1.0, 0.0, 0.0, 1.0);
        let blue = Rgba::new(0.0, 0.0, 1.0, 1.0);
        let mut text = Text::new("Hello World");
        text.set_range_color(0..5, red);
        text.set_range_weight(3..8, 700.0);
        text.set_range_italic(6..11, true);
        text.set_range_strikethrough(0..11, true);
        assert!(text.strikethrough);

        let runs = text.resolved_runs();
        assert_eq!(runs.len(), 5);
        assert_eq!(
            (runs[0].start, runs[0].end, runs[0].color, runs[0].weight),
            (0, 3, red, 500.0)
        );
        assert_eq!(
            (runs[1].start, runs[1].end, runs[1].color, runs[1].weight),
            (3, 5, red, 700.0)
        );
        assert_eq!(
            (runs[2].start, runs[2].end, runs[2].weight, runs[2].italic),
            (5, 6, 700.0, false)
        );
        assert_eq!(
            (runs[3].start, runs[3].end, runs[3].weight, runs[3].italic),
            (6, 8, 700.0, true)
        );

        assert_eq!(text.range_color(1..4), red);
        assert!(text.range_is_bold(3..8));
        assert!(!text.range_is_bold(2..5));
        assert!(text.range_is_italic(6..11));
        assert!(text.range_is_strikethrough(0..11));

        // Applying base color resets matching spans, while preserving unrelated overrides.
        text.set_range_color(0..5, Rgba::BLACK);
        assert_eq!(text.range_color(0..5), Rgba::BLACK);
        assert!(text.range_is_bold(3..5));

        // set_all_color clears all per-range colors without touching weight or italic.
        text.set_range_color(0..5, red);
        text.set_all_color(blue);
        assert_eq!(text.color, blue);
        assert!(text.spans.iter().all(|s| s.color.is_none()));
        assert!(text.range_is_bold(3..8));
        assert!(text.range_is_italic(6..11));
    }

    #[test]
    fn text_splice_preserves_inherits_and_shifts_utf8_spans() {
        let red = Rgba::new(1.0, 0.0, 0.0, 1.0);
        let green = Rgba::new(0.0, 1.0, 0.0, 1.0);
        let mut text = Text::new("สวัสดี world");
        let thai_end = "สวัสดี".len();
        let world_start = "สวัสดี ".len();
        text.set_range_color(0..thai_end, red);
        text.set_range_color(world_start..text.content.len(), green);

        // Insert inside Thai span (after "สวัสดี"): inherits red and shifts "world" right.
        text.splice_content(thai_end..thai_end, "!");
        assert_eq!(text.content.as_ref(), "สวัสดี! world");
        let bang_end = "สวัสดี!".len();
        assert_eq!(text.range_color(0..bang_end), red);
        let shifted_world_start = "สวัสดี! ".len();
        assert_eq!(
            text.range_color(shifted_world_start..text.content.len()),
            green
        );

        // Replace middle of green span: inherits green.
        text.splice_content(shifted_world_start + 1..shifted_world_start + 4, "XY");
        assert_eq!(text.content.as_ref(), "สวัสดี! wXYd");
        assert_eq!(
            text.range_color(shifted_world_start..text.content.len()),
            green
        );

        // Unaligned byte boundaries are clamped safely without panicking.
        text.set_range_italic(1..thai_end - 1, true);
        assert!(text.range_is_italic(0..thai_end));
    }
}
