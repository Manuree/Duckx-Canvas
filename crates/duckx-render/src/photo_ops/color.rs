//! Color photo-editing evaluators: White Balance, Color Mixer (8-band HSL),
//! Color Grading (3-way + Global wheels), and Color Calibration.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use duckx_core::{
    ColorBand, ColorCalibrationParams, ColorGradingParams, ColorMixerParams, ColorWheelAdjust,
    WhiteBalanceParams,
};

use super::{
    LinearRgbaBuffer, STRIP_ROWS, blend_with_strength_mask, linear_to_srgb_f32, luma_linear,
    smoothstep, srgb_f32_to_linear,
};
use crate::decode::DecodedImage;

#[inline]
pub(crate) fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d <= 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min).max(1e-6)
    } else {
        d / (max + min).max(1e-6)
    };
    let h = if (max - r).abs() <= 1e-6 {
        ((g - b) / d).rem_euclid(6.0)
    } else if (max - g).abs() <= 1e-6 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    } / 6.0;
    (h.rem_euclid(1.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

#[inline]
pub(crate) fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [f32; 3] {
    if s <= 1e-6 {
        return [l, l, l];
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hue_to_rgb = |t: f32| {
        let t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [
        hue_to_rgb(h + 1.0 / 3.0),
        hue_to_rgb(h),
        hue_to_rgb(h - 1.0 / 3.0),
    ]
}

#[inline]
pub(crate) fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    let h6 = h.rem_euclid(1.0) * 6.0;
    let i = h6.floor() as i32;
    let f = h6 - i as f32;
    let p = v * (1.0 - s);
    let q = v * (1.0 - f * s);
    let t = v * (1.0 - (1.0 - f) * s);
    match i.rem_euclid(6) {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}

pub(crate) fn apply_white_balance(
    src: &LinearRgbaBuffer,
    p: &WhiteBalanceParams,
    mask: Option<&DecodedImage>,
    cancel: &AtomicBool,
) -> Option<LinearRgbaBuffer> {
    if p.temperature.abs() <= 1e-4
        && p.tint.abs() <= 1e-4
        && p.vibrance.abs() <= 1e-4
        && p.saturation.abs() <= 1e-4
    {
        return Some(src.clone());
    }

    let temp = p.temperature / 100.0;
    let tint = p.tint / 100.0;
    let vib = p.vibrance / 100.0;
    let sat = p.saturation / 100.0;

    // Luminance-normalized linear RGB WB gains (warm +R/-B, magenta -G/+RB).
    let mut r_gain = (1.0 + temp * 0.35 + tint * 0.14).max(0.2);
    let mut g_gain = (1.0 - tint * 0.24).max(0.2);
    let mut b_gain = (1.0 - temp * 0.35 + tint * 0.14).max(0.2);
    let lum_norm = luma_linear(r_gain, g_gain, b_gain).max(1e-4);
    r_gain /= lum_norm;
    g_gain /= lum_norm;
    b_gain /= lum_norm;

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
            let mut r = (s[0] * r_gain).max(0.0);
            let mut g = (s[1] * g_gain).max(0.0);
            let mut b = (s[2] * b_gain).max(0.0);

            if vib.abs() > 1e-4 || sat.abs() > 1e-4 {
                let lum = luma_linear(r, g, b);
                let mut vib_mul = 1.0f32;
                if vib.abs() > 1e-4 {
                    let sr = linear_to_srgb_f32(r).clamp(0.0, 1.0);
                    let sg = linear_to_srgb_f32(g).clamp(0.0, 1.0);
                    let sb = linear_to_srgb_f32(b).clamp(0.0, 1.0);
                    let (hue01, px_sat, _) = rgb_to_hsl(sr, sg, sb);
                    let hue_deg = hue01 * 360.0;
                    // Skin-tone protection around 15..45 degrees.
                    let mut skin_dist = (hue_deg - 28.0).abs();
                    if skin_dist > 180.0 {
                        skin_dist = 360.0 - skin_dist;
                    }
                    let skin_protect = if vib > 0.0 {
                        1.0 - 0.55 * (1.0 - smoothstep(10.0, 42.0, skin_dist))
                    } else {
                        1.0
                    };
                    let low_sat_weight = (1.0 - px_sat).clamp(0.0, 1.0);
                    vib_mul = (1.0 + vib * 0.9 * low_sat_weight * skin_protect).max(0.0);
                }
                let sat_mul = (1.0 + sat).max(0.0) * vib_mul;
                r = (lum + (r - lum) * sat_mul).max(0.0);
                g = (lum + (g - lum) * sat_mul).max(0.0);
                b = (lum + (b - lum) * sat_mul).max(0.0);
            }

            d[0] = r;
            d[1] = g;
            d[2] = b;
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

pub(crate) fn apply_color_mixer(
    src: &LinearRgbaBuffer,
    p: &ColorMixerParams,
    mask: Option<&DecodedImage>,
    cancel: &AtomicBool,
) -> Option<LinearRgbaBuffer> {
    if p.is_identity() {
        return Some(src.clone());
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
            let sr = linear_to_srgb_f32(s[0].max(0.0));
            let sg = linear_to_srgb_f32(s[1].max(0.0));
            let sb = linear_to_srgb_f32(s[2].max(0.0));
            let excess = (sr.max(sg).max(sb) - 1.0).max(0.0);
            let (hue01, sat, light) = rgb_to_hsl(sr.min(1.0), sg.min(1.0), sb.min(1.0));
            if sat <= 1e-4 {
                d.copy_from_slice(s);
                continue;
            }
            let hue_deg = hue01 * 360.0;
            let mut dh = 0.0f32;
            let mut ds = 0.0f32;
            let mut dl = 0.0f32;
            for band in ColorBand::ALL {
                let adj = p.bands[band.index()];
                if adj.is_zero() {
                    continue;
                }
                let mut dist = (hue_deg - band.center_hue_deg()).abs();
                if dist > 180.0 {
                    dist = 360.0 - dist;
                }
                if dist < 48.0 {
                    let wt = 0.5 * (1.0 + (dist / 48.0 * std::f32::consts::PI).cos());
                    dh += (adj.hue / 100.0) * (32.0 / 360.0) * wt;
                    ds += (adj.saturation / 100.0) * wt;
                    dl += (adj.luminance / 100.0) * 0.45 * wt;
                }
            }
            let new_h = (hue01 + dh).rem_euclid(1.0);
            let new_s = (sat * (1.0 + ds)).clamp(0.0, 1.0);
            let new_l = (light + dl * sat * (1.0 - (2.0 * light - 1.0).abs() * 0.5)).clamp(0.0, 1.0);
            let rgb = hsl_to_rgb(new_h, new_s, new_l);
            d[0] = srgb_f32_to_linear(rgb[0] + excess);
            d[1] = srgb_f32_to_linear(rgb[1] + excess);
            d[2] = srgb_f32_to_linear(rgb[2] + excess);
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

pub(crate) fn apply_color_grading(
    src: &LinearRgbaBuffer,
    p: &ColorGradingParams,
    mask: Option<&DecodedImage>,
    cancel: &AtomicBool,
) -> Option<LinearRgbaBuffer> {
    if p.is_identity() {
        return Some(src.clone());
    }

    let tint_vec = |w: ColorWheelAdjust| -> [f32; 3] {
        if !w.enabled || w.saturation <= 1e-4 {
            return [0.0, 0.0, 0.0];
        }
        let rgb = hsv_to_rgb(w.hue / 360.0, 1.0, 1.0);
        let avg = luma_linear(rgb[0], rgb[1], rgb[2]);
        let strength = (w.saturation / 100.0) * 0.28;
        [
            (rgb[0] - avg) * strength,
            (rgb[1] - avg) * strength,
            (rgb[2] - avg) * strength,
        ]
    };

    let sh_t = tint_vec(p.shadows);
    let md_t = tint_vec(p.midtones);
    let hi_t = tint_vec(p.highlights);
    let gl_t = tint_vec(p.global);
    let sh_l = if p.shadows.enabled { p.shadows.luminance / 100.0 * 0.18 } else { 0.0 };
    let md_l = if p.midtones.enabled { p.midtones.luminance / 100.0 * 0.18 } else { 0.0 };
    let hi_l = if p.highlights.enabled { p.highlights.luminance / 100.0 * 0.18 } else { 0.0 };
    let gl_l = if p.global.enabled { p.global.luminance / 100.0 * 0.18 } else { 0.0 };

    let blend_w = (p.blending / 100.0).clamp(0.05, 1.0);
    let pivot = (0.5 - (p.balance / 100.0) * 0.28).clamp(0.15, 0.85);
    let soft = 0.18 + blend_w * 0.38;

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
            let y_lin = luma_linear(s[0].max(0.0), s[1].max(0.0), s[2].max(0.0));
            let sy = linear_to_srgb_f32(y_lin).clamp(0.0, 1.0);
            let w_sh = 1.0 - smoothstep((pivot - soft).max(0.0), pivot, sy);
            let w_hi = smoothstep(pivot, (pivot + soft).min(1.0), sy);
            let w_md = (1.0 - w_sh - w_hi).max(0.0);

            let lum_shift = w_sh * sh_l + w_md * md_l + w_hi * hi_l + gl_l;
            let dr = w_sh * sh_t[0] + w_md * md_t[0] + w_hi * hi_t[0] + gl_t[0];
            let dg = w_sh * sh_t[1] + w_md * md_t[1] + w_hi * hi_t[1] + gl_t[1];
            let db = w_sh * sh_t[2] + w_md * md_t[2] + w_hi * hi_t[2] + gl_t[2];

            // Apply in perceptual space so shadow tints don't clip hard in linear.
            let sr = linear_to_srgb_f32(s[0].max(0.0)) + lum_shift + dr;
            let sg = linear_to_srgb_f32(s[1].max(0.0)) + lum_shift + dg;
            let sb = linear_to_srgb_f32(s[2].max(0.0)) + lum_shift + db;

            d[0] = srgb_f32_to_linear(sr.max(0.0));
            d[1] = srgb_f32_to_linear(sg.max(0.0));
            d[2] = srgb_f32_to_linear(sb.max(0.0));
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

pub(crate) fn apply_color_calibration(
    src: &LinearRgbaBuffer,
    p: &ColorCalibrationParams,
    mask: Option<&DecodedImage>,
    cancel: &AtomicBool,
) -> Option<LinearRgbaBuffer> {
    if p.shadow_tint.abs() <= 1e-4
        && p.red_hue.abs() <= 1e-4
        && p.red_sat.abs() <= 1e-4
        && p.green_hue.abs() <= 1e-4
        && p.green_sat.abs() <= 1e-4
        && p.blue_hue.abs() <= 1e-4
        && p.blue_sat.abs() <= 1e-4
    {
        return Some(src.clone());
    }

    // Build 3x3 primary calibration matrix normalized so neutral gray remains neutral.
    let make_col = |base_hue_deg: f32, hue_adj: f32, sat_adj: f32, base_vec: [f32; 3]| -> [f32; 3] {
        let shift = (hue_adj / 100.0) * 30.0;
        let sat = (1.0 + sat_adj / 100.0 * 0.85).clamp(0.0, 2.0);
        let shifted = hsv_to_rgb((base_hue_deg + shift) / 360.0, 1.0, 1.0);
        let base_s = hsv_to_rgb(base_hue_deg / 360.0, 1.0, 1.0);
        let mut c = [
            base_vec[0] + (shifted[0] - base_s[0]) * 0.42,
            base_vec[1] + (shifted[1] - base_s[1]) * 0.42,
            base_vec[2] + (shifted[2] - base_s[2]) * 0.42,
        ];
        let avg = (c[0] + c[1] + c[2]) / 3.0;
        c[0] = avg + (c[0] - avg) * sat;
        c[1] = avg + (c[1] - avg) * sat;
        c[2] = avg + (c[2] - avg) * sat;
        c
    };

    let cr = make_col(0.0, p.red_hue, p.red_sat, [1.0, 0.0, 0.0]);
    let cg = make_col(120.0, p.green_hue, p.green_sat, [0.0, 1.0, 0.0]);
    let cb = make_col(240.0, p.blue_hue, p.blue_sat, [0.0, 0.0, 1.0]);

    let mut m = [
        [cr[0], cg[0], cb[0]],
        [cr[1], cg[1], cb[1]],
        [cr[2], cg[2], cb[2]],
    ];
    for row in &mut m {
        let sum = (row[0] + row[1] + row[2]).max(1e-4);
        row[0] /= sum;
        row[1] /= sum;
        row[2] /= sum;
    }

    let sh_tint = p.shadow_tint / 100.0 * 0.14;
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
            let r = s[0].max(0.0);
            let g = s[1].max(0.0);
            let b = s[2].max(0.0);
            let mut nr = (m[0][0] * r + m[0][1] * g + m[0][2] * b).max(0.0);
            let mut ng = (m[1][0] * r + m[1][1] * g + m[1][2] * b).max(0.0);
            let mut nb = (m[2][0] * r + m[2][1] * g + m[2][2] * b).max(0.0);
            if sh_tint.abs() > 1e-5 {
                let sy = linear_to_srgb_f32(luma_linear(nr, ng, nb)).clamp(0.0, 1.0);
                let sh_w = (1.0 - sy) * (1.0 - sy);
                // Negative = green tint, positive = magenta tint.
                nr = (nr + sh_tint * 0.5 * sh_w).max(0.0);
                ng = (ng - sh_tint * sh_w).max(0.0);
                nb = (nb + sh_tint * 0.5 * sh_w).max(0.0);
            }
            d[0] = nr;
            d[1] = ng;
            d[2] = nb;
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
