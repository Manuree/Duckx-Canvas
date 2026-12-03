use duckx_geom::hit::fill_contains;
use duckx_geom::{FillRule, PathAnchor, PathData, Point, Rect, Shape, SubPath};

use crate::sweep::MAX_SWEEP_SEGMENTS;
use crate::{
    BooleanEngine, BooleanOp, LinesweeperEngine, PathfinderOp, PolygonEngine, boolean, pathfinder,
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
