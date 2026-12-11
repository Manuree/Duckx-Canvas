//! Small image helpers: box downsampling, bilinear upsampling and a
//! separable mask dilation.

use rayon::prelude::*;

use crate::image::Plane4;

/// Box-averages `f x f` blocks. Partial edge blocks average only valid pixels.
pub(crate) fn downsample(src: &Plane4, f: usize) -> Plane4 {
    let f = f.max(1);
    let ow = src.w.div_ceil(f);
    let oh = src.h.div_ceil(f);
    let mut out = Plane4::new(ow, oh);
    out.px.par_chunks_mut(ow).enumerate().for_each(|(oy, row)| {
        let y0 = oy * f;
        let y1 = (y0 + f).min(src.h);
        for (ox, dst) in row.iter_mut().enumerate() {
            let x0 = ox * f;
            let x1 = (x0 + f).min(src.w);
            let mut sum = [0.0_f32; 4];
            for y in y0..y1 {
                for v in &src.px[y * src.w + x0..y * src.w + x1] {
                    for c in 0..4 {
                        sum[c] += v[c];
                    }
                }
            }
            let count = ((y1 - y0) * (x1 - x0)) as f32;
            *dst = sum.map(|v| v / count);
        }
    });
    out
}

/// Bilinear upsample by an integer factor, clamped to the source area.
pub(crate) fn upsample(src: &Plane4, f: usize, w: usize, h: usize) -> Plane4 {
    let f = f.max(1) as f32;
    let mut out = Plane4::new(w, h);
    let sw = src.w;
    let sh = src.h;

    out.px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let sy = ((y as f32 + 0.5) / f - 0.5).clamp(0.0, sh as f32 - 1.0);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(sh - 1);
        let ty = sy - y0 as f32;
        for (x, dst) in row.iter_mut().enumerate() {
            let sx = ((x as f32 + 0.5) / f - 0.5).clamp(0.0, sw as f32 - 1.0);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(sw - 1);
            let tx = sx - x0 as f32;
            let a = src.px[y0 * sw + x0];
            let b = src.px[y0 * sw + x1];
            let c = src.px[y1 * sw + x0];
            let d = src.px[y1 * sw + x1];
            for ch in 0..4 {
                let top = a[ch] + (b[ch] - a[ch]) * tx;
                let bottom = c[ch] + (d[ch] - c[ch]) * tx;
                dst[ch] = top + (bottom - top) * ty;
            }
        }
    });
    out
}

/// Square (Chebyshev) dilation of a boolean mask.
pub(crate) fn dilate_mask(mask: &[bool], w: usize, h: usize, radius: usize) -> Vec<bool> {
    if w == 0 || h == 0 || mask.len() < w * h {
        return Vec::new();
    }
    if radius == 0 {
        return mask.to_vec();
    }

    let mut horizontal = vec![false; w * h];
    let r = radius as isize;
    for y in 0..h {
        let row = &mask[y * w..(y + 1) * w];
        let dst = &mut horizontal[y * w..(y + 1) * w];
        let mut count = 0_usize;
        for v in row.iter().take((radius + 1).min(w)) {
            if *v {
                count += 1;
            }
        }
        for (x, slot) in dst.iter_mut().enumerate() {
            *slot = count > 0;
            let leave = x as isize - r;
            if leave >= 0 && (leave as usize) < w && row[leave as usize] {
                count -= 1;
            }
            let enter = x as isize + r + 1;
            if enter >= 0 && (enter as usize) < w && row[enter as usize] {
                count += 1;
            }
        }
    }

    let mut out = vec![false; w * h];
    for x in 0..w {
        let mut count = 0_usize;
        for y in 0..(radius + 1).min(h) {
            if horizontal[y * w + x] {
                count += 1;
            }
        }
        for y in 0..h {
            out[y * w + x] = count > 0;
            let leave = y as isize - r;
            if leave >= 0 && (leave as usize) < h && horizontal[leave as usize * w + x] {
                count -= 1;
            }
            let enter = y as isize + r + 1;
            if enter >= 0 && (enter as usize) < h && horizontal[enter as usize * w + x] {
                count += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{dilate_mask, downsample, upsample};
    use crate::image::Plane4;

    fn plane(w: usize, h: usize, f: impl Fn(usize, usize) -> [f32; 4]) -> Plane4 {
        let mut p = Plane4::new(w, h);
        for y in 0..h {
            for x in 0..w {
                p.px[y * w + x] = f(x, y);
            }
        }
        p
    }

    #[test]
    fn box_downsample_averages() {
        let p = plane(4, 4, |x, y| [(x + y) as f32; 4]);
        let d = downsample(&p, 2);
        assert_eq!((d.w, d.h), (2, 2));
        assert_eq!(d.px[0], [1.0; 4]);
    }

    #[test]
    fn bilinear_upsample_round_trips_constant() {
        let p = plane(3, 2, |_, _| [0.25, 0.5, 0.75, 1.0]);
        let up = upsample(&p, 2, 6, 4);
        for v in &up.px {
            for c in 0..4 {
                assert!((v[c] - p.px[0][c]).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn dilation_uses_chebyshev_radius() {
        let mut mask = vec![false; 9 * 9];
        mask[4 * 9 + 4] = true;
        let out = dilate_mask(&mask, 9, 9, 2);
        assert!(out[2 * 9 + 2]);
        assert!(out[6 * 9 + 6]);
        assert!(!out[9 + 1]);
        assert!(!out[7 * 9 + 7]);
        assert_eq!(dilate_mask(&mask, 9, 9, 0), mask);
    }
}
