//! Depth of Field pixel op. One process-wide OpenDefocus renderer is reused.
//!
//! Straight RGBA becomes premultiplied linear floats for the library, and the
//! premultiplied result comes back to straight u8. A missing depth map uses 2D
//! mode, where Size is a uniform blur radius.

use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock};

use ndarray::{Array2, Array3};
use opendefocus::OpenDefocusRenderer;
use opendefocus::datamodel::circle_of_confusion::Math;
use opendefocus::datamodel::defocus::DefocusMode;
use opendefocus::datamodel::render::Quality;
use opendefocus::datamodel::{Settings, UVector2};

use duckx_core::{BokehShape, LensEffects};

use crate::decode::DecodedImage;
use crate::node_ops::PixelRequest;

const DEVICE_ERROR_PREFIX: &str = "depth of field device: ";

/// Rec.709 luma of one depth pixel, in the range OpenDefocus accepts.
///
/// Transparent pixels stay on the focal plane so a hole stays sharp. Every
/// other sample is clamped away from 0, which the circle-of-confusion math
/// treats as a far distance of 9999.
pub(crate) fn depth_sample(rgba: [u8; 4], focus: f32) -> f32 {
    let focus = focus.clamp(0.0, 1.0);
    if rgba[3] == 0 {
        return focus;
    }
    let luma =
        (0.2126 * rgba[0] as f32 + 0.7152 * rgba[1] as f32 + 0.0722 * rgba[2] as f32) / 255.0;
    luma.clamp(0.001, 1.0)
}

pub(crate) fn render(
    req: &PixelRequest<'_>,
    bokeh: BokehShape,
    focus: f32,
    range: f32,
    size: f32,
    max_size: Option<f32>,
    lens: LensEffects,
) -> Result<Option<DecodedImage>, String> {
    let src = req
        .images
        .get(&duckx_core::SocketKey::IMAGE)
        .map(|img| img.as_ref())
        .ok_or_else(|| "No image connected".to_string())?;
    if req.cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let depth = req
        .images
        .get(&duckx_core::SocketKey::DEPTH)
        .map(|img| img.as_ref());
    let mut color = straight_to_premul(src)?;
    let depth_plane = depth.map(|img| depth_plane(img, src.width, src.height, focus, size));
    let mode = if depth_plane.is_some() {
        DefocusMode::Depth
    } else {
        DefocusMode::Twod
    };
    if req.cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let settings = shot_settings(
        src.width,
        src.height,
        bokeh,
        focus,
        range,
        size,
        max_size,
        lens,
        req.pixel_scale,
        mode,
    );
    with_renderer(|renderer| {
        if req.cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        pollster::block_on(renderer.render(settings, color.view_mut(), depth_plane, None))
            .map_err(|err| err.to_string())?;
        Ok(Some(premul_to_straight(src.width, src.height, &color)))
    })
}

fn shot_settings(
    width: u32,
    height: u32,
    bokeh: BokehShape,
    focus: f32,
    range: f32,
    size: f32,
    max_size: Option<f32>,
    lens: LensEffects,
    pixel_scale: f32,
    mode: DefocusMode,
) -> Settings {
    let mut settings = Settings::default();
    settings.defocus.set_defocus_mode(mode);
    settings.defocus.circle_of_confusion.set_math(Math::Real);
    settings.defocus.circle_of_confusion.focal_plane = focus;
    settings.defocus.circle_of_confusion.size = size;
    let cap = max_size
        .filter(|value| value.is_finite())
        .unwrap_or(size)
        .clamp(0.0, 128.0);
    settings.defocus.circle_of_confusion.max_size = cap;
    settings.defocus.circle_of_confusion.protect = if range.is_finite() {
        range.clamp(0.0, 1.0)
    } else {
        0.0
    };
    apply_bokeh(&mut settings, bokeh);
    apply_lens(&mut settings, lens);
    settings.render.resolution = UVector2 {
        x: width,
        y: height,
    };
    settings.render.gui = true;
    let quality = if pixel_scale < 0.999 {
        Quality::Fast
    } else {
        Quality::Accurate
    };
    settings.render.set_quality(quality);
    settings.render.set_farm_quality(quality);
    settings
}

fn apply_bokeh(settings: &mut Settings, shape: BokehShape) {
    use opendefocus::datamodel::bokeh_creator::FilterType;
    use opendefocus::datamodel::render::FilterMode;
    match shape {
        BokehShape::Circle => settings.render.filter.set_mode(FilterMode::Simple),
        BokehShape::Disc => {
            settings.render.filter.set_mode(FilterMode::BokehCreator);
            settings.bokeh.set_filter_type(FilterType::Disc);
        }
        BokehShape::Blades => {
            settings.render.filter.set_mode(FilterMode::BokehCreator);
            settings.bokeh.set_filter_type(FilterType::Blade);
        }
    }
}

/// Turns on a lens artifact when its amount is above zero. Gamma, softness, and
/// barndoor sides stay at the library defaults.
fn apply_lens(settings: &mut Settings, lens: LensEffects) {
    let amount = |value: f32| value.is_finite() && value > 0.0;
    if amount(lens.catseye) {
        settings.non_uniform.catseye.enable = true;
        settings.non_uniform.catseye.amount = lens.catseye;
    }
    if amount(lens.astigmatism) {
        settings.non_uniform.astigmatism.enable = true;
        settings.non_uniform.astigmatism.amount = lens.astigmatism;
    }
    if amount(lens.barndoors) {
        settings.non_uniform.barndoors.enable = true;
        settings.non_uniform.barndoors.amount = lens.barndoors;
    }
    if amount(lens.axial) {
        use opendefocus::datamodel::non_uniform::AxialAberrationType;
        settings.non_uniform.axial_aberration.enable = true;
        settings.non_uniform.axial_aberration.amount = lens.axial;
        let colors = match lens.axial_colors {
            duckx_core::AxialFringe::RedBlue => AxialAberrationType::RedBlue,
            duckx_core::AxialFringe::BlueYellow => AxialAberrationType::BlueYellow,
            duckx_core::AxialFringe::GreenPurple => AxialAberrationType::GreenPurple,
        };
        settings.non_uniform.axial_aberration.set_color_type(colors);
    }
    settings.non_uniform.eclipsed_bokeh = lens.eclipsed;
}

fn with_renderer<T>(
    body: impl FnOnce(&OpenDefocusRenderer) -> Result<T, String>,
) -> Result<T, String> {
    static SLOT: OnceLock<Mutex<Option<OpenDefocusRenderer>>> = OnceLock::new();
    let slot = SLOT.get_or_init(|| Mutex::new(None));
    let mut guard = slot.lock().unwrap_or_else(|poison| poison.into_inner());
    if guard.is_none() {
        let mut settings = Settings::default();
        let renderer = pollster::block_on(OpenDefocusRenderer::new(&mut settings))
            .map_err(|err| format!("{DEVICE_ERROR_PREFIX}{err}"))?;
        *guard = Some(renderer);
    }
    let Some(renderer) = guard.as_ref() else {
        return Err(format!("{DEVICE_ERROR_PREFIX}renderer was not stored"));
    };
    body(renderer)
}

fn straight_to_premul(src: &DecodedImage) -> Result<Array3<f32>, String> {
    let width = src.width as usize;
    let height = src.height as usize;
    let needed = width.saturating_mul(height).saturating_mul(4);
    if width == 0 || height == 0 || src.rgba.len() < needed {
        return Err("Corrupt image buffer".to_string());
    }
    let mut image = Array3::<f32>::zeros((height, width, 4));
    for y in 0..height {
        for x in 0..width {
            let i = (y * width + x) * 4;
            let alpha = src.rgba[i + 3] as f32 / 255.0;
            image[[y, x, 0]] = src.rgba[i] as f32 / 255.0 * alpha;
            image[[y, x, 1]] = src.rgba[i + 1] as f32 / 255.0 * alpha;
            image[[y, x, 2]] = src.rgba[i + 2] as f32 / 255.0 * alpha;
            image[[y, x, 3]] = alpha;
        }
    }
    Ok(image)
}

fn premul_to_straight(width: u32, height: u32, image: &Array3<f32>) -> DecodedImage {
    let mut rgba = vec![0u8; width as usize * height as usize * 4];
    for y in 0..height as usize {
        for x in 0..width as usize {
            let i = (y * width as usize + x) * 4;
            let alpha = image[[y, x, 3]];
            if alpha <= 1.0 / 512.0 {
                continue;
            }
            rgba[i] = unpremul(image[[y, x, 0]], alpha);
            rgba[i + 1] = unpremul(image[[y, x, 1]], alpha);
            rgba[i + 2] = unpremul(image[[y, x, 2]], alpha);
            rgba[i + 3] = (alpha * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    DecodedImage::new_rgba(width, height, rgba.into())
}

fn unpremul(channel: f32, alpha: f32) -> u8 {
    ((channel / alpha) * 255.0).round().clamp(0.0, 255.0) as u8
}

fn depth_plane(
    depth: &DecodedImage,
    width: u32,
    height: u32,
    focus: f32,
    size: f32,
) -> Array2<f32> {
    let mut plane = Array2::<f32>::zeros((height as usize, width as usize));
    for y in 0..height {
        for x in 0..width {
            plane[[y as usize, x as usize]] = depth_at(depth, x, y, width, height, focus, size);
        }
    }
    plane
}

/// Depth that Real circle-of-confusion math maps to about 0.7px behind `focus`.
///
/// OpenDefocus 0.3.4 treats a circle of confusion of 0 as foreground. A uniform
/// background beside that pixel then stays sharp. This depth is still under the
/// gather's full-blur ramp, so the focal sample stays visually sharp.
fn just_behind(focus: f32, size: f32) -> f32 {
    let focus = focus.clamp(0.0, 1.0);
    if !(size > 0.7) {
        return focus;
    }
    let z = focus / (1.0 - 0.7 / size);
    z.clamp(0.001, 1.0)
}

fn depth_at(
    depth: &DecodedImage,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    focus: f32,
    size: f32,
) -> f32 {
    if depth.width == 0 || depth.height == 0 {
        return focus.clamp(0.0, 1.0);
    }
    let sx = if depth.width == width {
        x
    } else {
        nearest(x, width, depth.width)
    };
    let sy = if depth.height == height {
        y
    } else {
        nearest(y, height, depth.height)
    };
    let i = (sy as usize * depth.width as usize + sx as usize) * 4;
    if i + 3 >= depth.rgba.len() {
        return focus.clamp(0.0, 1.0);
    }
    let sample = depth_sample(
        [
            depth.rgba[i],
            depth.rgba[i + 1],
            depth.rgba[i + 2],
            depth.rgba[i + 3],
        ],
        focus,
    );
    // Holes stay on the focal value. An opaque sample that is exactly the
    // focal plane is moved just behind it so the far layer can blur.
    if depth.rgba[i + 3] > 0 && (sample - focus.clamp(0.0, 1.0)).abs() <= 1.0e-5 {
        return just_behind(focus, size);
    }
    sample
}

fn nearest(pos: u32, src_extent: u32, dst_extent: u32) -> u32 {
    let scaled = ((pos as f32 + 0.5) * dst_extent as f32 / src_extent.max(1) as f32).floor();
    scaled.clamp(0.0, dst_extent.saturating_sub(1) as f32) as u32
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use duckx_core::{BokehShape, NodeParams, SocketKey};

    use super::depth_sample;
    use crate::decode::DecodedImage;
    use crate::node_ops::{self, PixelRequest};

    #[test]
    fn depth_of_field_remap_maps_white_black_and_transparent() {
        assert!((depth_sample([255, 255, 255, 255], 0.2) - 1.0).abs() < 1e-5);
        assert!((depth_sample([0, 0, 0, 255], 0.2) - 0.001).abs() < 1e-6);
        assert!((depth_sample([255, 0, 0, 0], 0.2) - 0.2).abs() < 1e-6);
    }

    #[test]
    fn depth_of_field_gpu_keeps_the_focused_side_closer_to_its_color() -> Result<(), String> {
        let mut color = vec![0u8; 8 * 8 * 4];
        let mut depth = vec![0u8; 8 * 8 * 4];
        for y in 0..8 {
            for x in 0..8 {
                let i = (y * 8 + x) * 4;
                if x < 4 {
                    color[i..i + 4].copy_from_slice(&[255, 0, 0, 255]);
                    depth[i..i + 4].copy_from_slice(&[51, 51, 51, 255]);
                } else {
                    color[i..i + 4].copy_from_slice(&[0, 255, 0, 255]);
                    depth[i..i + 4].copy_from_slice(&[204, 204, 204, 255]);
                }
            }
        }
        let mut images = HashMap::new();
        images.insert(
            SocketKey::IMAGE,
            Arc::new(DecodedImage::new_rgba(8, 8, color.into())),
        );
        images.insert(
            SocketKey::DEPTH,
            Arc::new(DecodedImage::new_rgba(8, 8, depth.into())),
        );
        let params = NodeParams::DepthOfField {
            bokeh: BokehShape::Circle,
            focus: 0.2,
            range: 0.0,
            size: 12.0,
            max_size: None,
            lens: duckx_core::LensEffects::default(),
        };
        let cancel = AtomicBool::new(false);
        let request = PixelRequest {
            images: &images,
            params: &params,
            resize_to: None,
            rgb_size: (8, 8),
            blank_size: (8, 8),
            pixel_scale: 1.0,
            cancel: &cancel,
        };
        let produced = match node_ops::apply(&request) {
            Err(err) if err.starts_with(super::DEVICE_ERROR_PREFIX) => {
                eprintln!("skipping depth of field gpu test: {err}");
                return Ok(());
            }
            other => other?,
        };
        let Some(produced) = produced else {
            return Err("depth of field returned no image".to_string());
        };
        let image = &produced
            .iter()
            .find(|(socket, _)| *socket == SocketKey::IMAGE)
            .ok_or("depth of field returned no image socket")?
            .1;
        assert_eq!((image.width, image.height), (8, 8));
        // The far gather mixes at the silhouette. Deeper background keeps its color.
        let left = pixel(image, 1, 3);
        let right = pixel(image, 4, 3);
        let left_to_red = rgb_distance(left, [255, 0, 0]);
        let right_to_green = rgb_distance(right, [0, 255, 0]);
        assert!(
            left_to_red < right_to_green,
            "left {left:?} distance {left_to_red} vs right {right:?} distance {right_to_green} row {:?}",
            (0..8).map(|x| pixel(image, x, 3)).collect::<Vec<_>>()
        );
        Ok(())
    }

    /// Catseye cuts bokeh toward the frame edge. A corner highlight must move
    /// by more than a few gray levels when the amount goes from off to full.
    #[test]
    fn depth_of_field_catseye_changes_a_corner_highlight() -> Result<(), String> {
        let side = 64u32;
        let mut color = vec![0u8; (side * side * 4) as usize];
        for y in 4..18 {
            for x in 4..18 {
                let i = ((y * side + x) * 4) as usize;
                color[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let mut depth = vec![0u8; color.len()];
        for pixel in depth.chunks_exact_mut(4) {
            pixel.copy_from_slice(&[255, 255, 255, 255]);
        }
        let Some(plain) =
            render_highlight(side, &color, &depth, duckx_core::LensEffects::default())?
        else {
            return Ok(());
        };
        let mut catseye = duckx_core::LensEffects::default();
        catseye.catseye = 1.0;
        let Some(cut) = render_highlight(side, &color, &depth, catseye)? else {
            return Ok(());
        };
        let max_delta = plain
            .iter()
            .zip(cut.iter())
            .map(|(left, right)| left.abs_diff(*right))
            .max()
            .unwrap_or(0);
        assert!(
            max_delta >= 8,
            "catseye max delta {max_delta} is too small to see"
        );
        Ok(())
    }

    /// Depth 0.4 sits inside the band of Range 1 around Focus 0.5, and outside Range 0.
    #[test]
    fn depth_of_field_range_holds_nearby_depth_sharp() -> Result<(), String> {
        let side = 48u32;
        let (color, depth) = square_on_depth(side, 16, 32, 102);
        let Some(tight) = render_dof(side, &color, &depth, 0.5, 0.0, 20.0, None)? else {
            return Ok(());
        };
        let Some(wide) = render_dof(side, &color, &depth, 0.5, 1.0, 20.0, None)? else {
            return Ok(());
        };
        let tight_px = channel(&tight, side, 15, 24);
        let wide_px = channel(&wide, side, 15, 24);
        assert!(
            tight_px >= wide_px.saturating_add(8),
            "range should keep the neighbor dark: tight {tight_px} wide {wide_px}"
        );
        Ok(())
    }

    /// An explicit Max below Size stops the blur from reaching as far as Size alone.
    #[test]
    fn depth_of_field_max_size_limits_the_blur() -> Result<(), String> {
        let side = 64u32;
        let (color, depth) = square_on_depth(side, 16, 32, 255);
        let Some(open) = render_dof(side, &color, &depth, 0.2, 0.0, 40.0, None)? else {
            return Ok(());
        };
        let Some(capped) = render_dof(side, &color, &depth, 0.2, 0.0, 40.0, Some(2.0))? else {
            return Ok(());
        };
        let open_px = channel(&open, side, 44, 24);
        let capped_px = channel(&capped, side, 44, 24);
        assert!(
            open_px >= capped_px.saturating_add(8),
            "max should stop the blur: open {open_px} capped {capped_px}"
        );
        Ok(())
    }

    fn square_on_depth(side: u32, x0: u32, x1: u32, depth_byte: u8) -> (Vec<u8>, Vec<u8>) {
        let mut color = vec![0u8; (side * side * 4) as usize];
        for y in x0..x1 {
            for x in x0..x1 {
                let i = ((y * side + x) * 4) as usize;
                color[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let mut depth = vec![0u8; color.len()];
        for pixel in depth.chunks_exact_mut(4) {
            pixel.copy_from_slice(&[depth_byte, depth_byte, depth_byte, 255]);
        }
        (color, depth)
    }

    fn channel(rgba: &[u8], side: u32, x: u32, y: u32) -> u8 {
        rgba[((y * side + x) * 4) as usize]
    }

    fn render_dof(
        side: u32,
        color: &[u8],
        depth: &[u8],
        focus: f32,
        range: f32,
        size: f32,
        max_size: Option<f32>,
    ) -> Result<Option<Vec<u8>>, String> {
        let mut images = HashMap::new();
        images.insert(
            SocketKey::IMAGE,
            Arc::new(DecodedImage::new_rgba(side, side, color.to_vec().into())),
        );
        images.insert(
            SocketKey::DEPTH,
            Arc::new(DecodedImage::new_rgba(side, side, depth.to_vec().into())),
        );
        let params = NodeParams::DepthOfField {
            bokeh: BokehShape::Circle,
            focus,
            range,
            size,
            max_size,
            lens: duckx_core::LensEffects::default(),
        };
        let cancel = AtomicBool::new(false);
        let request = PixelRequest {
            images: &images,
            params: &params,
            resize_to: None,
            rgb_size: (side, side),
            blank_size: (side, side),
            pixel_scale: 1.0,
            cancel: &cancel,
        };
        let produced = match node_ops::apply(&request) {
            Err(err) if err.starts_with(super::DEVICE_ERROR_PREFIX) => {
                eprintln!("skipping depth of field gpu test: {err}");
                return Ok(None);
            }
            other => other?,
        };
        let Some(produced) = produced else {
            return Err("depth of field returned no image".to_string());
        };
        let image = &produced
            .iter()
            .find(|(socket, _)| *socket == SocketKey::IMAGE)
            .ok_or("depth of field returned no image socket")?
            .1;
        Ok(Some(image.rgba.to_vec()))
    }

    fn render_highlight(
        side: u32,
        color: &[u8],
        depth: &[u8],
        lens: duckx_core::LensEffects,
    ) -> Result<Option<Vec<u8>>, String> {
        let mut images = HashMap::new();
        images.insert(
            SocketKey::IMAGE,
            Arc::new(DecodedImage::new_rgba(side, side, color.to_vec().into())),
        );
        images.insert(
            SocketKey::DEPTH,
            Arc::new(DecodedImage::new_rgba(side, side, depth.to_vec().into())),
        );
        let params = NodeParams::DepthOfField {
            bokeh: BokehShape::Circle,
            focus: 0.05,
            range: 0.0,
            size: 20.0,
            max_size: None,
            lens,
        };
        let cancel = AtomicBool::new(false);
        let request = PixelRequest {
            images: &images,
            params: &params,
            resize_to: None,
            rgb_size: (side, side),
            blank_size: (side, side),
            pixel_scale: 1.0,
            cancel: &cancel,
        };
        let produced = match node_ops::apply(&request) {
            Err(err) if err.starts_with(super::DEVICE_ERROR_PREFIX) => {
                eprintln!("skipping catseye test: {err}");
                return Ok(None);
            }
            other => other?,
        };
        let Some(produced) = produced else {
            return Err("depth of field returned no image".to_string());
        };
        let image = &produced
            .iter()
            .find(|(socket, _)| *socket == SocketKey::IMAGE)
            .ok_or("depth of field returned no image socket")?
            .1;
        Ok(Some(image.rgba.to_vec()))
    }

    fn pixel(image: &DecodedImage, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * image.width + x) * 4) as usize;
        [
            image.rgba[i],
            image.rgba[i + 1],
            image.rgba[i + 2],
            image.rgba[i + 3],
        ]
    }

    fn rgb_distance(pixel: [u8; 4], rgb: [u8; 3]) -> f32 {
        let dr = pixel[0] as f32 - rgb[0] as f32;
        let dg = pixel[1] as f32 - rgb[1] as f32;
        let db = pixel[2] as f32 - rgb[2] as f32;
        (dr * dr + dg * dg + db * db).sqrt()
    }
}
