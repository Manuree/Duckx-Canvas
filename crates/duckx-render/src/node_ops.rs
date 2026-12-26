//! Pixel evaluators for image-domain nodes.
//!
//! Each op is cancellable between row strips. Blend and Mix use source-over
//! compositing so opacity and alpha both matter. Both keep Image B at its own
//! pixel size inside Image A's canvas. An image wired to Factor or Opacity
//! replaces the slider: white is full, black and transparent are zero, and
//! samples outside the mask stay on Image A. Transform scales and rotates around the
//! image center, and translation keeps the original top-left as the origin.
//! Channel combine reads luminance when a wired image is still in color, and
//! the red channel when it is already gray.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use duckx_core::{
    BlankGradient, BlankGradientAxis, BlendLayer, BlendMode, ChannelMode, ColorRampParams,
    FilterMode,
    MAX_BLEND_LAYERS, MAX_CUSTOM_CHANNELS, NodeParams, ResizeFilter, SocketKey,
    resolved_custom_channel_name,
};
use image::imageops::FilterType;
use image::{GrayImage, imageops};

use crate::decode::{DecodedImage, ExtraChannel};
use crate::node_eval::EvalResolution;

const STRIP_ROWS: u32 = 64;
pub(crate) const RGB_NATIVE_SIZE: u32 = 64;
pub(crate) const COLOR_DEFAULT_SIZE: u32 = 512;

pub(crate) struct PixelRequest<'a> {
    pub images: &'a HashMap<SocketKey, ArcImage>,
    pub params: &'a NodeParams,
    pub resize_to: Option<(u32, u32)>,
    pub rgb_size: (u32, u32),
    /// Downstream-matched (or default 512×512) bitmap size for `Color` / unwired `ColorRamp`.
    pub color_size: (u32, u32),
    /// Preview-scaled bitmap size for a Blank page. Native size is recorded separately.
    pub blank_size: (u32, u32),
    /// Multiplier for pixel offsets such as Transform translation.
    /// Full resolution is `1.0`. A 50% preview is `0.5`, so a 100px move
    /// lands on the same relative pixel as the full-resolution result.
    pub pixel_scale: f32,
    /// Ratio of the `IMAGE` input buffer to its full-resolution size, also for
    /// long-edge previews. Full resolution is `1.0`. Depth of Field scales its
    /// pixel sizes by this so a preview blurs like the final render.
    pub buffer_scale: f32,
    /// Resolution Noise uses to choose its bitmap. Other ops ignore it.
    pub resolution: EvalResolution,
    /// Full pixel size of the image wired into Noise, before preview.
    pub noise_full: Option<(u32, u32)>,
    /// Preview-scaled target pixel dimensions for a Tile node.
    pub tile_target: Option<(u32, u32)>,
    /// Full pixel size of the image wired into Tile, before preview.
    pub tile_full_src: Option<(u32, u32)>,
    pub cancel: &'a AtomicBool,
}

pub(crate) type ArcImage = std::sync::Arc<DecodedImage>;

pub(crate) fn planned_output_size(
    params: &NodeParams,
    images: &HashMap<SocketKey, ArcImage>,
    resize_to: Option<(u32, u32)>,
    tile_target: Option<(u32, u32)>,
    rgb_size: (u32, u32),
    color_size: (u32, u32),
    blank_size: (u32, u32),
    pixel_scale: f32,
) -> (u32, u32) {
    match params {
        NodeParams::ResizeImage { .. } => resize_to.unwrap_or((1, 1)),
        NodeParams::Tile { .. } => tile_target.unwrap_or((1, 1)),
        NodeParams::CropStraighten(p) => images
            .get(&SocketKey::IMAGE)
            .map(|img| p.output_dims(img.width, img.height))
            .unwrap_or((1, 1)),
        NodeParams::PhotoMask(_) => images
            .get(&SocketKey::IMAGE)
            .map(|img| (img.width.max(1), img.height.max(1)))
            .unwrap_or(color_size),
        NodeParams::Color { .. } => color_size,
        NodeParams::Math { .. } => crate::math_ops::planned_math_size(
            images,
            &crate::math_ops::MATH_IMAGE_KEYS,
            rgb_size,
        ),
        NodeParams::VectorMath { .. } => crate::math_ops::planned_math_size(
            images,
            &crate::math_ops::VMATH_IMAGE_KEYS,
            rgb_size,
        ),
        NodeParams::MapRange { .. } => crate::math_ops::planned_math_size(
            images,
            &crate::math_ops::MAP_RANGE_IMAGE_KEYS,
            rgb_size,
        ),
        NodeParams::Clamp { .. } => crate::math_ops::planned_math_size(
            images,
            &crate::math_ops::CLAMP_IMAGE_KEYS,
            rgb_size,
        ),
        NodeParams::ColorRamp(_) => images
            .get(&SocketKey::FACTOR)
            .map(|img| (img.width.max(1), img.height.max(1)))
            .unwrap_or(color_size),
        NodeParams::Blank { .. } => (blank_size.0.max(1), blank_size.1.max(1)),
        NodeParams::Mix { .. } => {
            if let Some(a) = images.get(&SocketKey::IMAGE_A) {
                (a.width.max(1), a.height.max(1))
            } else if let Some(b) = images.get(&SocketKey::IMAGE_B) {
                (b.width.max(1), b.height.max(1))
            } else {
                (1, 1)
            }
        }
        NodeParams::BlendingEffect { layers } => layers
            .iter()
            .take(MAX_BLEND_LAYERS)
            .enumerate()
            .filter(|(_, layer)| layer.visible)
            .find_map(|(idx, _)| images.get(&SocketKey::BLEND_LAYER_IMAGES[idx]))
            .map(|img| (img.width.max(1), img.height.max(1)))
            .unwrap_or((1, 1)),
        NodeParams::Transform {
            x,
            y,
            rotation,
            scale,
        } => images
            .get(&SocketKey::IMAGE)
            .map(|img| {
                transform_canvas_size(
                    img.width,
                    img.height,
                    *x * pixel_scale,
                    *y * pixel_scale,
                    *rotation,
                    *scale,
                )
            })
            .unwrap_or((1, 1)),
        NodeParams::Channels {
            mode: ChannelMode::Combine,
            custom_channels,
        } => {
            let mut keys = Vec::with_capacity(5 + custom_channels.len().min(MAX_CUSTOM_CHANNELS));
            keys.extend_from_slice(&[
                SocketKey::RGB,
                SocketKey::R,
                SocketKey::G,
                SocketKey::BL,
                SocketKey::ALPHA,
            ]);
            keys.extend_from_slice(
                &SocketKey::CUSTOM_CHANNELS[..custom_channels.len().min(MAX_CUSTOM_CHANNELS)],
            );
            first_size(images, &keys)
        }
        _ => images
            .get(&SocketKey::IMAGE)
            .map(|img| (img.width.max(1), img.height.max(1)))
            .unwrap_or((1, 1)),
    }
}

pub(crate) fn apply(
    req: &PixelRequest<'_>,
) -> Result<Option<Vec<(SocketKey, DecodedImage)>>, String> {
    if req.cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    match req.params {
        NodeParams::Color {
            r,
            g,
            b,
            a,
            is_gradient,
            gradient,
        } => {
            let (w, h) = req.color_size;
            if *is_gradient {
                Ok(gradient_rgba(gradient, w.max(1), h.max(1), req.cancel)
                    .map(|img| vec![(SocketKey::IMAGE, img)]))
            } else {
                let fill = [
                    (*r * 255.0).round().clamp(0.0, 255.0) as u8,
                    (*g * 255.0).round().clamp(0.0, 255.0) as u8,
                    (*b * 255.0).round().clamp(0.0, 255.0) as u8,
                    (*a * 255.0).round().clamp(0.0, 255.0) as u8,
                ];
                Ok(solid_rgba(fill, w.max(1), h.max(1), req.cancel)
                    .map(|img| vec![(SocketKey::IMAGE, img)]))
            }
        }
        NodeParams::ColorRamp(ramp) => {
            if let Some(src) = req.images.get(&SocketKey::FACTOR) {
                Ok(apply_color_ramp(src, ramp, req.cancel))
            } else {
                let (w, h) = req.color_size;
                let w = w.max(1);
                let h = h.max(1);
                let rgba = ramp.evaluate_rgba8(ramp.factor);
                let Some(color_img) = solid_rgba(rgba, w, h, req.cancel) else {
                    return Ok(None);
                };
                let Some(alpha_img) =
                    solid_rgba([rgba[3], rgba[3], rgba[3], 255], w, h, req.cancel)
                else {
                    return Ok(None);
                };
                Ok(Some(vec![
                    (SocketKey::IMAGE, color_img),
                    (SocketKey::ALPHA, alpha_img),
                ]))
            }
        }
        NodeParams::Blank { .. } => {
            let (w, h) = req.blank_size;
            let image = if let Some(gradient) = req.params.blank_gradient() {
                gradient_rgba(gradient, w.max(1), h.max(1), req.cancel)
            } else {
                let fill = req.params.blank_fill().unwrap_or([255, 255, 255, 255]);
                solid_rgba(fill, w.max(1), h.max(1), req.cancel)
            };
            Ok(image.map(|img| vec![(SocketKey::IMAGE, img)]))
        }
        NodeParams::Channels {
            mode,
            custom_channels,
        } => match mode {
            ChannelMode::Separate => {
                let src = require(req, SocketKey::IMAGE)?;
                Ok(separate_channels(src, custom_channels, req.cancel))
            }
            ChannelMode::Combine => {
                let count = custom_channels.len().min(MAX_CUSTOM_CHANNELS);
                let any_base = [
                    SocketKey::RGB,
                    SocketKey::R,
                    SocketKey::G,
                    SocketKey::BL,
                    SocketKey::ALPHA,
                ]
                .iter()
                .any(|k| req.images.contains_key(k));
                let any_custom = SocketKey::CUSTOM_CHANNELS[..count]
                    .iter()
                    .any(|k| req.images.contains_key(k));
                if !any_base && !any_custom {
                    return Err("No image connected".to_string());
                }
                Ok(combine_channels(req, custom_channels).map(|img| vec![(SocketKey::IMAGE, img)]))
            }
        },
        NodeParams::Hsl {
            hue,
            saturation,
            lightness,
        } => {
            let src = require(req, SocketKey::IMAGE)?;
            Ok(apply_hsl(src, *hue, *saturation, *lightness, req.cancel)
                .map(|img| vec![(SocketKey::IMAGE, img)]))
        }
        NodeParams::Threshold { threshold } => {
            let src = require(req, SocketKey::IMAGE)?;
            Ok(apply_threshold(src, *threshold, req.cancel)
                .map(|img| vec![(SocketKey::IMAGE, img)]))
        }
        NodeParams::ChromaKey {
            key_r,
            key_g,
            key_b,
            similarity,
            smoothness,
            spill,
            clip_black,
            clip_white,
            choke,
            feather,
            invert_matte,
        } => {
            let src = require(req, SocketKey::IMAGE)?;
            let scale_px = if req.pixel_scale.is_finite() && req.pixel_scale > 0.0 {
                req.pixel_scale
            } else {
                1.0
            };
            Ok(apply_chroma_key(
                src,
                ChromaKeyArgs {
                    key_rgb: [*key_r, *key_g, *key_b],
                    similarity: *similarity,
                    smoothness: *smoothness,
                    spill: *spill,
                    clip_black: *clip_black,
                    clip_white: *clip_white,
                    choke_px: *choke * scale_px,
                    feather_px: *feather * scale_px,
                    invert_matte: *invert_matte,
                },
                req.cancel,
            ))
        }
        NodeParams::Filters { filter, radius } => {
            let src = require(req, SocketKey::IMAGE)?;
            Ok(apply_filter(src, *filter, *radius, req.cancel)
                .map(|img| vec![(SocketKey::IMAGE, img)]))
        }
        NodeParams::ResizeImage { filter, .. } => {
            let src = require(req, SocketKey::IMAGE)?;
            let (w, h) = req.resize_to.unwrap_or((src.width, src.height));
            Ok(resize_image(src, w, h, *filter, req.cancel)
                .map(|img| vec![(SocketKey::IMAGE, img)]))
        }
        NodeParams::BlendingEffect { layers } => {
            Ok(blend_layers(req, layers)?.map(|img| vec![(SocketKey::IMAGE, img)]))
        }
        NodeParams::Mix { factor } => {
            Ok(mix_pair(req, *factor)?.map(|img| vec![(SocketKey::IMAGE, img)]))
        }
        NodeParams::DepthOfField {
            bokeh,
            blades,
            bokeh_rotation,
            bokeh_roundness,
            focus,
            range,
            size,
            max_size,
            lens,
        } => Ok(crate::depth_of_field::render(
            req,
            *bokeh,
            *blades,
            *bokeh_rotation,
            *bokeh_roundness,
            *focus,
            *range,
            *size,
            *max_size,
            *lens,
        )?
        .map(|img| vec![(SocketKey::IMAGE, img)])),
        NodeParams::Transform {
            x,
            y,
            rotation,
            scale,
        } => {
            let src = require(req, SocketKey::IMAGE)?;
            let scale_px = if req.pixel_scale.is_finite() && req.pixel_scale > 0.0 {
                req.pixel_scale
            } else {
                1.0
            };
            Ok(transform_image(
                src,
                *x * scale_px,
                *y * scale_px,
                *rotation,
                *scale,
                req.cancel,
            )
            .map(|img| vec![(SocketKey::IMAGE, img)]))
        }
        NodeParams::Noise(noise) => {
            let wired = crate::noise::wired_noise(
                req.images.get(&SocketKey::IMAGE).map(|img| img.as_ref()),
                req.noise_full,
            );
            crate::noise::render_noise(noise, wired, req.resolution, req.cancel)
                .map(|image| image.map(|image| vec![(SocketKey::IMAGE, image)]))
        }
        NodeParams::Math { op, a, b, c, clamp } => {
            Ok(crate::math_ops::apply_math(req, *op, *a, *b, *c, *clamp)
                .map(|img| vec![(SocketKey::IMAGE, img)]))
        }
        NodeParams::VectorMath {
            op,
            space,
            a,
            b,
            c,
            scale,
        } => Ok(
            crate::math_ops::apply_vector_math(req, *op, *space, *a, *b, *c, *scale)
                .map(|img| vec![(SocketKey::IMAGE, img)]),
        ),
        NodeParams::MapRange {
            interpolation,
            clamp,
            value,
            from_min,
            from_max,
            to_min,
            to_max,
            steps,
        } => Ok(crate::math_ops::apply_map_range(
            req,
            *interpolation,
            *clamp,
            *value,
            *from_min,
            *from_max,
            *to_min,
            *to_max,
            *steps,
        )
        .map(|img| vec![(SocketKey::IMAGE, img)])),
        NodeParams::Clamp {
            mode,
            value,
            min,
            max,
        } => Ok(
            crate::math_ops::apply_clamp(req, *mode, *value, *min, *max)
                .map(|img| vec![(SocketKey::IMAGE, img)]),
        ),
        NodeParams::Tile {
            size_mode,
            columns,
            rows,
            mirror_x,
            mirror_y,
            offset_x,
            offset_y,
        } => {
            let src = require(req, SocketKey::IMAGE)?;
            let full_src = req
                .tile_full_src
                .unwrap_or((src.width.max(1), src.height.max(1)));
            let target = req.tile_target.unwrap_or_else(|| {
                duckx_core::tile_output_size(src.width, src.height, *columns, *rows, *size_mode)
                    .unwrap_or((src.width.max(1), src.height.max(1)))
            });
            crate::tile::apply_tile(
                src,
                crate::tile::TileArgs {
                    size_mode: *size_mode,
                    columns: *columns,
                    rows: *rows,
                    mirror_x: *mirror_x,
                    mirror_y: *mirror_y,
                    offset_x: *offset_x,
                    offset_y: *offset_y,
                },
                full_src,
                target,
                req.cancel,
            )
            .map(|image| image.map(|img| vec![(SocketKey::IMAGE, img)]))
        }
        other => Err(format!(
            "{} is not an image processor",
            other.kind().default_title()
        )),
    }
}

fn require<'a>(req: &'a PixelRequest<'_>, key: SocketKey) -> Result<&'a DecodedImage, String> {
    req.images
        .get(&key)
        .map(|img| img.as_ref())
        .ok_or_else(|| "No image connected".to_string())
}

fn first_size(images: &HashMap<SocketKey, ArcImage>, keys: &[SocketKey]) -> (u32, u32) {
    for key in keys {
        if let Some(img) = images.get(key) {
            return (img.width.max(1), img.height.max(1));
        }
    }
    (1, 1)
}

fn solid_rgba(px: [u8; 4], w: u32, h: u32, cancel: &AtomicBool) -> Option<DecodedImage> {
    let w = w.max(1);
    let h = h.max(1);
    let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
    let mut y = 0u32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        let start = y as usize * w as usize * 4;
        let end = y_end as usize * w as usize * 4;
        for chunk in rgba[start..end].chunks_exact_mut(4) {
            chunk.copy_from_slice(&px);
        }
        y = y_end;
    }
    Some(DecodedImage {
        width: w,
        height: h,
        rgba: std::sync::Arc::<[u8]>::from(rgba),
        extra_channels: Vec::new(),
    })
}

fn gradient_rgba(
    gradient: &BlankGradient,
    w: u32,
    h: u32,
    cancel: &AtomicBool,
) -> Option<DecodedImage> {
    let w = w.max(1);
    let h = h.max(1);
    let axis = BlankGradientAxis::new(w, h, gradient.angle);
    let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
    let mut y = 0u32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        for row in y..y_end {
            let row_start = row as usize * w as usize * 4;
            for x in 0..w {
                let px = gradient.sample(axis.t(x, row));
                let i = row_start + x as usize * 4;
                rgba[i..i + 4].copy_from_slice(&px);
            }
        }
        y = y_end;
    }
    Some(DecodedImage {
        width: w,
        height: h,
        rgba: std::sync::Arc::<[u8]>::from(rgba),
        extra_channels: Vec::new(),
    })
}

fn clone_image(src: &DecodedImage) -> DecodedImage {
    DecodedImage {
        width: src.width,
        height: src.height,
        rgba: std::sync::Arc::clone(&src.rgba),
        extra_channels: src.extra_channels.clone(),
    }
}

fn map_pixels(
    src: &DecodedImage,
    cancel: &AtomicBool,
    mut f: impl FnMut([u8; 4]) -> [u8; 4],
) -> Option<DecodedImage> {
    let w = src.width;
    let h = src.height;
    let mut dst = vec![0u8; src.rgba.len()];
    let mut y = 0u32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        let start = y as usize * w as usize * 4;
        let end = y_end as usize * w as usize * 4;
        for (s, d) in src.rgba[start..end]
            .chunks_exact(4)
            .zip(dst[start..end].chunks_exact_mut(4))
        {
            let px = f([s[0], s[1], s[2], s[3]]);
            d.copy_from_slice(&px);
        }
        y = y_end;
    }
    Some(DecodedImage {
        width: w,
        height: h,
        rgba: std::sync::Arc::<[u8]>::from(dst),
        extra_channels: src.extra_channels.clone(),
    })
}

fn separate_channels(
    src: &DecodedImage,
    custom_channels: &[String],
    cancel: &AtomicBool,
) -> Option<Vec<(SocketKey, DecodedImage)>> {
    let mut r = vec![0u8; src.rgba.len()];
    let mut g = vec![0u8; src.rgba.len()];
    let mut b = vec![0u8; src.rgba.len()];
    let mut a = vec![0u8; src.rgba.len()];
    let w = src.width;
    let h = src.height;
    let mut y = 0u32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        let start = y as usize * w as usize * 4;
        let end = y_end as usize * w as usize * 4;
        for (idx, px) in src.rgba[start..end].chunks_exact(4).enumerate() {
            let o = start + idx * 4;
            let alpha = px[3];
            r[o] = px[0];
            r[o + 1] = px[0];
            r[o + 2] = px[0];
            r[o + 3] = alpha;
            g[o] = px[1];
            g[o + 1] = px[1];
            g[o + 2] = px[1];
            g[o + 3] = alpha;
            b[o] = px[2];
            b[o + 1] = px[2];
            b[o + 2] = px[2];
            b[o + 3] = alpha;
            a[o] = alpha;
            a[o + 1] = alpha;
            a[o + 2] = alpha;
            a[o + 3] = 255;
        }
        y = y_end;
    }
    let pack = |buf: Vec<u8>| DecodedImage {
        width: w,
        height: h,
        rgba: std::sync::Arc::<[u8]>::from(buf),
        extra_channels: Vec::new(),
    };
    let count = custom_channels.len().min(MAX_CUSTOM_CHANNELS);
    let mut out = Vec::with_capacity(4 + count);
    out.push((SocketKey::R, pack(r)));
    out.push((SocketKey::G, pack(g)));
    out.push((SocketKey::BL, pack(b)));
    out.push((SocketKey::ALPHA, pack(a)));

    let pixels = (w as usize) * (h as usize);
    for (idx, raw_name) in custom_channels.iter().take(count).enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let target_name = resolved_custom_channel_name(raw_name, idx);
        let found = src
            .extra_channels
            .iter()
            .find(|ch| ch.name.trim().eq_ignore_ascii_case(&target_name))
            .or_else(|| src.extra_channels.get(idx));
        let mut buf = vec![0u8; pixels * 4];
        if let Some(ch) = found {
            for (i, px) in buf.chunks_exact_mut(4).enumerate() {
                let v = ch.data.get(i).copied().unwrap_or(0);
                px[0] = v;
                px[1] = v;
                px[2] = v;
                px[3] = 255;
            }
        } else {
            for px in buf.chunks_exact_mut(4) {
                px[3] = 255;
            }
        }
        out.push((SocketKey::CUSTOM_CHANNELS[idx], pack(buf)));
    }
    Some(out)
}

fn combine_channels(req: &PixelRequest<'_>, custom_channels: &[String]) -> Option<DecodedImage> {
    let (w, h) = planned_output_size(
        req.params,
        req.images,
        None,
        None,
        req.rgb_size,
        req.color_size,
        req.blank_size,
        req.pixel_scale,
    );
    let rgb = resized_channel(req, SocketKey::RGB, w, h)?;
    let r = resized_channel(req, SocketKey::R, w, h)?;
    let g = resized_channel(req, SocketKey::G, w, h)?;
    let b = resized_channel(req, SocketKey::BL, w, h)?;
    let a = resized_channel(req, SocketKey::ALPHA, w, h)?;

    let count = custom_channels.len().min(MAX_CUSTOM_CHANNELS);
    let mut wired_customs = Vec::with_capacity(count);
    for &key in &SocketKey::CUSTOM_CHANNELS[..count] {
        wired_customs.push(resized_channel(req, key, w, h)?);
    }

    if req.cancel.load(Ordering::Relaxed) {
        return None;
    }
    let pixels = (w as usize) * (h as usize);
    let mut dst = vec![0u8; pixels * 4];
    let fallback_alpha = rgb
        .as_ref()
        .or(r.as_ref())
        .or(g.as_ref())
        .or(b.as_ref())
        .map(|img| img.rgba.as_ref());
    for (i, px) in dst.chunks_exact_mut(4).enumerate() {
        let o = i * 4;
        px[0] = if let Some(img) = r.as_ref() {
            intensity(&img.rgba[o..o + 4])
        } else if let Some(base) = rgb.as_ref() {
            base.rgba[o]
        } else {
            0
        };
        px[1] = if let Some(img) = g.as_ref() {
            intensity(&img.rgba[o..o + 4])
        } else if let Some(base) = rgb.as_ref() {
            base.rgba[o + 1]
        } else {
            0
        };
        px[2] = if let Some(img) = b.as_ref() {
            intensity(&img.rgba[o..o + 4])
        } else if let Some(base) = rgb.as_ref() {
            base.rgba[o + 2]
        } else {
            0
        };
        px[3] = if let Some(img) = a.as_ref() {
            intensity(&img.rgba[o..o + 4])
        } else if let Some(buf) = fallback_alpha {
            buf[o + 3]
        } else {
            255
        };
    }

    let mut extra_channels = Vec::with_capacity(count);
    for (idx, raw_name) in custom_channels.iter().take(count).enumerate() {
        let name = resolved_custom_channel_name(raw_name, idx);
        let data: Vec<u8> = if let Some(img) = wired_customs[idx].as_ref() {
            (0..pixels)
                .map(|i| {
                    let o = i * 4;
                    intensity(&img.rgba[o..o + 4])
                })
                .collect()
        } else if let Some(base) = rgb.as_ref()
            && let Some(inherited) = base
                .extra_channels
                .iter()
                .find(|ch| ch.name.trim().eq_ignore_ascii_case(&name))
                .or_else(|| base.extra_channels.get(idx))
        {
            let mut buf = inherited.data.to_vec();
            buf.resize(pixels, 0);
            buf
        } else {
            vec![0u8; pixels]
        };
        extra_channels.push(ExtraChannel {
            name,
            data: std::sync::Arc::<[u8]>::from(data),
        });
    }

    Some(DecodedImage {
        width: w,
        height: h,
        rgba: std::sync::Arc::<[u8]>::from(dst),
        extra_channels,
    })
}

fn resized_channel(
    req: &PixelRequest<'_>,
    key: SocketKey,
    w: u32,
    h: u32,
) -> Option<Option<DecodedImage>> {
    let Some(src) = req.images.get(&key) else {
        return Some(None);
    };
    if src.width == w && src.height == h {
        return Some(Some(clone_image(src)));
    }
    resize_image(src, w, h, ResizeFilter::Lanczos3, req.cancel).map(Some)
}

fn intensity(px: &[u8]) -> u8 {
    if px[0] == px[1] && px[1] == px[2] {
        px[0]
    } else {
        luma(px[0], px[1], px[2])
    }
}

fn luma(r: u8, g: u8, b: u8) -> u8 {
    (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32)
        .round()
        .clamp(0.0, 255.0) as u8
}

fn apply_hsl(
    src: &DecodedImage,
    hue: f32,
    saturation: f32,
    lightness: f32,
    cancel: &AtomicBool,
) -> Option<DecodedImage> {
    if hue.abs() <= 1e-4 && saturation.abs() <= 1e-4 && lightness.abs() <= 1e-4 {
        return Some(clone_image(src));
    }
    let hue_turns = hue / 360.0;
    map_pixels(src, cancel, |px| {
        let (h, s, l) = rgb_to_hsl(px[0], px[1], px[2]);
        let h = (h + hue_turns).rem_euclid(1.0);
        let s = if saturation >= 0.0 {
            s + (1.0 - s) * (saturation / 100.0)
        } else {
            s * (1.0 + saturation / 100.0)
        };
        let l = if lightness >= 0.0 {
            l + (1.0 - l) * (lightness / 100.0)
        } else {
            l * (1.0 + lightness / 100.0)
        };
        let (r, g, b) = hsl_to_rgb(h, s.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
        [r, g, b, px[3]]
    })
}

fn apply_color_ramp(
    src: &DecodedImage,
    ramp: &ColorRampParams,
    cancel: &AtomicBool,
) -> Option<Vec<(SocketKey, DecodedImage)>> {
    let w = src.width;
    let h = src.height;
    let stride = w as usize * 4;
    let mut color_rgba = vec![0u8; src.rgba.len()];
    let mut alpha_rgba = vec![0u8; src.rgba.len()];
    let mut y = 0u32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        for row in y..y_end {
            let start = row as usize * stride;
            let end = start + stride;
            let src_row = &src.rgba[start..end];
            let dst_c = &mut color_rgba[start..end];
            let dst_a = &mut alpha_rgba[start..end];
            for ((sp, cp), ap) in src_row
                .chunks_exact(4)
                .zip(dst_c.chunks_exact_mut(4))
                .zip(dst_a.chunks_exact_mut(4))
            {
                let t = (0.2126 * sp[0] as f32 + 0.7152 * sp[1] as f32 + 0.0722 * sp[2] as f32)
                    / 255.0;
                let out = ramp.evaluate_rgba8(t);
                cp.copy_from_slice(&out);
                let a = out[3];
                ap[0] = a;
                ap[1] = a;
                ap[2] = a;
                ap[3] = 255;
            }
        }
        y = y_end;
    }
    Some(vec![
        (
            SocketKey::IMAGE,
            DecodedImage {
                width: w,
                height: h,
                rgba: color_rgba.into(),
                extra_channels: src.extra_channels.clone(),
            },
        ),
        (
            SocketKey::ALPHA,
            DecodedImage {
                width: w,
                height: h,
                rgba: alpha_rgba.into(),
                extra_channels: Vec::new(),
            },
        ),
    ])
}

fn apply_threshold(
    src: &DecodedImage,
    threshold: f32,
    cancel: &AtomicBool,
) -> Option<DecodedImage> {
    let cutoff = threshold.clamp(0.0, 255.0);
    map_pixels(src, cancel, |px| {
        let y = 0.2126 * px[0] as f32 + 0.7152 * px[1] as f32 + 0.0722 * px[2] as f32;
        let v = if y >= cutoff { 255 } else { 0 };
        [v, v, v, px[3]]
    })
}

struct ChromaKeyArgs {
    key_rgb: [f32; 3],
    similarity: f32,
    smoothness: f32,
    spill: f32,
    clip_black: f32,
    clip_white: f32,
    choke_px: f32,
    feather_px: f32,
    invert_matte: bool,
}

#[inline]
fn rgb_to_ycbcr_bt709(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let cb = -0.114_572_11 * r - 0.385_427_9 * g + 0.5 * b;
    let cr = 0.5 * r - 0.454_152_9 * g - 0.045_847_09 * b;
    (y, cb, cr)
}

#[inline]
fn ycbcr_bt709_to_rgb(y: f32, cb: f32, cr: f32) -> (f32, f32, f32) {
    let r = (y + 1.5748 * cr).clamp(0.0, 1.0);
    let g = (y - 0.18732427 * cb - 0.46812427 * cr).clamp(0.0, 1.0);
    let b = (y + 1.8556 * cb).clamp(0.0, 1.0);
    (r, g, b)
}

fn morph_matte_separable(
    matte: &[f32],
    w: usize,
    h: usize,
    radius: i32,
    erode: bool,
    cancel: &AtomicBool,
) -> Option<Vec<f32>> {
    if radius <= 0 || w == 0 || h == 0 {
        return Some(matte.to_vec());
    }
    let mut tmp = vec![0.0f32; w * h];
    for y in 0..h {
        if y % STRIP_ROWS as usize == 0 && cancel.load(Ordering::Relaxed) {
            return None;
        }
        let row = y * w;
        for x in 0..w {
            let x0 = (x as i32 - radius).max(0) as usize;
            let x1 = (x as i32 + radius).min(w as i32 - 1) as usize;
            let mut acc = matte[row + x0];
            if erode {
                for sx in (x0 + 1)..=x1 {
                    acc = acc.min(matte[row + sx]);
                }
            } else {
                for sx in (x0 + 1)..=x1 {
                    acc = acc.max(matte[row + sx]);
                }
            }
            tmp[row + x] = acc;
        }
    }
    let mut out = vec![0.0f32; w * h];
    for y in 0..h {
        if y % STRIP_ROWS as usize == 0 && cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y0 = (y as i32 - radius).max(0) as usize;
        let y1 = (y as i32 + radius).min(h as i32 - 1) as usize;
        let row = y * w;
        for x in 0..w {
            let mut acc = tmp[y0 * w + x];
            if erode {
                for sy in (y0 + 1)..=y1 {
                    acc = acc.min(tmp[sy * w + x]);
                }
            } else {
                for sy in (y0 + 1)..=y1 {
                    acc = acc.max(tmp[sy * w + x]);
                }
            }
            out[row + x] = acc;
        }
    }
    Some(out)
}

fn blur_matte_gaussian(
    matte: &[f32],
    w: usize,
    h: usize,
    feather_px: f32,
    cancel: &AtomicBool,
) -> Option<Vec<f32>> {
    let radius = feather_px.ceil().clamp(1.0, 32.0) as i32;
    let sigma = (feather_px * 0.5).max(0.35);
    let mut kernel = Vec::with_capacity((radius * 2 + 1) as usize);
    let mut sum = 0.0f32;
    for i in -radius..=radius {
        let x = i as f32;
        let weight = (-x * x / (2.0 * sigma * sigma)).exp();
        kernel.push(weight);
        sum += weight;
    }
    if sum > 0.0 {
        for weight in &mut kernel {
            *weight /= sum;
        }
    }

    let mut tmp = vec![0.0f32; w * h];
    for y in 0..h {
        if y % STRIP_ROWS as usize == 0 && cancel.load(Ordering::Relaxed) {
            return None;
        }
        let row = y * w;
        for x in 0..w {
            let mut acc = 0.0f32;
            for (k, &weight) in kernel.iter().enumerate() {
                let sx = (x as i32 + k as i32 - radius).clamp(0, w as i32 - 1) as usize;
                acc += matte[row + sx] * weight;
            }
            tmp[row + x] = acc;
        }
    }

    let mut out = vec![0.0f32; w * h];
    for y in 0..h {
        if y % STRIP_ROWS as usize == 0 && cancel.load(Ordering::Relaxed) {
            return None;
        }
        let row = y * w;
        for x in 0..w {
            let mut acc = 0.0f32;
            for (k, &weight) in kernel.iter().enumerate() {
                let sy = (y as i32 + k as i32 - radius).clamp(0, h as i32 - 1) as usize;
                acc += tmp[sy * w + x] * weight;
            }
            out[row + x] = acc.clamp(0.0, 1.0);
        }
    }
    Some(out)
}

fn apply_chroma_key(
    src: &DecodedImage,
    args: ChromaKeyArgs,
    cancel: &AtomicBool,
) -> Option<Vec<(SocketKey, DecodedImage)>> {
    let w = src.width.max(1);
    let h = src.height.max(1);
    let wu = w as usize;
    let hu = h as usize;
    let pixels = wu * hu;
    if src.rgba.len() < pixels * 4 {
        return None;
    }

    let (key_y, key_cb, key_cr) = rgb_to_ycbcr_bt709(
        (args.key_rgb[0] / 255.0).clamp(0.0, 1.0),
        (args.key_rgb[1] / 255.0).clamp(0.0, 1.0),
        (args.key_rgb[2] / 255.0).clamp(0.0, 1.0),
    );
    let key_chroma = key_cb.hypot(key_cr);
    // Achromatic keys (black/gray/white) lack chroma separation, so smoothly blend in luma distance.
    let luma_weight = (1.0 - key_chroma / 0.05).clamp(0.0, 1.0);
    let sim = (args.similarity / 100.0).clamp(0.0, 1.0) * 0.6;
    let smo = (args.smoothness / 100.0).clamp(0.0, 1.0) * 0.5;
    let cb_lo = (args.clip_black / 100.0).clamp(0.0, 1.0);
    let cw_hi = (args.clip_white / 100.0).clamp(0.0, 1.0);
    let apply_clip = cb_lo > 0.0 || cw_hi < 1.0;

    let mut matte = vec![0.0f32; pixels];
    let mut y = 0u32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        for row in y..y_end {
            let row_px = row as usize * wu;
            for x in 0..wu {
                let idx = row_px + x;
                let o = idx * 4;
                let r = src.rgba[o] as f32 / 255.0;
                let g = src.rgba[o + 1] as f32 / 255.0;
                let b = src.rgba[o + 2] as f32 / 255.0;
                let (py, cb, cr) = rgb_to_ycbcr_bt709(r, g, b);
                let dist_cbcr = (cb - key_cb).hypot(cr - key_cr);
                let dist = if luma_weight > 0.0 {
                    dist_cbcr.hypot((py - key_y) * luma_weight)
                } else {
                    dist_cbcr
                };
                let mut m = if smo <= 1e-5 {
                    if dist <= sim { 0.0 } else { 1.0 }
                } else {
                    let t = ((dist - sim) / smo).clamp(0.0, 1.0);
                    t * t * (3.0 - 2.0 * t)
                };
                if apply_clip {
                    m = if cw_hi <= cb_lo + 1e-5 {
                        if m >= cw_hi { 1.0 } else { 0.0 }
                    } else {
                        ((m - cb_lo) / (cw_hi - cb_lo)).clamp(0.0, 1.0)
                    };
                }
                matte[idx] = m;
            }
        }
        y = y_end;
    }

    let choke_px = args.choke_px.clamp(-16.0, 16.0);
    if choke_px.abs() >= 0.25 {
        let erode = choke_px > 0.0;
        let abs_c = choke_px.abs();
        let r_lo = abs_c.floor() as i32;
        let r_hi = abs_c.ceil() as i32;
        let frac = abs_c - r_lo as f32;
        let hi_buf = morph_matte_separable(&matte, wu, hu, r_hi, erode, cancel)?;
        if frac > 1e-4 && r_hi != r_lo {
            let lo_buf = if r_lo > 0 {
                morph_matte_separable(&matte, wu, hu, r_lo, erode, cancel)?
            } else {
                matte
            };
            matte = lo_buf
                .into_iter()
                .zip(hi_buf)
                .map(|(lo, hi)| lo + (hi - lo) * frac)
                .collect();
        } else {
            matte = hi_buf;
        }
    }

    let feather_px = args.feather_px.clamp(0.0, 32.0);
    if feather_px >= 0.25 {
        matte = blur_matte_gaussian(&matte, wu, hu, feather_px, cancel)?;
    }

    let despill_amt = if args.invert_matte {
        0.0
    } else {
        (args.spill / 100.0).clamp(0.0, 1.0)
    };
    let despill_dir = (despill_amt > 1e-4 && key_chroma > 0.04)
        .then(|| (key_cb / key_chroma, key_cr / key_chroma));

    let mut rgba_out = vec![0u8; pixels * 4];
    let mut bw_out = vec![0u8; pixels * 4];
    let mut y = 0u32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        for row in y..y_end {
            let row_px = row as usize * wu;
            for x in 0..wu {
                let idx = row_px + x;
                let o = idx * 4;
                let m = if args.invert_matte {
                    1.0 - matte[idx]
                } else {
                    matte[idx]
                }
                .clamp(0.0, 1.0);
                let src_a = src.rgba[o + 3] as f32 / 255.0;
                let out_a = ((src_a * m) * 255.0).round().clamp(0.0, 255.0) as u8;

                let (out_r, out_g, out_b) = if let Some((ux, uy)) = despill_dir {
                    let r = src.rgba[o] as f32 / 255.0;
                    let g = src.rgba[o + 1] as f32 / 255.0;
                    let b = src.rgba[o + 2] as f32 / 255.0;
                    let (py, cb, cr) = rgb_to_ycbcr_bt709(r, g, b);
                    let proj = cb * ux + cr * uy;
                    if proj > 0.0 {
                        let new_cb = cb - proj * despill_amt * ux;
                        let new_cr = cr - proj * despill_amt * uy;
                        let (nr, ng, nb) = ycbcr_bt709_to_rgb(py, new_cb, new_cr);
                        (
                            (nr * 255.0).round().clamp(0.0, 255.0) as u8,
                            (ng * 255.0).round().clamp(0.0, 255.0) as u8,
                            (nb * 255.0).round().clamp(0.0, 255.0) as u8,
                        )
                    } else {
                        (src.rgba[o], src.rgba[o + 1], src.rgba[o + 2])
                    }
                } else {
                    (src.rgba[o], src.rgba[o + 1], src.rgba[o + 2])
                };

                rgba_out[o] = out_r;
                rgba_out[o + 1] = out_g;
                rgba_out[o + 2] = out_b;
                rgba_out[o + 3] = out_a;

                bw_out[o] = out_a;
                bw_out[o + 1] = out_a;
                bw_out[o + 2] = out_a;
                bw_out[o + 3] = 255;
            }
        }
        y = y_end;
    }

    Some(vec![
        (
            SocketKey::IMAGE,
            DecodedImage {
                width: w,
                height: h,
                rgba: std::sync::Arc::<[u8]>::from(rgba_out),
                extra_channels: src.extra_channels.clone(),
            },
        ),
        (
            SocketKey::BW,
            DecodedImage {
                width: w,
                height: h,
                rgba: std::sync::Arc::<[u8]>::from(bw_out),
                extra_channels: Vec::new(),
            },
        ),
    ])
}

fn apply_filter(
    src: &DecodedImage,
    filter: FilterMode,
    radius: f32,
    cancel: &AtomicBool,
) -> Option<DecodedImage> {
    match filter {
        FilterMode::GaussianBlur => blur_separable(src, radius, true, cancel),
        FilterMode::BoxBlur => blur_separable(src, radius, false, cancel),
        FilterMode::Sharpen => {
            if radius < 0.5 {
                convolve_rgb(src, &SHARPEN_3, 0.0, false, cancel)
            } else {
                let blurred = blur_separable(src, radius, true, cancel)?;
                unsharp(src, &blurred, cancel)
            }
        }
        FilterMode::Emboss => convolve_rgb(src, &EMBOSS_3, 128.0, false, cancel),
        FilterMode::Sobel => sobel_luma(src, cancel),
        FilterMode::Laplace => convolve_rgb(src, &LAPLACE_3, 0.0, true, cancel),
        FilterMode::EdgeDetect => convolve_rgb(src, &EDGE_3, 0.0, true, cancel),
        FilterMode::HighPass => high_pass_rgb(src, radius, cancel),
        FilterMode::Maximum => morph_disk_rgb(src, radius, true, cancel),
        FilterMode::Minimum => morph_disk_rgb(src, radius, false, cancel),
    }
}

fn high_pass_rgb(src: &DecodedImage, radius: f32, cancel: &AtomicBool) -> Option<DecodedImage> {
    let blurred = blur_separable(src, radius.max(0.5), true, cancel)?;
    let mut dst = vec![0u8; src.rgba.len()];
    let w = src.width;
    let h = src.height;
    let mut y = 0u32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        let start = (y as usize) * (w as usize) * 4;
        let end = (y_end as usize) * (w as usize) * 4;
        for ((s, b), d) in src.rgba[start..end]
            .chunks_exact(4)
            .zip(blurred.rgba[start..end].chunks_exact(4))
            .zip(dst[start..end].chunks_exact_mut(4))
        {
            d[0] = (128.0 + s[0] as f32 - b[0] as f32).round().clamp(0.0, 255.0) as u8;
            d[1] = (128.0 + s[1] as f32 - b[1] as f32).round().clamp(0.0, 255.0) as u8;
            d[2] = (128.0 + s[2] as f32 - b[2] as f32).round().clamp(0.0, 255.0) as u8;
            d[3] = s[3];
        }
        y = y_end;
    }
    Some(DecodedImage {
        width: w,
        height: h,
        rgba: std::sync::Arc::from(dst),
        extra_channels: src.extra_channels.clone(),
    })
}

fn morph_disk_rgb(
    src: &DecodedImage,
    radius: f32,
    is_max: bool,
    cancel: &AtomicBool,
) -> Option<DecodedImage> {
    let r = radius.round().clamp(0.0, 32.0) as i32;
    if r <= 0 {
        return Some(clone_image(src));
    }
    let r2 = r * r;
    let mut offsets = Vec::new();
    for dy in -r..=r {
        for dx in -r..=r {
            if dx * dx + dy * dy <= r2 {
                offsets.push((dx, dy));
            }
        }
    }
    let w = src.width as i32;
    let h = src.height as i32;
    let mut dst = vec![0u8; src.rgba.len()];
    let mut y = 0i32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS as i32).min(h);
        for row in y..y_end {
            for x in 0..w {
                let mut acc = if is_max { [0u8; 3] } else { [255u8; 3] };
                for &(dx, dy) in &offsets {
                    let sx = (x + dx).clamp(0, w - 1) as usize;
                    let sy = (row + dy).clamp(0, h - 1) as usize;
                    let idx = (sy * w as usize + sx) * 4;
                    if is_max {
                        acc[0] = acc[0].max(src.rgba[idx]);
                        acc[1] = acc[1].max(src.rgba[idx + 1]);
                        acc[2] = acc[2].max(src.rgba[idx + 2]);
                    } else {
                        acc[0] = acc[0].min(src.rgba[idx]);
                        acc[1] = acc[1].min(src.rgba[idx + 1]);
                        acc[2] = acc[2].min(src.rgba[idx + 2]);
                    }
                }
                let out_i = (row as usize * w as usize + x as usize) * 4;
                dst[out_i] = acc[0];
                dst[out_i + 1] = acc[1];
                dst[out_i + 2] = acc[2];
                dst[out_i + 3] = src.rgba[out_i + 3];
            }
        }
        y = y_end;
    }
    Some(DecodedImage {
        width: src.width,
        height: src.height,
        rgba: std::sync::Arc::from(dst),
        extra_channels: src.extra_channels.clone(),
    })
}

const SHARPEN_3: [f32; 9] = [0.0, -1.0, 0.0, -1.0, 5.0, -1.0, 0.0, -1.0, 0.0];
const EMBOSS_3: [f32; 9] = [-2.0, -1.0, 0.0, -1.0, 1.0, 1.0, 0.0, 1.0, 2.0];
const LAPLACE_3: [f32; 9] = [0.0, 1.0, 0.0, 1.0, -4.0, 1.0, 0.0, 1.0, 0.0];
const EDGE_3: [f32; 9] = [-1.0, -1.0, -1.0, -1.0, 8.0, -1.0, -1.0, -1.0, -1.0];

fn blur_separable(
    src: &DecodedImage,
    radius: f32,
    gaussian: bool,
    cancel: &AtomicBool,
) -> Option<DecodedImage> {
    let radius_px = radius.round().clamp(0.0, 64.0) as i32;
    if radius_px <= 0 {
        return Some(clone_image(src));
    }
    let kernel = if gaussian {
        gaussian_kernel(radius_px)
    } else {
        let n = (radius_px * 2 + 1) as f32;
        vec![1.0 / n; (radius_px * 2 + 1) as usize]
    };
    convolve_separable(src, &kernel, cancel)
}

fn gaussian_kernel(radius: i32) -> Vec<f32> {
    let sigma = (radius as f32 / 2.0).max(0.5);
    let mut kernel = Vec::with_capacity((radius * 2 + 1) as usize);
    let mut sum = 0.0f32;
    for i in -radius..=radius {
        let x = i as f32;
        let w = (-x * x / (2.0 * sigma * sigma)).exp();
        kernel.push(w);
        sum += w;
    }
    if sum > 0.0 {
        for w in &mut kernel {
            *w /= sum;
        }
    }
    kernel
}

fn convolve_separable(
    src: &DecodedImage,
    kernel: &[f32],
    cancel: &AtomicBool,
) -> Option<DecodedImage> {
    let w = src.width as usize;
    let h = src.height as usize;
    if w == 0 || h == 0 || kernel.is_empty() {
        return Some(clone_image(src));
    }
    let r = kernel.len() as i32 / 2;
    let mut tmp = vec![[0.0f32; 4]; w * h];
    for y in 0..h {
        if y % STRIP_ROWS as usize == 0 && cancel.load(Ordering::Relaxed) {
            return None;
        }
        for x in 0..w {
            let mut acc = [0.0f32; 4];
            for (k, &weight) in kernel.iter().enumerate() {
                let sx = (x as i32 + k as i32 - r).clamp(0, w as i32 - 1) as usize;
                let i = (y * w + sx) * 4;
                let a = src.rgba[i + 3] as f32 / 255.0;
                acc[0] += src.rgba[i] as f32 * a * weight;
                acc[1] += src.rgba[i + 1] as f32 * a * weight;
                acc[2] += src.rgba[i + 2] as f32 * a * weight;
                acc[3] += a * weight;
            }
            tmp[y * w + x] = acc;
        }
    }
    let mut dst = vec![0u8; src.rgba.len()];
    for y in 0..h {
        if y % STRIP_ROWS as usize == 0 && cancel.load(Ordering::Relaxed) {
            return None;
        }
        for x in 0..w {
            let mut acc = [0.0f32; 4];
            for (k, &weight) in kernel.iter().enumerate() {
                let sy = (y as i32 + k as i32 - r).clamp(0, h as i32 - 1) as usize;
                let px = tmp[sy * w + x];
                for c in 0..4 {
                    acc[c] += px[c] * weight;
                }
            }
            let o = (y * w + x) * 4;
            if acc[3] <= 1.0 / 512.0 {
                dst[o..o + 4].copy_from_slice(&[0, 0, 0, 0]);
            } else {
                let inv_a = 1.0 / acc[3];
                dst[o] = (acc[0] * inv_a).round().clamp(0.0, 255.0) as u8;
                dst[o + 1] = (acc[1] * inv_a).round().clamp(0.0, 255.0) as u8;
                dst[o + 2] = (acc[2] * inv_a).round().clamp(0.0, 255.0) as u8;
                dst[o + 3] = (acc[3] * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    Some(DecodedImage {
        width: src.width,
        height: src.height,
        rgba: std::sync::Arc::<[u8]>::from(dst),
        extra_channels: src.extra_channels.clone(),
    })
}

fn unsharp(
    src: &DecodedImage,
    blurred: &DecodedImage,
    cancel: &AtomicBool,
) -> Option<DecodedImage> {
    let w = src.width;
    let h = src.height;
    let mut dst = vec![0u8; src.rgba.len()];
    let mut y = 0u32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        let start = y as usize * w as usize * 4;
        let end = y_end as usize * w as usize * 4;
        for (idx, (s, b)) in src.rgba[start..end]
            .chunks_exact(4)
            .zip(blurred.rgba[start..end].chunks_exact(4))
            .enumerate()
        {
            let o = start + idx * 4;
            if s[3] == 0 {
                dst[o..o + 4].copy_from_slice(&[0, 0, 0, 0]);
            } else {
                for c in 0..3 {
                    let v = s[c] as f32 + (s[c] as f32 - b[c] as f32);
                    dst[o + c] = v.round().clamp(0.0, 255.0) as u8;
                }
                dst[o + 3] = s[3];
            }
        }
        y = y_end;
    }
    Some(DecodedImage {
        width: w,
        height: h,
        rgba: std::sync::Arc::<[u8]>::from(dst),
        extra_channels: src.extra_channels.clone(),
    })
}

fn convolve_rgb(
    src: &DecodedImage,
    kernel: &[f32; 9],
    bias: f32,
    gray: bool,
    cancel: &AtomicBool,
) -> Option<DecodedImage> {
    let w = src.width as i32;
    let h = src.height as i32;
    let mut dst = vec![0u8; src.rgba.len()];
    for y in 0..h {
        if y % STRIP_ROWS as i32 == 0 && cancel.load(Ordering::Relaxed) {
            return None;
        }
        for x in 0..w {
            let mut acc = [0.0f32; 3];
            let mut luma_acc = 0.0f32;
            for ky in 0..3 {
                for kx in 0..3 {
                    let weight = kernel[ky * 3 + kx];
                    let px = sample(src, w, h, x + kx as i32 - 1, y + ky as i32 - 1);
                    if gray {
                        luma_acc += (0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2]) * weight;
                    } else {
                        for c in 0..3 {
                            acc[c] += px[c] * weight;
                        }
                    }
                }
            }
            let o = ((y as usize) * (w as usize) + x as usize) * 4;
            if gray {
                let v = luma_acc.abs().round().clamp(0.0, 255.0) as u8;
                dst[o] = v;
                dst[o + 1] = v;
                dst[o + 2] = v;
            } else {
                for c in 0..3 {
                    dst[o + c] = (acc[c] + bias).round().clamp(0.0, 255.0) as u8;
                }
            }
            dst[o + 3] = src.rgba[o + 3];
        }
    }
    Some(DecodedImage {
        width: src.width,
        height: src.height,
        rgba: std::sync::Arc::<[u8]>::from(dst),
        extra_channels: src.extra_channels.clone(),
    })
}

fn sobel_luma(src: &DecodedImage, cancel: &AtomicBool) -> Option<DecodedImage> {
    const GX: [f32; 9] = [-1.0, 0.0, 1.0, -2.0, 0.0, 2.0, -1.0, 0.0, 1.0];
    const GY: [f32; 9] = [-1.0, -2.0, -1.0, 0.0, 0.0, 0.0, 1.0, 2.0, 1.0];
    let w = src.width as i32;
    let h = src.height as i32;
    let mut dst = vec![0u8; src.rgba.len()];
    for y in 0..h {
        if y % STRIP_ROWS as i32 == 0 && cancel.load(Ordering::Relaxed) {
            return None;
        }
        for x in 0..w {
            let mut gx = 0.0f32;
            let mut gy = 0.0f32;
            for ky in 0..3 {
                for kx in 0..3 {
                    let px = sample(src, w, h, x + kx as i32 - 1, y + ky as i32 - 1);
                    let yv = 0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2];
                    let idx = ky * 3 + kx;
                    gx += yv * GX[idx];
                    gy += yv * GY[idx];
                }
            }
            let mag = gx.hypot(gy).round().clamp(0.0, 255.0) as u8;
            let o = ((y as usize) * (w as usize) + x as usize) * 4;
            dst[o] = mag;
            dst[o + 1] = mag;
            dst[o + 2] = mag;
            dst[o + 3] = src.rgba[o + 3];
        }
    }
    Some(DecodedImage {
        width: src.width,
        height: src.height,
        rgba: std::sync::Arc::<[u8]>::from(dst),
        extra_channels: src.extra_channels.clone(),
    })
}

fn sample(src: &DecodedImage, w: i32, h: i32, x: i32, y: i32) -> [f32; 3] {
    let x = x.clamp(0, w - 1) as usize;
    let y = y.clamp(0, h - 1) as usize;
    let i = (y * w as usize + x) * 4;
    [
        src.rgba[i] as f32,
        src.rgba[i + 1] as f32,
        src.rgba[i + 2] as f32,
    ]
}

pub(crate) fn resize_image(
    src: &DecodedImage,
    w: u32,
    h: u32,
    filter: ResizeFilter,
    cancel: &AtomicBool,
) -> Option<DecodedImage> {
    let w = w.clamp(1, 16384);
    let h = h.clamp(1, 16384);
    if src.width == w && src.height == h {
        return Some(clone_image(src));
    }
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let ft = filter_type(filter);
    let Some(out) =
        crate::alpha::resize_rgba_premultiplied(&src.rgba, src.width, src.height, w, h, ft)
    else {
        return Some(clone_image(src));
    };
    let mut extra_channels = Vec::with_capacity(src.extra_channels.len());
    for ch in &src.extra_channels {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let plane = if let Some(gray) = GrayImage::from_raw(src.width, src.height, ch.data.to_vec())
        {
            imageops::resize(&gray, w, h, ft).into_raw()
        } else {
            vec![0u8; (w as usize) * (h as usize)]
        };
        extra_channels.push(ExtraChannel {
            name: ch.name.clone(),
            data: std::sync::Arc::<[u8]>::from(plane),
        });
    }
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    Some(DecodedImage {
        width: w,
        height: h,
        rgba: std::sync::Arc::<[u8]>::from(out),
        extra_channels,
    })
}

fn filter_type(filter: ResizeFilter) -> FilterType {
    match filter {
        ResizeFilter::Nearest => FilterType::Nearest,
        ResizeFilter::Triangle => FilterType::Triangle,
        ResizeFilter::CatmullRom => FilterType::CatmullRom,
        ResizeFilter::Gaussian => FilterType::Gaussian,
        ResizeFilter::Lanczos3 => FilterType::Lanczos3,
    }
}

fn blend_layers(
    req: &PixelRequest<'_>,
    layers: &[BlendLayer],
) -> Result<Option<DecodedImage>, String> {
    let mut acc: Option<DecodedImage> = None;
    for (idx, layer) in layers.iter().take(MAX_BLEND_LAYERS).enumerate() {
        if req.cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        if !layer.visible {
            continue;
        }
        let Some(top) = req.images.get(&SocketKey::BLEND_LAYER_IMAGES[idx]) else {
            continue;
        };
        let mask = req.images.get(&SocketKey::BLEND_LAYER_OPACITIES[idx]);
        acc = match acc {
            None => {
                if mask.is_none() && (layer.opacity - 100.0).abs() <= 1e-4 {
                    Some(clone_image(top))
                } else {
                    let w = top.width.max(1);
                    let h = top.height.max(1);
                    let transparent = DecodedImage {
                        width: w,
                        height: h,
                        rgba: std::sync::Arc::<[u8]>::from(vec![
                            0u8;
                            (w as usize) * (h as usize) * 4
                        ]),
                        extra_channels: top.extra_channels.clone(),
                    };
                    let base_mode = if layer.mode == BlendMode::Dissolve {
                        BlendMode::Dissolve
                    } else {
                        BlendMode::Normal
                    };
                    let next = if let Some(mask) = mask {
                        paint_masked(&transparent, top, mask, req.cancel, |x, y, b, t, cov| {
                            crate::blend::blend_pixel(base_mode, x, y, b, t, cov)
                        })
                    } else {
                        composite(&transparent, top, base_mode, layer.opacity, req.cancel)
                    };
                    match next {
                        Some(img) => Some(img),
                        None => return Ok(None),
                    }
                }
            }
            Some(base) => {
                let next = if let Some(mask) = mask {
                    paint_masked(&base, top, mask, req.cancel, |x, y, base_px, top_px, t| {
                        crate::blend::blend_pixel(layer.mode, x, y, base_px, top_px, t)
                    })
                } else if base.width == top.width && base.height == top.height {
                    composite(&base, top, layer.mode, layer.opacity, req.cancel)
                } else {
                    blend_on_canvas(&base, top, layer.mode, layer.opacity, req.cancel)
                };
                match next {
                    Some(img) => Some(img),
                    None => return Ok(None),
                }
            }
        };
    }
    acc.map(Some)
        .ok_or_else(|| "No image connected".to_string())
}

fn mix_pair(req: &PixelRequest<'_>, factor: f32) -> Result<Option<DecodedImage>, String> {
    let a = req.images.get(&SocketKey::IMAGE_A);
    let b = req.images.get(&SocketKey::IMAGE_B);
    match (a, b) {
        (None, None) => Err("No image connected".to_string()),
        (Some(a), None) => Ok(Some(clone_image(a))),
        (None, Some(b)) => Ok(Some(clone_image(b))),
        (Some(a), Some(b)) => {
            if let Some(mask) = req.images.get(&SocketKey::FACTOR) {
                return Ok(paint_masked(a, b, mask, req.cancel, |_, _, b, t, cov| {
                    source_over(b, t, cov)
                }));
            }
            let t = (factor / 100.0).clamp(0.0, 1.0);
            if t <= 1e-4 {
                return Ok(Some(clone_image(a)));
            }
            Ok(place_on_canvas(a, b, t, req.cancel))
        }
    }
}

/// Per-pixel coverage of a mask. White is 1, black is 0, and straight alpha
/// scales the result so a transparent pixel contributes nothing. Samples
/// outside the mask are 0, matching a top-left placement on Image A.
fn mask_coverage(mask: &DecodedImage, x: u32, y: u32) -> f32 {
    if x >= mask.width || y >= mask.height {
        return 0.0;
    }
    let i = (y as usize * mask.width as usize + x as usize) * 4;
    let luma = 0.2126 * mask.rgba[i] as f32
        + 0.7152 * mask.rgba[i + 1] as f32
        + 0.0722 * mask.rgba[i + 2] as f32;
    let alpha = mask.rgba[i + 3] as f32;
    (luma * alpha / (255.0 * 255.0)).clamp(0.0, 1.0)
}

/// Paints `top` onto `base` with a per-pixel mask. The stored slider is not
/// applied: a connected image replaces it. Uncovered mask pixels stay `base`.
fn paint_masked(
    base: &DecodedImage,
    top: &DecodedImage,
    mask: &DecodedImage,
    cancel: &AtomicBool,
    blend: impl Fn(u32, u32, [u8; 4], [u8; 4], f32) -> [u8; 4],
) -> Option<DecodedImage> {
    let w = base.width.max(1);
    let h = base.height.max(1);
    let mut dst = vec![0u8; (w as usize) * (h as usize) * 4];
    let bw = top.width;
    let bh = top.height;
    let mut y = 0u32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        for row in y..y_end {
            let row_base = row as usize * w as usize * 4;
            let top_overlaps = row < bh;
            for x in 0..w {
                let o = row_base + x as usize * 4;
                let base_px = [
                    base.rgba[o],
                    base.rgba[o + 1],
                    base.rgba[o + 2],
                    base.rgba[o + 3],
                ];
                let coverage = mask_coverage(mask, x, row);
                let px = if coverage <= 1e-4 || !top_overlaps || x >= bw {
                    base_px
                } else {
                    let t = (row as usize * bw as usize + x as usize) * 4;
                    blend(
                        x,
                        row,
                        base_px,
                        [
                            top.rgba[t],
                            top.rgba[t + 1],
                            top.rgba[t + 2],
                            top.rgba[t + 3],
                        ],
                        coverage,
                    )
                };
                dst[o..o + 4].copy_from_slice(&px);
            }
        }
        y = y_end;
    }
    Some(DecodedImage {
        width: w,
        height: h,
        rgba: std::sync::Arc::<[u8]>::from(dst),
        extra_channels: base.extra_channels.clone(),
    })
}

/// Paints `top` at its native size onto the top-left of `base`.
/// Pixels of `base` outside `top` stay unchanged. Overlap uses source-over.
fn place_on_canvas(
    base: &DecodedImage,
    top: &DecodedImage,
    opacity: f32,
    cancel: &AtomicBool,
) -> Option<DecodedImage> {
    let w = base.width.max(1);
    let h = base.height.max(1);
    let mut dst = vec![0u8; (w as usize) * (h as usize) * 4];
    let bw = top.width;
    let bh = top.height;
    let mut y = 0u32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        for row in y..y_end {
            let row_base = row as usize * w as usize * 4;
            let overlaps = row < bh;
            for x in 0..w {
                let o = row_base + x as usize * 4;
                let base_px = [
                    base.rgba[o],
                    base.rgba[o + 1],
                    base.rgba[o + 2],
                    base.rgba[o + 3],
                ];
                let px = if overlaps && x < bw {
                    let t = (row as usize * bw as usize + x as usize) * 4;
                    source_over(
                        base_px,
                        [
                            top.rgba[t],
                            top.rgba[t + 1],
                            top.rgba[t + 2],
                            top.rgba[t + 3],
                        ],
                        opacity,
                    )
                } else {
                    base_px
                };
                dst[o..o + 4].copy_from_slice(&px);
            }
        }
        y = y_end;
    }
    Some(DecodedImage {
        width: w,
        height: h,
        rgba: std::sync::Arc::<[u8]>::from(dst),
        extra_channels: base.extra_channels.clone(),
    })
}

fn source_over(base: [u8; 4], top: [u8; 4], opacity: f32) -> [u8; 4] {
    let ta = (top[3] as f32 / 255.0) * opacity.clamp(0.0, 1.0);
    let ba = base[3] as f32 / 255.0;
    let out_a = ta + ba * (1.0 - ta);
    if out_a <= 1e-6 {
        return [0, 0, 0, 0];
    }
    let mut out = [0u8; 4];
    for c in 0..3 {
        let cb = base[c] as f32 / 255.0;
        let cs = top[c] as f32 / 255.0;
        let co = (cs * ta + cb * ba * (1.0 - ta)) / out_a;
        out[c] = (co * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    out[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
    out
}

/// Paints `top` at its native size onto the top-left of `base`, using `mode`.
/// Pixels of `base` outside `top` stay unchanged. `top` past the canvas is clipped.
fn blend_on_canvas(
    base: &DecodedImage,
    top: &DecodedImage,
    mode: BlendMode,
    opacity: f32,
    cancel: &AtomicBool,
) -> Option<DecodedImage> {
    let t_opacity = (opacity / 100.0).clamp(0.0, 1.0);
    if t_opacity <= 1e-4 {
        return Some(clone_image(base));
    }
    let w = base.width.max(1);
    let h = base.height.max(1);
    let mut dst = vec![0u8; (w as usize) * (h as usize) * 4];
    let bw = top.width;
    let bh = top.height;
    let mut y = 0u32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(h);
        for row in y..y_end {
            let row_base = row as usize * w as usize * 4;
            let overlaps = row < bh;
            for x in 0..w {
                let o = row_base + x as usize * 4;
                let base_px = [
                    base.rgba[o],
                    base.rgba[o + 1],
                    base.rgba[o + 2],
                    base.rgba[o + 3],
                ];
                let px = if overlaps && x < bw {
                    let t = (row as usize * bw as usize + x as usize) * 4;
                    crate::blend::blend_pixel(
                        mode,
                        x,
                        row,
                        base_px,
                        [
                            top.rgba[t],
                            top.rgba[t + 1],
                            top.rgba[t + 2],
                            top.rgba[t + 3],
                        ],
                        t_opacity,
                    )
                } else {
                    base_px
                };
                dst[o..o + 4].copy_from_slice(&px);
            }
        }
        y = y_end;
    }
    Some(DecodedImage {
        width: w,
        height: h,
        rgba: std::sync::Arc::<[u8]>::from(dst),
        extra_channels: base.extra_channels.clone(),
    })
}

fn composite(
    base: &DecodedImage,
    top: &DecodedImage,
    mode: BlendMode,
    opacity: f32,
    cancel: &AtomicBool,
) -> Option<DecodedImage> {
    let t_opacity = (opacity / 100.0).clamp(0.0, 1.0);
    if t_opacity <= 1e-4 {
        return Some(clone_image(base));
    }
    let w = base.width.min(top.width).max(1);
    let h = base.height.min(top.height).max(1);
    let mut dst = vec![0u8; (base.width as usize) * (base.height as usize) * 4];
    let mut y = 0u32;
    while y < base.height {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let y_end = (y + STRIP_ROWS).min(base.height);
        for row in y..y_end {
            let base_row = row as usize * base.width as usize * 4;
            if row < h {
                let top_row = row as usize * top.width as usize * 4;
                for x in 0..base.width {
                    let o = base_row + x as usize * 4;
                    let base_px = [
                        base.rgba[o],
                        base.rgba[o + 1],
                        base.rgba[o + 2],
                        base.rgba[o + 3],
                    ];
                    let px = if x < w {
                        let t = top_row + x as usize * 4;
                        crate::blend::blend_pixel(
                            mode,
                            x,
                            row,
                            base_px,
                            [
                                top.rgba[t],
                                top.rgba[t + 1],
                                top.rgba[t + 2],
                                top.rgba[t + 3],
                            ],
                            t_opacity,
                        )
                    } else {
                        base_px
                    };
                    dst[o..o + 4].copy_from_slice(&px);
                }
            } else {
                let end = base_row + base.width as usize * 4;
                dst[base_row..end].copy_from_slice(&base.rgba[base_row..end]);
            }
        }
        y = y_end;
    }
    Some(DecodedImage {
        width: base.width,
        height: base.height,
        rgba: std::sync::Arc::<[u8]>::from(dst),
        extra_channels: base.extra_channels.clone(),
    })
}

fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let r = r as f32 / 255.0;
    let g = g as f32 / 255.0;
    let b = b as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d <= 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if (max - r).abs() <= 1e-6 {
        let mut v = (g - b) / d;
        if g < b {
            v += 6.0;
        }
        v
    } else if (max - g).abs() <= 1e-6 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    } / 6.0;
    (h, s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (u8, u8, u8) {
    if s <= 1e-6 {
        let v = (l * 255.0).round().clamp(0.0, 255.0) as u8;
        return (v, v, v);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let r = hue_to_rgb(p, q, h + 1.0 / 3.0);
    let g = hue_to_rgb(p, q, h);
    let b = hue_to_rgb(p, q, h - 1.0 / 3.0);
    (
        (r * 255.0).round().clamp(0.0, 255.0) as u8,
        (g * 255.0).round().clamp(0.0, 255.0) as u8,
        (b * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

const MAX_DIM: u32 = 16_384;

fn transform_image(
    src: &DecodedImage,
    x: f32,
    y: f32,
    rotation: f32,
    scale: f32,
    cancel: &AtomicBool,
) -> Option<DecodedImage> {
    let scale = if scale.is_finite() && scale.abs() > 1e-4 {
        scale
    } else {
        1.0
    };
    let x = if x.is_finite() { x } else { 0.0 };
    let y = if y.is_finite() { y } else { 0.0 };
    let rotation = if rotation.is_finite() { rotation } else { 0.0 };
    if is_identity_transform(x, y, rotation, scale) {
        return Some(clone_image(src));
    }
    if is_pure_translation(rotation, scale) && near_integer(x) && near_integer(y) {
        return Some(blit_translation(src, x.round() as i32, y.round() as i32));
    }
    resample_transform(src, x, y, rotation, scale, cancel)
}

fn is_identity_transform(x: f32, y: f32, rotation: f32, scale: f32) -> bool {
    x.abs() <= 1e-3 && y.abs() <= 1e-3 && angle_is_zero(rotation) && (scale - 1.0).abs() <= 1e-4
}

fn is_pure_translation(rotation: f32, scale: f32) -> bool {
    angle_is_zero(rotation) && (scale - 1.0).abs() <= 1e-4
}

fn angle_is_zero(rotation: f32) -> bool {
    let wrapped = rotation.rem_euclid(360.0);
    wrapped <= 1e-3 || (360.0 - wrapped) <= 1e-3
}

fn near_integer(value: f32) -> bool {
    (value - value.round()).abs() <= 1e-3
}

/// Output size in the input's coordinate space. The original top-left stays
/// at (0, 0). Growth is only toward positive X/Y, so a positive translation
/// leaves transparent pixels that Mix and Blend can place onto a larger canvas.
pub(crate) fn transform_canvas_size(
    src_w: u32,
    src_h: u32,
    x: f32,
    y: f32,
    rotation: f32,
    scale: f32,
) -> (u32, u32) {
    let src_w = src_w.max(1);
    let src_h = src_h.max(1);
    let scale = if scale.is_finite() && scale.abs() > 1e-4 {
        scale
    } else {
        1.0
    };
    let mut max_x = src_w as f32;
    let mut max_y = src_h as f32;
    let corners = [
        (0.0, 0.0),
        (src_w as f32, 0.0),
        (0.0, src_h as f32),
        (src_w as f32, src_h as f32),
    ];
    for (cx, cy) in corners {
        let (mx, my) = map_forward((cx, cy), (src_w, src_h), (x, y), rotation, scale);
        if mx.is_finite() {
            max_x = max_x.max(mx);
        }
        if my.is_finite() {
            max_y = max_y.max(my);
        }
    }
    (extent_dim(max_x), extent_dim(max_y))
}

fn extent_dim(extent: f32) -> u32 {
    if !extent.is_finite() {
        return 1;
    }
    let rounded = extent.ceil().max(1.0);
    if rounded >= MAX_DIM as f32 {
        MAX_DIM
    } else {
        rounded as u32
    }
}

/// Scale, then clockwise rotation, then translation. Pivot is the image center.
/// Clockwise is in image space (Y grows downward), matching the on-screen turn.
fn map_forward(
    pt: (f32, f32),
    src_size: (u32, u32),
    offset: (f32, f32),
    rotation: f32,
    scale: f32,
) -> (f32, f32) {
    let (px, py) = pt;
    let (src_w, src_h) = src_size;
    let (x, y) = offset;
    let cx = src_w as f32 * 0.5;
    let cy = src_h as f32 * 0.5;
    let dx = (px - cx) * scale;
    let dy = (py - cy) * scale;
    let (rx, ry) = rotate_clockwise(dx, dy, rotation);
    (rx + cx + x, ry + cy + y)
}

fn rotate_clockwise(x: f32, y: f32, degrees: f32) -> (f32, f32) {
    let rad = degrees.to_radians();
    let (s, c) = rad.sin_cos();
    (x * c - y * s, x * s + y * c)
}

fn blit_translation(src: &DecodedImage, tx: i32, ty: i32) -> DecodedImage {
    let (out_w, out_h) =
        transform_canvas_size(src.width, src.height, tx as f32, ty as f32, 0.0, 1.0);
    let out_pixels = (out_w as usize) * (out_h as usize);
    let mut dst = vec![0u8; out_pixels * 4];
    let src_x0 = (-tx).max(0) as u32;
    let src_y0 = (-ty).max(0) as u32;
    let dest_x = tx.max(0) as u32;
    let dest_y = ty.max(0) as u32;
    if src_x0 >= src.width || src_y0 >= src.height || dest_x >= out_w || dest_y >= out_h {
        let extra_channels = src
            .extra_channels
            .iter()
            .map(|ch| ExtraChannel {
                name: ch.name.clone(),
                data: std::sync::Arc::<[u8]>::from(vec![0u8; out_pixels]),
            })
            .collect();
        return DecodedImage {
            width: out_w,
            height: out_h,
            rgba: std::sync::Arc::<[u8]>::from(dst),
            extra_channels,
        };
    }
    let copy_w = (src.width - src_x0).min(out_w - dest_x);
    let copy_h = (src.height - src_y0).min(out_h - dest_y);
    let row_bytes = copy_w as usize * 4;
    for row in 0..copy_h {
        let s = ((src_y0 + row) as usize * src.width as usize + src_x0 as usize) * 4;
        let d = ((dest_y + row) as usize * out_w as usize + dest_x as usize) * 4;
        dst[d..d + row_bytes].copy_from_slice(&src.rgba[s..s + row_bytes]);
    }
    let extra_channels = src
        .extra_channels
        .iter()
        .map(|ch| {
            let mut ch_dst = vec![0u8; out_pixels];
            for row in 0..copy_h {
                let s = (src_y0 + row) as usize * src.width as usize + src_x0 as usize;
                let d = (dest_y + row) as usize * out_w as usize + dest_x as usize;
                let cw = copy_w as usize;
                if s + cw <= ch.data.len() {
                    ch_dst[d..d + cw].copy_from_slice(&ch.data[s..s + cw]);
                }
            }
            ExtraChannel {
                name: ch.name.clone(),
                data: std::sync::Arc::<[u8]>::from(ch_dst),
            }
        })
        .collect();
    DecodedImage {
        width: out_w,
        height: out_h,
        rgba: std::sync::Arc::<[u8]>::from(dst),
        extra_channels,
    }
}

fn resample_transform(
    src: &DecodedImage,
    x: f32,
    y: f32,
    rotation: f32,
    scale: f32,
    cancel: &AtomicBool,
) -> Option<DecodedImage> {
    let (out_w, out_h) = transform_canvas_size(src.width, src.height, x, y, rotation, scale);
    let out_pixels = (out_w as usize) * (out_h as usize);
    let mut dst = vec![0u8; out_pixels * 4];
    let mut extra_dsts: Vec<Vec<u8>> = src
        .extra_channels
        .iter()
        .map(|_| vec![0u8; out_pixels])
        .collect();
    let cx = src.width as f32 * 0.5;
    let cy = src.height as f32 * 0.5;
    let inv_scale = 1.0 / scale;
    let rad = rotation.to_radians();
    let (s, c) = rad.sin_cos();
    let mut row = 0u32;
    while row < out_h {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let row_end = (row + STRIP_ROWS).min(out_h);
        for py in row..row_end {
            for px in 0..out_w {
                let dx = px as f32 + 0.5 - cx - x;
                let dy = py as f32 + 0.5 - cy - y;
                let ux = (dx * c + dy * s) * inv_scale;
                let uy = (-dx * s + dy * c) * inv_scale;
                let sx = ux + cx - 0.5;
                let sy = uy + cy - 0.5;
                let sample = sample_bilinear(src, sx, sy);
                let pix = py as usize * out_w as usize + px as usize;
                let o = pix * 4;
                dst[o..o + 4].copy_from_slice(&sample);
                for (ch, ch_dst) in src.extra_channels.iter().zip(extra_dsts.iter_mut()) {
                    ch_dst[pix] = sample_plane_bilinear(&ch.data, src.width, src.height, sx, sy);
                }
            }
        }
        row = row_end;
    }
    let extra_channels = src
        .extra_channels
        .iter()
        .zip(extra_dsts)
        .map(|(ch, buf)| ExtraChannel {
            name: ch.name.clone(),
            data: std::sync::Arc::<[u8]>::from(buf),
        })
        .collect();
    Some(DecodedImage {
        width: out_w,
        height: out_h,
        rgba: std::sync::Arc::<[u8]>::from(dst),
        extra_channels,
    })
}

fn sample_plane_bilinear(plane: &[u8], width: u32, height: u32, x: f32, y: f32) -> u8 {
    if !x.is_finite() || !y.is_finite() || width == 0 || height == 0 {
        return 0;
    }
    if x <= -1.0 || y <= -1.0 || x >= width as f32 || y >= height as f32 {
        return 0;
    }
    let w = width as i32;
    let h = height as i32;
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let fetch = |px: i32, py: i32| -> f32 {
        if px < 0 || py < 0 || px >= w || py >= h {
            return 0.0;
        }
        plane
            .get(py as usize * width as usize + px as usize)
            .copied()
            .unwrap_or(0) as f32
    };
    let top = fetch(x0, y0) * (1.0 - fx) + fetch(x0 + 1, y0) * fx;
    let bot = fetch(x0, y0 + 1) * (1.0 - fx) + fetch(x0 + 1, y0 + 1) * fx;
    (top * (1.0 - fy) + bot * fy).round().clamp(0.0, 255.0) as u8
}

fn sample_bilinear(src: &DecodedImage, x: f32, y: f32) -> [u8; 4] {
    if !x.is_finite() || !y.is_finite() {
        return [0, 0, 0, 0];
    }
    let w = src.width as i32;
    let h = src.height as i32;
    if x <= -1.0 || y <= -1.0 || x >= src.width as f32 || y >= src.height as f32 {
        return [0, 0, 0, 0];
    }
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let p00 = premul(fetch_pixel(src, x0, y0, w, h));
    let p10 = premul(fetch_pixel(src, x0 + 1, y0, w, h));
    let p01 = premul(fetch_pixel(src, x0, y0 + 1, w, h));
    let p11 = premul(fetch_pixel(src, x0 + 1, y0 + 1, w, h));
    let mut blended = [0.0f32; 4];
    for c in 0..4 {
        let top = p00[c] * (1.0 - fx) + p10[c] * fx;
        let bot = p01[c] * (1.0 - fx) + p11[c] * fx;
        blended[c] = top * (1.0 - fy) + bot * fy;
    }
    unpremul(blended)
}

fn fetch_pixel(src: &DecodedImage, x: i32, y: i32, w: i32, h: i32) -> [f32; 4] {
    if x < 0 || y < 0 || x >= w || y >= h {
        return [0.0, 0.0, 0.0, 0.0];
    }
    let i = (y as usize * src.width as usize + x as usize) * 4;
    [
        src.rgba[i] as f32,
        src.rgba[i + 1] as f32,
        src.rgba[i + 2] as f32,
        src.rgba[i + 3] as f32,
    ]
}

fn premul(px: [f32; 4]) -> [f32; 4] {
    let a = px[3] / 255.0;
    [px[0] * a, px[1] * a, px[2] * a, a]
}

fn unpremul(px: [f32; 4]) -> [u8; 4] {
    if px[3] <= 1.0 / 512.0 {
        return [0, 0, 0, 0];
    }
    let inv = 1.0 / px[3];
    [
        (px[0] * inv).round().clamp(0.0, 255.0) as u8,
        (px[1] * inv).round().clamp(0.0, 255.0) as u8,
        (px[2] * inv).round().clamp(0.0, 255.0) as u8,
        (px[3] * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

fn hue_to_rgb(p: f32, q: f32, mut t: f32) -> f32 {
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        return p + (q - p) * 6.0 * t;
    }
    if t < 0.5 {
        return q;
    }
    if t < 2.0 / 3.0 {
        return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::{NodeKind, NodeParams};

    fn solid_img(w: u32, h: u32, px: [u8; 4]) -> ArcImage {
        let mut rgba = Vec::with_capacity((w as usize) * (h as usize) * 4);
        for _ in 0..(w as usize) * (h as usize) {
            rgba.extend_from_slice(&px);
        }
        std::sync::Arc::new(DecodedImage::new_rgba(
            w,
            h,
            std::sync::Arc::<[u8]>::from(rgba),
        ))
    }

    fn run(params: NodeParams, images: HashMap<SocketKey, ArcImage>) -> DecodedImage {
        let cancel = AtomicBool::new(false);
        let req = PixelRequest {
            images: &images,
            params: &params,
            resize_to: None,
            color_size: (4, 4),
            rgb_size: (RGB_NATIVE_SIZE, RGB_NATIVE_SIZE),
            blank_size: (1, 1),
            pixel_scale: 1.0,
            buffer_scale: 1.0,
            resolution: EvalResolution::Full,
            noise_full: None,
            tile_target: None,
            tile_full_src: None,
            cancel: &cancel,
        };
        apply(&req).unwrap().unwrap().pop().unwrap().1
    }

    #[test]
    fn hsl_rotates_red_toward_cyan_and_threshold_splits_luma() {
        let mut images = HashMap::new();
        images.insert(SocketKey::IMAGE, solid_img(2, 2, [255, 0, 0, 255]));
        let hsl = run(
            NodeParams::Hsl {
                hue: 180.0,
                saturation: 0.0,
                lightness: 0.0,
            },
            images,
        );
        assert!(hsl.rgba[0] <= 2, "r {}", hsl.rgba[0]);
        assert!(hsl.rgba[1] >= 253, "g {}", hsl.rgba[1]);
        assert!(hsl.rgba[2] >= 253, "b {}", hsl.rgba[2]);

        let mut dark = HashMap::new();
        dark.insert(SocketKey::IMAGE, solid_img(1, 1, [20, 20, 20, 255]));
        let black = run(NodeParams::Threshold { threshold: 128.0 }, dark);
        assert_eq!(&black.rgba[..4], &[0, 0, 0, 255]);

        let mut light = HashMap::new();
        light.insert(SocketKey::IMAGE, solid_img(1, 1, [200, 200, 200, 128]));
        let white = run(NodeParams::Threshold { threshold: 128.0 }, light);
        assert_eq!(&white.rgba[..4], &[255, 255, 255, 128]);
    }

    #[test]
    fn mix_and_multiply_and_channels_round_trip() {
        let mut images = HashMap::new();
        images.insert(SocketKey::IMAGE_A, solid_img(2, 1, [0, 0, 0, 255]));
        images.insert(SocketKey::IMAGE_B, solid_img(2, 1, [200, 100, 0, 255]));
        let mixed = run(NodeParams::Mix { factor: 50.0 }, images);
        assert_eq!(mixed.rgba[0], 100);
        assert_eq!(mixed.rgba[1], 50);

        let mut blend = HashMap::new();
        blend.insert(SocketKey::IMAGE_A, solid_img(1, 1, [200, 0, 0, 255]));
        blend.insert(SocketKey::IMAGE_B, solid_img(1, 1, [0, 0, 255, 255]));
        let product = run(
            NodeParams::BlendingEffect {
                layers: vec![
                    BlendLayer::default(),
                    BlendLayer {
                        mode: BlendMode::Multiply,
                        opacity: 100.0,
                        ..BlendLayer::default()
                    },
                ],
            },
            blend,
        );
        assert_eq!(&product.rgba[..4], &[0, 0, 0, 255]);

        let mut src = HashMap::new();
        src.insert(SocketKey::IMAGE, solid_img(1, 1, [10, 20, 30, 40]));
        let cancel = AtomicBool::new(false);
        let params = NodeParams::Channels {
            mode: ChannelMode::Separate,
            custom_channels: Vec::new(),
        };
        let req = PixelRequest {
            images: &src,
            params: &params,
            resize_to: None,
            color_size: (4, 4),
            rgb_size: (8, 8),
            blank_size: (1, 1),
            pixel_scale: 1.0,
            buffer_scale: 1.0,
            resolution: EvalResolution::Full,
            noise_full: None,
            tile_target: None,
            tile_full_src: None,
            cancel: &cancel,
        };
        let outs = apply(&req).unwrap().unwrap();
        assert_eq!(&outs[0].1.rgba[..4], &[10, 10, 10, 40]);
        assert_eq!(&outs[3].1.rgba[..4], &[40, 40, 40, 255]);

        let mut combine = HashMap::new();
        combine.insert(SocketKey::R, std::sync::Arc::new(clone_image(&outs[0].1)));
        combine.insert(SocketKey::G, std::sync::Arc::new(clone_image(&outs[1].1)));
        combine.insert(SocketKey::BL, std::sync::Arc::new(clone_image(&outs[2].1)));
        combine.insert(
            SocketKey::ALPHA,
            std::sync::Arc::new(clone_image(&outs[3].1)),
        );
        let merged = run(
            NodeParams::Channels {
                mode: ChannelMode::Combine,
                custom_channels: Vec::new(),
            },
            combine,
        );
        assert_eq!(&merged.rgba[..4], &[10, 20, 30, 40]);

        // Game-dev channel packing: RGB + custom "Alpha 1" + "Roughness", then Separate back out.
        let mut pack_in = HashMap::new();
        pack_in.insert(SocketKey::RGB, solid_img(2, 2, [100, 150, 200, 255]));
        pack_in.insert(SocketKey::CUSTOM_0, solid_img(2, 2, [77, 77, 77, 255]));
        pack_in.insert(SocketKey::CUSTOM_1, solid_img(2, 2, [180, 180, 180, 255]));
        let packed = run(
            NodeParams::Channels {
                mode: ChannelMode::Combine,
                custom_channels: vec!["Alpha 1".into(), "Roughness".into()],
            },
            pack_in,
        );
        assert_eq!(&packed.rgba[..4], &[100, 150, 200, 255]);
        assert_eq!(packed.extra_channels.len(), 2);
        assert_eq!(packed.extra_channels[0].name, "Alpha 1");
        assert_eq!(&packed.extra_channels[0].data[..], &[77, 77, 77, 77]);
        assert_eq!(packed.extra_channels[1].name, "Roughness");
        assert_eq!(&packed.extra_channels[1].data[..], &[180, 180, 180, 180]);

        let mut sep_in = HashMap::new();
        sep_in.insert(SocketKey::IMAGE, std::sync::Arc::new(packed));
        let sep_params = NodeParams::Channels {
            mode: ChannelMode::Separate,
            custom_channels: vec!["Roughness".into(), "Alpha 1".into()],
        };
        let sep_req = PixelRequest {
            images: &sep_in,
            params: &sep_params,
            resize_to: None,
            color_size: (4, 4),
            rgb_size: (8, 8),
            blank_size: (1, 1),
            pixel_scale: 1.0,
            buffer_scale: 1.0,
            resolution: EvalResolution::Full,
            noise_full: None,
            tile_target: None,
            tile_full_src: None,
            cancel: &cancel,
        };
        let sep_outs = apply(&sep_req).unwrap().unwrap();
        assert_eq!(sep_outs.len(), 6);
        assert_eq!(sep_outs[4].0, SocketKey::CUSTOM_0);
        assert_eq!(&sep_outs[4].1.rgba[..4], &[180, 180, 180, 255]);
        assert_eq!(sep_outs[5].0, SocketKey::CUSTOM_1);
        assert_eq!(&sep_outs[5].1.rgba[..4], &[77, 77, 77, 255]);
    }

    #[test]
    fn resize_nearest_scales_solid_and_flat_blur_stays_flat() {
        let mut images = HashMap::new();
        images.insert(SocketKey::IMAGE, solid_img(2, 2, [8, 16, 32, 255]));
        let cancel = AtomicBool::new(false);
        let params = NodeParams::ResizeImage {
            filter: ResizeFilter::Nearest,
            fit: duckx_core::ResizeFit::Pixels,
            width: 4,
            height: 4,
            scale: 100.0,
            long_edge: 1920,
            lock_ratio: false,
        };
        let req = PixelRequest {
            images: &images,
            params: &params,
            resize_to: Some((4, 4)),
            color_size: (4, 4),
            rgb_size: (4, 4),
            blank_size: (1, 1),
            pixel_scale: 1.0,
            buffer_scale: 1.0,
            resolution: EvalResolution::Full,
            noise_full: None,
            tile_target: None,
            tile_full_src: None,
            cancel: &cancel,
        };
        let out = apply(&req).unwrap().unwrap().pop().unwrap().1;
        assert_eq!((out.width, out.height), (4, 4));
        assert_eq!(&out.rgba[..4], &[8, 16, 32, 255]);

        let mut flat = HashMap::new();
        flat.insert(SocketKey::IMAGE, solid_img(3, 3, [40, 50, 60, 255]));
        let blurred = run(
            NodeParams::Filters {
                filter: FilterMode::GaussianBlur,
                radius: 2.0,
            },
            flat,
        );
        assert_eq!(&blurred.rgba[..4], &[40, 50, 60, 255]);
    }

    fn pixel(img: &DecodedImage, x: u32, y: u32) -> [u8; 4] {
        let i = (y as usize * img.width as usize + x as usize) * 4;
        [
            img.rgba[i],
            img.rgba[i + 1],
            img.rgba[i + 2],
            img.rgba[i + 3],
        ]
    }

    #[test]
    fn mix_places_native_b_on_a_canvas() {
        let mut images = HashMap::new();
        images.insert(SocketKey::IMAGE_A, solid_img(4, 4, [0, 200, 0, 255]));
        images.insert(SocketKey::IMAGE_B, solid_img(2, 1, [200, 0, 0, 255]));
        let mixed = run(NodeParams::Mix { factor: 100.0 }, images);
        assert_eq!((mixed.width, mixed.height), (4, 4));
        assert_eq!(pixel(&mixed, 0, 0), [200, 0, 0, 255]);
        assert_eq!(pixel(&mixed, 1, 0), [200, 0, 0, 255]);
        assert_eq!(pixel(&mixed, 2, 0), [0, 200, 0, 255]);
        assert_eq!(pixel(&mixed, 0, 1), [0, 200, 0, 255]);
        assert_eq!(pixel(&mixed, 3, 3), [0, 200, 0, 255]);

        let mut half = HashMap::new();
        half.insert(SocketKey::IMAGE_A, solid_img(2, 2, [0, 200, 0, 255]));
        half.insert(SocketKey::IMAGE_B, solid_img(1, 1, [200, 0, 0, 255]));
        let blended = run(NodeParams::Mix { factor: 50.0 }, half);
        assert_eq!(pixel(&blended, 0, 0), [100, 100, 0, 255]);
        assert_eq!(pixel(&blended, 1, 0), [0, 200, 0, 255]);
    }

    fn stripe(pixels: &[[u8; 4]]) -> ArcImage {
        let mut rgba = Vec::with_capacity(pixels.len() * 4);
        for px in pixels {
            rgba.extend_from_slice(px);
        }
        std::sync::Arc::new(DecodedImage::new_rgba(
            pixels.len() as u32,
            1,
            std::sync::Arc::<[u8]>::from(rgba),
        ))
    }

    #[test]
    fn image_mask_replaces_mix_factor_and_blend_opacity() {
        let mut images = HashMap::new();
        images.insert(
            SocketKey::IMAGE_A,
            stripe(&[[0, 200, 0, 255], [0, 200, 0, 255], [0, 200, 0, 255]]),
        );
        images.insert(
            SocketKey::IMAGE_B,
            stripe(&[[200, 0, 0, 255], [200, 0, 0, 255], [200, 0, 0, 255]]),
        );
        images.insert(
            SocketKey::FACTOR,
            stripe(&[[255, 255, 255, 255], [0, 0, 0, 255], [255, 255, 255, 0]]),
        );
        // The stored slider is ignored while a mask image is connected.
        let mixed = run(NodeParams::Mix { factor: 0.0 }, images);
        assert_eq!(pixel(&mixed, 0, 0), [200, 0, 0, 255]);
        assert_eq!(pixel(&mixed, 1, 0), [0, 200, 0, 255]);
        assert_eq!(pixel(&mixed, 2, 0), [0, 200, 0, 255]);

        let mut blend = HashMap::new();
        blend.insert(SocketKey::IMAGE_A, solid_img(2, 1, [0, 180, 0, 255]));
        blend.insert(SocketKey::IMAGE_B, solid_img(2, 1, [200, 0, 0, 255]));
        blend.insert(
            SocketKey::OPACITY,
            stripe(&[[255, 255, 255, 255], [0, 0, 0, 255]]),
        );
        let blended = run(
            NodeParams::BlendingEffect {
                layers: vec![
                    BlendLayer::default(),
                    BlendLayer {
                        mode: BlendMode::Normal,
                        opacity: 0.0,
                        ..BlendLayer::default()
                    },
                ],
            },
            blend,
        );
        assert_eq!(pixel(&blended, 0, 0), [200, 0, 0, 255]);
        assert_eq!(pixel(&blended, 1, 0), [0, 180, 0, 255]);
    }

    #[test]
    fn blend_places_native_b_on_a_canvas() {
        let mut images = HashMap::new();
        images.insert(SocketKey::IMAGE_A, solid_img(4, 4, [0, 200, 0, 255]));
        images.insert(SocketKey::IMAGE_B, solid_img(2, 1, [200, 0, 0, 255]));
        let blended = run(
            NodeParams::BlendingEffect {
                layers: vec![
                    BlendLayer::default(),
                    BlendLayer {
                        mode: BlendMode::Normal,
                        opacity: 100.0,
                        ..BlendLayer::default()
                    },
                ],
            },
            images,
        );
        assert_eq!((blended.width, blended.height), (4, 4));
        assert_eq!(pixel(&blended, 0, 0), [200, 0, 0, 255]);
        assert_eq!(pixel(&blended, 1, 0), [200, 0, 0, 255]);
        assert_eq!(pixel(&blended, 2, 0), [0, 200, 0, 255]);
        assert_eq!(pixel(&blended, 0, 1), [0, 200, 0, 255]);

        let mut multiply = HashMap::new();
        let mut wide = Vec::new();
        wide.extend_from_slice(&[200, 0, 0, 255]);
        wide.extend_from_slice(&[200, 0, 0, 255]);
        multiply.insert(
            SocketKey::IMAGE_A,
            std::sync::Arc::new(DecodedImage::new_rgba(
                2,
                1,
                std::sync::Arc::<[u8]>::from(wide),
            )),
        );
        multiply.insert(SocketKey::IMAGE_B, solid_img(1, 1, [0, 0, 255, 255]));
        let product = run(
            NodeParams::BlendingEffect {
                layers: vec![
                    BlendLayer::default(),
                    BlendLayer {
                        mode: BlendMode::Multiply,
                        opacity: 100.0,
                        ..BlendLayer::default()
                    },
                ],
            },
            multiply,
        );
        assert_eq!((product.width, product.height), (2, 1));
        assert_eq!(pixel(&product, 0, 0), [0, 0, 0, 255]);
        assert_eq!(pixel(&product, 1, 0), [200, 0, 0, 255]);

        let mut clipped = HashMap::new();
        clipped.insert(SocketKey::IMAGE_A, solid_img(2, 1, [0, 180, 0, 255]));
        clipped.insert(SocketKey::IMAGE_B, solid_img(4, 2, [255, 0, 0, 255]));
        let cropped = run(
            NodeParams::BlendingEffect {
                layers: vec![
                    BlendLayer::default(),
                    BlendLayer {
                        mode: BlendMode::Normal,
                        opacity: 100.0,
                        ..BlendLayer::default()
                    },
                ],
            },
            clipped,
        );
        assert_eq!((cropped.width, cropped.height), (2, 1));
        assert_eq!(pixel(&cropped, 0, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(&cropped, 1, 0), [255, 0, 0, 255]);
    }

    #[test]
    fn blend_layers_composite_bottom_to_top_respect_visibility_and_masks() {
        let mut images = HashMap::new();
        images.insert(SocketKey::IMAGE_A, solid_img(2, 1, [200, 100, 0, 255]));
        images.insert(SocketKey::IMAGE_B, solid_img(2, 1, [255, 0, 255, 255]));
        images.insert(SocketKey::LAYER_2, solid_img(1, 1, [0, 255, 0, 255]));
        images.insert(
            SocketKey::OPACITY_2,
            stripe(&[[255, 255, 255, 255], [0, 0, 0, 255]]),
        );
        images.insert(SocketKey::LAYER_3, solid_img(2, 1, [0, 0, 255, 255]));

        let out = run(
            NodeParams::BlendingEffect {
                layers: vec![
                    BlendLayer::new("Base"),
                    BlendLayer {
                        name: "Multiply".to_string(),
                        mode: BlendMode::Multiply,
                        opacity: 100.0,
                        visible: true,
                        collapsed: false,
                    },
                    BlendLayer {
                        name: "Top Green".to_string(),
                        mode: BlendMode::Normal,
                        opacity: 50.0,
                        visible: true,
                        collapsed: false,
                    },
                    BlendLayer {
                        name: "Hidden Blue".to_string(),
                        mode: BlendMode::Normal,
                        opacity: 100.0,
                        visible: false,
                        collapsed: false,
                    },
                ],
            },
            images.clone(),
        );
        assert_eq!((out.width, out.height), (2, 1));
        assert_eq!(pixel(&out, 0, 0), [0, 255, 0, 255]);
        assert_eq!(pixel(&out, 1, 0), [200, 0, 0, 255]);

        // Hiding bottom-most layer promotes next visible layer (slot 1) to Base,
        // and base layer opacity scales alpha over transparent.
        let mut promote = HashMap::new();
        promote.insert(SocketKey::IMAGE_A, solid_img(4, 4, [255, 0, 0, 255]));
        promote.insert(SocketKey::IMAGE_B, solid_img(2, 3, [0, 200, 100, 255]));
        let promoted = run(
            NodeParams::BlendingEffect {
                layers: vec![
                    BlendLayer {
                        name: "Hidden Bottom".to_string(),
                        mode: BlendMode::Normal,
                        opacity: 100.0,
                        visible: false,
                        collapsed: false,
                    },
                    BlendLayer {
                        name: "Promoted Base".to_string(),
                        mode: BlendMode::Multiply,
                        opacity: 50.0,
                        visible: true,
                        collapsed: false,
                    },
                ],
            },
            promote,
        );
        assert_eq!((promoted.width, promoted.height), (2, 3));
        assert_eq!(pixel(&promoted, 0, 0)[0..3], [0, 200, 100]);
        assert!((promoted.rgba[3] as i32 - 128).abs() <= 1);
    }

    #[test]
    fn transform_translation_keeps_origin_and_mixes_into_a() {
        let mut stamp = HashMap::new();
        stamp.insert(SocketKey::IMAGE, solid_img(2, 2, [255, 0, 0, 255]));
        let moved = run(
            NodeParams::Transform {
                x: 2.0,
                y: 1.0,
                rotation: 0.0,
                scale: 1.0,
            },
            stamp,
        );
        assert_eq!((moved.width, moved.height), (4, 3));
        assert_eq!(pixel(&moved, 0, 0), [0, 0, 0, 0]);
        assert_eq!(pixel(&moved, 2, 1), [255, 0, 0, 255]);
        assert_eq!(pixel(&moved, 3, 2), [255, 0, 0, 255]);

        let mut clipped = HashMap::new();
        let mut rgba = Vec::new();
        rgba.extend_from_slice(&[10, 0, 0, 255]);
        rgba.extend_from_slice(&[20, 0, 0, 255]);
        clipped.insert(
            SocketKey::IMAGE,
            std::sync::Arc::new(DecodedImage::new_rgba(
                2,
                1,
                std::sync::Arc::<[u8]>::from(rgba),
            )),
        );
        let shifted = run(
            NodeParams::Transform {
                x: -1.0,
                y: 0.0,
                rotation: 0.0,
                scale: 1.0,
            },
            clipped,
        );
        assert_eq!((shifted.width, shifted.height), (2, 1));
        assert_eq!(pixel(&shifted, 0, 0), [20, 0, 0, 255]);
        assert_eq!(pixel(&shifted, 1, 0), [0, 0, 0, 0]);

        let mut placed = HashMap::new();
        placed.insert(SocketKey::IMAGE_A, solid_img(6, 6, [0, 180, 0, 255]));
        placed.insert(SocketKey::IMAGE_B, std::sync::Arc::new(moved));
        let on_a = run(NodeParams::Mix { factor: 100.0 }, placed);
        assert_eq!((on_a.width, on_a.height), (6, 6));
        assert_eq!(pixel(&on_a, 0, 0), [0, 180, 0, 255]);
        assert_eq!(pixel(&on_a, 2, 1), [255, 0, 0, 255]);
        assert_eq!(pixel(&on_a, 5, 5), [0, 180, 0, 255]);
    }

    #[test]
    fn transform_identity_copies_and_scale_grows_solid() {
        let mut images = HashMap::new();
        images.insert(SocketKey::IMAGE, solid_img(2, 2, [8, 16, 32, 255]));
        let same = run(
            NodeParams::Transform {
                x: 0.0,
                y: 0.0,
                rotation: 360.0,
                scale: 1.0,
            },
            images,
        );
        assert_eq!((same.width, same.height), (2, 2));
        assert_eq!(pixel(&same, 0, 0), [8, 16, 32, 255]);
        assert_eq!(pixel(&same, 1, 1), [8, 16, 32, 255]);

        let mut solid = HashMap::new();
        solid.insert(SocketKey::IMAGE, solid_img(2, 2, [255, 0, 0, 255]));
        let bigger = run(
            NodeParams::Transform {
                x: 0.0,
                y: 0.0,
                rotation: 0.0,
                scale: 2.0,
            },
            solid,
        );
        assert!(bigger.width > 2 && bigger.height > 2);
        assert_eq!(pixel(&bigger, 1, 1), [255, 0, 0, 255]);
    }

    #[test]
    fn resize_and_transform_preserve_extra_channels() {
        let src = std::sync::Arc::new(DecodedImage {
            width: 2,
            height: 2,
            rgba: std::sync::Arc::from([
                10, 20, 30, 255, 10, 20, 30, 255, //
                10, 20, 30, 255, 10, 20, 30, 255,
            ]),
            extra_channels: vec![ExtraChannel {
                name: "Alpha 1".to_string(),
                data: std::sync::Arc::from([99, 99, 99, 99]),
            }],
        });

        let cancel = AtomicBool::new(false);
        let mut resize_in = HashMap::new();
        resize_in.insert(SocketKey::IMAGE, std::sync::Arc::clone(&src));
        let resized = resize_image(&src, 4, 4, ResizeFilter::Nearest, &cancel).unwrap();
        assert_eq!(resized.extra_channels.len(), 1);
        assert_eq!(resized.extra_channels[0].name, "Alpha 1");
        assert_eq!(resized.extra_channels[0].data.len(), 16);
        assert_eq!(resized.extra_channels[0].data[15], 99);

        let moved = blit_translation(&src, 1, 1);
        assert_eq!((moved.width, moved.height), (3, 3));
        assert_eq!(moved.extra_channels[0].data.len(), 9);
        assert_eq!(moved.extra_channels[0].data[0], 0);
        assert_eq!(moved.extra_channels[0].data[4], 99);

        let resampled = resample_transform(&src, 0.0, 0.0, 0.0, 2.0, &cancel).unwrap();
        assert_eq!(resampled.extra_channels.len(), 1);
        assert_eq!(
            resampled.extra_channels[0].data.len(),
            (resampled.width as usize) * (resampled.height as usize)
        );
        assert!(resampled.extra_channels[0].data.iter().any(|&v| v == 99));
    }

    fn run_all(
        params: NodeParams,
        images: HashMap<SocketKey, ArcImage>,
    ) -> HashMap<SocketKey, DecodedImage> {
        let cancel = AtomicBool::new(false);
        let req = PixelRequest {
            images: &images,
            params: &params,
            resize_to: None,
            color_size: (4, 4),
            rgb_size: (RGB_NATIVE_SIZE, RGB_NATIVE_SIZE),
            blank_size: (1, 1),
            pixel_scale: 1.0,
            buffer_scale: 1.0,
            resolution: EvalResolution::Full,
            noise_full: None,
            tile_target: None,
            tile_full_src: None,
            cancel: &cancel,
        };
        apply(&req).unwrap().unwrap().into_iter().collect()
    }

    #[test]
    fn chroma_key_keys_green_preserves_straight_alpha_and_outputs_bw() {
        let mut rgba = Vec::new();
        // (0,0): chroma green -> keyed out
        rgba.extend_from_slice(&[0, 177, 64, 255]);
        // (1,0): semi-transparent pure red foreground -> straight RGB preserved, alpha stays 128
        rgba.extend_from_slice(&[220, 20, 30, 128]);
        let src = std::sync::Arc::new(DecodedImage::new_rgba(2, 1, std::sync::Arc::from(rgba)));
        let mut images = HashMap::new();
        images.insert(SocketKey::IMAGE, src);

        let outs = run_all(NodeParams::default_for(NodeKind::ChromaKey), images);
        let out_rgba = &outs[&SocketKey::IMAGE];
        let out_bw = &outs[&SocketKey::BW];

        assert_eq!(pixel(out_rgba, 0, 0)[3], 0);
        // Straight alpha: RGB must remain ~[220, 20, 30], NOT premultiplied [110, 10, 15].
        let fg = pixel(out_rgba, 1, 0);
        assert_eq!(fg[3], 128);
        assert!(fg[0] >= 215, "expected straight red >= 215, got {:?}", fg);

        assert_eq!(pixel(out_bw, 0, 0), [0, 0, 0, 255]);
        assert_eq!(pixel(out_bw, 1, 0), [128, 128, 128, 255]);
    }

    #[test]
    fn chroma_key_generalized_despill_handles_green_and_blue_screens() {
        // Green screen spill on a gray subject: green dominates, opposite skin/red tone stays intact.
        let mut g_rgba = Vec::new();
        g_rgba.extend_from_slice(&[95, 160, 100, 255]); // greenish spill on gray
        g_rgba.extend_from_slice(&[210, 130, 110, 255]); // warm skin tone (opposite green)
        let mut g_in = HashMap::new();
        g_in.insert(
            SocketKey::IMAGE,
            std::sync::Arc::new(DecodedImage::new_rgba(2, 1, std::sync::Arc::from(g_rgba))),
        );
        let g_out = &run_all(
            NodeParams::ChromaKey {
                key_r: 0.0,
                key_g: 255.0,
                key_b: 0.0,
                similarity: 10.0,
                smoothness: 5.0,
                spill: 100.0,
                clip_black: 0.0,
                clip_white: 100.0,
                choke: 0.0,
                feather: 0.0,
                invert_matte: false,
            },
            g_in,
        )[&SocketKey::IMAGE];
        let despilled_green = pixel(g_out, 0, 0);
        assert!(
            despilled_green[1] < 150
                && despilled_green[1] <= despilled_green[0].max(despilled_green[2]) + 15,
            "expected green spill reduced, got {:?}",
            despilled_green
        );
        // Warm skin tone has negative projection onto green key direction -> untouched.
        assert_eq!(pixel(g_out, 1, 0), [210, 130, 110, 255]);

        // Blue screen spill on a gray subject: blue reduced toward neutral while keeping luminance.
        let mut b_in = HashMap::new();
        b_in.insert(SocketKey::IMAGE, solid_img(1, 1, [90, 95, 175, 255]));
        let b_out = &run_all(
            NodeParams::ChromaKey {
                key_r: 0.0,
                key_g: 0.0,
                key_b: 255.0,
                similarity: 10.0,
                smoothness: 5.0,
                spill: 100.0,
                clip_black: 0.0,
                clip_white: 100.0,
                choke: 0.0,
                feather: 0.0,
                invert_matte: false,
            },
            b_in,
        )[&SocketKey::IMAGE];
        let despilled_blue = pixel(b_out, 0, 0);
        assert!(
            despilled_blue[2] < 130,
            "expected blue spill reduced, got {:?}",
            despilled_blue
        );
    }

    #[test]
    fn chroma_key_clip_choke_feather_and_invert() {
        // 5x1 strip: [green, green, green, red, red]
        let mut raw = Vec::new();
        for _ in 0..3 {
            raw.extend_from_slice(&[0, 177, 64, 255]);
        }
        for _ in 0..2 {
            raw.extend_from_slice(&[220, 40, 40, 255]);
        }
        let mut images = HashMap::new();
        images.insert(
            SocketKey::IMAGE,
            std::sync::Arc::new(DecodedImage::new_rgba(5, 1, std::sync::Arc::from(raw))),
        );

        // Positive choke (shrink foreground) erodes pixel (3,0) adjacent to green.
        let choked = &run_all(
            NodeParams::ChromaKey {
                key_r: 0.0,
                key_g: 177.0,
                key_b: 64.0,
                similarity: 25.0,
                smoothness: 10.0,
                spill: 0.0,
                clip_black: 0.0,
                clip_white: 100.0,
                choke: 1.0,
                feather: 0.0,
                invert_matte: false,
            },
            images.clone(),
        )[&SocketKey::BW];
        assert_eq!(pixel(choked, 3, 0)[0], 0);
        assert_eq!(pixel(choked, 4, 0)[0], 255);

        // Negative choke (expand foreground) expands into pixel (2,0).
        let expanded = &run_all(
            NodeParams::ChromaKey {
                key_r: 0.0,
                key_g: 177.0,
                key_b: 64.0,
                similarity: 25.0,
                smoothness: 10.0,
                spill: 0.0,
                clip_black: 0.0,
                clip_white: 100.0,
                choke: -1.0,
                feather: 0.0,
                invert_matte: false,
            },
            images.clone(),
        )[&SocketKey::BW];
        assert_eq!(pixel(expanded, 2, 0)[0], 255);
        assert_eq!(pixel(expanded, 1, 0)[0], 0);

        // Feather softens edge at (2,0) and (3,0) to intermediate values.
        let feathered = &run_all(
            NodeParams::ChromaKey {
                key_r: 0.0,
                key_g: 177.0,
                key_b: 64.0,
                similarity: 25.0,
                smoothness: 10.0,
                spill: 0.0,
                clip_black: 0.0,
                clip_white: 100.0,
                choke: 0.0,
                feather: 2.0,
                invert_matte: false,
            },
            images.clone(),
        )[&SocketKey::BW];
        let edge_bg = pixel(feathered, 2, 0)[0];
        let edge_fg = pixel(feathered, 3, 0)[0];
        assert!(edge_bg > 0 && edge_bg < edge_fg && edge_fg < 255);

        // Invert matte flips foreground/background.
        let inverted = &run_all(
            NodeParams::ChromaKey {
                key_r: 0.0,
                key_g: 177.0,
                key_b: 64.0,
                similarity: 25.0,
                smoothness: 10.0,
                spill: 0.0,
                clip_black: 20.0,
                clip_white: 80.0,
                choke: 0.0,
                feather: 0.0,
                invert_matte: true,
            },
            images,
        )[&SocketKey::BW];
        assert_eq!(pixel(inverted, 0, 0)[0], 255);
        assert_eq!(pixel(inverted, 4, 0)[0], 0);
    }

    #[test]
    fn blur_and_resize_and_multiply_preserve_clean_alpha_edges() {
        // 1. GaussianBlur on a yellow block surrounded by transparent black keeps yellow RGB.
        let mut src = vec![0u8; 5 * 5 * 4];
        for y in 1..4 {
            for x in 1..4 {
                let o = (y * 5 + x) * 4;
                src[o..o + 4].copy_from_slice(&[255, 220, 0, 255]);
            }
        }
        let mut blur_in = HashMap::new();
        blur_in.insert(
            SocketKey::IMAGE,
            std::sync::Arc::new(DecodedImage::new_rgba(
                5,
                5,
                std::sync::Arc::<[u8]>::from(src),
            )),
        );
        let blurred = run(
            NodeParams::Filters {
                filter: FilterMode::GaussianBlur,
                radius: 1.5,
            },
            blur_in,
        );
        let edge = pixel(&blurred, 0, 2);
        assert!(edge[3] > 0 && edge[3] < 255);
        assert!(
            edge[0] >= 250 && edge[1] >= 215 && edge[2] <= 5,
            "blur darkened transparent edge: {edge:?}"
        );

        // 2. ResizeImage (Triangle) on yellow + transparent black keeps yellow RGB on fringe.
        let mut resize_in = HashMap::new();
        resize_in.insert(
            SocketKey::IMAGE,
            stripe(&[
                [255, 220, 0, 255],
                [255, 220, 0, 255],
                [0, 0, 0, 0],
                [0, 0, 0, 0],
            ]),
        );
        let cancel = AtomicBool::new(false);
        let resize_params = NodeParams::ResizeImage {
            filter: ResizeFilter::Triangle,
            fit: duckx_core::ResizeFit::Pixels,
            width: 3,
            height: 1,
            scale: 100.0,
            long_edge: 1920,
            lock_ratio: false,
        };
        let resize_req = PixelRequest {
            images: &resize_in,
            params: &resize_params,
            resize_to: Some((3, 1)),
            color_size: (4, 4),
            rgb_size: (3, 1),
            blank_size: (1, 1),
            pixel_scale: 1.0,
            buffer_scale: 1.0,
            resolution: EvalResolution::Full,
            noise_full: None,
            tile_target: None,
            tile_full_src: None,
            cancel: &cancel,
        };
        let resized = apply(&resize_req).unwrap().unwrap().pop().unwrap().1;
        let mid = pixel(&resized, 1, 0);
        assert!(mid[3] > 0 && mid[3] < 255);
        assert!(
            mid[0] >= 250 && mid[1] >= 215 && mid[2] <= 5,
            "resize darkened transparent edge: {mid:?}"
        );

        // 3. BlendingEffect::Multiply over transparent and semi-transparent base does not turn black.
        let mut blend_over_transparent = HashMap::new();
        blend_over_transparent.insert(SocketKey::IMAGE_A, solid_img(1, 1, [0, 0, 0, 0]));
        blend_over_transparent.insert(SocketKey::IMAGE_B, solid_img(1, 1, [255, 220, 0, 255]));
        let out_t = run(
            NodeParams::BlendingEffect {
                layers: vec![
                    BlendLayer::default(),
                    BlendLayer {
                        mode: BlendMode::Multiply,
                        opacity: 100.0,
                        ..BlendLayer::default()
                    },
                ],
            },
            blend_over_transparent,
        );
        assert_eq!(pixel(&out_t, 0, 0), [255, 220, 0, 255]);

        let mut blend_over_semi = HashMap::new();
        blend_over_semi.insert(SocketKey::IMAGE_A, solid_img(1, 1, [255, 255, 255, 128]));
        blend_over_semi.insert(SocketKey::IMAGE_B, solid_img(1, 1, [255, 220, 0, 255]));
        let out_s = run(
            NodeParams::BlendingEffect {
                layers: vec![
                    BlendLayer::default(),
                    BlendLayer {
                        mode: BlendMode::Multiply,
                        opacity: 100.0,
                        ..BlendLayer::default()
                    },
                ],
            },
            blend_over_semi,
        );
        assert_eq!(pixel(&out_s, 0, 0), [255, 220, 0, 255]);
    }

    #[test]
    fn color_and_color_ramp_eval_rgba_and_alpha() {
        let cancel = AtomicBool::new(false);
        let empty = HashMap::new();
        let color_out = apply(&PixelRequest {
            images: &empty,
            params: &NodeParams::Color {
                r: 1.0,
                g: 0.5,
                b: 0.0,
                a: 0.5,
                is_gradient: false,
                gradient: BlankGradient::default(),
            },
            resize_to: None,
            color_size: (4, 4),
            rgb_size: (4, 4),
            blank_size: (1, 1),
            pixel_scale: 1.0,
            buffer_scale: 1.0,
            resolution: EvalResolution::Full,
            noise_full: None,
            tile_target: None,
            tile_full_src: None,
            cancel: &cancel,
        })
        .unwrap()
        .unwrap();
        assert_eq!(color_out.len(), 1);
        assert_eq!(color_out[0].0, SocketKey::IMAGE);
        assert_eq!(pixel(&color_out[0].1, 0, 0), [255, 128, 0, 128]);

        // Image wired into ColorRamp Factor: black -> (0,0,0,0), white -> (255,0,0,255)
        let ramp = duckx_core::ColorRampParams {
            stops: vec![
                duckx_core::ColorRampStop::new(0.0, 0.0, 0.0, 0.0, 0.0),
                duckx_core::ColorRampStop::new(1.0, 1.0, 0.0, 0.0, 1.0),
            ],
            ..Default::default()
        };
        let mut fac_img = DecodedImage {
            width: 2,
            height: 1,
            rgba: vec![0, 0, 0, 255, 255, 255, 255, 255].into(),
            extra_channels: Vec::new(),
        };
        let _ = &mut fac_img;
        let mut images = HashMap::new();
        images.insert(SocketKey::FACTOR, std::sync::Arc::new(fac_img));
        let ramp_out = apply(&PixelRequest {
            images: &images,
            params: &NodeParams::ColorRamp(ramp),
            resize_to: None,
            color_size: (4, 4),
            rgb_size: (4, 4),
            blank_size: (1, 1),
            pixel_scale: 1.0,
            buffer_scale: 1.0,
            resolution: EvalResolution::Full,
            noise_full: None,
            tile_target: None,
            tile_full_src: None,
            cancel: &cancel,
        })
        .unwrap()
        .unwrap();
        assert_eq!(ramp_out.len(), 2);
        let img = &ramp_out.iter().find(|(k, _)| *k == SocketKey::IMAGE).unwrap().1;
        let alpha = &ramp_out.iter().find(|(k, _)| *k == SocketKey::ALPHA).unwrap().1;
        assert_eq!((img.width, img.height), (2, 1));
        assert_eq!(pixel(img, 0, 0), [0, 0, 0, 0]);
        assert_eq!(pixel(img, 1, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(alpha, 0, 0), [0, 0, 0, 255]);
        assert_eq!(pixel(alpha, 1, 0), [255, 255, 255, 255]);
    }

}
