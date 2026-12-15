//! Smooth connector curves shared by Flow rendering, hit-testing, and export.

use kurbo::{CubicBez, Point, Vec2};

/// Handle length as a fraction of the endpoint distance.
pub const FLOW_HANDLE_RATIO: f64 = 0.45;
/// Shortest handle, so short links still leave and enter along their normals.
pub const FLOW_MIN_HANDLE: f64 = 24.0;

/// Cubic that leaves `a` along `a_dir` and enters `b` against `b_dir`.
///
/// `a_dir` and `b_dir` are outward directions at each end. Zero directions fall
/// back to the straight chord so the curve never collapses into a cusp.
pub fn flow_cubic(a: Point, a_dir: Vec2, b: Point, b_dir: Vec2) -> CubicBez {
    let chord = b - a;
    let dist = chord.hypot();
    let handle = (dist * FLOW_HANDLE_RATIO).max(FLOW_MIN_HANDLE);
    let chord_dir = unit_or(chord, Vec2::new(1.0, 0.0));
    let a_dir = unit_or(a_dir, chord_dir);
    let b_dir = unit_or(b_dir, -chord_dir);
    CubicBez::new(a, a + a_dir * handle, b + b_dir * handle, b)
}

fn unit_or(v: Vec2, fallback: Vec2) -> Vec2 {
    let len = v.hypot();
    if len.is_finite() && len > 1e-9 {
        v / len
    } else {
        fallback
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::ParamCurve;

    #[test]
    fn handles_follow_outward_directions() {
        let c = flow_cubic(
            Point::new(0.0, 0.0),
            Vec2::new(1.0, 0.0),
            Point::new(200.0, 100.0),
            Vec2::new(-1.0, 0.0),
        );
        assert!(c.p1.x > 0.0 && (c.p1.y).abs() < 1e-9);
        assert!(c.p2.x < 200.0 && (c.p2.y - 100.0).abs() < 1e-9);
        assert_eq!(c.eval(0.0), Point::new(0.0, 0.0));
        assert_eq!(c.eval(1.0), Point::new(200.0, 100.0));
    }

    #[test]
    fn short_links_keep_a_minimum_handle() {
        let c = flow_cubic(
            Point::ZERO,
            Vec2::new(0.0, -1.0),
            Point::new(10.0, 0.0),
            Vec2::new(0.0, -1.0),
        );
        assert!((c.p1.y + FLOW_MIN_HANDLE).abs() < 1e-9);
    }

    #[test]
    fn zero_directions_fall_back_to_the_chord() {
        let c = flow_cubic(Point::ZERO, Vec2::ZERO, Point::new(100.0, 0.0), Vec2::ZERO);
        assert!(c.p1.x > 0.0 && c.p2.x < 100.0);
    }
}
