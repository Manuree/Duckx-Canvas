//! Circular HSV color wheel widget for 3-way and single-channel color grading.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};

use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, CursorStyle, DragMoveEvent, ElementId, Empty, IntoElement, MouseButton,
    ParentElement, Pixels, Render, RenderImage, RenderOnce, SharedString, Styled, Window, canvas,
    div, img, point, px, size,
};
use gpui_duckx_theme::{Color, Density, Theme};
use image::{Frame as ImageFrame, ImageBuffer, Rgba as ImgRgba};
use smallvec::SmallVec;

use crate::text::Text;
use crate::theme_ext::{InteractionState, resolve_theme, to_hsla};

type WheelCallback = Rc<dyn Fn((f32, f32), &mut Window, &mut App)>;

#[derive(Clone)]
struct WheelDrag {
    id: ElementId,
}

struct EmptyWheelDragPreview;

impl Render for EmptyWheelDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

fn hsv_to_rgb_u8(h_deg: f32, s: f32, v: f32) -> [u8; 3] {
    let h6 = h_deg.rem_euclid(360.0) / 60.0;
    let i = h6.floor() as i32;
    let f = h6 - i as f32;
    let p = v * (1.0 - s);
    let q = v * (1.0 - f * s);
    let t = v * (1.0 - (1.0 - f) * s);
    let (r, g, b) = match i.rem_euclid(6) {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    [
        (r * 255.0).round().clamp(0.0, 255.0) as u8,
        (g * 255.0).round().clamp(0.0, 255.0) as u8,
        (b * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

type WheelImageCache = Mutex<Vec<(u32, Arc<RenderImage>)>>;

fn wheel_image_cache() -> &'static WheelImageCache {
    static CACHE: OnceLock<WheelImageCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

fn cached_wheel_image(diameter_px: u32) -> Arc<RenderImage> {
    let d = diameter_px.clamp(32, 256);
    let mut cache = wheel_image_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if let Some((_, image)) = cache.iter().find(|(sz, _)| *sz == d) {
        return Arc::clone(image);
    }
    let mut bytes = vec![0u8; (d as usize) * (d as usize) * 4];
    let center = (d as f32 - 1.0) * 0.5;
    let radius = center.max(1.0);
    for y in 0..d {
        for x in 0..d {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let dist = (dx * dx + dy * dy).sqrt() / radius;
            let idx = ((y as usize) * (d as usize) + (x as usize)) * 4;
            if dist <= 1.02 {
                let alpha = ((1.02 - dist) / 0.04).clamp(0.0, 1.0);
                let sat = dist.clamp(0.0, 1.0);
                // 0 deg = red on right (+X), counter-clockwise standard hue wheel.
                let angle = (-dy).atan2(dx).to_degrees().rem_euclid(360.0);
                // Slight desaturation near center matches Lightroom grading wheels.
                let [r, g, b] = hsv_to_rgb_u8(angle, sat, 0.92);
                // GPUI RenderImage expects BGRA.
                bytes[idx] = b;
                bytes[idx + 1] = g;
                bytes[idx + 2] = r;
                bytes[idx + 3] = (alpha * 255.0).round() as u8;
            }
        }
    }
    let buffer = ImageBuffer::<ImgRgba<u8>, _>::from_raw(d, d, bytes)
        .expect("color wheel buffer matches d * d * 4");
    let image = Arc::new(RenderImage::new(SmallVec::<[ImageFrame; 1]>::from_elem(
        ImageFrame::new(buffer),
        1,
    )));
    if cache.len() >= 8 {
        cache.remove(0);
    }
    cache.push((d, Arc::clone(&image)));
    image
}

/// Interactive circular Hue/Saturation color grading wheel (`ColorWheel`).
#[derive(IntoElement)]
pub struct ColorWheel {
    id: ElementId,
    hue: f32,
    saturation: f32,
    size: Pixels,
    title: Option<SharedString>,
    disabled: bool,
    force_state: Option<InteractionState>,
    on_change: Option<WheelCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl ColorWheel {
    pub fn new(id: impl Into<ElementId>, hue_deg: f32, saturation_pct: f32) -> Self {
        Self {
            id: id.into(),
            hue: hue_deg.rem_euclid(360.0),
            saturation: saturation_pct.clamp(0.0, 100.0),
            size: px(136.0),
            title: None,
            disabled: false,
            force_state: None,
            on_change: None,
            theme: None,
            density: None,
        }
    }

    pub fn size(mut self, diameter: Pixels) -> Self {
        self.size = diameter;
        self
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn force_state(mut self, state: Option<InteractionState>) -> Self {
        self.force_state = state;
        self
    }

    pub fn on_change(
        mut self,
        cb: impl Fn((f32, f32), &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(cb));
        self
    }

    pub fn theme(mut self, theme: Theme) -> Self {
        self.theme = Some(theme);
        self
    }

    pub fn density(mut self, density: Density) -> Self {
        self.density = Some(density);
        self
    }

    fn hue_sat_from_pos(pos_x: f32, pos_y: f32, bounds: Bounds<Pixels>) -> (f32, f32) {
        let cx = bounds.origin.x.as_f32() + bounds.size.width.as_f32() * 0.5;
        let cy = bounds.origin.y.as_f32() + bounds.size.height.as_f32() * 0.5;
        let r = (bounds.size.width.as_f32().min(bounds.size.height.as_f32()) * 0.5).max(1.0);
        let dx = pos_x - cx;
        let dy = pos_y - cy;
        let hue = (-dy).atan2(dx).to_degrees().rem_euclid(360.0);
        let sat = ((dx * dx + dy * dy).sqrt() / r * 100.0).clamp(0.0, 100.0);
        (hue, sat)
    }
}

impl RenderOnce for ColorWheel {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, _density) = resolve_theme(cx, self.theme, self.density);
        let is_disabled = self.disabled || self.force_state == Some(InteractionState::Disabled);
        let interactive = !is_disabled && self.force_state.is_none();
        let diam_f = self.size.as_f32().clamp(12.0, 256.0);
        let wheel_img = cached_wheel_image((diam_f.round() as u32).max(32));
        let hue = self.hue;
        let sat = self.saturation;
        let border_color = theme.border;
        let [hr, hg, hb] = hsv_to_rgb_u8(hue, 1.0, 1.0);
        let rim_dot_color = Color {
            r: hr as f32 / 255.0,
            g: hg as f32 / 255.0,
            b: hb as f32 / 255.0,
            a: 1.0,
        };
        let bounds_cell: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
        let bounds_writer = bounds_cell.clone();

        let overlay = canvas(
            move |bounds, _, _| bounds,
            move |bounds, _, window, _| {
                bounds_writer.set(Some(bounds));
                let cx_p = bounds.origin.x.as_f32() + bounds.size.width.as_f32() * 0.5;
                let cy_p = bounds.origin.y.as_f32() + bounds.size.height.as_f32() * 0.5;
                let r = (bounds.size.width.as_f32().min(bounds.size.height.as_f32()) * 0.5).max(1.0);
                let rad = hue.to_radians();
                let hx = cx_p + rad.cos() * (sat / 100.0) * r;
                let hy = cy_p - rad.sin() * (sat / 100.0) * r;

                // Subtle center dot.
                let c_r = (diam_f * 0.018).clamp(1.0, 2.0);
                window.paint_quad(gpui::quad(
                    Bounds {
                        origin: point(px(cx_p - c_r), px(cy_p - c_r)),
                        size: size(px(c_r * 2.0), px(c_r * 2.0)),
                    },
                    px(c_r),
                    to_hsla(Color::rgba8(0, 0, 0, 0.45)),
                    px(0.0),
                    to_hsla(Color::TRANSPARENT),
                    gpui::BorderStyle::Solid,
                ));

                // Handle ring.
                let h_r = (diam_f * 0.055).clamp(2.0, 7.0);
                let h_border = (2.0 * (diam_f / 136.0)).clamp(1.0, 3.5);
                window.paint_quad(gpui::quad(
                    Bounds {
                        origin: point(px(hx - h_r), px(hy - h_r)),
                        size: size(px(h_r * 2.0), px(h_r * 2.0)),
                    },
                    px(h_r),
                    to_hsla(Color::TRANSPARENT),
                    px(h_border),
                    to_hsla(Color::rgba8(255, 255, 255, 0.95)),
                    gpui::BorderStyle::Solid,
                ));

                // Hue indicator dot kept inside the wheel footprint so adjacent 3-Way wheels never collide.
                if sat > 0.5 {
                    let d_r = (diam_f * 0.036).clamp(1.5, 5.0);
                    let rim_r = (r - d_r).max(0.0);
                    let rx = cx_p + rad.cos() * rim_r;
                    let ry = cy_p - rad.sin() * rim_r;
                    window.paint_quad(gpui::quad(
                        Bounds {
                            origin: point(px(rx - d_r), px(ry - d_r)),
                            size: size(px(d_r * 2.0), px(d_r * 2.0)),
                        },
                        px(d_r),
                        to_hsla(rim_dot_color),
                        px(1.0),
                        to_hsla(border_color),
                        gpui::BorderStyle::Solid,
                    ));
                }
            },
        )
        .size_full();

        let drag_id = self.id.clone();
        let mut wheel = div()
            .id(self.id)
            .relative()
            .w(px(diam_f))
            .h(px(diam_f))
            .flex_shrink_0()
            .rounded_full()
            .when(is_disabled, |d| d.opacity(0.42))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_full()
                    .border_1()
                    .border_color(to_hsla(border_color))
                    .overflow_hidden()
                    .child(img(wheel_img).size_full()),
            )
            .child(div().absolute().inset_0().child(overlay));

        if interactive {
            wheel = wheel.cursor(CursorStyle::PointingHand);
            if let Some(cb) = self.on_change {
                let cb_down = cb.clone();
                let cell = bounds_cell;
                wheel = wheel.on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    cx.stop_propagation();
                    let Some(bounds) = cell.get() else {
                        return;
                    };
                    if ev.click_count >= 2 {
                        cb_down((0.0, 0.0), window, cx);
                    } else {
                        cb_down(
                            Self::hue_sat_from_pos(ev.position.x.as_f32(), ev.position.y.as_f32(), bounds),
                            window,
                            cx,
                        );
                    }
                });
                let drag_id_s = drag_id.clone();
                wheel = wheel.on_drag(WheelDrag { id: drag_id_s }, |_, _, _, cx| {
                    cx.new(|_| EmptyWheelDragPreview)
                });
                let cb_move = cb;
                wheel = wheel.on_drag_move::<WheelDrag>(
                    move |ev: &DragMoveEvent<WheelDrag>, window, cx| {
                        if ev.drag(cx).id == drag_id {
                            cb_move(
                                Self::hue_sat_from_pos(
                                    ev.event.position.x.as_f32(),
                                    ev.event.position.y.as_f32(),
                                    ev.bounds,
                                ),
                                window,
                                cx,
                            );
                        }
                    },
                );
            }
        }

        if let Some(title) = self.title {
            let title_gap = (4.0 * (diam_f / 136.0)).clamp(1.5, 8.0);
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(title_gap))
                .child(
                    div()
                        .max_w_full()
                        .min_w_0()
                        .child(Text::new(title).xs().secondary().truncate().theme(theme)),
                )
                .child(wheel)
                .into_any_element()
        } else {
            wheel.into_any_element()
        }
    }
}
