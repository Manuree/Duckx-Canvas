use duckx_geom::hit::fill_contains;
use duckx_geom::{
    FillRule, PathAnchor, PathData, Point, Rect, Shape, StrokeAlign, StrokeCap, StrokeJoin, SubPath,
};

use crate::sweep::MAX_SWEEP_SEGMENTS;
use crate::{
    BooleanEngine, BooleanOp, LinesweeperEngine, PathfinderOp, PolygonEngine, StrokeStyle, boolean,
    outline_stroke, outline_stroke_with_style, pathfinder,
};

fn rect_path(x0: f64, y0: f64, x1: f64, y1: f64) -> PathData {
    let path = Rect::new(x0, y0, x1, y1).to_path(1e-6);
    PathData::from_bezpath(&path, FillRule::NonZero)
}

fn abs_area(path: &PathData) -> f64 {
    path.to_bezpath().area().abs()
}

fn approx(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1.0,
        "area {actual} != {expected}"
    );
}

#[test]
fn union_area_matches_inclusion_exclusion() {
    let a = rect_path(0.0, 0.0, 100.0, 100.0);
    let b = rect_path(50.0, 0.0, 150.0, 100.0);
    let primary = LinesweeperEngine
        .boolean(BooleanOp::Union, &[a.clone(), b.clone()], 1e-3)
        .expect("curve sweep");
    let union = boolean(BooleanOp::Union, &[a.clone(), b.clone()], 1e-3).unwrap();
    approx(abs_area(&primary), abs_area(&union));
    let intersection = boolean(BooleanOp::Intersect, &[a.clone(), b.clone()], 1e-3).unwrap();
    let expected = abs_area(&a) + abs_area(&b) - abs_area(&intersection);
    approx(abs_area(&union), expected);
    approx(abs_area(&union), 15_000.0);
    approx(abs_area(&intersection), 5_000.0);
}

#[test]
fn subtract_concentric_rects_leaves_a_hole() {
    let outer = rect_path(0.0, 0.0, 100.0, 100.0);
    let inner = rect_path(25.0, 25.0, 75.0, 75.0);
    let result = boolean(BooleanOp::Subtract, &[outer, inner], 1e-3).unwrap();
    let filled = result.to_bezpath();
    let center_outside = !fill_contains(&filled, FillRule::EvenOdd, Point::new(50.0, 50.0));
    assert!(result.is_compound() || center_outside);
    assert!(center_outside);
    assert!(fill_contains(
        &filled,
        FillRule::EvenOdd,
        Point::new(10.0, 10.0),
    ));
    approx(abs_area(&result), 7_500.0);
}

#[test]
fn union_of_disjoint_rects_keeps_both_regions() {
    let a = rect_path(0.0, 0.0, 10.0, 10.0);
    let b = rect_path(30.0, 0.0, 40.0, 10.0);
    let union = boolean(BooleanOp::Union, &[a, b], 1e-3).unwrap();
    assert!(union.subpaths.len() >= 2);
    approx(abs_area(&union), 200.0);
}

#[test]
fn union_of_identical_rects_matches_one_shape() {
    let rect = rect_path(0.0, 0.0, 80.0, 40.0);
    let union = boolean(BooleanOp::Union, &[rect.clone(), rect.clone()], 1e-3).unwrap();
    approx(abs_area(&union), abs_area(&rect));
}

#[test]
fn divide_overlapping_rects_yields_more_than_one_fragment() {
    let a = rect_path(0.0, 0.0, 100.0, 100.0);
    let b = rect_path(40.0, 40.0, 140.0, 140.0);
    let swept = LinesweeperEngine
        .pathfinder(PathfinderOp::Divide, &[a.clone(), b.clone()], 1e-3)
        .expect("curve sweep");
    assert!(swept.len() > 1);
    let parts = pathfinder(PathfinderOp::Divide, &[a.clone(), b.clone()], 1e-3).unwrap();
    assert!(parts.len() > 1);
    let union = boolean(BooleanOp::Union, &[a, b], 1e-3).unwrap();
    let covered: f64 = parts.iter().map(abs_area).sum();
    approx(covered, abs_area(&union));
}

#[test]
fn polygon_engine_matches_inclusion_exclusion() {
    let a = rect_path(0.0, 0.0, 100.0, 100.0);
    let b = rect_path(60.0, 20.0, 160.0, 80.0);
    let union = PolygonEngine
        .boolean(BooleanOp::Union, &[a.clone(), b.clone()], 0.1)
        .unwrap();
    let intersection = PolygonEngine
        .boolean(BooleanOp::Intersect, &[a.clone(), b.clone()], 0.1)
        .unwrap();
    let expected = abs_area(&a) + abs_area(&b) - abs_area(&intersection);
    approx(abs_area(&union), expected);
}

#[test]
fn oversized_input_falls_back_to_the_polygon_engine() {
    let per_edge = MAX_SWEEP_SEGMENTS / 4 + 8;
    let mut points = Vec::with_capacity(per_edge * 4);
    let push_edge = |points: &mut Vec<PathAnchor>, x0, y0, x1, y1| {
        for step in 0..per_edge {
            let t = step as f64 / per_edge as f64;
            points.push(PathAnchor::corner(Point::new(
                x0 + (x1 - x0) * t,
                y0 + (y1 - y0) * t,
            )));
        }
    };
    push_edge(&mut points, 0.0, 0.0, 100.0, 0.0);
    push_edge(&mut points, 100.0, 0.0, 100.0, 100.0);
    push_edge(&mut points, 100.0, 100.0, 0.0, 100.0);
    push_edge(&mut points, 0.0, 100.0, 0.0, 0.0);
    let dense = PathData::single(SubPath::new(points, true), FillRule::NonZero);
    let other = rect_path(50.0, 50.0, 150.0, 150.0);
    let primary =
        LinesweeperEngine.boolean(BooleanOp::Union, &[dense.clone(), other.clone()], 0.25);
    assert!(matches!(primary, Err(crate::PathOpError::TooComplex)));

    let union = boolean(BooleanOp::Union, &[dense, other], 0.25).unwrap();
    approx(abs_area(&union), 17_500.0);
}

#[test]
fn empty_input_is_rejected_without_a_fallback_path() {
    let err = boolean(BooleanOp::Union, &[], 0.1).unwrap_err();
    assert!(matches!(err, crate::PathOpError::EmptyInput));
}

fn contains(path: &PathData, x: f64, y: f64) -> bool {
    fill_contains(&path.to_bezpath(), path.fill_rule, Point::new(x, y))
}

#[test]
fn trim_drops_a_fully_covered_back_path() {
    let back = rect_path(40.0, 40.0, 60.0, 60.0);
    let front = rect_path(0.0, 0.0, 100.0, 100.0);
    let divided = pathfinder(PathfinderOp::Divide, &[back.clone(), front.clone()], 1e-3).unwrap();
    let trimmed = pathfinder(PathfinderOp::Trim, &[back.clone(), front.clone()], 1e-3).unwrap();
    let merged = pathfinder(PathfinderOp::Merge, &[back, front], 1e-3).unwrap();
    assert!(divided.len() > trimmed.len());
    assert_eq!(trimmed.len(), 1);
    assert_eq!(merged.len(), trimmed.len());
    approx(abs_area(&trimmed[0]), 10_000.0);
    approx(abs_area(&merged[0]), abs_area(&trimmed[0]));
    assert!(contains(&trimmed[0], 50.0, 50.0));
    assert!(contains(&trimmed[0], 10.0, 10.0));
}

#[test]
fn trim_keeps_the_uncovered_back_and_the_whole_front() {
    let back = rect_path(0.0, 0.0, 100.0, 100.0);
    let front = rect_path(40.0, 40.0, 140.0, 140.0);
    let divided = pathfinder(PathfinderOp::Divide, &[back.clone(), front.clone()], 1e-3).unwrap();
    let trimmed = pathfinder(PathfinderOp::Trim, &[back.clone(), front.clone()], 1e-3).unwrap();
    assert!(divided.len() > trimmed.len());
    assert_eq!(trimmed.len(), 2);
    let back_piece = trimmed
        .iter()
        .find(|path| contains(path, 10.0, 10.0))
        .expect("uncovered back");
    assert!(!contains(back_piece, 50.0, 50.0));
    let front_piece = trimmed
        .iter()
        .find(|path| contains(path, 120.0, 120.0))
        .expect("front");
    assert!(contains(front_piece, 50.0, 50.0));
    let union = boolean(BooleanOp::Union, &[back, front], 1e-3).unwrap();
    let covered: f64 = trimmed.iter().map(abs_area).sum();
    approx(covered, abs_area(&union));
}

#[test]
fn crop_keeps_only_the_back_inside_the_front() {
    let back = rect_path(0.0, 0.0, 100.0, 100.0);
    let front = rect_path(40.0, 0.0, 140.0, 100.0);
    for parts in [
        pathfinder(PathfinderOp::Crop, &[back.clone(), front.clone()], 1e-3).unwrap(),
        PolygonEngine
            .pathfinder(PathfinderOp::Crop, &[back, front], 0.1)
            .unwrap(),
    ] {
        assert_eq!(parts.len(), 1);
        approx(abs_area(&parts[0]), 6_000.0);
        assert!(contains(&parts[0], 50.0, 50.0));
        assert!(!contains(&parts[0], 10.0, 50.0));
        assert!(!contains(&parts[0], 120.0, 50.0));
    }
}

#[test]
fn outline_stroke_of_a_line_and_a_rect_has_positive_area() {
    let line = PathData::single(
        SubPath::new(
            vec![
                PathAnchor::corner(Point::new(0.0, 0.0)),
                PathAnchor::corner(Point::new(100.0, 0.0)),
            ],
            false,
        ),
        FillRule::EvenOdd,
    );
    let stroked = outline_stroke(&line, 10.0, StrokeCap::Butt, StrokeJoin::Miter, 0.25).unwrap();
    assert!(abs_area(&stroked) > 100.0);
    approx(abs_area(&stroked), 1_000.0);

    let rect = rect_path(0.0, 0.0, 100.0, 100.0);
    let band = outline_stroke(&rect, 10.0, StrokeCap::Butt, StrokeJoin::Miter, 0.25).unwrap();
    assert!(abs_area(&band) > 100.0);

    let zero = outline_stroke(&line, 0.0, StrokeCap::Butt, StrokeJoin::Bevel, 0.25).unwrap_err();
    assert!(matches!(zero, crate::PathOpError::EngineFailed(_)));
    let empty = outline_stroke(
        &PathData::default(),
        4.0,
        StrokeCap::Round,
        StrokeJoin::Round,
        0.25,
    )
    .unwrap_err();
    assert!(matches!(empty, crate::PathOpError::EmptyInput));
}

#[test]
fn outline_stroke_with_style_supports_inner_and_outer_on_rect() {
    let rect = rect_path(0.0, 0.0, 100.0, 40.0);

    let inner = outline_stroke_with_style(
        &rect,
        StrokeStyle {
            width: 8.0,
            cap: StrokeCap::Butt,
            join: StrokeJoin::Miter,
            miter_limit: 4.0,
            align: StrokeAlign::Inner,
            dash: None,
        },
        0.25,
    )
    .unwrap();
    let inner_bounds = inner.tight_bounds().unwrap();
    assert!((inner_bounds.x0 - 0.0).abs() < 0.25);
    assert!((inner_bounds.y0 - 0.0).abs() < 0.25);
    assert!((inner_bounds.x1 - 100.0).abs() < 0.25);
    assert!((inner_bounds.y1 - 40.0).abs() < 0.25);
    approx(abs_area(&inner), 100.0 * 40.0 - 84.0 * 24.0);

    let outer = outline_stroke_with_style(
        &rect,
        StrokeStyle {
            width: 8.0,
            cap: StrokeCap::Butt,
            join: StrokeJoin::Miter,
            miter_limit: 4.0,
            align: StrokeAlign::Outer,
            dash: None,
        },
        0.25,
    )
    .unwrap();
    let outer_bounds = outer.tight_bounds().unwrap();
    assert!((outer_bounds.x0 - (-8.0)).abs() < 0.25);
    assert!((outer_bounds.y0 - (-8.0)).abs() < 0.25);
    assert!((outer_bounds.x1 - 108.0).abs() < 0.25);
    assert!((outer_bounds.y1 - 48.0).abs() < 0.25);
    approx(abs_area(&outer), 116.0 * 56.0 - 100.0 * 40.0);

    // Wide inner stroke clamps cleanly to the filled rect.
    let wide_rect = rect_path(0.0, 0.0, 40.0, 40.0);
    let clamped = outline_stroke_with_style(
        &wide_rect,
        StrokeStyle {
            width: 30.0,
            cap: StrokeCap::Butt,
            join: StrokeJoin::Miter,
            miter_limit: 4.0,
            align: StrokeAlign::Inner,
            dash: None,
        },
        0.25,
    )
    .unwrap();
    approx(abs_area(&clamped), 1600.0);
}

#[test]
fn outline_stroke_with_style_respects_compound_evenodd_holes_and_polygon_fallback() {
    // Both contours clockwise -> only EvenOdd treats inner 40..60 square as a hole.
    let cw_square = |x0: f64, y0: f64, x1: f64, y1: f64| {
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
    let donut = PathData::new(
        vec![
            cw_square(0.0, 0.0, 100.0, 100.0),
            cw_square(30.0, 30.0, 70.0, 70.0),
        ],
        FillRule::EvenOdd,
    );

    let inner = outline_stroke_with_style(
        &donut,
        StrokeStyle {
            width: 5.0,
            cap: StrokeCap::Butt,
            join: StrokeJoin::Miter,
            miter_limit: 4.0,
            align: StrokeAlign::Inner,
            dash: None,
        },
        0.25,
    )
    .unwrap();
    let inner_bez = inner.to_bezpath();
    // Inside the filled ring near outer edge & inner edge, NOT inside the center hole or outside outer edge.
    assert!(fill_contains(
        &inner_bez,
        inner.fill_rule,
        Point::new(50.0, 2.5)
    ));
    assert!(fill_contains(
        &inner_bez,
        inner.fill_rule,
        Point::new(50.0, 27.5)
    ));
    assert!(!fill_contains(
        &inner_bez,
        inner.fill_rule,
        Point::new(50.0, 32.5)
    ));
    assert!(!fill_contains(
        &inner_bez,
        inner.fill_rule,
        Point::new(50.0, -2.5)
    ));

    let outer = outline_stroke_with_style(
        &donut,
        StrokeStyle {
            width: 5.0,
            cap: StrokeCap::Butt,
            join: StrokeJoin::Miter,
            miter_limit: 4.0,
            align: StrokeAlign::Outer,
            dash: None,
        },
        0.25,
    )
    .unwrap();
    let outer_bez = outer.to_bezpath();
    assert!(fill_contains(
        &outer_bez,
        outer.fill_rule,
        Point::new(50.0, -2.5)
    ));
    assert!(fill_contains(
        &outer_bez,
        outer.fill_rule,
        Point::new(50.0, 32.5)
    ));
    assert!(!fill_contains(
        &outer_bez,
        outer.fill_rule,
        Point::new(50.0, 2.5)
    ));
    assert!(!fill_contains(
        &outer_bez,
        outer.fill_rule,
        Point::new(50.0, 27.5)
    ));

    // Verify PolygonEngine directly handles mixed NonZero band + EvenOdd donut.
    let band = crate::stroke_bez(
        &donut.to_bezpath(),
        10.0,
        StrokeStyle {
            width: 10.0,
            cap: StrokeCap::Butt,
            join: StrokeJoin::Miter,
            miter_limit: 4.0,
            align: StrokeAlign::Center,
            dash: None,
        },
        0.25,
    );
    let poly_inner = PolygonEngine
        .boolean(BooleanOp::Intersect, &[band, donut], 0.25)
        .unwrap();
    let poly_bez = poly_inner.to_bezpath();
    assert!(fill_contains(
        &poly_bez,
        poly_inner.fill_rule,
        Point::new(50.0, 2.5)
    ));
    assert!(fill_contains(
        &poly_bez,
        poly_inner.fill_rule,
        Point::new(50.0, 27.5)
    ));
    assert!(!fill_contains(
        &poly_bez,
        poly_inner.fill_rule,
        Point::new(50.0, 32.5)
    ));
}

#[test]
fn outline_stroke_with_style_supports_dashes_and_open_paths() {
    let rect = rect_path(0.0, 0.0, 100.0, 40.0);
    let dashed_outer = outline_stroke_with_style(
        &rect,
        StrokeStyle {
            width: 6.0,
            cap: StrokeCap::Butt,
            join: StrokeJoin::Miter,
            miter_limit: 4.0,
            align: StrokeAlign::Outer,
            dash: Some((8.0, 6.0)),
        },
        0.25,
    )
    .unwrap();
    let b = dashed_outer.tight_bounds().unwrap();
    assert!(b.x0 >= -6.5 && b.y0 >= -6.5 && b.x1 <= 106.5 && b.y1 <= 46.5);
    assert!(abs_area(&dashed_outer) > 100.0);

    let line = PathData::single(
        SubPath::new(
            vec![
                PathAnchor::corner(Point::new(0.0, 0.0)),
                PathAnchor::corner(Point::new(100.0, 0.0)),
            ],
            false,
        ),
        FillRule::EvenOdd,
    );
    let open_inner = outline_stroke_with_style(
        &line,
        StrokeStyle {
            width: 10.0,
            cap: StrokeCap::Butt,
            join: StrokeJoin::Miter,
            miter_limit: 4.0,
            align: StrokeAlign::Inner,
            dash: None,
        },
        0.25,
    )
    .unwrap();
    approx(abs_area(&open_inner), 1_000.0);
}
