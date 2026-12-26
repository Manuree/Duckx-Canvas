//! Real-time image scopes telemetry: Histogram, Waveform, RGB Parade, and Vectorscope.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use duckx_core::ScopeMode;

use super::{NodeScopeTelemetry, STRIP_ROWS};
use crate::decode::DecodedImage;

#[inline]
fn log_expose(hit: f32, ref_scale: f32) -> f32 {
    if hit <= 0.001 {
        return 0.0;
    }
    let norm = (1.0 + (hit / ref_scale.max(0.001)) * 6.0).ln() / (1.0 + 6.0_f32).ln();
    let v = norm.clamp(0.0, 1.0);
    if v > 0.01 {
        (0.10 + v * 0.90).clamp(0.0, 1.0)
    } else {
        v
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
            let (sw, sh) = (256u32, 128u32);
            let mut acc = vec![0.0_f32; (sw as usize) * (sh as usize)];
            let target_samples = 65_536_f32;
            let step = ((total as f32 / target_samples).max(1.0)).sqrt().floor().max(1.0) as u32;
            let w_f = w.max(1) as f32;
            let sw_m1 = (sw - 1) as f32;
            let sh_m1 = (sh - 1) as f32;
            let mut samples_per_col = 0.0_f32;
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
                    let sx = ((ix as f32 / w_f) * sw_m1)
                        .round()
                        .clamp(0.0, sw_m1) as usize;
                    let fy = ((1.0 - l.clamp(0.0, 1.0)) * sh_m1).clamp(0.0, sh_m1);
                    let y0 = fy.floor() as usize;
                    let y1 = (y0 + 1).min((sh - 1) as usize);
                    let frac = fy - y0 as f32;
                    acc[y0 * sw as usize + sx] += 1.0 - frac;
                    acc[y1 * sw as usize + sx] += frac;
                    samples_per_col += 1.0;
                    ix += step;
                }
                iy += step;
            }
            let avg_col = (samples_per_col / sw as f32).max(1.0);
            let ref_scale = (avg_col * 0.22).max(1.5);
            let mut rgb = vec![0u8; (sw as usize) * (sh as usize) * 3];
            for (i, &hit) in acc.iter().enumerate() {
                if hit <= 0.001 {
                    continue;
                }
                let v = log_expose(hit, ref_scale);
                let hot = v * v;
                let o = i * 3;
                rgb[o] = ((v * 205.0 + hot * 50.0).round().clamp(0.0, 255.0)) as u8;
                rgb[o + 1] = ((v * 224.0 + hot * 31.0).round().clamp(0.0, 255.0)) as u8;
                rgb[o + 2] = ((v * 242.0 + hot * 13.0).round().clamp(0.0, 255.0)) as u8;
            }
            (sw, sh, Some(Arc::from(rgb)))
        }
        ScopeMode::Parade => {
            let third = 86u32;
            let (sw, sh) = (third * 3, 128u32);
            let mut acc = vec![0.0_f32; (sw as usize) * (sh as usize)];
            let target_samples = 65_536_f32;
            let step = ((total as f32 / target_samples).max(1.0)).sqrt().floor().max(1.0) as u32;
            let w_f = w.max(1) as f32;
            let t_m1 = (third - 1) as f32;
            let sh_m1 = (sh - 1) as f32;
            let mut samples_per_col = 0.0_f32;
            let mut iy = 0u32;
            while iy < h {
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
                let row_off = (iy as usize) * (w as usize);
                let mut ix = 0u32;
                while ix < w {
                    let idx = (row_off + ix as usize) * 4;
                    let lx = ((ix as f32 / w_f) * t_m1)
                        .round()
                        .clamp(0.0, t_m1) as usize;
                    for c in 0..3usize {
                        let val = img.rgba[idx + c] as f32 / 255.0;
                        let sx = c * third as usize + lx;
                        let fy = ((1.0 - val.clamp(0.0, 1.0)) * sh_m1).clamp(0.0, sh_m1);
                        let y0 = fy.floor() as usize;
                        let y1 = (y0 + 1).min((sh - 1) as usize);
                        let frac = fy - y0 as f32;
                        acc[y0 * sw as usize + sx] += 1.0 - frac;
                        acc[y1 * sw as usize + sx] += frac;
                    }
                    samples_per_col += 1.0;
                    ix += step;
                }
                iy += step;
            }
            let avg_col = (samples_per_col / third as f32).max(1.0);
            let ref_scale = (avg_col * 0.22).max(1.5);
            let mut rgb = vec![0u8; (sw as usize) * (sh as usize) * 3];
            for sy in 0..sh as usize {
                for sx in 0..sw as usize {
                    let i = sy * sw as usize + sx;
                    let hit = acc[i];
                    if hit <= 0.001 {
                        continue;
                    }
                    let v = log_expose(hit, ref_scale);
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
            (sw, sh, Some(Arc::from(rgb)))
        }
        ScopeMode::Vectorscope => {
            let (sw, sh) = (160u32, 160u32);
            let n = (sw as usize) * (sh as usize);
            let mut acc_w = vec![0.0_f32; n];
            let mut acc_r = vec![0.0_f32; n];
            let mut acc_g = vec![0.0_f32; n];
            let mut acc_b = vec![0.0_f32; n];
            let target_samples = 90_000_f32;
            let step = ((total as f32 / target_samples).max(1.0)).sqrt().floor().max(1.0) as u32;
            let sw_m1 = (sw - 1) as f32;
            let sh_m1 = (sh - 1) as f32;
            let scale = 0.88_f32;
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
                    let r = img.rgba[idx] as f32 / 255.0;
                    let g = img.rgba[idx + 1] as f32 / 255.0;
                    let b = img.rgba[idx + 2] as f32 / 255.0;
                    let cb = -0.168_736 * r - 0.331_264 * g + 0.5 * b;
                    let cr = 0.5 * r - 0.418_688 * g - 0.081_312 * b;
                    let fx = ((0.5 + cb * scale) * sw_m1).clamp(0.0, sw_m1);
                    let fy = ((0.5 - cr * scale) * sh_m1).clamp(0.0, sh_m1);

                    // Lift dark saturated hues so they remain legible on the scope screen.
                    let max_c = r.max(g).max(b);
                    let chroma = (cb * cb + cr * cr).sqrt();
                    let (lr, lg, lb) = if chroma > 0.02 && max_c > 0.001 && max_c < 0.65 {
                        let boost = 0.65 / max_c;
                        (r * boost, g * boost, b * boost)
                    } else {
                        (r.max(0.18), g.max(0.18), b.max(0.18))
                    };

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
            let ref_scale = (total_samples * 0.0045).max(max_hit * 0.08).max(1.5);
            let mut rgb = vec![0u8; n * 3];
            for i in 0..n {
                let wt = acc_w[i];
                if wt <= 0.001 {
                    continue;
                }
                let v = log_expose(wt, ref_scale);
                let ar = acc_r[i] / wt;
                let ag = acc_g[i] / wt;
                let ab = acc_b[i] / wt;
                let hot = v * v * 0.30;
                let o = i * 3;
                rgb[o] = (((ar * v + hot) * 255.0).round().clamp(0.0, 255.0)) as u8;
                rgb[o + 1] = (((ag * v + hot) * 255.0).round().clamp(0.0, 255.0)) as u8;
                rgb[o + 2] = (((ab * v + hot) * 255.0).round().clamp(0.0, 255.0)) as u8;
            }
            (sw, sh, Some(Arc::from(rgb)))
        }
    };

    Some(NodeScopeTelemetry {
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
    fn compute_scope_telemetry_produces_expected_dimensions_and_traces() {
        let img = test_gradient_image();
        let cancel = AtomicBool::new(false);

        let hist = compute_scope_telemetry(&img, ScopeMode::Histogram, &cancel).unwrap();
        assert_eq!((hist.scope_w, hist.scope_h), (0, 0));
        assert!(hist.scope_rgb.is_none());
        assert!(hist.hist_luma.iter().sum::<u32>() > 0);

        let wave = compute_scope_telemetry(&img, ScopeMode::Waveform, &cancel).unwrap();
        assert_eq!((wave.scope_w, wave.scope_h), (256, 128));
        assert!(wave.scope_rgb.as_ref().unwrap().iter().any(|&v| v > 0));

        let parade = compute_scope_telemetry(&img, ScopeMode::Parade, &cancel).unwrap();
        assert_eq!((parade.scope_w, parade.scope_h), (258, 128));
        assert!(parade.scope_rgb.as_ref().unwrap().iter().any(|&v| v > 0));

        let vec_scope = compute_scope_telemetry(&img, ScopeMode::Vectorscope, &cancel).unwrap();
        assert_eq!((vec_scope.scope_w, vec_scope.scope_h), (160, 160));
        assert!(vec_scope.scope_rgb.as_ref().unwrap().iter().any(|&v| v > 0));
    }
}
