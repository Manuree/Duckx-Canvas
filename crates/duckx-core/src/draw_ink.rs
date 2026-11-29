//! Freehand stroke geometry: decimation helpers, RDP simplification, and Catmull–Rom resampling.

use crate::math::Vec2;

/// Minimum canvas-space distance between recorded points while dragging.
pub const INK_DECIMATE_MIN_DIST_CANVAS: f32 = 1.5;

/// RDP epsilon in canvas pixels (applied on stroke release).
pub const INK_RDP_EPSILON: f32 = 2.0;

/// Points sampled per Catmull–Rom span (between consecutive control vertices), including endpoints.
pub const INK_CATMULL_SAMPLES_PER_SEGMENT: u32 = 8;

#[inline]
pub fn point_dist_sq(a: Vec2, b: Vec2) -> f32 {
    let dx = a.x - b.x;
    let dy = a.y - b.y;
    dx * dx + dy * dy
}

/// Squared distance from `p` to segment `ab`.
pub fn dist_sq_segment_point(a: Vec2, b: Vec2, p: Vec2) -> f32 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len_sq = dx * dx + dy * dy;
    if len_sq <= f32::EPSILON {
        let qx = p.x - a.x;
        let qy = p.y - a.y;
        return qx * qx + qy * qy;
    }
    let t = ((p.x - a.x) * dx + (p.y - a.y) * dy) / len_sq;
    let t = t.clamp(0.0, 1.0);
    let cx = a.x + t * dx;
    let cy = a.y + t * dy;
    let qx = p.x - cx;
    let qy = p.y - cy;
    qx * qx + qy * qy
}

fn rdp_recursive(pts: &[Vec2], start: usize, end: usize, epsilon_sq: f32, keep: &mut [bool]) {
    if end <= start + 1 {
        return;
    }
    let a = pts[start];
    let b = pts[end];
    let mut max_d = 0.0_f32;
    let mut max_i = start;
    for (i, &p) in pts.iter().enumerate().take(end).skip(start + 1) {
        let d = dist_sq_segment_point(a, b, p);
        if d > max_d {
            max_d = d;
            max_i = i;
        }
    }
    if max_d > epsilon_sq {
        rdp_recursive(pts, start, max_i, epsilon_sq, keep);
        keep[max_i] = true;
        rdp_recursive(pts, max_i, end, epsilon_sq, keep);
    }
}

/// Simplify a polyline with Ramer–Douglas–Peucker; preserves first and last points.
pub fn rdp_simplify_points(points: &[Vec2], epsilon: f32) -> Vec<Vec2> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let eps = epsilon.max(0.01);
    let epsilon_sq = eps * eps;
    let n = points.len();
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    rdp_recursive(points, 0, n - 1, epsilon_sq, &mut keep);
    let mut out = Vec::new();
    for (i, k) in keep.iter().enumerate() {
        if *k {
            out.push(points[i]);
        }
    }
    out
}

/// Uniform Catmull–Rom between `p1` and `p2` with neighbors `p0`, `p3`; `t` in `[0, 1]`.
fn catmull_rom_uniform(p0: Vec2, p1: Vec2, p2: Vec2, p3: Vec2, t: f32) -> Vec2 {
    let t2 = t * t;
    let t3 = t2 * t;
    let x = 0.5
        * ((2.0 * p1.x)
            + (-p0.x + p2.x) * t
            + (2.0 * p0.x - 5.0 * p1.x + 4.0 * p2.x - p3.x) * t2
            + (-p0.x + 3.0 * p1.x - 3.0 * p2.x + p3.x) * t3);
    let y = 0.5
        * ((2.0 * p1.y)
            + (-p0.y + p2.y) * t
            + (2.0 * p0.y - 5.0 * p1.y + 4.0 * p2.y - p3.y) * t2
            + (-p0.y + 3.0 * p1.y - 3.0 * p2.y + p3.y) * t3);
    Vec2::new(x, y)
}

/// Open polyline: ghost endpoints duplicate the first/last vertex. Replaces the polyline with a
/// denser piecewise Catmull–Rom sample (uniform parameterization).
pub fn catmull_rom_resample_polyline(points: &[Vec2], samples_per_segment: u32) -> Vec<Vec2> {
    let n = points.len();
    if n < 2 {
        return points.to_vec();
    }
    let k = samples_per_segment.max(2);
    let steps = (k - 1).max(1) as f32;
    let mut out = Vec::new();

    for seg in 0..(n - 1) {
        let p0 = if seg == 0 { points[0] } else { points[seg - 1] };
        let p1 = points[seg];
        let p2 = points[seg + 1];
        let p3 = if seg + 2 < n {
            points[seg + 2]
        } else {
            points[n - 1]
        };

        for j in 0..k {
            if seg > 0 && j == 0 {
                continue;
            }
            let t = j as f32 / steps;
            out.push(catmull_rom_uniform(p0, p1, p2, p3, t));
        }
    }

    out
}

/// Simplifies and smooths a raw dragged ink stroke for storage.
///
/// A single-point stroke becomes `[p, p]` so it renders as a round dot without
/// bloating into duplicate Catmull–Rom samples.
pub fn finalize_ink_stroke(points: &[Vec2]) -> Vec<Vec2> {
    if points.is_empty() {
        return Vec::new();
    }
    if points.len() == 1 {
        return vec![points[0], points[0]];
    }
    let simplified = if points.len() >= 3 {
        rdp_simplify_points(points, INK_RDP_EPSILON)
    } else {
        points.to_vec()
    };
    if simplified.len() < 2 {
        return Vec::new();
    }
    if simplified
        .windows(2)
        .all(|pair| point_dist_sq(pair[0], pair[1]) <= f32::EPSILON)
    {
        return vec![simplified[0], simplified[0]];
    }
    catmull_rom_resample_polyline(&simplified, INK_CATMULL_SAMPLES_PER_SEGMENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Vec2, b: Vec2) {
        assert!(
            (a.x - b.x).abs() < 1e-4 && (a.y - b.y).abs() < 1e-4,
            "{a:?} != {b:?}"
        );
    }

    #[test]
    fn decimation_distance_and_segment_projection_work() {
        let a = Vec2::new(0.0, 0.0);
        let b = Vec2::new(10.0, 0.0);
        assert!((point_dist_sq(a, b) - 100.0).abs() < 1e-4);
        assert!((dist_sq_segment_point(a, b, Vec2::new(5.0, 3.0)) - 9.0).abs() < 1e-4);
        assert!((dist_sq_segment_point(a, b, Vec2::new(-4.0, 0.0)) - 16.0).abs() < 1e-4);
        assert!((dist_sq_segment_point(a, a, Vec2::new(3.0, 4.0)) - 25.0).abs() < 1e-4);
    }

    #[test]
    fn rdp_simplify_drops_collinear_and_keeps_corners_and_endpoints() {
        let pts = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.2),
            Vec2::new(20.0, 0.0),
            Vec2::new(20.0, 20.0),
            Vec2::new(30.0, 20.1),
            Vec2::new(40.0, 20.0),
        ];
        let simplified = rdp_simplify_points(&pts, INK_RDP_EPSILON);
        assert_eq!(simplified.len(), 4);
        near(simplified[0], Vec2::new(0.0, 0.0));
        near(simplified[1], Vec2::new(20.0, 0.0));
        near(simplified[2], Vec2::new(20.0, 20.0));
        near(simplified[3], Vec2::new(40.0, 20.0));
    }

    #[test]
    fn catmull_rom_resample_preserves_endpoints_and_smooths_spans() {
        let pts = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(20.0, 10.0),
            Vec2::new(40.0, 0.0),
        ];
        let resampled = catmull_rom_resample_polyline(&pts, INK_CATMULL_SAMPLES_PER_SEGMENT);
        // 2 spans * 8 samples - 1 shared interior vertex = 15 samples
        assert_eq!(resampled.len(), 15);
        near(*resampled.first().unwrap(), pts[0]);
        near(resampled[7], pts[1]);
        near(*resampled.last().unwrap(), pts[2]);
        // Interior samples bow smoothly above the straight chord.
        assert!(resampled[3].y > 3.0);
    }

    #[test]
    fn finalize_ink_stroke_handles_single_point_dots_and_curves() {
        assert!(finalize_ink_stroke(&[]).is_empty());
        let dot = finalize_ink_stroke(&[Vec2::new(5.0, 7.0)]);
        assert_eq!(dot, vec![Vec2::new(5.0, 7.0), Vec2::new(5.0, 7.0)]);

        let curve = finalize_ink_stroke(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(5.0, 0.1),
            Vec2::new(10.0, 0.0),
            Vec2::new(20.0, 15.0),
        ]);
        assert!(curve.len() >= 8);
        near(*curve.first().unwrap(), Vec2::new(0.0, 0.0));
        near(*curve.last().unwrap(), Vec2::new(20.0, 15.0));
    }
}
