//! Per-pixel image evaluators for Blender-inspired math nodes:
//! `Math`, `VectorMath`, `MapRange`, and `Clamp`.
//!
//! Each evaluator is cancellable between row strips (`STRIP_ROWS = 64`).
//! Unwired inputs fall back to their authored scalar/vector constants.
//! Secondary wired images that differ in dimensions from the primary image
//! are resampled to match using `ResizeFilter::Triangle`.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use duckx_core::{
    ClampMode, MapRangeInterpolation, MathOp, ResizeFilter, SocketKey, VectorMathOp, VectorSpace,
    eval_clamp, eval_map_range,
};

use crate::decode::DecodedImage;
use crate::node_ops::{ArcImage, PixelRequest, resize_image};

const STRIP_ROWS: u32 = 64;

pub(crate) const MATH_IMAGE_KEYS: [SocketKey; 3] = [SocketKey::A, SocketKey::B, SocketKey::C];
pub(crate) const VMATH_IMAGE_KEYS: [SocketKey; 4] = [
    SocketKey::VECTOR_A,
    SocketKey::VECTOR_B,
    SocketKey::VECTOR_C,
    SocketKey::SCALE,
];
pub(crate) const MAP_RANGE_IMAGE_KEYS: [SocketKey; 6] = [
    SocketKey::VALUE,
    SocketKey::FROM_MIN,
    SocketKey::FROM_MAX,
    SocketKey::TO_MIN,
    SocketKey::TO_MAX,
    SocketKey::STEPS,
];
pub(crate) const CLAMP_IMAGE_KEYS: [SocketKey; 3] =
    [SocketKey::VALUE, SocketKey::MIN, SocketKey::MAX];

pub(crate) fn planned_math_size(
    images: &HashMap<SocketKey, ArcImage>,
    keys: &[SocketKey],
    fallback: (u32, u32),
) -> (u32, u32) {
    for key in keys {
        if let Some(img) = images.get(key) {
            return (img.width.max(1), img.height.max(1));
        }
    }
    (fallback.0.max(1), fallback.1.max(1))
}

fn primary_image<'a>(
    images: &'a HashMap<SocketKey, ArcImage>,
    keys: &[SocketKey],
) -> Option<&'a DecodedImage> {
    for key in keys {
        if let Some(img) = images.get(key) {
            return Some(img.as_ref());
        }
    }
    None
}

fn sample_image_fitted<'a>(
    images: &'a HashMap<SocketKey, ArcImage>,
    key: SocketKey,
    w: u32,
    h: u32,
    cancel: &AtomicBool,
) -> Result<Option<Cow<'a, DecodedImage>>, String> {
    let Some(img) = images.get(&key) else {
        return Ok(None);
    };
    if img.width == w && img.height == h {
        return Ok(Some(Cow::Borrowed(img.as_ref())));
    }
    let Some(resized) = resize_image(img.as_ref(), w, h, ResizeFilter::Triangle, cancel) else {
        return Err("cancelled".to_string());
    };
    Ok(Some(Cow::Owned(resized)))
}

#[inline]
fn to_u8_unit(v: f32) -> u8 {
    if v.is_finite() {
        (v.clamp(0.0, 1.0) * 255.0).round() as u8
    } else {
        0
    }
}

#[inline]
fn from_u8_unit(v: u8) -> f32 {
    v as f32 / 255.0
}

#[inline]
fn from_u8_signed(v: u8) -> f32 {
    (v as f32 / 255.0) * 2.0 - 1.0
}

#[inline]
fn decode_vec3(px: &[u8], space: VectorSpace) -> [f32; 3] {
    match space {
        VectorSpace::Unit => [
            from_u8_unit(px[0]),
            from_u8_unit(px[1]),
            from_u8_unit(px[2]),
        ],
        VectorSpace::Signed => [
            from_u8_signed(px[0]),
            from_u8_signed(px[1]),
            from_u8_signed(px[2]),
        ],
    }
}

#[inline]
fn encode_vec3(v: [f32; 3], space: VectorSpace, alpha: u8) -> [u8; 4] {
    match space {
        VectorSpace::Unit => [to_u8_unit(v[0]), to_u8_unit(v[1]), to_u8_unit(v[2]), alpha],
        VectorSpace::Signed => [
            to_u8_unit(v[0] * 0.5 + 0.5),
            to_u8_unit(v[1] * 0.5 + 0.5),
            to_u8_unit(v[2] * 0.5 + 0.5),
            alpha,
        ],
    }
}

#[inline]
fn sample_intensity_unit(px: &[u8]) -> f32 {
    if px[0] == px[1] && px[1] == px[2] {
        px[0] as f32 / 255.0
    } else {
        (0.2126 * px[0] as f32 + 0.7152 * px[1] as f32 + 0.0722 * px[2] as f32) / 255.0
    }
}

fn finish_output(
    primary: Option<&DecodedImage>,
    wired_count: usize,
    w: u32,
    h: u32,
    dst: Vec<u8>,
) -> DecodedImage {
    let extra_channels = if wired_count == 1
        && let Some(p) = primary
        && p.width == w
        && p.height == h
    {
        p.extra_channels.clone()
    } else {
        Vec::new()
    };
    DecodedImage {
        width: w,
        height: h,
        rgba: Arc::<[u8]>::from(dst),
        extra_channels,
    }
}

pub(crate) fn apply_math(
    req: &PixelRequest<'_>,
    op: MathOp,
    a: f32,
    b: f32,
    c: f32,
    clamp: bool,
) -> Option<DecodedImage> {
    let (w, h) = planned_math_size(req.images, &MATH_IMAGE_KEYS, req.rgb_size);
    let primary = primary_image(req.images, &MATH_IMAGE_KEYS);
    let img_a = sample_image_fitted(req.images, SocketKey::A, w, h, req.cancel).ok()?;
    let img_b = sample_image_fitted(req.images, SocketKey::B, w, h, req.cancel).ok()?;
    let img_c = sample_image_fitted(req.images, SocketKey::C, w, h, req.cancel).ok()?;
    let wired_count = usize::from(img_a.is_some())
        + usize::from(img_b.is_some())
        + usize::from(img_c.is_some());

    let row_bytes = (w as usize) * 4;
    let mut dst = vec![0u8; row_bytes * (h as usize)];
    let mut y = 0u32;
    while y < h {
        if req.cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        for row in y..y_end {
            let row_start = row as usize * row_bytes;
            for x in 0..w as usize {
                let o = row_start + x * 4;
                let alpha = primary.map_or(255, |p| p.rgba[o + 3]);
                for ch in 0..3 {
                    let va = img_a
                        .as_deref()
                        .map_or(a, |img| from_u8_unit(img.rgba[o + ch]));
                    let vb = img_b
                        .as_deref()
                        .map_or(b, |img| from_u8_unit(img.rgba[o + ch]));
                    let vc = img_c
                        .as_deref()
                        .map_or(c, |img| from_u8_unit(img.rgba[o + ch]));
                    dst[o + ch] = to_u8_unit(op.eval3(va, vb, vc, clamp));
                }
                dst[o + 3] = alpha;
            }
        }
        y = y_end;
    }
    Some(finish_output(primary, wired_count, w, h, dst))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_vector_math(
    req: &PixelRequest<'_>,
    op: VectorMathOp,
    space: VectorSpace,
    a: [f32; 3],
    b: [f32; 3],
    c: [f32; 3],
    scale: f32,
) -> Option<DecodedImage> {
    let (w, h) = planned_math_size(req.images, &VMATH_IMAGE_KEYS, req.rgb_size);
    let primary = primary_image(req.images, &VMATH_IMAGE_KEYS);
    let img_a = sample_image_fitted(req.images, SocketKey::VECTOR_A, w, h, req.cancel).ok()?;
    let img_b = sample_image_fitted(req.images, SocketKey::VECTOR_B, w, h, req.cancel).ok()?;
    let img_c = sample_image_fitted(req.images, SocketKey::VECTOR_C, w, h, req.cancel).ok()?;
    let img_s = sample_image_fitted(req.images, SocketKey::SCALE, w, h, req.cancel).ok()?;
    let wired_count = usize::from(img_a.is_some())
        + usize::from(img_b.is_some())
        + usize::from(img_c.is_some())
        + usize::from(img_s.is_some());

    let scalar_out = op.is_scalar_output();
    let row_bytes = (w as usize) * 4;
    let mut dst = vec![0u8; row_bytes * (h as usize)];
    let mut y = 0u32;
    while y < h {
        if req.cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        for row in y..y_end {
            let row_start = row as usize * row_bytes;
            for x in 0..w as usize {
                let o = row_start + x * 4;
                let alpha = primary.map_or(255, |p| p.rgba[o + 3]);
                let va = img_a
                    .as_deref()
                    .map_or(a, |img| decode_vec3(&img.rgba[o..o + 4], space));
                let vb = img_b
                    .as_deref()
                    .map_or(b, |img| decode_vec3(&img.rgba[o..o + 4], space));
                if scalar_out {
                    let q = to_u8_unit(op.eval_scalar(va, vb));
                    dst[o] = q;
                    dst[o + 1] = q;
                    dst[o + 2] = q;
                    dst[o + 3] = alpha;
                } else {
                    let vc = img_c
                        .as_deref()
                        .map_or(c, |img| decode_vec3(&img.rgba[o..o + 4], space));
                    let s = img_s
                        .as_deref()
                        .map_or(scale, |img| sample_intensity_unit(&img.rgba[o..o + 4]));
                    let out = op.eval_vec(va, vb, vc, s);
                    let px = encode_vec3(out, space, alpha);
                    dst[o..o + 4].copy_from_slice(&px);
                }
            }
        }
        y = y_end;
    }
    Some(finish_output(primary, wired_count, w, h, dst))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_map_range(
    req: &PixelRequest<'_>,
    interpolation: MapRangeInterpolation,
    clamp: bool,
    value: f32,
    from_min: f32,
    from_max: f32,
    to_min: f32,
    to_max: f32,
    steps: f32,
) -> Option<DecodedImage> {
    let (w, h) = planned_math_size(req.images, &MAP_RANGE_IMAGE_KEYS, req.rgb_size);
    let primary = primary_image(req.images, &MAP_RANGE_IMAGE_KEYS);
    let img_v = sample_image_fitted(req.images, SocketKey::VALUE, w, h, req.cancel).ok()?;
    let img_fmin = sample_image_fitted(req.images, SocketKey::FROM_MIN, w, h, req.cancel).ok()?;
    let img_fmax = sample_image_fitted(req.images, SocketKey::FROM_MAX, w, h, req.cancel).ok()?;
    let img_tmin = sample_image_fitted(req.images, SocketKey::TO_MIN, w, h, req.cancel).ok()?;
    let img_tmax = sample_image_fitted(req.images, SocketKey::TO_MAX, w, h, req.cancel).ok()?;
    let img_steps = sample_image_fitted(req.images, SocketKey::STEPS, w, h, req.cancel).ok()?;
    let wired_count = usize::from(img_v.is_some())
        + usize::from(img_fmin.is_some())
        + usize::from(img_fmax.is_some())
        + usize::from(img_tmin.is_some())
        + usize::from(img_tmax.is_some())
        + usize::from(img_steps.is_some());

    let row_bytes = (w as usize) * 4;
    let mut dst = vec![0u8; row_bytes * (h as usize)];
    let mut y = 0u32;
    while y < h {
        if req.cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        for row in y..y_end {
            let row_start = row as usize * row_bytes;
            for x in 0..w as usize {
                let o = row_start + x * 4;
                let alpha = primary.map_or(255, |p| p.rgba[o + 3]);
                for ch in 0..3 {
                    let vv = img_v
                        .as_deref()
                        .map_or(value, |img| from_u8_unit(img.rgba[o + ch]));
                    let fmin = img_fmin
                        .as_deref()
                        .map_or(from_min, |img| from_u8_unit(img.rgba[o + ch]));
                    let fmax = img_fmax
                        .as_deref()
                        .map_or(from_max, |img| from_u8_unit(img.rgba[o + ch]));
                    let tmin = img_tmin
                        .as_deref()
                        .map_or(to_min, |img| from_u8_unit(img.rgba[o + ch]));
                    let tmax = img_tmax
                        .as_deref()
                        .map_or(to_max, |img| from_u8_unit(img.rgba[o + ch]));
                    let st = img_steps
                        .as_deref()
                        .map_or(steps, |img| from_u8_unit(img.rgba[o + ch]));
                    let res = eval_map_range(interpolation, clamp, vv, fmin, fmax, tmin, tmax, st);
                    dst[o + ch] = to_u8_unit(res);
                }
                dst[o + 3] = alpha;
            }
        }
        y = y_end;
    }
    Some(finish_output(primary, wired_count, w, h, dst))
}

pub(crate) fn apply_clamp(
    req: &PixelRequest<'_>,
    mode: ClampMode,
    value: f32,
    min: f32,
    max: f32,
) -> Option<DecodedImage> {
    let (w, h) = planned_math_size(req.images, &CLAMP_IMAGE_KEYS, req.rgb_size);
    let primary = primary_image(req.images, &CLAMP_IMAGE_KEYS);
    let img_v = sample_image_fitted(req.images, SocketKey::VALUE, w, h, req.cancel).ok()?;
    let img_min = sample_image_fitted(req.images, SocketKey::MIN, w, h, req.cancel).ok()?;
    let img_max = sample_image_fitted(req.images, SocketKey::MAX, w, h, req.cancel).ok()?;
    let wired_count = usize::from(img_v.is_some())
        + usize::from(img_min.is_some())
        + usize::from(img_max.is_some());

    let row_bytes = (w as usize) * 4;
    let mut dst = vec![0u8; row_bytes * (h as usize)];
    let mut y = 0u32;
    while y < h {
        if req.cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        for row in y..y_end {
            let row_start = row as usize * row_bytes;
            for x in 0..w as usize {
                let o = row_start + x * 4;
                let alpha = primary.map_or(255, |p| p.rgba[o + 3]);
                for ch in 0..3 {
                    let vv = img_v
                        .as_deref()
                        .map_or(value, |img| from_u8_unit(img.rgba[o + ch]));
                    let lo = img_min
                        .as_deref()
                        .map_or(min, |img| from_u8_unit(img.rgba[o + ch]));
                    let hi = img_max
                        .as_deref()
                        .map_or(max, |img| from_u8_unit(img.rgba[o + ch]));
                    dst[o + ch] = to_u8_unit(eval_clamp(mode, vv, lo, hi));
                }
                dst[o + 3] = alpha;
            }
        }
        y = y_end;
    }
    Some(finish_output(primary, wired_count, w, h, dst))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node_eval::EvalResolution;
    use duckx_core::NodeParams;

    fn solid_img(w: u32, h: u32, px: [u8; 4]) -> ArcImage {
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..(w * h) {
            rgba.extend_from_slice(&px);
        }
        Arc::new(DecodedImage::new_rgba(w, h, Arc::from(rgba)))
    }

    fn make_req<'a>(
        images: &'a HashMap<SocketKey, ArcImage>,
        params: &'a NodeParams,
        cancel: &'a AtomicBool,
    ) -> PixelRequest<'a> {
        PixelRequest {
            images,
            params,
            resize_to: None,
            color_size: (512, 512),
            rgb_size: (4, 4),
            blank_size: (4, 4),
            pixel_scale: 1.0,
            buffer_scale: 1.0,
            resolution: EvalResolution::Full,
            noise_full: None,
            tile_target: None,
            tile_full_src: None,
            cancel,
        }
    }

    #[test]
    fn math_image_and_scalar_per_channel() {
        let mut images = HashMap::new();
        images.insert(SocketKey::A, solid_img(2, 2, [100, 150, 200, 180]));
        let params = NodeParams::Math {
            op: MathOp::Add,
            a: 0.0,
            b: 0.2,
            c: 0.0,
            clamp: true,
        };
        let cancel = AtomicBool::new(false);
        let req = make_req(&images, &params, &cancel);
        let out = apply_math(&req, MathOp::Add, 0.0, 0.2, 0.0, true).unwrap();
        assert_eq!((out.width, out.height), (2, 2));
        // 100/255 + 0.2 ≈ 0.592 -> 151, 150/255 + 0.2 ≈ 0.788 -> 201, 200/255 + 0.2 ≈ 0.984 -> 251
        assert!((out.rgba[0] as i32 - 151).abs() <= 1);
        assert!((out.rgba[1] as i32 - 201).abs() <= 1);
        assert!((out.rgba[2] as i32 - 251).abs() <= 1);
        assert_eq!(out.rgba[3], 180);
    }

    #[test]
    fn math_resizes_mismatched_secondary_image() {
        let mut images = HashMap::new();
        images.insert(SocketKey::A, solid_img(4, 2, [128, 128, 128, 255]));
        images.insert(SocketKey::B, solid_img(1, 1, [255, 0, 128, 255]));
        let params = NodeParams::Math {
            op: MathOp::Mul,
            a: 0.0,
            b: 0.0,
            c: 0.0,
            clamp: true,
        };
        let cancel = AtomicBool::new(false);
        let req = make_req(&images, &params, &cancel);
        let out = apply_math(&req, MathOp::Mul, 0.0, 0.0, 0.0, true).unwrap();
        assert_eq!((out.width, out.height), (4, 2));
        assert!((out.rgba[0] as i32 - 128).abs() <= 1);
        assert_eq!(out.rgba[1], 0);
        assert!((out.rgba[2] as i32 - 64).abs() <= 1);
    }

    #[test]
    fn vector_math_normal_map_signed_normalize_and_dot() {
        let mut images = HashMap::new();
        // Flat tangent-space normal pointing straight up (0, 0, 1) -> (128, 128, 255)
        images.insert(SocketKey::VECTOR_A, solid_img(2, 2, [128, 128, 255, 255]));
        let cancel = AtomicBool::new(false);
        let params_norm = NodeParams::VectorMath {
            op: VectorMathOp::Normalize,
            space: VectorSpace::Signed,
            a: [0.0; 3],
            b: [0.0; 3],
            c: [0.0; 3],
            scale: 1.0,
        };
        let req = make_req(&images, &params_norm, &cancel);
        let norm = apply_vector_math(
            &req,
            VectorMathOp::Normalize,
            VectorSpace::Signed,
            [0.0; 3],
            [0.0; 3],
            [0.0; 3],
            1.0,
        )
        .unwrap();
        assert!((norm.rgba[0] as i32 - 128).abs() <= 1);
        assert!((norm.rgba[1] as i32 - 128).abs() <= 1);
        assert_eq!(norm.rgba[2], 255);

        // Dot product with (0, 0, 1) -> 1.0 (white)
        let dot_up = apply_vector_math(
            &req,
            VectorMathOp::DotProduct,
            VectorSpace::Signed,
            [0.0; 3],
            [0.0, 0.0, 1.0],
            [0.0; 3],
            1.0,
        )
        .unwrap();
        assert!(dot_up.rgba[0] >= 254 && dot_up.rgba[1] >= 254 && dot_up.rgba[2] >= 254);

        // Dot product with (1, 0, 0) -> near 0
        let dot_side = apply_vector_math(
            &req,
            VectorMathOp::DotProduct,
            VectorSpace::Signed,
            [0.0; 3],
            [1.0, 0.0, 0.0],
            [0.0; 3],
            1.0,
        )
        .unwrap();
        assert!(dot_side.rgba[0] <= 2 && dot_side.rgba[1] <= 2 && dot_side.rgba[2] <= 2);
    }

    #[test]
    fn vector_math_scale_with_mask_image() {
        let mut images = HashMap::new();
        images.insert(SocketKey::VECTOR_A, solid_img(2, 2, [200, 100, 50, 255]));
        images.insert(SocketKey::SCALE, solid_img(2, 2, [128, 128, 128, 255]));
        let cancel = AtomicBool::new(false);
        let params = NodeParams::VectorMath {
            op: VectorMathOp::Scale,
            space: VectorSpace::Unit,
            a: [0.0; 3],
            b: [0.0; 3],
            c: [0.0; 3],
            scale: 1.0,
        };
        let req = make_req(&images, &params, &cancel);
        let out = apply_vector_math(
            &req,
            VectorMathOp::Scale,
            VectorSpace::Unit,
            [0.0; 3],
            [0.0; 3],
            [0.0; 3],
            1.0,
        )
        .unwrap();
        assert!((out.rgba[0] as i32 - 100).abs() <= 2);
        assert!((out.rgba[1] as i32 - 50).abs() <= 2);
        assert!((out.rgba[2] as i32 - 25).abs() <= 2);
    }

    #[test]
    fn map_range_and_clamp_on_images() {
        let rgba: Vec<u8> = vec![
            0, 0, 0, 255, // 0.0
            128, 128, 128, 255, // ~0.5
            255, 255, 255, 255, // 1.0
        ];
        let mut images = HashMap::new();
        images.insert(
            SocketKey::VALUE,
            Arc::new(DecodedImage::new_rgba(3, 1, Arc::from(rgba))),
        );
        let cancel = AtomicBool::new(false);
        let params_mr = NodeParams::MapRange {
            interpolation: MapRangeInterpolation::Linear,
            clamp: true,
            value: 0.5,
            from_min: 0.25,
            from_max: 0.75,
            to_min: 0.0,
            to_max: 1.0,
            steps: 4.0,
        };
        let req_mr = make_req(&images, &params_mr, &cancel);
        let mr = apply_map_range(
            &req_mr,
            MapRangeInterpolation::Linear,
            true,
            0.5,
            0.25,
            0.75,
            0.0,
            1.0,
            4.0,
        )
        .unwrap();
        assert_eq!(mr.rgba[0], 0);
        assert!((mr.rgba[4] as i32 - 128).abs() <= 2);
        assert_eq!(mr.rgba[8], 255);

        let params_cl = NodeParams::Clamp {
            mode: ClampMode::Range,
            value: 0.5,
            min: 0.8,
            max: 0.2,
        };
        let req_cl = make_req(&images, &params_cl, &cancel);
        let cl = apply_clamp(&req_cl, ClampMode::Range, 0.5, 0.8, 0.2).unwrap();
        assert!((cl.rgba[0] as i32 - 51).abs() <= 1);
        assert!((cl.rgba[4] as i32 - 128).abs() <= 1);
        assert!((cl.rgba[8] as i32 - 204).abs() <= 1);
    }

    #[test]
    fn vector_math_snapshot_combines_image_and_vec2_wire() {
        use crate::node_eval::{NodeEvalSnapshot, eval_snapshot_blocking};
        use duckx_core::{
            Document, NodeParams, NodePayload, OutputSettings, SocketKey, Transform2D, VectorXyMode,
        };

        let mut doc = Document::new();
        let blank = doc
            .add_node(
                "Src",
                NodePayload::from_params(
                    NodeParams::Blank {
                        width: 2.0,
                        height: 2.0,
                        unit: duckx_core::BlankUnit::Pixels,
                        ppi: 72.0,
                        background: duckx_core::BlankBackground::Custom,
                        r: 64.0,
                        g: 128.0,
                        b: 200.0,
                        gradient: duckx_core::BlankGradient::default(),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .expect("add blank");
        let offset = doc
            .add_node(
                "Offset",
                NodePayload::from_params(
                    NodeParams::VectorXy {
                        mode: VectorXyMode::Combine,
                        x: 0.25,
                        y: -0.25,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .expect("add offset");
        let vm = doc
            .add_node(
                "Add",
                NodePayload::from_params(
                    NodeParams::VectorMath {
                        op: VectorMathOp::Add,
                        space: VectorSpace::Unit,
                        a: [0.0; 3],
                        b: [0.0, 0.0, 0.0],
                        c: [0.0; 3],
                        scale: 1.0,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .expect("add vm");
        let sink = doc
            .add_node(
                "Out",
                NodePayload::from_params(NodeParams::ImageOutput(OutputSettings::default()), false),
                Transform2D::IDENTITY,
                None,
            )
            .expect("add sink");

        doc.connect(blank, SocketKey::IMAGE, vm, SocketKey::VECTOR_A)
            .expect("image -> vec_a");
        doc.connect(offset, SocketKey::VECTOR, vm, SocketKey::VECTOR_B)
            .expect("vec2 -> vec_b");
        doc.connect(vm, SocketKey::IMAGE, sink, SocketKey::IMAGE)
            .expect("vm -> sink");

        let snapshot = NodeEvalSnapshot::capture(&doc, sink, EvalResolution::Full, None, |_| None)
            .expect("capture snapshot");
        let img = eval_snapshot_blocking(&snapshot, None).expect("eval produced image");
        // R: 64/255 + 0.25 ≈ 0.501 -> ~128
        // G: 128/255 - 0.25 ≈ 0.252 -> ~64
        // B: 200/255 + 0.0  ≈ 0.784 -> 200
        assert_eq!(img.width, 2);
        assert_eq!(img.height, 2);
        assert!((img.rgba[0] as i32 - 128).abs() <= 2);
        assert!((img.rgba[1] as i32 - 64).abs() <= 2);
        assert!((img.rgba[2] as i32 - 200).abs() <= 2);
    }
}
