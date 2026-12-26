//! Detail and optical effects: Presence (Texture/Clarity/Dehaze), Sharpen (Unsharp Mask + Edge Masking),
//! Denoise (YCbCr edge-preserving bilateral), Vignette, Film Grain, and Glow / Halation.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use duckx_core::{
    DenoiseParams, FilmGrainParams, GlowParams, PresenceParams, SharpenParams, VignetteParams,
};

use super::{
    LinearRgbaBuffer, STRIP_ROWS, approx_gaussian_rgb_f32, blend_with_strength_mask,
    box_blur_plane_f32, linear_to_srgb_f32, luma_linear, smoothstep, srgb_f32_to_linear,
};
use crate::decode::DecodedImage;

pub(crate) fn apply_presence(
    src: &LinearRgbaBuffer,
    p: &PresenceParams,
    mask: Option<&DecodedImage>,
    buffer_scale: f32,
    cancel: &AtomicBool,
) -> Option<LinearRgbaBuffer> {
    if p.texture.abs() <= 1e-4 && p.clarity.abs() <= 1e-4 && p.dehaze.abs() <= 1e-4 {
        return Some(src.clone());
    }

    let w = src.width;
    let h = src.height;
    let n = (w as usize) * (h as usize);
    let tex = p.texture / 100.0;
    let clr = p.clarity / 100.0;
    let dhz = p.dehaze / 100.0;

    let luma_s: Vec<f32> = src
        .rgba
        .chunks_exact(4)
        .map(|px| linear_to_srgb_f32(luma_linear(px[0].max(0.0), px[1].max(0.0), px[2].max(0.0))))
        .collect();

    let tex_base = if tex.abs() > 1e-4 {
        let r = (2.0 * buffer_scale).round().clamp(1.0, 12.0) as i32;
        Some(box_blur_plane_f32(&luma_s, w, h, r, cancel)?)
    } else {
        None
    };
    let clr_base = if clr.abs() > 1e-4 {
        let r = (10.0 * buffer_scale).round().clamp(2.0, 36.0) as i32;
        Some(box_blur_plane_f32(&luma_s, w, h, r, cancel)?)
    } else {
        None
    };

    // Simplified Dark Channel Prior estimate for Dehaze.
    let (atm, transmission) = if dhz.abs() > 1e-4 {
        let mut dark = vec![0.0f32; n];
        for (i, px) in src.rgba.chunks_exact(4).enumerate() {
            dark[i] = linear_to_srgb_f32(px[0].max(0.0).min(px[1].max(0.0)).min(px[2].max(0.0)))
                .clamp(0.0, 1.0);
        }
        let r = (6.0 * buffer_scale).round().clamp(2.0, 20.0) as i32;
        let dark_smooth = box_blur_plane_f32(&dark, w, h, r, cancel)?;
        // Estimate atmospheric light A from bright pixels in dark channel.
        let mut sample_max = 0.0f32;
        let step = (n / 1024).max(1);
        let mut sum_a = 0.0f32;
        let mut cnt_a = 0usize;
        for idx in (0..n).step_by(step) {
            sample_max = sample_max.max(dark_smooth[idx]);
        }
        let thresh = (sample_max * 0.9).max(0.5);
        for idx in (0..n).step_by(step) {
            if dark_smooth[idx] >= thresh {
                sum_a += luma_s[idx].clamp(0.0, 1.0);
                cnt_a += 1;
            }
        }
        let a_val = if cnt_a > 0 {
            (sum_a / cnt_a as f32).clamp(0.65, 1.0)
        } else {
            0.95
        };
        (a_val, Some(dark_smooth))
    } else {
        (0.95, None)
    };

    let mut out = vec![0.0f32; src.rgba.len()];
    let mut y = 0u32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        for row in y..y_end {
            let row_px = (row as usize) * (w as usize);
            for x in 0..w {
                let p_idx = row_px + x as usize;
                let i = p_idx * 4;
                let r = src.rgba[i].max(0.0);
                let g = src.rgba[i + 1].max(0.0);
                let b = src.rgba[i + 2].max(0.0);
                let a = src.rgba[i + 3];

                let sy = luma_s[p_idx];
                let mut delta_s = 0.0f32;
                if let Some(ref tb) = tex_base {
                    delta_s += (sy - tb[p_idx]) * tex * 0.9;
                }
                if let Some(ref cb) = clr_base {
                    let mid_w = (4.0 * sy.clamp(0.0, 1.0) * (1.0 - sy.clamp(0.0, 1.0))).clamp(0.0, 1.0);
                    delta_s += (sy - cb[p_idx]) * clr * 0.85 * (0.25 + 0.75 * mid_w);
                }

                let mut sr = linear_to_srgb_f32(r);
                let mut sg = linear_to_srgb_f32(g);
                let mut sb = linear_to_srgb_f32(b);

                if delta_s.abs() > 1e-6 {
                    sr = (sr + delta_s).max(0.0);
                    sg = (sg + delta_s).max(0.0);
                    sb = (sb + delta_s).max(0.0);
                }

                if let Some(ref d_map) = transmission {
                    let omega = dhz * 0.82;
                    let t = (1.0 - omega * (d_map[p_idx] / atm.max(0.2))).clamp(0.22, 1.45);
                    if dhz > 0.0 {
                        sr = ((sr - atm) / t + atm).max(0.0);
                        sg = ((sg - atm) / t + atm).max(0.0);
                        sb = ((sb - atm) / t + atm).max(0.0);
                    } else {
                        let haze = (-dhz).clamp(0.0, 1.0) * 0.65;
                        sr = sr * (1.0 - haze) + atm * haze;
                        sg = sg * (1.0 - haze) + atm * haze;
                        sb = sb * (1.0 - haze) + atm * haze;
                    }
                }

                out[i] = srgb_f32_to_linear(sr);
                out[i + 1] = srgb_f32_to_linear(sg);
                out[i + 2] = srgb_f32_to_linear(sb);
                out[i + 3] = a;
            }
        }
        y = y_end;
    }

    if !blend_with_strength_mask(src, &mut out, p.strength, mask, cancel) {
        return None;
    }
    Some(LinearRgbaBuffer {
        width: w,
        height: h,
        rgba: Arc::from(out),
    })
}

pub(crate) fn apply_sharpen(
    src: &LinearRgbaBuffer,
    p: &SharpenParams,
    mask: Option<&DecodedImage>,
    buffer_scale: f32,
    cancel: &AtomicBool,
) -> Option<LinearRgbaBuffer> {
    if p.amount <= 1e-4 {
        return Some(src.clone());
    }
    let w = src.width;
    let h = src.height;
    let n = (w as usize) * (h as usize);
    let luma: Vec<f32> = src
        .rgba
        .chunks_exact(4)
        .map(|px| linear_to_srgb_f32(luma_linear(px[0].max(0.0), px[1].max(0.0), px[2].max(0.0))))
        .collect();

    let rad = (p.radius * buffer_scale).round().clamp(1.0, 12.0) as i32;
    let blurred = box_blur_plane_f32(&luma, w, h, rad, cancel)?;
    let amt = (p.amount / 100.0) * (1.0 + (p.detail / 100.0) * 0.65);
    let mask_thresh = (p.masking / 100.0).clamp(0.0, 1.0);

    // Optional Sobel edge magnitude for edge masking (keeps skin/sky smooth).
    let edge_mag = if mask_thresh > 1e-4 {
        let mut e = vec![0.0f32; n];
        let wu = w as usize;
        let hu = h as usize;
        for row in 1..hu.saturating_sub(1) {
            if row % STRIP_ROWS as usize == 0 && cancel.load(Ordering::Relaxed) {
                return None;
            }
            for col in 1..wu.saturating_sub(1) {
                let gx = -luma[(row - 1) * wu + col - 1]
                    + luma[(row - 1) * wu + col + 1]
                    - 2.0 * luma[row * wu + col - 1]
                    + 2.0 * luma[row * wu + col + 1]
                    - luma[(row + 1) * wu + col - 1]
                    + luma[(row + 1) * wu + col + 1];
                let gy = -luma[(row - 1) * wu + col - 1]
                    - 2.0 * luma[(row - 1) * wu + col]
                    - luma[(row - 1) * wu + col + 1]
                    + luma[(row + 1) * wu + col - 1]
                    + 2.0 * luma[(row + 1) * wu + col]
                    + luma[(row + 1) * wu + col + 1];
                e[row * wu + col] = (gx * gx + gy * gy).sqrt().clamp(0.0, 1.0);
            }
        }
        Some(box_blur_plane_f32(&e, w, h, 2, cancel)?)
    } else {
        None
    };

    let mut out = vec![0.0f32; src.rgba.len()];
    let mut y = 0u32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        for row in y..y_end {
            let row_px = (row as usize) * (w as usize);
            for x in 0..w {
                let p_idx = row_px + x as usize;
                let i = p_idx * 4;
                let diff = luma[p_idx] - blurred[p_idx];
                let em = if let Some(ref edges) = edge_mag {
                    smoothstep(mask_thresh * 0.35, (mask_thresh * 0.75 + 0.08).min(1.0), edges[p_idx])
                } else {
                    1.0
                };
                let delta = diff * amt * em;
                let sr = (linear_to_srgb_f32(src.rgba[i].max(0.0)) + delta).max(0.0);
                let sg = (linear_to_srgb_f32(src.rgba[i + 1].max(0.0)) + delta).max(0.0);
                let sb = (linear_to_srgb_f32(src.rgba[i + 2].max(0.0)) + delta).max(0.0);
                out[i] = srgb_f32_to_linear(sr);
                out[i + 1] = srgb_f32_to_linear(sg);
                out[i + 2] = srgb_f32_to_linear(sb);
                out[i + 3] = src.rgba[i + 3];
            }
        }
        y = y_end;
    }

    if !blend_with_strength_mask(src, &mut out, p.strength, mask, cancel) {
        return None;
    }
    Some(LinearRgbaBuffer {
        width: w,
        height: h,
        rgba: Arc::from(out),
    })
}

pub(crate) fn apply_denoise(
    src: &LinearRgbaBuffer,
    p: &DenoiseParams,
    mask: Option<&DecodedImage>,
    buffer_scale: f32,
    cancel: &AtomicBool,
) -> Option<LinearRgbaBuffer> {
    if p.luminance <= 1e-4 && p.color <= 1e-4 {
        return Some(src.clone());
    }
    let w = src.width;
    let h = src.height;
    let wu = w as usize;
    let hu = h as usize;
    let n = wu * hu;

    let mut y_ch = vec![0.0f32; n];
    let mut cb_ch = vec![0.0f32; n];
    let mut cr_ch = vec![0.0f32; n];

    for (i, px) in src.rgba.chunks_exact(4).enumerate() {
        let r = linear_to_srgb_f32(px[0].max(0.0));
        let g = linear_to_srgb_f32(px[1].max(0.0));
        let b = linear_to_srgb_f32(px[2].max(0.0));
        y_ch[i] = 0.299 * r + 0.587 * g + 0.114 * b;
        cb_ch[i] = -0.168_736 * r - 0.331_264 * g + 0.5 * b;
        cr_ch[i] = 0.5 * r - 0.418_688 * g - 0.081_312 * b;
    }

    let lum_strength = (p.luminance / 100.0).clamp(0.0, 1.0);
    let col_strength = (p.color / 100.0).clamp(0.0, 1.0);
    let detail_keep = (p.detail / 100.0).clamp(0.0, 1.0);

    // Edge-preserving bilateral pass on Y.
    let y_out = if lum_strength > 1e-4 {
        let r_lum = (2.0 * buffer_scale).round().clamp(1.0, 4.0) as i32;
        let sigma_r = (0.04 + lum_strength * 0.18) * (1.2 - detail_keep * 0.65);
        let inv_2sr2 = 1.0 / (2.0 * sigma_r * sigma_r).max(1e-6);
        let mut dst = vec![0.0f32; n];
        for row in 0..hu {
            if row % STRIP_ROWS as usize == 0 && cancel.load(Ordering::Relaxed) {
                return None;
            }
            for col in 0..wu {
                let c_val = y_ch[row * wu + col];
                let mut sum = 0.0f32;
                let mut w_sum = 0.0f32;
                for dy in -r_lum..=r_lum {
                    let sy = (row as i32 + dy).clamp(0, hu as i32 - 1) as usize;
                    for dx in -r_lum..=r_lum {
                        let sx = (col as i32 + dx).clamp(0, wu as i32 - 1) as usize;
                        let s_val = y_ch[sy * wu + sx];
                        let d = s_val - c_val;
                        let wt = (-d * d * inv_2sr2).exp();
                        sum += s_val * wt;
                        w_sum += wt;
                    }
                }
                let smooth_y = sum / w_sum.max(1e-6);
                dst[row * wu + col] = c_val * (1.0 - lum_strength) + smooth_y * lum_strength;
            }
        }
        dst
    } else {
        y_ch
    };

    // Faster, wider smoothing on chroma channels (Cb/Cr).
    let (cb_out, cr_out) = if col_strength > 1e-4 {
        let r_col = ((2.0 + col_strength * 5.0) * buffer_scale)
            .round()
            .clamp(1.0, 14.0) as i32;
        let cb_b = box_blur_plane_f32(&cb_ch, w, h, r_col, cancel)?;
        let cr_b = box_blur_plane_f32(&cr_ch, w, h, r_col, cancel)?;
        let cb_m: Vec<f32> = cb_ch
            .iter()
            .zip(&cb_b)
            .map(|(o, b)| o * (1.0 - col_strength) + b * col_strength)
            .collect();
        let cr_m: Vec<f32> = cr_ch
            .iter()
            .zip(&cr_b)
            .map(|(o, b)| o * (1.0 - col_strength) + b * col_strength)
            .collect();
        (cb_m, cr_m)
    } else {
        (cb_ch, cr_ch)
    };

    let mut out = vec![0.0f32; src.rgba.len()];
    for i in 0..n {
        let yv = y_out[i];
        let cb = cb_out[i];
        let cr = cr_out[i];
        let r = (yv + 1.402 * cr).max(0.0);
        let g = (yv - 0.344_136 * cb - 0.714_136 * cr).max(0.0);
        let b = (yv + 1.772 * cb).max(0.0);
        let o = i * 4;
        out[o] = srgb_f32_to_linear(r);
        out[o + 1] = srgb_f32_to_linear(g);
        out[o + 2] = srgb_f32_to_linear(b);
        out[o + 3] = src.rgba[o + 3];
    }

    if !blend_with_strength_mask(src, &mut out, p.strength, mask, cancel) {
        return None;
    }
    Some(LinearRgbaBuffer {
        width: w,
        height: h,
        rgba: Arc::from(out),
    })
}

pub(crate) fn apply_vignette(
    src: &LinearRgbaBuffer,
    p: &VignetteParams,
    mask: Option<&DecodedImage>,
    cancel: &AtomicBool,
) -> Option<LinearRgbaBuffer> {
    if p.amount.abs() <= 1e-4 {
        return Some(src.clone());
    }
    let w = src.width;
    let h = src.height;
    let amt = p.amount / 100.0;
    let mid = (p.midpoint / 100.0).clamp(0.0, 1.0) * 1.15;
    let feather = (p.feather / 100.0).clamp(0.02, 1.0) * 1.1;
    let roundness = p.roundness / 100.0;
    let exponent = if roundness >= 0.0 {
        2.0 + roundness * 0.5
    } else {
        2.0 + (-roundness) * 3.0
    };
    let hi_protect = (p.highlights / 100.0).clamp(0.0, 1.0);

    let mut out = vec![0.0f32; src.rgba.len()];
    let mut y = 0u32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        for row in y..y_end {
            let v = (row as f32 + 0.5) / h.max(1) as f32;
            let dy = (v - p.center_y) * 2.0;
            let row_off = (row as usize) * (w as usize) * 4;
            for x in 0..w {
                let u = (x as f32 + 0.5) / w.max(1) as f32;
                let dx = (u - p.center_x) * 2.0;
                let dist = (dx.abs().powf(exponent) + dy.abs().powf(exponent)).powf(1.0 / exponent);
                let fall = smoothstep((mid - feather * 0.5).max(0.0), mid + feather * 0.5 + 1e-4, dist);

                let i = row_off + (x as usize) * 4;
                let r = src.rgba[i].max(0.0);
                let g = src.rgba[i + 1].max(0.0);
                let b = src.rgba[i + 2].max(0.0);
                let a = src.rgba[i + 3];

                if amt < 0.0 {
                    let sy = linear_to_srgb_f32(luma_linear(r, g, b)).clamp(0.0, 1.0);
                    let protect = 1.0 - hi_protect * sy * sy;
                    let gain = (1.0 + amt * fall * protect).max(0.0);
                    out[i] = r * gain;
                    out[i + 1] = g * gain;
                    out[i + 2] = b * gain;
                } else {
                    let boost = amt * fall * 0.65;
                    out[i] = r + boost * (1.0 - r.min(1.0));
                    out[i + 1] = g + boost * (1.0 - g.min(1.0));
                    out[i + 2] = b + boost * (1.0 - b.min(1.0));
                }
                out[i + 3] = a;
            }
        }
        y = y_end;
    }

    if !blend_with_strength_mask(src, &mut out, p.strength, mask, cancel) {
        return None;
    }
    Some(LinearRgbaBuffer {
        width: w,
        height: h,
        rgba: Arc::from(out),
    })
}

#[inline]
fn hash_u32(mut x: u32) -> f32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    (x as f32 / u32::MAX as f32) * 2.0 - 1.0
}

#[inline]
fn value_noise_2d(x: f32, y: f32, seed: u32) -> f32 {
    let xi = x.floor() as i32;
    let yi = y.floor() as i32;
    let xf = x - xi as f32;
    let yf = y - yi as f32;
    let u = xf * xf * (3.0 - 2.0 * xf);
    let v = yf * yf * (3.0 - 2.0 * yf);
    let h = |ix: i32, iy: i32| {
        hash_u32(
            (ix as u32)
                .wrapping_mul(374_761_393)
                .wrapping_add((iy as u32).wrapping_mul(668_265_263))
                .wrapping_add(seed.wrapping_mul(2_246_822_519)),
        )
    };
    let n00 = h(xi, yi);
    let n10 = h(xi + 1, yi);
    let n01 = h(xi, yi + 1);
    let n11 = h(xi + 1, yi + 1);
    let nx0 = n00 + (n10 - n00) * u;
    let nx1 = n01 + (n11 - n01) * u;
    nx0 + (nx1 - nx0) * v
}

pub(crate) fn apply_film_grain(
    src: &LinearRgbaBuffer,
    p: &FilmGrainParams,
    mask: Option<&DecodedImage>,
    buffer_scale: f32,
    cancel: &AtomicBool,
) -> Option<LinearRgbaBuffer> {
    if p.amount <= 1e-4 {
        return Some(src.clone());
    }
    let w = src.width;
    let h = src.height;
    let amt = (p.amount / 100.0) * 0.22;
    let scale = (1.0 / (0.65 + (p.size / 100.0) * 2.8 * buffer_scale.max(0.25))).max(0.1);
    let rough = (p.roughness / 100.0).clamp(0.0, 1.0);
    let sh_w = (p.shadow_weight / 100.0).clamp(0.0, 1.0);
    let seed = p.seed as u32;

    let sample_grain = |fx: f32, fy: f32, s: u32| -> f32 {
        let g1 = value_noise_2d(fx, fy, s);
        let g2 = value_noise_2d(fx * 2.13, fy * 2.13, s.wrapping_add(101));
        g1 * (1.0 - rough * 0.45) + g2 * (rough * 0.45)
    };

    let mut out = vec![0.0f32; src.rgba.len()];
    let mut y = 0u32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        for row in y..y_end {
            let fy = row as f32 * scale;
            let row_off = (row as usize) * (w as usize) * 4;
            for x in 0..w {
                let fx = x as f32 * scale;
                let i = row_off + (x as usize) * 4;
                let sy = linear_to_srgb_f32(
                    luma_linear(src.rgba[i].max(0.0), src.rgba[i + 1].max(0.0), src.rgba[i + 2].max(0.0)),
                )
                .clamp(0.0, 1.0);
                // Bell curve stronger in shadows/midtones, fading out in pure highlights.
                let tonal = (1.0 - sy * sy * 0.75) * (0.45 + 0.55 * (1.0 - (sy - (1.0 - sh_w) * 0.6).abs()).clamp(0.0, 1.0));
                let k = amt * tonal;

                if p.chromatic {
                    let nr = sample_grain(fx, fy, seed) * k;
                    let ng = sample_grain(fx, fy, seed.wrapping_add(37)) * k;
                    let nb = sample_grain(fx, fy, seed.wrapping_add(73)) * k;
                    out[i] = srgb_f32_to_linear((linear_to_srgb_f32(src.rgba[i].max(0.0)) + nr).max(0.0));
                    out[i + 1] = srgb_f32_to_linear((linear_to_srgb_f32(src.rgba[i + 1].max(0.0)) + ng).max(0.0));
                    out[i + 2] = srgb_f32_to_linear((linear_to_srgb_f32(src.rgba[i + 2].max(0.0)) + nb).max(0.0));
                } else {
                    let n = sample_grain(fx, fy, seed) * k;
                    out[i] = srgb_f32_to_linear((linear_to_srgb_f32(src.rgba[i].max(0.0)) + n).max(0.0));
                    out[i + 1] = srgb_f32_to_linear((linear_to_srgb_f32(src.rgba[i + 1].max(0.0)) + n).max(0.0));
                    out[i + 2] = srgb_f32_to_linear((linear_to_srgb_f32(src.rgba[i + 2].max(0.0)) + n).max(0.0));
                }
                out[i + 3] = src.rgba[i + 3];
            }
        }
        y = y_end;
    }

    if !blend_with_strength_mask(src, &mut out, p.strength, mask, cancel) {
        return None;
    }
    Some(LinearRgbaBuffer {
        width: w,
        height: h,
        rgba: Arc::from(out),
    })
}

pub(crate) fn apply_glow(
    src: &LinearRgbaBuffer,
    p: &GlowParams,
    mask: Option<&DecodedImage>,
    buffer_scale: f32,
    cancel: &AtomicBool,
) -> Option<LinearRgbaBuffer> {
    if p.amount <= 1e-4 {
        return Some(src.clone());
    }
    let w = src.width;
    let h = src.height;
    let thresh = (p.threshold / 100.0).clamp(0.0, 1.0);
    let knee = 0.18;
    let amt = (p.amount / 100.0) * 1.1;
    let spread = (p.spread / 100.0).clamp(0.0, 1.0);
    let halation = (p.halation / 100.0).clamp(0.0, 1.0);

    // Extract bright pixels in linear light.
    let mut bright = vec![0.0f32; src.rgba.len()];
    for (s, d) in src.rgba.chunks_exact(4).zip(bright.chunks_exact_mut(4)) {
        let r = s[0].max(0.0);
        let g = s[1].max(0.0);
        let b = s[2].max(0.0);
        let sy = linear_to_srgb_f32(luma_linear(r, g, b));
        let factor = smoothstep((thresh - knee).max(0.0), thresh + knee, sy);
        d[0] = r * factor;
        d[1] = g * factor;
        d[2] = b * factor;
        d[3] = 1.0;
    }

    let rad_tight = (p.radius * 0.65 * buffer_scale).max(1.0);
    let rad_wide = (p.radius * (1.2 + spread * 1.4) * buffer_scale).max(2.0);
    let blur1 = approx_gaussian_rgb_f32(&bright, w, h, rad_tight, cancel)?;
    let blur2 = if spread > 0.01 {
        Some(approx_gaussian_rgb_f32(&bright, w, h, rad_wide, cancel)?)
    } else {
        None
    };

    let mut out = vec![0.0f32; src.rgba.len()];
    let mut y = 0u32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        let start = (y as usize) * (w as usize) * 4;
        let end = (y_end as usize) * (w as usize) * 4;
        for idx in (start..end).step_by(4) {
            let mut br = blur1[idx];
            let mut bg = blur1[idx + 1];
            let mut bb = blur1[idx + 2];
            if let Some(ref b2) = blur2 {
                br = br * (1.0 - spread * 0.5) + b2[idx] * (spread * 0.5);
                bg = bg * (1.0 - spread * 0.5) + b2[idx + 1] * (spread * 0.5);
                bb = bb * (1.0 - spread * 0.5) + b2[idx + 2] * (spread * 0.5);
            }
            if halation > 1e-4 {
                let lum = luma_linear(br, bg, bb);
                // Warm red-orange film halation fringe.
                br = br * (1.0 - halation) + lum * 1.25 * halation;
                bg = bg * (1.0 - halation) + lum * 0.34 * halation;
                bb = bb * (1.0 - halation) + lum * 0.10 * halation;
            }
            out[idx] = (src.rgba[idx] + br * amt).max(0.0);
            out[idx + 1] = (src.rgba[idx + 1] + bg * amt).max(0.0);
            out[idx + 2] = (src.rgba[idx + 2] + bb * amt).max(0.0);
            out[idx + 3] = src.rgba[idx + 3];
        }
        y = y_end;
    }

    if !blend_with_strength_mask(src, &mut out, p.strength, mask, cancel) {
        return None;
    }
    Some(LinearRgbaBuffer {
        width: w,
        height: h,
        rgba: Arc::from(out),
    })
}
