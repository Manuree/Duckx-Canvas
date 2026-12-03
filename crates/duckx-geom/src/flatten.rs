//! Safe bounded curve flattening to protect against pathological SVG control polygons.

use kurbo::{PathEl, Point};

/// Maximum line segments emitted for a single curve segment.
pub const MAX_FLATTEN_PER_CURVE: f64 = 4096.0;

/// Curves with control polygon length or coordinates above this fall back to straight lines.
pub const MAX_FLATTEN_LENGTH: f64 = 1e60;

/// Flattens `path` with `tolerance`, raising per-curve tolerance when necessary so no single
/// curve can allocate unbounded memory or exceed [`MAX_FLATTEN_PER_CURVE`] segments.
pub fn flatten(
    path: impl IntoIterator<Item = PathEl>,
    tolerance: f64,
    mut callback: impl FnMut(PathEl),
) {
    let tolerance = if tolerance.is_finite() && tolerance > 0.0 {
        tolerance
    } else {
        0.1
    };
    let mut last: Option<Point> = None;
    let mut start: Option<Point> = None;
    for el in path {
        let (from, to, length) = match el {
            PathEl::MoveTo(p) => {
                last = Some(p);
                start = Some(p);
                callback(el);
                continue;
            }
            PathEl::LineTo(p) => {
                last = Some(p);
                callback(el);
                continue;
            }
            PathEl::ClosePath => {
                last = start;
                callback(el);
                continue;
            }
            PathEl::QuadTo(a, b) => (last, b, last.map(|p| p.distance(a) + a.distance(b))),
            PathEl::CurveTo(a, b, c) => (
                last,
                c,
                last.map(|p| p.distance(a) + a.distance(b) + b.distance(c)),
            ),
        };
        last = Some(to);
        let (Some(from), Some(length)) = (from, length) else {
            continue;
        };
        let far = |p: Point| !(p.x.abs() <= MAX_FLATTEN_LENGTH && p.y.abs() <= MAX_FLATTEN_LENGTH);
        let controls_far = match el {
            PathEl::QuadTo(a, _) => far(a),
            PathEl::CurveTo(a, b, _) => far(a) || far(b),
            _ => false,
        };
        if !length.is_finite()
            || length > MAX_FLATTEN_LENGTH
            || far(from)
            || far(to)
            || controls_far
        {
            callback(PathEl::LineTo(to));
            continue;
        }
        let tol = tolerance.max(length / (MAX_FLATTEN_PER_CURVE * MAX_FLATTEN_PER_CURVE));
        kurbo::flatten([PathEl::MoveTo(from), el], tol, |e| {
            if !matches!(e, PathEl::MoveTo(_)) {
                callback(e);
            }
        });
    }
}
