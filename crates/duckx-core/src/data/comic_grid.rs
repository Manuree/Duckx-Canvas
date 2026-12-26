//! Comic / manga panel grid data model, cut-tree evaluator, and convex polygon geometry.
//!
//! Inspired by `comfyui_panels` `CutNode`: a panel is recursively split by slanted
//! seam lines (`vertical`, `angle_deg`, `t`), carving gutters along each seam.

use std::collections::HashSet;

use crate::AssetId;
use crate::data::Rgba;
use crate::math::Vec2;

/// 2D polygon in grid-local coordinates (CCW winding for convex panels).
pub type ComicPoly = Vec<(f32, f32)>;

/// One evaluated leaf panel in grid-local coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct EvaluatedComicLeaf {
    pub node_id: u32,
    pub polygon: ComicPoly,
    pub fill: Rgba,
    pub image_asset: Option<AssetId>,
    pub content_offset: (f32, f32),
    pub content_scale: f32,
}

/// One evaluated seam segment inside its parent panel (before gap carving).
#[derive(Clone, Debug, PartialEq)]
pub struct EvaluatedComicSeam {
    pub cut_id: u32,
    pub a: (f32, f32),
    pub b: (f32, f32),
    pub parent_poly: ComicPoly,
}

/// Evaluated leaf polygons and interactive seam segments of a [`ComicGrid`].
#[derive(Clone, Debug, PartialEq)]
pub struct ComicEvalResult {
    pub leaves: Vec<EvaluatedComicLeaf>,
    pub seams: Vec<EvaluatedComicSeam>,
}

/// Axis-aligned rectangle as a CCW polygon (`TL -> TR -> BR -> BL` in screen Y-down coords).
pub fn rect_poly(x0: f32, y0: f32, x1: f32, y1: f32) -> ComicPoly {
    vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
}

/// Arithmetic mean of polygon vertices.
pub fn poly_centroid(poly: &ComicPoly) -> (f32, f32) {
    if poly.is_empty() {
        return (0.0, 0.0);
    }
    let n = poly.len() as f32;
    let sx: f32 = poly.iter().map(|p| p.0).sum();
    let sy: f32 = poly.iter().map(|p| p.1).sum();
    (sx / n, sy / n)
}

/// Axis-aligned bounding box `(xmin, ymin, xmax, ymax)` of `poly`.
pub fn poly_aabb(poly: &ComicPoly) -> (f32, f32, f32, f32) {
    if poly.is_empty() {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let mut xmin = f32::INFINITY;
    let mut ymin = f32::INFINITY;
    let mut xmax = f32::NEG_INFINITY;
    let mut ymax = f32::NEG_INFINITY;
    for &(x, y) in poly {
        xmin = xmin.min(x);
        ymin = ymin.min(y);
        xmax = xmax.max(x);
        ymax = ymax.max(y);
    }
    (xmin, ymin, xmax, ymax)
}

/// Unsigned area of a simple polygon.
pub fn poly_area(poly: &ComicPoly) -> f32 {
    if poly.len() < 3 {
        return 0.0;
    }
    let mut a = 0.0;
    for i in 0..poly.len() {
        let (x0, y0) = poly[i];
        let (x1, y1) = poly[(i + 1) % poly.len()];
        a += x0 * y1 - x1 * y0;
    }
    a.abs() * 0.5
}

/// Even-odd point-in-polygon containment test.
pub fn point_in_poly(p: (f32, f32), poly: &ComicPoly) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let (px, py) = p;
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        let denom = yj - yi;
        if denom.abs() > f32::EPSILON
            && ((yi > py) != (yj > py))
            && px < (xj - xi) * (py - yi) / denom + xi
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Approximates a convex polygon with circular corner fillets as a denser polyline.
///
/// Used when rasterizing panel image alpha masks so corners match painted rounded strokes.
pub fn round_convex_poly(poly: &ComicPoly, radius: f32, arc_segments: usize) -> ComicPoly {
    let n = poly.len();
    if n < 3 || radius <= 0.5 {
        return poly.clone();
    }
    let segments = arc_segments.max(2);
    let mut out = Vec::with_capacity(n * (segments + 1));

    for i in 0..n {
        let prev = poly[(i + n - 1) % n];
        let curr = poly[i];
        let next = poly[(i + 1) % n];

        let e0x = prev.0 - curr.0;
        let e0y = prev.1 - curr.1;
        let e1x = next.0 - curr.0;
        let e1y = next.1 - curr.1;
        let len0 = e0x.hypot(e0y);
        let len1 = e1x.hypot(e1y);
        if len0 < 0.001 || len1 < 0.001 {
            out.push(curr);
            continue;
        }

        let (u0x, u0y) = (e0x / len0, e0y / len0);
        let (u1x, u1y) = (e1x / len1, e1y / len1);
        let dot = (u0x * u1x + u0y * u1y).clamp(-1.0, 1.0);
        let theta = dot.acos();
        let tan_half = (theta * 0.5).tan();
        let sin_half = (theta * 0.5).sin();
        if tan_half <= 1e-4 || sin_half <= 1e-4 {
            out.push(curr);
            continue;
        }

        let max_d = (len0.min(len1) * 0.5).max(0.0);
        let desired_d = radius / tan_half;
        let d = desired_d.min(max_d).max(0.0);
        let r_eff = d * tan_half;
        if r_eff <= 0.5 {
            out.push(curr);
            continue;
        }

        let entry = (curr.0 + u0x * d, curr.1 + u0y * d);
        let exit = (curr.0 + u1x * d, curr.1 + u1y * d);
        let bx = u0x + u1x;
        let by = u0y + u1y;
        let bl = bx.hypot(by).max(1e-6);
        let center = (
            curr.0 + (bx / bl) * (r_eff / sin_half),
            curr.1 + (by / bl) * (r_eff / sin_half),
        );

        out.push(entry);
        let a0 = (entry.1 - center.1).atan2(entry.0 - center.0);
        let a1 = (exit.1 - center.1).atan2(exit.0 - center.0);
        let mut delta = a1 - a0;
        while delta <= -std::f32::consts::PI {
            delta += std::f32::consts::TAU;
        }
        while delta > std::f32::consts::PI {
            delta -= std::f32::consts::TAU;
        }
        for k in 1..segments {
            let t = k as f32 / segments as f32;
            let a = a0 + delta * t;
            out.push((center.0 + a.cos() * r_eff, center.1 + a.sin() * r_eff));
        }
        out.push(exit);
    }

    out
}

fn side_of_line(p: (f32, f32), a: (f32, f32), dir: (f32, f32)) -> f32 {
    -(p.0 - a.0) * dir.1 + (p.1 - a.1) * dir.0
}

fn lerp_pt(a: (f32, f32), b: (f32, f32), t: f32) -> (f32, f32) {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

/// Clips a convex polygon to the half-plane `side_of_line(p) >= 0` (left of directed line).
pub fn clip_poly_halfplane(poly: &ComicPoly, origin: (f32, f32), dir: (f32, f32)) -> ComicPoly {
    if poly.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let n = poly.len();
    for i in 0..n {
        let cur = poly[i];
        let prev = poly[(i + n - 1) % n];
        let cur_in = side_of_line(cur, origin, dir) >= -1e-4;
        let prev_in = side_of_line(prev, origin, dir) >= -1e-4;
        if cur_in != prev_in {
            let d0 = side_of_line(prev, origin, dir);
            let d1 = side_of_line(cur, origin, dir);
            let t = d0 / (d0 - d1);
            out.push(lerp_pt(prev, cur, t.clamp(0.0, 1.0)));
        }
        if cur_in {
            out.push(cur);
        }
    }
    out
}

/// Splits a convex polygon by an infinite line into `(left, right)`.
pub fn split_poly_by_line(
    poly: &ComicPoly,
    origin: (f32, f32),
    dir: (f32, f32),
) -> (ComicPoly, ComicPoly) {
    let left = clip_poly_halfplane(poly, origin, dir);
    let right = clip_poly_halfplane(poly, origin, (-dir.0, -dir.1));
    (left, right)
}

/// Converts a stroke/line through a panel into cut params `(vertical, angle_deg, t)`.
pub fn line_to_cut_params(poly: &ComicPoly, p0: (f32, f32), p1: (f32, f32)) -> (bool, f32, f32) {
    let dx = p1.0 - p0.0;
    let dy = p1.1 - p0.1;
    let len = dx.hypot(dy);
    if len < 1e-4 {
        return (true, 0.0, 0.5);
    }
    let mut dir = (dx / len, dy / len);
    let (xmin, ymin, xmax, ymax) = poly_aabb(poly);
    let vertical = dir.1.abs() >= dir.0.abs();

    if vertical {
        if dir.1 < 0.0 {
            dir = (-dir.0, -dir.1);
        }
        let angle = (-dir.0).atan2(dir.1).to_degrees().clamp(-45.0, 45.0);
        let mid = ((p0.0 + p1.0) * 0.5, (p0.1 + p1.1) * 0.5);
        let cy = (ymin + ymax) * 0.5;
        let x_at_cy = if dir.1.abs() > 1e-6 {
            mid.0 + (cy - mid.1) * (dir.0 / dir.1)
        } else {
            mid.0
        };
        let span = (xmax - xmin).max(1e-3);
        let t = ((x_at_cy - xmin) / span).clamp(0.05, 0.95);
        (true, angle, t)
    } else {
        if dir.0 < 0.0 {
            dir = (-dir.0, -dir.1);
        }
        let angle = dir.1.atan2(dir.0).to_degrees().clamp(-45.0, 45.0);
        let mid = ((p0.0 + p1.0) * 0.5, (p0.1 + p1.1) * 0.5);
        let cx = (xmin + xmax) * 0.5;
        let y_at_cx = if dir.0.abs() > 1e-6 {
            mid.1 + (cx - mid.0) * (dir.1 / dir.0)
        } else {
            mid.1
        };
        let span = (ymax - ymin).max(1e-3);
        let t = ((y_at_cx - ymin) / span).clamp(0.05, 0.95);
        (false, angle, t)
    }
}

/// Builds a seam line `(origin, unit_dir)` for a panel from `(vertical, angle_deg, t)`.
pub fn seam_line_for_panel(
    poly: &ComicPoly,
    vertical: bool,
    angle_deg: f32,
    t: f32,
) -> ((f32, f32), (f32, f32)) {
    let (xmin, ymin, xmax, ymax) = poly_aabb(poly);
    let t = t.clamp(0.05, 0.95);
    let (cx, cy) = poly_centroid(poly);

    let (base_origin, base_dir) = if vertical {
        let x = xmin + (xmax - xmin) * t;
        ((x, cy), (0.0, 1.0))
    } else {
        let y = ymin + (ymax - ymin) * t;
        ((cx, y), (1.0, 0.0))
    };

    let rad = angle_deg.to_radians();
    let (c, s) = (rad.cos(), rad.sin());
    let dir = (
        base_dir.0 * c - base_dir.1 * s,
        base_dir.0 * s + base_dir.1 * c,
    );
    let len = dir.0.hypot(dir.1).max(1e-6);
    (base_origin, (dir.0 / len, dir.1 / len))
}

/// Intersects an infinite seam line with a convex polygon boundary.
pub fn seam_segment_on_poly(
    poly: &ComicPoly,
    origin: (f32, f32),
    dir: (f32, f32),
) -> Option<((f32, f32), (f32, f32))> {
    if poly.len() < 2 {
        return None;
    }
    let mut hits: Vec<(f32, f32)> = Vec::new();
    let n = poly.len();
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        let edge = (b.0 - a.0, b.1 - a.1);
        let det = dir.0 * edge.1 - dir.1 * edge.0;
        if det.abs() < 1e-8 {
            continue;
        }
        let dx = a.0 - origin.0;
        let dy = a.1 - origin.1;
        let s = (dx * edge.1 - dy * edge.0) / det;
        let u = (dx * dir.1 - dy * dir.0) / det;
        if (-1e-4..=1.0 + 1e-4).contains(&u) {
            hits.push((origin.0 + s * dir.0, origin.1 + s * dir.1));
        }
    }
    if hits.len() < 2 {
        return None;
    }
    hits.sort_by(|p, q| {
        let sp = (p.0 - origin.0) * dir.0 + (p.1 - origin.1) * dir.1;
        let sq = (q.0 - origin.0) * dir.0 + (q.1 - origin.1) * dir.1;
        sp.total_cmp(&sq)
    });
    Some((hits[0], *hits.last().unwrap()))
}

/// Insets the left half-panel away from the seam by `half_gap`.
pub fn inset_from_seam(
    poly: &ComicPoly,
    origin: (f32, f32),
    dir: (f32, f32),
    half_gap: f32,
) -> ComicPoly {
    if half_gap <= 0.0 || poly.is_empty() {
        return poly.clone();
    }
    let normal = (-dir.1, dir.0);
    let shifted_origin = (
        origin.0 + normal.0 * half_gap,
        origin.1 + normal.1 * half_gap,
    );
    clip_poly_halfplane(poly, shifted_origin, dir)
}

/// Insets the right half-panel away from the seam by `half_gap`.
pub fn inset_from_seam_right(
    poly: &ComicPoly,
    origin: (f32, f32),
    dir: (f32, f32),
    half_gap: f32,
) -> ComicPoly {
    if half_gap <= 0.0 || poly.is_empty() {
        return poly.clone();
    }
    let normal = (dir.1, -dir.0);
    let shifted_origin = (
        origin.0 + normal.0 * half_gap,
        origin.1 + normal.1 * half_gap,
    );
    clip_poly_halfplane(poly, shifted_origin, (-dir.0, -dir.1))
}

/// Uniformly insets a convex polygon by `amount` (keeps interior).
pub fn inset_poly(poly: &ComicPoly, amount: f32) -> ComicPoly {
    if amount <= 0.0 || poly.len() < 3 {
        return poly.clone();
    }
    let n = poly.len();
    let mut result = poly.clone();
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        let edge = (b.0 - a.0, b.1 - a.1);
        let len = edge.0.hypot(edge.1);
        if len < 1e-6 {
            continue;
        }
        let dir = (edge.0 / len, edge.1 / len);
        let inward = (-dir.1, dir.0);
        let origin = (a.0 + inward.0 * amount, a.1 + inward.1 * amount);
        result = clip_poly_halfplane(&result, origin, dir);
        if result.len() < 3 {
            return poly.clone();
        }
    }
    result
}

/// Clamps image pan offset so a cover-fitted (+scaled) image always covers the panel AABB.
pub fn clamp_content_offset(
    aw: f32,
    ah: f32,
    iw: f32,
    ih: f32,
    content_scale: f32,
    offset: (f32, f32),
) -> (f32, f32) {
    let scale = content_scale.max(1.0);
    if iw <= 0.0 || ih <= 0.0 || aw <= 0.0 || ah <= 0.0 {
        return (0.0, 0.0);
    }
    let cover = (aw / iw).max(ah / ih) * scale;
    let dw = iw * cover;
    let dh = ih * cover;
    let max_x = ((dw - aw) * 0.5).max(0.0);
    let max_y = ((dh - ah) * 0.5).max(0.0);
    (offset.0.clamp(-max_x, max_x), offset.1.clamp(-max_y, max_y))
}

/// Built-in comic page layout templates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComicLayoutPreset {
    Single,
    Grid2x2,
    ThreeRows,
    FourKoma,
    MangaAction,
    HeroAndThree,
    Grid2x3,
}

pub const ALL_COMIC_LAYOUT_PRESETS: [ComicLayoutPreset; 7] = [
    ComicLayoutPreset::Single,
    ComicLayoutPreset::Grid2x2,
    ComicLayoutPreset::ThreeRows,
    ComicLayoutPreset::FourKoma,
    ComicLayoutPreset::MangaAction,
    ComicLayoutPreset::HeroAndThree,
    ComicLayoutPreset::Grid2x3,
];

impl ComicLayoutPreset {
    pub fn id(self) -> &'static str {
        match self {
            Self::Single => "single",
            Self::Grid2x2 => "grid_2x2",
            Self::ThreeRows => "three_rows",
            Self::FourKoma => "four_koma",
            Self::MangaAction => "manga_action",
            Self::HeroAndThree => "hero_and_three",
            Self::Grid2x3 => "grid_2x3",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Single => "1×1",
            Self::Grid2x2 => "2×2",
            Self::ThreeRows => "3 Rows",
            Self::FourKoma => "4-Koma",
            Self::MangaAction => "Action",
            Self::HeroAndThree => "Hero + 3",
            Self::Grid2x3 => "2×3",
        }
    }
}

/// Hierarchical cut-tree node. Leaves are panels; cuts split a parent panel along a slanted seam.
#[derive(Clone, Debug, PartialEq)]
pub enum ComicNode {
    Leaf {
        id: u32,
        fill: Option<Rgba>,
        image_asset: Option<AssetId>,
        content_offset: (f32, f32),
        content_scale: f32,
    },
    Cut {
        id: u32,
        vertical: bool,
        angle_deg: f32,
        t: f32,
        left: Box<ComicNode>,
        right: Box<ComicNode>,
    },
}

impl ComicNode {
    pub fn empty_leaf(id: u32) -> Self {
        Self::Leaf {
            id,
            fill: None,
            image_asset: None,
            content_offset: (0.0, 0.0),
            content_scale: 1.0,
        }
    }

    pub fn id(&self) -> u32 {
        match self {
            Self::Leaf { id, .. } | Self::Cut { id, .. } => *id,
        }
    }

    pub fn find(&self, target: u32) -> Option<&ComicNode> {
        if self.id() == target {
            return Some(self);
        }
        match self {
            Self::Leaf { .. } => None,
            Self::Cut { left, right, .. } => left.find(target).or_else(|| right.find(target)),
        }
    }

    pub fn find_mut(&mut self, target: u32) -> Option<&mut ComicNode> {
        if self.id() == target {
            return Some(self);
        }
        match self {
            Self::Leaf { .. } => None,
            Self::Cut { left, right, .. } => {
                left.find_mut(target).or_else(|| right.find_mut(target))
            }
        }
    }

    /// Replaces `leaf_id` with a `Cut` having two new leaves. Returns the new `cut_id`.
    pub fn split_leaf(
        &mut self,
        leaf_id: u32,
        vertical: bool,
        angle_deg: f32,
        t: f32,
        next_id: &mut u32,
    ) -> Option<u32> {
        match self {
            Self::Leaf {
                id,
                fill,
                image_asset,
                content_offset,
                content_scale,
            } if *id == leaf_id => {
                let kept_fill = *fill;
                let kept_image = *image_asset;
                let kept_offset = *content_offset;
                let kept_scale = *content_scale;
                let cut_id = *next_id;
                *next_id += 1;
                let left_id = *next_id;
                *next_id += 1;
                let right_id = *next_id;
                *next_id += 1;
                *self = Self::Cut {
                    id: cut_id,
                    vertical,
                    angle_deg: angle_deg.clamp(-45.0, 45.0),
                    t: t.clamp(0.05, 0.95),
                    left: Box::new(Self::Leaf {
                        id: left_id,
                        fill: kept_fill,
                        image_asset: kept_image,
                        content_offset: kept_offset,
                        content_scale: kept_scale,
                    }),
                    right: Box::new(Self::Leaf {
                        id: right_id,
                        fill: kept_fill,
                        image_asset: None,
                        content_offset: (0.0, 0.0),
                        content_scale: 1.0,
                    }),
                };
                Some(cut_id)
            }
            Self::Cut { left, right, .. } => left
                .split_leaf(leaf_id, vertical, angle_deg, t, next_id)
                .or_else(|| right.split_leaf(leaf_id, vertical, angle_deg, t, next_id)),
            Self::Leaf { .. } => None,
        }
    }

    pub fn subtree_has_image(&self) -> bool {
        match self {
            Self::Leaf { image_asset, .. } => image_asset.is_some(),
            Self::Cut { left, right, .. } => left.subtree_has_image() || right.subtree_has_image(),
        }
    }

    pub fn subtree_has_fill(&self) -> bool {
        match self {
            Self::Leaf { fill, .. } => fill.is_some(),
            Self::Cut { left, right, .. } => left.subtree_has_fill() || right.subtree_has_fill(),
        }
    }

    /// Collapses a cut into one child (preferring the side that carries an image, then custom fill).
    pub fn collapse_cut(&mut self, cut_id: u32) -> bool {
        match self {
            Self::Cut {
                id, left, right, ..
            } if *id == cut_id => {
                let prefer_left = if left.subtree_has_image() {
                    true
                } else if right.subtree_has_image() {
                    false
                } else if left.subtree_has_fill() {
                    true
                } else {
                    !right.subtree_has_fill()
                };
                *self = if prefer_left {
                    (**left).clone()
                } else {
                    (**right).clone()
                };
                true
            }
            Self::Cut { left, right, .. } => {
                left.collapse_cut(cut_id) || right.collapse_cut(cut_id)
            }
            Self::Leaf { .. } => false,
        }
    }

    pub fn has_leaf(&self, leaf_id: u32) -> bool {
        matches!(self.find(leaf_id), Some(Self::Leaf { .. }))
    }

    pub fn leaf_fill(&self, leaf_id: u32) -> Option<Rgba> {
        match self.find(leaf_id) {
            Some(Self::Leaf { fill, .. }) => *fill,
            _ => None,
        }
    }

    pub fn set_leaf_fill(&mut self, leaf_id: u32, next_fill: Option<Rgba>) -> bool {
        match self.find_mut(leaf_id) {
            Some(Self::Leaf { fill, .. }) => {
                *fill = next_fill;
                true
            }
            _ => false,
        }
    }

    pub fn clear_all_leaf_fills(&mut self) {
        match self {
            Self::Leaf { fill, .. } => *fill = None,
            Self::Cut { left, right, .. } => {
                left.clear_all_leaf_fills();
                right.clear_all_leaf_fills();
            }
        }
    }

    pub fn has_any_leaf_fill(&self) -> bool {
        self.subtree_has_fill()
    }

    pub fn set_leaf_image(&mut self, leaf_id: u32, asset: Option<AssetId>) -> bool {
        match self.find_mut(leaf_id) {
            Some(Self::Leaf {
                image_asset,
                content_offset,
                content_scale,
                ..
            }) => {
                *image_asset = asset;
                *content_offset = (0.0, 0.0);
                *content_scale = 1.0;
                true
            }
            _ => false,
        }
    }

    pub fn leaf_image(&self, leaf_id: u32) -> Option<AssetId> {
        match self.find(leaf_id) {
            Some(Self::Leaf { image_asset, .. }) => *image_asset,
            _ => None,
        }
    }

    pub fn leaf_content_transform(&self, leaf_id: u32) -> Option<((f32, f32), f32)> {
        match self.find(leaf_id) {
            Some(Self::Leaf {
                content_offset,
                content_scale,
                ..
            }) => Some((*content_offset, *content_scale)),
            _ => None,
        }
    }

    pub fn set_leaf_content_transform(
        &mut self,
        leaf_id: u32,
        offset: (f32, f32),
        scale: f32,
    ) -> bool {
        match self.find_mut(leaf_id) {
            Some(Self::Leaf {
                content_offset,
                content_scale,
                ..
            }) => {
                *content_offset = offset;
                *content_scale = scale.clamp(1.0, 8.0);
                true
            }
            _ => false,
        }
    }

    pub fn reset_leaf_view(&mut self, leaf_id: u32) -> bool {
        self.set_leaf_content_transform(leaf_id, (0.0, 0.0), 1.0)
    }

    pub fn max_node_id(&self) -> u32 {
        match self {
            Self::Leaf { id, .. } => *id,
            Self::Cut {
                id, left, right, ..
            } => (*id).max(left.max_node_id()).max(right.max_node_id()),
        }
    }

    pub fn for_each_asset(&self, f: &mut impl FnMut(AssetId)) {
        match self {
            Self::Leaf {
                image_asset: Some(asset),
                ..
            } => f(*asset),
            Self::Leaf {
                image_asset: None, ..
            } => {}
            Self::Cut { left, right, .. } => {
                left.for_each_asset(f);
                right.for_each_asset(f);
            }
        }
    }

    pub fn collect_leaf_contents(&self) -> Vec<(Option<AssetId>, (f32, f32), f32)> {
        let mut out = Vec::new();
        self.push_leaf_contents(&mut out);
        out
    }

    fn push_leaf_contents(&self, out: &mut Vec<(Option<AssetId>, (f32, f32), f32)>) {
        match self {
            Self::Leaf {
                image_asset,
                content_offset,
                content_scale,
                ..
            } => {
                if image_asset.is_some() {
                    out.push((*image_asset, *content_offset, *content_scale));
                }
            }
            Self::Cut { left, right, .. } => {
                left.push_leaf_contents(out);
                right.push_leaf_contents(out);
            }
        }
    }

    pub fn scale_offsets(&mut self, factor: f32) {
        match self {
            Self::Leaf { content_offset, .. } => {
                content_offset.0 *= factor;
                content_offset.1 *= factor;
            }
            Self::Cut { left, right, .. } => {
                left.scale_offsets(factor);
                right.scale_offsets(factor);
            }
        }
    }

    fn collect_leaf_states(&self) -> Vec<PreservedLeafState> {
        let mut out = Vec::new();
        self.push_leaf_states(&mut out);
        out
    }

    fn push_leaf_states(&self, out: &mut Vec<PreservedLeafState>) {
        match self {
            Self::Leaf {
                fill,
                image_asset,
                content_offset,
                content_scale,
                ..
            } => {
                if image_asset.is_some() || fill.is_some() {
                    out.push(PreservedLeafState {
                        image_asset: *image_asset,
                        content_offset: *content_offset,
                        content_scale: *content_scale,
                        fill: *fill,
                    });
                }
            }
            Self::Cut { left, right, .. } => {
                left.push_leaf_states(out);
                right.push_leaf_states(out);
            }
        }
    }

    fn assign_states_in_order(&mut self, states: &mut std::vec::IntoIter<PreservedLeafState>) {
        match self {
            Self::Leaf {
                fill,
                image_asset,
                content_offset,
                content_scale,
                ..
            } => {
                if let Some(state) = states.next() {
                    *image_asset = state.image_asset;
                    *content_offset = state.content_offset;
                    *content_scale = state.content_scale.max(1.0);
                    *fill = state.fill;
                }
            }
            Self::Cut { left, right, .. } => {
                left.assign_states_in_order(states);
                right.assign_states_in_order(states);
            }
        }
    }
}

struct PreservedLeafState {
    image_asset: Option<AssetId>,
    content_offset: (f32, f32),
    content_scale: f32,
    fill: Option<Rgba>,
}

/// Persistent comic / manga panel grid: outer size + hierarchical cut tree.
#[derive(Clone, Debug, PartialEq)]
pub struct ComicGrid {
    pub width: f32,
    pub height: f32,
    pub gap: f32,
    pub fill: Rgba,
    pub stroke: Rgba,
    pub border_width: f32,
    pub corner_radius: f32,
    pub root: ComicNode,
    pub next_node_id: u32,
}

impl ComicGrid {
    pub const DEFAULT_WIDTH: f32 = 480.0;
    pub const DEFAULT_HEIGHT: f32 = 640.0;
    pub const MIN_SIZE: f32 = 80.0;
    pub const DEFAULT_GAP: f32 = 8.0;
    pub const MAX_GAP: f32 = 128.0;
    pub const DEFAULT_BORDER_WIDTH: f32 = 3.0;
    pub const MAX_BORDER_WIDTH: f32 = 64.0;
    pub const DEFAULT_CORNER_RADIUS: f32 = 0.0;
    pub const MAX_CORNER_RADIUS: f32 = 128.0;
    pub const DEFAULT_FILL: Rgba = Rgba::new(1.0, 1.0, 1.0, 1.0);
    pub const DEFAULT_STROKE: Rgba = Rgba::new(26.0 / 255.0, 26.0 / 255.0, 26.0 / 255.0, 1.0);

    pub fn new() -> Self {
        Self::with_size(Self::DEFAULT_WIDTH, Self::DEFAULT_HEIGHT)
    }

    pub fn with_size(width: f32, height: f32) -> Self {
        Self {
            width: if width.is_finite() {
                width.max(Self::MIN_SIZE)
            } else {
                Self::DEFAULT_WIDTH
            },
            height: if height.is_finite() {
                height.max(Self::MIN_SIZE)
            } else {
                Self::DEFAULT_HEIGHT
            },
            gap: Self::DEFAULT_GAP,
            fill: Self::DEFAULT_FILL,
            stroke: Self::DEFAULT_STROKE,
            border_width: Self::DEFAULT_BORDER_WIDTH,
            corner_radius: Self::DEFAULT_CORNER_RADIUS,
            root: ComicNode::empty_leaf(0),
            next_node_id: 1,
        }
    }

    pub fn default_size() -> Vec2 {
        Vec2::new(Self::DEFAULT_WIDTH, Self::DEFAULT_HEIGHT)
    }

    pub fn size(&self) -> Vec2 {
        Vec2::new(
            self.width.max(Self::MIN_SIZE),
            self.height.max(Self::MIN_SIZE),
        )
    }

    pub fn set_frame_size(&mut self, width: f32, height: f32) {
        if width.is_finite() {
            self.width = width.max(Self::MIN_SIZE);
        }
        if height.is_finite() {
            self.height = height.max(Self::MIN_SIZE);
        }
    }

    pub fn scale_metrics(&mut self, factor: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        self.gap = (self.gap * factor).clamp(0.0, Self::MAX_GAP);
        self.border_width = (self.border_width * factor).clamp(0.0, Self::MAX_BORDER_WIDTH);
        self.corner_radius = (self.corner_radius * factor).clamp(0.0, Self::MAX_CORNER_RADIUS);
        self.root.scale_offsets(factor);
    }

    pub fn set_gap(&mut self, gap: f32) {
        if gap.is_finite() {
            self.gap = gap.clamp(0.0, Self::MAX_GAP);
        }
    }

    pub fn set_border_width(&mut self, border_width: f32) {
        if border_width.is_finite() {
            self.border_width = border_width.clamp(0.0, Self::MAX_BORDER_WIDTH);
        }
    }

    pub fn set_corner_radius(&mut self, corner_radius: f32) {
        if corner_radius.is_finite() {
            self.corner_radius = corner_radius.clamp(0.0, Self::MAX_CORNER_RADIUS);
        }
    }

    pub fn has_leaf(&self, leaf_id: u32) -> bool {
        self.root.has_leaf(leaf_id)
    }

    pub fn leaf_fill(&self, leaf_id: u32) -> Option<Rgba> {
        self.root.leaf_fill(leaf_id)
    }

    pub fn effective_leaf_fill(&self, leaf_id: u32) -> Rgba {
        self.root.leaf_fill(leaf_id).unwrap_or(self.fill)
    }

    pub fn set_leaf_fill(&mut self, leaf_id: u32, fill: Option<Rgba>) -> bool {
        self.root.set_leaf_fill(leaf_id, fill)
    }

    pub fn clear_leaf_fills(&mut self) {
        self.root.clear_all_leaf_fills();
    }

    pub fn has_leaf_fill_overrides(&self) -> bool {
        self.root.has_any_leaf_fill()
    }

    pub fn set_leaf_image(&mut self, leaf_id: u32, asset: Option<AssetId>) -> bool {
        self.root.set_leaf_image(leaf_id, asset)
    }

    pub fn leaf_image(&self, leaf_id: u32) -> Option<AssetId> {
        self.root.leaf_image(leaf_id)
    }

    pub fn leaf_content_transform(&self, leaf_id: u32) -> Option<((f32, f32), f32)> {
        self.root.leaf_content_transform(leaf_id)
    }

    pub fn set_leaf_content_transform(
        &mut self,
        leaf_id: u32,
        offset: (f32, f32),
        scale: f32,
    ) -> bool {
        self.root.set_leaf_content_transform(leaf_id, offset, scale)
    }

    pub fn reset_leaf_view(&mut self, leaf_id: u32) -> bool {
        self.root.reset_leaf_view(leaf_id)
    }

    pub fn for_each_asset(&self, f: &mut impl FnMut(AssetId)) {
        self.root.for_each_asset(f);
    }

    pub fn unique_assets(&self) -> Vec<AssetId> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        self.for_each_asset(&mut |id| {
            if seen.insert(id) {
                out.push(id);
            }
        });
        out
    }

    /// Rebuilds the cut tree to match `preset`, preserving any assigned panel images and fills in order.
    pub fn apply_layout_preset(&mut self, preset: ComicLayoutPreset) {
        let preserved = self.root.collect_leaf_states();
        let mut next_id = 1u32;
        let mut root = ComicNode::empty_leaf(0);

        match preset {
            ComicLayoutPreset::Single => {}
            ComicLayoutPreset::Grid2x2 => {
                if root.split_leaf(0, false, 0.0, 0.5, &mut next_id).is_some() {
                    let top_id = 2;
                    let bot_id = 3;
                    root.split_leaf(top_id, true, 0.0, 0.5, &mut next_id);
                    root.split_leaf(bot_id, true, 0.0, 0.5, &mut next_id);
                }
            }
            ComicLayoutPreset::ThreeRows => {
                root.split_leaf(0, false, 0.0, 1.0 / 3.0, &mut next_id);
                root.split_leaf(3, false, 0.0, 0.5, &mut next_id);
            }
            ComicLayoutPreset::FourKoma => {
                root.split_leaf(0, false, 0.0, 0.25, &mut next_id);
                root.split_leaf(3, false, 0.0, 1.0 / 3.0, &mut next_id);
                root.split_leaf(6, false, 0.0, 0.5, &mut next_id);
            }
            ComicLayoutPreset::MangaAction => {
                root.split_leaf(0, false, -6.0, 0.36, &mut next_id);
                root.split_leaf(3, false, 5.0, 0.52, &mut next_id);
                root.split_leaf(5, true, 8.0, 0.48, &mut next_id);
                root.split_leaf(6, true, -4.0, 0.56, &mut next_id);
            }
            ComicLayoutPreset::HeroAndThree => {
                root.split_leaf(0, false, 0.0, 0.58, &mut next_id);
                root.split_leaf(3, true, 0.0, 1.0 / 3.0, &mut next_id);
                root.split_leaf(6, true, 0.0, 0.5, &mut next_id);
            }
            ComicLayoutPreset::Grid2x3 => {
                root.split_leaf(0, false, 0.0, 1.0 / 3.0, &mut next_id);
                root.split_leaf(2, true, 0.0, 0.5, &mut next_id);
                root.split_leaf(3, false, 0.0, 0.5, &mut next_id);
                root.split_leaf(8, true, 0.0, 0.5, &mut next_id);
                root.split_leaf(9, true, 0.0, 0.5, &mut next_id);
            }
        }

        let mut iter = preserved.into_iter();
        root.assign_states_in_order(&mut iter);
        self.root = root;
        self.next_node_id = next_id.max(self.root.max_node_id() + 1);
    }

    /// Evaluates the cut tree into leaf polygons and seam segments (grid-local).
    pub fn evaluate(&self) -> ComicEvalResult {
        let w = self.width.max(1.0);
        let h = self.height.max(1.0);
        let half_gap = self.gap.max(0.0) * 0.5;
        let default_fill = self.fill;
        let mut leaves = Vec::new();
        let mut seams = Vec::new();

        fn walk(
            node: &ComicNode,
            poly: ComicPoly,
            half_gap: f32,
            default_fill: Rgba,
            leaves: &mut Vec<EvaluatedComicLeaf>,
            seams: &mut Vec<EvaluatedComicSeam>,
        ) {
            if poly_area(&poly) < 1.0 {
                return;
            }
            match node {
                ComicNode::Leaf {
                    id,
                    fill,
                    image_asset,
                    content_offset,
                    content_scale,
                } => {
                    leaves.push(EvaluatedComicLeaf {
                        node_id: *id,
                        polygon: poly,
                        fill: fill.unwrap_or(default_fill),
                        image_asset: *image_asset,
                        content_offset: *content_offset,
                        content_scale: *content_scale,
                    });
                }
                ComicNode::Cut {
                    id,
                    vertical,
                    angle_deg,
                    t,
                    left,
                    right,
                } => {
                    let (origin, dir) = seam_line_for_panel(&poly, *vertical, *angle_deg, *t);
                    if let Some((a, b)) = seam_segment_on_poly(&poly, origin, dir) {
                        seams.push(EvaluatedComicSeam {
                            cut_id: *id,
                            a,
                            b,
                            parent_poly: poly.clone(),
                        });
                    }
                    let (raw_left, raw_right) = split_poly_by_line(&poly, origin, dir);
                    // Inset against the geometric seam BEFORE any spatial swap,
                    // otherwise gap carving clips the wrong half to empty.
                    let geom_left = inset_from_seam(&raw_left, origin, dir, half_gap);
                    let geom_right = inset_from_seam_right(&raw_right, origin, dir, half_gap);
                    let lc = poly_centroid(&geom_left);
                    let rc = poly_centroid(&geom_right);
                    let swap = if *vertical { lc.0 > rc.0 } else { lc.1 > rc.1 };
                    if swap {
                        walk(left, geom_right, half_gap, default_fill, leaves, seams);
                        walk(right, geom_left, half_gap, default_fill, leaves, seams);
                    } else {
                        walk(left, geom_left, half_gap, default_fill, leaves, seams);
                        walk(right, geom_right, half_gap, default_fill, leaves, seams);
                    }
                }
            }
        }

        walk(
            &self.root,
            rect_poly(0.0, 0.0, w, h),
            half_gap,
            default_fill,
            &mut leaves,
            &mut seams,
        );
        ComicEvalResult { leaves, seams }
    }

    pub fn hit_leaf_id(&self, local: Vec2) -> Option<u32> {
        let p = (local.x, local.y);
        let eval = self.evaluate();
        for leaf in eval.leaves.iter().rev() {
            if point_in_poly(p, &leaf.polygon) {
                return Some(leaf.node_id);
            }
        }
        None
    }

    pub fn hit_seam_id(&self, local: Vec2, threshold: f32) -> Option<u32> {
        let px_ = local.x;
        let py = local.y;
        let threshold_sq = threshold * threshold;
        let mut best: Option<(u32, f32)> = None;
        for seam in self.evaluate().seams {
            let (ax, ay) = seam.a;
            let (bx, by) = seam.b;
            let dx = bx - ax;
            let dy = by - ay;
            let len_sq = dx * dx + dy * dy;
            let t = if len_sq <= f32::EPSILON {
                0.0
            } else {
                ((px_ - ax) * dx + (py - ay) * dy) / len_sq
            }
            .clamp(0.0, 1.0);
            let cx = ax + t * dx;
            let cy = ay + t * dy;
            let d = (px_ - cx) * (px_ - cx) + (py - cy) * (py - cy);
            if d <= threshold_sq && best.is_none_or(|(_, bd)| d < bd) {
                best = Some((seam.cut_id, d));
            }
        }
        best.map(|(id, _)| id)
    }

    /// Hits a seam endpoint for Line-style handle dragging.
    ///
    /// Returns `(cut_id, is_endpoint_a, fixed_endpoint_local)`.
    pub fn hit_seam_endpoint(&self, local: Vec2, threshold: f32) -> Option<(u32, bool, Vec2)> {
        let px_ = local.x;
        let py = local.y;
        let threshold_sq = threshold * threshold;
        let mut best: Option<(u32, bool, Vec2, f32)> = None;
        for seam in self.evaluate().seams {
            for (is_a, (ex, ey), (fx, fy)) in [(true, seam.a, seam.b), (false, seam.b, seam.a)] {
                let d = (px_ - ex) * (px_ - ex) + (py - ey) * (py - ey);
                if d <= threshold_sq && best.is_none_or(|(_, _, _, bd)| d < bd) {
                    best = Some((seam.cut_id, is_a, Vec2::new(fx, fy), d));
                }
            }
        }
        best.map(|(id, is_a, fixed, _)| (id, is_a, fixed))
    }
}

impl Default for ComicGrid {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content_digest;

    #[test]
    fn split_vertical_mid_two_leaves() {
        let poly = rect_poly(0.0, 0.0, 100.0, 100.0);
        let (origin, dir) = seam_line_for_panel(&poly, true, 0.0, 0.5);
        let (left, right) = split_poly_by_line(&poly, origin, dir);
        assert!(poly_area(&left) > 1000.0);
        assert!(poly_area(&right) > 1000.0);
        assert!(poly_centroid(&left).0 < poly_centroid(&right).0);
    }

    #[test]
    fn nested_t_junction_and_horizontal_gap_keep_both_halves() {
        let mut grid = ComicGrid::with_size(400.0, 400.0);
        let cut1 = grid
            .root
            .split_leaf(0, true, 10.0, 0.45, &mut grid.next_node_id)
            .unwrap();
        assert_eq!(cut1, 1);
        let cut2 = grid
            .root
            .split_leaf(3, false, -8.0, 0.5, &mut grid.next_node_id)
            .unwrap();
        assert_eq!(cut2, 4);
        let eval = grid.evaluate();
        assert_eq!(eval.leaves.len(), 3);
        assert_eq!(eval.seams.len(), 2);
        for leaf in &eval.leaves {
            assert!(poly_area(&leaf.polygon) > 5000.0);
        }
    }

    #[test]
    fn axis_aligned_stroke_has_zero_angle() {
        let poly = rect_poly(0.0, 0.0, 100.0, 100.0);
        let (v, angle, t) = line_to_cut_params(&poly, (10.0, 50.0), (90.0, 50.0));
        assert!(!v);
        assert!(angle.abs() < 0.5);
        assert!((t - 0.5).abs() < 0.05);

        let (v, angle, t) = line_to_cut_params(&poly, (50.0, 10.0), (50.0, 90.0));
        assert!(v);
        assert!(angle.abs() < 0.5);
        assert!((t - 0.5).abs() < 0.05);
    }

    #[test]
    fn content_offset_clamped_to_cover() {
        let (ox, oy) = clamp_content_offset(100.0, 100.0, 200.0, 100.0, 1.0, (999.0, -999.0));
        assert!(ox.abs() <= 50.0 + 0.01);
        assert!(oy.abs() <= 0.01);
    }

    #[test]
    fn collapse_cut_prefers_side_with_image() {
        let mut grid = ComicGrid::new();
        let asset = content_digest(b"panel-a");
        let cut = grid
            .root
            .split_leaf(0, true, 0.0, 0.5, &mut grid.next_node_id)
            .unwrap();
        assert!(grid.set_leaf_image(3, Some(asset)));
        assert!(grid.root.collapse_cut(cut));
        assert_eq!(grid.evaluate().leaves[0].image_asset, Some(asset));
    }

    #[test]
    fn apply_layout_preset_builds_panels_and_preserves_images() {
        let mut grid = ComicGrid::new();
        let a1 = content_digest(b"one");
        let a2 = content_digest(b"two");
        grid.set_leaf_image(0, Some(a1));
        grid.apply_layout_preset(ComicLayoutPreset::Grid2x2);
        let eval = grid.evaluate();
        assert_eq!(eval.leaves.len(), 4);
        assert_eq!(eval.leaves[0].image_asset, Some(a1));

        let second_id = eval.leaves[1].node_id;
        grid.set_leaf_image(second_id, Some(a2));
        grid.apply_layout_preset(ComicLayoutPreset::MangaAction);
        let eval2 = grid.evaluate();
        assert_eq!(eval2.leaves.len(), 5);
        let kept: Vec<AssetId> = eval2.leaves.iter().filter_map(|l| l.image_asset).collect();
        assert_eq!(kept, vec![a1, a2]);
    }

    #[test]
    fn scale_metrics_scales_gap_border_radius_and_offsets() {
        let mut grid = ComicGrid::new();
        grid.gap = 10.0;
        grid.border_width = 4.0;
        grid.corner_radius = 8.0;
        grid.set_leaf_image(0, Some(content_digest(b"img")));
        grid.set_leaf_content_transform(0, (12.0, -6.0), 1.5);
        grid.scale_metrics(2.0);
        assert_eq!(grid.gap, 20.0);
        assert_eq!(grid.border_width, 8.0);
        assert_eq!(grid.corner_radius, 16.0);
        assert_eq!(grid.leaf_content_transform(0), Some(((24.0, -12.0), 1.5)));
    }

    #[test]
    fn per_panel_fill_split_collapse_and_presets() {
        let base = Rgba::new(0.2, 0.8, 0.3, 1.0);
        let red = Rgba::new(0.9, 0.1, 0.1, 1.0);
        let blue = Rgba::new(0.1, 0.2, 0.9, 1.0);

        let mut grid = ComicGrid::new();
        grid.fill = base;
        assert!(!grid.has_leaf_fill_overrides());
        assert_eq!(grid.leaf_fill(0), None);
        assert_eq!(grid.effective_leaf_fill(0), base);
        assert!(grid.has_leaf(0));
        assert!(!grid.has_leaf(99));

        assert!(grid.set_leaf_fill(0, Some(red)));
        assert!(grid.has_leaf_fill_overrides());
        assert_eq!(grid.leaf_fill(0), Some(red));
        assert_eq!(grid.effective_leaf_fill(0), red);

        // Splitting a colored panel inherits its fill on both halves.
        let cut = grid
            .root
            .split_leaf(0, true, 0.0, 0.5, &mut grid.next_node_id)
            .unwrap();
        let eval = grid.evaluate();
        assert_eq!(eval.leaves.len(), 2);
        assert_eq!(eval.leaves[0].fill, red);
        assert_eq!(eval.leaves[1].fill, red);
        let left_id = eval.leaves[0].node_id;
        let right_id = eval.leaves[1].node_id;

        // Independent color override and clearing back to grid.fill.
        assert!(grid.set_leaf_fill(right_id, Some(blue)));
        assert!(grid.set_leaf_fill(left_id, None));
        let eval2 = grid.evaluate();
        assert_eq!(eval2.leaves[0].fill, base);
        assert_eq!(eval2.leaves[1].fill, blue);

        // Collapsing prefers the child with a custom fill when neither has an image.
        let mut collapse_grid = grid.clone();
        assert!(collapse_grid.root.collapse_cut(cut));
        assert_eq!(collapse_grid.evaluate().leaves[0].fill, blue);

        // Presets preserve per-panel fill overrides in order.
        grid.apply_layout_preset(ComicLayoutPreset::Grid2x2);
        let preset_eval = grid.evaluate();
        assert_eq!(preset_eval.leaves.len(), 4);
        assert_eq!(preset_eval.leaves[0].fill, blue);
        assert_eq!(preset_eval.leaves[1].fill, base);

        // Clearing all overrides resets every panel to grid.fill.
        grid.clear_leaf_fills();
        assert!(!grid.has_leaf_fill_overrides());
        assert!(grid.evaluate().leaves.iter().all(|l| l.fill == base));
    }
}
