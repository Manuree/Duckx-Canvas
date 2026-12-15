use duckx_geom::{BezPath, FillRule, PathData, PathEl, Point};
use i_overlay::core::fill_rule::FillRule as OverlayFill;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::overlay::FloatOverlay;

use crate::input::{self, eps_for};
use crate::tidy::tidy;
use crate::{BooleanEngine, BooleanOp, PathOpError, PathfinderOp};

/// Polygon boolean engine used when the curve sweep cannot finish.
///
/// Curves are flattened. The result is a polyline. Straight edges stay straight.
#[derive(Clone, Copy, Debug, Default)]
pub struct PolygonEngine;

const MAX_POLYGON_SEGMENTS: usize = 50_000;

type Pt = [f64; 2];
type Shapes = Vec<Vec<Vec<Pt>>>;

impl BooleanEngine for PolygonEngine {
    fn boolean(
        &self,
        op: BooleanOp,
        inputs: &[PathData],
        tol: f64,
    ) -> Result<PathData, PathOpError> {
        let (shapes, fill, eps) = flatten_inputs(inputs, tol)?;
        let combined = fold_boolean(op, shapes, fill);
        Ok(shapes_to_path(&combined, eps))
    }

    fn pathfinder(
        &self,
        op: PathfinderOp,
        inputs: &[PathData],
        tol: f64,
    ) -> Result<Vec<PathData>, PathOpError> {
        let single = |path: PathData| {
            if path.subpaths.is_empty() {
                Vec::new()
            } else {
                vec![path]
            }
        };
        match op {
            PathfinderOp::Unite => self.boolean(BooleanOp::Union, inputs, tol).map(single),
            PathfinderOp::Subtract => self.boolean(BooleanOp::Subtract, inputs, tol).map(single),
            PathfinderOp::Intersect => self.boolean(BooleanOp::Intersect, inputs, tol).map(single),
            PathfinderOp::Exclude => self.boolean(BooleanOp::Exclude, inputs, tol).map(single),
            PathfinderOp::Divide => {
                let (shapes, fill, eps) = flatten_inputs(inputs, tol)?;
                Ok(divide_shapes(shapes, fill, eps))
            }
            PathfinderOp::Trim | PathfinderOp::Merge => {
                let (shapes, fill, eps) = flatten_inputs(inputs, tol)?;
                Ok(trim_shapes(shapes, fill, eps))
            }
            PathfinderOp::Crop => {
                let (shapes, fill, eps) = flatten_inputs(inputs, tol)?;
                Ok(crop_shapes(shapes, fill, eps))
            }
        }
    }
}

fn flatten_inputs(
    inputs: &[PathData],
    tol: f64,
) -> Result<(Vec<Shapes>, OverlayFill, f64), PathOpError> {
    let prepared = input::prepare(inputs)?;
    if prepared.segments > MAX_POLYGON_SEGMENTS {
        return Err(PathOpError::TooComplex);
    }
    let eps = eps_for(prepared.bounds, tol);
    let flat_tol = eps.max(0.05);
    let mixed_rules = prepared.rules.windows(2).any(|pair| pair[0] != pair[1]);
    let shapes = prepared
        .bezs
        .iter()
        .zip(prepared.rules.iter().copied())
        .map(|(path, rule)| {
            let raw = vec![flatten_contours(path, flat_tol)];
            if mixed_rules && has_area(&raw) {
                overlay(BooleanOp::Union, map_fill(rule), &raw, &Vec::new())
            } else {
                raw
            }
        })
        .collect();
    let fill = if mixed_rules {
        OverlayFill::EvenOdd
    } else {
        map_fill(prepared.rules.first().copied().unwrap_or(FillRule::EvenOdd))
    };
    Ok((shapes, fill, eps))
}

fn flatten_contours(path: &BezPath, tol: f64) -> Vec<Vec<Pt>> {
    let mut contours = Vec::new();
    let mut current = Vec::new();
    duckx_geom::flatten::flatten(path.iter(), tol, |element| match element {
        PathEl::MoveTo(point) => {
            push_contour(&mut contours, &mut current);
            current.push(pt(point));
        }
        PathEl::LineTo(point) => {
            let next = pt(point);
            if current.last() != Some(&next) {
                current.push(next);
            }
        }
        PathEl::ClosePath => push_contour(&mut contours, &mut current),
        PathEl::QuadTo(_, _) | PathEl::CurveTo(_, _, _) => {}
    });
    push_contour(&mut contours, &mut current);
    contours
}

fn push_contour(contours: &mut Vec<Vec<Pt>>, current: &mut Vec<Pt>) {
    if current.len() >= 3 {
        contours.push(std::mem::take(current));
    } else {
        current.clear();
    }
}

fn pt(point: Point) -> Pt {
    [point.x, point.y]
}

fn map_fill(rule: FillRule) -> OverlayFill {
    match rule {
        FillRule::EvenOdd => OverlayFill::EvenOdd,
        FillRule::NonZero => OverlayFill::NonZero,
    }
}

fn fold_boolean(op: BooleanOp, shapes: Vec<Shapes>, fill: OverlayFill) -> Shapes {
    let mut iter = shapes.into_iter();
    let Some(mut acc) = iter.next() else {
        return Vec::new();
    };
    for next in iter {
        if !has_area(&next) {
            if op == BooleanOp::Intersect {
                return Vec::new();
            }
            continue;
        }
        if !has_area(&acc) {
            acc = match op {
                BooleanOp::Union | BooleanOp::Exclude => next,
                BooleanOp::Subtract | BooleanOp::Intersect => Vec::new(),
            };
            continue;
        }
        acc = overlay(op, fill, &acc, &next);
    }
    acc
}

fn divide_shapes(shapes: Vec<Shapes>, fill: OverlayFill, eps: f64) -> Vec<PathData> {
    arrange(shapes, fill)
        .into_iter()
        .map(|(shape, _)| shapes_to_path(&shape, eps))
        .filter(|path| !path.subpaths.is_empty())
        .collect()
}

fn trim_shapes(shapes: Vec<Shapes>, fill: OverlayFill, eps: f64) -> Vec<PathData> {
    paths_by_owner(arrange(shapes, fill), fill, eps)
}

fn crop_shapes(mut shapes: Vec<Shapes>, fill: OverlayFill, eps: f64) -> Vec<PathData> {
    let Some(front) = shapes.pop() else {
        return Vec::new();
    };
    if !has_area(&front) {
        return Vec::new();
    }
    let clipped = arrange(shapes, fill)
        .into_iter()
        .filter_map(|(shape, owner)| {
            let hit = overlay(BooleanOp::Intersect, fill, &shape, &front);
            has_area(&hit).then_some((hit, owner))
        })
        .collect();
    paths_by_owner(clipped, fill, eps)
}

/// Non-overlapping regions tagged with the top-most input index that covers them.
fn arrange(shapes: Vec<Shapes>, fill: OverlayFill) -> Vec<(Shapes, usize)> {
    let mut regions: Vec<(Shapes, usize)> = Vec::new();
    for (index, shape) in shapes.into_iter().enumerate() {
        if !has_area(&shape) {
            continue;
        }
        if regions.is_empty() {
            regions.push((shape, index));
            continue;
        }
        let mut next_regions = Vec::new();
        let mut remainder = shape;
        for (region, owner) in &regions {
            let shared = overlay(BooleanOp::Intersect, fill, region, &remainder);
            let kept = overlay(BooleanOp::Subtract, fill, region, &remainder);
            if has_area(&shared) {
                next_regions.push((shared, index));
            }
            if has_area(&kept) {
                next_regions.push((kept, *owner));
            }
            remainder = overlay(BooleanOp::Subtract, fill, &remainder, region);
        }
        if has_area(&remainder) {
            next_regions.push((remainder, index));
        }
        regions = next_regions;
    }
    regions
}

fn paths_by_owner(regions: Vec<(Shapes, usize)>, fill: OverlayFill, eps: f64) -> Vec<PathData> {
    let mut grouped: Vec<(usize, Shapes)> = Vec::new();
    for (shape, owner) in regions {
        if let Some((_, acc)) = grouped.iter_mut().find(|(id, _)| *id == owner) {
            *acc = overlay(BooleanOp::Union, fill, acc, &shape);
        } else {
            grouped.push((owner, shape));
        }
    }
    grouped.sort_by_key(|(owner, _)| *owner);
    grouped
        .into_iter()
        .map(|(_, shape)| shapes_to_path(&shape, eps))
        .filter(|path| !path.subpaths.is_empty())
        .collect()
}

fn overlay(op: BooleanOp, fill: OverlayFill, subject: &Shapes, clip: &Shapes) -> Shapes {
    let mut engine = FloatOverlay::<Pt, i64>::from_subj_and_clip(subject, clip);
    engine.overlay(overlay_rule(op), fill)
}

fn overlay_rule(op: BooleanOp) -> OverlayRule {
    match op {
        BooleanOp::Union => OverlayRule::Union,
        BooleanOp::Subtract => OverlayRule::Difference,
        BooleanOp::Intersect => OverlayRule::Intersect,
        BooleanOp::Exclude => OverlayRule::Xor,
    }
}

fn has_area(shapes: &Shapes) -> bool {
    shapes
        .iter()
        .any(|shape| shape.iter().any(|contour| contour.len() >= 3))
}

fn shapes_to_path(shapes: &Shapes, eps: f64) -> PathData {
    let mut bez = BezPath::new();
    for shape in shapes {
        for contour in shape {
            let Some(first) = contour.first() else {
                continue;
            };
            if contour.len() < 3 {
                continue;
            }
            bez.move_to(Point::new(first[0], first[1]));
            for point in contour.iter().skip(1) {
                bez.line_to(Point::new(point[0], point[1]));
            }
            bez.close_path();
        }
    }
    tidy(PathData::from_bezpath(&bez, FillRule::EvenOdd), eps)
}
