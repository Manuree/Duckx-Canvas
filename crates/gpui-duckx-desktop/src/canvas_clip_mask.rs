//! Clipping-mask geometry & GPUI paint strategy isolated behind a single module.
//!
//! Baked clip textures carry their anti-aliased arbitrary-curve alpha mask;
//! unbaked shapes fall back to the intersection AABB of `clip_masks` via
//! vanilla GPUI [`ContentMask`](gpui::ContentMask).

use gpui::{App, Bounds, ContentMask, Pixels, Window, point, px, size};

use crate::canvas::{
    CanvasFillRule, CanvasOutline, CanvasShape, flatten_contour_xy, point_in_polygon_evenodd,
    polygon_winding_number,
};

/// Returns `true` when `(x, y)` lies inside every clip mask bounding `shape`.
pub(crate) fn point_in_all_clip_masks(x: f32, y: f32, masks: &[CanvasOutline]) -> bool {
    masks.iter().all(|mask| point_in_outline_fill(x, y, mask))
}

fn outline_contains_point_aabb(x: f32, y: f32, outline: &CanvasOutline) -> bool {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut any = false;
    let mut expand = |pt: gpui::Point<Pixels>| {
        let px_f = pt.x.as_f32();
        let py_f = pt.y.as_f32();
        min_x = min_x.min(px_f);
        min_y = min_y.min(py_f);
        max_x = max_x.max(px_f);
        max_y = max_y.max(py_f);
        any = true;
    };
    for contour in &outline.contours {
        if !contour.closed || contour.points.len() < 2 {
            continue;
        }
        for pt in &contour.points {
            expand(pt.anchor);
            if let Some(h) = pt.handle_in {
                expand(h);
            }
            if let Some(h) = pt.handle_out {
                expand(h);
            }
        }
    }
    any && x >= min_x && x <= max_x && y >= min_y && y <= max_y
}

pub(crate) fn point_in_outline_fill(x: f32, y: f32, outline: &CanvasOutline) -> bool {
    if !outline_contains_point_aabb(x, y, outline) {
        return false;
    }
    let flattened: Vec<(bool, Vec<(f32, f32)>)> = outline
        .contours
        .iter()
        .filter(|contour| contour.closed && contour.points.len() >= 2)
        .map(|contour| (true, flatten_contour_xy(contour)))
        .collect();
    point_in_flattened_fill(x, y, outline.fill_rule, &flattened)
}

/// Fill hit-test reusing pre-flattened `(closed, points)` contours from `hit_test_outline`.
pub(crate) fn point_in_flattened_fill(
    x: f32,
    y: f32,
    fill_rule: CanvasFillRule,
    flattened: &[(bool, Vec<(f32, f32)>)],
) -> bool {
    let closed_polys: Vec<&[(f32, f32)]> = flattened
        .iter()
        .filter(|(closed, poly)| *closed && poly.len() >= 3)
        .map(|(_, poly)| poly.as_slice())
        .collect();
    if closed_polys.is_empty() {
        return false;
    }
    match fill_rule {
        CanvasFillRule::EvenOdd => {
            let mut odd = false;
            for poly in closed_polys {
                if point_in_polygon_evenodd(x, y, poly) {
                    odd = !odd;
                }
            }
            odd
        }
        CanvasFillRule::NonZero => {
            let mut winding = 0i32;
            for poly in closed_polys {
                winding += polygon_winding_number(x, y, poly);
            }
            winding != 0
        }
    }
}

/// Paints a single `shape` using `paint_one`, masking unbaked clipped shapes to the
/// intersection bounding box of their `clip_masks`.
pub(crate) fn paint_shape_with_clip_masks(
    bounds: Bounds<Pixels>,
    shape: &CanvasShape,
    window: &mut Window,
    cx: &mut App,
    paint_one: impl FnOnce(Bounds<Pixels>, &CanvasShape, &mut Window, &mut App),
) {
    if shape.image.is_some() || shape.clip_masks.is_empty() {
        paint_one(bounds, shape, window, cx);
        return;
    }
    let Some(mask_bounds) = clip_masks_window_bounds(bounds, &shape.clip_masks) else {
        return;
    };
    let intersected = mask_bounds.intersect(&window.content_mask().bounds);
    if intersected.is_empty() {
        return;
    }
    window.with_content_mask(
        Some(ContentMask {
            bounds: intersected,
        }),
        |window| {
            paint_one(bounds, shape, window, cx);
        },
    );
}

/// Paints `shapes` using `paint_one`, masking unbaked clipped shapes to the
/// intersection bounding box of their `clip_masks`.
pub(crate) fn paint_shapes_with_clip_masks(
    bounds: Bounds<Pixels>,
    shapes: &[CanvasShape],
    window: &mut Window,
    cx: &mut App,
    paint_one: impl Fn(Bounds<Pixels>, &CanvasShape, &mut Window, &mut App),
) {
    for shape in shapes {
        paint_shape_with_clip_masks(bounds, shape, window, cx, &paint_one);
    }
}

fn clip_masks_window_bounds(
    stage: Bounds<Pixels>,
    masks: &[CanvasOutline],
) -> Option<Bounds<Pixels>> {
    let mut acc: Option<Bounds<Pixels>> = None;
    for outline in masks {
        if outline.is_empty() {
            continue;
        }
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut any = false;
        for contour in &outline.contours {
            let count = contour.points.len();
            if count == 0 {
                continue;
            }
            let first = contour.points[0].anchor;
            let fx = first.x.as_f32();
            let fy = first.y.as_f32();
            min_x = min_x.min(fx);
            min_y = min_y.min(fy);
            max_x = max_x.max(fx);
            max_y = max_y.max(fy);
            any = true;
            let segments = if contour.closed {
                count
            } else {
                count.saturating_sub(1)
            };
            for index in 0..segments {
                let current = &contour.points[index];
                let next = &contour.points[(index + 1) % count];
                let nx = next.anchor.x.as_f32();
                let ny = next.anchor.y.as_f32();
                min_x = min_x.min(nx);
                min_y = min_y.min(ny);
                max_x = max_x.max(nx);
                max_y = max_y.max(ny);
                if current.handle_out.is_some() || next.handle_in.is_some() {
                    let p0x = current.anchor.x.as_f32();
                    let p0y = current.anchor.y.as_f32();
                    let p1x = current.handle_out.unwrap_or(current.anchor).x.as_f32();
                    let p1y = current.handle_out.unwrap_or(current.anchor).y.as_f32();
                    let p2x = next.handle_in.unwrap_or(next.anchor).x.as_f32();
                    let p2y = next.handle_in.unwrap_or(next.anchor).y.as_f32();
                    expand_cubic_axis(p0x, p1x, p2x, nx, &mut min_x, &mut max_x);
                    expand_cubic_axis(p0y, p1y, p2y, ny, &mut min_y, &mut max_y);
                }
            }
        }
        if !any || max_x <= min_x || max_y <= min_y {
            return None;
        }
        let outline_bounds = Bounds::new(
            point(stage.origin.x + px(min_x), stage.origin.y + px(min_y)),
            size(px(max_x - min_x), px(max_y - min_y)),
        );
        acc = Some(match acc {
            Some(prev) => prev.intersect(&outline_bounds),
            None => outline_bounds,
        });
        if acc.as_ref().is_some_and(Bounds::is_empty) {
            return None;
        }
    }
    acc.filter(|b| !b.is_empty())
}

fn expand_cubic_axis(p0: f32, p1: f32, p2: f32, p3: f32, min_v: &mut f32, max_v: &mut f32) {
    let eval = |t: f32| {
        let u = 1.0 - t;
        u * u * u * p0 + 3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t * p3
    };
    let a = -p0 + 3.0 * p1 - 3.0 * p2 + p3;
    let b = 2.0 * (p0 - 2.0 * p1 + p2);
    let c = p1 - p0;

    if a.abs() <= 1e-6 {
        if b.abs() > 1e-6 {
            let t = -c / b;
            if t > 0.0 && t < 1.0 {
                let v = eval(t);
                *min_v = min_v.min(v);
                *max_v = max_v.max(v);
            }
        }
        return;
    }

    let disc = b * b - 4.0 * a * c;
    if disc < 0.0 {
        return;
    }
    let sqrt_d = disc.sqrt();
    let inv_2a = 0.5 / a;
    for t in [(-b - sqrt_d) * inv_2a, (-b + sqrt_d) * inv_2a] {
        if t > 0.0 && t < 1.0 {
            let v = eval(t);
            *min_v = min_v.min(v);
            *max_v = max_v.max(v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::CanvasOutlinePoint;

    #[test]
    fn clip_masks_window_bounds_computes_exact_cubic_bezier_extrema() {
        // Symmetric cubic arch: anchors at (0, 100) and (100, 100), handles at (0, 20) and (100, 20).
        // Exact apex at t = 0.5 is y = 0.125*100 + 0.375*20 + 0.375*20 + 0.125*100 = 40.0
        // (tighter than handle y=20, wider than anchor y=100).
        let outline = CanvasOutline::single(
            vec![
                CanvasOutlinePoint {
                    anchor: point(px(0.0), px(100.0)),
                    handle_in: None,
                    handle_out: Some(point(px(0.0), px(20.0))),
                },
                CanvasOutlinePoint {
                    anchor: point(px(100.0), px(100.0)),
                    handle_in: Some(point(px(100.0), px(20.0))),
                    handle_out: None,
                },
            ],
            true,
        );
        let stage = Bounds::new(point(px(10.0), px(20.0)), size(px(500.0), px(500.0)));
        let bounds = clip_masks_window_bounds(stage, &[outline]).expect("non-empty bounds");
        assert!((bounds.origin.x.as_f32() - 10.0).abs() < 1e-4);
        assert!((bounds.origin.y.as_f32() - (20.0 + 40.0)).abs() < 1e-4);
        assert!((bounds.size.width.as_f32() - 100.0).abs() < 1e-4);
        assert!((bounds.size.height.as_f32() - 60.0).abs() < 1e-4);
    }
}
