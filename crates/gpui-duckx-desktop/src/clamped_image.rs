//! Edge-clamped image painting helpers for GPUI `RenderImage`s.
//!
//! GPUI packs `RenderImage`s up to `512x512` into a shared atlas with zero
//! border padding and un-inset tile UVs. Hardware linear filtering can sample
//! outside a tile into `(0, 0, 0, 0)` or neighboring tiles. When an uploaded
//! BGRA texture has an edge-clamped `edge_pad`-texel border around its interior,
//! [`clamped_image_bounds`] expands `image_bounds` by `edge_pad` source texels
//! on each side so `Window::paint_image` selects the exact interior `sub_tile`
//! surrounded by duplicated edge texels.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Bounds, Corners, DevicePixels, IntoElement, ObjectFit, ParentElement as _, Pixels, RenderImage,
    RenderOnce, Size, Styled as _, Window, canvas, div, point, px, size,
};

/// Returns the unpadded interior pixel size of a `RenderImage` whose frame
/// includes `edge_pad` duplicated border texels on each side.
pub fn clamped_content_size(frame_size: Size<DevicePixels>, edge_pad: u32) -> Size<DevicePixels> {
    let pad2 = edge_pad.saturating_mul(2) as i32;
    if edge_pad > 0 && frame_size.width.0 > pad2 && frame_size.height.0 > pad2 {
        size(
            DevicePixels(frame_size.width.0 - pad2),
            DevicePixels(frame_size.height.0 - pad2),
        )
    } else {
        frame_size
    }
}

/// Expands `bounds` outward by `edge_pad` source texels on each side so
/// `Window::paint_image(bounds, image_bounds, ...)` maps `bounds` to the
/// interior `[edge_pad .. frame_w - edge_pad, edge_pad .. frame_h - edge_pad]`
/// sub-tile inside GPUI's texture atlas.
pub fn clamped_image_bounds(
    bounds: Bounds<Pixels>,
    frame_size: Size<DevicePixels>,
    edge_pad: u32,
) -> Bounds<Pixels> {
    let pad2 = edge_pad.saturating_mul(2) as i32;
    if edge_pad == 0
        || frame_size.width.0 <= pad2
        || frame_size.height.0 <= pad2
        || bounds.size.width <= px(0.0)
        || bounds.size.height <= px(0.0)
    {
        return bounds;
    }
    let content_w = (frame_size.width.0 - pad2) as f32;
    let content_h = (frame_size.height.0 - pad2) as f32;
    let pad_x = bounds.size.width * (edge_pad as f32 / content_w);
    let pad_y = bounds.size.height * (edge_pad as f32 / content_h);
    Bounds {
        origin: point(bounds.origin.x - pad_x, bounds.origin.y - pad_y),
        size: size(
            bounds.size.width + pad_x * 2.0,
            bounds.size.height + pad_y * 2.0,
        ),
    }
}

/// Paints a specific `frame_index` of a `RenderImage` into `bounds` using
/// [`clamped_image_bounds`] so edge-padded textures sample only inside their duplicated border.
pub fn paint_clamped_image_frame(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    corner_radii: Corners<Pixels>,
    image: Arc<RenderImage>,
    frame_index: usize,
    edge_pad: u32,
) {
    let frame = frame_index.min(image.frame_count().saturating_sub(1));
    let image_bounds = clamped_image_bounds(bounds, image.size(frame), edge_pad);
    let _ = window.paint_image(bounds, image_bounds, corner_radii, image, frame, false);
}

/// Paints frame `0` of a `RenderImage` into `bounds` using [`clamped_image_bounds`] so
/// edge-padded textures sample only inside their duplicated border.
pub fn paint_clamped_image(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    corner_radii: Corners<Pixels>,
    image: Arc<RenderImage>,
    edge_pad: u32,
) {
    paint_clamped_image_frame(window, bounds, corner_radii, image, 0, edge_pad);
}

/// Element wrapper for painting an edge-clamped `RenderImage` with [`ObjectFit`],
/// opacity, optional corner radii, and multi-frame index selection.
#[derive(IntoElement)]
pub struct ClampedImage {
    image: Arc<RenderImage>,
    frame_index: usize,
    edge_pad: u32,
    object_fit: ObjectFit,
    opacity: f32,
    corner_radii: Corners<Pixels>,
}

impl ClampedImage {
    pub fn new(image: Arc<RenderImage>) -> Self {
        Self {
            image,
            frame_index: 0,
            edge_pad: 0,
            object_fit: ObjectFit::Contain,
            opacity: 1.0,
            corner_radii: Corners::all(px(0.0)),
        }
    }

    pub fn frame_index(mut self, frame_index: usize) -> Self {
        self.frame_index = frame_index;
        self
    }

    pub fn edge_pad(mut self, edge_pad: u32) -> Self {
        self.edge_pad = edge_pad;
        self
    }

    pub fn object_fit(mut self, object_fit: ObjectFit) -> Self {
        self.object_fit = object_fit;
        self
    }

    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    pub fn corner_radii(mut self, corner_radii: Corners<Pixels>) -> Self {
        self.corner_radii = corner_radii;
        self
    }
}

impl RenderOnce for ClampedImage {
    fn render(self, _window: &mut Window, _cx: &mut gpui::App) -> impl IntoElement {
        let opacity = self.opacity.clamp(0.0, 1.0);
        let image = self.image;
        let frame_index = self.frame_index.min(image.frame_count().saturating_sub(1));
        let edge_pad = self.edge_pad;
        let object_fit = self.object_fit;
        let corner_radii = self.corner_radii;

        div()
            .size_full()
            .when(opacity < 0.999, |d| d.opacity(opacity))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        if opacity <= 0.001
                            || bounds.size.width <= px(0.0)
                            || bounds.size.height <= px(0.0)
                        {
                            return;
                        }
                        let frame_size = image.size(frame_index);
                        let content_size = clamped_content_size(frame_size, edge_pad);
                        if content_size.width.0 <= 0 || content_size.height.0 <= 0 {
                            return;
                        }
                        let fitted = object_fit.get_bounds(bounds, content_size);
                        let visible = bounds.intersect(&fitted);
                        if visible.size.width <= px(0.0) || visible.size.height <= px(0.0) {
                            return;
                        }
                        let image_bounds = clamped_image_bounds(fitted, frame_size, edge_pad);
                        let _ = window.paint_image(
                            visible,
                            image_bounds,
                            corner_radii,
                            Arc::clone(&image),
                            frame_index,
                            false,
                        );
                    },
                )
                .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn simulate_gpui_sub_tile(
        visible_bounds: Bounds<Pixels>,
        image_bounds: Bounds<Pixels>,
        tile_origin: (i32, i32),
        frame_size: Size<DevicePixels>,
    ) -> (i32, i32, i32, i32) {
        let x_offset_ratio =
            (visible_bounds.origin.x - image_bounds.origin.x) / image_bounds.size.width;
        let y_offset_ratio =
            (visible_bounds.origin.y - image_bounds.origin.y) / image_bounds.size.height;
        let width_ratio = visible_bounds.size.width / image_bounds.size.width;
        let height_ratio = visible_bounds.size.height / image_bounds.size.height;

        let tile_width = frame_size.width.0;
        let tile_height = frame_size.height.0;
        let sub_origin_x = tile_origin.0 + (x_offset_ratio * tile_width as f32).round() as i32;
        let sub_origin_y = tile_origin.1 + (y_offset_ratio * tile_height as f32).round() as i32;
        let sub_width = (width_ratio * tile_width as f32).round() as i32;
        let sub_height = (height_ratio * tile_height as f32).round() as i32;
        (sub_origin_x, sub_origin_y, sub_width, sub_height)
    }

    #[test]
    fn clamped_image_bounds_maps_gpui_sub_tile_to_exact_interior() {
        // 70x68 padded to 72x70, rendered at fractional screen size.
        let frame_70 = size(DevicePixels(72), DevicePixels(70));
        let bounds = Bounds::new(point(px(100.0), px(50.0)), size(px(116.0), px(112.7)));
        let img_bounds = clamped_image_bounds(bounds, frame_70, 1);
        let sub = simulate_gpui_sub_tile(bounds, img_bounds, (128, 256), frame_70);
        assert_eq!(sub, (129, 257, 70, 68));
        assert_eq!(
            clamped_content_size(frame_70, 1),
            size(DevicePixels(70), DevicePixels(68))
        );

        // 1x1 padded to 3x3.
        let frame_1 = size(DevicePixels(3), DevicePixels(3));
        let sub_1 = simulate_gpui_sub_tile(
            bounds,
            clamped_image_bounds(bounds, frame_1, 1),
            (10, 20),
            frame_1,
        );
        assert_eq!(sub_1, (11, 21, 1, 1));
    }

    #[test]
    fn clamped_image_bounds_falls_back_when_unpadded_or_too_small() {
        let bounds = Bounds::new(point(px(10.0), px(20.0)), size(px(40.0), px(30.0)));
        assert_eq!(
            clamped_image_bounds(bounds, size(DevicePixels(72), DevicePixels(70)), 0),
            bounds
        );
        assert_eq!(
            clamped_image_bounds(bounds, size(DevicePixels(1), DevicePixels(1)), 1),
            bounds
        );
        assert_eq!(
            clamped_content_size(size(DevicePixels(1), DevicePixels(1)), 1),
            size(DevicePixels(1), DevicePixels(1))
        );
    }
}
