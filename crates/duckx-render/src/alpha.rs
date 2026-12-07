//! GPU texture alpha-bleeding and CPU premultiplied-alpha helpers.
//!
//! GPUI (`PolychromeSprite`) uploads straight-alpha `BGRA8` textures and samples
//! them with hardware linear filtering (`D3D11_FILTER_MIN_MAG_MIP_LINEAR`,
//! Metal `linear`, WGPU `linear`) before straight-alpha blending
//! (`SRC_ALPHA / INV_SRC_ALPHA`). When transparent (`a == 0`) pixels carry
//! `(0, 0, 0)` RGB—which is standard in PNG/SVG/rasterized outputs—hardware
//! bilinear filtering pulls adjacent edge colors toward black, creating a dark
//! fringe when scaled or positioned at subpixel coordinates.
//!
//! To prevent this without modifying GPUI or mutating canonical `DecodedImage`
//! pixel data (save/export/crop/color-pick/hit-masks remain untouched), all
//! transient `BGRA` GPU upload buffers run through [`rgba_to_gpu_bgra`] or
//! [`bleed_bgra_transparent_rgb`], which dilate nearby edge RGB into `a == 0`
//! border pixels while keeping `a == 0` intact. If GPUI later migrates to a
//! premultiplied `RenderImage` pipeline, this module is the single switch point.

use std::sync::atomic::{AtomicBool, Ordering};

use image::{RgbaImage, imageops};

/// Default dilation radius (in pixels) for [`bleed_bgra_transparent_rgb`].
/// 3 pixels comfortably covers 2x2 bilinear footprints plus mild downsampling.
pub const DEFAULT_ALPHA_BLEED_RADIUS: usize = 3;

/// Edge-clamp border padding (in texels per side) added to GPU BGRA textures.
/// Prevents GPUI's unpadded shared-atlas `PolychromeSprite` bilinear sampler
/// from bleeding `(0, 0, 0, 0)` or neighboring tiles into image borders.
pub const GPU_IMAGE_EDGE_PAD: u32 = 1;

/// Maximum unpadded source edge eligible for [`pad_bgra_edge_clamp`].
/// Leaves headroom under GPUI's `MAX_ATLAS_SIZE` (`16_384`) so padded images stay
/// at most `16_382` and never collide with unpadded `16_383..=16_384` textures.
pub const MAX_PADDED_GPU_EDGE: u32 = 16_380;

/// Dilates neighbor RGB into adjacent `a == 0` pixels of a straight-alpha BGRA buffer.
///
/// Only `B, G, R` of `a == 0` pixels are updated; `A` remains `0` and all `a > 0`
/// pixels are untouched.
pub fn bleed_bgra_transparent_rgb(width: u32, height: u32, bgra: &mut [u8]) {
    let _ = bleed_bgra_transparent_rgb_cancellable(
        width,
        height,
        bgra,
        DEFAULT_ALPHA_BLEED_RADIUS,
        None,
    );
}

/// Cancellable version of [`bleed_bgra_transparent_rgb`] with an explicit dilation radius.
///
/// Returns `false` only when aborted via `cancel`.
pub fn bleed_bgra_transparent_rgb_cancellable(
    width: u32,
    height: u32,
    bgra: &mut [u8],
    radius: usize,
    cancel: Option<&AtomicBool>,
) -> bool {
    if width == 0 || height == 0 || radius == 0 {
        return true;
    }
    let w = width as usize;
    let h = height as usize;
    let Some(pixel_count) = w.checked_mul(h) else {
        return true;
    };
    let Some(expected_len) = pixel_count.checked_mul(4) else {
        return true;
    };
    if bgra.len() != expected_len {
        return true;
    }

    // Fast path: skip allocation when the image has no alpha boundary (either all
    // opaque or completely transparent).
    let mut has_zero_alpha = false;
    let mut has_nonzero_alpha = false;
    for (idx, px) in bgra.as_chunks::<4>().0.iter().enumerate() {
        if idx & 4095 == 0 && cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return false;
        }
        if px[3] == 0 {
            has_zero_alpha = true;
        } else {
            has_nonzero_alpha = true;
        }
        if has_zero_alpha && has_nonzero_alpha {
            break;
        }
    }
    if !has_zero_alpha || !has_nonzero_alpha {
        return true;
    }

    // 0 = unfilled transparent, 1 = filled (opaque/translucent or bled), 2 = queued frontier.
    let mut state = vec![0u8; pixel_count];
    for (idx, px) in bgra.as_chunks::<4>().0.iter().enumerate() {
        if px[3] > 0 {
            state[idx] = 1;
        }
    }

    let mut frontier = Vec::new();
    for y in 0..h {
        if y & 63 == 0 && cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return false;
        }
        for x in 0..w {
            let idx = y * w + x;
            if state[idx] != 0 {
                continue;
            }
            let has_filled_neighbor = (-1isize..=1).any(|dy| {
                let ny = y as isize + dy;
                if ny < 0 || ny >= h as isize {
                    return false;
                }
                (-1isize..=1).any(|dx| {
                    if dx == 0 && dy == 0 {
                        return false;
                    }
                    let nx = x as isize + dx;
                    if nx < 0 || nx >= w as isize {
                        return false;
                    }
                    state[ny as usize * w + nx as usize] == 1
                })
            });
            if has_filled_neighbor {
                state[idx] = 2;
                frontier.push(idx);
            }
        }
    }

    let mut next_colors: Vec<(usize, [u8; 3])> = Vec::new();
    for pass in 0..radius {
        if frontier.is_empty() {
            break;
        }
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return false;
        }
        next_colors.clear();
        next_colors.reserve(frontier.len());

        for &idx in &frontier {
            let x = idx % w;
            let y = idx / w;
            let mut sum_b = 0u32;
            let mut sum_g = 0u32;
            let mut sum_r = 0u32;
            let mut sum_w = 0u32;

            for dy in -1isize..=1 {
                let ny = y as isize + dy;
                if ny < 0 || ny >= h as isize {
                    continue;
                }
                for dx in -1isize..=1 {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let nx = x as isize + dx;
                    if nx < 0 || nx >= w as isize {
                        continue;
                    }
                    let n = ny as usize * w + nx as usize;
                    // Only read already-filled neighbors (`state == 1`) so the
                    // pass stays symmetric and independent of scan order.
                    if state[n] != 1 {
                        continue;
                    }
                    let off = n * 4;
                    let a = bgra[off + 3] as u32;
                    let weight = if a > 0 { a } else { 255 };
                    sum_b += bgra[off] as u32 * weight;
                    sum_g += bgra[off + 1] as u32 * weight;
                    sum_r += bgra[off + 2] as u32 * weight;
                    sum_w += weight;
                }
            }

            if sum_w > 0 {
                let half = sum_w / 2;
                next_colors.push((
                    idx,
                    [
                        ((sum_b + half) / sum_w) as u8,
                        ((sum_g + half) / sum_w) as u8,
                        ((sum_r + half) / sum_w) as u8,
                    ],
                ));
            }
        }

        for &(idx, [b, g, r]) in &next_colors {
            let off = idx * 4;
            bgra[off] = b;
            bgra[off + 1] = g;
            bgra[off + 2] = r;
            // Preserve `bgra[off + 3] == 0`.
            state[idx] = 1;
        }

        if pass + 1 < radius {
            let mut next_frontier = Vec::new();
            for &idx in &frontier {
                let x = idx % w;
                let y = idx / w;
                for dy in -1isize..=1 {
                    let ny = y as isize + dy;
                    if ny < 0 || ny >= h as isize {
                        continue;
                    }
                    for dx in -1isize..=1 {
                        if dx == 0 && dy == 0 {
                            continue;
                        }
                        let nx = x as isize + dx;
                        if nx < 0 || nx >= w as isize {
                            continue;
                        }
                        let n = ny as usize * w + nx as usize;
                        if state[n] == 0 {
                            state[n] = 2;
                            next_frontier.push(n);
                        }
                    }
                }
            }
            frontier = next_frontier;
        }
    }

    true
}

/// Converts straight RGBA bytes to straight BGRA bytes prepared for GPUI upload
/// (with transparent edge RGB dilated via [`bleed_bgra_transparent_rgb`]).
pub fn rgba_to_gpu_bgra(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    rgba_to_gpu_bgra_impl(width, height, rgba, None)
}

/// Cancellable version of [`rgba_to_gpu_bgra`].
pub fn rgba_to_gpu_bgra_cancellable(
    width: u32,
    height: u32,
    rgba: &[u8],
    cancel: &AtomicBool,
) -> Option<Vec<u8>> {
    rgba_to_gpu_bgra_impl(width, height, rgba, Some(cancel))
}

fn rgba_to_gpu_bgra_impl(
    width: u32,
    height: u32,
    rgba: &[u8],
    cancel: Option<&AtomicBool>,
) -> Option<Vec<u8>> {
    if width == 0 || height == 0 {
        return None;
    }
    let expected = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if rgba.len() != expected {
        return None;
    }

    let mut bgra = Vec::with_capacity(expected);
    let mut has_zero_alpha = false;
    let mut has_nonzero_alpha = false;
    let block_bytes = 4 * 4096;
    for (block_idx, block) in rgba.chunks(block_bytes).enumerate() {
        if block_idx & 7 == 0 && cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return None;
        }
        for px in block.as_chunks::<4>().0 {
            let a = px[3];
            if a == 0 {
                has_zero_alpha = true;
            } else {
                has_nonzero_alpha = true;
            }
            bgra.extend_from_slice(&[px[2], px[1], px[0], a]);
        }
    }

    if has_zero_alpha
        && has_nonzero_alpha
        && !bleed_bgra_transparent_rgb_cancellable(
            width,
            height,
            &mut bgra,
            DEFAULT_ALPHA_BLEED_RADIUS,
            cancel,
        )
    {
        return None;
    }

    Some(bgra)
}

/// Resizes straight RGBA pixels in premultiplied space so transparent borders do
/// not bleed black into semi-transparent edges.
pub fn resize_rgba_premultiplied(
    src_rgba: &[u8],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    filter: imageops::FilterType,
) -> Option<Vec<u8>> {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return None;
    }
    let expected = (src_w as usize)
        .checked_mul(src_h as usize)?
        .checked_mul(4)?;
    if src_rgba.len() != expected {
        return None;
    }
    if src_w == dst_w && src_h == dst_h {
        return Some(src_rgba.to_vec());
    }

    if matches!(filter, imageops::FilterType::Nearest)
        || src_rgba.as_chunks::<4>().0.iter().all(|px| px[3] == 255)
    {
        let img = RgbaImage::from_raw(src_w, src_h, src_rgba.to_vec())?;
        return Some(imageops::resize(&img, dst_w, dst_h, filter).into_raw());
    }

    let mut premul = Vec::with_capacity(expected);
    for px in src_rgba.as_chunks::<4>().0 {
        let a = px[3] as u16;
        if a == 0 {
            premul.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            premul.extend_from_slice(px);
        } else {
            premul.push(((px[0] as u16 * a + 127) / 255) as u8);
            premul.push(((px[1] as u16 * a + 127) / 255) as u8);
            premul.push(((px[2] as u16 * a + 127) / 255) as u8);
            premul.push(px[3]);
        }
    }

    let premul_img = RgbaImage::from_raw(src_w, src_h, premul)?;
    let mut out = imageops::resize(&premul_img, dst_w, dst_h, filter).into_raw();

    for px in out.as_chunks_mut::<4>().0 {
        let a = px[3];
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
        } else if a < 255 {
            let a16 = a as u16;
            let half = a16 / 2;
            px[0] = (((px[0] as u16 * 255) + half) / a16).min(255) as u8;
            px[1] = (((px[1] as u16 * 255) + half) / a16).min(255) as u8;
            px[2] = (((px[2] as u16 * 255) + half) / a16).min(255) as u8;
        }
    }

    Some(out)
}

/// Computes aspect-preserving thumbnail dimensions fitting within `max_edge x max_edge`.
pub fn fit_thumbnail_dimensions(src_w: u32, src_h: u32, max_edge: u32) -> (u32, u32) {
    let max_edge = max_edge.max(1);
    let sw = src_w.max(1);
    let sh = src_h.max(1);
    if sw <= max_edge && sh <= max_edge {
        return (sw, sh);
    }
    let ratio = (max_edge as f64 / sw as f64).min(max_edge as f64 / sh as f64);
    let tw = ((sw as f64 * ratio).round() as u32).clamp(1, max_edge);
    let th = ((sh as f64 * ratio).round() as u32).clamp(1, max_edge);
    (tw, th)
}

/// Adds a [`GPU_IMAGE_EDGE_PAD`]-texel edge-clamped border around a BGRA buffer.
///
/// Edge pixels are duplicated outward into the 1px border (and corner pixels
/// into the 4 corners) so GPU bilinear sampling inside the original `[1..w+1, 1..h+1]`
/// sub-tile never leaks transparent black or adjacent atlas tiles from GPUI's
/// unpadded shared sprite atlas.
pub fn pad_bgra_edge_clamp(width: u32, height: u32, bgra: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if width == 0 || height == 0 {
        return None;
    }
    let w = width as usize;
    let h = height as usize;
    let src_stride = w.checked_mul(4)?;
    let expected = src_stride.checked_mul(h)?;
    if bgra.len() != expected {
        return None;
    }
    if width > MAX_PADDED_GPU_EDGE || height > MAX_PADDED_GPU_EDGE {
        return Some((width, height, bgra.to_vec()));
    }

    let pad = GPU_IMAGE_EDGE_PAD as usize;
    let out_w = width + GPU_IMAGE_EDGE_PAD * 2;
    let out_h = height + GPU_IMAGE_EDGE_PAD * 2;
    let dst_stride = (out_w as usize).checked_mul(4)?;
    let out_len = dst_stride.checked_mul(out_h as usize)?;
    let mut out = vec![0u8; out_len];

    for y in 0..h {
        let src_row = &bgra[y * src_stride..(y + 1) * src_stride];
        let dst_row = &mut out[(y + pad) * dst_stride..(y + pad + 1) * dst_stride];
        dst_row[0..4].copy_from_slice(&src_row[0..4]);
        dst_row[4..(w + 1) * 4].copy_from_slice(src_row);
        dst_row[(w + 1) * 4..(w + 2) * 4].copy_from_slice(&src_row[(w - 1) * 4..w * 4]);
    }

    out.copy_within(dst_stride..2 * dst_stride, 0);
    out.copy_within(h * dst_stride..(h + 1) * dst_stride, (h + 1) * dst_stride);

    Some((out_w, out_h, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bleed_fills_transparent_border_preserving_alpha_zero() {
        // 6x1 BGRA: [yellow opaque, 5x transparent black]
        let mut bgra = vec![
            0, 220, 255, 255, // x=0: yellow (R=255, G=220, B=0, A=255)
            0, 0, 0, 0, // x=1
            0, 0, 0, 0, // x=2
            0, 0, 0, 0, // x=3
            0, 0, 0, 0, // x=4
            0, 0, 0, 0, // x=5
        ];

        bleed_bgra_transparent_rgb(6, 1, &mut bgra);

        // Opaque pixel untouched.
        assert_eq!(&bgra[0..4], &[0, 220, 255, 255]);
        // Pixels within DEFAULT_ALPHA_BLEED_RADIUS (3) get yellow RGB with A=0.
        for x in 1..=DEFAULT_ALPHA_BLEED_RADIUS {
            assert_eq!(&bgra[x * 4..x * 4 + 4], &[0, 220, 255, 0], "x={x}");
        }
        // Beyond radius stays [0, 0, 0, 0].
        assert_eq!(&bgra[4 * 4..4 * 4 + 4], &[0, 0, 0, 0]);
        assert_eq!(&bgra[5 * 4..5 * 4 + 4], &[0, 0, 0, 0]);

        // Simulated hardware bilinear midpoint between x=0 and x=1 has pure yellow RGB.
        let mid_b = (bgra[0] as u16 + bgra[4] as u16) / 2;
        let mid_g = (bgra[1] as u16 + bgra[5] as u16) / 2;
        let mid_r = (bgra[2] as u16 + bgra[6] as u16) / 2;
        let mid_a = (bgra[3] as u16 + bgra[7] as u16) / 2;
        assert_eq!((mid_b, mid_g, mid_r, mid_a), (0, 220, 255, 127));
    }

    #[test]
    fn bleed_fast_paths_opaque_and_fully_transparent_buffers() {
        let opaque_orig = vec![10, 20, 30, 255, 40, 50, 60, 255];
        let mut opaque = opaque_orig.clone();
        bleed_bgra_transparent_rgb(2, 1, &mut opaque);
        assert_eq!(opaque, opaque_orig);

        let empty_orig = vec![1, 2, 3, 0, 4, 5, 6, 0];
        let mut empty = empty_orig.clone();
        bleed_bgra_transparent_rgb(2, 1, &mut empty);
        assert_eq!(empty, empty_orig);
    }

    #[test]
    fn resize_rgba_premultiplied_avoids_dark_edge_on_transparent_boundary() {
        // 4x2: left half opaque yellow, right half transparent black.
        let mut rgba = Vec::with_capacity(4 * 2 * 4);
        for _y in 0..2 {
            rgba.extend_from_slice(&[255, 220, 0, 255]);
            rgba.extend_from_slice(&[255, 220, 0, 255]);
            rgba.extend_from_slice(&[0, 0, 0, 0]);
            rgba.extend_from_slice(&[0, 0, 0, 0]);
        }

        let resized =
            resize_rgba_premultiplied(&rgba, 4, 2, 3, 2, imageops::FilterType::Triangle).unwrap();

        let mut saw_semi_transparent = false;
        for px in resized.as_chunks::<4>().0 {
            let a = px[3];
            if a > 0 && a < 255 {
                saw_semi_transparent = true;
                assert!(
                    px[0] >= 250 && px[1] >= 215 && px[2] <= 5,
                    "expected pure yellow RGB on semi-transparent edge, got {px:?}"
                );
            }
        }
        assert!(saw_semi_transparent);
    }

    #[test]
    fn pad_bgra_edge_clamp_duplicates_edges_and_corners() {
        let tl = [10, 20, 30, 255];
        let tr = [40, 50, 60, 200];
        let bl = [70, 80, 90, 150];
        let br = [100, 110, 120, 100];
        let mut src = Vec::with_capacity(16);
        src.extend_from_slice(&tl);
        src.extend_from_slice(&tr);
        src.extend_from_slice(&bl);
        src.extend_from_slice(&br);

        let (pw, ph, padded) = pad_bgra_edge_clamp(2, 2, &src).unwrap();
        assert_eq!((pw, ph), (4, 4));
        let px = |x: usize, y: usize| -> [u8; 4] {
            let i = (y * 4 + x) * 4;
            [padded[i], padded[i + 1], padded[i + 2], padded[i + 3]]
        };

        // Row 0 (top clamp + corners)
        assert_eq!(px(0, 0), tl);
        assert_eq!(px(1, 0), tl);
        assert_eq!(px(2, 0), tr);
        assert_eq!(px(3, 0), tr);
        // Row 1 (tl, tr + left/right clamp)
        assert_eq!(px(0, 1), tl);
        assert_eq!(px(1, 1), tl);
        assert_eq!(px(2, 1), tr);
        assert_eq!(px(3, 1), tr);
        // Row 2 (bl, br + left/right clamp)
        assert_eq!(px(0, 2), bl);
        assert_eq!(px(1, 2), bl);
        assert_eq!(px(2, 2), br);
        assert_eq!(px(3, 2), br);
        // Row 3 (bottom clamp + corners)
        assert_eq!(px(0, 3), bl);
        assert_eq!(px(1, 3), bl);
        assert_eq!(px(2, 3), br);
        assert_eq!(px(3, 3), br);
    }

    #[test]
    fn pad_bgra_edge_clamp_handles_1x1_and_preserves_alpha() {
        let src = [10, 20, 30, 128];
        let (pw, ph, padded) = pad_bgra_edge_clamp(1, 1, &src).unwrap();
        assert_eq!((pw, ph), (3, 3));
        for px in padded.as_chunks::<4>().0 {
            assert_eq!(*px, src);
        }
    }
}
