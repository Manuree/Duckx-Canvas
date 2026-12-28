use kurbo::{Affine, BezPath, ParamCurve, PathEl, Point, Rect, Vec2};

use crate::flatten::flatten;
use crate::hit::{
    fill_contains, intersects_rect, nearest_on_path, stroke_contains, stroke_contains_aligned,
};
use crate::path::{FillRule, PathAnchor, PathData, StrokeAlign, SubPath};
use crate::snap::{closest_target, constrain_angle, snap_point_to_grid, snap_to_grid};

fn rect_subpath(x0: f64, y0: f64, x1: f64, y1: f64, ccw: bool) -> SubPath {
    let pts = if ccw {
        vec![
            PathAnchor::corner(Point::new(x0, y0)),
            PathAnchor::corner(Point::new(x0, y1)),
            PathAnchor::corner(Point::new(x1, y1)),
            PathAnchor::corner(Point::new(x1, y0)),
        ]
    } else {
        vec![
            PathAnchor::corner(Point::new(x0, y0)),
            PathAnchor::corner(Point::new(x1, y0)),
            PathAnchor::corner(Point::new(x1, y1)),
            PathAnchor::corner(Point::new(x0, y1)),
        ]
    };
    SubPath::new(pts, true)
}

#[test]
fn hole_hit_test_respects_fill_rule_and_winding() {
    // Same winding (both clockwise)
    let same_winding_eo = PathData::new(
        vec![
            rect_subpath(0.0, 0.0, 100.0, 100.0, false),
            rect_subpath(25.0, 25.0, 75.0, 75.0, false),
        ],
        FillRule::EvenOdd,
    );
    let bez_eo = same_winding_eo.to_bezpath();
    assert!(fill_contains(
        &bez_eo,
        FillRule::EvenOdd,
        Point::new(10.0, 10.0)
    ));
    assert!(!fill_contains(
        &bez_eo,
        FillRule::EvenOdd,
        Point::new(50.0, 50.0)
    ));
    assert!(!fill_contains(
        &bez_eo,
        FillRule::EvenOdd,
        Point::new(120.0, 50.0)
    ));

    // NonZero with same winding fills the center
    assert!(fill_contains(
        &bez_eo,
        FillRule::NonZero,
        Point::new(50.0, 50.0)
    ));

    // NonZero with opposite winding carves out the hole
    let opp_winding_nz = PathData::new(
        vec![
            rect_subpath(0.0, 0.0, 100.0, 100.0, false),
            rect_subpath(25.0, 25.0, 75.0, 75.0, true),
        ],
        FillRule::NonZero,
    );
    let bez_nz = opp_winding_nz.to_bezpath();
    assert!(fill_contains(
        &bez_nz,
        FillRule::NonZero,
        Point::new(10.0, 10.0)
    ));
    assert!(!fill_contains(
        &bez_nz,
        FillRule::NonZero,
        Point::new(50.0, 50.0)
    ));
}

#[test]
fn tight_bounds_is_tighter_than_control_bounds_when_handles_overshoot() {
    // Curve from (0, 0) to (100, 0) with handles at (0, 120) and (100, 120).
    // Control bounds reaches y = 120, while the cubic reaches y = 0.75 * 120 = 90.
    let sp = SubPath::new(
        vec![
            PathAnchor::with_handles(Point::new(0.0, 0.0), None, Some(Vec2::new(0.0, 120.0))),
            PathAnchor::with_handles(Point::new(100.0, 0.0), Some(Vec2::new(0.0, 120.0)), None),
        ],
        false,
    );
    let path = PathData::single(sp, FillRule::EvenOdd);
    let ctrl = path.control_bounds().unwrap();
    let tight = path.tight_bounds().unwrap();
    assert!((ctrl.y1 - 120.0).abs() < 1e-6);
    assert!(
        (tight.y1 - 90.0).abs() < 1e-4,
        "expected 90, got {}",
        tight.y1
    );
    assert!(tight.y1 < ctrl.y1);
}

#[test]
fn bezpath_and_svg_d_round_trip_including_quad_and_holes() {
    let mut bp = BezPath::new();
    bp.move_to((0.0, 0.0));
    bp.line_to((100.0, 0.0));
    bp.quad_to((120.0, 50.0), (100.0, 100.0));
    bp.line_to((0.0, 100.0));
    bp.close_path();

    bp.move_to((20.0, 20.0));
    bp.line_to((80.0, 20.0));
    bp.line_to((80.0, 80.0));
    bp.line_to((20.0, 80.0));
    bp.close_path();

    let data = PathData::from_bezpath(&bp, FillRule::EvenOdd);
    assert!(data.is_valid());
    assert!(data.is_compound());
    assert_eq!(data.subpaths.len(), 2);

    let d = data.to_svg_d();
    assert!(d.contains('C'));
    assert!(d.contains('Z'));

    let re_bp = data.to_bezpath();
    assert!(fill_contains(
        &re_bp,
        FillRule::EvenOdd,
        Point::new(10.0, 50.0)
    ));
    assert!(!fill_contains(
        &re_bp,
        FillRule::EvenOdd,
        Point::new(50.0, 50.0)
    ));
}

#[test]
fn make_and_release_compound_preserve_contours() {
    let a = PathData::single(rect_subpath(0.0, 0.0, 50.0, 50.0, false), FillRule::EvenOdd);
    let b = PathData::single(
        rect_subpath(10.0, 10.0, 40.0, 40.0, false),
        FillRule::EvenOdd,
    );
    let compound = PathData::make_compound([a, b], FillRule::EvenOdd).unwrap();
    assert_eq!(compound.subpaths.len(), 2);
    let released = compound.release_compound();
    assert_eq!(released.len(), 2);
    assert!(!released[0].is_compound());
    assert!(!released[1].is_compound());
}

#[test]
fn nearest_stroke_and_marquee_checks() {
    let path = PathData::single(
        rect_subpath(0.0, 0.0, 100.0, 100.0, false),
        FillRule::EvenOdd,
    );
    let hit = nearest_on_path(&path, Point::new(50.0, 3.0)).unwrap();
    assert!((hit.point.x - 50.0).abs() < 1e-6);
    assert!(hit.point.y.abs() < 1e-6);
    assert!((hit.distance - 3.0).abs() < 1e-6);

    let bez = path.to_bezpath();
    assert!(stroke_contains(&bez, 4.0, 1.0, Point::new(50.0, 2.5)));
    assert!(!stroke_contains(&bez, 4.0, 1.0, Point::new(50.0, 50.0)));

    // Marquee inside filled rect without touching edges or anchors should NOT intersect
    assert!(!intersects_rect(&path, Rect::new(20.0, 20.0, 80.0, 80.0)));
    // Marquee crossing an edge intersects
    assert!(intersects_rect(&path, Rect::new(50.0, -10.0, 110.0, 20.0)));
}

#[test]
fn rounded_corners_and_safe_flatten_work() {
    let path = PathData::single(
        rect_subpath(0.0, 0.0, 100.0, 60.0, false),
        FillRule::EvenOdd,
    );
    let rounded = path.with_rounded_corners(10.0, Vec2::new(1.0, 1.0));
    assert_eq!(rounded.subpaths[0].points.len(), 8);

    // Safe flatten on absurdly large coordinates falls back to line without OOM/panic
    let mut emitted = Vec::new();
    flatten(
        [
            PathEl::MoveTo(Point::ZERO),
            PathEl::CurveTo(
                Point::new(1e80, 1e80),
                Point::new(1e80, 0.0),
                Point::new(10.0, 10.0),
            ),
        ],
        0.1,
        |el| emitted.push(el),
    );
    assert_eq!(emitted.len(), 2);
    assert!(matches!(emitted[1], PathEl::LineTo(_)));
}

#[test]
fn snap_math_helpers() {
    assert_eq!(snap_to_grid(13.0, 10.0, 0.0), 10.0);
    assert_eq!(snap_to_grid(16.0, 10.0, 3.0), 13.0);
    assert_eq!(
        snap_point_to_grid(Point::new(12.0, 18.0), 10.0),
        Point::new(10.0, 20.0)
    );
    assert_eq!(
        closest_target(10.0, [0.0, 11.2, 9.5], 2.0),
        Some((9.5, -0.5))
    );
    let c = constrain_angle(Vec2::new(10.0, 9.0), 45.0);
    assert!((c.x - c.y).abs() < 1e-6);

    let shifted = PathData::single(
        rect_subpath(10.0, 20.0, 50.0, 60.0, false),
        FillRule::EvenOdd,
    )
    .transformed(Affine::translate((5.0, -5.0)));
    let b = shifted.control_bounds().unwrap();
    assert!((b.x0 - 15.0).abs() < 1e-6 && (b.y0 - 15.0).abs() < 1e-6);
}

#[test]
fn round_corners_skips_smooth_points_and_preserves_adjacent_bezier_curves() {
    // 1. Smooth closed oval: every anchor has collinear opposite handles (180°).
    let mut oval = SubPath::new(
        vec![
            PathAnchor::with_handles(
                Point::new(50.0, 0.0),
                Some(Vec2::new(-28.0, 0.0)),
                Some(Vec2::new(28.0, 0.0)),
            ),
            PathAnchor::with_handles(
                Point::new(100.0, 50.0),
                Some(Vec2::new(0.0, -28.0)),
                Some(Vec2::new(0.0, 28.0)),
            ),
            PathAnchor::with_handles(
                Point::new(50.0, 100.0),
                Some(Vec2::new(28.0, 0.0)),
                Some(Vec2::new(-28.0, 0.0)),
            ),
            PathAnchor::with_handles(
                Point::new(0.0, 50.0),
                Some(Vec2::new(0.0, 28.0)),
                Some(Vec2::new(0.0, -28.0)),
            ),
        ],
        true,
    );
    let oval_orig = oval.clone();
    assert!(oval.round_corners(&[0, 1, 2, 3], 12.0).is_none());
    assert_eq!(oval, oval_orig);

    // 2. Curved teardrop: top-left & top-right are curved, bottom (index 2) is a sharp corner.
    let mut teardrop = SubPath::new(
        vec![
            PathAnchor::with_handles(
                Point::new(20.0, 20.0),
                Some(Vec2::new(-20.0, 20.0)),
                Some(Vec2::new(25.0, -20.0)),
            ),
            PathAnchor::with_handles(
                Point::new(80.0, 20.0),
                Some(Vec2::new(-25.0, -20.0)),
                Some(Vec2::new(20.0, 20.0)),
            ),
            PathAnchor::corner(Point::new(50.0, 100.0)),
        ],
        true,
    );
    let orig_seg_in = teardrop.segment(1);
    let orig_seg_out = teardrop.segment(2);
    let selected = teardrop
        .round_corners(&[2], 12.0)
        .expect("teardrop bottom should round");
    assert_eq!(teardrop.points.len(), 4);
    assert_eq!(selected, vec![2, 3]);
    // Adjacent curved arms stay intact and non-None.
    assert!(teardrop.points[1].handle_out.is_some());
    assert!(teardrop.points[2].handle_in.is_some());
    assert!(teardrop.points[2].handle_out.is_some());
    assert!(teardrop.points[3].handle_in.is_some());
    assert!(teardrop.points[3].handle_out.is_some());
    assert!(teardrop.points[0].handle_in.is_some());

    // Trim junction points sit accurately on the original incoming/outgoing Bézier curves.
    let before = teardrop.points[2].anchor;
    let after = teardrop.points[3].anchor;
    let min_in = (0..=200)
        .map(|k| orig_seg_in.eval(k as f64 / 200.0).distance(before))
        .fold(f64::INFINITY, f64::min);
    let min_out = (0..=200)
        .map(|k| orig_seg_out.eval(k as f64 / 200.0).distance(after))
        .fold(f64::INFINITY, f64::min);
    assert!(
        min_in < 0.6,
        "before anchor not on original incoming curve: {min_in}"
    );
    assert!(
        min_out < 0.6,
        "after anchor not on original outgoing curve: {min_out}"
    );
}

#[test]
fn stroke_contains_aligned_distinguishes_center_inner_and_outer() {
    let rect = PathData::single(
        SubPath::new(
            vec![
                PathAnchor::corner(Point::new(0.0, 0.0)),
                PathAnchor::corner(Point::new(100.0, 0.0)),
                PathAnchor::corner(Point::new(100.0, 40.0)),
                PathAnchor::corner(Point::new(0.0, 40.0)),
            ],
            true,
        ),
        FillRule::EvenOdd,
    );
    let bez = rect.to_bezpath();
    let inside_band = Point::new(50.0, 6.0);
    let outside_band = Point::new(50.0, -6.0);
    let center_hole = Point::new(50.0, 20.0);

    // Center (width 8 => 4px inside, 4px outside, tol 0.5)
    assert!(!stroke_contains_aligned(
        &bez,
        FillRule::EvenOdd,
        8.0,
        StrokeAlign::Center,
        0.5,
        inside_band
    ));
    assert!(!stroke_contains_aligned(
        &bez,
        FillRule::EvenOdd,
        8.0,
        StrokeAlign::Center,
        0.5,
        outside_band
    ));
    assert!(stroke_contains_aligned(
        &bez,
        FillRule::EvenOdd,
        8.0,
        StrokeAlign::Center,
        0.5,
        Point::new(50.0, 3.0)
    ));
    assert!(stroke_contains_aligned(
        &bez,
        FillRule::EvenOdd,
        8.0,
        StrokeAlign::Center,
        0.5,
        Point::new(50.0, -3.0)
    ));

    // Inner (width 8 => 0..8px inside only)
    assert!(stroke_contains_aligned(
        &bez,
        FillRule::EvenOdd,
        8.0,
        StrokeAlign::Inner,
        0.5,
        inside_band
    ));
    assert!(!stroke_contains_aligned(
        &bez,
        FillRule::EvenOdd,
        8.0,
        StrokeAlign::Inner,
        0.5,
        outside_band
    ));
    assert!(!stroke_contains_aligned(
        &bez,
        FillRule::EvenOdd,
        8.0,
        StrokeAlign::Inner,
        0.5,
        center_hole
    ));

    // Outer (width 8 => 0..8px outside only)
    assert!(!stroke_contains_aligned(
        &bez,
        FillRule::EvenOdd,
        8.0,
        StrokeAlign::Outer,
        0.5,
        inside_band
    ));
    assert!(stroke_contains_aligned(
        &bez,
        FillRule::EvenOdd,
        8.0,
        StrokeAlign::Outer,
        0.5,
        outside_band
    ));
    assert!(!stroke_contains_aligned(
        &bez,
        FillRule::EvenOdd,
        8.0,
        StrokeAlign::Outer,
        0.5,
        center_hole
    ));
}

#[test]
fn path_data_from_svg_d_parses_curves_subpaths_and_errors() {
    // Cubic closed contour
    let cubic = PathData::from_svg_d(
        "M 10 20 C 20 0 40 0 50 20 C 50 40 10 40 10 20 Z",
        FillRule::NonZero,
    )
    .expect("cubic svg path");
    assert_eq!(cubic.subpaths.len(), 1);
    assert!(cubic.subpaths[0].closed);
    assert_eq!(cubic.fill_rule, FillRule::NonZero);
    assert!(cubic.subpaths[0].points.len() >= 2);

    // Quadratic elevated to cubic
    let quad = PathData::from_svg_d("M 0 0 Q 50 50 100 0", FillRule::EvenOdd).expect("quad");
    assert_eq!(quad.subpaths.len(), 1);
    assert!(!quad.subpaths[0].closed);
    assert!(
        quad.subpaths[0]
            .points
            .iter()
            .any(|p| p.handle_in.is_some() || p.handle_out.is_some())
    );

    // Multiple subpaths
    let multi = PathData::from_svg_d(
        "M 0 0 L 10 0 L 10 10 Z M 20 20 L 30 20 L 30 30 Z",
        FillRule::EvenOdd,
    )
    .expect("multi");
    assert_eq!(multi.subpaths.len(), 2);

    // Errors
    assert!(PathData::from_svg_d("   ", FillRule::EvenOdd).is_err());
    assert!(PathData::from_svg_d("M 10 10", FillRule::EvenOdd).is_err());
    assert!(PathData::from_svg_d("NOT_VALID_SVG", FillRule::EvenOdd).is_err());
}
