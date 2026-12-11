//! Exact nearest-site lookup (Euclidean feature transform).
//!
//! For every pixel this finds the closest pixel of a boolean site mask, using
//! the separable lower-envelope distance transform of Felzenszwalb and
//! Huttenlocher ("Distance Transforms of Sampled Functions", 2012): a column
//! pass finds the nearest site row per column, then a row pass takes the lower
//! envelope of the parabolas `(x - q)^2 + g(q)` to pick the nearest column.

use rayon::prelude::*;

/// Marks a pixel with no site anywhere in the image.
pub(crate) const NO_SITE: u32 = u32::MAX;

/// Returns, for every pixel, the row-major index of its nearest site, or
/// [`NO_SITE`] when the mask is empty.
pub(crate) fn nearest_sites(sites: &[bool], w: usize, h: usize) -> Vec<u32> {
    let n = w * h;
    if w == 0 || h == 0 || sites.len() < n || !sites.iter().any(|s| *s) {
        return vec![NO_SITE; n];
    }

    // Column pass: nearest site row in the same column (`NONE` = no site).
    const NONE: u32 = u32::MAX;
    let mut col_row = vec![NONE; n];
    let mut last = vec![NONE; w];
    for y in 0..h {
        for x in 0..w {
            if sites[y * w + x] {
                last[x] = y as u32;
            }
            col_row[y * w + x] = last[x];
        }
    }
    last.fill(NONE);
    for y in (0..h).rev() {
        for x in 0..w {
            if sites[y * w + x] {
                last[x] = y as u32;
            }
            let below = last[x];
            let above = col_row[y * w + x];
            let pick = match (above, below) {
                (NONE, b) => b,
                (a, NONE) => a,
                (a, b) => {
                    if y as u32 - a <= b - y as u32 {
                        a
                    } else {
                        b
                    }
                }
            };
            col_row[y * w + x] = pick;
        }
    }

    // Row pass: lower envelope of parabolas per row.
    let mut out = vec![NO_SITE; n];
    out.par_chunks_mut(w).enumerate().for_each(|(y, dst)| {
        let g = |x: usize| -> Option<f64> {
            let r = col_row[y * w + x];
            if r == NONE {
                None
            } else {
                let d = r as f64 - y as f64;
                Some(d * d)
            }
        };
        let mut v: Vec<usize> = Vec::with_capacity(w);
        let mut z: Vec<f64> = Vec::with_capacity(w + 1);
        for q in 0..w {
            let Some(gq) = g(q) else { continue };
            loop {
                let Some(&p) = v.last() else {
                    v.push(q);
                    z.push(f64::NEG_INFINITY);
                    break;
                };
                let gp = g(p).unwrap_or(f64::INFINITY);
                let qf = q as f64;
                let pf = p as f64;
                let s = ((gq + qf * qf) - (gp + pf * pf)) / (2.0 * (qf - pf));
                if s <= z[z.len() - 1] {
                    v.pop();
                    z.pop();
                    continue;
                }
                v.push(q);
                z.push(s);
                break;
            }
        }
        if v.is_empty() {
            return;
        }
        let mut k = 0;
        for (x, slot) in dst.iter_mut().enumerate() {
            while k + 1 < v.len() && z[k + 1] < x as f64 {
                k += 1;
            }
            let sx = v[k];
            *slot = (col_row[y * w + sx] as usize * w + sx) as u32;
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::{NO_SITE, nearest_sites};

    fn brute(sites: &[bool], w: usize, p: usize) -> u64 {
        let (px, py) = ((p % w) as i64, (p / w) as i64);
        sites
            .iter()
            .enumerate()
            .filter(|(_, s)| **s)
            .map(|(i, _)| {
                let (x, y) = ((i % w) as i64, (i / w) as i64);
                ((x - px).pow(2) + (y - py).pow(2)) as u64
            })
            .min()
            .unwrap_or(u64::MAX)
    }

    #[test]
    fn matches_brute_force_distance() {
        let (w, h) = (23, 17);
        let mut state = 7_u32;
        let sites: Vec<bool> = (0..w * h)
            .map(|_| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (state >> 16).is_multiple_of(23)
            })
            .collect();
        let near = nearest_sites(&sites, w, h);
        for (p, &q) in near.iter().enumerate() {
            let q = q as usize;
            assert!(sites[q], "pixel {p} points at a non-site");
            let (dx, dy) = (
                (q % w) as i64 - (p % w) as i64,
                (q / w) as i64 - (p / w) as i64,
            );
            assert_eq!((dx * dx + dy * dy) as u64, brute(&sites, w, p), "pixel {p}");
        }
    }

    #[test]
    fn empty_mask_has_no_site() {
        let near = nearest_sites(&[false; 6], 3, 2);
        assert!(near.iter().all(|q| *q == NO_SITE));
    }

    #[test]
    fn single_site_is_everyones_nearest() {
        let mut sites = vec![false; 5 * 4];
        sites[7] = true;
        assert!(nearest_sites(&sites, 5, 4).iter().all(|q| *q == 7));
    }
}
