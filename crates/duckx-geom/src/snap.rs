//! Pure snapping math primitives shared by future Smart Guides, grid snap, and pen/drag tools.

use kurbo::{PathSeg, Point, Rect, Vec2};

/// Alignment axis for smart guides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Axis {
    X,
    Y,
}

/// Classification of a snap target for visual guide styling and labels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SnapKind {
    Anchor,
    Center,
    Edge,
    Path,
    Grid,
    Guide,
}

/// A world-space path segment paired with its bounding box for spatial snap filtering.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapSegment {
    pub bounds: Rect,
    pub seg: PathSeg,
}

/// Snaps a scalar coordinate `v` to a lattice with `spacing` and `origin`.
pub fn snap_to_grid(v: f64, spacing: f64, origin: f64) -> f64 {
    if !spacing.is_finite() || spacing <= 0.0 {
        return v;
    }
    ((v - origin) / spacing).round() * spacing + origin
}

/// Snaps a 2D point to an origin-aligned square grid of `spacing`.
pub fn snap_point_to_grid(p: Point, spacing: f64) -> Point {
    Point::new(
        snap_to_grid(p.x, spacing, 0.0),
        snap_to_grid(p.y, spacing, 0.0),
    )
}

/// Finds the closest target coordinate within `tol` of `v`, returning `(target, delta)`.
pub fn closest_target(
    v: f64,
    targets: impl IntoIterator<Item = f64>,
    tol: f64,
) -> Option<(f64, f64)> {
    targets
        .into_iter()
        .map(|t| (t, t - v))
        .filter(|(_, d)| d.is_finite() && d.abs() <= tol)
        .min_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
}

/// Constrains delta vector `v` to the nearest multiple of `step_deg` degrees (e.g., 45° for Shift).
pub fn constrain_angle(v: Vec2, step_deg: f64) -> Vec2 {
    let len = v.hypot();
    if len <= 1e-9 || !step_deg.is_finite() || step_deg <= 0.0 {
        return v;
    }
    let step = step_deg.to_radians();
    let angle = (v.y.atan2(v.x) / step).round() * step;
    let (sin, cos) = angle.sin_cos();
    Vec2::new(len * cos, len * sin)
}
