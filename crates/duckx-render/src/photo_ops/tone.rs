//! Tonal photo-editing evaluators: Light, Tone Curve, and Black & White Mix.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use duckx_core::{
    BlackAndWhiteParams, ColorBand, LightParams, ToneCurveParams, build_curve_lut,
    is_identity_curve,
};

use super::color::{hsv_to_rgb, rgb_to_hsl};
use super::{
    LinearRgbaBuffer, STRIP_ROWS, blend_with_strength_mask, box_blur_plane_f32,
    linear_to_srgb_f32, luma_linear, srgb_f32_to_linear,
};
use crate::decode::DecodedImage;

pub(crate) fn apply_light(
    src: &LinearRgbaBuffer,
    p: &LightParams,
    mask: Option<&DecodedImage>,
    buffer_scale: f32,
    cancel: &AtomicBool,
) -> Option<LinearRgbaBuffer> {
    if p.exposure.abs() <= 1e-4
        && p.contrast.abs() <= 1e-4
        && p.highlights.abs() <= 1e-4
        && p.shadows.abs() <= 1e-4
        && p.whites.abs() <= 1e-4
        && p.blacks.abs() <= 1e-4
    {
        return Some(src.clone());
    }

    let w = src.width;
    let h = src.height;
    let exposure_gain = 2.0_f32.powf(p.exposure);
    let hi_amt = p.highlights / 100.0;
    let sh_amt = p.shadows / 100.0;
    let wh_amt = p.whites / 100.0;
    let bl_amt = p.blacks / 100.0;
    let con_amt = p.contrast / 100.0;

    let need_base = hi_amt.abs() > 1e-4 || sh_amt.abs() > 1e-4;
    let base_luma = if need_base {
        let mut luma = vec![0.0f32; (w as usize) * (h as usize)];
        for (i, px) in src.rgba.chunks_exact(4).enumerate() {
            let r = px[0] * exposure_gain;
            let g = px[1] * exposure_gain;
            let b = px[2] * exposure_gain;
            luma[i] = linear_to_srgb_f32(luma_linear(r, g, b).max(0.0)).clamp(0.0, 1.5);
        }
        let rad = ((w.min(h) as f32 * 0.015).clamp(4.0, 24.0) * buffer_scale)
            .round()
            .clamp(2.0, 48.0) as i32;
        box_blur_plane_f32(&luma, w, h, rad, cancel)
    } else {
        Some(Vec::new())
    }?;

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
                // 1. Exposure in linear light (preserves HDR headroom > 1.0!).
                let mut r = (src.rgba[i] * exposure_gain).max(0.0);
                let mut g = (src.rgba[i + 1] * exposure_gain).max(0.0);
                let mut b = (src.rgba[i + 2] * exposure_gain).max(0.0);
                let a = src.rgba[i + 3];

                // 2. Shadows / Highlights recovery using smoothed base luminance to avoid halos.
                if need_base {
                    let cur_y = luma_linear(r, g, b).max(0.0);
                    let cur_s = linear_to_srgb_f32(cur_y).clamp(0.0, 1.0);
                    let base_s = base_luma[p_idx].clamp(0.0, 1.0);
                    // Edge-aware blend keeps edges crisp.
                    let local_s = cur_s * 0.45 + base_s * 0.55;
                    let hi_w = local_s * local_s;
                    let sh_w = (1.0 - local_s) * (1.0 - local_s);
                    let delta_ev = (sh_amt * 1.15 * sh_w) + (hi_amt * 1.15 * hi_w);
                    let gain = 2.0_f32.powf(delta_ev);
                    r *= gain;
                    g *= gain;
                    b *= gain;
                }

                // 3. Whites / Blacks & Contrast in perceptual space while preserving HDR > 1.0.
                if wh_amt.abs() > 1e-4 || bl_amt.abs() > 1e-4 || con_amt.abs() > 1e-4 {
                    let cur_y = luma_linear(r, g, b).max(0.0);
                    let mut sy = linear_to_srgb_f32(cur_y);
                    let hdr_excess = (sy - 1.0).max(0.0);
                    sy = sy.min(1.0);

                    if wh_amt.abs() > 1e-4 {
                        let w_mask = sy * sy;
                        sy = (sy + wh_amt * 0.25 * w_mask).max(0.0);
                    }
                    if bl_amt.abs() > 1e-4 {
                        let b_mask = (1.0 - sy) * (1.0 - sy);
                        sy = (sy + bl_amt * 0.18 * b_mask).max(0.0);
                    }
                    if con_amt.abs() > 1e-4 {
                        // Smooth S-curve around mid-gray pivot 0.5.
                        let k = 1.0 + con_amt * 0.9;
                        let centered = sy - 0.5;
                        if k >= 0.0 {
                            sy = (0.5 + centered * k * (1.0 - 0.25 * con_amt * centered.abs() * 2.0))
                                .max(0.0);
                        }
                    }

                    let target_y = srgb_f32_to_linear((sy + hdr_excess).max(0.0));
                    let scale = if cur_y > 1e-6 {
                        (target_y / cur_y).clamp(0.0, 16.0)
                    } else {
                        0.0
                    };
                    if cur_y <= 1e-6 && target_y > 0.0 {
                        r = target_y;
                        g = target_y;
                        b = target_y;
                    } else {
                        r *= scale;
                        g *= scale;
                        b *= scale;
                    }
                }

                out[i] = r.max(0.0);
                out[i + 1] = g.max(0.0);
                out[i + 2] = b.max(0.0);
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

pub(crate) fn apply_tone_curve(
    src: &LinearRgbaBuffer,
    p: &ToneCurveParams,
    mask: Option<&DecodedImage>,
    cancel: &AtomicBool,
) -> Option<LinearRgbaBuffer> {
    if p.is_identity() {
        return Some(src.clone());
    }
    const LUT_LEN: usize = 1024;
    let master = (!is_identity_curve(&p.master)).then(|| build_curve_lut(&p.master, LUT_LEN));
    let red = (!is_identity_curve(&p.red)).then(|| build_curve_lut(&p.red, LUT_LEN));
    let green = (!is_identity_curve(&p.green)).then(|| build_curve_lut(&p.green, LUT_LEN));
    let blue = (!is_identity_curve(&p.blue)).then(|| build_curve_lut(&p.blue, LUT_LEN));
    let luma = (!is_identity_curve(&p.luma)).then(|| build_curve_lut(&p.luma, LUT_LEN));

    #[inline]
    fn sample_lut(lut: &[f32], x: f32) -> f32 {
        let excess = (x - 1.0).max(0.0);
        let t = x.clamp(0.0, 1.0) * (lut.len() - 1) as f32;
        let i0 = t.floor() as usize;
        let i1 = (i0 + 1).min(lut.len() - 1);
        let frac = t - i0 as f32;
        (lut[i0] * (1.0 - frac) + lut[i1] * frac) + excess
    }

    let w = src.width;
    let h = src.height;
    let mut out = vec![0.0f32; src.rgba.len()];
    let mut y = 0u32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        let start = (y as usize) * (w as usize) * 4;
        let end = (y_end as usize) * (w as usize) * 4;
        for (s, d) in src.rgba[start..end]
            .chunks_exact(4)
            .zip(out[start..end].chunks_exact_mut(4))
        {
            let mut r = linear_to_srgb_f32(s[0].max(0.0));
            let mut g = linear_to_srgb_f32(s[1].max(0.0));
            let mut b = linear_to_srgb_f32(s[2].max(0.0));

            if let Some(ref m) = master {
                r = sample_lut(m, r);
                g = sample_lut(m, g);
                b = sample_lut(m, b);
            }
            if let Some(ref rl) = red {
                r = sample_lut(rl, r);
            }
            if let Some(ref gl) = green {
                g = sample_lut(gl, g);
            }
            if let Some(ref bl) = blue {
                b = sample_lut(bl, b);
            }

            let mut lr = srgb_f32_to_linear(r.max(0.0));
            let mut lg = srgb_f32_to_linear(g.max(0.0));
            let mut lb = srgb_f32_to_linear(b.max(0.0));

            if let Some(ref ll) = luma {
                let old_y = luma_linear(lr, lg, lb).max(0.0);
                let sy = linear_to_srgb_f32(old_y);
                let new_sy = sample_lut(ll, sy);
                let new_y = srgb_f32_to_linear(new_sy.max(0.0));
                if old_y > 1e-6 {
                    let k = (new_y / old_y).clamp(0.0, 16.0);
                    lr *= k;
                    lg *= k;
                    lb *= k;
                } else {
                    lr = new_y;
                    lg = new_y;
                    lb = new_y;
                }
            }

            d[0] = lr.max(0.0);
            d[1] = lg.max(0.0);
            d[2] = lb.max(0.0);
            d[3] = s[3];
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

pub(crate) fn apply_black_and_white(
    src: &LinearRgbaBuffer,
    p: &BlackAndWhiteParams,
    mask: Option<&DecodedImage>,
    cancel: &AtomicBool,
) -> Option<LinearRgbaBuffer> {
    let weights = p.band_values();
    let tint_amt = (p.tint_amount / 100.0).clamp(0.0, 1.0);
    let tint_rgb = hsv_to_rgb(p.tint_hue / 360.0, 1.0, 1.0);
    let w = src.width;
    let h = src.height;
    let mut out = vec![0.0f32; src.rgba.len()];
    let mut y = 0u32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        let start = (y as usize) * (w as usize) * 4;
        let end = (y_end as usize) * (w as usize) * 4;
        for (s, d) in src.rgba[start..end]
            .chunks_exact(4)
            .zip(out[start..end].chunks_exact_mut(4))
        {
            let sr = linear_to_srgb_f32(s[0].max(0.0)).clamp(0.0, 1.0);
            let sg = linear_to_srgb_f32(s[1].max(0.0)).clamp(0.0, 1.0);
            let sb = linear_to_srgb_f32(s[2].max(0.0)).clamp(0.0, 1.0);
            let (hue01, sat, _l) = rgb_to_hsl(sr, sg, sb);
            let hue_deg = hue01 * 360.0;

            let mut delta = 0.0f32;
            let mut w_sum = 0.0f32;
            for band in ColorBand::ALL {
                let adj = weights[band.index()];
                if adj.abs() <= 1e-4 {
                    continue;
                }
                let mut dist = (hue_deg - band.center_hue_deg()).abs();
                if dist > 180.0 {
                    dist = 360.0 - dist;
                }
                if dist < 50.0 {
                    let wt = 0.5 * (1.0 + (dist / 50.0 * std::f32::consts::PI).cos());
                    delta += (adj / 200.0) * wt;
                    w_sum += wt;
                }
            }
            if w_sum > 1.0 {
                delta /= w_sum;
            }

            let base_y = luma_linear(s[0].max(0.0), s[1].max(0.0), s[2].max(0.0));
            let base_sy = linear_to_srgb_f32(base_y);
            let bw_sy = (base_sy + delta * sat * 0.65).max(0.0);
            let bw_lin = srgb_f32_to_linear(bw_sy);

            if tint_amt > 1e-4 {
                let t = tint_amt * 0.35;
                d[0] = (bw_lin * (1.0 - t) + bw_lin * tint_rgb[0] * 1.4 * t).max(0.0);
                d[1] = (bw_lin * (1.0 - t) + bw_lin * tint_rgb[1] * 1.4 * t).max(0.0);
                d[2] = (bw_lin * (1.0 - t) + bw_lin * tint_rgb[2] * 1.4 * t).max(0.0);
            } else {
                d[0] = bw_lin;
                d[1] = bw_lin;
                d[2] = bw_lin;
            }
            d[3] = s[3];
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
