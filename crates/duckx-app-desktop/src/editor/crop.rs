//! Crop Image modal: normalized crop rect, live preview, and a new image object.

use gpui::{CursorStyle, ImageSource, MouseMoveEvent, MouseUpEvent, ObjectFit, StyledImage, img};
use image::imageops;

use super::output_place::encode_rgba_png;
use super::*;

const CROP_INITIAL_INSET: f32 = 0.1;
const CROP_MIN_SOURCE_PIXELS: f32 = 8.0;
const CROP_OUTPUT_GAP: f32 = 24.0;
const CROP_MODAL_MIN_WIDTH: f32 = 400.0;
const CROP_MODAL_MIN_HEIGHT: f32 = 280.0;
const CROP_MODAL_CHROME_HEIGHT: f32 = 124.0;
const CROP_MODAL_CHROME_WIDTH: f32 = 32.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CropRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

#[derive(Clone, Copy, Debug)]
enum CropDragKind {
    Body,
    Handle(ScaleHandle),
}

#[derive(Clone, Copy, Debug)]
struct CropDrag {
    kind: CropDragKind,
    start_cursor: Point<Pixels>,
    start_rect: CropRect,
    preview_size: Size<Pixels>,
    source_size: (u32, u32),
}

pub(super) struct CropUiState {
    object: Option<ObjectId>,
    rect: CropRect,
    drag: Option<CropDrag>,
    geometry: Option<ModalGeometry>,
}

impl Default for CropUiState {
    fn default() -> Self {
        Self {
            object: None,
            rect: CropRect::default_inset(),
            drag: None,
            geometry: None,
        }
    }
}

impl CropUiState {
    pub(super) fn is_open(&self) -> bool {
        self.object.is_some()
    }

    fn close(&mut self) {
        *self = Self::default();
    }
}

struct CropSource {
    name: String,
    parent: Option<ObjectId>,
    transform: Transform2D,
    layout: Vec2,
    asset: AssetId,
    pixels: (u32, u32),
}

impl CropRect {
    pub(super) fn default_inset() -> Self {
        Self {
            left: CROP_INITIAL_INSET,
            top: CROP_INITIAL_INSET,
            right: 1.0 - CROP_INITIAL_INSET,
            bottom: 1.0 - CROP_INITIAL_INSET,
        }
    }

    pub(super) fn width(self) -> f32 {
        self.right - self.left
    }

    pub(super) fn height(self) -> f32 {
        self.bottom - self.top
    }

    fn normalized(mut self, source_size: (u32, u32)) -> Self {
        let min_w = (CROP_MIN_SOURCE_PIXELS / source_size.0.max(1) as f32).min(1.0);
        let min_h = (CROP_MIN_SOURCE_PIXELS / source_size.1.max(1) as f32).min(1.0);

        self.left = self.left.clamp(0.0, 1.0);
        self.right = self.right.clamp(0.0, 1.0);
        self.top = self.top.clamp(0.0, 1.0);
        self.bottom = self.bottom.clamp(0.0, 1.0);

        if self.right < self.left {
            std::mem::swap(&mut self.left, &mut self.right);
        }
        if self.bottom < self.top {
            std::mem::swap(&mut self.top, &mut self.bottom);
        }

        if self.width() < min_w {
            let center = (self.left + self.right) * 0.5;
            self.left = center - min_w * 0.5;
            self.right = center + min_w * 0.5;
        }
        if self.height() < min_h {
            let center = (self.top + self.bottom) * 0.5;
            self.top = center - min_h * 0.5;
            self.bottom = center + min_h * 0.5;
        }

        if self.left < 0.0 {
            self.right -= self.left;
            self.left = 0.0;
        }
        if self.right > 1.0 {
            let overflow = self.right - 1.0;
            self.left -= overflow;
            self.right = 1.0;
        }
        if self.top < 0.0 {
            self.bottom -= self.top;
            self.top = 0.0;
        }
        if self.bottom > 1.0 {
            let overflow = self.bottom - 1.0;
            self.top -= overflow;
            self.bottom = 1.0;
        }

        self.left = self.left.clamp(0.0, 1.0 - min_w);
        self.right = self.right.clamp(self.left + min_w, 1.0);
        self.top = self.top.clamp(0.0, 1.0 - min_h);
        self.bottom = self.bottom.clamp(self.top + min_h, 1.0);
        self
    }

    fn moved_by(self, dx: f32, dy: f32, source_size: (u32, u32)) -> Self {
        let width = self.width();
        let height = self.height();
        let left = (self.left + dx).clamp(0.0, 1.0 - width);
        let top = (self.top + dy).clamp(0.0, 1.0 - height);
        Self {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
        .normalized(source_size)
    }

    fn resized_by_handle(
        self,
        handle: ScaleHandle,
        dx: f32,
        dy: f32,
        source_size: (u32, u32),
    ) -> Self {
        let min_w = (CROP_MIN_SOURCE_PIXELS / source_size.0.max(1) as f32).min(1.0);
        let min_h = (CROP_MIN_SOURCE_PIXELS / source_size.1.max(1) as f32).min(1.0);
        let mut next = self;
        match handle {
            ScaleHandle::North => next.top = (self.top + dy).clamp(0.0, self.bottom - min_h),
            ScaleHandle::East => next.right = (self.right + dx).clamp(self.left + min_w, 1.0),
            ScaleHandle::South => next.bottom = (self.bottom + dy).clamp(self.top + min_h, 1.0),
            ScaleHandle::West => next.left = (self.left + dx).clamp(0.0, self.right - min_w),
            ScaleHandle::NorthWest => {
                next.left = (self.left + dx).clamp(0.0, self.right - min_w);
                next.top = (self.top + dy).clamp(0.0, self.bottom - min_h);
            }
            ScaleHandle::NorthEast => {
                next.right = (self.right + dx).clamp(self.left + min_w, 1.0);
                next.top = (self.top + dy).clamp(0.0, self.bottom - min_h);
            }
            ScaleHandle::SouthEast => {
                next.right = (self.right + dx).clamp(self.left + min_w, 1.0);
                next.bottom = (self.bottom + dy).clamp(self.top + min_h, 1.0);
            }
            ScaleHandle::SouthWest => {
                next.left = (self.left + dx).clamp(0.0, self.right - min_w);
                next.bottom = (self.bottom + dy).clamp(self.top + min_h, 1.0);
            }
        }
        next.normalized(source_size)
    }
}

/// Half-open pixel bounds. `x2`/`y2` are exclusive, so the output size is `x2 - x1` by `y2 - y1`.
pub(super) fn crop_rect_pixel_bounds(
    rect: CropRect,
    source_size: (u32, u32),
) -> (u32, u32, u32, u32) {
    let sw = source_size.0.max(1);
    let sh = source_size.1.max(1);
    let rect = rect.normalized((sw, sh));
    let sw_f = sw as f32;
    let sh_f = sh as f32;
    let x1 = ((rect.left * sw_f).floor() as u32).min(sw.saturating_sub(1));
    let y1 = ((rect.top * sh_f).floor() as u32).min(sh.saturating_sub(1));
    let mut x2 = (rect.right * sw_f).floor() as u32;
    let mut y2 = (rect.bottom * sh_f).floor() as u32;
    x2 = x2.max(x1 + 1).min(sw);
    y2 = y2.max(y1 + 1).min(sh);
    (x1, y1, x2, y2)
}

pub(super) fn crop_rect_pixel_size(rect: CropRect, source_size: (u32, u32)) -> (u32, u32) {
    let (x1, y1, x2, y2) = crop_rect_pixel_bounds(rect, source_size);
    (x2 - x1, y2 - y1)
}

pub(super) fn crop_preview_size(source_size: (u32, u32), max_size: Size<Pixels>) -> Size<Pixels> {
    let width = source_size.0.max(1) as f32;
    let height = source_size.1.max(1) as f32;
    let scale = (max_size.width.as_f32() / width)
        .min(max_size.height.as_f32() / height)
        .min(1.0);
    size(px(width * scale), px(height * scale))
}

pub(super) fn crop_output_name(source: &str) -> String {
    let trimmed = source.trim();
    let base = if trimmed.is_empty() { "Image" } else { trimmed };
    let base = base.strip_suffix("-crop").unwrap_or(base);
    format!("{base}-crop")
}

/// Places the cropped image just to the right of the source bounds, sharing rotation and scale.
pub(super) fn crop_output_transform(
    source: Transform2D,
    source_size: Vec2,
    crop_size: Vec2,
    gap: f32,
) -> Transform2D {
    let source_aabb = source.world_aabb(source_size);
    let mut next = Transform2D {
        translation: Vec2::ZERO,
        rotation: source.rotation,
        scale: source.scale,
    };
    let aabb = next.world_aabb(crop_size);
    next.translation = Vec2::new(
        source_aabb.max.x + gap - aabb.min.x,
        source_aabb.min.y - aabb.min.y,
    );
    next
}

fn crop_rect_with_size(
    current: CropRect,
    norm_w: f32,
    norm_h: f32,
    source_size: (u32, u32),
) -> CropRect {
    let center_x = (current.left + current.right) * 0.5;
    let center_y = (current.top + current.bottom) * 0.5;
    let left = (center_x - norm_w * 0.5).clamp(0.0, 1.0 - norm_w);
    let top = (center_y - norm_h * 0.5).clamp(0.0, 1.0 - norm_h);
    CropRect {
        left,
        top,
        right: left + norm_w,
        bottom: top + norm_h,
    }
    .normalized(source_size)
}

fn initial_crop_geometry(viewport: Size<Pixels>, source: (u32, u32)) -> ModalGeometry {
    let max_preview = size(
        (viewport.width - px(160.0) - px(CROP_MODAL_CHROME_WIDTH)).max(px(120.0)),
        (viewport.height - px(160.0) - px(CROP_MODAL_CHROME_HEIGHT)).max(px(80.0)),
    );
    let preview = crop_preview_size(source, max_preview);
    let shell = size(
        (preview.width + px(CROP_MODAL_CHROME_WIDTH)).max(px(CROP_MODAL_MIN_WIDTH)),
        preview.height + px(CROP_MODAL_CHROME_HEIGHT),
    );
    ModalGeometry::centered(
        viewport,
        shell,
        size(px(CROP_MODAL_MIN_WIDTH), px(CROP_MODAL_MIN_HEIGHT)),
    )
}

fn live_preview_max(shell: Size<Pixels>) -> Size<Pixels> {
    size(
        (shell.width - px(CROP_MODAL_CHROME_WIDTH)).max(px(120.0)),
        (shell.height - px(CROP_MODAL_CHROME_HEIGHT)).max(px(80.0)),
    )
}

fn image_header_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let (width, height) = duckx_render::image_dimensions_from_bytes(bytes)?;
    Some((width.max(1), height.max(1)))
}

fn crop_png(
    bytes: &[u8],
    decoded: Option<&duckx_render::DecodedImage>,
    rect: CropRect,
) -> Result<Vec<u8>, &'static str> {
    let owned_decoded;
    let decoded_ref = match decoded {
        Some(d) => d,
        None => {
            owned_decoded = duckx_render::decode_image_bytes(bytes)
                .map_err(|_| "Crop failed: image could not be opened")?;
            &owned_decoded
        }
    };
    let image = image::RgbaImage::from_raw(
        decoded_ref.width,
        decoded_ref.height,
        decoded_ref.rgba.as_ref().to_vec(),
    )
    .ok_or("Crop failed: image could not be opened")?;
    let source = (image.width().max(1), image.height().max(1));
    let (x1, y1, x2, y2) = crop_rect_pixel_bounds(rect, source);
    let cw = x2 - x1;
    let ch_h = y2 - y1;
    let cropped = imageops::crop_imm(&image, x1, y1, cw, ch_h).to_image();
    if decoded_ref.extra_channels.is_empty() {
        return encode_rgba_png(cropped.width(), cropped.height(), cropped.as_raw())
            .ok_or("Crop failed: output could not be saved");
    }
    let mut extra_channels = Vec::with_capacity(decoded_ref.extra_channels.len());
    for ch in &decoded_ref.extra_channels {
        let mut plane = Vec::with_capacity((cw as usize) * (ch_h as usize));
        for row in y1..y2 {
            let start = (row as usize) * (source.0 as usize) + (x1 as usize);
            let end = start + (cw as usize);
            if end <= ch.data.len() {
                plane.extend_from_slice(&ch.data[start..end]);
            } else {
                plane.resize(plane.len() + (cw as usize), 0);
            }
        }
        extra_channels.push(duckx_render::ExtraChannel {
            name: ch.name.clone(),
            data: std::sync::Arc::<[u8]>::from(plane),
        });
    }
    let out = duckx_render::DecodedImage {
        width: cw,
        height: ch_h,
        rgba: std::sync::Arc::<[u8]>::from(cropped.into_raw()),
        extra_channels,
    };
    duckx_render::encode_tiff(&out).map_err(|_| "Crop failed: output could not be saved")
}

impl Editor {
    pub(super) fn crop_asset(&self) -> Option<AssetId> {
        self.crop_source().map(|source| source.asset)
    }

    fn crop_source(&self) -> Option<CropSource> {
        let id = self.crop.object?;
        let object = self.session.document().object(id)?;
        let Payload::Image(image) = self.session.document().object_payload(id)? else {
            return None;
        };
        let bytes = self.session.document().asset_bytes(image.asset)?;
        let pixels = if let Some(decoded) = self.images.decoded(image.asset) {
            (decoded.width.max(1), decoded.height.max(1))
        } else {
            image_header_size(bytes.as_ref())?
        };
        Some(CropSource {
            name: object.name().to_string(),
            parent: object.parent(),
            transform: object.transform(),
            layout: Vec2::new(image.width, image.height),
            asset: image.asset,
            pixels,
        })
    }

    pub(crate) fn begin_crop(&mut self, id: ObjectId, window: &mut Window, cx: &mut Context<Self>) {
        self.crop.object = Some(id);
        self.crop.rect = CropRect::default_inset();
        self.crop.drag = None;
        let Some(source) = self.crop_source() else {
            self.crop.close();
            self.show_toast(
                SnackbarKind::Warning,
                "Crop failed: image size unavailable",
                cx,
            );
            return;
        };
        self.menu = None;
        self.close_transient_popovers();
        self.crop.geometry = Some(initial_crop_geometry(window.viewport_size(), source.pixels));
        cx.notify();
    }

    pub(super) fn cancel_crop(&mut self) {
        self.crop.close();
    }

    fn set_crop_width_pixels(&mut self, width_px: f32, source_size: (u32, u32)) {
        let sw = source_size.0.max(1) as f32;
        let min_norm_w = (CROP_MIN_SOURCE_PIXELS / sw).min(1.0);
        let norm_w = (width_px / sw).clamp(min_norm_w, 1.0);
        let norm_h = self.crop.rect.height();
        self.crop.rect = crop_rect_with_size(self.crop.rect, norm_w, norm_h, source_size);
    }

    fn set_crop_height_pixels(&mut self, height_px: f32, source_size: (u32, u32)) {
        let sh = source_size.1.max(1) as f32;
        let min_norm_h = (CROP_MIN_SOURCE_PIXELS / sh).min(1.0);
        let norm_h = (height_px / sh).clamp(min_norm_h, 1.0);
        let norm_w = self.crop.rect.width();
        self.crop.rect = crop_rect_with_size(self.crop.rect, norm_w, norm_h, source_size);
    }

    fn begin_crop_drag(
        &mut self,
        kind: CropDragKind,
        cursor: Point<Pixels>,
        preview_size: Size<Pixels>,
        source_size: (u32, u32),
    ) {
        self.crop.drag = Some(CropDrag {
            kind,
            start_cursor: cursor,
            start_rect: self.crop.rect,
            preview_size,
            source_size,
        });
    }

    fn update_crop_drag(&mut self, cursor: Point<Pixels>) {
        let Some(drag) = self.crop.drag else {
            return;
        };
        let preview_w = drag.preview_size.width.as_f32().max(1.0);
        let preview_h = drag.preview_size.height.as_f32().max(1.0);
        let dx = (cursor.x - drag.start_cursor.x).as_f32() / preview_w;
        let dy = (cursor.y - drag.start_cursor.y).as_f32() / preview_h;
        self.crop.rect = match drag.kind {
            CropDragKind::Body => drag.start_rect.moved_by(dx, dy, drag.source_size),
            CropDragKind::Handle(handle) => {
                drag.start_rect
                    .resized_by_handle(handle, dx, dy, drag.source_size)
            }
        };
    }

    pub(super) fn apply_crop(&mut self, cx: &mut Context<Self>) {
        let Some(source) = self.crop_source() else {
            self.crop.close();
            cx.notify();
            return;
        };
        let Some(bytes) = self.session.document().asset_bytes(source.asset) else {
            self.show_toast(
                SnackbarKind::Error,
                "Crop failed: image could not be opened",
                cx,
            );
            return;
        };
        let decoded = self.images.decoded(source.asset).cloned();
        let png = match crop_png(bytes.as_ref(), decoded.as_ref(), self.crop.rect) {
            Ok(png) => png,
            Err(message) => {
                self.show_toast(SnackbarKind::Error, message, cx);
                return;
            }
        };
        let (crop_w, crop_h) = crop_rect_pixel_size(self.crop.rect, source.pixels);
        let layout = Vec2::new(
            (source.layout.x * (crop_w as f32 / source.pixels.0 as f32)).max(1.0),
            (source.layout.y * (crop_h as f32 / source.pixels.1 as f32)).max(1.0),
        );
        let transform =
            crop_output_transform(source.transform, source.layout, layout, CROP_OUTPUT_GAP);
        let name = crop_output_name(&source.name);
        let parent = source.parent;
        match self.session.exec(AddObject {
            name,
            object: NewObject::Image {
                width: layout.x,
                height: layout.y,
                bytes: png,
            },
            transform,
            parent,
        }) {
            OpResult::Done(_) => {
                self.crop.close();
                self.show_toast(SnackbarKind::Info, "Cropped image created", cx);
            }
            OpResult::Rejected(_) => {
                self.show_toast(
                    SnackbarKind::Error,
                    "Crop failed: output could not be saved",
                    cx,
                );
            }
        }
    }

    pub(super) fn crop_overlay(
        &mut self,
        viewport: Size<Pixels>,
        theme: &Theme,
        density: Density,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.crop.object.is_some() && self.crop_source().is_none() {
            self.crop.close();
        }
        let source = self.crop_source()?;
        let geometry = self
            .crop
            .geometry
            .unwrap_or_else(|| initial_crop_geometry(viewport, source.pixels));
        self.crop.geometry = Some(geometry);
        let preview_size = crop_preview_size(source.pixels, live_preview_max(geometry.size));
        let rect = self.crop.rect.normalized(source.pixels);
        let (crop_w_px, crop_h_px) = crop_rect_pixel_size(rect, source.pixels);
        let texture = self.images.frame(window, source.asset, 0.0);
        let drag_cursor = self.crop.drag.map(|drag| match drag.kind {
            CropDragKind::Body => CursorStyle::OpenHand,
            CropDragKind::Handle(handle) => handle.cursor(),
        });

        let crop_left = px(rect.left * preview_size.width.as_f32());
        let crop_top = px(rect.top * preview_size.height.as_f32());
        let crop_width = px(rect.width() * preview_size.width.as_f32());
        let crop_height = px(rect.height() * preview_size.height.as_f32());
        let crop_right = crop_left + crop_width;
        let crop_bottom = crop_top + crop_height;
        let handle_size = px(10.0);
        let half_handle = handle_size / 2.0;
        let scrim = to_hsla(theme.backdrop());
        let border = to_hsla(theme.handle.handle_color);
        let field_bg = to_hsla(theme.field.bg);
        let field_border = to_hsla(theme.field.border);
        let radius = px(theme.frame.small.radius);
        let source_pixels = source.pixels;
        let view = cx.entity();

        let mut preview = div()
            .relative()
            .w(preview_size.width)
            .h(preview_size.height)
            .overflow_hidden()
            .rounded(radius)
            .bg(field_bg)
            .border_1()
            .border_color(field_border);
        if let Some(texture) = texture {
            preview = preview.child(
                img(ImageSource::Render(texture))
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Fill),
            );
        }
        preview = preview
            .child(scrim_band(
                px(0.0),
                px(0.0),
                preview_size.width,
                crop_top,
                scrim,
            ))
            .child(scrim_band(
                px(0.0),
                crop_bottom,
                preview_size.width,
                preview_size.height - crop_bottom,
                scrim,
            ))
            .child(scrim_band(px(0.0), crop_top, crop_left, crop_height, scrim))
            .child(scrim_band(
                crop_right,
                crop_top,
                preview_size.width - crop_right,
                crop_height,
                scrim,
            ))
            .child(
                div()
                    .absolute()
                    .left(crop_left)
                    .top(crop_top)
                    .w(crop_width)
                    .h(crop_height)
                    .border_1()
                    .border_color(border)
                    .cursor(CursorStyle::OpenHand)
                    .on_mouse_down(MouseButton::Left, {
                        let view = view.clone();
                        move |event, _, cx| {
                            let preview_size = preview_size;
                            view.update(cx, |this, cx| {
                                this.begin_crop_drag(
                                    CropDragKind::Body,
                                    event.position,
                                    preview_size,
                                    source_pixels,
                                );
                                cx.stop_propagation();
                                cx.notify();
                            });
                        }
                    }),
            );

        let handles = [
            (ScaleHandle::North, crop_left + crop_width / 2.0, crop_top),
            (ScaleHandle::East, crop_right, crop_top + crop_height / 2.0),
            (
                ScaleHandle::South,
                crop_left + crop_width / 2.0,
                crop_bottom,
            ),
            (ScaleHandle::West, crop_left, crop_top + crop_height / 2.0),
            (ScaleHandle::NorthWest, crop_left, crop_top),
            (ScaleHandle::NorthEast, crop_right, crop_top),
            (ScaleHandle::SouthEast, crop_right, crop_bottom),
            (ScaleHandle::SouthWest, crop_left, crop_bottom),
        ];
        for (handle, x, y) in handles {
            let view = view.clone();
            preview = preview.child(
                div()
                    .absolute()
                    .left(x - half_handle)
                    .top(y - half_handle)
                    .cursor(handle.cursor())
                    .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                        let preview_size = preview_size;
                        view.update(cx, |this, cx| {
                            this.begin_crop_drag(
                                CropDragKind::Handle(handle),
                                event.position,
                                preview_size,
                                source_pixels,
                            );
                            cx.stop_propagation();
                            cx.notify();
                        });
                    })
                    .child(
                        CanvasHandle::square()
                            .cursor(handle.cursor())
                            .theme(theme.clone())
                            .density(density),
                    ),
            );
        }

        let width_min = CROP_MIN_SOURCE_PIXELS.min(source.pixels.0 as f32).max(1.0);
        let height_min = CROP_MIN_SOURCE_PIXELS.min(source.pixels.1 as f32).max(1.0);
        let width_range = width_min..=source.pixels.0 as f32;
        let height_range = height_min..=source.pixels.1 as f32;
        let dimensions = Frame::small()
            .transparent()
            .row()
            .align_center()
            .theme(theme.clone())
            .density(density)
            .child(
                Icon::new("arrows-horizontal")
                    .size(px(density.sizes().icon_small))
                    .color(theme.text.secondary)
                    .theme(theme.clone()),
            )
            .child(
                NumberInput::new("crop-width", crop_w_px as f32, width_range)
                    .integer()
                    .compact()
                    .show_steppers(false)
                    .show_label(false)
                    .tooltip("Width")
                    .width(NumberInput::compact_digits_width(5, theme, density))
                    .on_change({
                        let view = view.clone();
                        move |value, _, cx| {
                            view.update(cx, |this, cx| {
                                this.set_crop_width_pixels(value, source_pixels);
                                cx.notify();
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            )
            .child(
                Icon::new("arrows-vertical")
                    .size(px(density.sizes().icon_small))
                    .color(theme.text.secondary)
                    .theme(theme.clone()),
            )
            .child(
                NumberInput::new("crop-height", crop_h_px as f32, height_range)
                    .integer()
                    .compact()
                    .show_steppers(false)
                    .show_label(false)
                    .tooltip("Height")
                    .width(NumberInput::compact_digits_width(5, theme, density))
                    .on_change({
                        let view = view.clone();
                        move |value, _, cx| {
                            view.update(cx, |this, cx| {
                                this.set_crop_height_pixels(value, source_pixels);
                                cx.notify();
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            );

        let modal = Modal::new("Crop Image")
            .id("image-crop-modal")
            .icon("crop")
            .compact_header(true)
            .fill_body(true)
            .floating(geometry)
            .on_close({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.cancel_crop();
                        cx.notify();
                    });
                }
            })
            .on_geometry_change({
                let view = view.clone();
                move |geometry, _, cx| {
                    view.update(cx, |this, cx| {
                        this.crop.geometry = Some(geometry);
                        cx.notify();
                    });
                }
            })
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(preview),
            )
            .leading(dimensions)
            .action(
                Button::new("Cancel")
                    .id("crop-cancel")
                    .ghost()
                    .small()
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.cancel_crop();
                                cx.notify();
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            )
            .action(
                Button::new("OK")
                    .id("crop-ok")
                    .primary()
                    .small()
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| this.apply_crop(cx));
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            )
            .theme(theme.clone())
            .density(density);

        let mut layer = div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                    .on_scroll_wheel(|_, _, cx| cx.stop_propagation()),
            )
            .child(modal);
        if let Some(cursor) = drag_cursor {
            let move_view = view.clone();
            let up_view = view.clone();
            layer = layer.child(
                div()
                    .absolute()
                    .inset_0()
                    .cursor(cursor)
                    .on_mouse_move(move |event: &MouseMoveEvent, _, cx| {
                        move_view.update(cx, |this, cx| {
                            this.update_crop_drag(event.position);
                            cx.stop_propagation();
                            cx.notify();
                        });
                    })
                    .on_mouse_up(MouseButton::Left, move |_: &MouseUpEvent, _, cx| {
                        up_view.update(cx, |this, cx| {
                            this.crop.drag = None;
                            cx.stop_propagation();
                            cx.notify();
                        });
                    }),
            );
        }
        Some(layer.into_any_element())
    }
}

fn scrim_band(
    left: Pixels,
    top: Pixels,
    width: Pixels,
    height: Pixels,
    color: gpui::Hsla,
) -> gpui::Div {
    div()
        .absolute()
        .left(left)
        .top(top)
        .w(width)
        .h(height)
        .bg(color)
}

#[cfg(test)]
mod tests {
    use super::{
        CropRect, crop_output_name, crop_output_transform, crop_preview_size, crop_rect_pixel_size,
    };
    use duckx_core::{Transform2D, Vec2};
    use gpui::{px, size};

    #[test]
    fn crop_output_name_appends_crop_suffix_once() {
        assert_eq!(crop_output_name("Monolith-2"), "Monolith-2-crop");
        assert_eq!(crop_output_name("Monolith-2-crop"), "Monolith-2-crop");
        assert_eq!(crop_output_name("  "), "Image-crop");
    }

    #[test]
    fn pixel_size_matches_half_open_bounds() {
        let source = (513_u32, 513_u32);
        let norm = 512.0 / 513.0;
        let inset = (1.0 - norm) * 0.5;
        let rect = CropRect {
            left: inset,
            top: inset,
            right: 1.0 - inset,
            bottom: 1.0 - inset,
        };
        let (w, h) = crop_rect_pixel_size(rect, source);
        assert_eq!(w, 512);
        assert_eq!(h, 512);
    }

    #[test]
    fn small_image_keeps_native_preview_size() {
        let preview = crop_preview_size((200, 150), size(px(800.0), px(600.0)));
        assert_eq!(preview, size(px(200.0), px(150.0)));
    }

    #[test]
    fn large_image_scales_down_inside_the_preview_limit() {
        let max = size(px(400.0), px(300.0));
        let preview = crop_preview_size((4000, 3000), max);
        assert!(preview.width <= max.width);
        assert!(preview.height <= max.height);
        let aspect = preview.width.as_f32() / preview.height.as_f32();
        assert!((aspect - 4.0 / 3.0).abs() < 0.02);
    }

    #[test]
    fn crop_png_keeps_the_right_half() {
        let image = image::RgbaImage::from_fn(16, 8, |x, _| {
            image::Rgba(if x >= 8 {
                [0, 255, 0, 255]
            } else {
                [255, 0, 0, 255]
            })
        });
        let mut bytes = Vec::new();
        image
            .write_with_encoder(image::codecs::png::PngEncoder::new(&mut bytes))
            .unwrap();
        let rect = CropRect {
            left: 0.5,
            top: 0.0,
            right: 1.0,
            bottom: 1.0,
        };
        let png = super::crop_png(&bytes, None, rect).unwrap();
        let out = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!((out.width(), out.height()), (8, 8));
        assert_eq!(out.get_pixel(0, 0).0, [0, 255, 0, 255]);
        assert_eq!(out.get_pixel(7, 7).0, [0, 255, 0, 255]);
    }

    #[test]
    fn cropped_object_sits_to_the_right_of_the_source() {
        let source = Transform2D {
            translation: Vec2::new(10.0, 20.0),
            ..Transform2D::IDENTITY
        };
        let next =
            crop_output_transform(source, Vec2::new(100.0, 80.0), Vec2::new(40.0, 30.0), 24.0);
        let aabb = next.world_aabb(Vec2::new(40.0, 30.0));
        assert!((aabb.min.x - 134.0).abs() < 0.01);
        assert!((aabb.min.y - 20.0).abs() < 0.01);
    }
}
