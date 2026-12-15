//! Exact fill, stroke, nearest-point, and marquee hit-testing for compound paths.

use std::borrow::Cow;

use kurbo::{BezPath, Line, ParamCurve, ParamCurveNearest, PathEl, Point, Rect, Shape};

use crate::path::{FillRule, PathData, StrokeAlign};

/// Nearest point hit on a [`PathData`] contour segment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NearestHit {
    pub contour: usize,
    pub segment: usize,
    pub t: f64,
    pub point: Point,
    pub distance: f64,
}

/// Returns `true` when `p` lies inside the filled region of `path` under `rule`.
///
/// Open subpaths are implicitly closed with a straight segment back to their start, matching
/// standard vector fill painting.
pub fn fill_contains(path: &BezPath, rule: FillRule, p: Point) -> bool {
    let w = closed_bezpath(path).winding(p);
    match rule {
        FillRule::NonZero => w != 0,
        FillRule::EvenOdd => w % 2 != 0,
    }
}

/// Shortest Euclidean distance from `p` to any segment of `path`.
pub fn distance_to_outline(path: &BezPath, p: Point) -> f64 {
    path.segments()
        .map(|seg| seg.nearest(p, 1e-6).distance_sq)
        .fold(f64::INFINITY, f64::min)
        .sqrt()
}

/// Returns `true` when `p` falls within `width * 0.5 + tol` of the path's outline.
pub fn stroke_contains(path: &BezPath, width: f64, tol: f64, p: Point) -> bool {
    let margin = width.max(0.0) * 0.5 + tol.max(0.0);
    let quick = path.bounding_box().inflate(margin, margin);
    quick.contains(p) && distance_to_outline(path, p) <= margin
}

/// Returns `true` when `p` falls within the aligned stroke band of a closed `path`.
///
/// For `StrokeAlign::Center`, matches [`stroke_contains`]. For `Inner` and `Outer`,
/// tests the `width`-wide band inside or outside the `fill_rule`-filled region
/// (plus `tol` grab margin along the contour).
pub fn stroke_contains_aligned(
    path: &BezPath,
    fill_rule: FillRule,
    width: f64,
    align: StrokeAlign,
    tol: f64,
    p: Point,
) -> bool {
    match align {
        StrokeAlign::Center => stroke_contains(path, width, tol, p),
        StrokeAlign::Inner => {
            let w = width.max(0.0);
            let t = tol.max(0.0);
            if !path.bounding_box().inflate(t, t).contains(p) {
                return false;
            }
            let dist = distance_to_outline(path, p);
            if dist <= t {
                return true;
            }
            dist <= w + t && fill_contains(path, fill_rule, p)
        }
        StrokeAlign::Outer => {
            let w = width.max(0.0);
            let t = tol.max(0.0);
            if !path.bounding_box().inflate(w + t, w + t).contains(p) {
                return false;
            }
            let dist = distance_to_outline(path, p);
            if dist <= t {
                return true;
            }
            dist <= w + t && !fill_contains(path, fill_rule, p)
        }
    }
}

/// Finds the closest point on any segment of `path` to `p`.
pub fn nearest_on_path(path: &PathData, p: Point) -> Option<NearestHit> {
    let mut best: Option<(usize, usize, f64, Point, f64)> = None;
    for (ci, sp) in path.subpaths.iter().enumerate() {
        for si in 0..sp.segment_count() {
            let seg = sp.segment(si);
            let nearest = seg.nearest(p, 1e-6);
            if best.is_none_or(|b| nearest.distance_sq < b.4) {
                let q = seg.eval(nearest.t);
                best = Some((ci, si, nearest.t, q, nearest.distance_sq));
            }
        }
    }
    best.map(|(contour, segment, t, point, dist_sq)| NearestHit {
        contour,
        segment,
        t,
        point,
        distance: dist_sq.sqrt(),
    })
}

/// Returns `true` if any anchor lies inside `r` or any segment intersects `r`'s edges.
pub fn intersects_rect(path: &PathData, r: Rect) -> bool {
    let (Some(ctrl), norm_r) = (path.control_bounds(), r.abs()) else {
        return false;
    };
    if ctrl.x1 < norm_r.x0 || norm_r.x1 < ctrl.x0 || ctrl.y1 < norm_r.y0 || norm_r.y1 < ctrl.y0 {
        return false;
    }
    let Some(tight) = path.tight_bounds() else {
        return false;
    };
    let degenerate = |rect: Rect| rect.width() == 0.0 || rect.height() == 0.0;
    if tight.intersect(norm_r).area() <= 0.0 && !degenerate(tight) && !degenerate(norm_r) {
        return false;
    }
    for sp in &path.subpaths {
        if sp.points.iter().any(|pt| norm_r.contains(pt.anchor)) {
            return true;
        }
    }
    let edges = [
        Line::new((norm_r.x0, norm_r.y0), (norm_r.x1, norm_r.y0)),
        Line::new((norm_r.x1, norm_r.y0), (norm_r.x1, norm_r.y1)),
        Line::new((norm_r.x1, norm_r.y1), (norm_r.x0, norm_r.y1)),
        Line::new((norm_r.x0, norm_r.y1), (norm_r.x0, norm_r.y0)),
    ];
    path.to_bezpath().segments().any(|seg| {
        edges
            .iter()
            .any(|edge| !seg.intersect_line(*edge).is_empty())
    })
}

fn closed_bezpath(path: &BezPath) -> Cow<'_, BezPath> {
    let mut open = false;
    let mut needs_close = false;
    for el in path.elements() {
        match el {
            PathEl::MoveTo(_) => {
                needs_close |= open;
                open = true;
            }
            PathEl::ClosePath => open = false,
            _ => {}
        }
    }
    if !(needs_close || open) {
        return Cow::Borrowed(path);
    }
    let mut out = BezPath::new();
    let mut is_open = false;
    for &el in path.elements() {
        match el {
            PathEl::MoveTo(_) => {
                if is_open {
                    out.close_path();
                }
                is_open = true;
            }
            PathEl::ClosePath => is_open = false,
            _ => {}
        }
        out.push(el);
    }
    if is_open {
        out.close_path();
    }
    Cow::Owned(out)
}
