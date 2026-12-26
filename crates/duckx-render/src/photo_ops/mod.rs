//! Photo-editing pixel evaluators and internal `f32` linear-light buffer sidecar.
//!
//! Chained photo nodes pass [`LinearRgbaBuffer`] directly between stages so
//! highlights above `1.0` and subtle shadow gradients never suffer repeated
//! 8-bit quantization. Non-photo nodes continue reading [`DecodedImage`].

pub(crate) mod color;
pub(crate) mod detail_effects;
pub(crate) mod geometry_lens;
pub(crate) mod lut;
pub mod scopes;
pub(crate) mod tone;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use duckx_core::{NodeParams, ScopeMode, SocketKey};

use crate::decode::{DecodedImage, ExtraChannel};

pub(crate) const STRIP_ROWS: u32 = 64;

/// Linear-light `f32` RGBA buffer (`R, G, B` linear with HDR headroom `>= 0.0`, straight alpha `0..=1`).
#[derive(Clone, Debug)]
pub struct LinearRgbaBuffer {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[f32]>,
}

/// Live telemetry captured for [`NodeKind::Scopes`] and [`NodeKind::ToneCurve`] nodes.
#[derive(Clone, Debug)]
pub struct NodeScopeTelemetry {
    /// Monotonic generation ID assigned when this telemetry snapshot is computed.
    pub generation: u64,
    pub hist_r: [u32; 256],
    pub hist_g: [u32; 256],
    pub hist_b: [u32; 256],
    pub hist_luma: [u32; 256],
    pub clip_shadow_pct: f32,
    pub clip_highlight_pct: f32,
    pub scope_mode: ScopeMode,
    pub scope_w: u32,
    pub scope_h: u32,
    /// Compact RGB raster (`scope_w * scope_h * 3`) for Waveform, Parade, or Vectorscope.
    pub scope_rgb: Option<Arc<[u8]>>,
}

pub(crate) fn next_telemetry_generation() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub(crate) struct PhotoEvalOutput {
    pub decoded: DecodedImage,
    pub linear: Option<Arc<LinearRgbaBuffer>>,
    pub telemetry: Option<Arc<NodeScopeTelemetry>>,
}

fn srgb_to_linear_lut() -> &'static [f32; 256] {
    static LUT: OnceLock<[f32; 256]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut t = [0.0f32; 256];
        for (i, slot) in t.iter_mut().enumerate() {
            let s = i as f32 / 255.0;
            *slot = if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            };
        }
        t
    })
}

#[inline]
pub fn srgb_u8_to_linear(v: u8) -> f32 {
    srgb_to_linear_lut()[v as usize]
}

#[inline]
pub fn srgb_f32_to_linear(s: f32) -> f32 {
    if s <= 0.0 {
        0.0
    } else if s <= 0.04045 {
        s / 12.92
    } else if s <= 1.0 {
        ((s + 0.055) / 1.055).powf(2.4)
    } else {
        s.powf(2.2)
    }
}

#[inline]
pub fn linear_to_srgb_f32(l: f32) -> f32 {
    if l <= 0.0 {
        0.0
    } else if l <= 0.003_130_8 {
        l * 12.92
    } else if l <= 1.0 {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    } else {
        l.powf(1.0 / 2.2)
    }
}

#[inline]
pub fn linear_to_srgb_u8(l: f32) -> u8 {
    let s = if l <= 0.0 {
        0.0
    } else if l >= 1.0 {
        1.0
    } else if l <= 0.003_130_8 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

#[inline]
pub(crate) fn luma_linear(r: f32, g: f32, b: f32) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

#[inline]
pub(crate) fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let denom = edge1 - edge0;
    if denom.abs() < 1e-6 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / denom).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl LinearRgbaBuffer {
    pub fn from_decoded(img: &DecodedImage) -> Self {
        let mut out = vec![0.0f32; img.rgba.len()];
        let lut = srgb_to_linear_lut();
        for (s, d) in img.rgba.chunks_exact(4).zip(out.chunks_exact_mut(4)) {
            d[0] = lut[s[0] as usize];
            d[1] = lut[s[1] as usize];
            d[2] = lut[s[2] as usize];
            d[3] = s[3] as f32 / 255.0;
        }
        Self {
            width: img.width,
            height: img.height,
            rgba: Arc::from(out),
        }
    }

    pub fn to_decoded(&self, extra_channels: Vec<ExtraChannel>) -> DecodedImage {
        let mut out = vec![0u8; self.rgba.len()];
        for (s, d) in self.rgba.chunks_exact(4).zip(out.chunks_exact_mut(4)) {
            d[0] = linear_to_srgb_u8(s[0]);
            d[1] = linear_to_srgb_u8(s[1]);
            d[2] = linear_to_srgb_u8(s[2]);
            d[3] = (s[3] * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        DecodedImage {
            width: self.width,
            height: self.height,
            rgba: Arc::from(out),
            extra_channels,
        }
    }
}

/// Returns the linear sidecar buffer for `key`, or converts `img` from sRGB u8.
pub(crate) fn source_linear(
    images: &HashMap<SocketKey, Arc<DecodedImage>>,
    linear_images: &HashMap<SocketKey, Arc<LinearRgbaBuffer>>,
    key: SocketKey,
) -> Result<Arc<LinearRgbaBuffer>, String> {
    if let Some(lin) = linear_images.get(&key) {
        return Ok(Arc::clone(lin));
    }
    let Some(img) = images.get(&key) else {
        return Err("No image connected".to_string());
    };
    Ok(Arc::new(LinearRgbaBuffer::from_decoded(img)))
}

/// Samples a grayscale mask value (`0..=1`) from `mask` at normalized `(u, v)`.
#[inline]
pub(crate) fn sample_mask_value(mask: &DecodedImage, x: u32, y: u32, w: u32, h: u32) -> f32 {
    if mask.width == 0 || mask.height == 0 {
        return 1.0;
    }
    let mx = if mask.width == w {
        x.min(mask.width - 1)
    } else {
        (((x as f32 + 0.5) / w.max(1) as f32) * mask.width as f32)
            .floor()
            .clamp(0.0, (mask.width - 1) as f32) as u32
    };
    let my = if mask.height == h {
        y.min(mask.height - 1)
    } else {
        (((y as f32 + 0.5) / h.max(1) as f32) * mask.height as f32)
            .floor()
            .clamp(0.0, (mask.height - 1) as f32) as u32
    };
    let idx = ((my as usize) * (mask.width as usize) + (mx as usize)) * 4;
    let r = mask.rgba[idx] as f32 / 255.0;
    let g = mask.rgba[idx + 1] as f32 / 255.0;
    let b = mask.rgba[idx + 2] as f32 / 255.0;
    let a = mask.rgba[idx + 3] as f32 / 255.0;
    (0.2126 * r + 0.7152 * g + 0.0722 * b) * a
}

/// Blends `edited` back over `orig` using `strength_pct` (`0..=100`) or an optional mask image.
pub(crate) fn blend_with_strength_mask(
    orig: &LinearRgbaBuffer,
    edited: &mut [f32],
    strength_pct: f32,
    mask_img: Option<&DecodedImage>,
    cancel: &AtomicBool,
) -> bool {
    let w = orig.width;
    let h = orig.height;
    let s_scalar = (strength_pct / 100.0).clamp(0.0, 1.0);
    if mask_img.is_none() && (s_scalar - 1.0).abs() <= 1e-5 {
        return true;
    }
    if mask_img.is_none() && s_scalar <= 1e-5 {
        edited.copy_from_slice(&orig.rgba);
        return true;
    }
    let mut y = 0u32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        for row in y..y_end {
            let row_off = (row as usize) * (w as usize) * 4;
            for x in 0..w {
                let i = row_off + (x as usize) * 4;
                let t = match mask_img {
                    Some(mask) => sample_mask_value(mask, x, row, w, h),
                    None => s_scalar,
                };
                let inv = 1.0 - t;
                edited[i] = orig.rgba[i] * inv + edited[i] * t;
                edited[i + 1] = orig.rgba[i + 1] * inv + edited[i + 1] * t;
                edited[i + 2] = orig.rgba[i + 2] * inv + edited[i + 2] * t;
                edited[i + 3] = orig.rgba[i + 3] * inv + edited[i + 3] * t;
            }
        }
        y = y_end;
    }
    true
}

/// Fast separable box blur over a single-channel `f32` plane of size `w * h`.
pub(crate) fn box_blur_plane_f32(
    src: &[f32],
    w: u32,
    h: u32,
    radius: i32,
    cancel: &AtomicBool,
) -> Option<Vec<f32>> {
    let r = radius.max(0);
    if r == 0 || w == 0 || h == 0 {
        return Some(src.to_vec());
    }
    let wu = w as usize;
    let hu = h as usize;
    let ru = r as usize;
    let mut tmp = vec![0.0f32; wu * hu];
    let mut dst = vec![0.0f32; wu * hu];
    let denom = (2 * r + 1) as f32;

    // Horizontal pass.
    let mut y = 0usize;
    while y < hu {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS as usize).min(hu);
        for row in y..y_end {
            let off = row * wu;
            let mut sum = src[off] * (ru + 1) as f32;
            for dx in 1..=ru {
                sum += src[off + dx.min(wu - 1)];
            }
            for x in 0..wu {
                tmp[off + x] = sum / denom;
                let rem = x.saturating_sub(ru);
                let add = (x + ru + 1).min(wu - 1);
                sum += src[off + add] - src[off + rem];
            }
        }
        y = y_end;
    }

    // Vertical pass.
    let mut x = 0usize;
    while x < wu {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let x_end = (x + STRIP_ROWS as usize).min(wu);
        for col in x..x_end {
            let mut sum = tmp[col] * (ru + 1) as f32;
            for dy in 1..=ru {
                sum += tmp[dy.min(hu - 1) * wu + col];
            }
            for row in 0..hu {
                dst[row * wu + col] = sum / denom;
                let rem = row.saturating_sub(ru);
                let add = (row + ru + 1).min(hu - 1);
                sum += tmp[add * wu + col] - tmp[rem * wu + col];
            }
        }
        x = x_end;
    }

    Some(dst)
}

/// Fast separable box blur over RGB channels of an interleaved RGBA `f32` buffer.
pub(crate) fn box_blur_rgb_f32(
    src: &[f32],
    w: u32,
    h: u32,
    radius: i32,
    cancel: &AtomicBool,
) -> Option<Vec<f32>> {
    let r = radius.max(0);
    if r == 0 || w == 0 || h == 0 {
        return Some(src.to_vec());
    }
    let wu = w as usize;
    let hu = h as usize;
    let ru = r as usize;
    let mut tmp = vec![0.0f32; wu * hu * 4];
    let mut dst = vec![0.0f32; wu * hu * 4];
    let denom = (2 * r + 1) as f32;

    let mut y = 0usize;
    while y < hu {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS as usize).min(hu);
        for row in y..y_end {
            let row_off = row * wu * 4;
            let mut sum = [0.0f32; 3];
            for c in 0..3 {
                sum[c] = src[row_off + c] * (ru + 1) as f32;
            }
            for dx in 1..=ru {
                let idx = row_off + dx.min(wu - 1) * 4;
                for c in 0..3 {
                    sum[c] += src[idx + c];
                }
            }
            for x in 0..wu {
                let out_i = row_off + x * 4;
                for c in 0..3 {
                    tmp[out_i + c] = sum[c] / denom;
                }
                tmp[out_i + 3] = src[out_i + 3];
                let rem_i = row_off + x.saturating_sub(ru) * 4;
                let add_i = row_off + (x + ru + 1).min(wu - 1) * 4;
                for c in 0..3 {
                    sum[c] += src[add_i + c] - src[rem_i + c];
                }
            }
        }
        y = y_end;
    }

    let mut x = 0usize;
    while x < wu {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let x_end = (x + STRIP_ROWS as usize).min(wu);
        for col in x..x_end {
            let mut sum = [0.0f32; 3];
            for c in 0..3 {
                sum[c] = tmp[col * 4 + c] * (ru + 1) as f32;
            }
            for dy in 1..=ru {
                let idx = (dy.min(hu - 1) * wu + col) * 4;
                for c in 0..3 {
                    sum[c] += tmp[idx + c];
                }
            }
            for row in 0..hu {
                let out_i = (row * wu + col) * 4;
                for c in 0..3 {
                    dst[out_i + c] = sum[c] / denom;
                }
                dst[out_i + 3] = tmp[out_i + 3];
                let rem_i = (row.saturating_sub(ru) * wu + col) * 4;
                let add_i = ((row + ru + 1).min(hu - 1) * wu + col) * 4;
                for c in 0..3 {
                    sum[c] += tmp[add_i + c] - tmp[rem_i + c];
                }
            }
        }
        x = x_end;
    }

    Some(dst)
}

/// 2-pass box blur approximating Gaussian blur in O(w*h) independent of radius.
pub(crate) fn approx_gaussian_rgb_f32(
    src: &[f32],
    w: u32,
    h: u32,
    radius: f32,
    cancel: &AtomicBool,
) -> Option<Vec<f32>> {
    let r = (radius * 0.7).round().clamp(0.0, 128.0) as i32;
    if r == 0 {
        return Some(src.to_vec());
    }
    let pass1 = box_blur_rgb_f32(src, w, h, r, cancel)?;
    box_blur_rgb_f32(&pass1, w, h, r, cancel)
}

pub(crate) fn is_photo_node(params: &NodeParams) -> bool {
    matches!(
        params,
        NodeParams::Light(_)
            | NodeParams::WhiteBalance(_)
            | NodeParams::Presence(_)
            | NodeParams::Vignette(_)
            | NodeParams::FilmGrain(_)
            | NodeParams::Glow(_)
            | NodeParams::ToneCurve(_)
            | NodeParams::ColorMixer(_)
            | NodeParams::ColorGrading(_)
            | NodeParams::Sharpen(_)
            | NodeParams::Denoise(_)
            | NodeParams::Lut3d(_)
            | NodeParams::CropStraighten(_)
            | NodeParams::LensCorrection(_)
            | NodeParams::Offset(_)
            | NodeParams::PhotoMask(_)
            | NodeParams::BlackAndWhite(_)
            | NodeParams::ColorCalibration(_)
            | NodeParams::Scopes(_)
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_photo_node(
    params: &NodeParams,
    images: &HashMap<SocketKey, Arc<DecodedImage>>,
    linear_images: &HashMap<SocketKey, Arc<LinearRgbaBuffer>>,
    default_size: (u32, u32),
    pixel_scale: f32,
    buffer_scale: f32,
    cancel: &AtomicBool,
) -> Result<Option<PhotoEvalOutput>, String> {
    let mask_img = images.get(&SocketKey::STRENGTH).map(|a| a.as_ref());
    let extra = images
        .get(&SocketKey::IMAGE)
        .map(|i| i.extra_channels.clone())
        .unwrap_or_default();
    let px_scale = if pixel_scale.is_finite() && pixel_scale > 0.0 {
        pixel_scale
    } else {
        1.0
    };
    let buf_scale = if buffer_scale.is_finite() && buffer_scale > 0.0 {
        buffer_scale
    } else {
        1.0
    };

    let finish_linear = |lin: LinearRgbaBuffer,
                         extra: Vec<ExtraChannel>,
                         telemetry: Option<Arc<NodeScopeTelemetry>>|
     -> PhotoEvalOutput {
        let decoded = lin.to_decoded(extra);
        PhotoEvalOutput {
            decoded,
            linear: Some(Arc::new(lin)),
            telemetry,
        }
    };

    match params {
        NodeParams::Light(p) => {
            let src = source_linear(images, linear_images, SocketKey::IMAGE)?;
            let Some(out) = tone::apply_light(&src, p, mask_img, buf_scale, cancel) else {
                return Ok(None);
            };
            Ok(Some(finish_linear(out, extra, None)))
        }
        NodeParams::WhiteBalance(p) => {
            let src = source_linear(images, linear_images, SocketKey::IMAGE)?;
            let Some(out) = color::apply_white_balance(&src, p, mask_img, cancel) else {
                return Ok(None);
            };
            Ok(Some(finish_linear(out, extra, None)))
        }
        NodeParams::Presence(p) => {
            let src = source_linear(images, linear_images, SocketKey::IMAGE)?;
            let Some(out) =
                detail_effects::apply_presence(&src, p, mask_img, buf_scale, cancel)
            else {
                return Ok(None);
            };
            Ok(Some(finish_linear(out, extra, None)))
        }
        NodeParams::Vignette(p) => {
            let src = source_linear(images, linear_images, SocketKey::IMAGE)?;
            let Some(out) = detail_effects::apply_vignette(&src, p, mask_img, cancel) else {
                return Ok(None);
            };
            Ok(Some(finish_linear(out, extra, None)))
        }
        NodeParams::FilmGrain(p) => {
            let src = source_linear(images, linear_images, SocketKey::IMAGE)?;
            let Some(out) =
                detail_effects::apply_film_grain(&src, p, mask_img, buf_scale, cancel)
            else {
                return Ok(None);
            };
            Ok(Some(finish_linear(out, extra, None)))
        }
        NodeParams::Glow(p) => {
            let src = source_linear(images, linear_images, SocketKey::IMAGE)?;
            let Some(out) = detail_effects::apply_glow(&src, p, mask_img, buf_scale, cancel)
            else {
                return Ok(None);
            };
            Ok(Some(finish_linear(out, extra, None)))
        }
        NodeParams::ToneCurve(p) => {
            let src = source_linear(images, linear_images, SocketKey::IMAGE)?;
            let src_dec = images
                .get(&SocketKey::IMAGE)
                .ok_or_else(|| "No image connected".to_string())?;
            let tel = scopes::compute_scope_telemetry(src_dec, ScopeMode::Histogram, cancel)
                .map(Arc::new);
            let Some(out) = tone::apply_tone_curve(&src, p, mask_img, cancel) else {
                return Ok(None);
            };
            Ok(Some(finish_linear(out, extra, tel)))
        }
        NodeParams::ColorMixer(p) => {
            let src = source_linear(images, linear_images, SocketKey::IMAGE)?;
            let Some(out) = color::apply_color_mixer(&src, p, mask_img, cancel) else {
                return Ok(None);
            };
            Ok(Some(finish_linear(out, extra, None)))
        }
        NodeParams::ColorGrading(p) => {
            let src = source_linear(images, linear_images, SocketKey::IMAGE)?;
            let Some(out) = color::apply_color_grading(&src, p, mask_img, cancel) else {
                return Ok(None);
            };
            Ok(Some(finish_linear(out, extra, None)))
        }
        NodeParams::Sharpen(p) => {
            let src = source_linear(images, linear_images, SocketKey::IMAGE)?;
            let Some(out) = detail_effects::apply_sharpen(&src, p, mask_img, buf_scale, cancel)
            else {
                return Ok(None);
            };
            Ok(Some(finish_linear(out, extra, None)))
        }
        NodeParams::Denoise(p) => {
            let src = source_linear(images, linear_images, SocketKey::IMAGE)?;
            let Some(out) = detail_effects::apply_denoise(&src, p, mask_img, buf_scale, cancel)
            else {
                return Ok(None);
            };
            Ok(Some(finish_linear(out, extra, None)))
        }
        NodeParams::Lut3d(p) => {
            let src = source_linear(images, linear_images, SocketKey::IMAGE)?;
            let Some(out) = lut::apply_lut_3d(&src, p, mask_img, cancel)? else {
                return Ok(None);
            };
            Ok(Some(finish_linear(out, extra, None)))
        }
        NodeParams::CropStraighten(p) => {
            let src = source_linear(images, linear_images, SocketKey::IMAGE)?;
            let Some(out) = geometry_lens::apply_crop_straighten(&src, p, cancel) else {
                return Ok(None);
            };
            Ok(Some(finish_linear(out, Vec::new(), None)))
        }
        NodeParams::LensCorrection(p) => {
            let src = source_linear(images, linear_images, SocketKey::IMAGE)?;
            let Some(out) = geometry_lens::apply_lens_correction(&src, p, cancel) else {
                return Ok(None);
            };
            Ok(Some(finish_linear(out, Vec::new(), None)))
        }
        NodeParams::Offset(p) => {
            let src = source_linear(images, linear_images, SocketKey::IMAGE)?;
            let Some(out) = geometry_lens::apply_offset(&src, p, px_scale, cancel) else {
                return Ok(None);
            };
            Ok(Some(finish_linear(out, Vec::new(), None)))
        }
        NodeParams::PhotoMask(p) => {
            let src = images.get(&SocketKey::IMAGE).map(|a| a.as_ref());
            let Some(decoded) = geometry_lens::apply_photo_mask(src, default_size, p, cancel)?
            else {
                return Ok(None);
            };
            Ok(Some(PhotoEvalOutput {
                decoded,
                linear: None,
                telemetry: None,
            }))
        }
        NodeParams::BlackAndWhite(p) => {
            let src = source_linear(images, linear_images, SocketKey::IMAGE)?;
            let Some(out) = tone::apply_black_and_white(&src, p, mask_img, cancel) else {
                return Ok(None);
            };
            Ok(Some(finish_linear(out, extra, None)))
        }
        NodeParams::ColorCalibration(p) => {
            let src = source_linear(images, linear_images, SocketKey::IMAGE)?;
            let Some(out) = color::apply_color_calibration(&src, p, mask_img, cancel) else {
                return Ok(None);
            };
            Ok(Some(finish_linear(out, extra, None)))
        }
        NodeParams::Scopes(p) => {
            let src_dec = images
                .get(&SocketKey::IMAGE)
                .ok_or_else(|| "No image connected".to_string())?;
            let lin = linear_images.get(&SocketKey::IMAGE).cloned();
            let tel = scopes::compute_scope_telemetry(src_dec, p.mode, cancel).map(Arc::new);
            Ok(Some(PhotoEvalOutput {
                decoded: (**src_dec).clone(),
                linear: lin,
                telemetry: tel,
            }))
        }
        _ => Err(format!(
            "{} is not a photo node",
            params.kind().default_title()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::{
        BlackAndWhiteParams, ColorCalibrationParams, ColorGradingParams, ColorMixerParams,
        CropAspect, CropStraightenParams, DenoiseParams, FilmGrainParams, GlowParams,
        LensCorrectionParams, LightParams, Lut3dParams, LutInterpolation, OffsetParams,
        OffsetWrapMode, PhotoMaskMode, PhotoMaskParams, PresenceParams, SharpenParams,
        ToneCurveParams, VignetteParams, WhiteBalanceParams,
    };

    fn test_image(w: u32, h: u32) -> Arc<DecodedImage> {
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                rgba[i] = ((x * 255) / w.max(1)) as u8;
                rgba[i + 1] = ((y * 255) / h.max(1)) as u8;
                rgba[i + 2] = 128;
                rgba[i + 3] = 255;
            }
        }
        Arc::new(DecodedImage::new_rgba(w, h, Arc::from(rgba)))
    }

    #[test]
    fn hdr_linear_round_trip_recovers_exposure_without_clipping() {
        let img = test_image(16, 16);
        let cancel = AtomicBool::new(false);
        let mut images = HashMap::new();
        images.insert(SocketKey::IMAGE, Arc::clone(&img));
        let mut lin_map = HashMap::new();

        let boost = NodeParams::Light(LightParams {
            exposure: 2.0,
            ..Default::default()
        });
        let out1 = apply_photo_node(&boost, &images, &lin_map, (16, 16), 1.0, 1.0, &cancel)
            .unwrap()
            .unwrap();
        let lin1 = out1.linear.expect("linear buffer produced");
        // Verify HDR values exceeded 1.0.
        assert!(lin1.rgba.iter().any(|&v| v > 1.0));

        images.insert(SocketKey::IMAGE, Arc::new(out1.decoded));
        lin_map.insert(SocketKey::IMAGE, lin1);
        let pull = NodeParams::Light(LightParams {
            exposure: -2.0,
            ..Default::default()
        });
        let out2 = apply_photo_node(&pull, &images, &lin_map, (16, 16), 1.0, 1.0, &cancel)
            .unwrap()
            .unwrap();
        // Round-trip matches original within 1 LSB.
        for (a, b) in img.rgba.iter().zip(out2.decoded.rgba.iter()) {
            assert!((*a as i32 - *b as i32).abs() <= 1);
        }
    }

    #[test]
    fn all_photo_nodes_evaluate_cleanly_and_scopes_reports_telemetry() {
        let img = test_image(24, 24);
        let cancel = AtomicBool::new(false);
        let mut images = HashMap::new();
        images.insert(SocketKey::IMAGE, Arc::clone(&img));
        let empty_lin = HashMap::new();

        let nodes = vec![
            NodeParams::Light(LightParams {
                exposure: 0.4,
                highlights: -25.0,
                shadows: 30.0,
                whites: 10.0,
                blacks: -10.0,
                contrast: 15.0,
                strength: 100.0,
            }),
            NodeParams::WhiteBalance(WhiteBalanceParams {
                temperature: 20.0,
                tint: -10.0,
                vibrance: 25.0,
                saturation: 10.0,
                strength: 100.0,
            }),
            NodeParams::Presence(PresenceParams {
                texture: 20.0,
                clarity: 15.0,
                dehaze: 25.0,
                strength: 100.0,
            }),
            NodeParams::Vignette(VignetteParams {
                amount: -40.0,
                ..Default::default()
            }),
            NodeParams::FilmGrain(FilmGrainParams {
                amount: 35.0,
                chromatic: true,
                ..Default::default()
            }),
            NodeParams::Glow(GlowParams {
                amount: 40.0,
                halation: 30.0,
                ..Default::default()
            }),
            NodeParams::ToneCurve(ToneCurveParams {
                master: vec![[0.0, 0.05], [0.5, 0.6], [1.0, 0.95]],
                ..Default::default()
            }),
            NodeParams::ColorMixer(ColorMixerParams::default()),
            NodeParams::ColorGrading(ColorGradingParams::default()),
            NodeParams::Sharpen(SharpenParams {
                amount: 60.0,
                masking: 40.0,
                ..Default::default()
            }),
            NodeParams::Denoise(DenoiseParams {
                luminance: 30.0,
                color: 50.0,
                ..Default::default()
            }),
            NodeParams::Lut3d(Lut3dParams::default()),
            NodeParams::CropStraighten(CropStraightenParams {
                aspect: CropAspect::Square1x1,
                straighten: 5.0,
                flip_h: true,
                ..Default::default()
            }),
            NodeParams::LensCorrection(LensCorrectionParams {
                distortion: -20.0,
                chromatic_aberration: 15.0,
                defringe_purple: 20.0,
                vertical: 10.0,
                ..Default::default()
            }),
            NodeParams::Offset(OffsetParams {
                offset_x: 6.0,
                offset_y: 4.0,
                wrap_mode: OffsetWrapMode::WrapAround,
            }),
            NodeParams::PhotoMask(PhotoMaskParams {
                mode: PhotoMaskMode::LuminosityRange,
                ..Default::default()
            }),
            NodeParams::BlackAndWhite(BlackAndWhiteParams {
                red: 40.0,
                blue: -50.0,
                tint_amount: 15.0,
                ..Default::default()
            }),
            NodeParams::ColorCalibration(ColorCalibrationParams {
                shadow_tint: 15.0,
                red_hue: 10.0,
                blue_sat: 20.0,
                ..Default::default()
            }),
            NodeParams::Scopes(duckx_core::ScopesParams {
                mode: ScopeMode::Parade,
            }),
        ];

        for params in nodes {
            let out = apply_photo_node(&params, &images, &empty_lin, (24, 24), 1.0, 1.0, &cancel)
                .unwrap_or_else(|e| panic!("{} failed: {e}", params.kind().default_title()))
                .expect("not cancelled");
            assert!(out.decoded.width >= 1 && out.decoded.height >= 1);
            if matches!(params, NodeParams::Scopes(_) | NodeParams::ToneCurve(_)) {
                assert!(out.telemetry.is_some());
            }
        }
    }

    #[test]
    fn cube_3d_lut_tetrahedral_and_trilinear_transform_colors() {
        let dir = std::env::temp_dir().join(format!("duckx_lut_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let lut_path = dir.join("invert.cube");
        let mut content = String::from("TITLE \"Invert\"\nLUT_3D_SIZE 2\n");
        for b in 0..2 {
            for g in 0..2 {
                for r in 0..2 {
                    content.push_str(&format!("{:.3} {:.3} {:.3}\n", 1.0 - r as f32, 1.0 - g as f32, 1.0 - b as f32));
                }
            }
        }
        std::fs::write(&lut_path, content).unwrap();

        let src = DecodedImage::new_rgba(2, 2, Arc::from(vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 128, 128, 128, 255]));
        let mut images = HashMap::new();
        images.insert(SocketKey::IMAGE, Arc::new(src));
        let cancel = AtomicBool::new(false);

        for interp in [LutInterpolation::Tetrahedral, LutInterpolation::Trilinear] {
            let params = NodeParams::Lut3d(Lut3dParams {
                path: lut_path.to_string_lossy().to_string(),
                intensity: 100.0,
                interpolation: interp,
                strength: 100.0,
            });
            let out = apply_photo_node(&params, &images, &HashMap::new(), (2, 2), 1.0, 1.0, &cancel)
                .unwrap()
                .unwrap();
            // Red [255,0,0] inverts to Cyan [0,255,255]
            assert!(out.decoded.rgba[0] < 5);
            assert!(out.decoded.rgba[1] > 250);
            assert!(out.decoded.rgba[2] > 250);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn photo_mask_wired_into_light_strength_masks_edit() {
        let cancel = AtomicBool::new(false);
        let src = DecodedImage::new_rgba(4, 1, Arc::from(vec![100, 100, 100, 255].repeat(4)));
        let mask = DecodedImage::new_rgba(
            4,
            1,
            Arc::from(vec![
                0, 0, 0, 255, // unedited
                0, 0, 0, 255, // unedited
                255, 255, 255, 255, // edited
                255, 255, 255, 255, // edited
            ]),
        );
        let mut images = HashMap::new();
        images.insert(SocketKey::IMAGE, Arc::new(src));
        images.insert(SocketKey::STRENGTH, Arc::new(mask));

        let params = NodeParams::Light(LightParams {
            exposure: 1.5,
            strength: 100.0,
            ..Default::default()
        });
        let out = apply_photo_node(&params, &images, &HashMap::new(), (4, 1), 1.0, 1.0, &cancel)
            .unwrap()
            .unwrap();
        assert_eq!(out.decoded.rgba[0], 100);
        assert!(out.decoded.rgba[8] > 150);
    }
}
