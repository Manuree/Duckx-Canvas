//! Shared CPU baker for “an image (or a coverage matte) clipped to a shape.”
//!
//! Comic Grid is the first consumer via a thin wrapper in [`crate::comic`].
//! Clip Group / Vector-to-Mask call this module once their data models land.

use duckx_core::{clamp_content_offset, point_in_poly, poly_aabb, round_convex_poly};
use duckx_geom::{Affine, FillRule, PathAnchor, PathData, Point, SubPath};
use resvg::tiny_skia::{
    FillRule as SkiaFillRule, Mask, Path as SkiaPath, PathBuilder, Transform as SkiaTransform,
};

/// How the source image is fitted into the mask's unrotated AABB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FitMode {
    /// Uniform scale so the image covers the AABB (Comic Grid today).
    Cover,
    /// Independent X/Y scale to fill the AABB.
    Stretch,
    /// No cover-fit: 1 source pixel maps through `content_scale` /
    /// `content_offset` only.
    None,
}

/// How a pixel's alpha is decided against the mask.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coverage {
    /// Inside = keep sampled alpha; outside = 0. Comic Grid today.
    Binary,
    /// Coverage in 0..=255 from a tiny-skia mask.
    AntiAliased,
}

/// Shape the image (or the coverage matte) is clipped to.
#[derive(Clone, Debug, PartialEq)]
pub enum MaskShape {
    /// Convex polygon in the same space as `pivot` / the output AABB.
    /// `radius > 0.5` fillets with `round_convex_poly` (6 segments).
    ConvexPoly {
        points: Vec<(f32, f32)>,
        radius: f32,
    },
    /// World- or buffer-space path. Requires [`Coverage::AntiAliased`].
    Path(PathData),
}

/// Options for [`rasterize_masked_image`].
pub struct MaskedImageOptions<'a> {
    pub source_rgba: &'a [u8],
    pub src_w: u32,
    pub src_h: u32,
    pub mask: &'a MaskShape,
    pub fit: FitMode,
    pub coverage: Coverage,
    pub content_offset: (f32, f32),
    pub content_scale: f32,
    /// Clockwise radians about `pivot`. Baked into rgba and `aabb`.
    pub rotation_radians: f32,
    pub pivot: (f32, f32),
    /// Longest output edge; internally floored at 64.
    pub max_dim: f32,
    /// Optional affine applied to [`MaskShape::Path`] before baking
    /// (world → local / pixel). Ignored for `ConvexPoly`.
    pub mask_to_local: Option<Affine>,
    /// When set, fit the source into this rect and emit it as the output AABB
    /// (mask still provides coverage). Used by Clip Group so the image keeps
    /// its frame while a path stencil cuts alpha. `None` = use mask bounds.
    pub content_bounds: Option<(f32, f32, f32, f32)>,
}

/// Masked RGBA buffer ready for GPU upload or node-eval use.
#[derive(Clone, Debug, PartialEq)]
pub struct BakedMaskedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Unrotated or rotated AABB, same convention as `BakedComicPanel.aabb`.
    pub aabb: (f32, f32, f32, f32),
}

const ARC_SEGMENTS: usize = 6;

/// Sample `source` through the mask. `None` on empty mask, 0 size, or bad buffer.
pub fn rasterize_masked_image(opts: &MaskedImageOptions<'_>) -> Option<BakedMaskedImage> {
    match opts.mask {
        MaskShape::ConvexPoly { points, radius } => match opts.coverage {
            Coverage::Binary => rasterize_convex_poly_image(opts, points, *radius),
            Coverage::AntiAliased => {
                // Rebuild the (optionally filleted) polygon as a Path so Comic can
                // share the tiny-skia AA edge path without a second masker.
                let poly = if *radius > 0.5 {
                    round_convex_poly(points, *radius, ARC_SEGMENTS)
                } else {
                    points.clone()
                };
                let path = convex_poly_to_path(&poly)?;
                rasterize_path_image(opts, &path)
            }
        },
        MaskShape::Path(path) => rasterize_path_image(opts, path),
    }
}

fn convex_poly_to_path(points: &[(f32, f32)]) -> Option<PathData> {
    if points.len() < 3 {
        return None;
    }
    let anchors: Vec<PathAnchor> = points
        .iter()
        .map(|&(x, y)| PathAnchor::corner(Point::new(f64::from(x), f64::from(y))))
        .collect();
    Some(PathData::single(
        SubPath::new(anchors, true),
        FillRule::NonZero,
    ))
}

/// Coverage-only matte (grayscale RGB + opaque alpha) for Vector to Mask / Mix Factor.
pub fn rasterize_mask_coverage(
    mask: &MaskShape,
    pixel_w: u32,
    pixel_h: u32,
    mask_to_pixel: Option<Affine>,
    coverage: Coverage,
) -> Option<BakedMaskedImage> {
    if pixel_w == 0 || pixel_h == 0 {
        return None;
    }
    match (mask, coverage) {
        (MaskShape::Path(path), Coverage::AntiAliased) => {
            let local = match mask_to_pixel {
                Some(affine) => path.transformed(affine),
                None => path.clone(),
            };
            let skia_mask = fill_aa_mask(&local, pixel_w, pixel_h, |x, y| (x, y))?;
            let data = skia_mask.data();
            let mut rgba = vec![0u8; (pixel_w as usize) * (pixel_h as usize) * 4];
            for (i, &c) in data.iter().enumerate() {
                if c == 0 {
                    continue;
                }
                let dst = i * 4;
                rgba[dst] = c;
                rgba[dst + 1] = c;
                rgba[dst + 2] = c;
                rgba[dst + 3] = 255;
            }
            Some(BakedMaskedImage {
                width: pixel_w,
                height: pixel_h,
                rgba,
                aabb: (0.0, 0.0, pixel_w as f32, pixel_h as f32),
            })
        }
        (MaskShape::ConvexPoly { points, radius }, Coverage::Binary) => {
            let poly = if *radius > 0.5 {
                round_convex_poly(points, *radius, ARC_SEGMENTS)
            } else {
                points.clone()
            };
            if poly.len() < 3 {
                return None;
            }
            let (xmin, ymin, xmax, ymax) = poly_aabb(&poly);
            let raw_w = (xmax - xmin).max(1.0);
            let raw_h = (ymax - ymin).max(1.0);
            let mut rgba = vec![0u8; (pixel_w as usize) * (pixel_h as usize) * 4];
            for py in 0..pixel_h {
                let ly = ymin + (py as f32 + 0.5) * raw_h / pixel_h as f32;
                for px_i in 0..pixel_w {
                    let lx = xmin + (px_i as f32 + 0.5) * raw_w / pixel_w as f32;
                    if !point_in_poly((lx, ly), &poly) {
                        continue;
                    }
                    let dst = ((py * pixel_w + px_i) * 4) as usize;
                    rgba[dst..dst + 4].copy_from_slice(&[255, 255, 255, 255]);
                }
            }
            Some(BakedMaskedImage {
                width: pixel_w,
                height: pixel_h,
                rgba,
                aabb: (xmin, ymin, xmax, ymax),
            })
        }
        _ => None,
    }
}

fn rasterize_convex_poly_image(
    opts: &MaskedImageOptions<'_>,
    poly: &[(f32, f32)],
    radius: f32,
) -> Option<BakedMaskedImage> {
    if poly.len() < 3 || opts.src_w == 0 || opts.src_h == 0 {
        return None;
    }
    let expected_len = (opts.src_w as usize)
        .checked_mul(opts.src_h as usize)?
        .checked_mul(4)?;
    if opts.source_rgba.len() < expected_len {
        return None;
    }

    let poly_vec: Vec<(f32, f32)> = poly.to_vec();
    let (xmin, ymin, xmax, ymax) = poly_aabb(&poly_vec);
    let aw = (xmax - xmin).max(1.0);
    let ah = (ymax - ymin).max(1.0);

    let iw = opts.src_w as f32;
    let ih = opts.src_h as f32;
    let (cover, dw, dh, ox, oy) = fit_image(
        opts.fit,
        opts.content_scale,
        opts.content_offset,
        aw,
        ah,
        iw,
        ih,
        xmin,
        ymin,
    );

    let rounded;
    let mask_poly: &Vec<(f32, f32)> = if radius > 0.5 {
        rounded = round_convex_poly(&poly_vec, radius, ARC_SEGMENTS);
        &rounded
    } else {
        &poly_vec
    };

    let grid_center = opts.pivot;
    let rotation_radians = opts.rotation_radians;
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
    let max_dim = opts.max_dim.max(64.0);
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
            let pix = sample_bilinear(opts.source_rgba, opts.src_w, opts.src_h, sx, sy);
            let dst = ((py * tw + px_i) * 4) as usize;
            rgba[dst..dst + 4].copy_from_slice(&pix);
        }
    }

    Some(BakedMaskedImage {
        width: tw,
        height: th,
        rgba,
        aabb: (rxmin, rymin, rxmax, rymax),
    })
}

fn rasterize_path_image(
    opts: &MaskedImageOptions<'_>,
    path: &PathData,
) -> Option<BakedMaskedImage> {
    if !matches!(opts.coverage, Coverage::AntiAliased) {
        return None;
    }
    if opts.src_w == 0 || opts.src_h == 0 {
        return None;
    }
    let expected_len = (opts.src_w as usize)
        .checked_mul(opts.src_h as usize)?
        .checked_mul(4)?;
    if opts.source_rgba.len() < expected_len {
        return None;
    }

    let local = match opts.mask_to_local {
        Some(affine) => path.transformed(affine),
        None => path.clone(),
    };
    let mask_bounds = local.tight_bounds().or_else(|| local.control_bounds())?;
    let (xmin, ymin, xmax, ymax) = if let Some(bounds) = opts.content_bounds {
        bounds
    } else {
        (
            mask_bounds.x0 as f32,
            mask_bounds.y0 as f32,
            mask_bounds.x1 as f32,
            mask_bounds.y1 as f32,
        )
    };
    if !xmin.is_finite() || !ymin.is_finite() || !xmax.is_finite() || !ymax.is_finite() {
        return None;
    }
    if xmax - xmin < 1e-6 || ymax - ymin < 1e-6 {
        return None;
    }

    let aw = (xmax - xmin).max(1.0);
    let ah = (ymax - ymin).max(1.0);
    let iw = opts.src_w as f32;
    let ih = opts.src_h as f32;
    let (cover, dw, dh, ox, oy) = fit_image(
        opts.fit,
        opts.content_scale,
        opts.content_offset,
        aw,
        ah,
        iw,
        ih,
        xmin,
        ymin,
    );

    let (rxmin, rymin, rxmax, rymax) =
        rotate_corners_aabb(xmin, ymin, xmax, ymax, opts.pivot, opts.rotation_radians);
    let raw_w = (rxmax - rxmin).max(1.0);
    let raw_h = (rymax - rymin).max(1.0);
    let max_dim = opts.max_dim.max(64.0);
    let native_w = (raw_w / cover).max(1.0);
    let native_h = (raw_h / cover).max(1.0);
    let shrink = (max_dim / native_w.max(native_h)).min(1.0);
    let tw = (native_w * shrink).round().max(1.0) as u32;
    let th = (native_h * shrink).round().max(1.0) as u32;

    let grid_center = opts.pivot;
    let rotation_radians = opts.rotation_radians;
    let rotated = rotation_radians.is_finite() && rotation_radians.abs() > 1e-4;
    let (sin_r, cos_r) = if rotated {
        rotation_radians.sin_cos()
    } else {
        (0.0, 1.0)
    };

    let skia_mask = fill_aa_mask(&local, tw, th, |lx, ly| {
        let (rx, ry) = if rotated {
            let dx = lx - grid_center.0;
            let dy = ly - grid_center.1;
            (
                grid_center.0 + dx * cos_r - dy * sin_r,
                grid_center.1 + dx * sin_r + dy * cos_r,
            )
        } else {
            (lx, ly)
        };
        (
            (rx - rxmin) / raw_w * tw as f32,
            (ry - rymin) / raw_h * th as f32,
        )
    })?;
    let coverage = skia_mask.data();

    let mut rgba = vec![0u8; (tw as usize) * (th as usize) * 4];
    let step_x = raw_w / tw as f32;
    let step_y = raw_h / th as f32;
    let inv_dw_iw = iw / dw;
    let inv_dh_ih = ih / dh;
    let max_sx = iw - 1.0;
    let max_sy = ih - 1.0;
    let tw_usize = tw as usize;

    if !rotated {
        for py in 0..th {
            let ry = rymin + (py as f32 + 0.5) * step_y;
            let sy = ((ry - oy) * inv_dh_ih).clamp(0.0, max_sy);
            let row_start = py as usize * tw_usize;
            let row_cov = &coverage[row_start..row_start + tw_usize];
            let row_dst = &mut rgba[row_start * 4..(row_start + tw_usize) * 4];
            for (px_i, &cov) in row_cov.iter().enumerate() {
                if cov == 0 {
                    continue;
                }
                let rx = rxmin + (px_i as f32 + 0.5) * step_x;
                let sx = ((rx - ox) * inv_dw_iw).clamp(0.0, max_sx);
                let mut pix = sample_bilinear(opts.source_rgba, opts.src_w, opts.src_h, sx, sy);
                if cov < 255 {
                    pix[3] = ((pix[3] as u16 * cov as u16) / 255) as u8;
                }
                let dst = px_i * 4;
                row_dst[dst..dst + 4].copy_from_slice(&pix);
            }
        }
    } else {
        for py in 0..th {
            let ry = rymin + (py as f32 + 0.5) * step_y;
            let dy = ry - grid_center.1;
            let dy_sin = dy * sin_r;
            let dy_cos = dy * cos_r;
            let row_start = py as usize * tw_usize;
            let row_cov = &coverage[row_start..row_start + tw_usize];
            let row_dst = &mut rgba[row_start * 4..(row_start + tw_usize) * 4];
            for (px_i, &cov) in row_cov.iter().enumerate() {
                if cov == 0 {
                    continue;
                }
                let rx = rxmin + (px_i as f32 + 0.5) * step_x;
                let dx = rx - grid_center.0;
                let lx = grid_center.0 + dx * cos_r + dy_sin;
                let ly = grid_center.1 - dx * sin_r + dy_cos;
                let sx = ((lx - ox) * inv_dw_iw).clamp(0.0, max_sx);
                let sy = ((ly - oy) * inv_dh_ih).clamp(0.0, max_sy);
                let mut pix = sample_bilinear(opts.source_rgba, opts.src_w, opts.src_h, sx, sy);
                if cov < 255 {
                    pix[3] = ((pix[3] as u16 * cov as u16) / 255) as u8;
                }
                let dst = px_i * 4;
                row_dst[dst..dst + 4].copy_from_slice(&pix);
            }
        }
    }

    Some(BakedMaskedImage {
        width: tw,
        height: th,
        rgba,
        aabb: (rxmin, rymin, rxmax, rymax),
    })
}

#[allow(clippy::too_many_arguments)]
fn fit_image(
    fit: FitMode,
    content_scale: f32,
    content_offset: (f32, f32),
    aw: f32,
    ah: f32,
    iw: f32,
    ih: f32,
    xmin: f32,
    ymin: f32,
) -> (f32, f32, f32, f32, f32) {
    match fit {
        FitMode::Cover => {
            let scale = content_scale.max(1.0);
            let cover = (aw / iw).max(ah / ih) * scale;
            let dw = iw * cover;
            let dh = ih * cover;
            let (ox_off, oy_off) = clamp_content_offset(aw, ah, iw, ih, scale, content_offset);
            let ox = xmin + (aw - dw) * 0.5 + ox_off;
            let oy = ymin + (ah - dh) * 0.5 + oy_off;
            (cover, dw, dh, ox, oy)
        }
        FitMode::Stretch => {
            let scale = content_scale.max(1e-6);
            let dw = aw * scale;
            let dh = ah * scale;
            let cover = (dw / iw).max(dh / ih).max(1e-6);
            (
                cover,
                dw,
                dh,
                xmin + content_offset.0,
                ymin + content_offset.1,
            )
        }
        FitMode::None => {
            let scale = if content_scale.is_finite() && content_scale > 0.0 {
                content_scale
            } else {
                1.0
            };
            (
                scale,
                iw * scale,
                ih * scale,
                xmin + content_offset.0,
                ymin + content_offset.1,
            )
        }
    }
}

fn rotate_corners_aabb(
    xmin: f32,
    ymin: f32,
    xmax: f32,
    ymax: f32,
    pivot: (f32, f32),
    rotation_radians: f32,
) -> (f32, f32, f32, f32) {
    if !(rotation_radians.is_finite() && rotation_radians.abs() > 1e-4) {
        return (xmin, ymin, xmax, ymax);
    }
    let (sin_r, cos_r) = rotation_radians.sin_cos();
    let mut rmin_x = f32::INFINITY;
    let mut rmin_y = f32::INFINITY;
    let mut rmax_x = f32::NEG_INFINITY;
    let mut rmax_y = f32::NEG_INFINITY;
    for &(px, py) in &[(xmin, ymin), (xmax, ymin), (xmax, ymax), (xmin, ymax)] {
        let dx = px - pivot.0;
        let dy = py - pivot.1;
        let rx = pivot.0 + dx * cos_r - dy * sin_r;
        let ry = pivot.1 + dx * sin_r + dy * cos_r;
        rmin_x = rmin_x.min(rx);
        rmin_y = rmin_y.min(ry);
        rmax_x = rmax_x.max(rx);
        rmax_y = rmax_y.max(ry);
    }
    (rmin_x, rmin_y, rmax_x, rmax_y)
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
    let one_m_tx = 1.0 - tx;
    let one_m_ty = 1.0 - ty;
    let a00_u8 = src[i00 + 3];
    let a10_u8 = src[i10 + 3];
    let a01_u8 = src[i01 + 3];
    let a11_u8 = src[i11 + 3];
    if (a00_u8 & a10_u8 & a01_u8 & a11_u8) == 255 {
        let mut out = [0u8; 4];
        for c in 0..3 {
            let top = src[i00 + c] as f32 * one_m_tx + src[i10 + c] as f32 * tx;
            let bottom = src[i01 + c] as f32 * one_m_tx + src[i11 + c] as f32 * tx;
            out[c] = (top * one_m_ty + bottom * ty).round().clamp(0.0, 255.0) as u8;
        }
        out[3] = 255;
        return out;
    }
    if (a00_u8 | a10_u8 | a01_u8 | a11_u8) == 0 {
        return [0, 0, 0, 0];
    }
    let a00 = a00_u8 as f32 / 255.0;
    let a10 = a10_u8 as f32 / 255.0;
    let a01 = a01_u8 as f32 / 255.0;
    let a11 = a11_u8 as f32 / 255.0;
    let top_a = a00 * one_m_tx + a10 * tx;
    let bot_a = a01 * one_m_tx + a11 * tx;
    let out_a = top_a * one_m_ty + bot_a * ty;
    if out_a <= 1.0 / 512.0 {
        return [0, 0, 0, 0];
    }
    let inv_a = 1.0 / out_a;
    let mut out = [0u8; 4];
    for c in 0..3 {
        let p00 = src[i00 + c] as f32 * a00;
        let p10 = src[i10 + c] as f32 * a10;
        let p01 = src[i01 + c] as f32 * a01;
        let p11 = src[i11 + c] as f32 * a11;
        let top = p00 * one_m_tx + p10 * tx;
        let bottom = p01 * one_m_tx + p11 * tx;
        let premul = top * one_m_ty + bottom * ty;
        out[c] = (premul * inv_a).round().clamp(0.0, 255.0) as u8;
    }
    out[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
    out
}

fn skia_fill_rule(rule: FillRule) -> SkiaFillRule {
    match rule {
        FillRule::EvenOdd => SkiaFillRule::EvenOdd,
        FillRule::NonZero => SkiaFillRule::Winding,
    }
}

fn build_skia_path(path: &PathData, to_pixel: impl Fn(f32, f32) -> (f32, f32)) -> Option<SkiaPath> {
    if !path.is_valid() {
        return None;
    }
    let mut pb = PathBuilder::new();
    for sp in &path.subpaths {
        if sp.points.len() < 2 {
            continue;
        }
        let p0 = sp.points[0].anchor;
        let (sx0, sy0) = to_pixel(p0.x as f32, p0.y as f32);
        pb.move_to(sx0, sy0);
        let count = sp.points.len();
        let segments = if sp.closed { count } else { count - 1 };
        for index in 0..segments {
            let current = &sp.points[index];
            let next = &sp.points[(index + 1) % count];
            let (to_x, to_y) = to_pixel(next.anchor.x as f32, next.anchor.y as f32);
            if current.handle_out.is_none() && next.handle_in.is_none() {
                pb.line_to(to_x, to_y);
            } else {
                let c1 = current
                    .handle_out
                    .map_or(current.anchor, |off| current.anchor + off);
                let c2 = next.handle_in.map_or(next.anchor, |off| next.anchor + off);
                let (c1x, c1y) = to_pixel(c1.x as f32, c1.y as f32);
                let (c2x, c2y) = to_pixel(c2.x as f32, c2.y as f32);
                pb.cubic_to(c1x, c1y, c2x, c2y, to_x, to_y);
            }
        }
        if sp.closed {
            pb.close();
        }
    }
    pb.finish()
}

fn fill_aa_mask(
    path: &PathData,
    tw: u32,
    th: u32,
    to_pixel: impl Fn(f32, f32) -> (f32, f32),
) -> Option<Mask> {
    let skia_path = build_skia_path(path, to_pixel)?;
    let mut mask = Mask::new(tw, th)?;
    mask.fill_path(
        &skia_path,
        skia_fill_rule(path.fill_rule),
        true,
        SkiaTransform::identity(),
    );
    Some(mask)
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::rect_poly;
    use duckx_geom::{PathAnchor, SubPath};

    fn solid_src(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
        let mut src = vec![0u8; (w * h * 4) as usize];
        for px in src.chunks_exact_mut(4) {
            px.copy_from_slice(&rgba);
        }
        src
    }

    fn cover_opts<'a>(
        src: &'a [u8],
        src_w: u32,
        src_h: u32,
        mask: &'a MaskShape,
        pivot: (f32, f32),
        rotation: f32,
        max_dim: f32,
    ) -> MaskedImageOptions<'a> {
        MaskedImageOptions {
            source_rgba: src,
            src_w,
            src_h,
            mask,
            fit: FitMode::Cover,
            coverage: Coverage::AntiAliased,
            content_offset: (0.0, 0.0),
            content_scale: 1.0,
            rotation_radians: rotation,
            pivot,
            max_dim,
            mask_to_local: None,
            content_bounds: None,
        }
    }

    #[test]
    fn comic_wrapper_matches_direct_cover_bake() {
        let src = solid_src(200, 100, [255, 0, 0, 255]);
        let poly = rect_poly(0.0, 0.0, 50.0, 50.0);
        let mask = MaskShape::ConvexPoly {
            points: poly.clone(),
            radius: 0.0,
        };
        let direct = rasterize_masked_image(&cover_opts(
            &src,
            200,
            100,
            &mask,
            (25.0, 25.0),
            0.0,
            4096.0,
        ))
        .expect("direct");
        let wrapped = crate::rasterize_comic_panel_image(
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
        .expect("wrapper");
        assert_eq!(direct.width, wrapped.width);
        assert_eq!(direct.height, wrapped.height);
        assert_eq!(direct.aabb, wrapped.aabb);
        assert_eq!(direct.rgba, wrapped.rgba);
    }

    #[test]
    fn comic_wrapper_matches_direct_rounded_and_rotated() {
        let src = solid_src(80, 80, [10, 20, 200, 255]);
        let poly = rect_poly(0.0, 0.0, 100.0, 20.0);
        let mask = MaskShape::ConvexPoly {
            points: poly.clone(),
            radius: 0.0,
        };
        let rot = std::f32::consts::FRAC_PI_2;
        let direct =
            rasterize_masked_image(&cover_opts(&src, 80, 80, &mask, (50.0, 50.0), rot, 4096.0))
                .expect("direct");
        let wrapped = crate::rasterize_comic_panel_image(
            &src,
            80,
            80,
            &poly,
            (50.0, 50.0),
            rot,
            (0.0, 0.0),
            1.0,
            4096.0,
            0.0,
        )
        .expect("wrapper");
        assert_eq!(direct.rgba, wrapped.rgba);
        assert_eq!(direct.aabb, wrapped.aabb);

        let poly2 = rect_poly(0.0, 0.0, 64.0, 64.0);
        let mask2 = MaskShape::ConvexPoly {
            points: poly2.clone(),
            radius: 16.0,
        };
        let src2 = solid_src(64, 64, [0, 255, 0, 255]);
        let direct2 = rasterize_masked_image(&cover_opts(
            &src2,
            64,
            64,
            &mask2,
            (32.0, 32.0),
            0.0,
            4096.0,
        ))
        .expect("rounded");
        let wrapped2 = crate::rasterize_comic_panel_image(
            &src2,
            64,
            64,
            &poly2,
            (32.0, 32.0),
            0.0,
            (0.0, 0.0),
            1.0,
            4096.0,
            16.0,
        )
        .expect("rounded wrapper");
        assert_eq!(direct2.rgba, wrapped2.rgba);
    }

    #[test]
    fn max_dim_shrinks_longest_edge() {
        let src = solid_src(2000, 2000, [255, 255, 255, 255]);
        let poly = rect_poly(0.0, 0.0, 2000.0, 2000.0);
        let mask = MaskShape::ConvexPoly {
            points: poly,
            radius: 0.0,
        };
        let full = rasterize_masked_image(&cover_opts(
            &src,
            2000,
            2000,
            &mask,
            (1000.0, 1000.0),
            0.0,
            4096.0,
        ))
        .expect("full");
        let preview = rasterize_masked_image(&cover_opts(
            &src,
            2000,
            2000,
            &mask,
            (1000.0, 1000.0),
            0.0,
            768.0,
        ))
        .expect("preview");
        assert!(full.width.max(full.height) > preview.width.max(preview.height));
        assert!(preview.width.max(preview.height) <= 768);
    }

    #[test]
    fn content_bounds_keeps_image_frame_while_path_masks() {
        let src = solid_src(40, 40, [255, 0, 0, 255]);
        // Circle-ish diamond centered in a larger frame.
        let diamond = PathData::single(
            SubPath::new(
                vec![
                    PathAnchor::corner(duckx_geom::Point::new(20.0, 5.0)),
                    PathAnchor::corner(duckx_geom::Point::new(35.0, 20.0)),
                    PathAnchor::corner(duckx_geom::Point::new(20.0, 35.0)),
                    PathAnchor::corner(duckx_geom::Point::new(5.0, 20.0)),
                ],
                true,
            ),
            duckx_geom::FillRule::NonZero,
        );
        let mask = MaskShape::Path(diamond);
        let baked = rasterize_masked_image(&MaskedImageOptions {
            source_rgba: &src,
            src_w: 40,
            src_h: 40,
            mask: &mask,
            fit: FitMode::Stretch,
            coverage: Coverage::AntiAliased,
            content_offset: (0.0, 0.0),
            content_scale: 1.0,
            rotation_radians: 0.0,
            pivot: (20.0, 20.0),
            max_dim: 4096.0,
            mask_to_local: None,
            content_bounds: Some((0.0, 0.0, 40.0, 40.0)),
        })
        .expect("content_bounds bake");
        assert_eq!(baked.aabb, (0.0, 0.0, 40.0, 40.0));
        assert_eq!((baked.width, baked.height), (40, 40));
        // Corner of the frame stays outside the diamond.
        assert_eq!(baked.rgba[3], 0);
        let mid = (((baked.height / 2) * baked.width + baked.width / 2) * 4) as usize;
        assert_eq!(baked.rgba[mid + 3], 255);
    }

    #[test]
    fn rejects_empty_poly_or_zero_source() {
        let src = solid_src(8, 8, [255, 0, 0, 255]);
        let empty = MaskShape::ConvexPoly {
            points: vec![],
            radius: 0.0,
        };
        assert!(
            rasterize_masked_image(&cover_opts(&src, 8, 8, &empty, (0.0, 0.0), 0.0, 64.0,))
                .is_none()
        );
        let poly = rect_poly(0.0, 0.0, 8.0, 8.0);
        let mask = MaskShape::ConvexPoly {
            points: poly,
            radius: 0.0,
        };
        assert!(
            rasterize_masked_image(&cover_opts(&src, 0, 8, &mask, (4.0, 4.0), 0.0, 64.0,))
                .is_none()
        );
    }

    #[test]
    fn comic_wrapper_aa_keeps_outside_corner_clear() {
        let src = solid_src(64, 64, [0, 255, 0, 255]);
        let poly = rect_poly(0.0, 0.0, 64.0, 64.0);
        let baked = crate::rasterize_comic_panel_image(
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
        let mut found_partial = false;
        for px in baked.rgba.chunks_exact(4) {
            if (1..255).contains(&px[3]) {
                found_partial = true;
                break;
            }
        }
        assert!(found_partial);
    }

    fn unit_square_path(fill_rule: FillRule) -> PathData {
        PathData::single(
            SubPath::new(
                vec![
                    PathAnchor::corner(duckx_geom::Point::new(0.0, 0.0)),
                    PathAnchor::corner(duckx_geom::Point::new(1.0, 0.0)),
                    PathAnchor::corner(duckx_geom::Point::new(1.0, 1.0)),
                    PathAnchor::corner(duckx_geom::Point::new(0.0, 1.0)),
                ],
                true,
            ),
            fill_rule,
        )
    }

    fn annulus_path(fill_rule: FillRule) -> PathData {
        let outer = SubPath::new(
            vec![
                PathAnchor::corner(duckx_geom::Point::new(0.0, 0.0)),
                PathAnchor::corner(duckx_geom::Point::new(64.0, 0.0)),
                PathAnchor::corner(duckx_geom::Point::new(64.0, 64.0)),
                PathAnchor::corner(duckx_geom::Point::new(0.0, 64.0)),
            ],
            true,
        );
        let hole = SubPath::new(
            vec![
                PathAnchor::corner(duckx_geom::Point::new(16.0, 16.0)),
                PathAnchor::corner(duckx_geom::Point::new(48.0, 16.0)),
                PathAnchor::corner(duckx_geom::Point::new(48.0, 48.0)),
                PathAnchor::corner(duckx_geom::Point::new(16.0, 48.0)),
            ],
            true,
        );
        PathData::new(vec![outer, hole], fill_rule)
    }

    #[test]
    fn path_mask_evenodd_keeps_hole_transparent() {
        let path = annulus_path(FillRule::EvenOdd);
        let baked =
            rasterize_mask_coverage(&MaskShape::Path(path), 64, 64, None, Coverage::AntiAliased)
                .expect("coverage");
        let hole = ((32 * 64 + 32) * 4) as usize;
        assert_eq!(baked.rgba[hole], 0);
        let rim = ((8 * 64 + 8) * 4) as usize;
        assert!(baked.rgba[rim] > 200);
        assert_eq!(baked.rgba[rim + 3], 255);
    }

    #[test]
    fn path_mask_nonzero_fill_rule_differs_from_evenodd() {
        let evenodd = rasterize_mask_coverage(
            &MaskShape::Path(annulus_path(FillRule::EvenOdd)),
            64,
            64,
            None,
            Coverage::AntiAliased,
        )
        .expect("evenodd");
        let nonzero = rasterize_mask_coverage(
            &MaskShape::Path(annulus_path(FillRule::NonZero)),
            64,
            64,
            None,
            Coverage::AntiAliased,
        )
        .expect("nonzero");
        let hole = ((32 * 64 + 32) * 4) as usize;
        assert_eq!(evenodd.rgba[hole], 0);
        // Same winding on both rings → NonZero fills the hole.
        assert!(nonzero.rgba[hole] > 200);
    }

    #[test]
    fn path_aa_edge_is_not_binary() {
        let path = PathData::single(
            SubPath::new(
                vec![
                    PathAnchor::corner(duckx_geom::Point::new(0.0, 0.0)),
                    PathAnchor::corner(duckx_geom::Point::new(32.0, 0.0)),
                    PathAnchor::corner(duckx_geom::Point::new(0.0, 32.0)),
                ],
                true,
            ),
            FillRule::NonZero,
        );
        let baked =
            rasterize_mask_coverage(&MaskShape::Path(path), 32, 32, None, Coverage::AntiAliased)
                .expect("aa");
        let mut found_partial = false;
        for px in baked.rgba.chunks_exact(4) {
            let a = px[0];
            if (1..255).contains(&a) {
                found_partial = true;
                break;
            }
        }
        assert!(found_partial, "expected anti-aliased fringe");
    }

    #[test]
    fn path_coverage_grayscale_is_opaque_alpha() {
        let baked = rasterize_mask_coverage(
            &MaskShape::Path(unit_square_path(FillRule::NonZero)),
            8,
            8,
            Some(Affine::scale(8.0)),
            Coverage::AntiAliased,
        )
        .expect("coverage");
        for px in baked.rgba.chunks_exact(4) {
            if px[0] > 0 {
                assert_eq!(px[0], px[1]);
                assert_eq!(px[1], px[2]);
                assert_eq!(px[3], 255);
            }
        }
    }

    #[test]
    fn path_world_affine_aligns_unit_square_to_buffer() {
        let baked = rasterize_mask_coverage(
            &MaskShape::Path(unit_square_path(FillRule::NonZero)),
            16,
            16,
            Some(Affine::scale(16.0)),
            Coverage::AntiAliased,
        )
        .expect("aligned");
        let mid = ((8 * 16 + 8) * 4) as usize;
        assert!(baked.rgba[mid] > 200);
        assert_eq!(baked.width, 16);
        assert_eq!(baked.height, 16);
    }

    /// Writes a small Path+AA coverage PNG under `target/` for iPad visual attach.
    #[test]
    fn path_aa_writes_preview_png_fixture() {
        let baked = rasterize_mask_coverage(
            &MaskShape::Path(annulus_path(FillRule::EvenOdd)),
            128,
            128,
            None,
            Coverage::AntiAliased,
        )
        .expect("coverage");
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/masked-image-fixtures");
        std::fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("path_aa_annulus_evenodd.png");
        image::save_buffer(
            &path,
            &baked.rgba,
            baked.width,
            baked.height,
            image::ColorType::Rgba8,
        )
        .expect("write png");
        assert!(path.is_file());
    }

    #[test]
    fn sample_bilinear_uses_premultiplied_alpha_without_dark_fringe() {
        let src = [
            255, 220, 0, 255, // (0,0) opaque yellow
            0, 0, 0, 0, // (1,0) transparent black
        ];
        let mid = sample_bilinear(&src, 2, 1, 0.5, 0.0);
        assert_eq!(mid, [255, 220, 0, 128]);
    }

    #[test]
    fn sample_bilinear_opaque_fast_path_interpolates_channels_accurately() {
        let src = [
            0, 100, 200, 255, // (0,0)
            100, 200, 0, 255, // (1,0)
            200, 0, 100, 255, // (0,1)
            200, 100, 200, 255, // (1,1)
        ];
        assert_eq!(sample_bilinear(&src, 2, 2, 0.5, 0.0), [50, 150, 100, 255]);
        assert_eq!(sample_bilinear(&src, 2, 2, 0.5, 0.5), [125, 100, 125, 255]);

        let transparent = [0u8; 16];
        assert_eq!(
            sample_bilinear(&transparent, 2, 2, 0.25, 0.75),
            [0, 0, 0, 0]
        );
    }
}
