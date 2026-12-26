//! Geometry, lens correction, offset wrap, and photo mask generators.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use duckx_core::{
    CropStraightenParams, LensCorrectionParams, OffsetParams, OffsetWrapMode, PhotoMaskMode,
    PhotoMaskParams,
};

use super::color::rgb_to_hsl;
use super::{LinearRgbaBuffer, STRIP_ROWS, luma_linear, smoothstep};
use crate::decode::DecodedImage;

#[inline]
fn sample_bilinear(src: &LinearRgbaBuffer, fx: f32, fy: f32) -> [f32; 4] {
    let w = src.width as i32;
    let h = src.height as i32;
    let x0 = fx.floor() as i32;
    let y0 = fy.floor() as i32;
    let tx = fx - x0 as f32;
    let ty = fy - y0 as f32;
    let get = |x: i32, y: i32| -> [f32; 4] {
        let cx = x.clamp(0, w - 1) as usize;
        let cy = y.clamp(0, h - 1) as usize;
        let i = (cy * w as usize + cx) * 4;
        [
            src.rgba[i],
            src.rgba[i + 1],
            src.rgba[i + 2],
            src.rgba[i + 3],
        ]
    };
    let p00 = get(x0, y0);
    let p10 = get(x0 + 1, y0);
    let p01 = get(x0, y0 + 1);
    let p11 = get(x0 + 1, y0 + 1);
    let mut out = [0.0f32; 4];
    for c in 0..4 {
        let top = p00[c] + (p10[c] - p00[c]) * tx;
        let bot = p01[c] + (p11[c] - p01[c]) * tx;
        out[c] = top + (bot - top) * ty;
    }
    out
}

pub(crate) fn apply_crop_straighten(
    src: &LinearRgbaBuffer,
    p: &CropStraightenParams,
    cancel: &AtomicBool,
) -> Option<LinearRgbaBuffer> {
    let (out_w, out_h) = p.output_dims(src.width, src.height);
    let cx = ((p.left + p.right) * 0.5) * src.width as f32;
    let cy = ((p.top + p.bottom) * 0.5) * src.height as f32;
    let rad = (-p.straighten).to_radians();
    let cos_r = rad.cos();
    let sin_r = rad.sin();
    let half_w = out_w as f32 * 0.5;
    let half_h = out_h as f32 * 0.5;

    let mut out = vec![0.0f32; (out_w as usize) * (out_h as usize) * 4];
    let mut y = 0u32;
    while y < out_h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(out_h);
        for row in y..y_end {
            let oy = row as f32 + 0.5 - half_h;
            let row_off = (row as usize) * (out_w as usize) * 4;
            for x in 0..out_w {
                let ox = x as f32 + 0.5 - half_w;
                let mut sx = cx + ox * cos_r - oy * sin_r;
                let mut sy = cy + ox * sin_r + oy * cos_r;
                if p.flip_h {
                    sx = src.width as f32 - sx;
                }
                if p.flip_v {
                    sy = src.height as f32 - sy;
                }
                let px = sample_bilinear(src, sx - 0.5, sy - 0.5);
                let i = row_off + (x as usize) * 4;
                out[i..i + 4].copy_from_slice(&px);
            }
        }
        y = y_end;
    }

    Some(LinearRgbaBuffer {
        width: out_w,
        height: out_h,
        rgba: Arc::from(out),
    })
}

pub(crate) fn apply_lens_correction(
    src: &LinearRgbaBuffer,
    p: &LensCorrectionParams,
    cancel: &AtomicBool,
) -> Option<LinearRgbaBuffer> {
    if p.distortion.abs() <= 1e-4
        && p.chromatic_aberration.abs() <= 1e-4
        && p.defringe_purple <= 1e-4
        && p.vertical.abs() <= 1e-4
        && p.horizontal.abs() <= 1e-4
    {
        return Some(src.clone());
    }

    let w = src.width;
    let h = src.height;
    let fw = w.max(1) as f32;
    let fh = h.max(1) as f32;
    let k1 = (p.distortion / 100.0) * 0.42;
    let ca = (p.chromatic_aberration / 100.0) * 0.015;
    let vert = (p.vertical / 100.0) * 0.28;
    let horiz = (p.horizontal / 100.0) * 0.28;
    let defringe = (p.defringe_purple / 100.0).clamp(0.0, 1.0);
    let zoom = if p.auto_crop && k1 > 0.0 {
        1.0 / (1.0 + k1 * 1.15)
    } else if p.auto_crop && k1 < 0.0 {
        1.0 / (1.0 - k1 * 0.25)
    } else {
        1.0
    };

    let map_pt = |nx: f32, ny: f32, radial_scale: f32| -> (f32, f32) {
        let mut x = nx * zoom;
        let mut y = ny * zoom;
        // Keystone perspective.
        let persp_w = (1.0 + vert * y + horiz * x).max(0.25);
        x /= persp_w;
        y /= persp_w;
        // Brown-Conrady radial distortion.
        let r2 = x * x + y * y;
        let factor = (1.0 + k1 * r2) * radial_scale;
        let sx = (x * factor * 0.5 + 0.5) * fw - 0.5;
        let sy = (y * factor * 0.5 + 0.5) * fh - 0.5;
        (sx, sy)
    };

    let mut out = vec![0.0f32; src.rgba.len()];
    let mut y = 0u32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        for row in y..y_end {
            let ny = ((row as f32 + 0.5) / fh) * 2.0 - 1.0;
            let row_off = (row as usize) * (w as usize) * 4;
            for x in 0..w {
                let nx = ((x as f32 + 0.5) / fw) * 2.0 - 1.0;
                let (gx, gy) = map_pt(nx, ny, 1.0);
                let g_px = sample_bilinear(src, gx, gy);

                let (mut r, mut g, mut b, a) = if ca.abs() > 1e-5 {
                    let (rx, ry) = map_pt(nx, ny, 1.0 + ca);
                    let (bx, by) = map_pt(nx, ny, 1.0 - ca);
                    (
                        sample_bilinear(src, rx, ry)[0],
                        g_px[1],
                        sample_bilinear(src, bx, by)[2],
                        g_px[3],
                    )
                } else {
                    (g_px[0], g_px[1], g_px[2], g_px[3])
                };

                if defringe > 1e-4 {
                    let (hue01, sat, _) = rgb_to_hsl(r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0));
                    let hue_deg = hue01 * 360.0;
                    if (255.0..=330.0).contains(&hue_deg) && sat > 0.25 {
                        let hw = 1.0 - ((hue_deg - 292.0).abs() / 38.0).clamp(0.0, 1.0);
                        let lum = luma_linear(r, g, b);
                        let t = (hw * defringe * 0.85).clamp(0.0, 1.0);
                        r = r * (1.0 - t) + lum * t;
                        g = g * (1.0 - t) + lum * t;
                        b = b * (1.0 - t) + lum * t;
                    }
                }

                let i = row_off + (x as usize) * 4;
                out[i] = r;
                out[i + 1] = g;
                out[i + 2] = b;
                out[i + 3] = a;
            }
        }
        y = y_end;
    }

    Some(LinearRgbaBuffer {
        width: w,
        height: h,
        rgba: Arc::from(out),
    })
}

pub(crate) fn apply_offset(
    src: &LinearRgbaBuffer,
    p: &OffsetParams,
    pixel_scale: f32,
    cancel: &AtomicBool,
) -> Option<LinearRgbaBuffer> {
    let ox = (p.offset_x * pixel_scale).round() as i32;
    let oy = (p.offset_y * pixel_scale).round() as i32;
    if ox == 0 && oy == 0 {
        return Some(src.clone());
    }
    let w = src.width as i32;
    let h = src.height as i32;
    let mut out = vec![0.0f32; src.rgba.len()];
    let mut y = 0i32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS as i32).min(h);
        for row in y..y_end {
            let sy_raw = row - oy;
            let row_off = (row as usize) * (w as usize) * 4;
            for x in 0..w {
                let sx_raw = x - ox;
                let dst_i = row_off + (x as usize) * 4;
                match p.wrap_mode {
                    OffsetWrapMode::WrapAround => {
                        let sx = sx_raw.rem_euclid(w) as usize;
                        let sy = sy_raw.rem_euclid(h) as usize;
                        let src_i = (sy * w as usize + sx) * 4;
                        out[dst_i..dst_i + 4].copy_from_slice(&src.rgba[src_i..src_i + 4]);
                    }
                    OffsetWrapMode::RepeatEdge => {
                        let sx = sx_raw.clamp(0, w - 1) as usize;
                        let sy = sy_raw.clamp(0, h - 1) as usize;
                        let src_i = (sy * w as usize + sx) * 4;
                        out[dst_i..dst_i + 4].copy_from_slice(&src.rgba[src_i..src_i + 4]);
                    }
                    OffsetWrapMode::Transparent => {
                        if sx_raw >= 0 && sx_raw < w && sy_raw >= 0 && sy_raw < h {
                            let src_i = (sy_raw as usize * w as usize + sx_raw as usize) * 4;
                            out[dst_i..dst_i + 4].copy_from_slice(&src.rgba[src_i..src_i + 4]);
                        }
                    }
                }
            }
        }
        y = y_end;
    }

    Some(LinearRgbaBuffer {
        width: src.width,
        height: src.height,
        rgba: Arc::from(out),
    })
}

pub(crate) fn apply_photo_mask(
    src: Option<&DecodedImage>,
    default_size: (u32, u32),
    p: &PhotoMaskParams,
    cancel: &AtomicBool,
) -> Result<Option<DecodedImage>, String> {
    let (w, h) = match src {
        Some(img) => (img.width.max(1), img.height.max(1)),
        None => {
            if matches!(p.mode, PhotoMaskMode::LuminosityRange | PhotoMaskMode::ColorRange) {
                return Err(format!("{} mask requires an image input", p.mode.label()));
            }
            (default_size.0.max(1), default_size.1.max(1))
        }
    };

    let mut out = vec![0u8; (w as usize) * (h as usize) * 4];
    let feather = (p.feather / 100.0).clamp(0.01, 1.0);
    let falloff = (p.falloff / 100.0).clamp(0.005, 1.0);
    let tol = (p.tolerance / 100.0).clamp(0.01, 1.0);
    let soft = (p.softness / 100.0).clamp(0.01, 1.0);
    let dx_lin = p.end_x - p.start_x;
    let dy_lin = p.end_y - p.start_y;
    let len_sq = (dx_lin * dx_lin + dy_lin * dy_lin).max(1e-5);

    let mut y = 0u32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let y_end = (y + STRIP_ROWS).min(h);
        for row in y..y_end {
            let v = (row as f32 + 0.5) / h as f32;
            let row_off = (row as usize) * (w as usize) * 4;
            for x in 0..w {
                let u = (x as f32 + 0.5) / w as f32;
                let idx = row_off + (x as usize) * 4;
                let mut m = match p.mode {
                    PhotoMaskMode::LinearGradient => {
                        let t = ((u - p.start_x) * dx_lin + (v - p.start_y) * dy_lin) / len_sq;
                        1.0 - smoothstep((0.5 - feather * 0.5).max(0.0), (0.5 + feather * 0.5).min(1.0), t)
                    }
                    PhotoMaskMode::RadialGradient => {
                        let rx = (u - p.center_x) / p.radius_x.max(0.01);
                        let ry = (v - p.center_y) / p.radius_y.max(0.01);
                        let d = (rx * rx + ry * ry).sqrt();
                        1.0 - smoothstep((1.0 - feather).max(0.0), 1.0 + feather * 0.25, d)
                    }
                    PhotoMaskMode::LuminosityRange => {
                        let s = src.expect("checked above");
                        let r = s.rgba[idx] as f32 / 255.0;
                        let g = s.rgba[idx + 1] as f32 / 255.0;
                        let b = s.rgba[idx + 2] as f32 / 255.0;
                        let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                        let lo = smoothstep((p.range_min - falloff).max(0.0), p.range_min + 1e-4, lum);
                        let hi = 1.0 - smoothstep(p.range_max - 1e-4, (p.range_max + falloff).min(1.0), lum);
                        (lo * hi).clamp(0.0, 1.0)
                    }
                    PhotoMaskMode::ColorRange => {
                        let s = src.expect("checked above");
                        let r = s.rgba[idx] as f32 / 255.0;
                        let g = s.rgba[idx + 1] as f32 / 255.0;
                        let b = s.rgba[idx + 2] as f32 / 255.0;
                        let dr = r - p.target_r;
                        let dg = g - p.target_g;
                        let db = b - p.target_b;
                        let dist = (dr * dr + dg * dg + db * db).sqrt() / 3.0_f32.sqrt();
                        1.0 - smoothstep(tol, (tol + soft).min(1.5), dist)
                    }
                };
                if p.invert {
                    m = 1.0 - m;
                }
                let q = (m * 255.0).round().clamp(0.0, 255.0) as u8;
                out[idx] = q;
                out[idx + 1] = q;
                out[idx + 2] = q;
                out[idx + 3] = 255;
            }
        }
        y = y_end;
    }

    Ok(Some(DecodedImage {
        width: w,
        height: h,
        rgba: Arc::from(out),
        extra_channels: Vec::new(),
    }))
}
