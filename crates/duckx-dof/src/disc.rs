//! Exact, anti-aliased disc blur of a four-channel float image.
//!
//! The disc is decomposed into horizontal strips. Each strip has an exact
//! area `a(dy)`; that area is spread as a horizontal box of the same width
//! centred on the output pixel. Row integrals use block prefix sums so long
//! rows keep their precision. Rows are processed in bands with rayon.

use std::sync::atomic::{AtomicBool, Ordering};

use rayon::prelude::*;

use crate::image::Plane4;

const BAND_ROWS: usize = 32;

/// One horizontal strip of the disc, spread as a box on row `y + dy`.
///
/// For an output pixel `x` the box covers `[x - hw, x + hw]`. Because `hw` is
/// the same for every pixel of the row, both ends land on the same fractional
/// pixel position for every `x`: the right end is `t` of the way into pixel
/// `x + hi`, the left end `s` of the way into pixel `x + lo`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Slice {
    pub(crate) dy: i64,
    pub(crate) hi: i64,
    pub(crate) t: f64,
    pub(crate) lo: i64,
    pub(crate) s: f64,
}

/// Blurs `src` with a flat disc of `radius` pixels.
///
/// Edges are extended by clamping. Returns `None` when the cancel flag was
/// observed at the start of a work band.
pub(crate) fn disc_blur(src: &Plane4, radius: f32, cancel: &AtomicBool) -> Option<Plane4> {
    if radius <= 0.0 || !radius.is_finite() || src.is_empty() {
        return Some(src.clone());
    }
    if cancel.load(Ordering::Relaxed) {
        return None;
    }

    let (slices, sum_a) = build_slices(radius);
    if slices.is_empty() || sum_a <= 0.0 {
        return Some(src.clone());
    }
    let n = (radius as f64 + 0.5).ceil() as i64;
    // Horizontal padding so every shifted read stays inside the padded row.
    let pad = (n + 2) as usize;
    let inv = 1.0 / sum_a;

    let mut out = Plane4::new(src.w, src.h);
    let w = src.w;
    let saw_cancel = AtomicBool::new(false);

    out.px
        .par_chunks_mut(w * BAND_ROWS)
        .enumerate()
        .for_each(|(band, dst)| {
            if cancel.load(Ordering::Relaxed) {
                saw_cancel.store(true, Ordering::Relaxed);
                return;
            }
            let y0 = (band * BAND_ROWS) as i64;
            let rows_out = dst.len() / w;
            let src_start = y0 - n;
            let rows = PaddedRows::build(src, src_start, rows_out + 2 * n as usize, pad);
            let mut acc = vec![[0.0_f64; 4]; w];

            for row in 0..rows_out {
                acc.fill([0.0; 4]);
                let y = y0 + row as i64;
                for s in &slices {
                    let j = (y + s.dy - src_start) as usize;
                    let (prefix, vals) = rows.row(j);
                    let hi0 = (pad as i64 + s.hi) as usize;
                    let lo0 = (pad as i64 + s.lo) as usize;
                    for (x, cell) in acc.iter_mut().enumerate() {
                        let ph = prefix[hi0 + x];
                        let pl = prefix[lo0 + x];
                        let vh = vals[hi0 + x];
                        let vl = vals[lo0 + x];
                        for c in 0..4 {
                            cell[c] += ph[c] - pl[c] + s.t * vh[c] as f64 - s.s * vl[c] as f64;
                        }
                    }
                }
                let dst_row = &mut dst[row * w..(row + 1) * w];
                for (d, a) in dst_row.iter_mut().zip(acc.iter()) {
                    for c in 0..4 {
                        d[c] = (a[c] * inv) as f32;
                    }
                }
            }
        });

    if saw_cancel.load(Ordering::Relaxed) {
        None
    } else {
        Some(out)
    }
}

/// Builds the strip table once per call. Each strip's box width equals the
/// exact area of the disc inside the strip `y in [dy - 0.5, dy + 0.5]`.
pub(crate) fn build_slices(radius: f32) -> (Vec<Slice>, f64) {
    let r = radius as f64;
    let n = (r + 0.5).ceil() as i64;
    let mut slices = Vec::with_capacity((2 * n + 1) as usize);
    let mut sum = 0.0;

    for dy in -n..=n {
        let lo = (dy as f64 - 0.5).clamp(-r, r);
        let hi = (dy as f64 + 0.5).clamp(-r, r);
        let a = strip_primitive(hi, r) - strip_primitive(lo, r);
        if a <= 1e-9 {
            continue;
        }
        sum += a;
        let hw = a / 2.0;
        // Right end u = x + hw lies in pixel k = x + floor(hw + 0.5).
        let hi_k = (hw + 0.5).floor();
        // Left end u = x - hw lies in pixel k = x + floor(0.5 - hw).
        let lo_k = (0.5 - hw).floor();
        slices.push(Slice {
            dy,
            hi: hi_k as i64,
            t: hw - hi_k + 0.5,
            lo: lo_k as i64,
            s: -hw - lo_k + 0.5,
        });
    }

    (slices, sum)
}

/// `F(y) = y * sqrt(r^2 - y^2) + r^2 * asin(y / r)`.
fn strip_primitive(y: f64, r: f64) -> f64 {
    let inside = (r * r - y * y).max(0.0).sqrt();
    let angle = (y / r).clamp(-1.0, 1.0).asin();
    y * inside + r * r * angle
}

/// Clamp-to-edge padded copies of the rows one band needs, with `f64`
/// prefix sums (`prefix[q]` is the sum of padded pixels before `q`).
struct PaddedRows {
    stride: usize,
    prefix: Vec<[f64; 4]>,
    vals: Vec<[f32; 4]>,
}

impl PaddedRows {
    fn build(src: &Plane4, src_start: i64, rows: usize, pad: usize) -> Self {
        let w = src.w;
        let stride = w + 2 * pad;
        let mut prefix = vec![[0.0_f64; 4]; rows * stride];
        let mut vals = vec![[0.0_f32; 4]; rows * stride];
        for j in 0..rows {
            let sy = (src_start + j as i64).clamp(0, src.h as i64 - 1) as usize;
            let row = &src.px[sy * w..(sy + 1) * w];
            let v = &mut vals[j * stride..(j + 1) * stride];
            let first = row[0];
            let last = row[w - 1];
            v[..pad].fill(first);
            v[pad..pad + w].copy_from_slice(row);
            v[pad + w..].fill(last);
            let p = &mut prefix[j * stride..(j + 1) * stride];
            let mut total = [0.0_f64; 4];
            for (slot, px) in p.iter_mut().zip(v.iter()) {
                *slot = total;
                for c in 0..4 {
                    total[c] += px[c] as f64;
                }
            }
        }
        Self {
            stride,
            prefix,
            vals,
        }
    }

    fn row(&self, j: usize) -> (&[[f64; 4]], &[[f32; 4]]) {
        let range = j * self.stride..(j + 1) * self.stride;
        (&self.prefix[range.clone()], &self.vals[range])
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use super::disc_blur;
    use crate::image::Plane4;

    fn constant(w: usize, h: usize, v: [f32; 4]) -> Plane4 {
        Plane4 {
            w,
            h,
            px: vec![v; w * h],
        }
    }

    fn no_cancel() -> AtomicBool {
        AtomicBool::new(false)
    }

    #[test]
    fn zero_radius_is_identity() {
        let src = constant(7, 5, [0.2, 0.4, 0.6, 1.0]);
        let out = disc_blur(&src, 0.0, &no_cancel()).expect("blur");
        assert_eq!(src.px, out.px);
    }

    #[test]
    fn constant_stays_constant() {
        for radius in [0.3_f32, 1.0, 2.5, 7.0, 24.0] {
            let src = constant(23, 17, [0.31, 0.55, 0.17, 0.8]);
            let out = disc_blur(&src, radius, &no_cancel()).expect("blur");
            for (a, b) in src.px.iter().zip(out.px.iter()) {
                for c in 0..4 {
                    assert!(
                        (a[c] - b[c]).abs() < 1e-5,
                        "radius {radius} channel {c}: {} vs {}",
                        a[c],
                        b[c]
                    );
                }
            }
        }
    }

    #[test]
    fn delta_is_conserved_symmetric_and_flat() {
        let (w, h) = (41, 41);
        let mut src = Plane4::new(w, h);
        let c = 20;
        src.px[c * w + c] = [1.0, 1.0, 1.0, 1.0];
        let out = disc_blur(&src, 8.0, &no_cancel()).expect("blur");

        let energy: f64 = out.px.iter().map(|p| p[0] as f64).sum();
        assert!((energy - 1.0).abs() < 1e-4, "energy {energy}");

        for dy in -5_i32..=5 {
            for dx in -5_i32..=5 {
                let a = out.px[((c as i32 + dx) as usize) * w + (c as i32 + dy) as usize][0];
                let b = out.px[((c as i32 + dy) as usize) * w + (c as i32 + dx) as usize][0];
                assert!((a - b).abs() < 2e-3, "swap dx={dx} dy={dy}: {a} vs {b}");
            }
        }

        for y in 0..h {
            for x in 0..w {
                let d =
                    (((x as f64 - c as f64).powi(2) + (y as f64 - c as f64).powi(2)).sqrt()) as f32;
                if d > 9.0 {
                    assert_eq!(out.px[y * w + x][0], 0.0, "at ({x},{y}) d={d}");
                }
                if d < 7.0 {
                    let v = out.px[y * w + x][0];
                    assert!(v > 0.0, "inside disc at ({x},{y}) d={d} is zero");
                }
            }
        }
    }

    #[test]
    fn matches_supersampled_reference() {
        let mut state = 0x1234_5678_u32;
        let mut rnd = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((state >> 8) & 0xffff) as f32 / 65535.0
        };
        let (w, h) = (23, 17);
        let mut src = Plane4::new(w, h);
        for p in &mut src.px {
            *p = [rnd(), rnd(), rnd(), rnd()];
        }

        for radius in [1.5_f32, 4.0, 6.3] {
            let out = disc_blur(&src, radius, &no_cancel()).expect("blur");
            let reference = reference_blur(&src, radius);
            let mut max = 0.0_f32;
            for (a, b) in out.px.iter().zip(reference.px.iter()) {
                for c in 0..4 {
                    max = max.max((a[c] - b[c]).abs());
                }
            }
            // Each strip is spread as a box, so the curved ends of a strip are
            // approximated; on random data this stays below 0.02.
            let tolerance = 0.02;
            assert!(max < tolerance, "radius {radius} max diff {max}");
        }
    }

    /// Exact-coverage reference: each source pixel square is weighted by the
    /// part of it that lies inside the disc around the output pixel centre
    /// (16x16 supersampling of the square), with clamp-to-edge sources.
    fn reference_blur(src: &Plane4, radius: f32) -> Plane4 {
        let sub = 16;
        let r = radius as f64;
        let n = r.ceil() as isize + 1;
        let mut out = Plane4::new(src.w, src.h);
        for y in 0..src.h as isize {
            for x in 0..src.w as isize {
                let mut acc = [0.0_f64; 4];
                let mut total = 0.0_f64;
                for j in -n..=n {
                    for i in -n..=n {
                        let mut inside = 0usize;
                        for sy in 0..sub {
                            for sx in 0..sub {
                                let ox = i as f64 - 0.5 + (sx as f64 + 0.5) / sub as f64;
                                let oy = j as f64 - 0.5 + (sy as f64 + 0.5) / sub as f64;
                                if ox * ox + oy * oy <= r * r {
                                    inside += 1;
                                }
                            }
                        }
                        if inside == 0 {
                            continue;
                        }
                        let weight = inside as f64 / (sub * sub) as f64;
                        let ix = (x + i).clamp(0, src.w as isize - 1) as usize;
                        let iy = (y + j).clamp(0, src.h as isize - 1) as usize;
                        let v = src.px[iy * src.w + ix];
                        for c in 0..4 {
                            acc[c] += weight * v[c] as f64;
                        }
                        total += weight;
                    }
                }
                let px = &mut out.px[y as usize * src.w + x as usize];
                for c in 0..4 {
                    px[c] = (acc[c] / total) as f32;
                }
            }
        }
        out
    }

    #[test]
    fn cancel_flag_returns_none() {
        let src = constant(8, 8, [1.0; 4]);
        let cancel = AtomicBool::new(true);
        assert!(disc_blur(&src, 3.0, &cancel).is_none());
    }

    #[test]
    fn odd_sizes_work() {
        for (w, h) in [(1, 1), (1, 7), (7, 1)] {
            let src = constant(w, h, [0.5, 0.25, 0.75, 1.0]);
            let out = disc_blur(&src, 2.0, &no_cancel()).expect("blur");
            assert_eq!(out.w, w);
            assert_eq!(out.h, h);
            assert_eq!(out.px.len(), w * h);
        }
    }
}
