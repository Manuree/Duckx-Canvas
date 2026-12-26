//! Real-time image scopes telemetry: Histogram, Waveform, RGB Parade, and Vectorscope.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use duckx_core::ScopeMode;

use super::{NodeScopeTelemetry, STRIP_ROWS};
use crate::decode::DecodedImage;

#[inline]
fn smooth_expose(hit: f32, ref_scale: f32, gain: f32) -> f32 {
    if hit <= 1e-4 {
        return 0.0;
    }
    let x = hit / ref_scale.max(1e-4);
    let norm = (1.0 + x * gain).ln() / (1.0 + gain).ln();
    norm.clamp(0.0, 1.0).powf(0.82)
}

#[inline]
fn hash_dither(x: u32, y: u32, salt: u32) -> f32 {
    let mut h = x
        .wrapping_mul(374_761_393)
        .wrapping_add(y.wrapping_mul(668_265_263))
        .wrapping_add(salt.wrapping_mul(2_246_822_519));
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^= h >> 16;
    ((h as f32) / (u32::MAX as f32)) - 0.5
}

/// Lightweight 3-tap separable `[0.25, 0.50, 0.25]` phosphor bloom added on top of `rgb`.
fn apply_phosphor_bloom(rgb: &mut [u8], w: usize, h: usize, strength: f32) {
    if w == 0 || h == 0 || strength <= 0.0 {
        return;
    }
    let mut tmp = vec![0.0_f32; w * h * 3];
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let xl = x.saturating_sub(1);
            let xr = (x + 1).min(w - 1);
            let ol = (row + xl) * 3;
            let oc = (row + x) * 3;
            let or = (row + xr) * 3;
            for c in 0..3 {
                tmp[oc + c] =
                    rgb[ol + c] as f32 * 0.25 + rgb[oc + c] as f32 * 0.50 + rgb[or + c] as f32 * 0.25;
            }
        }
    }
    for y in 0..h {
        let yt = y.saturating_sub(1) * w;
        let yc = y * w;
        let yb = (y + 1).min(h - 1) * w;
        for x in 0..w {
            let ot = (yt + x) * 3;
            let oc = (yc + x) * 3;
            let ob = (yb + x) * 3;
            for c in 0..3 {
                let blur = tmp[ot + c] * 0.25 + tmp[oc + c] * 0.50 + tmp[ob + c] * 0.25;
                let v = rgb[oc + c] as f32 + blur * strength;
                rgb[oc + c] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn splat_pane_sample(
    acc: &mut [f32],
    sw: usize,
    sh: usize,
    pane_x_off: usize,
    pane_w: usize,
    src_w: u32,
    ix: u32,
    val: f32,
) {
    let sh_m1 = (sh - 1) as f32;
    let fy = ((1.0 - val.clamp(0.0, 1.0)) * sh_m1).clamp(0.0, sh_m1);
    let y0 = fy.floor() as usize;
    let y1 = (y0 + 1).min(sh - 1);
    let ty = fy - y0 as f32;
    let wy0 = 1.0 - ty;
    let wy1 = ty;

    if (src_w as usize) < pane_w {
        let c0 = ((ix as usize) * pane_w) / (src_w as usize);
        let c1 = (((ix as usize + 1) * pane_w) / (src_w as usize))
            .saturating_sub(1)
            .max(c0)
            .min(pane_w - 1);
        let weight = 1.0 / (c1 - c0 + 1) as f32;
        let r0 = y0 * sw + pane_x_off;
        let r1 = y1 * sw + pane_x_off;
        for c in c0..=c1 {
            acc[r0 + c] += wy0 * weight;
            acc[r1 + c] += wy1 * weight;
        }
    } else {
        let pw_m1 = (pane_w - 1) as f32;
        let fx = ((ix as f32 / (src_w.max(1) as f32 - 1.0).max(1.0)) * pw_m1).clamp(0.0, pw_m1);
        let x0 = fx.floor() as usize;
        let x1 = (x0 + 1).min(pane_w - 1);
        let tx = fx - x0 as f32;
        let r0 = y0 * sw + pane_x_off;
        let r1 = y1 * sw + pane_x_off;
        acc[r0 + x0] += (1.0 - tx) * wy0;
        acc[r0 + x1] += tx * wy0;
        acc[r1 + x0] += (1.0 - tx) * wy1;
        acc[r1 + x1] += tx * wy1;
    }
}

pub fn compute_scope_telemetry(
    img: &DecodedImage,
    mode: ScopeMode,
    cancel: &AtomicBool,
) -> Option<NodeScopeTelemetry> {
    let w = img.width;
    let h = img.height;
    let total = (w as usize) * (h as usize);
    let mut hist_r = [0u32; 256];
    let mut hist_g = [0u32; 256];
    let mut hist_b = [0u32; 256];
    let mut hist_luma = [0u32; 256];
    let mut clip_shadow = 0u64;
    let mut clip_highlight = 0u64;

    let mut y = 0u32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        let start = (y as usize) * (w as usize) * 4;
        let end = (y_end as usize) * (w as usize) * 4;
        for px in img.rgba[start..end].chunks_exact(4) {
            let r = px[0];
            let g = px[1];
            let b = px[2];
            let l = (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32)
                .round()
                .clamp(0.0, 255.0) as u8;
            hist_r[r as usize] += 1;
            hist_g[g as usize] += 1;
            hist_b[b as usize] += 1;
            hist_luma[l as usize] += 1;
            if r == 0 && g == 0 && b == 0 {
                clip_shadow += 1;
            }
            if r == 255 && g == 255 && b == 255 {
                clip_highlight += 1;
            }
        }
        y = y_end;
    }

    let denom = total.max(1) as f32;
    let clip_shadow_pct = (clip_shadow as f32 / denom) * 100.0;
    let clip_highlight_pct = (clip_highlight as f32 / denom) * 100.0;

    let (scope_w, scope_h, scope_rgb) = match mode {
        ScopeMode::Histogram => (0, 0, None),
        ScopeMode::Waveform => {
            let (sw, sh) = (512u32, 256u32);
            let mut acc = vec![0.0_f32; (sw as usize) * (sh as usize)];
            let step_x = (w / sw).max(1);
            let sampled_cols = w.div_ceil(step_x).max(1);
            let target_rows = (262_144 / sampled_cols).max(64);
            let step_y = (h / target_rows).max(1);
            let mut total_samples = 0.0_f32;
            let mut iy = 0u32;
            while iy < h {
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
                let row_off = (iy as usize) * (w as usize);
                let mut ix = 0u32;
                while ix < w {
                    let idx = (row_off + ix as usize) * 4;
                    let l = (0.2126 * img.rgba[idx] as f32
                        + 0.7152 * img.rgba[idx + 1] as f32
                        + 0.0722 * img.rgba[idx + 2] as f32)
                        / 255.0;
                    splat_pane_sample(&mut acc, sw as usize, sh as usize, 0, sw as usize, w, ix, l);
                    total_samples += 1.0;
                    ix += step_x;
                }
                iy += step_y;
            }
            let avg_col = (total_samples / sw as f32).max(1.0);
            let ref_scale = (avg_col * 0.24).max(1.5);
            let mut rgb = vec![0u8; (sw as usize) * (sh as usize) * 3];
            for (i, &hit) in acc.iter().enumerate() {
                if hit <= 1e-4 {
                    continue;
                }
                let v = smooth_expose(hit, ref_scale, 14.0);
                let hot = v * v;
                let o = i * 3;
                rgb[o] = ((v * 206.0 + hot * 49.0).round().clamp(0.0, 255.0)) as u8;
                rgb[o + 1] = ((v * 226.0 + hot * 29.0).round().clamp(0.0, 255.0)) as u8;
                rgb[o + 2] = ((v * 244.0 + hot * 11.0).round().clamp(0.0, 255.0)) as u8;
            }
            apply_phosphor_bloom(&mut rgb, sw as usize, sh as usize, 0.24);
            (sw, sh, Some(Arc::from(rgb)))
        }
        ScopeMode::Parade => {
            let third = 172u32;
            let (sw, sh) = (third * 3, 256u32);
            let mut acc = vec![0.0_f32; (sw as usize) * (sh as usize)];
            let step_x = (w / third).max(1);
            let sampled_cols = w.div_ceil(step_x).max(1);
            let target_rows = (262_144 / sampled_cols).max(64);
            let step_y = (h / target_rows).max(1);
            let mut total_samples = 0.0_f32;
            let mut iy = 0u32;
            while iy < h {
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
                let row_off = (iy as usize) * (w as usize);
                let mut ix = 0u32;
                while ix < w {
                    let idx = (row_off + ix as usize) * 4;
                    for c in 0..3usize {
                        let val = img.rgba[idx + c] as f32 / 255.0;
                        splat_pane_sample(
                            &mut acc,
                            sw as usize,
                            sh as usize,
                            c * third as usize,
                            third as usize,
                            w,
                            ix,
                            val,
                        );
                    }
                    total_samples += 1.0;
                    ix += step_x;
                }
                iy += step_y;
            }
            let avg_col = (total_samples / third as f32).max(1.0);
            let ref_scale = (avg_col * 0.24).max(1.5);
            let mut rgb = vec![0u8; (sw as usize) * (sh as usize) * 3];
            for sy in 0..sh as usize {
                for sx in 0..sw as usize {
                    let i = sy * sw as usize + sx;
                    let hit = acc[i];
                    if hit <= 1e-4 {
                        continue;
                    }
                    let v = smooth_expose(hit, ref_scale, 14.0);
                    let vv = v * v;
                    let pane = sx / third as usize;
                    let (r, g, b) = match pane {
                        0 => (v * 255.0, vv * 90.0, vv * 70.0),
                        1 => (vv * 80.0, v * 255.0, vv * 100.0),
                        _ => (vv * 80.0, vv * 145.0, v * 255.0),
                    };
                    let o = i * 3;
                    rgb[o] = r.round().clamp(0.0, 255.0) as u8;
                    rgb[o + 1] = g.round().clamp(0.0, 255.0) as u8;
                    rgb[o + 2] = b.round().clamp(0.0, 255.0) as u8;
                }
            }
            apply_phosphor_bloom(&mut rgb, sw as usize, sh as usize, 0.24);
            (sw, sh, Some(Arc::from(rgb)))
        }
        ScopeMode::Vectorscope => {
            let (sw, sh) = (384u32, 384u32);
            let n = (sw as usize) * (sh as usize);
            let mut acc_w = vec![0.0_f32; n];
            let mut acc_r = vec![0.0_f32; n];
            let mut acc_g = vec![0.0_f32; n];
            let mut acc_b = vec![0.0_f32; n];
            let target_samples = 262_144_f32;
            let step = ((total as f32 / target_samples).max(1.0)).sqrt().floor().max(1.0) as u32;
            let sw_m1 = (sw - 1) as f32;
            let sh_m1 = (sh - 1) as f32;
            let scale = 0.88_f32;
            let dither_amp = 1.0 / 255.0;
            let mut total_samples = 0.0_f32;
            let mut iy = 0u32;
            while iy < h {
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
                let row_off = (iy as usize) * (w as usize);
                let mut ix = 0u32;
                while ix < w {
                    let idx = (row_off + ix as usize) * 4;
                    let r_raw = img.rgba[idx] as f32 / 255.0;
                    let g_raw = img.rgba[idx + 1] as f32 / 255.0;
                    let b_raw = img.rgba[idx + 2] as f32 / 255.0;
                    let r = (r_raw + hash_dither(ix, iy, 1) * dither_amp).clamp(0.0, 1.0);
                    let g = (g_raw + hash_dither(ix, iy, 2) * dither_amp).clamp(0.0, 1.0);
                    let b = (b_raw + hash_dither(ix, iy, 3) * dither_amp).clamp(0.0, 1.0);
                    let cb = -0.168_736 * r - 0.331_264 * g + 0.5 * b;
                    let cr = 0.5 * r - 0.418_688 * g - 0.081_312 * b;
                    let fx = ((0.5 + cb * scale) * sw_m1).clamp(0.0, sw_m1);
                    let fy = ((0.5 - cr * scale) * sh_m1).clamp(0.0, sh_m1);

                    // Smooth chroma-preserving color lift (no hard threshold).
                    let chroma = (cb * cb + cr * cr).sqrt();
                    let chroma_t = (chroma / 0.08).clamp(0.0, 1.0);
                    let max_c = r_raw.max(g_raw).max(b_raw).max(1e-4);
                    let br = r_raw / max_c * 0.88;
                    let bg = g_raw / max_c * 0.88;
                    let bb = b_raw / max_c * 0.88;
                    let lr = 0.76 + (br - 0.76) * chroma_t;
                    let lg = 0.78 + (bg - 0.78) * chroma_t;
                    let lb = 0.82 + (bb - 0.82) * chroma_t;

                    let x0 = fx.floor() as usize;
                    let y0 = fy.floor() as usize;
                    let x1 = (x0 + 1).min((sw - 1) as usize);
                    let y1 = (y0 + 1).min((sh - 1) as usize);
                    let tx = fx - x0 as f32;
                    let ty = fy - y0 as f32;
                    let weights = [
                        (y0 * sw as usize + x0, (1.0 - tx) * (1.0 - ty)),
                        (y0 * sw as usize + x1, tx * (1.0 - ty)),
                        (y1 * sw as usize + x0, (1.0 - tx) * ty),
                        (y1 * sw as usize + x1, tx * ty),
                    ];
                    for (cell, wt) in weights {
                        acc_w[cell] += wt;
                        acc_r[cell] += lr * wt;
                        acc_g[cell] += lg * wt;
                        acc_b[cell] += lb * wt;
                    }
                    total_samples += 1.0;
                    ix += step;
                }
                iy += step;
            }
            let max_hit = acc_w.iter().copied().fold(0.0_f32, f32::max);
            let ref_scale = (total_samples * 0.0022).max(max_hit * 0.07).max(1.5);
            let mut rgb = vec![0u8; n * 3];
            for i in 0..n {
                let wt = acc_w[i];
                if wt <= 1e-4 {
                    continue;
                }
                let v = smooth_expose(wt, ref_scale, 16.0);
                let ar = acc_r[i] / wt;
                let ag = acc_g[i] / wt;
                let ab = acc_b[i] / wt;
                let hot = v * v * v * 0.28;
                let o = i * 3;
                rgb[o] = (((ar * v + hot) * 255.0).round().clamp(0.0, 255.0)) as u8;
                rgb[o + 1] = (((ag * v + hot) * 255.0).round().clamp(0.0, 255.0)) as u8;
                rgb[o + 2] = (((ab * v + hot) * 255.0).round().clamp(0.0, 255.0)) as u8;
            }
            apply_phosphor_bloom(&mut rgb, sw as usize, sh as usize, 0.26);
            (sw, sh, Some(Arc::from(rgb)))
        }
    };

    Some(NodeScopeTelemetry {
        generation: super::next_telemetry_generation(),
        hist_r,
        hist_g,
        hist_b,
        hist_luma,
        clip_shadow_pct,
        clip_highlight_pct,
        scope_mode: mode,
        scope_w,
        scope_h,
        scope_rgb,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_gradient_image() -> DecodedImage {
        let (w, h) = (64u32, 48u32);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                rgba[i] = ((x * 255) / (w - 1)) as u8;
                rgba[i + 1] = ((y * 255) / (h - 1)) as u8;
                rgba[i + 2] = (((w - 1 - x) * 255) / (w - 1)) as u8;
                rgba[i + 3] = 255;
            }
        }
        DecodedImage {
            width: w,
            height: h,
            rgba: Arc::from(rgba),
            extra_channels: Vec::new(),
        }
    }

    #[test]
    fn smooth_expose_is_monotonic_and_continuous_at_zero() {
        assert_eq!(smooth_expose(0.0, 10.0, 14.0), 0.0);
        let tiny = smooth_expose(0.01, 10.0, 14.0);
        assert!(tiny > 0.0 && tiny < 0.05, "unexpected tiny response: {tiny}");
        let mut prev = 0.0;
        for step in 1..=20 {
            let v = smooth_expose(step as f32 * 1.5, 10.0, 14.0);
            assert!(v >= prev, "smooth_expose not monotonic at step {step}");
            prev = v;
        }
    }

    #[test]
    fn compute_scope_telemetry_produces_expected_dimensions_and_traces() {
        let img = test_gradient_image();
        let cancel = AtomicBool::new(false);

        let hist = compute_scope_telemetry(&img, ScopeMode::Histogram, &cancel).unwrap();
        assert_eq!((hist.scope_w, hist.scope_h), (0, 0));
        assert!(hist.scope_rgb.is_none());
        assert!(hist.hist_luma.iter().sum::<u32>() > 0);

        let wave = compute_scope_telemetry(&img, ScopeMode::Waveform, &cancel).unwrap();
        assert_eq!((wave.scope_w, wave.scope_h), (512, 256));
        let wave_rgb = wave.scope_rgb.as_ref().unwrap();
        assert!(wave_rgb.iter().any(|&v| v > 0));
        // Every column must contain trace energy even when src_w (64) < scope_w (512).
        for x in 0..wave.scope_w as usize {
            let col_has_energy = (0..wave.scope_h as usize).any(|y| {
                let o = (y * wave.scope_w as usize + x) * 3;
                wave_rgb[o] > 0 || wave_rgb[o + 1] > 0 || wave_rgb[o + 2] > 0
            });
            assert!(col_has_energy, "waveform column {x} is empty");
        }

        let parade = compute_scope_telemetry(&img, ScopeMode::Parade, &cancel).unwrap();
        assert_eq!((parade.scope_w, parade.scope_h), (516, 256));
        let parade_rgb = parade.scope_rgb.as_ref().unwrap();
        assert!(parade_rgb.iter().any(|&v| v > 0));
        for x in 0..parade.scope_w as usize {
            let col_has_energy = (0..parade.scope_h as usize).any(|y| {
                let o = (y * parade.scope_w as usize + x) * 3;
                parade_rgb[o] > 0 || parade_rgb[o + 1] > 0 || parade_rgb[o + 2] > 0
            });
            assert!(col_has_energy, "parade column {x} is empty");
        }

        let vec_scope = compute_scope_telemetry(&img, ScopeMode::Vectorscope, &cancel).unwrap();
        assert_eq!((vec_scope.scope_w, vec_scope.scope_h), (384, 384));
        assert!(vec_scope.scope_rgb.as_ref().unwrap().iter().any(|&v| v > 0));
    }
}
