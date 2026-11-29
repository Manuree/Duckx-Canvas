//! CPU panel image rasterizer for Comic Grid panels (supports rounded corners and rotation).

use duckx_core::{clamp_content_offset, point_in_poly, poly_aabb, round_convex_poly};

/// Cover-fitted and polygon-masked RGBA image ready for GPU upload.
#[derive(Clone, Debug, PartialEq)]
pub struct BakedComicPanel {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Bounds `(xmin, ymin, xmax, ymax)` in rotated grid-local coordinates (centered at `grid_center`).
    pub aabb: (f32, f32, f32, f32),
}

/// Cover-fits `source_rgba` (`src_w × src_h`) into `poly`, applies `content_offset` /
/// `content_scale`, masks to `poly` (filleted by `radius` when `> 0.5`), and bakes
/// clockwise `rotation_radians` around `grid_center` when non-zero.
#[allow(clippy::too_many_arguments)]
pub fn rasterize_comic_panel_image(
    source_rgba: &[u8],
    src_w: u32,
    src_h: u32,
    poly: &[(f32, f32)],
    grid_center: (f32, f32),
    rotation_radians: f32,
    content_offset: (f32, f32),
    content_scale: f32,
    max_dim: f32,
    radius: f32,
) -> Option<BakedComicPanel> {
    if poly.len() < 3 || src_w == 0 || src_h == 0 {
        return None;
    }
    let expected_len = (src_w as usize)
        .checked_mul(src_h as usize)?
        .checked_mul(4)?;
    if source_rgba.len() < expected_len {
        return None;
    }

    let poly_vec: Vec<(f32, f32)> = poly.to_vec();
    let (xmin, ymin, xmax, ymax) = poly_aabb(&poly_vec);
    let aw = (xmax - xmin).max(1.0);
    let ah = (ymax - ymin).max(1.0);

    let iw = src_w as f32;
    let ih = src_h as f32;
    let scale = content_scale.max(1.0);
    let cover = (aw / iw).max(ah / ih) * scale;
    let dw = iw * cover;
    let dh = ih * cover;
    let (ox_off, oy_off) = clamp_content_offset(aw, ah, iw, ih, scale, content_offset);
    let ox = xmin + (aw - dw) * 0.5 + ox_off;
    let oy = ymin + (ah - dh) * 0.5 + oy_off;

    const ARC_SEGMENTS: usize = 6;
    let rounded;
    let mask_poly: &Vec<(f32, f32)> = if radius > 0.5 {
        rounded = round_convex_poly(&poly_vec, radius, ARC_SEGMENTS);
        &rounded
    } else {
        &poly_vec
    };

    let rotated = rotation_radians.is_finite() && rotation_radians.abs() > 1e-4;
    let (sin_r, cos_r) = if rotated {
        rotation_radians.sin_cos()
    } else {
        (0.0, 1.0)
    };

    let (rxmin, rymin, rxmax, rymax) = if rotated {
        let mut rmin_x = f32::INFINITY;
        let mut rmin_y = f32::INFINITY;
        let mut rmax_x = f32::NEG_INFINITY;
        let mut rmax_y = f32::NEG_INFINITY;
        for &(px, py) in mask_poly {
            let dx = px - grid_center.0;
            let dy = py - grid_center.1;
            let rx = grid_center.0 + dx * cos_r - dy * sin_r;
            let ry = grid_center.1 + dx * sin_r + dy * cos_r;
            rmin_x = rmin_x.min(rx);
            rmin_y = rmin_y.min(ry);
            rmax_x = rmax_x.max(rx);
            rmax_y = rmax_y.max(ry);
        }
        (rmin_x, rmin_y, rmax_x, rmax_y)
    } else {
        (xmin, ymin, xmax, ymax)
    };

    let raw_w = (rxmax - rxmin).max(1.0);
    let raw_h = (rymax - rymin).max(1.0);
    let max_dim = max_dim.max(64.0);
    let native_w = (raw_w / cover).max(1.0);
    let native_h = (raw_h / cover).max(1.0);
    let shrink = (max_dim / native_w.max(native_h)).min(1.0);
    let tw = (native_w * shrink).round().max(1.0) as u32;
    let th = (native_h * shrink).round().max(1.0) as u32;

    let mut rgba = vec![0u8; (tw as usize) * (th as usize) * 4];
    for py in 0..th {
        let ry = rymin + (py as f32 + 0.5) * raw_h / th as f32;
        for px_i in 0..tw {
            let rx = rxmin + (px_i as f32 + 0.5) * raw_w / tw as f32;
            let (lx, ly) = if rotated {
                let dx = rx - grid_center.0;
                let dy = ry - grid_center.1;
                (
                    grid_center.0 + dx * cos_r + dy * sin_r,
                    grid_center.1 - dx * sin_r + dy * cos_r,
                )
            } else {
                (rx, ry)
            };
            if !point_in_poly((lx, ly), mask_poly) {
                continue;
            }
            let sx = ((lx - ox) / dw * iw).clamp(0.0, iw - 1.0);
            let sy = ((ly - oy) / dh * ih).clamp(0.0, ih - 1.0);
            let pix = sample_bilinear(source_rgba, src_w, src_h, sx, sy);
            let dst = ((py * tw + px_i) * 4) as usize;
            rgba[dst..dst + 4].copy_from_slice(&pix);
        }
    }

    Some(BakedComicPanel {
        width: tw,
        height: th,
        rgba,
        aabb: (rxmin, rymin, rxmax, rymax),
    })
}

fn sample_bilinear(src: &[u8], w: u32, h: u32, x: f32, y: f32) -> [u8; 4] {
    let max_x = w.saturating_sub(1) as f32;
    let max_y = h.saturating_sub(1) as f32;
    let x = x.clamp(0.0, max_x);
    let y = y.clamp(0.0, max_y);
    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let x1 = (x0 + 1).min(w.saturating_sub(1));
    let y1 = (y0 + 1).min(h.saturating_sub(1));
    let tx = x - x0 as f32;
    let ty = y - y0 as f32;
    let idx = |px: u32, py: u32| -> usize { ((py * w + px) * 4) as usize };
    let i00 = idx(x0, y0);
    let i10 = idx(x1, y0);
    let i01 = idx(x0, y1);
    let i11 = idx(x1, y1);
    let mut out = [0u8; 4];
    for c in 0..4 {
        let top = src[i00 + c] as f32 * (1.0 - tx) + src[i10 + c] as f32 * tx;
        let bottom = src[i01 + c] as f32 * (1.0 - tx) + src[i11 + c] as f32 * tx;
        out[c] = (top * (1.0 - ty) + bottom * ty).round().clamp(0.0, 255.0) as u8;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::rect_poly;

    #[test]
    fn cover_bake_tracks_source_resolution() {
        let mut src = vec![0u8; 200 * 100 * 4];
        for px in src.chunks_exact_mut(4) {
            px.copy_from_slice(&[255, 0, 0, 255]);
        }
        let poly = rect_poly(0.0, 0.0, 50.0, 50.0);
        let baked = rasterize_comic_panel_image(
            &src,
            200,
            100,
            &poly,
            (25.0, 25.0),
            0.0,
            (0.0, 0.0),
            1.0,
            4096.0,
            0.0,
        )
        .expect("bake");
        assert!(baked.width >= 90 && baked.width <= 110);
        assert!(baked.height >= 90 && baked.height <= 110);
        let mid = (((baked.height / 2) * baked.width + baked.width / 2) * 4) as usize;
        assert_eq!(&baked.rgba[mid..mid + 4], &[255, 0, 0, 255]);
    }

    #[test]
    fn rounded_mask_clears_sharp_corner() {
        let mut src = vec![0u8; 64 * 64 * 4];
        for px in src.chunks_exact_mut(4) {
            px.copy_from_slice(&[0, 255, 0, 255]);
        }
        let poly = rect_poly(0.0, 0.0, 64.0, 64.0);
        let baked = rasterize_comic_panel_image(
            &src,
            64,
            64,
            &poly,
            (32.0, 32.0),
            0.0,
            (0.0, 0.0),
            1.0,
            4096.0,
            16.0,
        )
        .expect("bake");
        assert_eq!(baked.rgba[3], 0);
        let mid = (((baked.height / 2) * baked.width + baked.width / 2) * 4) as usize;
        assert_eq!(baked.rgba[mid + 3], 255);
    }

    #[test]
    fn rotated_panel_bake_transforms_aabb_and_masks_correctly() {
        let mut src = vec![0u8; 80 * 80 * 4];
        for px in src.chunks_exact_mut(4) {
            px.copy_from_slice(&[10, 20, 200, 255]);
        }
        // Horizontal strip along top of a 100x100 grid, rotated 90 deg CW -> right vertical strip.
        let poly = rect_poly(0.0, 0.0, 100.0, 20.0);
        let baked = rasterize_comic_panel_image(
            &src,
            80,
            80,
            &poly,
            (50.0, 50.0),
            std::f32::consts::FRAC_PI_2,
            (0.0, 0.0),
            1.0,
            4096.0,
            0.0,
        )
        .expect("rotated bake");
        let (x0, y0, x1, y1) = baked.aabb;
        assert!((x0 - 80.0).abs() < 0.5, "x0={x0}");
        assert!((y0 - 0.0).abs() < 0.5, "y0={y0}");
        assert!((x1 - 100.0).abs() < 0.5, "x1={x1}");
        assert!((y1 - 100.0).abs() < 0.5, "y1={y1}");
        let mid = (((baked.height / 2) * baked.width + baked.width / 2) * 4) as usize;
        assert_eq!(baked.rgba[mid + 3], 255);
    }
}
