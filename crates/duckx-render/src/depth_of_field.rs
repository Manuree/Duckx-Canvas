//! Depth of Field pixel op, rendered by the clean-room engine in `duckx-dof`.
//!
//! Straight sRGB RGBA goes in and comes out. The engine blurs in linear light,
//! keeps premultiplied alpha internally, and reads the depth map as Rec.709 luma
//! (bigger is farther, transparent stays on the focal plane). A missing depth map
//! uses 2D mode, where Size is a uniform blur radius.
//!
//! Circle and Disc render as the analytic disc. Blades render as a polygon
//! inscribed in that disc. Axial fringe, when a depth map is present and Axial
//! is above zero, is three passes of that same blur with a per-channel circle
//! of confusion scale. Catseye, astigmatism, barndoors, and eclipsed stay on
//! the node and are not rendered.

use duckx_core::{AxialFringe, BokehShape, LensEffects};
use duckx_dof::{Aperture, AutoBackend, DofBackend, DofImage, DofSettings, Quality};

use crate::decode::DecodedImage;
use crate::node_ops::PixelRequest;

#[allow(clippy::too_many_arguments)]
pub(crate) fn render(
    req: &PixelRequest<'_>,
    bokeh: BokehShape,
    blades: u8,
    bokeh_rotation: f32,
    bokeh_roundness: f32,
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
    let depth = req
        .images
        .get(&duckx_core::SocketKey::DEPTH)
        .map(|img| img.as_ref());
    let image = DofImage {
        width: src.width,
        height: src.height,
        rgba: &src.rgba,
    };
    let depth_image = depth.map(|img| DofImage {
        width: img.width,
        height: img.height,
        rgba: &img.rgba,
    });
    let aperture = match bokeh {
        BokehShape::Circle | BokehShape::Disc => Aperture::Disc,
        BokehShape::Blades => Aperture::Blades {
            count: blades,
            rotation_deg: bokeh_rotation,
            roundness: bokeh_roundness,
        },
    };
    let backend = AutoBackend::default();
    let axial = depth_image.is_some() && lens.axial > 0.0;
    if !axial {
        let settings = shot_settings(
            focus,
            range,
            size,
            max_size,
            req.buffer_scale,
            aperture,
            0.0,
            0.0,
        );
        let rendered = backend
            .render(&image, depth_image.as_ref(), &settings, req.cancel)
            .map_err(|err| err.to_string())?;
        return Ok(rendered.map(|rgba| DecodedImage::new_rgba(src.width, src.height, rgba.into())));
    }
    let (bias_r, bias_g, bias_b) = axial_biases(lens.axial_colors);
    let mut passes = Vec::with_capacity(3);
    for bias in [bias_r, bias_g, bias_b] {
        let settings = shot_settings(
            focus,
            range,
            size,
            max_size,
            req.buffer_scale,
            aperture,
            lens.axial,
            bias,
        );
        match backend
            .render(&image, depth_image.as_ref(), &settings, req.cancel)
            .map_err(|err| err.to_string())?
        {
            Some(rgba) => passes.push(rgba),
            None => return Ok(None),
        }
    }
    let merged = duckx_dof::merge_axial_channels(&passes[0], &passes[1], &passes[2]);
    Ok(Some(DecodedImage::new_rgba(
        src.width,
        src.height,
        merged.into(),
    )))
}

fn axial_biases(colors: AxialFringe) -> (f32, f32, f32) {
    match colors {
        AxialFringe::RedBlue => (1.0, 0.0, -1.0),
        AxialFringe::BlueYellow => (-0.5, -0.5, 1.0),
        AxialFringe::GreenPurple => (-0.5, 1.0, -0.5),
    }
}

/// Sizes are authored in full-resolution pixels. `buffer_scale` is the ratio of
/// the image buffer to its full-resolution size, so a scaled preview blurs by
/// the same fraction of the picture as the final render.
fn shot_settings(
    focus: f32,
    range: f32,
    size: f32,
    max_size: Option<f32>,
    buffer_scale: f32,
    aperture: Aperture,
    axial_amount: f32,
    axial_bias: f32,
) -> DofSettings {
    let scale = if buffer_scale.is_finite() && buffer_scale > 0.0 {
        buffer_scale.min(1.0)
    } else {
        1.0
    };
    DofSettings {
        focus,
        range,
        size,
        max_size: max_size.filter(|value| value.is_finite()),
        scale,
        quality: if scale < 0.999 {
            Quality::Preview
        } else {
            Quality::High
        },
        linear_light: true,
        aperture,
        axial_amount,
        axial_bias,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use duckx_core::{BokehShape, NodeParams, SocketKey};

    use crate::decode::DecodedImage;
    use crate::node_ops::{self, PixelRequest};

    #[test]
    fn depth_of_field_remap_maps_white_black_and_transparent() {
        assert_eq!(duckx_dof::depth_luma([255, 255, 255, 255]), Some(1.0));
        let black = duckx_dof::depth_luma([0, 0, 0, 255]).unwrap_or(-1.0);
        assert!((black - 0.001).abs() < 1e-6);
        assert_eq!(duckx_dof::depth_luma([255, 0, 0, 0]), None);
    }

    #[test]
    fn depth_of_field_keeps_the_focused_side_sharp_and_unbled() -> Result<(), String> {
        let mut color = vec![0u8; 16 * 16 * 4];
        let mut depth = vec![0u8; 16 * 16 * 4];
        for y in 0..16 {
            for x in 0..16 {
                let i = (y * 16 + x) * 4;
                if x < 8 {
                    color[i..i + 4].copy_from_slice(&[255, 0, 0, 255]);
                    depth[i..i + 4].copy_from_slice(&[51, 51, 51, 255]);
                } else {
                    // Far side: green and black stripes, which blur to a mix.
                    let g = if x % 2 == 0 { 255 } else { 0 };
                    color[i..i + 4].copy_from_slice(&[0, g, 0, 255]);
                    depth[i..i + 4].copy_from_slice(&[204, 204, 204, 255]);
                }
            }
        }
        let image = render(16, &color, Some(&depth), 0.2, 0.0, 12.0, None, 1.0)?;
        for x in 0..8 {
            let p = pixel(&image, 16, x, 8);
            assert!(
                rgb_distance(p, [255, 0, 0]) <= 3.0,
                "focused side changed at {x}: {p:?}"
            );
        }
        for x in 8..16 {
            let p = pixel(&image, 16, x, 8);
            assert!(
                p[0] <= 3,
                "focused red bled into the far side at {x}: {p:?}"
            );
            assert!(
                p[1] > 20 && p[1] < 235,
                "far side not blurred at {x}: {p:?}"
            );
        }
        Ok(())
    }

    /// Catseye, astigmatism, barndoors, and eclipsed are stored and not rendered.
    /// Blades change a point light. Axial changes it when a depth map is present.
    #[test]
    fn depth_of_field_renders_blades_and_axial_only() -> Result<(), String> {
        let side = 48u32;
        let (color, depth) = point_on_depth(side, 220);
        let mut stored = duckx_core::LensEffects::default();
        stored.catseye = 1.0;
        stored.astigmatism = 0.8;
        stored.barndoors = 0.6;
        stored.eclipsed = true;
        let plain = render_params(
            side,
            &color,
            Some(&depth),
            &dof_params(
                BokehShape::Circle,
                5,
                0.0,
                0.0,
                0.2,
                0.0,
                12.0,
                None,
                duckx_core::LensEffects::default(),
            ),
            1.0,
        )?;
        let stored_only = render_params(
            side,
            &color,
            Some(&depth),
            &dof_params(
                BokehShape::Circle,
                5,
                0.0,
                0.0,
                0.2,
                0.0,
                12.0,
                None,
                stored,
            ),
            1.0,
        )?;
        assert_eq!(plain, stored_only);
        let disc = render_params(
            side,
            &color,
            Some(&depth),
            &dof_params(
                BokehShape::Disc,
                5,
                0.0,
                0.0,
                0.2,
                0.0,
                12.0,
                None,
                duckx_core::LensEffects::default(),
            ),
            1.0,
        )?;
        let round = render_params(
            side,
            &color,
            Some(&depth),
            &dof_params(
                BokehShape::Blades,
                5,
                20.0,
                1.0,
                0.2,
                0.0,
                12.0,
                None,
                duckx_core::LensEffects::default(),
            ),
            1.0,
        )?;
        assert_eq!(plain, disc);
        assert_eq!(plain, round);
        let bladed = render_params(
            side,
            &color,
            Some(&depth),
            &dof_params(
                BokehShape::Blades,
                4,
                0.0,
                0.0,
                0.2,
                0.0,
                12.0,
                None,
                stored,
            ),
            1.0,
        )?;
        assert_ne!(plain, bladed);
        let mut axial = stored;
        axial.axial = 1.0;
        axial.axial_colors = duckx_core::AxialFringe::RedBlue;
        let fringed = render_params(
            side,
            &color,
            Some(&depth),
            &dof_params(BokehShape::Circle, 5, 0.0, 0.0, 0.2, 0.0, 12.0, None, axial),
            1.0,
        )?;
        assert_ne!(plain, fringed);
        Ok(())
    }

    /// Depth 0.4 sits inside the band of Range 1 around Focus 0.5, and outside Range 0.
    #[test]
    fn depth_of_field_range_holds_nearby_depth_sharp() -> Result<(), String> {
        let side = 48u32;
        let (color, depth) = square_on_depth(side, 16, 32, 102);
        let tight = render(side, &color, Some(&depth), 0.5, 0.0, 20.0, None, 1.0)?;
        let wide = render(side, &color, Some(&depth), 0.5, 1.0, 20.0, None, 1.0)?;
        let tight_px = channel(&tight, side, 15, 24);
        let wide_px = channel(&wide, side, 15, 24);
        assert!(
            tight_px >= wide_px.saturating_add(8),
            "range should keep the neighbor dark: tight {tight_px} wide {wide_px}"
        );
        assert_eq!(wide_px, 0, "range 1 keeps the edge sharp");
        Ok(())
    }

    /// An explicit Max below Size stops the blur from reaching as far as Size alone.
    #[test]
    fn depth_of_field_max_size_limits_the_blur() -> Result<(), String> {
        let side = 64u32;
        let (color, depth) = square_on_depth(side, 16, 32, 255);
        let open = render(side, &color, Some(&depth), 0.2, 0.0, 40.0, None, 1.0)?;
        let capped = render(side, &color, Some(&depth), 0.2, 0.0, 40.0, Some(2.0), 1.0)?;
        let open_px = channel(&open, side, 44, 24);
        let capped_px = channel(&capped, side, 44, 24);
        assert!(
            open_px >= capped_px.saturating_add(8),
            "max should stop the blur: open {open_px} capped {capped_px}"
        );
        Ok(())
    }

    /// No depth map: Size is a uniform radius, and it shrinks with the buffer scale
    /// so a 50% preview blurs by the same fraction of the picture.
    #[test]
    fn depth_of_field_scales_size_with_the_buffer() -> Result<(), String> {
        let side = 64u32;
        let (color, _) = square_on_depth(side, 24, 40, 255);
        let full = render(side, &color, None, 0.5, 0.0, 8.0, None, 1.0)?;
        let preview = render(side, &color, None, 0.5, 0.0, 8.0, None, 0.5)?;
        // 6 px outside the square: inside an 8 px disc, outside a 4 px one.
        assert!(channel(&full, side, 18, 32) > 0);
        assert_eq!(channel(&preview, side, 18, 32), 0);
        Ok(())
    }

    #[test]
    fn depth_of_field_stops_when_cancelled() {
        let side = 16u32;
        let (color, depth) = square_on_depth(side, 4, 12, 255);
        let images = images(side, &color, Some(&depth));
        let params = dof_params(
            BokehShape::Circle,
            5,
            0.0,
            0.0,
            0.2,
            0.0,
            10.0,
            None,
            duckx_core::LensEffects::default(),
        );
        let cancel = AtomicBool::new(true);
        let request = request(&images, &params, side, 1.0, &cancel);
        assert!(matches!(node_ops::apply(&request), Ok(None)));
    }

    fn square_on_depth(side: u32, x0: u32, x1: u32, depth_byte: u8) -> (Vec<u8>, Vec<u8>) {
        let mut color = vec![0u8; (side * side * 4) as usize];
        for pixel in color.chunks_exact_mut(4) {
            pixel[3] = 255;
        }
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

    fn pixel(rgba: &[u8], side: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * side + x) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
    }

    fn rgb_distance(pixel: [u8; 4], rgb: [u8; 3]) -> f32 {
        let dr = pixel[0] as f32 - rgb[0] as f32;
        let dg = pixel[1] as f32 - rgb[1] as f32;
        let db = pixel[2] as f32 - rgb[2] as f32;
        (dr * dr + dg * dg + db * db).sqrt()
    }

    fn point_on_depth(side: u32, depth_byte: u8) -> (Vec<u8>, Vec<u8>) {
        let mut color = vec![0u8; (side * side * 4) as usize];
        for pixel in color.chunks_exact_mut(4) {
            pixel[3] = 255;
        }
        let c = side / 2;
        let i = ((c * side + c) * 4) as usize;
        color[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
        let mut depth = vec![0u8; color.len()];
        for pixel in depth.chunks_exact_mut(4) {
            pixel.copy_from_slice(&[depth_byte, depth_byte, depth_byte, 255]);
        }
        (color, depth)
    }

    #[allow(clippy::too_many_arguments)]
    fn dof_params(
        bokeh: BokehShape,
        blades: u8,
        bokeh_rotation: f32,
        bokeh_roundness: f32,
        focus: f32,
        range: f32,
        size: f32,
        max_size: Option<f32>,
        lens: duckx_core::LensEffects,
    ) -> NodeParams {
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
        }
    }

    fn images(
        side: u32,
        color: &[u8],
        depth: Option<&[u8]>,
    ) -> HashMap<SocketKey, Arc<DecodedImage>> {
        let mut images = HashMap::new();
        images.insert(
            SocketKey::IMAGE,
            Arc::new(DecodedImage::new_rgba(side, side, color.to_vec().into())),
        );
        if let Some(depth) = depth {
            images.insert(
                SocketKey::DEPTH,
                Arc::new(DecodedImage::new_rgba(side, side, depth.to_vec().into())),
            );
        }
        images
    }

    fn request<'a>(
        images: &'a HashMap<SocketKey, Arc<DecodedImage>>,
        params: &'a NodeParams,
        side: u32,
        buffer_scale: f32,
        cancel: &'a AtomicBool,
    ) -> PixelRequest<'a> {
        PixelRequest {
            images,
            params,
            resize_to: None,
            color_size: (512, 512),
            rgb_size: (side, side),
            blank_size: (side, side),
            pixel_scale: 1.0,
            buffer_scale,
            resolution: crate::node_eval::EvalResolution::Full,
            noise_full: None,
            tile_target: None,
            tile_full_src: None,
            cancel,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render(
        side: u32,
        color: &[u8],
        depth: Option<&[u8]>,
        focus: f32,
        range: f32,
        size: f32,
        max_size: Option<f32>,
        buffer_scale: f32,
    ) -> Result<Vec<u8>, String> {
        let params = dof_params(
            BokehShape::Circle,
            5,
            0.0,
            0.0,
            focus,
            range,
            size,
            max_size,
            duckx_core::LensEffects::default(),
        );
        render_params(side, color, depth, &params, buffer_scale)
    }

    fn render_params(
        side: u32,
        color: &[u8],
        depth: Option<&[u8]>,
        params: &NodeParams,
        buffer_scale: f32,
    ) -> Result<Vec<u8>, String> {
        let images = images(side, color, depth);
        let cancel = AtomicBool::new(false);
        let request = request(&images, params, side, buffer_scale, &cancel);
        let produced = node_ops::apply(&request)?.ok_or("depth of field returned no image")?;
        let image = &produced
            .iter()
            .find(|(socket, _)| *socket == SocketKey::IMAGE)
            .ok_or("depth of field returned no image socket")?
            .1;
        assert_eq!((image.width, image.height), (side, side));
        Ok(image.rgba.to_vec())
    }
}
