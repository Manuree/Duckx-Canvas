//! ColorPicker swatch, solid & multi-stop linear gradient editor (with per-stop opacity),
//! and reusable `FillPreview` / `paint_linear_gradient` helpers (DESIGN.md §6.5, §9.1).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    Anchor, App, AsyncWindowContext, Background, BorderStyle, Bounds, ClipboardItem, Context,
    Corners, CursorStyle, DispatchPhase, DragMoveEvent, Edges, ElementId, Entity, FocusHandle,
    IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render,
    RenderImage, RenderOnce, SharedString, Styled, WeakEntity, Window, anchored, canvas,
    checkerboard, deferred, div, linear_color_stop, linear_gradient, point, px, quad, relative,
    transparent_black,
};
use gpui_duckx_theme::{
    ACCENT_PALETTE, Color, ColorFill, ConicGradient, Density, DiamondGradient, Elevation,
    FrameTier, FreeformGradient, GradientSpread, LinearGradient,
    MAX_FREEFORM_POINTS, MAX_GRADIENT_STOPS, MIN_FREEFORM_POINTS, MIN_GRADIENT_STOPS,
    MotionDuration, RadialGradient, TextSize, Theme, is_builtin_gradient,
    is_builtin_palette_color, layout, normalize_palette_color, preset_gradients,
    same_palette_color, sanitize_custom_colors, sanitize_custom_gradients,
};
use image::{Frame as ImageFrame, ImageBuffer, Rgba};
use smallvec::SmallVec;

use crate::activatable_press::{remember_activatable_hitbox, stop_outside_press};
use crate::button::Button;
use crate::feedback::Tooltip;
use crate::icon::Icon;
use crate::inputs::{SegmentedControl, SegmentedOption, TextInput};
use crate::motion::{SlideDirection, motion_duration, use_presence, with_presence_motion};
use crate::layout::{Column, Divider, Row};
use crate::panel::{Frame, SurfaceKind};
use crate::text::Text;
use crate::theme_ext::{InteractionState, resolve_theme, to_hsla};

/// Neutrals (6 colors from the 27-color palette, DESIGN.md §6.5).
pub const PALETTE_NEUTRALS: &[u32] = &[0xffffff, 0x40434c, 0x6b6e78, 0xf2f2f7, 0xe5e5ea, 0xd8d8dc];

/// Catppuccin Mocha pastels (13 colors from the 27-color palette, DESIGN.md §6.5).
pub const PALETTE_PASTELS: &[u32] = &[
    0xf5e0dc, 0xf2cdcd, 0xf5c2e7, 0xcba6f7, 0xf38ba8, 0xfab387, 0xf9e2af, 0xa6e3a1, 0x94e2d5,
    0x89dceb, 0x74c7ec, 0x89b4fa, 0xb4befe,
];

/// Vivid accent set (8 colors from the 27-color palette, DESIGN.md §6.5).
pub const PALETTE_VIVID: &[u32] = &[
    0xff7f6e, 0xff9f43, 0xffbf69, 0xb8de6f, 0x5dd39e, 0x56cfe1, 0x5a67d8, 0xc77dff,
];

pub type ColorCallback = Rc<dyn Fn(Color, &mut Window, &mut App)>;
pub type FillCallback = Rc<dyn Fn(ColorFill, &mut Window, &mut App)>;
pub type GradientCallback = Rc<dyn Fn(LinearGradient, &mut Window, &mut App)>;
pub type ActionCallback = Rc<dyn Fn(&mut Window, &mut App)>;
type IndexCallback = Rc<dyn Fn(usize, &mut Window, &mut App)>;
pub type CopyCallback = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;
type RatioCallback = Rc<dyn Fn(f32, &mut Window, &mut App)>;

const COPIED_FEEDBACK_DURATION: Duration = Duration::from_millis(1500);
const SAVED_SWATCH_COLUMNS: usize = 11;
const PANEL_BORDER_WIDTH: f32 = 1.0;
const EYEDROPPER_TICK: Duration = Duration::from_millis(16);
const EYEDROPPER_LIMIT: Duration = Duration::from_secs(15 * 60);
/// Advance of one Caskaydia Mono glyph, in ems. Sizes the hex field for `#rrggbbaa`.
const MONO_ADVANCE_EM: f32 = 0.62;

fn round_half_toward_zero(value: f32) -> f32 {
    if value.fract().abs() <= 0.5 {
        value.trunc()
    } else {
        value.trunc() + value.signum()
    }
}

fn snap_dp(logical: f32, scale: f32) -> f32 {
    round_half_toward_zero(logical * scale)
}

fn snap_stroke_dp(logical: f32, scale: f32) -> f32 {
    if logical == 0.0 {
        0.0
    } else {
        snap_dp(logical, scale).max(1.0)
    }
}

/// `t` at `position`, matching GPUI's two-stop `gradient_color` shader.
///
/// `t == 0.5` at the box center. The un-normalized direction decides whether the
/// span is the width or the height, same as `shaders.hlsl`.
fn shader_gradient_t(px: f32, py: f32, bounds: Bounds<Pixels>, angle: f32) -> f32 {
    let w = bounds.size.width.as_f32().max(1e-4);
    let h = bounds.size.height.as_f32().max(1e-4);
    let radians = (angle.rem_euclid(360.0) - 90.0).to_radians();
    let mut dx = radians.cos();
    let mut dy = radians.sin();
    if w > h {
        dy *= h / w;
    } else {
        dx *= w / h;
    }
    let len = (dx * dx + dy * dy).sqrt().max(1e-6);
    let half_w = w * 0.5;
    let half_h = h * 0.5;
    let cx = bounds.origin.x.as_f32() + half_w;
    let cy = bounds.origin.y.as_f32() + half_h;
    let along = ((px - cx) * dx + (py - cy) * dy) / len;
    if dx.abs() > dy.abs() {
        (along + half_w) / w
    } else {
        (along + half_h) / h
    }
}

#[derive(Clone, PartialEq, Eq)]
struct GradientImageKey {
    width: u32,
    height: u32,
    angle: i32,
    stops: Vec<(i32, u8, u8, u8, u8)>,
}

struct CachedGradientImage {
    key: GradientImageKey,
    image: Arc<RenderImage>,
}

fn gradient_image_cache() -> &'static Mutex<Vec<CachedGradientImage>> {
    static CACHE: Mutex<Vec<CachedGradientImage>> = Mutex::new(Vec::new());
    &CACHE
}

fn gradient_image_key(gradient: &LinearGradient, width: u32, height: u32) -> GradientImageKey {
    let stops = gradient
        .stops
        .iter()
        .map(|stop| {
            let [r, g, b] = stop.color.to_rgb8();
            (
                (stop.position * 10_000.0).round() as i32,
                r,
                g,
                b,
                (stop.color.a.clamp(0.0, 1.0) * 255.0).round() as u8,
            )
        })
        .collect();
    GradientImageKey {
        width,
        height,
        angle: (gradient.angle.rem_euclid(360.0) * 100.0).round() as i32,
        stops,
    }
}

fn rasterize_gradient(
    gradient: &LinearGradient,
    bounds: Bounds<Pixels>,
    width: u32,
    height: u32,
) -> Arc<RenderImage> {
    let mut bytes = vec![0u8; (width as usize) * (height as usize) * 4];
    let w = width.max(1) as f32;
    let h = height.max(1) as f32;
    let origin_x = bounds.origin.x.as_f32();
    let origin_y = bounds.origin.y.as_f32();
    let span_x = bounds.size.width.as_f32();
    let span_y = bounds.size.height.as_f32();
    for y in 0..height {
        let py = origin_y + (y as f32 + 0.5) / h * span_y;
        for x in 0..width {
            let px = origin_x + (x as f32 + 0.5) / w * span_x;
            let color = gradient.sample(shader_gradient_t(px, py, bounds, gradient.angle));
            let [r, g, b] = color.to_rgb8();
            let a = (color.a.clamp(0.0, 1.0) * 255.0).round() as u8;
            let i = ((y as usize) * (width as usize) + (x as usize)) * 4;
            // GPUI samples images as BGRA with straight alpha.
            bytes[i] = b;
            bytes[i + 1] = g;
            bytes[i + 2] = r;
            bytes[i + 3] = a;
        }
    }
    let buffer = ImageBuffer::<Rgba<u8>, _>::from_raw(width, height, bytes)
        .expect("gradient buffer length matches width * height");
    Arc::new(RenderImage::new(SmallVec::<[ImageFrame; 1]>::from_elem(
        ImageFrame::new(buffer),
        1,
    )))
}

fn cached_gradient_image(
    window: &mut Window,
    gradient: &LinearGradient,
    bounds: Bounds<Pixels>,
    width: u32,
    height: u32,
) -> Arc<RenderImage> {
    let key = gradient_image_key(gradient, width, height);
    let mut cache = gradient_image_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(index) = cache.iter().position(|entry| entry.key == key) {
        let image = cache[index].image.clone();
        let entry = cache.remove(index);
        cache.push(entry);
        return image;
    }
    let image = rasterize_gradient(gradient, bounds, width, height);
    const CACHE_LIMIT: usize = 8;
    if cache.len() >= CACHE_LIMIT
        && let Some(oldest) = cache.first()
    {
        let _ = window.drop_image(oldest.image.clone());
        cache.remove(0);
    }
    cache.push(CachedGradientImage {
        key,
        image: image.clone(),
    });
    image
}

/// Orders two gradient stops ascending by position so GPUI's CSS-compliant
/// `linear_gradient` (which treats `pos0 >= pos1` as a hard stop) keeps smooth fades.
fn ordered_two_stops(
    a: gpui_duckx_theme::GradientStop,
    b: gpui_duckx_theme::GradientStop,
) -> (
    gpui_duckx_theme::GradientStop,
    gpui_duckx_theme::GradientStop,
) {
    if a.position > b.position {
        (b, a)
    } else {
        (a, b)
    }
}

/// Paints a 2-stop or multi-stop [`LinearGradient`] inside `bounds` with rounded corners.
pub fn paint_linear_gradient(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    corner_radius: Pixels,
    gradient: &LinearGradient,
) {
    if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) || gradient.stops.is_empty() {
        return;
    }

    if gradient.stops.len() == 1 {
        window.paint_quad(quad(
            bounds,
            corner_radius,
            to_hsla(gradient.stops[0].color),
            Edges::default(),
            transparent_black(),
            BorderStyle::default(),
        ));
        return;
    }

    if gradient.stops.len() == 2 {
        let (s0, s1) = ordered_two_stops(gradient.stops[0], gradient.stops[1]);
        let bg = linear_gradient(
            gradient.angle,
            linear_color_stop(to_hsla(s0.color), s0.position),
            linear_color_stop(to_hsla(s1.color), s1.position),
        );
        window.paint_quad(quad(
            bounds,
            corner_radius,
            bg,
            Edges::default(),
            transparent_black(),
            BorderStyle::default(),
        ));
        return;
    }

    // GPUI's background shader blends exactly two stops inside one quad, which is
    // how gpui-kit paints gradient fills (no shared edge). Slicing a third stop
    // into separate paths leaves a seam: each path antialiases its own edge, and
    // transparent stops show the crack. Sample the whole ramp into one image and
    // clip it with the same rounded quad.
    let scale = window.scale_factor();
    let mut width = (bounds.size.width.as_f32() * scale).round().max(1.0);
    let mut height = (bounds.size.height.as_f32() * scale).round().max(1.0);
    const MAX_EDGE: f32 = 1280.0;
    let edge = width.max(height);
    if edge > MAX_EDGE {
        let shrink = MAX_EDGE / edge;
        width = (width * shrink).round().max(1.0);
        height = (height * shrink).round().max(1.0);
    }
    let image = cached_gradient_image(window, gradient, bounds, width as u32, height as u32);
    let _ = window.paint_image(bounds, bounds, Corners::all(corner_radius), image, 0, false);
}

/// Paints a [`RadialGradient`] inside `bounds` with rounded corners.
pub fn paint_radial_gradient(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    corner_radius: Pixels,
    gradient: &RadialGradient,
) {
    if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) || gradient.stops.is_empty() {
        return;
    }
    if gradient.stops.len() == 1 {
        window.paint_quad(quad(
            bounds,
            corner_radius,
            to_hsla(gradient.stops[0].color),
            Edges::default(),
            transparent_black(),
            BorderStyle::default(),
        ));
        return;
    }

    let scale = window.scale_factor();
    let mut width = (bounds.size.width.as_f32() * scale).round().max(1.0);
    let mut height = (bounds.size.height.as_f32() * scale).round().max(1.0);
    const MAX_EDGE: f32 = 1024.0;
    let edge = width.max(height);
    if edge > MAX_EDGE {
        let shrink = MAX_EDGE / edge;
        width = (width * shrink).round().max(1.0);
        height = (height * shrink).round().max(1.0);
    }
    let iw = width as u32;
    let ih = height as u32;
    let image = cached_radial_gradient_image(window, gradient, iw, ih);
    let _ = window.paint_image(bounds, bounds, Corners::all(corner_radius), image, 0, false);
}

#[derive(Clone, PartialEq, Eq)]
struct RadialGradientImageKey {
    width: u32,
    height: u32,
    cx: i32,
    cy: i32,
    radius: i32,
    spread: GradientSpread,
    stops: Vec<(i32, u8, u8, u8, u8)>,
}

struct CachedRadialGradientImage {
    key: RadialGradientImageKey,
    image: Arc<RenderImage>,
}

fn radial_gradient_image_cache() -> &'static Mutex<Vec<CachedRadialGradientImage>> {
    static CACHE: std::sync::OnceLock<Mutex<Vec<CachedRadialGradientImage>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

fn radial_gradient_image_key(
    gradient: &RadialGradient,
    width: u32,
    height: u32,
) -> RadialGradientImageKey {
    let stops = gradient
        .stops
        .iter()
        .map(|stop| {
            let [r, g, b] = stop.color.to_rgb8();
            (
                (stop.position * 1000.0).round() as i32,
                r,
                g,
                b,
                (stop.color.a.clamp(0.0, 1.0) * 255.0).round() as u8,
            )
        })
        .collect();
    RadialGradientImageKey {
        width,
        height,
        cx: (gradient.center[0] * 1000.0).round() as i32,
        cy: (gradient.center[1] * 1000.0).round() as i32,
        radius: (gradient.radius * 1000.0).round() as i32,
        spread: gradient.spread,
        stops,
    }
}

fn rasterize_radial_gradient(gradient: &RadialGradient, width: u32, height: u32) -> Arc<RenderImage> {
    let mut bytes = vec![0u8; (width as usize) * (height as usize) * 4];
    let w = width.max(1) as f32;
    let h = height.max(1) as f32;
    let cx = gradient.center[0];
    let cy = gradient.center[1];
    let inv_r = 1.0 / gradient.radius.max(1e-4);
    for y in 0..height {
        let v = (y as f32 + 0.5) / h;
        for x in 0..width {
            let u = (x as f32 + 0.5) / w;
            let t = (u - cx).hypot(v - cy) * inv_r;
            let color = gradient.sample(t);
            let [r, g, b] = color.to_rgb8();
            let a = (color.a.clamp(0.0, 1.0) * 255.0).round() as u8;
            let i = ((y as usize) * (width as usize) + (x as usize)) * 4;
            bytes[i] = b;
            bytes[i + 1] = g;
            bytes[i + 2] = r;
            bytes[i + 3] = a;
        }
    }
    let buffer = ImageBuffer::<Rgba<u8>, _>::from_raw(width, height, bytes)
        .expect("radial gradient buffer length matches width * height");
    Arc::new(RenderImage::new(SmallVec::<[ImageFrame; 1]>::from_elem(
        ImageFrame::new(buffer),
        1,
    )))
}

fn cached_radial_gradient_image(
    window: &mut Window,
    gradient: &RadialGradient,
    width: u32,
    height: u32,
) -> Arc<RenderImage> {
    let key = radial_gradient_image_key(gradient, width, height);
    let mut cache = radial_gradient_image_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(index) = cache.iter().position(|entry| entry.key == key) {
        let image = cache[index].image.clone();
        let entry = cache.remove(index);
        cache.push(entry);
        return image;
    }
    let image = rasterize_radial_gradient(gradient, width, height);
    const CACHE_LIMIT: usize = 8;
    if cache.len() >= CACHE_LIMIT
        && let Some(oldest) = cache.first()
    {
        let _ = window.drop_image(oldest.image.clone());
        cache.remove(0);
    }
    cache.push(CachedRadialGradientImage {
        key,
        image: image.clone(),
    });
    image
}

#[derive(Clone, PartialEq, Eq)]
struct ProceduralGradientImageKey {
    kind: u8,
    width: u32,
    height: u32,
    params: Vec<i32>,
}

struct CachedProceduralGradientImage {
    key: ProceduralGradientImageKey,
    image: Arc<RenderImage>,
}

fn procedural_gradient_image_cache() -> &'static Mutex<Vec<CachedProceduralGradientImage>> {
    static CACHE: std::sync::OnceLock<Mutex<Vec<CachedProceduralGradientImage>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

fn q_color_rgba8(c: Color) -> [i32; 4] {
    let [r, g, b] = c.to_rgb8();
    let a = (c.a.clamp(0.0, 1.0) * 255.0).round() as i32;
    [i32::from(r), i32::from(g), i32::from(b), a]
}

fn spread_code(spread: GradientSpread) -> i32 {
    match spread {
        GradientSpread::Pad => 0,
        GradientSpread::Reflect => 1,
        GradientSpread::Repeat => 2,
    }
}

fn paint_procedural_preview(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    corner_radius: Pixels,
    key_kind: u8,
    params: Vec<i32>,
    eval: impl Fn(f32, f32) -> Color,
) {
    if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
        return;
    }
    let scale = window.scale_factor();
    let mut width = (bounds.size.width.as_f32() * scale).round().max(1.0);
    let mut height = (bounds.size.height.as_f32() * scale).round().max(1.0);
    const MAX_EDGE: f32 = 512.0;
    let edge = width.max(height);
    if edge > MAX_EDGE {
        let shrink = MAX_EDGE / edge;
        width = (width * shrink).round().max(1.0);
        height = (height * shrink).round().max(1.0);
    }
    let iw = width as u32;
    let ih = height as u32;
    let key = ProceduralGradientImageKey {
        kind: key_kind,
        width: iw,
        height: ih,
        params,
    };
    let image = {
        let mut cache = procedural_gradient_image_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(index) = cache.iter().position(|entry| entry.key == key) {
            let img = cache[index].image.clone();
            let entry = cache.remove(index);
            cache.push(entry);
            img
        } else {
            let mut bytes = vec![0u8; (iw as usize) * (ih as usize) * 4];
            let wf = iw.max(1) as f32;
            let hf = ih.max(1) as f32;
            for y in 0..ih {
                let v = (y as f32 + 0.5) / hf;
                for x in 0..iw {
                    let u = (x as f32 + 0.5) / wf;
                    let c = eval(u, v);
                    let [r, g, b] = c.to_rgb8();
                    let a = (c.a.clamp(0.0, 1.0) * 255.0).round() as u8;
                    let i = ((y as usize) * (iw as usize) + (x as usize)) * 4;
                    bytes[i] = b;
                    bytes[i + 1] = g;
                    bytes[i + 2] = r;
                    bytes[i + 3] = a;
                }
            }
            let buffer = ImageBuffer::<Rgba<u8>, _>::from_raw(iw, ih, bytes)
                .expect("procedural gradient buffer matches width * height");
            let img = Arc::new(RenderImage::new(SmallVec::<[ImageFrame; 1]>::from_elem(
                ImageFrame::new(buffer),
                1,
            )));
            const CACHE_LIMIT: usize = 16;
            if cache.len() >= CACHE_LIMIT
                && let Some(oldest) = cache.first()
            {
                let _ = window.drop_image(oldest.image.clone());
                cache.remove(0);
            }
            cache.push(CachedProceduralGradientImage {
                key,
                image: img.clone(),
            });
            img
        }
    };
    let _ = window.paint_image(bounds, bounds, Corners::all(corner_radius), image, 0, false);
}

/// Paints a [`ConicGradient`] inside `bounds` with rounded corners.
pub fn paint_conic_gradient(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    corner_radius: Pixels,
    gradient: &ConicGradient,
) {
    let mut params = vec![
        (gradient.center[0] * 1000.0).round() as i32,
        (gradient.center[1] * 1000.0).round() as i32,
        (gradient.angle * 10.0).round() as i32,
        spread_code(gradient.spread),
    ];
    for s in &gradient.stops {
        params.push((s.position * 1000.0).round() as i32);
        params.extend(q_color_rgba8(s.color));
    }
    paint_procedural_preview(window, bounds, corner_radius, 1, params, |u, v| {
        gradient.eval_at(u, v)
    });
}

/// Paints a [`DiamondGradient`] inside `bounds` with rounded corners.
pub fn paint_diamond_gradient(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    corner_radius: Pixels,
    gradient: &DiamondGradient,
) {
    let mut params = vec![
        (gradient.center[0] * 1000.0).round() as i32,
        (gradient.center[1] * 1000.0).round() as i32,
        (gradient.radius * 1000.0).round() as i32,
        (gradient.angle * 10.0).round() as i32,
        spread_code(gradient.spread),
    ];
    for s in &gradient.stops {
        params.push((s.position * 1000.0).round() as i32);
        params.extend(q_color_rgba8(s.color));
    }
    paint_procedural_preview(window, bounds, corner_radius, 2, params, |u, v| {
        gradient.eval_at(u, v)
    });
}

/// Paints a [`FreeformGradient`] inside `bounds` with rounded corners.
pub fn paint_freeform_gradient(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    corner_radius: Pixels,
    gradient: &FreeformGradient,
) {
    let mut params = Vec::with_capacity(gradient.points.len() * 7);
    for p in &gradient.points {
        params.push((p.pos[0] * 1000.0).round() as i32);
        params.push((p.pos[1] * 1000.0).round() as i32);
        params.push((p.spread * 100.0).round() as i32);
        params.extend(q_color_rgba8(p.color));
    }
    paint_procedural_preview(window, bounds, corner_radius, 3, params, |u, v| {
        gradient.eval_at(u, v)
    });
}

/// Paints a [`ColorFill`] (solid color or multi-stop gradient) inside `bounds`.
pub fn paint_color_fill(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    corner_radius: Pixels,
    fill: &ColorFill,
) {
    match fill {
        ColorFill::Solid(color) => {
            if bounds.size.width > px(0.0) && bounds.size.height > px(0.0) {
                window.paint_quad(quad(
                    bounds,
                    corner_radius,
                    to_hsla(*color),
                    Edges::default(),
                    transparent_black(),
                    BorderStyle::default(),
                ));
            }
        }
        ColorFill::LinearGradient(gradient) => {
            paint_linear_gradient(window, bounds, corner_radius, gradient);
        }
        ColorFill::RadialGradient(gradient) => {
            paint_radial_gradient(window, bounds, corner_radius, gradient);
        }
        ColorFill::ConicGradient(gradient) => {
            paint_conic_gradient(window, bounds, corner_radius, gradient);
        }
        ColorFill::DiamondGradient(gradient) => {
            paint_diamond_gradient(window, bounds, corner_radius, gradient);
        }
        ColorFill::FreeformGradient(gradient) => {
            paint_freeform_gradient(window, bounds, corner_radius, gradient);
        }
    }
}

/// Reusable fill swatch / preview supporting solid colors, multi-stop gradients,
/// per-stop opacity over a GPU checkerboard, and tokenized borders.
#[derive(IntoElement)]
pub struct FillPreview {
    fill: ColorFill,
    radius: Option<Pixels>,
    checkerboard: bool,
    bordered: bool,
    border_color: Option<Color>,
    outline: bool,
    outline_width: Option<Pixels>,
    outline_center_bg: Option<Color>,
    width: Option<Pixels>,
    height: Option<Pixels>,
    fill_size: bool,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl FillPreview {
    pub fn new(fill: impl Into<ColorFill>) -> Self {
        Self {
            fill: fill.into(),
            radius: None,
            checkerboard: true,
            bordered: true,
            border_color: None,
            outline: false,
            outline_width: None,
            outline_center_bg: None,
            width: None,
            height: None,
            fill_size: false,
            theme: None,
            density: None,
        }
    }

    pub fn radius(mut self, radius: Pixels) -> Self {
        self.radius = Some(radius);
        self
    }

    pub fn checkerboard(mut self, enabled: bool) -> Self {
        self.checkerboard = enabled;
        self
    }

    pub fn bordered(mut self, bordered: bool) -> Self {
        self.bordered = bordered;
        self
    }

    pub fn border_color(mut self, color: Color) -> Self {
        self.border_color = Some(color);
        self
    }

    /// Renders this swatch as an outline-only border ring with a hollow center.
    pub fn outline(mut self, outline: bool) -> Self {
        self.outline = outline;
        self
    }

    /// Sets the ring thickness when [`outline`](Self::outline) is `true`.
    pub fn outline_width(mut self, width: Pixels) -> Self {
        self.outline_width = Some(width);
        self
    }

    /// Sets the hollow center fill color when [`outline`](Self::outline) is `true`
    /// (defaults to `theme.field.bg`).
    pub fn outline_center_bg(mut self, color: Color) -> Self {
        self.outline_center_bg = Some(color);
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    pub fn height(mut self, height: Pixels) -> Self {
        self.height = Some(height);
        self
    }

    pub fn fill_size(mut self) -> Self {
        self.fill_size = true;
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

    fn resolved_outline_width(&self) -> f32 {
        let side = match (self.width, self.height) {
            (Some(w), Some(h)) => w.as_f32().min(h.as_f32()),
            (Some(w), None) => w.as_f32(),
            (None, Some(h)) => h.as_f32(),
            (None, None) => 16.0,
        };
        let outer_border = if self.bordered { 1.0 } else { 0.0 };
        let max_ring = ((side - 2.0 * outer_border - 4.0) * 0.5).max(1.0);
        let raw = self
            .outline_width
            .map(|w| w.as_f32())
            .unwrap_or_else(|| (side * 0.20).round().max(3.0));
        raw.clamp(1.0, max_ring)
    }
}

fn checker_background(theme: &Theme, window: &Window) -> Background {
    checkerboard(
        to_hsla(theme.text.muted.opacity(0.22)),
        5.0 * window.scale_factor(),
    )
}

impl RenderOnce for FillPreview {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ring_w = self.outline.then(|| self.resolved_outline_width());
        let (theme, _) = resolve_theme(cx, self.theme, self.density);
        let r = self.radius.unwrap_or_else(|| px(theme.frame.radius_min));
        let border_col = self.border_color.unwrap_or(theme.border);

        // GPUI `overflow_hidden` masks to a rectangle. A child background without
        // its own corner radius paints into the wedges outside the curve, so the
        // fill shows past the border. Every painted layer carries `r` itself.
        let mut root = div().relative().rounded(r).overflow_hidden();
        if self.fill_size {
            root = root.size_full();
        } else {
            if let Some(w) = self.width {
                root = root.w(w);
            }
            if let Some(h) = self.height {
                root = root.h(h);
            }
        }

        if self.checkerboard {
            root = root.bg(to_hsla(theme.field.bg)).child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(r)
                    .bg(checker_background(&theme, window)),
            );
        }

        let fill_layer = match self.fill {
            ColorFill::Solid(c) => div()
                .absolute()
                .inset_0()
                .rounded(r)
                .bg(to_hsla(c))
                .into_any_element(),
            ColorFill::LinearGradient(g) if g.stops.len() <= 2 => {
                let (s0, s1) =
                    ordered_two_stops(g.stops[0], g.stops.get(1).copied().unwrap_or(g.stops[0]));
                div()
                    .absolute()
                    .inset_0()
                    .rounded(r)
                    .bg(linear_gradient(
                        g.angle,
                        linear_color_stop(to_hsla(s0.color), s0.position),
                        linear_color_stop(to_hsla(s1.color), s1.position),
                    ))
                    .into_any_element()
            }
            ColorFill::LinearGradient(g) => div()
                .absolute()
                .inset_0()
                .rounded(r)
                .overflow_hidden()
                .child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            paint_linear_gradient(window, bounds, r, &g);
                        },
                    )
                    .size_full(),
                )
                .into_any_element(),
            ColorFill::RadialGradient(g) => div()
                .absolute()
                .inset_0()
                .rounded(r)
                .overflow_hidden()
                .child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            paint_radial_gradient(window, bounds, r, &g);
                        },
                    )
                    .size_full(),
                )
                .into_any_element(),
            ColorFill::ConicGradient(g) => div()
                .absolute()
                .inset_0()
                .rounded(r)
                .overflow_hidden()
                .child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            paint_conic_gradient(window, bounds, r, &g);
                        },
                    )
                    .size_full(),
                )
                .into_any_element(),
            ColorFill::DiamondGradient(g) => div()
                .absolute()
                .inset_0()
                .rounded(r)
                .overflow_hidden()
                .child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            paint_diamond_gradient(window, bounds, r, &g);
                        },
                    )
                    .size_full(),
                )
                .into_any_element(),
            ColorFill::FreeformGradient(g) => div()
                .absolute()
                .inset_0()
                .rounded(r)
                .overflow_hidden()
                .child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            paint_freeform_gradient(window, bounds, r, &g);
                        },
                    )
                    .size_full(),
                )
                .into_any_element(),
        };

        root = root.child(fill_layer);

        if let Some(ring_w) = ring_w {
            let inset = px(ring_w);
            let inner_r = px((r.as_f32() - ring_w).max(0.0));
            let center_bg = self.outline_center_bg.unwrap_or(theme.field.bg);
            let mut cutout = div()
                .absolute()
                .top(inset)
                .right(inset)
                .bottom(inset)
                .left(inset)
                .rounded(inner_r)
                .bg(to_hsla(center_bg));
            if self.bordered {
                cutout = cutout
                    .border_1()
                    .border_color(to_hsla(theme.border.opacity(0.75)));
            }
            root = root.child(cutout);
        }

        if self.bordered {
            root = root.border_1().border_color(to_hsla(border_col));
        }

        root
    }
}

fn is_valid_hex_prefix(s: &str) -> bool {
    let digits = s.strip_prefix('#').unwrap_or(s);
    digits.chars().all(|c| c.is_ascii_hexdigit()) && digits.len() <= 8
}

fn sanitize_hex_edit(prev: &str, raw_next: &str) -> Option<String> {
    if raw_next.is_empty() {
        return Some(String::new());
    }
    if raw_next.len() < prev.len() && (prev.starts_with(raw_next) || prev.strip_prefix('#') == Some(raw_next)) {
        return Some(raw_next.to_string());
    }

    // When pasting into a non-selected field, TextInput inserts the pasted snippet into `prev`.
    // If the inserted snippet itself parses as a hex color, replace rather than concatenate.
    if let Some(suffix) = raw_next.strip_prefix(prev)
        && suffix.chars().count() > 1
    {
        let pasted = suffix.trim().trim_end_matches(';');
        if pasted.is_empty() {
            return None;
        }
        if Color::from_hex(pasted).is_ok()
            && (prev.is_empty()
                || prev == "#"
                || Color::from_hex(prev).is_ok()
                || pasted.starts_with('#')
                || pasted.len() >= 6)
        {
            return Some(if pasted.starts_with('#') {
                pasted.to_string()
            } else {
                format!("#{pasted}")
            });
        }
        let combined = if prev == "#" && pasted.starts_with('#') {
            pasted.to_string()
        } else {
            format!("{prev}{pasted}")
        };
        return is_valid_hex_prefix(&combined).then_some(combined);
    }

    // Handle mid-string paste/insert when the common prefix + suffix isolates a valid hex color.
    if raw_next.len() > prev.len() + 1 && !is_valid_hex_prefix(raw_next.trim().trim_end_matches(';')) {
        let prefix_len = prev
            .char_indices()
            .zip(raw_next.char_indices())
            .take_while(|((_, a), (_, b))| a == b)
            .last()
            .map_or(0, |((i, a), _)| i + a.len_utf8());
        let suffix_len = prev[prefix_len..]
            .chars()
            .rev()
            .zip(raw_next[prefix_len..].chars().rev())
            .take_while(|(a, b)| a == b)
            .map(|(a, _)| a.len_utf8())
            .sum::<usize>();
        let ins_end = raw_next.len().saturating_sub(suffix_len);
        if ins_end > prefix_len {
            let pasted = raw_next[prefix_len..ins_end].trim().trim_end_matches(';');
            if pasted.chars().count() > 1 && Color::from_hex(pasted).is_ok() {
                return Some(if pasted.starts_with('#') {
                    pasted.to_string()
                } else {
                    format!("#{pasted}")
                });
            }
        }
    }

    let cleaned = raw_next.trim().trim_end_matches(';');
    if cleaned.is_empty() {
        return Some(String::new());
    }
    if cleaned.starts_with("##") {
        if prev == "#" && cleaned == "##" {
            return None;
        }
        let normalized = format!("#{}", cleaned.trim_start_matches('#'));
        return is_valid_hex_prefix(&normalized).then_some(normalized);
    }
    if !is_valid_hex_prefix(cleaned) {
        return None;
    }
    if !cleaned.starts_with('#')
        && Color::from_hex(cleaned).is_ok()
        && cleaned.len() >= 3
        && !(cleaned.len() == prev.len() + 1 && cleaned.starts_with(prev))
    {
        return Some(format!("#{cleaned}"));
    }
    Some(cleaned.to_string())
}

fn rgb_close(a: Color, b: Color) -> bool {
    (a.r - b.r).abs() < 1e-4 && (a.g - b.g).abs() < 1e-4 && (a.b - b.b).abs() < 1e-4
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColorModel {
    Hsv,
    Hsl,
    Rgb,
}

#[derive(Clone, Copy, Debug)]
struct HsvSliderState {
    model: ColorModel,
    hue: f32,
    sat: f32,
    val: f32,
    hsl_s: f32,
    hsl_l: f32,
    red: f32,
    green: f32,
    blue: f32,
    last_color: Color,
}

impl HsvSliderState {
    fn new(color: Color) -> Self {
        let (hue, sat, val) = color.to_hsv();
        let (_, hsl_s, hsl_l) = color.to_hsl();
        Self {
            model: ColorModel::Hsv,
            hue,
            sat,
            val,
            hsl_s,
            hsl_l,
            red: color.r,
            green: color.g,
            blue: color.b,
            last_color: color,
        }
    }

    fn sync(&mut self, color: Color) {
        if rgb_close(color, self.last_color) {
            self.last_color = color;
            return;
        }
        let (h, s, v) = color.to_hsv();
        let (_, hs, hl) = color.to_hsl();
        let chromatic = (v > f32::EPSILON && s > f32::EPSILON)
            || (hs > f32::EPSILON && hl > f32::EPSILON && hl < 1.0 - f32::EPSILON);
        if chromatic {
            self.hue = h;
        }
        if v > f32::EPSILON {
            self.sat = s;
        }
        self.val = v;
        self.hsl_s = hs;
        self.hsl_l = hl;
        self.red = color.r;
        self.green = color.g;
        self.blue = color.b;
        self.last_color = color;
    }

    /// Copies the representations the active drag is not authoring, keeping hue
    /// when the color is achromatic so a gray stop does not snap the hue slider.
    fn mirror_from(&mut self, color: Color, source: ColorModel) {
        let (h, s, v) = color.to_hsv();
        let (_, hs, hl) = color.to_hsl();
        if source != ColorModel::Hsv {
            if v > f32::EPSILON {
                if s > f32::EPSILON {
                    self.hue = h;
                }
                self.sat = s;
            }
            self.val = v;
        }
        if source != ColorModel::Hsl {
            self.hsl_s = hs;
            self.hsl_l = hl;
            if source != ColorModel::Hsv
                && hs > f32::EPSILON
                && hl > f32::EPSILON
                && hl < 1.0 - f32::EPSILON
            {
                self.hue = h;
            }
        }
        if source != ColorModel::Rgb {
            self.red = color.r;
            self.green = color.g;
            self.blue = color.b;
        }
    }

    fn commit(&mut self, color: Color, source: ColorModel) -> Color {
        self.mirror_from(color, source);
        self.last_color = color;
        color
    }

    fn set_hue(&mut self, ratio: f32, alpha: f32) -> Color {
        self.hue = ratio.clamp(0.0, 1.0) * 360.0;
        let c = match self.model {
            ColorModel::Hsl => Color::from_hsl(self.hue, self.hsl_s, self.hsl_l, alpha),
            ColorModel::Hsv | ColorModel::Rgb => {
                Color::from_hsv(self.hue, self.sat, self.val, alpha)
            }
        };
        self.commit(c, self.model)
    }

    fn set_sat(&mut self, ratio: f32, alpha: f32) -> Color {
        self.sat = ratio.clamp(0.0, 1.0);
        let c = Color::from_hsv(self.hue, self.sat, self.val, alpha);
        self.commit(c, ColorModel::Hsv)
    }

    fn set_val(&mut self, ratio: f32, alpha: f32) -> Color {
        self.val = ratio.clamp(0.0, 1.0);
        let c = Color::from_hsv(self.hue, self.sat, self.val, alpha);
        self.commit(c, ColorModel::Hsv)
    }

    fn set_hsl_sat(&mut self, ratio: f32, alpha: f32) -> Color {
        self.hsl_s = ratio.clamp(0.0, 1.0);
        let c = Color::from_hsl(self.hue, self.hsl_s, self.hsl_l, alpha);
        self.commit(c, ColorModel::Hsl)
    }

    fn set_lightness(&mut self, ratio: f32, alpha: f32) -> Color {
        self.hsl_l = ratio.clamp(0.0, 1.0);
        let c = Color::from_hsl(self.hue, self.hsl_s, self.hsl_l, alpha);
        self.commit(c, ColorModel::Hsl)
    }

    fn set_red(&mut self, ratio: f32, alpha: f32) -> Color {
        self.red = ratio.clamp(0.0, 1.0);
        self.commit(self.rgb_color(alpha), ColorModel::Rgb)
    }

    fn set_green(&mut self, ratio: f32, alpha: f32) -> Color {
        self.green = ratio.clamp(0.0, 1.0);
        self.commit(self.rgb_color(alpha), ColorModel::Rgb)
    }

    fn set_blue(&mut self, ratio: f32, alpha: f32) -> Color {
        self.blue = ratio.clamp(0.0, 1.0);
        self.commit(self.rgb_color(alpha), ColorModel::Rgb)
    }

    fn rgb_color(&self, alpha: f32) -> Color {
        Color {
            r: self.red,
            g: self.green,
            b: self.blue,
            a: alpha,
        }
    }

    fn set_alpha(&mut self, color: Color, ratio: f32) -> Color {
        let c = color.with_alpha(ratio.clamp(0.0, 1.0));
        self.last_color = c;
        c
    }
}

fn default_gradient_from_solid(color: Color) -> LinearGradient {
    let (h, s, v) = color.to_hsv();
    let end = Color::from_hsv(
        (h + 40.0).rem_euclid(360.0),
        s.clamp(0.45, 1.0),
        v.clamp(0.45, 1.0),
        color.a,
    );
    LinearGradient::two_stop(135.0, color, end)
}

struct ColorPickerPanelState {
    focus_handle: FocusHandle,
    hsv: HsvSliderState,
    draft: String,
    last_color_hex: String,
    last_emitted_hex: Option<String>,
    invalid: bool,
    copied_at: Option<Instant>,
    selected_stop: usize,
    last_selected_stop: usize,
    last_solid: Color,
    last_gradient: LinearGradient,
    last_radial: RadialGradient,
    last_conic: ConicGradient,
    last_diamond: DiamondGradient,
    last_freeform: FreeformGradient,
    has_custom_gradient: bool,
    has_custom_radial: bool,
    has_custom_conic: bool,
    has_custom_diamond: bool,
    has_custom_freeform: bool,
    remove_color_mode: bool,
    remove_gradient_mode: bool,
    eyedropper_generation: u64,
    eyedropper_active: bool,
    eyedropper_alpha: f32,
    eyedropper_restore: Color,
    eyedropper_preview: Option<Color>,
    drag_offset: Point<Pixels>,
    panel_drag: Option<(Point<Pixels>, Point<Pixels>)>,
}

impl ColorPickerPanelState {
    fn new(fill: &ColorFill, cx: &mut Context<Self>) -> Self {
        let initial_color = fill.primary_color();
        let hex = initial_color.to_hex();
        let (
            last_solid,
            last_gradient,
            has_custom_gradient,
            last_radial,
            has_custom_radial,
            last_conic,
            has_custom_conic,
            last_diamond,
            has_custom_diamond,
            last_freeform,
            has_custom_freeform,
        ) = match fill {
            ColorFill::Solid(c) => {
                let g = default_gradient_from_solid(*c);
                let r = RadialGradient::from_linear(&g);
                let co = ConicGradient::from_linear(&g);
                let di = DiamondGradient::from_linear(&g);
                let ff = FreeformGradient::from_linear(&g);
                (*c, g, false, r, false, co, false, di, false, ff, false)
            }
            ColorFill::LinearGradient(g) => {
                let r = RadialGradient::from_linear(g);
                let co = ConicGradient::from_linear(g);
                let di = DiamondGradient::from_linear(g);
                let ff = FreeformGradient::from_linear(g);
                (
                    g.stops[0].color,
                    g.clone(),
                    true,
                    r,
                    false,
                    co,
                    false,
                    di,
                    false,
                    ff,
                    false,
                )
            }
            ColorFill::RadialGradient(r) => {
                let g = r.to_linear(135.0);
                let co = ConicGradient::from_linear(&g);
                let di = DiamondGradient::from_linear(&g);
                let ff = FreeformGradient::from_linear(&g);
                (
                    r.stops[0].color,
                    g,
                    false,
                    r.clone(),
                    true,
                    co,
                    false,
                    di,
                    false,
                    ff,
                    false,
                )
            }
            ColorFill::ConicGradient(co) => {
                let g = co.to_linear(135.0);
                let r = RadialGradient::from_linear(&g);
                let di = DiamondGradient::from_linear(&g);
                let ff = FreeformGradient::from_linear(&g);
                (
                    co.stops[0].color,
                    g,
                    false,
                    r,
                    false,
                    co.clone(),
                    true,
                    di,
                    false,
                    ff,
                    false,
                )
            }
            ColorFill::DiamondGradient(di) => {
                let g = di.to_linear(135.0);
                let r = RadialGradient::from_linear(&g);
                let co = ConicGradient::from_linear(&g);
                let ff = FreeformGradient::from_linear(&g);
                (
                    di.stops[0].color,
                    g,
                    false,
                    r,
                    false,
                    co,
                    false,
                    di.clone(),
                    true,
                    ff,
                    false,
                )
            }
            ColorFill::FreeformGradient(ff) => {
                let g = ff.to_linear(135.0);
                let r = RadialGradient::from_linear(&g);
                let co = ConicGradient::from_linear(&g);
                let di = DiamondGradient::from_linear(&g);
                (
                    ff.points[0].color,
                    g,
                    false,
                    r,
                    false,
                    co,
                    false,
                    di,
                    false,
                    ff.clone(),
                    true,
                )
            }
        };
        Self {
            focus_handle: cx.focus_handle(),
            hsv: HsvSliderState::new(initial_color),
            draft: hex.clone(),
            last_color_hex: hex,
            last_emitted_hex: None,
            invalid: false,
            copied_at: None,
            selected_stop: 0,
            last_selected_stop: 0,
            last_solid,
            last_gradient,
            last_radial,
            last_conic,
            last_diamond,
            last_freeform,
            has_custom_gradient,
            has_custom_radial,
            has_custom_conic,
            has_custom_diamond,
            has_custom_freeform,
            remove_color_mode: false,
            remove_gradient_mode: false,
            eyedropper_generation: 0,
            eyedropper_active: false,
            eyedropper_alpha: initial_color.a,
            eyedropper_restore: initial_color,
            eyedropper_preview: None,
            drag_offset: Point::default(),
            panel_drag: None,
        }
    }

    fn begin_eyedropper(&mut self, restore: Color, alpha: f32) -> u64 {
        self.eyedropper_generation = self.eyedropper_generation.wrapping_add(1);
        self.eyedropper_active = true;
        self.eyedropper_preview = None;
        self.eyedropper_alpha = alpha;
        self.eyedropper_restore = restore;
        self.remove_color_mode = false;
        self.remove_gradient_mode = false;
        self.eyedropper_generation
    }

    fn cancel_eyedropper(&mut self) {
        let restore = self.eyedropper_restore;
        self.eyedropper_active = false;
        self.eyedropper_preview = None;
        self.eyedropper_generation = self.eyedropper_generation.wrapping_add(1);
        self.sync_color(restore, false, true);
    }

    /// Live sample. Returns whether the displayed color changed.
    fn preview_sampled(&mut self, color: Color) -> bool {
        let hex = color.to_hex();
        let changed = self.eyedropper_preview.map(|c| c.to_hex()).as_deref() != Some(hex.as_str());
        self.eyedropper_preview = Some(color);
        if changed {
            self.hsv.sync(color);
            self.draft = hex.clone();
            self.last_color_hex = hex;
            self.last_emitted_hex = None;
            self.invalid = false;
        }
        changed
    }

    fn write_active_color(&mut self, color: Color, fill: &ColorFill) -> ColorFill {
        match fill {
            ColorFill::Solid(_) => {
                self.last_solid = color;
                ColorFill::Solid(color)
            }
            ColorFill::LinearGradient(g) => {
                let idx = self.selected_stop.min(g.stops.len().saturating_sub(1));
                let next_g = g.set_stop_color(idx, color);
                self.last_gradient = next_g.clone();
                ColorFill::LinearGradient(next_g)
            }
            ColorFill::RadialGradient(g) => {
                let idx = self.selected_stop.min(g.stops.len().saturating_sub(1));
                let next_g = g.set_stop_color(idx, color);
                self.last_radial = next_g.clone();
                ColorFill::RadialGradient(next_g)
            }
            ColorFill::ConicGradient(g) => {
                let idx = self.selected_stop.min(g.stops.len().saturating_sub(1));
                let next_g = g.with_stop_color(idx, color);
                self.last_conic = next_g.clone();
                ColorFill::ConicGradient(next_g)
            }
            ColorFill::DiamondGradient(g) => {
                let idx = self.selected_stop.min(g.stops.len().saturating_sub(1));
                let next_g = g.with_stop_color(idx, color);
                self.last_diamond = next_g.clone();
                ColorFill::DiamondGradient(next_g)
            }
            ColorFill::FreeformGradient(g) => {
                let idx = self.selected_stop.min(g.points.len().saturating_sub(1));
                let next_g = g.with_point_color(idx, color);
                self.last_freeform = next_g.clone();
                ColorFill::FreeformGradient(next_g)
            }
        }
    }

    fn sync_color(&mut self, color: Color, is_focused: bool, force_reset: bool) {
        self.hsv.sync(color);
        let hex = color.to_hex();
        if force_reset || !is_focused {
            self.draft = hex.clone();
            self.last_color_hex = hex;
            self.last_emitted_hex = None;
            self.invalid = false;
        } else if hex != self.last_color_hex {
            if self.last_emitted_hex.as_deref() == Some(hex.as_str()) {
                self.last_color_hex = hex;
                self.last_emitted_hex = None;
            } else {
                self.draft = hex.clone();
                self.last_color_hex = hex;
                self.last_emitted_hex = None;
                self.invalid = false;
            }
        }
    }

    fn sync_fill(&mut self, fill: &ColorFill, is_focused: bool) {
        match fill {
            ColorFill::Solid(c) => {
                self.last_solid = *c;
                if !self.eyedropper_active {
                    self.sync_color(*c, is_focused, false);
                }
            }
            ColorFill::LinearGradient(g) => {
                self.last_gradient = g.clone();
                self.has_custom_gradient = true;
                let max_idx = g.stops.len().saturating_sub(1);
                self.selected_stop = self.selected_stop.min(max_idx);
                let stop_changed = self.selected_stop != self.last_selected_stop;
                self.last_selected_stop = self.selected_stop;
                if !self.eyedropper_active {
                    let c = g.stops[self.selected_stop].color;
                    self.sync_color(c, is_focused, stop_changed);
                }
            }
            ColorFill::RadialGradient(g) => {
                self.last_radial = g.clone();
                self.has_custom_radial = true;
                let max_idx = g.stops.len().saturating_sub(1);
                self.selected_stop = self.selected_stop.min(max_idx);
                let stop_changed = self.selected_stop != self.last_selected_stop;
                self.last_selected_stop = self.selected_stop;
                if !self.eyedropper_active {
                    let c = g.stops[self.selected_stop].color;
                    self.sync_color(c, is_focused, stop_changed);
                }
            }
            ColorFill::ConicGradient(g) => {
                self.last_conic = g.clone();
                self.has_custom_conic = true;
                let max_idx = g.stops.len().saturating_sub(1);
                self.selected_stop = self.selected_stop.min(max_idx);
                let stop_changed = self.selected_stop != self.last_selected_stop;
                self.last_selected_stop = self.selected_stop;
                if !self.eyedropper_active {
                    let c = g.stops[self.selected_stop].color;
                    self.sync_color(c, is_focused, stop_changed);
                }
            }
            ColorFill::DiamondGradient(g) => {
                self.last_diamond = g.clone();
                self.has_custom_diamond = true;
                let max_idx = g.stops.len().saturating_sub(1);
                self.selected_stop = self.selected_stop.min(max_idx);
                let stop_changed = self.selected_stop != self.last_selected_stop;
                self.last_selected_stop = self.selected_stop;
                if !self.eyedropper_active {
                    let c = g.stops[self.selected_stop].color;
                    self.sync_color(c, is_focused, stop_changed);
                }
            }
            ColorFill::FreeformGradient(g) => {
                self.last_freeform = g.clone();
                self.has_custom_freeform = true;
                let max_idx = g.points.len().saturating_sub(1);
                self.selected_stop = self.selected_stop.min(max_idx);
                let stop_changed = self.selected_stop != self.last_selected_stop;
                self.last_selected_stop = self.selected_stop;
                if !self.eyedropper_active {
                    let c = g.points[self.selected_stop].color;
                    self.sync_color(c, is_focused, stop_changed);
                }
            }
        }
    }

    fn is_copied(&self) -> bool {
        self.copied_at
            .is_some_and(|t| t.elapsed() < COPIED_FEEDBACK_DURATION)
    }

    fn mark_copied(&mut self) {
        self.copied_at = Some(Instant::now());
    }
}

#[derive(Clone)]
struct PickerScrubDrag {
    id: ElementId,
}

#[derive(Clone)]
struct GradientStopDrag {
    id: ElementId,
}

struct EmptyDragView;

impl Render for EmptyDragView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_0()
    }
}

enum TrackFill {
    Rainbow(Vec<Color>),
    Gradient(Color, Color),
    AlphaGradient(Color, Color),
    Progress(Color),
}

/// Reusable circular color swatch grid (`SwatchGrid`, `DESIGN.md` §3.2 rule 5 & §6.5).
#[derive(IntoElement)]
pub struct SwatchGrid {
    id: ElementId,
    colors: Vec<Color>,
    selected: Color,
    locked_count: usize,
    on_select: Option<ColorCallback>,
    on_remove: Option<ColorCallback>,
    remove_mode: bool,
    show_tooltips: bool,
    locked_tooltip_description: Option<SharedString>,
    tooltip_description: Option<SharedString>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl SwatchGrid {
    pub fn new(id: impl Into<ElementId>, colors: Vec<Color>, selected: Color) -> Self {
        Self {
            id: id.into(),
            colors,
            selected,
            locked_count: 0,
            on_select: None,
            on_remove: None,
            remove_mode: false,
            show_tooltips: false,
            locked_tooltip_description: None,
            tooltip_description: None,
            theme: None,
            density: None,
        }
    }

    pub fn accent_palette(id: impl Into<ElementId>, selected: Color) -> Self {
        let colors = ACCENT_PALETTE.iter().copied().map(Color::hex).collect();
        Self::new(id, colors, selected)
    }

    /// Number of leading swatches that are built-in / immutable and cannot be removed.
    pub fn locked_count(mut self, count: usize) -> Self {
        self.locked_count = count;
        self
    }

    pub fn on_select(mut self, cb: impl Fn(Color, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(cb));
        self
    }

    /// Invoked when removing a swatch (right-click, or left-click when `remove_mode(true)`).
    pub fn on_remove(mut self, cb: impl Fn(Color, &mut Window, &mut App) + 'static) -> Self {
        self.on_remove = Some(Rc::new(cb));
        self
    }

    /// Marks removable swatches with a delete indicator and routes left-click to `on_remove`.
    pub fn remove_mode(mut self, remove_mode: bool) -> Self {
        self.remove_mode = remove_mode;
        self
    }

    /// Shows each swatch's `#rrggbb` hex tooltip on hover.
    pub fn show_tooltips(mut self, show: bool) -> Self {
        self.show_tooltips = show;
        self
    }

    /// Optional secondary tooltip description for locked (`index < locked_count`) swatches.
    pub fn locked_tooltip_description(mut self, description: impl Into<SharedString>) -> Self {
        self.locked_tooltip_description = Some(description.into());
        self
    }

    /// Optional secondary tooltip description shown beneath the swatch hex in normal mode.
    pub fn tooltip_description(mut self, description: impl Into<SharedString>) -> Self {
        self.tooltip_description = Some(description.into());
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
}

impl RenderOnce for SwatchGrid {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = theme.control_sizes(density);
        let grid_remove_mode = self.remove_mode && self.on_remove.is_some();

        let mut grid = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(theme.frame.gap(FrameTier::Medium)));

        for (ix, swatch) in self.colors.into_iter().enumerate() {
            let is_locked = ix < self.locked_count;
            let removable = !is_locked && self.on_remove.is_some();
            let item_remove_active = grid_remove_mode && removable;
            let active = !grid_remove_mode && same_palette_color(swatch, self.selected);
            let rim = swatch.mix(Color::BLACK, 0.18);
            let cb_select = self.on_select.clone();
            let cb_remove = self.on_remove.clone();
            let swatch_id: SharedString = format!("{}-{ix}", self.id).into();
            let mut item = div()
                .id(swatch_id)
                .w(px(sizes.swatch))
                .h(px(sizes.swatch))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(to_hsla(swatch))
                .when(item_remove_active, |d| {
                    let x_color = if swatch.relative_luminance() > 0.35 {
                        Color::BLACK
                    } else {
                        Color::WHITE
                    };
                    d.border_2()
                        .border_color(to_hsla(theme.button.danger_fg))
                        .child(
                            Icon::new("x")
                                .size(px((sizes.swatch * 0.55).round()))
                                .color(x_color)
                                .theme(theme.clone()),
                        )
                })
                .when(grid_remove_mode && is_locked, |d| {
                    d.opacity(0.42).border_1().border_color(to_hsla(rim))
                })
                .when(!grid_remove_mode && active, |d| {
                    d.border_2().border_color(to_hsla(theme.text.primary))
                })
                .when(!grid_remove_mode && !active, |d| {
                    d.border_1().border_color(to_hsla(rim))
                });

            if grid_remove_mode {
                if removable && let Some(rm) = cb_remove.clone() {
                    let rm_left = rm.clone();
                    item = item
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                            cx.stop_propagation();
                            rm_left(swatch, w, cx);
                        })
                        .on_mouse_down(MouseButton::Right, move |_, w, cx| {
                            cx.stop_propagation();
                            rm(swatch, w, cx);
                        });
                } else {
                    item = item
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
                }
            } else {
                if let Some(f) = cb_select {
                    item =
                        item.cursor_pointer()
                            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                cx.stop_propagation();
                                f(swatch, w, cx);
                            });
                }
                if removable && let Some(rm) = cb_remove {
                    item =
                        item.cursor_pointer()
                            .on_mouse_down(MouseButton::Right, move |_, w, cx| {
                                cx.stop_propagation();
                                rm(swatch, w, cx);
                            });
                }
            }

            if self.show_tooltips {
                let hex = normalize_palette_color(swatch).to_hex();
                let (title, desc) = if item_remove_active {
                    (
                        SharedString::from(format!("Remove {hex}")),
                        Some(SharedString::from("Click to delete")),
                    )
                } else if grid_remove_mode && is_locked {
                    (
                        SharedString::from(hex),
                        Some(SharedString::from("Built-in · cannot be deleted")),
                    )
                } else if is_locked {
                    (
                        SharedString::from(hex),
                        self.locked_tooltip_description.clone(),
                    )
                } else {
                    (SharedString::from(hex), self.tooltip_description.clone())
                };
                let tip_theme = theme.clone();
                item = item.tooltip(move |_, cx| {
                    let mut tip = Tooltip::new(title.clone())
                        .theme(tip_theme.clone())
                        .density(density);
                    if let Some(ref d) = desc {
                        tip = tip.description(d.clone());
                    }
                    tip.into_view(cx)
                });
            }

            grid = grid.child(item);
        }

        grid
    }
}

/// Transient app-global state while dragging a swatch color across the UI.
#[derive(Clone, Debug)]
pub struct ActiveColorDrop {
    pub color: Color,
    pub consumed: bool,
}

impl gpui::Global for ActiveColorDrop {}

/// Swatch trigger + floating popover (or inline panel) supporting Solid colors and
/// multi-stop Linear Gradients (per-stop color + opacity), editable hex input with copy button,
/// transparency toggle, screen eyedropper, presets, and Built-in + Custom color palettes.
#[derive(IntoElement)]
pub struct ColorPicker {
    id: ElementId,
    fill: ColorFill,
    allow_gradient: bool,
    allow_radial_gradient: bool,
    allow_extended_gradients: bool,
    selected_index: Option<usize>,
    show_hex: bool,
    outline: bool,
    label: Option<SharedString>,
    tooltip_title: Option<SharedString>,
    tooltip_description: Option<SharedString>,
    open: Option<bool>,
    inline_panel: bool,
    compact: bool,
    draggable: bool,
    close_on_outside_click: bool,
    width: Option<Pixels>,
    disabled: bool,
    driven: bool,
    force_state: Option<InteractionState>,
    custom_colors: Vec<Color>,
    custom_gradients: Vec<LinearGradient>,
    on_toggle_open: Option<ActionCallback>,
    on_close: Option<ActionCallback>,
    on_select_index: Option<IndexCallback>,
    on_change: Option<ColorCallback>,
    on_fill_change: Option<FillCallback>,
    on_add_color: Option<ColorCallback>,
    on_remove_color: Option<ColorCallback>,
    on_add_gradient: Option<GradientCallback>,
    on_remove_gradient: Option<GradientCallback>,
    on_eyedropper: Option<ActionCallback>,
    on_copy: Option<CopyCallback>,
    theme: Option<Theme>,
    panel_theme: Option<Theme>,
    density: Option<Density>,
}

impl ColorPicker {
    pub fn new(id: impl Into<ElementId>, color: Color) -> Self {
        Self {
            id: id.into(),
            fill: ColorFill::Solid(color),
            allow_gradient: false,
            allow_radial_gradient: false,
            allow_extended_gradients: false,
            selected_index: None,
            show_hex: false,
            outline: false,
            label: None,
            tooltip_title: None,
            tooltip_description: None,
            open: None,
            inline_panel: false,
            compact: false,
            draggable: true,
            close_on_outside_click: true,
            width: None,
            disabled: false,
            driven: false,
            force_state: None,
            custom_colors: Vec::new(),
            custom_gradients: Vec::new(),
            on_toggle_open: None,
            on_close: None,
            on_select_index: None,
            on_change: None,
            on_fill_change: None,
            on_add_color: None,
            on_remove_color: None,
            on_add_gradient: None,
            on_remove_gradient: None,
            on_eyedropper: None,
            on_copy: None,
            theme: None,
            panel_theme: None,
            density: None,
        }
    }

    /// Creates a `ColorPicker` configured for both Solid and LinearGradient fills.
    pub fn fill(id: impl Into<ElementId>, fill: impl Into<ColorFill>) -> Self {
        Self {
            id: id.into(),
            fill: fill.into(),
            allow_gradient: true,
            allow_radial_gradient: false,
            allow_extended_gradients: false,
            selected_index: None,
            show_hex: false,
            outline: false,
            label: None,
            tooltip_title: None,
            tooltip_description: None,
            open: None,
            inline_panel: false,
            compact: false,
            draggable: true,
            close_on_outside_click: true,
            width: None,
            disabled: false,
            driven: false,
            force_state: None,
            custom_colors: Vec::new(),
            custom_gradients: Vec::new(),
            on_toggle_open: None,
            on_close: None,
            on_select_index: None,
            on_change: None,
            on_fill_change: None,
            on_add_color: None,
            on_remove_color: None,
            on_add_gradient: None,
            on_remove_gradient: None,
            on_eyedropper: None,
            on_copy: None,
            theme: None,
            panel_theme: None,
            density: None,
        }
    }

    pub fn allow_gradient(mut self, allow: bool) -> Self {
        self.allow_gradient = allow;
        self
    }

    /// Enables the Radial gradient tab alongside Solid and Linear when `allow_gradient` is true.
    pub fn allow_radial_gradient(mut self, allow: bool) -> Self {
        self.allow_radial_gradient = allow;
        self
    }

    /// Enables all 6 fill modes (`Solid`, `Linear`, `Radial`, `Conic`, `Diamond`, `Freeform`)
    /// using an icon-only segmented switcher with tooltips. Defaults to `false`.
    pub fn allow_extended_gradients(mut self, allow: bool) -> Self {
        self.allow_extended_gradients = allow;
        self
    }

    /// Optional externally controlled active stop/point index (syncs on-canvas selection).
    pub fn selected_index(mut self, index: Option<usize>) -> Self {
        self.selected_index = index;
        self
    }

    /// Notified when the user selects a different stop or freeform point inside the panel.
    pub fn on_select_index(mut self, cb: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select_index = Some(Rc::new(cb));
        self
    }

    /// Shows a top `grip-vertical` drag zone on floating popovers so the user can reposition them.
    /// Defaults to `true`.
    pub fn draggable(mut self, draggable: bool) -> Self {
        self.draggable = draggable;
        self
    }

    /// Whether clicking outside a floating popover closes it. Defaults to `true`.
    /// Set to `false` when the user needs to interact with on-canvas handles (e.g. gradients)
    /// while the picker remains open.
    pub fn close_on_outside_click(mut self, close: bool) -> Self {
        self.close_on_outside_click = close;
        self
    }

    /// Shows the trigger value readout (HEX for solid colors, angle summary for gradients)
    /// next to the swatch. Defaults to `false`.
    pub fn show_hex(mut self, show: bool) -> Self {
        self.show_hex = show;
        self
    }

    /// Renders the trigger swatch as an outline-only border ring (e.g. for Stroke pickers).
    pub fn outline(mut self, outline: bool) -> Self {
        self.outline = outline;
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Attaches a floating [`Tooltip`] shown when hovering the trigger (hidden while open).
    pub fn tooltip(mut self, title: impl Into<SharedString>) -> Self {
        self.tooltip_title = Some(title.into());
        self
    }

    /// Optional secondary description or shortcut badge shown inside the hover [`Tooltip`].
    pub fn tooltip_description(mut self, description: impl Into<SharedString>) -> Self {
        self.tooltip_description = Some(description.into());
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    /// Renders the full ColorPicker panel inline instead of a trigger chip + popover.
    pub fn inline_panel(mut self, inline: bool) -> Self {
        self.inline_panel = inline;
        self
    }

    /// Uses compact field-row height (`sizes.field_row`) and smaller swatch/text.
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    /// Sets a fixed width on the trigger chip (ignored when `inline_panel(true)`).
    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn driven(mut self, driven: bool) -> Self {
        self.driven = driven;
        self
    }

    pub fn custom_colors(mut self, colors: Vec<Color>) -> Self {
        self.custom_colors = colors;
        self
    }

    pub fn custom_gradients(mut self, gradients: Vec<LinearGradient>) -> Self {
        self.custom_gradients = gradients;
        self
    }

    pub fn on_toggle_open(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle_open = Some(Rc::new(cb));
        self
    }

    /// Explicit close callback used when clicking outside the popover.
    /// Falls back to `on_toggle_open` when omitted.
    pub fn on_close(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(cb));
        self
    }

    pub fn on_change(mut self, cb: impl Fn(Color, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(cb));
        self
    }

    pub fn on_fill_change(
        mut self,
        cb: impl Fn(ColorFill, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_fill_change = Some(Rc::new(cb));
        self
    }

    pub fn on_add_color(mut self, cb: impl Fn(Color, &mut Window, &mut App) + 'static) -> Self {
        self.on_add_color = Some(Rc::new(cb));
        self
    }

    pub fn on_remove_color(mut self, cb: impl Fn(Color, &mut Window, &mut App) + 'static) -> Self {
        self.on_remove_color = Some(Rc::new(cb));
        self
    }

    pub fn on_add_gradient(
        mut self,
        cb: impl Fn(LinearGradient, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_add_gradient = Some(Rc::new(cb));
        self
    }

    pub fn on_remove_gradient(
        mut self,
        cb: impl Fn(LinearGradient, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_remove_gradient = Some(Rc::new(cb));
        self
    }

    /// Notified when a screen-eyedropper session starts.
    /// The picker still samples the screen and applies the color through
    /// [`Self::on_change`] / [`Self::on_fill_change`].
    pub fn on_eyedropper(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_eyedropper = Some(Rc::new(cb));
        self
    }

    pub fn on_copy(mut self, cb: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_copy = Some(Rc::new(cb));
        self
    }

    pub fn theme(mut self, theme: Theme) -> Self {
        self.theme = Some(theme);
        self
    }

    /// Optional theme override used for the floating popover panel (for example,
    /// an unscaled base theme when the trigger lives inside a zoomed `NodeCard`).
    pub fn panel_theme(mut self, theme: Theme) -> Self {
        self.panel_theme = Some(theme);
        self
    }

    pub fn density(mut self, density: Density) -> Self {
        self.density = Some(density);
        self
    }

    pub fn force_state(mut self, state: Option<InteractionState>) -> Self {
        self.force_state = state;
        self
    }

    /// Preferred width of the panel hex field: `#rrggbbaa` in the compact mono face,
    /// plus the field's horizontal insets and border. The field may shrink below this.
    fn hex_field_width(theme: &Theme, density: Density) -> f32 {
        let sizes = theme.control_sizes(density);
        let font = theme.typography.size(TextSize::Md);
        let text = (font * MONO_ADVANCE_EM * 9.0).ceil();
        text + 2.0 * sizes.inset_x_compact + 2.0
    }

    /// Fixed horizontal slot width for the trigger value readout (`#rrggbbaa` or `Linear 359°`)
    /// so editing color channels or alpha never shifts the trigger width or anchored popover.
    fn readout_slot_width(compact: bool, gradient_capable: bool, theme: &Theme) -> f32 {
        let font_size = theme
            .typography
            .size(if compact { TextSize::Sm } else { TextSize::Md });
        let em_units = if gradient_capable { 7.2 } else { 6.2 };
        (font_size * em_units).ceil()
    }

    /// Outer panel width sized to fit exactly [`SAVED_SWATCH_COLUMNS`] (11) saved color
    /// swatches per row using the active `Theme` frame paddings/gaps and `Density` swatch size.
    fn panel_width(theme: &Theme, density: Density) -> f32 {
        let sizes = theme.control_sizes(density);
        let cols = SAVED_SWATCH_COLUMNS as f32;
        let swatch_gap = theme.frame.gap(FrameTier::Medium);
        let swatches_row = cols * sizes.swatch + (cols - 1.0) * swatch_gap;
        let palette_inset = 2.0 * theme.frame.padding(FrameTier::Medium);
        let outer_inset = 2.0 * (theme.frame.padding(FrameTier::Large) + PANEL_BORDER_WIDTH);
        swatches_row + palette_inset + outer_inset
    }

    /// Snapped logical panel width accounting for GPUI's per-element device-pixel rounding
    /// so fractional DPI scales never wrap the 11th swatch onto a new row.
    fn panel_width_for_scale(theme: &Theme, density: Density, scale_factor: f32) -> f32 {
        let base = Self::panel_width(theme, density);
        if !scale_factor.is_finite() || scale_factor <= 0.0 {
            return base;
        }
        let sizes = theme.control_sizes(density);
        let cols = SAVED_SWATCH_COLUMNS as f32;
        let swatch_gap = theme.frame.gap(FrameTier::Medium);
        let need_grid_dp = cols * snap_dp(sizes.swatch, scale_factor)
            + (cols - 1.0) * snap_dp(swatch_gap, scale_factor);
        let chrome_dp = 2.0
            * (snap_dp(theme.frame.padding(FrameTier::Large), scale_factor)
                + snap_stroke_dp(PANEL_BORDER_WIDTH, scale_factor))
            + 2.0 * snap_dp(theme.frame.padding(FrameTier::Medium), scale_factor);
        let min_panel_dp = need_grid_dp + chrome_dp;
        if snap_dp(base, scale_factor) >= min_panel_dp {
            base
        } else {
            let candidate = (min_panel_dp / scale_factor).max(base);
            if snap_dp(candidate, scale_factor) >= min_panel_dp {
                candidate
            } else {
                (min_panel_dp + 0.5) / scale_factor
            }
        }
    }

    fn ratio_for_x(x: f32, bounds: Bounds<Pixels>) -> f32 {
        let w = bounds.size.width.as_f32().max(1.0);
        ((x - bounds.left().as_f32()) / w).clamp(0.0, 1.0)
    }

    #[allow(clippy::too_many_arguments)]
    fn gradient_slider_row(
        id: ElementId,
        label: &'static str,
        ratio: f32,
        readout: String,
        track_fill: TrackFill,
        on_ratio: Option<RatioCallback>,
        theme: &Theme,
        density: Density,
        window: &Window,
    ) -> impl IntoElement {
        let sizes = theme.control_sizes(density);
        let ratio = ratio.clamp(0.0, 1.0);
        let thumb_size = sizes.slider_thumb;
        // Desktop rows hug the thumb. Touch keeps the 44px hit target.
        let hit_h = if density == Density::Touch {
            thumb_size.max(sizes.min_hit_target)
        } else {
            thumb_size.max(sizes.color_rail)
        };
        let label_w = if label.len() <= 3 { 28.0 } else { 48.0 };
        let bounds_cell: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
        let bounds_writer = bounds_cell.clone();

        let tracker = canvas(
            |bounds, _, _| bounds,
            move |bounds, _, _, _| bounds_writer.set(Some(bounds)),
        );

        let thumb_radius = px(theme.slider.thumb_radius.min(thumb_size * 0.5));
        let rail_radius = px(theme.frame.radius_min);

        let bar = match track_fill {
            TrackFill::Rainbow(stops) => div()
                .w_full()
                .h(px(sizes.color_rail))
                .rounded(rail_radius)
                .overflow_hidden()
                .border_1()
                .border_color(to_hsla(theme.border))
                .flex()
                .flex_row()
                .children(
                    stops
                        .into_iter()
                        .map(|c| div().flex_1().h_full().bg(to_hsla(c))),
                )
                .into_any_element(),
            TrackFill::Gradient(start, end) => div()
                .w_full()
                .h(px(sizes.color_rail))
                .rounded(rail_radius)
                .overflow_hidden()
                .bg(to_hsla(theme.field.bg))
                .border_1()
                .border_color(to_hsla(theme.border))
                .child(div().size_full().bg(linear_gradient(
                    90.0,
                    linear_color_stop(to_hsla(start), 0.0),
                    linear_color_stop(to_hsla(end), 1.0),
                )))
                .into_any_element(),
            TrackFill::AlphaGradient(start, end) => div()
                .relative()
                .w_full()
                .h(px(sizes.color_rail))
                .rounded(rail_radius)
                .overflow_hidden()
                .bg(to_hsla(theme.field.bg))
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(checker_background(theme, window)),
                )
                .child(div().absolute().inset_0().bg(linear_gradient(
                    90.0,
                    linear_color_stop(to_hsla(start), 0.0),
                    linear_color_stop(to_hsla(end), 1.0),
                )))
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(rail_radius)
                        .border_1()
                        .border_color(to_hsla(theme.border)),
                )
                .into_any_element(),
            TrackFill::Progress(fill_color) => div()
                .w_full()
                .h(px(sizes.slider_rail))
                .rounded(rail_radius)
                .overflow_hidden()
                .bg(to_hsla(theme.scrollbar.track))
                .border_1()
                .border_color(to_hsla(theme.border))
                .child(
                    div()
                        .h_full()
                        .w(relative(ratio))
                        .rounded(rail_radius)
                        .bg(to_hsla(fill_color)),
                )
                .into_any_element(),
        };

        let drag_id = id.clone();
        let mut slider = div()
            .id(id)
            .relative()
            .flex_1()
            .h(px(hit_h))
            .flex()
            .items_center()
            .child(div().absolute().inset_0().child(tracker))
            .child(bar)
            .child(
                div()
                    .absolute()
                    .left(relative(ratio))
                    .ml(px(-thumb_size * 0.5))
                    .w(px(thumb_size))
                    .h(px(thumb_size))
                    .rounded(thumb_radius)
                    .bg(to_hsla(theme.slider.thumb_bg))
                    .border_2()
                    .border_color(to_hsla(theme.text.primary)),
            );

        if let Some(cb) = on_ratio {
            let cb_down = cb.clone();
            let cell = bounds_cell;
            slider = slider
                .cursor(CursorStyle::PointingHand)
                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    cx.stop_propagation();
                    if let Some(b) = cell.get() {
                        cb_down(Self::ratio_for_x(ev.position.x.as_f32(), b), window, cx);
                    }
                })
                .on_drag(
                    PickerScrubDrag {
                        id: drag_id.clone(),
                    },
                    |_, _, _, cx| cx.new(|_| EmptyDragView),
                )
                .on_drag_move::<PickerScrubDrag>(
                    move |ev: &DragMoveEvent<PickerScrubDrag>, window, cx| {
                        if ev.drag(cx).id == drag_id {
                            cb(
                                Self::ratio_for_x(ev.event.position.x.as_f32(), ev.bounds),
                                window,
                                cx,
                            );
                        }
                    },
                );
        }

        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(theme.frame.gap(FrameTier::Medium)))
            .child(
                div().w(px(label_w)).child(
                    Text::new(label)
                        .xs()
                        .secondary()
                        .nowrap()
                        .theme(theme.clone()),
                ),
            )
            .child(slider)
            .child(
                div()
                    .w(px(sizes.button_md + sizes.inset_icon_compact))
                    .flex()
                    .justify_end()
                    .child(Text::new(readout).xs().mono().muted().theme(theme.clone())),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn build_gradient_section(
        id: &ElementId,
        grad: &LinearGradient,
        selected_stop: usize,
        disabled: bool,
        panel_state: &gpui::Entity<ColorPickerPanelState>,
        emit_fill: Option<FillCallback>,
        on_select_index: Option<IndexCallback>,
        theme: &Theme,
        density: Density,
        window: &Window,
    ) -> impl IntoElement {
        let sizes = theme.control_sizes(density);
        let thumb_size = sizes.slider_thumb;
        let thumb_radius = px(theme.slider.thumb_radius.min(thumb_size * 0.5));
        let hit_h = thumb_size.max(sizes.min_hit_target);
        let rail_h = (sizes.color_rail * 1.6).round();
        let sel = selected_stop.min(grad.stops.len().saturating_sub(1));
        let active_stop = grad.stops[sel];

        let stop_summary = format!(
            "Stop {}/{} · {:.0}% · α {:.0}%",
            sel + 1,
            grad.stops.len(),
            active_stop.position * 100.0,
            active_stop.color.a * 100.0
        );

        let can_add = !disabled && emit_fill.is_some() && grad.stops.len() < MAX_GRADIENT_STOPS;
        let can_remove = !disabled && emit_fill.is_some() && grad.stops.len() > MIN_GRADIENT_STOPS;
        let can_edit = !disabled && emit_fill.is_some();

        let add_btn = {
            let st_ent = panel_state.clone();
            let g_clone = grad.clone();
            let emit = emit_fill.clone();
            let sel_cb = on_select_index.clone();
            Button::icon_square("plus")
                .id(SharedString::from(format!("{id}-stop-add")))
                .compact()
                .disabled(!can_add)
                .tooltip("Add stop")
                .on_click(move |w, cx| {
                    if let Some(ref cb) = emit {
                        w.blur(cx);
                        let (next, new_idx) = st_ent.update(cx, |st, cx| {
                            let s = st.selected_stop.min(g_clone.stops.len().saturating_sub(1));
                            let (next, new_idx) = g_clone.add_stop_midpoint(s);
                            st.selected_stop = new_idx;
                            st.last_gradient = next.clone();
                            cx.notify();
                            (next, new_idx)
                        });
                        if let Some(ref scb) = sel_cb {
                            scb(new_idx, w, cx);
                        }
                        cb(ColorFill::LinearGradient(next), w, cx);
                    }
                })
                .theme(theme.clone())
                .density(density)
        };

        let reverse_btn = {
            let st_ent = panel_state.clone();
            let g_clone = grad.clone();
            let emit = emit_fill.clone();
            let sel_cb = on_select_index.clone();
            Button::icon_square("arrows-left-right")
                .id(SharedString::from(format!("{id}-stop-rev")))
                .compact()
                .disabled(!can_edit)
                .tooltip("Reverse stops")
                .on_click(move |w, cx| {
                    if let Some(ref cb) = emit {
                        w.blur(cx);
                        let (next, next_sel) = st_ent.update(cx, |st, cx| {
                            let next = g_clone.reversed();
                            let count = next.stops.len();
                            if count > 0 {
                                st.selected_stop =
                                    (count - 1).saturating_sub(st.selected_stop.min(count - 1));
                            }
                            st.last_gradient = next.clone();
                            cx.notify();
                            (next, st.selected_stop)
                        });
                        if let Some(ref scb) = sel_cb {
                            scb(next_sel, w, cx);
                        }
                        cb(ColorFill::LinearGradient(next), w, cx);
                    }
                })
                .theme(theme.clone())
                .density(density)
        };

        let rotate_btn = {
            let st_ent = panel_state.clone();
            let g_clone = grad.clone();
            let emit = emit_fill.clone();
            Button::icon_square("rotate-clockwise")
                .id(SharedString::from(format!("{id}-grad-rot")))
                .compact()
                .disabled(!can_edit)
                .tooltip("Rotate +45°")
                .on_click(move |w, cx| {
                    if let Some(ref cb) = emit {
                        let next = st_ent.update(cx, |st, cx| {
                            let next = g_clone.with_angle(g_clone.angle + 45.0);
                            st.last_gradient = next.clone();
                            cx.notify();
                            next
                        });
                        cb(ColorFill::LinearGradient(next), w, cx);
                    }
                })
                .theme(theme.clone())
                .density(density)
        };

        let remove_btn = {
            let st_ent = panel_state.clone();
            let g_clone = grad.clone();
            let emit = emit_fill.clone();
            let sel_cb = on_select_index.clone();
            Button::icon_square("trash")
                .id(SharedString::from(format!("{id}-stop-del")))
                .compact()
                .danger(true)
                .disabled(!can_remove)
                .tooltip("Remove stop")
                .on_click(move |w, cx| {
                    if let Some(ref cb) = emit {
                        w.blur(cx);
                        let (next, next_sel) = st_ent.update(cx, |st, cx| {
                            let s = st.selected_stop.min(g_clone.stops.len().saturating_sub(1));
                            let (next, next_sel) = g_clone.remove_stop(s);
                            st.selected_stop = next_sel;
                            st.last_gradient = next.clone();
                            cx.notify();
                            (next, next_sel)
                        });
                        if let Some(ref scb) = sel_cb {
                            scb(next_sel, w, cx);
                        }
                        cb(ColorFill::LinearGradient(next), w, cx);
                    }
                })
                .theme(theme.clone())
                .density(density)
        };

        let header_row = Row::new()
            .fill()
            .justify_between()
            .theme(theme.clone())
            .density(density)
            .child(
                Text::new(stop_summary)
                    .xs()
                    .mono()
                    .secondary()
                    .nowrap()
                    .theme(theme.clone()),
            )
            .child(
                Row::new()
                    .gap_small()
                    .theme(theme.clone())
                    .density(density)
                    .child(add_btn)
                    .child(reverse_btn)
                    .child(rotate_btn)
                    .child(remove_btn),
            );

        // Ramp bar with full-width bounds tracker and draggable stop handles
        let bar_id = ElementId::Name(SharedString::from(format!("{id}-ramp-bar")));
        let bounds_cell: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
        let bounds_writer = bounds_cell.clone();
        let tracker = canvas(
            |bounds, _, _| bounds,
            move |bounds, _, _, _| bounds_writer.set(Some(bounds)),
        );

        let ramp_preview = LinearGradient::new(90.0, grad.stops.clone());
        let mut ramp_track = div()
            .id(bar_id.clone())
            .relative()
            .w_full()
            .h(px(hit_h))
            .flex()
            .items_center()
            .child(div().absolute().inset_0().child(tracker))
            .child(
                div().w_full().h(px(rail_h)).child(
                    FillPreview::new(ramp_preview)
                        .radius(px(theme.frame.radius_min))
                        .checkerboard(true)
                        .bordered(true)
                        .fill_size()
                        .theme(theme.clone())
                        .density(density),
                ),
            );

        if can_edit && let Some(ref emit) = emit_fill {
            let st_down = panel_state.clone();
            let g_down = grad.clone();
            let emit_down = emit.clone();
            let cell = bounds_cell;
            let drag_id = bar_id.clone();
            let st_move = panel_state.clone();
            let emit_move = emit.clone();
            let sel_down = on_select_index.clone();
            let sel_move = on_select_index.clone();

            ramp_track = ramp_track
                .cursor(CursorStyle::PointingHand)
                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    cx.stop_propagation();
                    window.blur(cx);
                    if let Some(b) = cell.get() {
                        let ratio = Self::ratio_for_x(ev.position.x.as_f32(), b);
                        let (next, new_idx) = st_down.update(cx, |st, cx| {
                            let (next, new_idx) = g_down.add_stop_at(ratio);
                            st.selected_stop = new_idx;
                            st.last_gradient = next.clone();
                            cx.notify();
                            (next, new_idx)
                        });
                        if let Some(ref scb) = sel_down {
                            scb(new_idx, window, cx);
                        }
                        emit_down(ColorFill::LinearGradient(next), window, cx);
                    }
                })
                .on_drag(
                    GradientStopDrag {
                        id: drag_id.clone(),
                    },
                    |_, _, _, cx| cx.new(|_| EmptyDragView),
                )
                .on_drag_move::<GradientStopDrag>(
                    move |ev: &DragMoveEvent<GradientStopDrag>, window, cx| {
                        if ev.drag(cx).id == drag_id {
                            let ratio = Self::ratio_for_x(ev.event.position.x.as_f32(), ev.bounds);
                            let (next, next_idx) = st_move.update(cx, |st, cx| {
                                let cur_idx = st
                                    .selected_stop
                                    .min(st.last_gradient.stops.len().saturating_sub(1));
                                let (next, next_idx) = st.last_gradient.move_stop(cur_idx, ratio);
                                st.selected_stop = next_idx;
                                st.last_gradient = next.clone();
                                cx.notify();
                                (next, next_idx)
                            });
                            if let Some(ref scb) = sel_move {
                                scb(next_idx, window, cx);
                            }
                            emit_move(ColorFill::LinearGradient(next), window, cx);
                        }
                    },
                );
        }

        for (i, stop) in grad.stops.iter().copied().enumerate() {
            let is_sel = i == sel;
            let ring_color = if is_sel {
                theme.accent
            } else {
                theme.text.primary
            };
            let st_select = panel_state.clone();
            let sel_cb = on_select_index.clone();
            let handle_id = SharedString::from(format!("{id}-stop-handle-{i}"));
            let mut handle = div()
                .id(handle_id)
                .absolute()
                .left(relative(stop.position))
                .ml(px(-thumb_size * 0.5))
                .w(px(thumb_size))
                .h(px(thumb_size))
                .p(px(theme.frame.radius_min))
                .rounded(thumb_radius)
                .bg(to_hsla(ring_color))
                .child(
                    div().size_full().rounded_full().overflow_hidden().child(
                        FillPreview::new(stop.color)
                            .radius(thumb_radius)
                            .checkerboard(true)
                            .bordered(false)
                            .fill_size()
                            .theme(theme.clone())
                            .density(density),
                    ),
                );

            if !disabled {
                handle = handle.cursor(CursorStyle::PointingHand).on_mouse_down(
                    MouseButton::Left,
                    move |_, window, cx| {
                        cx.stop_propagation();
                        window.blur(cx);
                        st_select.update(cx, |st, cx| {
                            st.selected_stop = i;
                            cx.notify();
                        });
                        if let Some(ref scb) = sel_cb {
                            scb(i, window, cx);
                        }
                    },
                );
                if can_edit {
                    handle = handle
                        .on_drag(GradientStopDrag { id: bar_id.clone() }, |_, _, _, cx| {
                            cx.new(|_| EmptyDragView)
                        });
                }
            }

            ramp_track = ramp_track.child(handle);
        }

        let ramp_wrapper = div().w_full().px(px(thumb_size * 0.5)).child(ramp_track);

        let cb_angle = if can_edit {
            emit_fill.map(|emit| {
                let st_angle = panel_state.clone();
                Rc::new(move |t: f32, w: &mut Window, cx: &mut App| {
                    let angle = (t.clamp(0.0, 1.0) * 360.0).round();
                    let next = st_angle.update(cx, |st, cx| {
                        let next = st.last_gradient.with_angle(angle);
                        st.last_gradient = next.clone();
                        cx.notify();
                        next
                    });
                    emit(ColorFill::LinearGradient(next), w, cx);
                }) as Rc<dyn Fn(f32, &mut Window, &mut App)>
            })
        } else {
            None
        };

        let angle_row = Self::gradient_slider_row(
            SharedString::from(format!("{id}-angle")).into(),
            "Angle",
            grad.angle / 360.0,
            format!("{:.0}°", grad.angle),
            TrackFill::Progress(theme.slider.active_bg),
            cb_angle,
            theme,
            density,
            window,
        );

        Frame::medium()
            .surface(SurfaceKind::Field)
            .bordered(true)
            .fill_width()
            .theme(theme.clone())
            .density(density)
            .child(header_row)
            .child(ramp_wrapper)
            .child(angle_row)
    }

    #[allow(clippy::too_many_arguments)]
    fn build_radial_gradient_section(
        id: &ElementId,
        grad: &RadialGradient,
        selected_stop: usize,
        disabled: bool,
        panel_state: &gpui::Entity<ColorPickerPanelState>,
        emit_fill: Option<FillCallback>,
        on_select_index: Option<IndexCallback>,
        theme: &Theme,
        density: Density,
        window: &Window,
    ) -> impl IntoElement {
        let sizes = theme.control_sizes(density);
        let thumb_size = sizes.slider_thumb;
        let thumb_radius = px(theme.slider.thumb_radius.min(thumb_size * 0.5));
        let hit_h = thumb_size.max(sizes.min_hit_target);
        let rail_h = (sizes.color_rail * 1.6).round();
        let sel = selected_stop.min(grad.stops.len().saturating_sub(1));
        let active_stop = grad.stops[sel];

        let stop_summary = format!(
            "Stop {}/{} · {:.0}% · α {:.0}%",
            sel + 1,
            grad.stops.len(),
            active_stop.position * 100.0,
            active_stop.color.a * 100.0
        );

        let can_add = !disabled && emit_fill.is_some() && grad.stops.len() < MAX_GRADIENT_STOPS;
        let can_remove = !disabled && emit_fill.is_some() && grad.stops.len() > MIN_GRADIENT_STOPS;
        let can_edit = !disabled && emit_fill.is_some();

        let add_btn = {
            let st_ent = panel_state.clone();
            let g_clone = grad.clone();
            let emit = emit_fill.clone();
            let sel_cb = on_select_index.clone();
            Button::icon_square("plus")
                .id(SharedString::from(format!("{id}-rstop-add")))
                .compact()
                .disabled(!can_add)
                .tooltip("Add stop")
                .on_click(move |w, cx| {
                    if let Some(ref cb) = emit {
                        w.blur(cx);
                        let (next, new_idx) = st_ent.update(cx, |st, cx| {
                            let s = st.selected_stop.min(g_clone.stops.len().saturating_sub(1));
                            let (next, new_idx) = g_clone.add_stop_midpoint(s);
                            st.selected_stop = new_idx;
                            st.last_radial = next.clone();
                            cx.notify();
                            (next, new_idx)
                        });
                        if let Some(ref scb) = sel_cb {
                            scb(new_idx, w, cx);
                        }
                        cb(ColorFill::RadialGradient(next), w, cx);
                    }
                })
                .theme(theme.clone())
                .density(density)
        };

        let reverse_btn = {
            let st_ent = panel_state.clone();
            let g_clone = grad.clone();
            let emit = emit_fill.clone();
            let sel_cb = on_select_index.clone();
            Button::icon_square("arrows-left-right")
                .id(SharedString::from(format!("{id}-rstop-rev")))
                .compact()
                .disabled(!can_edit)
                .tooltip("Reverse stops")
                .on_click(move |w, cx| {
                    if let Some(ref cb) = emit {
                        w.blur(cx);
                        let (next, next_sel) = st_ent.update(cx, |st, cx| {
                            let next = g_clone.reversed();
                            let count = next.stops.len();
                            if count > 0 {
                                st.selected_stop =
                                    (count - 1).saturating_sub(st.selected_stop.min(count - 1));
                            }
                            st.last_radial = next.clone();
                            cx.notify();
                            (next, st.selected_stop)
                        });
                        if let Some(ref scb) = sel_cb {
                            scb(next_sel, w, cx);
                        }
                        cb(ColorFill::RadialGradient(next), w, cx);
                    }
                })
                .theme(theme.clone())
                .density(density)
        };

        let remove_btn = {
            let st_ent = panel_state.clone();
            let g_clone = grad.clone();
            let emit = emit_fill.clone();
            let sel_cb = on_select_index.clone();
            Button::icon_square("trash")
                .id(SharedString::from(format!("{id}-rstop-del")))
                .compact()
                .danger(true)
                .disabled(!can_remove)
                .tooltip("Remove stop")
                .on_click(move |w, cx| {
                    if let Some(ref cb) = emit {
                        w.blur(cx);
                        let (next, next_sel) = st_ent.update(cx, |st, cx| {
                            let s = st.selected_stop.min(g_clone.stops.len().saturating_sub(1));
                            let (next, next_sel) = g_clone.remove_stop(s);
                            st.selected_stop = next_sel;
                            st.last_radial = next.clone();
                            cx.notify();
                            (next, next_sel)
                        });
                        if let Some(ref scb) = sel_cb {
                            scb(next_sel, w, cx);
                        }
                        cb(ColorFill::RadialGradient(next), w, cx);
                    }
                })
                .theme(theme.clone())
                .density(density)
        };

        let header_row = Row::new()
            .fill()
            .justify_between()
            .theme(theme.clone())
            .density(density)
            .child(
                Text::new(stop_summary)
                    .xs()
                    .mono()
                    .secondary()
                    .nowrap()
                    .theme(theme.clone()),
            )
            .child(
                Row::new()
                    .gap_small()
                    .theme(theme.clone())
                    .density(density)
                    .child(add_btn)
                    .child(reverse_btn)
                    .child(remove_btn),
            );

        let bar_id = ElementId::Name(SharedString::from(format!("{id}-rramp-bar")));
        let bounds_cell: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
        let bounds_writer = bounds_cell.clone();
        let tracker = canvas(
            |bounds, _, _| bounds,
            move |bounds, _, _, _| bounds_writer.set(Some(bounds)),
        );
        let ramp_preview = LinearGradient::new(90.0, grad.stops.clone());
        let mut ramp_track = div()
            .id(bar_id.clone())
            .relative()
            .w_full()
            .h(px(hit_h))
            .flex()
            .items_center()
            .child(div().absolute().inset_0().child(tracker))
            .child(
                div().w_full().h(px(rail_h)).child(
                    FillPreview::new(ramp_preview)
                        .radius(px(theme.frame.radius_min))
                        .checkerboard(true)
                        .bordered(true)
                        .fill_size()
                        .theme(theme.clone())
                        .density(density),
                ),
            );

        if can_edit && let Some(ref emit) = emit_fill {
            let st_down = panel_state.clone();
            let g_down = grad.clone();
            let emit_down = emit.clone();
            let cell = bounds_cell;
            let drag_id = bar_id.clone();
            let st_move = panel_state.clone();
            let emit_move = emit.clone();
            let sel_down = on_select_index.clone();
            let sel_move = on_select_index.clone();
            ramp_track = ramp_track
                .cursor(CursorStyle::PointingHand)
                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    cx.stop_propagation();
                    window.blur(cx);
                    if let Some(b) = cell.get() {
                        let ratio = Self::ratio_for_x(ev.position.x.as_f32(), b);
                        let (next, new_idx) = st_down.update(cx, |st, cx| {
                            let (next, new_idx) = g_down.add_stop_at(ratio);
                            st.selected_stop = new_idx;
                            st.last_radial = next.clone();
                            cx.notify();
                            (next, new_idx)
                        });
                        if let Some(ref scb) = sel_down {
                            scb(new_idx, window, cx);
                        }
                        emit_down(ColorFill::RadialGradient(next), window, cx);
                    }
                })
                .on_drag(
                    GradientStopDrag {
                        id: drag_id.clone(),
                    },
                    |_, _, _, cx| cx.new(|_| EmptyDragView),
                )
                .on_drag_move::<GradientStopDrag>(
                    move |ev: &DragMoveEvent<GradientStopDrag>, window, cx| {
                        if ev.drag(cx).id == drag_id {
                            let ratio = Self::ratio_for_x(ev.event.position.x.as_f32(), ev.bounds);
                            let (next, next_idx) = st_move.update(cx, |st, cx| {
                                let cur_idx = st
                                    .selected_stop
                                    .min(st.last_radial.stops.len().saturating_sub(1));
                                let (next, next_idx) = st.last_radial.move_stop(cur_idx, ratio);
                                st.selected_stop = next_idx;
                                st.last_radial = next.clone();
                                cx.notify();
                                (next, next_idx)
                            });
                            if let Some(ref scb) = sel_move {
                                scb(next_idx, window, cx);
                            }
                            emit_move(ColorFill::RadialGradient(next), window, cx);
                        }
                    },
                );
        }

        for (i, stop) in grad.stops.iter().copied().enumerate() {
            let is_sel = i == sel;
            let ring_color = if is_sel {
                theme.accent
            } else {
                theme.text.primary
            };
            let st_select = panel_state.clone();
            let sel_cb = on_select_index.clone();
            let handle_id = SharedString::from(format!("{id}-rstop-handle-{i}"));
            let mut handle = div()
                .id(handle_id)
                .absolute()
                .left(relative(stop.position))
                .ml(px(-thumb_size * 0.5))
                .w(px(thumb_size))
                .h(px(thumb_size))
                .p(px(theme.frame.radius_min))
                .rounded(thumb_radius)
                .bg(to_hsla(ring_color))
                .child(
                    div().size_full().rounded_full().overflow_hidden().child(
                        FillPreview::new(stop.color)
                            .radius(thumb_radius)
                            .checkerboard(true)
                            .bordered(false)
                            .fill_size()
                            .theme(theme.clone())
                            .density(density),
                    ),
                );
            if !disabled {
                handle = handle.cursor(CursorStyle::PointingHand).on_mouse_down(
                    MouseButton::Left,
                    move |_, window, cx| {
                        cx.stop_propagation();
                        window.blur(cx);
                        st_select.update(cx, |st, cx| {
                            st.selected_stop = i;
                            cx.notify();
                        });
                        if let Some(ref scb) = sel_cb {
                            scb(i, window, cx);
                        }
                    },
                );
                if can_edit {
                    handle = handle
                        .on_drag(GradientStopDrag { id: bar_id.clone() }, |_, _, _, cx| {
                            cx.new(|_| EmptyDragView)
                        });
                }
            }
            ramp_track = ramp_track.child(handle);
        }

        let ramp_wrapper = div().w_full().px(px(thumb_size * 0.5)).child(ramp_track);

        let cb_radius = if can_edit {
            emit_fill.clone().map(|emit| {
                let st = panel_state.clone();
                Rc::new(move |t: f32, w: &mut Window, cx: &mut App| {
                    let radius = 0.05 + t.clamp(0.0, 1.0) * 1.45;
                    let next = st.update(cx, |st, cx| {
                        let next = st.last_radial.with_radius(radius);
                        st.last_radial = next.clone();
                        cx.notify();
                        next
                    });
                    emit(ColorFill::RadialGradient(next), w, cx);
                }) as Rc<dyn Fn(f32, &mut Window, &mut App)>
            })
        } else {
            None
        };
        let radius_row = Self::gradient_slider_row(
            SharedString::from(format!("{id}-rad-r")).into(),
            "Radius",
            ((grad.radius - 0.05) / 1.45).clamp(0.0, 1.0),
            format!("{:.0}%", grad.radius * 100.0),
            TrackFill::Progress(theme.slider.active_bg),
            cb_radius,
            theme,
            density,
            window,
        );

        let cb_cx = if can_edit {
            emit_fill.clone().map(|emit| {
                let st = panel_state.clone();
                Rc::new(move |t: f32, w: &mut Window, cx: &mut App| {
                    let next = st.update(cx, |st, cx| {
                        let next = st.last_radial.with_center(t.clamp(0.0, 1.0), st.last_radial.center[1]);
                        st.last_radial = next.clone();
                        cx.notify();
                        next
                    });
                    emit(ColorFill::RadialGradient(next), w, cx);
                }) as Rc<dyn Fn(f32, &mut Window, &mut App)>
            })
        } else {
            None
        };
        let cx_row = Self::gradient_slider_row(
            SharedString::from(format!("{id}-rad-cx")).into(),
            "Center X",
            grad.center[0].clamp(0.0, 1.0),
            format!("{:.0}%", grad.center[0] * 100.0),
            TrackFill::Progress(theme.slider.active_bg),
            cb_cx,
            theme,
            density,
            window,
        );

        let cb_cy = if can_edit {
            emit_fill.clone().map(|emit| {
                let st = panel_state.clone();
                Rc::new(move |t: f32, w: &mut Window, cx: &mut App| {
                    let next = st.update(cx, |st, cx| {
                        let next = st.last_radial.with_center(st.last_radial.center[0], t.clamp(0.0, 1.0));
                        st.last_radial = next.clone();
                        cx.notify();
                        next
                    });
                    emit(ColorFill::RadialGradient(next), w, cx);
                }) as Rc<dyn Fn(f32, &mut Window, &mut App)>
            })
        } else {
            None
        };
        let cy_row = Self::gradient_slider_row(
            SharedString::from(format!("{id}-rad-cy")).into(),
            "Center Y",
            grad.center[1].clamp(0.0, 1.0),
            format!("{:.0}%", grad.center[1] * 100.0),
            TrackFill::Progress(theme.slider.active_bg),
            cb_cy,
            theme,
            density,
            window,
        );

        let spread_ix = match grad.spread {
            GradientSpread::Pad => 0,
            GradientSpread::Reflect => 1,
            GradientSpread::Repeat => 2,
        };
        let mut spread_seg = SegmentedControl::new(
            SharedString::from(format!("{id}-rad-spread")),
            vec![
                SegmentedOption::new("Pad"),
                SegmentedOption::new("Reflect"),
                SegmentedOption::new("Repeat"),
            ],
            spread_ix,
        )
        .fill(true)
        .disabled(disabled)
        .theme(theme.clone())
        .density(density);
        if can_edit && let Some(ref emit) = emit_fill {
            let emit_sp = emit.clone();
            let st_sp = panel_state.clone();
            spread_seg = spread_seg.on_select(move |ix, w, cx| {
                let spread = match ix {
                    1 => GradientSpread::Reflect,
                    2 => GradientSpread::Repeat,
                    _ => GradientSpread::Pad,
                };
                let next = st_sp.update(cx, |st, cx| {
                    let next = st.last_radial.with_spread(spread);
                    st.last_radial = next.clone();
                    cx.notify();
                    next
                });
                emit_sp(ColorFill::RadialGradient(next), w, cx);
            });
        }

        Frame::medium()
            .surface(SurfaceKind::Field)
            .bordered(true)
            .fill_width()
            .theme(theme.clone())
            .density(density)
            .child(header_row)
            .child(ramp_wrapper)
            .child(radius_row)
            .child(cx_row)
            .child(cy_row)
            .child(spread_seg)
    }

    #[allow(clippy::too_many_arguments)]
    fn build_conic_gradient_section(
        id: &ElementId,
        grad: &ConicGradient,
        selected_stop: usize,
        disabled: bool,
        panel_state: &Entity<ColorPickerPanelState>,
        emit_fill: Option<FillCallback>,
        on_select_index: Option<IndexCallback>,
        theme: &Theme,
        density: Density,
        window: &mut Window,
    ) -> impl IntoElement {
        let sizes = theme.control_sizes(density);
        let thumb_size = sizes.slider_thumb;
        let thumb_radius = px(theme.slider.thumb_radius.min(thumb_size * 0.5));
        let hit_h = thumb_size.max(sizes.min_hit_target);
        let rail_h = (sizes.color_rail * 1.6).round();
        let sel = selected_stop.min(grad.stops.len().saturating_sub(1));
        let active_stop = grad.stops[sel];

        let stop_summary = format!(
            "Stop {}/{} · {:.0}% · α {:.0}%",
            sel + 1,
            grad.stops.len(),
            active_stop.position * 100.0,
            active_stop.color.a * 100.0
        );

        let can_add = !disabled && emit_fill.is_some() && grad.stops.len() < MAX_GRADIENT_STOPS;
        let can_remove = !disabled && emit_fill.is_some() && grad.stops.len() > MIN_GRADIENT_STOPS;
        let can_edit = !disabled && emit_fill.is_some();

        let add_btn = {
            let st_ent = panel_state.clone();
            let g_clone = grad.clone();
            let emit = emit_fill.clone();
            let sel_cb = on_select_index.clone();
            Button::icon_square("plus")
                .id(SharedString::from(format!("{id}-conic-stop-add")))
                .compact()
                .disabled(!can_add)
                .tooltip("Add stop")
                .on_click(move |w, cx| {
                    if let Some(ref cb) = emit {
                        w.blur(cx);
                        let (next, new_idx) = st_ent.update(cx, |st, cx| {
                            let s = st.selected_stop.min(g_clone.stops.len().saturating_sub(1));
                            let (next, new_idx) = g_clone.add_stop_midpoint(s);
                            st.selected_stop = new_idx;
                            st.last_conic = next.clone();
                            cx.notify();
                            (next, new_idx)
                        });
                        if let Some(ref scb) = sel_cb {
                            scb(new_idx, w, cx);
                        }
                        cb(ColorFill::ConicGradient(next), w, cx);
                    }
                })
                .theme(theme.clone())
                .density(density)
        };

        let reverse_btn = {
            let st_ent = panel_state.clone();
            let g_clone = grad.clone();
            let emit = emit_fill.clone();
            let sel_cb = on_select_index.clone();
            Button::icon_square("arrows-left-right")
                .id(SharedString::from(format!("{id}-conic-stop-rev")))
                .compact()
                .disabled(!can_edit)
                .tooltip("Reverse stops")
                .on_click(move |w, cx| {
                    if let Some(ref cb) = emit {
                        w.blur(cx);
                        let (next, next_sel) = st_ent.update(cx, |st, cx| {
                            let next = g_clone.reversed();
                            let count = next.stops.len();
                            if count > 0 {
                                st.selected_stop =
                                    (count - 1).saturating_sub(st.selected_stop.min(count - 1));
                            }
                            st.last_conic = next.clone();
                            cx.notify();
                            (next, st.selected_stop)
                        });
                        if let Some(ref scb) = sel_cb {
                            scb(next_sel, w, cx);
                        }
                        cb(ColorFill::ConicGradient(next), w, cx);
                    }
                })
                .theme(theme.clone())
                .density(density)
        };

        let rotate_btn = {
            let st_ent = panel_state.clone();
            let g_clone = grad.clone();
            let emit = emit_fill.clone();
            Button::icon_square("rotate-clockwise")
                .id(SharedString::from(format!("{id}-conic-rot")))
                .compact()
                .disabled(!can_edit)
                .tooltip("Rotate +45°")
                .on_click(move |w, cx| {
                    if let Some(ref cb) = emit {
                        let next = st_ent.update(cx, |st, cx| {
                            let next = g_clone.with_angle(g_clone.angle + 45.0);
                            st.last_conic = next.clone();
                            cx.notify();
                            next
                        });
                        cb(ColorFill::ConicGradient(next), w, cx);
                    }
                })
                .theme(theme.clone())
                .density(density)
        };

        let remove_btn = {
            let st_ent = panel_state.clone();
            let g_clone = grad.clone();
            let emit = emit_fill.clone();
            let sel_cb = on_select_index.clone();
            Button::icon_square("trash")
                .id(SharedString::from(format!("{id}-conic-stop-del")))
                .compact()
                .danger(true)
                .disabled(!can_remove)
                .tooltip("Remove stop")
                .on_click(move |w, cx| {
                    if let Some(ref cb) = emit {
                        w.blur(cx);
                        let (next, next_sel) = st_ent.update(cx, |st, cx| {
                            let s = st.selected_stop.min(g_clone.stops.len().saturating_sub(1));
                            let (next, next_sel) = g_clone.remove_stop(s);
                            st.selected_stop = next_sel;
                            st.last_conic = next.clone();
                            cx.notify();
                            (next, next_sel)
                        });
                        if let Some(ref scb) = sel_cb {
                            scb(next_sel, w, cx);
                        }
                        cb(ColorFill::ConicGradient(next), w, cx);
                    }
                })
                .theme(theme.clone())
                .density(density)
        };

        let header_row = Row::new()
            .fill()
            .justify_between()
            .theme(theme.clone())
            .density(density)
            .child(
                Text::new(stop_summary)
                    .xs()
                    .mono()
                    .secondary()
                    .nowrap()
                    .theme(theme.clone()),
            )
            .child(
                Row::new()
                    .gap_small()
                    .theme(theme.clone())
                    .density(density)
                    .child(add_btn)
                    .child(reverse_btn)
                    .child(rotate_btn)
                    .child(remove_btn),
            );

        let bar_id = ElementId::Name(SharedString::from(format!("{id}-conic-bar")));
        let bounds_cell: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
        let bounds_writer = bounds_cell.clone();
        let tracker = canvas(
            |bounds, _, _| bounds,
            move |bounds, _, _, _| bounds_writer.set(Some(bounds)),
        );
        let ramp_preview = LinearGradient::new(90.0, grad.stops.clone());
        let mut ramp_track = div()
            .id(bar_id.clone())
            .relative()
            .w_full()
            .h(px(hit_h))
            .flex()
            .items_center()
            .child(div().absolute().inset_0().child(tracker))
            .child(
                div().w_full().h(px(rail_h)).child(
                    FillPreview::new(ramp_preview)
                        .radius(px(theme.frame.radius_min))
                        .checkerboard(true)
                        .bordered(true)
                        .fill_size()
                        .theme(theme.clone())
                        .density(density),
                ),
            );

        if can_edit && let Some(ref emit) = emit_fill {
            let st_down = panel_state.clone();
            let g_down = grad.clone();
            let emit_down = emit.clone();
            let cell = bounds_cell;
            let drag_id = bar_id.clone();
            let st_move = panel_state.clone();
            let emit_move = emit.clone();
            let sel_down = on_select_index.clone();
            let sel_move = on_select_index.clone();
            ramp_track = ramp_track
                .cursor(CursorStyle::PointingHand)
                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    cx.stop_propagation();
                    window.blur(cx);
                    if let Some(b) = cell.get() {
                        let ratio = Self::ratio_for_x(ev.position.x.as_f32(), b);
                        let (next, new_idx) = st_down.update(cx, |st, cx| {
                            let (next, new_idx) = g_down.add_stop_at(ratio);
                            st.selected_stop = new_idx;
                            st.last_conic = next.clone();
                            cx.notify();
                            (next, new_idx)
                        });
                        if let Some(ref scb) = sel_down {
                            scb(new_idx, window, cx);
                        }
                        emit_down(ColorFill::ConicGradient(next), window, cx);
                    }
                })
                .on_drag(
                    GradientStopDrag {
                        id: drag_id.clone(),
                    },
                    |_, _, _, cx| cx.new(|_| EmptyDragView),
                )
                .on_drag_move::<GradientStopDrag>(
                    move |ev: &DragMoveEvent<GradientStopDrag>, window, cx| {
                        if ev.drag(cx).id == drag_id {
                            let ratio = Self::ratio_for_x(ev.event.position.x.as_f32(), ev.bounds);
                            let (next, next_idx) = st_move.update(cx, |st, cx| {
                                let cur_idx = st
                                    .selected_stop
                                    .min(st.last_conic.stops.len().saturating_sub(1));
                                let (next, next_idx) =
                                    st.last_conic.with_stop_position(cur_idx, ratio);
                                st.selected_stop = next_idx;
                                st.last_conic = next.clone();
                                cx.notify();
                                (next, next_idx)
                            });
                            if let Some(ref scb) = sel_move {
                                scb(next_idx, window, cx);
                            }
                            emit_move(ColorFill::ConicGradient(next), window, cx);
                        }
                    },
                );
        }

        for (i, stop) in grad.stops.iter().copied().enumerate() {
            let is_sel = i == sel;
            let ring_color = if is_sel {
                theme.accent
            } else {
                theme.text.primary
            };
            let handle_id = SharedString::from(format!("{id}-conic-stop-handle-{i}"));
            let mut handle = div()
                .id(handle_id)
                .absolute()
                .left(relative(stop.position))
                .ml(px(-thumb_size * 0.5))
                .w(px(thumb_size))
                .h(px(thumb_size))
                .p(px(theme.frame.radius_min))
                .rounded(thumb_radius)
                .bg(to_hsla(ring_color))
                .child(
                    div().size_full().rounded_full().overflow_hidden().child(
                        FillPreview::new(stop.color)
                            .radius(thumb_radius)
                            .checkerboard(true)
                            .bordered(false)
                            .fill_size()
                            .theme(theme.clone())
                            .density(density),
                    ),
                );
            if !disabled {
                let st_select = panel_state.clone();
                let sel_cb = on_select_index.clone();
                handle = handle.cursor(CursorStyle::PointingHand).on_mouse_down(
                    MouseButton::Left,
                    move |_, window, cx| {
                        cx.stop_propagation();
                        window.blur(cx);
                        st_select.update(cx, |st, cx| {
                            st.selected_stop = i;
                            cx.notify();
                        });
                        if let Some(ref scb) = sel_cb {
                            scb(i, window, cx);
                        }
                    },
                );
                if can_edit {
                    handle = handle
                        .on_drag(GradientStopDrag { id: bar_id.clone() }, |_, _, _, cx| {
                            cx.new(|_| EmptyDragView)
                        });
                }
            }
            ramp_track = ramp_track.child(handle);
        }

        let ramp_wrapper = div().w_full().px(px(thumb_size * 0.5)).child(ramp_track);

        let angle_row = Self::gradient_slider_row(
            SharedString::from(format!("{id}-conic-angle")).into(),
            "Angle",
            (grad.angle.rem_euclid(360.0)) / 360.0,
            format!("{:.0}°", grad.angle),
            TrackFill::Progress(theme.slider.active_bg),
            if can_edit {
                emit_fill.as_ref().map(|emit| {
                    let emit = emit.clone();
                    let st_a = panel_state.clone();
                    Rc::new(move |t: f32, w: &mut Window, cx: &mut App| {
                        let next = st_a.update(cx, |st, cx| {
                            let next = st.last_conic.with_angle((t * 360.0).round());
                            st.last_conic = next.clone();
                            cx.notify();
                            next
                        });
                        emit(ColorFill::ConicGradient(next), w, cx);
                    }) as Rc<dyn Fn(f32, &mut Window, &mut App)>
                })
            } else {
                None
            },
            theme,
            density,
            window,
        );
        let cx_row = Self::gradient_slider_row(
            SharedString::from(format!("{id}-conic-cx")).into(),
            "Center X",
            grad.center[0].clamp(0.0, 1.0),
            format!("{:.0}%", grad.center[0] * 100.0),
            TrackFill::Progress(theme.slider.active_bg),
            if can_edit {
                emit_fill.as_ref().map(|emit| {
                    let emit = emit.clone();
                    let st_c = panel_state.clone();
                    Rc::new(move |t: f32, w: &mut Window, cx: &mut App| {
                        let next = st_c.update(cx, |st, cx| {
                            let cy = st.last_conic.center[1];
                            let next = st.last_conic.with_center([t.clamp(0.0, 1.0), cy]);
                            st.last_conic = next.clone();
                            cx.notify();
                            next
                        });
                        emit(ColorFill::ConicGradient(next), w, cx);
                    }) as Rc<dyn Fn(f32, &mut Window, &mut App)>
                })
            } else {
                None
            },
            theme,
            density,
            window,
        );
        let cy_row = Self::gradient_slider_row(
            SharedString::from(format!("{id}-conic-cy")).into(),
            "Center Y",
            grad.center[1].clamp(0.0, 1.0),
            format!("{:.0}%", grad.center[1] * 100.0),
            TrackFill::Progress(theme.slider.active_bg),
            if can_edit {
                emit_fill.as_ref().map(|emit| {
                    let emit = emit.clone();
                    let st_c = panel_state.clone();
                    Rc::new(move |t: f32, w: &mut Window, cx: &mut App| {
                        let next = st_c.update(cx, |st, cx| {
                            let cx_v = st.last_conic.center[0];
                            let next = st.last_conic.with_center([cx_v, t.clamp(0.0, 1.0)]);
                            st.last_conic = next.clone();
                            cx.notify();
                            next
                        });
                        emit(ColorFill::ConicGradient(next), w, cx);
                    }) as Rc<dyn Fn(f32, &mut Window, &mut App)>
                })
            } else {
                None
            },
            theme,
            density,
            window,
        );
        let spread_ix = match grad.spread {
            GradientSpread::Pad => 0,
            GradientSpread::Reflect => 1,
            GradientSpread::Repeat => 2,
        };
        let mut spread_seg = SegmentedControl::new(
            SharedString::from(format!("{id}-conic-spread")),
            vec![
                SegmentedOption::new("Pad"),
                SegmentedOption::new("Reflect"),
                SegmentedOption::new("Repeat"),
            ],
            spread_ix,
        )
        .fill(true)
        .disabled(disabled)
        .theme(theme.clone())
        .density(density);
        if can_edit && let Some(ref emit) = emit_fill {
            let emit_sp = emit.clone();
            let st_sp = panel_state.clone();
            spread_seg = spread_seg.on_select(move |ix, w, cx| {
                let spread = match ix {
                    1 => GradientSpread::Reflect,
                    2 => GradientSpread::Repeat,
                    _ => GradientSpread::Pad,
                };
                let next = st_sp.update(cx, |st, cx| {
                    let next = st.last_conic.with_spread(spread);
                    st.last_conic = next.clone();
                    cx.notify();
                    next
                });
                emit_sp(ColorFill::ConicGradient(next), w, cx);
            });
        }

        Frame::medium()
            .surface(SurfaceKind::Field)
            .bordered(true)
            .fill_width()
            .theme(theme.clone())
            .density(density)
            .child(header_row)
            .child(ramp_wrapper)
            .child(angle_row)
            .child(cx_row)
            .child(cy_row)
            .child(spread_seg)
    }

    #[allow(clippy::too_many_arguments)]
    fn build_diamond_gradient_section(
        id: &ElementId,
        grad: &DiamondGradient,
        selected_stop: usize,
        disabled: bool,
        panel_state: &Entity<ColorPickerPanelState>,
        emit_fill: Option<FillCallback>,
        on_select_index: Option<IndexCallback>,
        theme: &Theme,
        density: Density,
        window: &mut Window,
    ) -> impl IntoElement {
        let sizes = theme.control_sizes(density);
        let thumb_size = sizes.slider_thumb;
        let thumb_radius = px(theme.slider.thumb_radius.min(thumb_size * 0.5));
        let hit_h = thumb_size.max(sizes.min_hit_target);
        let rail_h = (sizes.color_rail * 1.6).round();
        let sel = selected_stop.min(grad.stops.len().saturating_sub(1));
        let active_stop = grad.stops[sel];

        let stop_summary = format!(
            "Stop {}/{} · {:.0}% · α {:.0}%",
            sel + 1,
            grad.stops.len(),
            active_stop.position * 100.0,
            active_stop.color.a * 100.0
        );

        let can_add = !disabled && emit_fill.is_some() && grad.stops.len() < MAX_GRADIENT_STOPS;
        let can_remove = !disabled && emit_fill.is_some() && grad.stops.len() > MIN_GRADIENT_STOPS;
        let can_edit = !disabled && emit_fill.is_some();

        let add_btn = {
            let st_ent = panel_state.clone();
            let g_clone = grad.clone();
            let emit = emit_fill.clone();
            let sel_cb = on_select_index.clone();
            Button::icon_square("plus")
                .id(SharedString::from(format!("{id}-dia-stop-add")))
                .compact()
                .disabled(!can_add)
                .tooltip("Add stop")
                .on_click(move |w, cx| {
                    if let Some(ref cb) = emit {
                        w.blur(cx);
                        let (next, new_idx) = st_ent.update(cx, |st, cx| {
                            let s = st.selected_stop.min(g_clone.stops.len().saturating_sub(1));
                            let (next, new_idx) = g_clone.add_stop_midpoint(s);
                            st.selected_stop = new_idx;
                            st.last_diamond = next.clone();
                            cx.notify();
                            (next, new_idx)
                        });
                        if let Some(ref scb) = sel_cb {
                            scb(new_idx, w, cx);
                        }
                        cb(ColorFill::DiamondGradient(next), w, cx);
                    }
                })
                .theme(theme.clone())
                .density(density)
        };

        let reverse_btn = {
            let st_ent = panel_state.clone();
            let g_clone = grad.clone();
            let emit = emit_fill.clone();
            let sel_cb = on_select_index.clone();
            Button::icon_square("arrows-left-right")
                .id(SharedString::from(format!("{id}-dia-stop-rev")))
                .compact()
                .disabled(!can_edit)
                .tooltip("Reverse stops")
                .on_click(move |w, cx| {
                    if let Some(ref cb) = emit {
                        w.blur(cx);
                        let (next, next_sel) = st_ent.update(cx, |st, cx| {
                            let next = g_clone.reversed();
                            let count = next.stops.len();
                            if count > 0 {
                                st.selected_stop =
                                    (count - 1).saturating_sub(st.selected_stop.min(count - 1));
                            }
                            st.last_diamond = next.clone();
                            cx.notify();
                            (next, st.selected_stop)
                        });
                        if let Some(ref scb) = sel_cb {
                            scb(next_sel, w, cx);
                        }
                        cb(ColorFill::DiamondGradient(next), w, cx);
                    }
                })
                .theme(theme.clone())
                .density(density)
        };

        let rotate_btn = {
            let st_ent = panel_state.clone();
            let g_clone = grad.clone();
            let emit = emit_fill.clone();
            Button::icon_square("rotate-clockwise")
                .id(SharedString::from(format!("{id}-dia-rot")))
                .compact()
                .disabled(!can_edit)
                .tooltip("Rotate +45°")
                .on_click(move |w, cx| {
                    if let Some(ref cb) = emit {
                        let next = st_ent.update(cx, |st, cx| {
                            let next = g_clone.with_angle(g_clone.angle + 45.0);
                            st.last_diamond = next.clone();
                            cx.notify();
                            next
                        });
                        cb(ColorFill::DiamondGradient(next), w, cx);
                    }
                })
                .theme(theme.clone())
                .density(density)
        };

        let remove_btn = {
            let st_ent = panel_state.clone();
            let g_clone = grad.clone();
            let emit = emit_fill.clone();
            let sel_cb = on_select_index.clone();
            Button::icon_square("trash")
                .id(SharedString::from(format!("{id}-dia-stop-del")))
                .compact()
                .danger(true)
                .disabled(!can_remove)
                .tooltip("Remove stop")
                .on_click(move |w, cx| {
                    if let Some(ref cb) = emit {
                        w.blur(cx);
                        let (next, next_sel) = st_ent.update(cx, |st, cx| {
                            let s = st.selected_stop.min(g_clone.stops.len().saturating_sub(1));
                            let (next, next_sel) = g_clone.remove_stop(s);
                            st.selected_stop = next_sel;
                            st.last_diamond = next.clone();
                            cx.notify();
                            (next, next_sel)
                        });
                        if let Some(ref scb) = sel_cb {
                            scb(next_sel, w, cx);
                        }
                        cb(ColorFill::DiamondGradient(next), w, cx);
                    }
                })
                .theme(theme.clone())
                .density(density)
        };

        let header_row = Row::new()
            .fill()
            .justify_between()
            .theme(theme.clone())
            .density(density)
            .child(
                Text::new(stop_summary)
                    .xs()
                    .mono()
                    .secondary()
                    .nowrap()
                    .theme(theme.clone()),
            )
            .child(
                Row::new()
                    .gap_small()
                    .theme(theme.clone())
                    .density(density)
                    .child(add_btn)
                    .child(reverse_btn)
                    .child(rotate_btn)
                    .child(remove_btn),
            );

        let bar_id = ElementId::Name(SharedString::from(format!("{id}-dia-bar")));
        let bounds_cell: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
        let bounds_writer = bounds_cell.clone();
        let tracker = canvas(
            |bounds, _, _| bounds,
            move |bounds, _, _, _| bounds_writer.set(Some(bounds)),
        );
        let ramp_preview = LinearGradient::new(90.0, grad.stops.clone());
        let mut ramp_track = div()
            .id(bar_id.clone())
            .relative()
            .w_full()
            .h(px(hit_h))
            .flex()
            .items_center()
            .child(div().absolute().inset_0().child(tracker))
            .child(
                div().w_full().h(px(rail_h)).child(
                    FillPreview::new(ramp_preview)
                        .radius(px(theme.frame.radius_min))
                        .checkerboard(true)
                        .bordered(true)
                        .fill_size()
                        .theme(theme.clone())
                        .density(density),
                ),
            );

        if can_edit && let Some(ref emit) = emit_fill {
            let st_down = panel_state.clone();
            let g_down = grad.clone();
            let emit_down = emit.clone();
            let cell = bounds_cell;
            let drag_id = bar_id.clone();
            let st_move = panel_state.clone();
            let emit_move = emit.clone();
            let sel_down = on_select_index.clone();
            let sel_move = on_select_index.clone();
            ramp_track = ramp_track
                .cursor(CursorStyle::PointingHand)
                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    cx.stop_propagation();
                    window.blur(cx);
                    if let Some(b) = cell.get() {
                        let ratio = Self::ratio_for_x(ev.position.x.as_f32(), b);
                        let (next, new_idx) = st_down.update(cx, |st, cx| {
                            let (next, new_idx) = g_down.add_stop_at(ratio);
                            st.selected_stop = new_idx;
                            st.last_diamond = next.clone();
                            cx.notify();
                            (next, new_idx)
                        });
                        if let Some(ref scb) = sel_down {
                            scb(new_idx, window, cx);
                        }
                        emit_down(ColorFill::DiamondGradient(next), window, cx);
                    }
                })
                .on_drag(
                    GradientStopDrag {
                        id: drag_id.clone(),
                    },
                    |_, _, _, cx| cx.new(|_| EmptyDragView),
                )
                .on_drag_move::<GradientStopDrag>(
                    move |ev: &DragMoveEvent<GradientStopDrag>, window, cx| {
                        if ev.drag(cx).id == drag_id {
                            let ratio = Self::ratio_for_x(ev.event.position.x.as_f32(), ev.bounds);
                            let (next, next_idx) = st_move.update(cx, |st, cx| {
                                let cur_idx = st
                                    .selected_stop
                                    .min(st.last_diamond.stops.len().saturating_sub(1));
                                let (next, next_idx) =
                                    st.last_diamond.with_stop_position(cur_idx, ratio);
                                st.selected_stop = next_idx;
                                st.last_diamond = next.clone();
                                cx.notify();
                                (next, next_idx)
                            });
                            if let Some(ref scb) = sel_move {
                                scb(next_idx, window, cx);
                            }
                            emit_move(ColorFill::DiamondGradient(next), window, cx);
                        }
                    },
                );
        }

        for (i, stop) in grad.stops.iter().copied().enumerate() {
            let is_sel = i == sel;
            let ring_color = if is_sel {
                theme.accent
            } else {
                theme.text.primary
            };
            let handle_id = SharedString::from(format!("{id}-dia-stop-handle-{i}"));
            let mut handle = div()
                .id(handle_id)
                .absolute()
                .left(relative(stop.position))
                .ml(px(-thumb_size * 0.5))
                .w(px(thumb_size))
                .h(px(thumb_size))
                .p(px(theme.frame.radius_min))
                .rounded(thumb_radius)
                .bg(to_hsla(ring_color))
                .child(
                    div().size_full().rounded_full().overflow_hidden().child(
                        FillPreview::new(stop.color)
                            .radius(thumb_radius)
                            .checkerboard(true)
                            .bordered(false)
                            .fill_size()
                            .theme(theme.clone())
                            .density(density),
                    ),
                );
            if !disabled {
                let st_select = panel_state.clone();
                let sel_cb = on_select_index.clone();
                handle = handle.cursor(CursorStyle::PointingHand).on_mouse_down(
                    MouseButton::Left,
                    move |_, window, cx| {
                        cx.stop_propagation();
                        window.blur(cx);
                        st_select.update(cx, |st, cx| {
                            st.selected_stop = i;
                            cx.notify();
                        });
                        if let Some(ref scb) = sel_cb {
                            scb(i, window, cx);
                        }
                    },
                );
                if can_edit {
                    handle = handle
                        .on_drag(GradientStopDrag { id: bar_id.clone() }, |_, _, _, cx| {
                            cx.new(|_| EmptyDragView)
                        });
                }
            }
            ramp_track = ramp_track.child(handle);
        }

        let ramp_wrapper = div().w_full().px(px(thumb_size * 0.5)).child(ramp_track);

        let radius_row = Self::gradient_slider_row(
            SharedString::from(format!("{id}-dia-radius")).into(),
            "Radius",
            ((grad.radius - 0.05) / 1.45).clamp(0.0, 1.0),
            format!("{:.0}%", grad.radius * 100.0),
            TrackFill::Progress(theme.slider.active_bg),
            if can_edit {
                emit_fill.as_ref().map(|emit| {
                    let emit = emit.clone();
                    let st_r = panel_state.clone();
                    Rc::new(move |t: f32, w: &mut Window, cx: &mut App| {
                        let next = st_r.update(cx, |st, cx| {
                            let next =
                                st.last_diamond.with_radius(0.05 + t.clamp(0.0, 1.0) * 1.45);
                            st.last_diamond = next.clone();
                            cx.notify();
                            next
                        });
                        emit(ColorFill::DiamondGradient(next), w, cx);
                    }) as Rc<dyn Fn(f32, &mut Window, &mut App)>
                })
            } else {
                None
            },
            theme,
            density,
            window,
        );
        let angle_row = Self::gradient_slider_row(
            SharedString::from(format!("{id}-dia-angle")).into(),
            "Angle",
            (grad.angle.rem_euclid(360.0)) / 360.0,
            format!("{:.0}°", grad.angle),
            TrackFill::Progress(theme.slider.active_bg),
            if can_edit {
                emit_fill.as_ref().map(|emit| {
                    let emit = emit.clone();
                    let st_a = panel_state.clone();
                    Rc::new(move |t: f32, w: &mut Window, cx: &mut App| {
                        let next = st_a.update(cx, |st, cx| {
                            let next = st.last_diamond.with_angle((t * 360.0).round());
                            st.last_diamond = next.clone();
                            cx.notify();
                            next
                        });
                        emit(ColorFill::DiamondGradient(next), w, cx);
                    }) as Rc<dyn Fn(f32, &mut Window, &mut App)>
                })
            } else {
                None
            },
            theme,
            density,
            window,
        );
        let cx_row = Self::gradient_slider_row(
            SharedString::from(format!("{id}-dia-cx")).into(),
            "Center X",
            grad.center[0].clamp(0.0, 1.0),
            format!("{:.0}%", grad.center[0] * 100.0),
            TrackFill::Progress(theme.slider.active_bg),
            if can_edit {
                emit_fill.as_ref().map(|emit| {
                    let emit = emit.clone();
                    let st_c = panel_state.clone();
                    Rc::new(move |t: f32, w: &mut Window, cx: &mut App| {
                        let next = st_c.update(cx, |st, cx| {
                            let cy = st.last_diamond.center[1];
                            let next = st.last_diamond.with_center([t.clamp(0.0, 1.0), cy]);
                            st.last_diamond = next.clone();
                            cx.notify();
                            next
                        });
                        emit(ColorFill::DiamondGradient(next), w, cx);
                    }) as Rc<dyn Fn(f32, &mut Window, &mut App)>
                })
            } else {
                None
            },
            theme,
            density,
            window,
        );
        let cy_row = Self::gradient_slider_row(
            SharedString::from(format!("{id}-dia-cy")).into(),
            "Center Y",
            grad.center[1].clamp(0.0, 1.0),
            format!("{:.0}%", grad.center[1] * 100.0),
            TrackFill::Progress(theme.slider.active_bg),
            if can_edit {
                emit_fill.as_ref().map(|emit| {
                    let emit = emit.clone();
                    let st_c = panel_state.clone();
                    Rc::new(move |t: f32, w: &mut Window, cx: &mut App| {
                        let next = st_c.update(cx, |st, cx| {
                            let cx_v = st.last_diamond.center[0];
                            let next = st.last_diamond.with_center([cx_v, t.clamp(0.0, 1.0)]);
                            st.last_diamond = next.clone();
                            cx.notify();
                            next
                        });
                        emit(ColorFill::DiamondGradient(next), w, cx);
                    }) as Rc<dyn Fn(f32, &mut Window, &mut App)>
                })
            } else {
                None
            },
            theme,
            density,
            window,
        );
        let spread_ix = match grad.spread {
            GradientSpread::Pad => 0,
            GradientSpread::Reflect => 1,
            GradientSpread::Repeat => 2,
        };
        let mut spread_seg = SegmentedControl::new(
            SharedString::from(format!("{id}-dia-spread")),
            vec![
                SegmentedOption::new("Pad"),
                SegmentedOption::new("Reflect"),
                SegmentedOption::new("Repeat"),
            ],
            spread_ix,
        )
        .fill(true)
        .disabled(disabled)
        .theme(theme.clone())
        .density(density);
        if can_edit && let Some(ref emit) = emit_fill {
            let emit_sp = emit.clone();
            let st_sp = panel_state.clone();
            spread_seg = spread_seg.on_select(move |ix, w, cx| {
                let spread = match ix {
                    1 => GradientSpread::Reflect,
                    2 => GradientSpread::Repeat,
                    _ => GradientSpread::Pad,
                };
                let next = st_sp.update(cx, |st, cx| {
                    let next = st.last_diamond.with_spread(spread);
                    st.last_diamond = next.clone();
                    cx.notify();
                    next
                });
                emit_sp(ColorFill::DiamondGradient(next), w, cx);
            });
        }

        Frame::medium()
            .surface(SurfaceKind::Field)
            .bordered(true)
            .fill_width()
            .theme(theme.clone())
            .density(density)
            .child(header_row)
            .child(ramp_wrapper)
            .child(radius_row)
            .child(angle_row)
            .child(cx_row)
            .child(cy_row)
            .child(spread_seg)
    }

    #[allow(clippy::too_many_arguments)]
    fn build_freeform_gradient_section(
        id: &ElementId,
        grad: &FreeformGradient,
        selected_stop: usize,
        disabled: bool,
        panel_state: &Entity<ColorPickerPanelState>,
        emit_fill: Option<FillCallback>,
        on_select_index: Option<IndexCallback>,
        theme: &Theme,
        density: Density,
        window: &mut Window,
    ) -> impl IntoElement {
        let sizes = theme.control_sizes(density);
        let sel = selected_stop.min(grad.points.len().saturating_sub(1));
        let sel_pt = grad.points[sel];
        let can_edit = !disabled && emit_fill.is_some();

        let header_info = Text::new(format!(
            "Point {}/{} · Spread {:.0}%",
            sel + 1,
            grad.points.len(),
            sel_pt.spread * 100.0
        ))
        .xs()
        .mono()
        .secondary()
        .nowrap()
        .theme(theme.clone());

        let mut add_btn = Button::icon_square("plus")
            .id(SharedString::from(format!("{id}-ff-add")))
            .compact()
            .tooltip("Add point")
            .disabled(!can_edit || grad.points.len() >= MAX_FREEFORM_POINTS)
            .theme(theme.clone())
            .density(density);
        if can_edit && let Some(ref emit) = emit_fill {
            let cb = emit.clone();
            let st_add = panel_state.clone();
            let sel_idx_cb = on_select_index.clone();
            add_btn = add_btn.on_click(move |w, cx| {
                let (next, idx) = st_add.update(cx, |st, cx| {
                    let (next, idx) = st.last_freeform.add_point_auto();
                    st.last_freeform = next.clone();
                    st.selected_stop = idx;
                    cx.notify();
                    (next, idx)
                });
                if let Some(ref scb) = sel_idx_cb {
                    scb(idx, w, cx);
                }
                cb(ColorFill::FreeformGradient(next), w, cx);
            });
        }

        let mut reset_btn = Button::icon_square("refresh")
            .id(SharedString::from(format!("{id}-ff-reset")))
            .compact()
            .tooltip("Reset points")
            .disabled(!can_edit)
            .theme(theme.clone())
            .density(density);
        if can_edit && let Some(ref emit) = emit_fill {
            let cb = emit.clone();
            let st_res = panel_state.clone();
            let sel_idx_cb = on_select_index.clone();
            reset_btn = reset_btn.on_click(move |w, cx| {
                let next = st_res.update(cx, |st, cx| {
                    let next = FreeformGradient::default_four_corner();
                    st.last_freeform = next.clone();
                    st.selected_stop = 0;
                    cx.notify();
                    next
                });
                if let Some(ref scb) = sel_idx_cb {
                    scb(0, w, cx);
                }
                cb(ColorFill::FreeformGradient(next), w, cx);
            });
        }

        let mut del_btn = Button::icon_square("trash")
            .id(SharedString::from(format!("{id}-ff-del")))
            .compact()
            .danger(true)
            .tooltip("Delete point")
            .disabled(!can_edit || grad.points.len() <= MIN_FREEFORM_POINTS)
            .theme(theme.clone())
            .density(density);
        if can_edit && let Some(ref emit) = emit_fill {
            let cb = emit.clone();
            let st_del = panel_state.clone();
            let sel_idx_cb = on_select_index.clone();
            del_btn = del_btn.on_click(move |w, cx| {
                let (next, idx) = st_del.update(cx, |st, cx| {
                    let (next, idx) = st.last_freeform.remove_point(sel);
                    st.last_freeform = next.clone();
                    st.selected_stop = idx;
                    cx.notify();
                    (next, idx)
                });
                if let Some(ref scb) = sel_idx_cb {
                    scb(idx, w, cx);
                }
                cb(ColorFill::FreeformGradient(next), w, cx);
            });
        }

        let header_row = Row::new()
            .fill()
            .align_center(true)
            .justify_between()
            .gap_small()
            .theme(theme.clone())
            .child(div().flex_1().min_w_0().child(header_info))
            .child(
                Row::new()
                    .gap_small()
                    .theme(theme.clone())
                    .child(add_btn)
                    .child(reset_btn)
                    .child(del_btn),
            );

        let mut point_row = Row::new().wrap().gap_small().theme(theme.clone());
        let chip_d = sizes.slider_thumb;
        let chip_r = px(theme.slider.thumb_radius.min(chip_d * 0.5));
        for (i, pt) in grad.points.iter().enumerate() {
            let active = i == sel;
            let ring_color = if active {
                theme.accent
            } else {
                theme.text.primary
            };
            let st_pt = panel_state.clone();
            let sel_idx_cb = on_select_index.clone();
            let chip = div()
                .id(SharedString::from(format!("{id}-ff-pt-{i}")))
                .w(px(chip_d))
                .h(px(chip_d))
                .p(px(theme.frame.radius_min))
                .rounded(chip_r)
                .bg(to_hsla(ring_color))
                .child(
                    div().size_full().rounded_full().overflow_hidden().child(
                        FillPreview::new(pt.color)
                            .radius(chip_r)
                            .checkerboard(true)
                            .bordered(false)
                            .fill_size()
                            .theme(theme.clone())
                            .density(density),
                    ),
                )
                .when(can_edit, |d| {
                    d.cursor(CursorStyle::PointingHand)
                        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                            cx.stop_propagation();
                            w.blur(cx);
                            st_pt.update(cx, |st, cx| {
                                st.selected_stop = i;
                                cx.notify();
                            });
                            if let Some(ref scb) = sel_idx_cb {
                                scb(i, w, cx);
                            }
                        })
                });
            point_row = point_row.child(chip);
        }

        let spread_row = Self::gradient_slider_row(
            SharedString::from(format!("{id}-ff-spread")).into(),
            "Spread",
            ((sel_pt.spread - 0.1) / 3.9).clamp(0.0, 1.0),
            format!("{:.0}%", sel_pt.spread * 100.0),
            TrackFill::Progress(theme.slider.active_bg),
            if can_edit {
                emit_fill.as_ref().map(|emit| {
                    let emit = emit.clone();
                    let st_s = panel_state.clone();
                    Rc::new(move |t: f32, w: &mut Window, cx: &mut App| {
                        let next = st_s.update(cx, |st, cx| {
                            let next = st
                                .last_freeform
                                .with_point_spread(st.selected_stop, 0.1 + t * 3.9);
                            st.last_freeform = next.clone();
                            cx.notify();
                            next
                        });
                        emit(ColorFill::FreeformGradient(next), w, cx);
                    }) as Rc<dyn Fn(f32, &mut Window, &mut App)>
                })
            } else {
                None
            },
            theme,
            density,
            window,
        );
        let px_row = Self::gradient_slider_row(
            SharedString::from(format!("{id}-ff-px")).into(),
            "Pos X",
            sel_pt.pos[0].clamp(0.0, 1.0),
            format!("{:.0}%", sel_pt.pos[0] * 100.0),
            TrackFill::Progress(theme.slider.active_bg),
            if can_edit {
                emit_fill.as_ref().map(|emit| {
                    let emit = emit.clone();
                    let st_p = panel_state.clone();
                    Rc::new(move |t: f32, w: &mut Window, cx: &mut App| {
                        let next = st_p.update(cx, |st, cx| {
                            let idx = st
                                .selected_stop
                                .min(st.last_freeform.points.len().saturating_sub(1));
                            let py = st.last_freeform.points[idx].pos[1];
                            let next = st
                                .last_freeform
                                .with_point_pos(idx, [t.clamp(0.0, 1.0), py]);
                            st.last_freeform = next.clone();
                            cx.notify();
                            next
                        });
                        emit(ColorFill::FreeformGradient(next), w, cx);
                    }) as Rc<dyn Fn(f32, &mut Window, &mut App)>
                })
            } else {
                None
            },
            theme,
            density,
            window,
        );
        let py_row = Self::gradient_slider_row(
            SharedString::from(format!("{id}-ff-py")).into(),
            "Pos Y",
            sel_pt.pos[1].clamp(0.0, 1.0),
            format!("{:.0}%", sel_pt.pos[1] * 100.0),
            TrackFill::Progress(theme.slider.active_bg),
            if can_edit {
                emit_fill.as_ref().map(|emit| {
                    let emit = emit.clone();
                    let st_p = panel_state.clone();
                    Rc::new(move |t: f32, w: &mut Window, cx: &mut App| {
                        let next = st_p.update(cx, |st, cx| {
                            let idx = st
                                .selected_stop
                                .min(st.last_freeform.points.len().saturating_sub(1));
                            let px_v = st.last_freeform.points[idx].pos[0];
                            let next = st
                                .last_freeform
                                .with_point_pos(idx, [px_v, t.clamp(0.0, 1.0)]);
                            st.last_freeform = next.clone();
                            cx.notify();
                            next
                        });
                        emit(ColorFill::FreeformGradient(next), w, cx);
                    }) as Rc<dyn Fn(f32, &mut Window, &mut App)>
                })
            } else {
                None
            },
            theme,
            density,
            window,
        );

        Frame::medium()
            .surface(SurfaceKind::Field)
            .bordered(true)
            .fill_width()
            .theme(theme.clone())
            .density(density)
            .child(header_row)
            .child(point_row)
            .child(spread_row)
            .child(px_row)
            .child(py_row)
    }

    #[allow(clippy::too_many_arguments)]
    fn build_panel(
        id: &ElementId,
        fill: ColorFill,
        allow_gradient: bool,
        allow_radial_gradient: bool,
        allow_extended_gradients: bool,
        selected_index: Option<usize>,
        on_select_index: Option<IndexCallback>,
        custom_colors: &[Color],
        custom_gradients: &[LinearGradient],
        disabled: bool,
        on_change: Option<ColorCallback>,
        on_fill_change: Option<FillCallback>,
        on_add_color: Option<ColorCallback>,
        on_remove_color: Option<ColorCallback>,
        on_add_gradient: Option<GradientCallback>,
        on_remove_gradient: Option<GradientCallback>,
        on_eyedropper: Option<ActionCallback>,
        on_copy: Option<CopyCallback>,
        on_close: Option<ActionCallback>,
        trigger_bounds: Option<Rc<Cell<Option<Bounds<Pixels>>>>>,
        floating: bool,
        draggable: bool,
        close_on_outside_click: bool,
        theme: &Theme,
        density: Density,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let small_r = px(theme.frame.radius(FrameTier::Small));
        let sizes = theme.control_sizes(density);

        let effective_emit: Option<FillCallback> = if disabled {
            None
        } else if on_fill_change.is_some() || on_change.is_some() {
            let fill_cb = on_fill_change;
            let color_cb = on_change;
            Some(Rc::new(
                move |next_fill: ColorFill, w: &mut Window, cx: &mut App| {
                    if let Some(ref cb) = fill_cb {
                        cb(next_fill.clone(), w, cx);
                    }
                    if let Some(ref cb) = color_cb {
                        cb(next_fill.primary_color(), w, cx);
                    }
                },
            ))
        } else {
            None
        };

        let panel_state = window.use_keyed_state(
            SharedString::from(format!("{id}-panel-state")),
            cx,
            |_, cx| ColorPickerPanelState::new(&fill, cx),
        );
        let hex_focus = panel_state.read(cx).focus_handle.clone();
        let is_focused = hex_focus.is_focused(window);
        panel_state.update(cx, |st, _| {
            if let Some(ext_idx) = selected_index {
                st.selected_stop = ext_idx;
            }
            st.sync_fill(&fill, is_focused);
        });

        let (
            selected_stop,
            model,
            h,
            s,
            v,
            hsl_s,
            hsl_l,
            red,
            green,
            blue,
            draft,
            is_invalid,
            is_copied,
            mut remove_color_mode,
            mut remove_gradient_mode,
            eyedropper_active,
            eyedropper_preview,
        ) = {
            let st = panel_state.read(cx);
            (
                st.selected_stop,
                st.hsv.model,
                st.hsv.hue,
                st.hsv.sat,
                st.hsv.val,
                st.hsv.hsl_s,
                st.hsv.hsl_l,
                st.hsv.red,
                st.hsv.green,
                st.hsv.blue,
                st.draft.clone(),
                st.invalid,
                st.is_copied(),
                st.remove_color_mode,
                st.remove_gradient_mode,
                st.eyedropper_active,
                st.eyedropper_preview,
            )
        };

        let active_color = match &fill {
            ColorFill::Solid(c) => *c,
            ColorFill::LinearGradient(g) => g.stops[selected_stop.min(g.stops.len() - 1)].color,
            ColorFill::RadialGradient(g) => g.stops[selected_stop.min(g.stops.len() - 1)].color,
            ColorFill::ConicGradient(g) => g.stops[selected_stop.min(g.stops.len() - 1)].color,
            ColorFill::DiamondGradient(g) => g.stops[selected_stop.min(g.stops.len() - 1)].color,
            ColorFill::FreeformGradient(g) => g.points[selected_stop.min(g.points.len() - 1)].color,
        };
        let a = active_color.a;
        let display_color = if eyedropper_active {
            eyedropper_preview.unwrap_or(active_color)
        } else {
            active_color
        };
        // Keep the real callback for the eyedropper commit, then freeze every other
        // control so a live sample cannot be overwritten by a slider or a swatch.
        let sample_emit = effective_emit.clone();
        let effective_emit = if eyedropper_active {
            None
        } else {
            effective_emit
        };
        let can_eyedrop = !disabled && sample_emit.is_some() && crate::screen_sample::supported();
        let disabled = disabled || eyedropper_active;

        // Helper that wraps an updated active `Color` back into `ColorFill` (Solid or selected stop).
        let emit_active_color =
            |color_next: Color,
             st: &mut ColorPickerPanelState,
             fill_ref: &ColorFill|
             -> ColorFill { st.write_active_color(color_next, fill_ref) };

        // 0. Mode switcher when `allow_gradient` is true.
        // With `allow_extended_gradients`, show all 6 modes as icon-only + tooltip.
        let mode_switcher = if allow_gradient {
            let selected_mode = match &fill {
                ColorFill::Solid(_) => 0,
                ColorFill::LinearGradient(_) => 1,
                ColorFill::RadialGradient(_) => {
                    if allow_extended_gradients || allow_radial_gradient {
                        2
                    } else {
                        1
                    }
                }
                ColorFill::ConicGradient(_) => {
                    if allow_extended_gradients {
                        3
                    } else {
                        1
                    }
                }
                ColorFill::DiamondGradient(_) => {
                    if allow_extended_gradients {
                        4
                    } else {
                        1
                    }
                }
                ColorFill::FreeformGradient(_) => {
                    if allow_extended_gradients {
                        5
                    } else {
                        1
                    }
                }
            };
            let options = if allow_extended_gradients {
                vec![
                    SegmentedOption::icon_only("circle").tooltip("Solid"),
                    SegmentedOption::icon_only("blend-mode").tooltip("Linear"),
                    SegmentedOption::icon_only("circle-dot").tooltip("Radial"),
                    SegmentedOption::icon_only("radar").tooltip("Conic"),
                    SegmentedOption::icon_only("diamond").tooltip("Diamond"),
                    SegmentedOption::icon_only("circles").tooltip("Freeform"),
                ]
            } else if allow_radial_gradient {
                vec![
                    SegmentedOption::new("Solid").icon("circle"),
                    SegmentedOption::new("Linear").icon("blend-mode"),
                    SegmentedOption::new("Radial").icon("circle-dot"),
                ]
            } else {
                vec![
                    SegmentedOption::new("Solid").icon("circle"),
                    SegmentedOption::new("Gradient").icon("blend-mode"),
                ]
            };
            let mut seg = SegmentedControl::new(
                SharedString::from(format!("{id}-mode")),
                options,
                selected_mode,
            )
            .fill(true)
            .disabled(disabled)
            .theme(theme.clone())
            .density(density);

            if let Some(ref emit) = effective_emit {
                let emit_mode = emit.clone();
                let st_mode = panel_state.clone();
                let fill_snapshot = fill.clone();
                let stop_source = |f: &ColorFill| -> Option<Vec<gpui_duckx_theme::GradientStop>> {
                    match f {
                        ColorFill::LinearGradient(g) => Some(g.stops.clone()),
                        ColorFill::RadialGradient(g) => Some(g.stops.clone()),
                        ColorFill::ConicGradient(g) => Some(g.stops.clone()),
                        ColorFill::DiamondGradient(g) => Some(g.stops.clone()),
                        _ => None,
                    }
                };
                seg = seg.on_select(move |ix, w, cx| {
                    if ix == selected_mode {
                        return;
                    }
                    w.blur(cx);
                    let next_fill = st_mode.update(cx, |st, cx| {
                        let next_fill = match ix {
                            1 => {
                                let grad = match stop_source(&fill_snapshot) {
                                    Some(stops) => LinearGradient::new(st.last_gradient.angle, stops),
                                    None if st.has_custom_gradient => st.last_gradient.clone(),
                                    None => default_gradient_from_solid(st.last_solid),
                                };
                                st.has_custom_gradient = true;
                                st.last_gradient = grad.clone();
                                st.selected_stop = st.selected_stop.min(grad.stops.len() - 1);
                                ColorFill::LinearGradient(grad)
                            }
                            2 if allow_extended_gradients || allow_radial_gradient => {
                                let rad = match stop_source(&fill_snapshot) {
                                    Some(stops) => RadialGradient {
                                        center: st.last_radial.center,
                                        radius: st.last_radial.radius,
                                        spread: st.last_radial.spread,
                                        stops,
                                    },
                                    None if st.has_custom_radial => st.last_radial.clone(),
                                    None => RadialGradient::from_linear(
                                        &default_gradient_from_solid(st.last_solid),
                                    ),
                                };
                                st.has_custom_radial = true;
                                st.last_radial = rad.clone();
                                st.selected_stop = st.selected_stop.min(rad.stops.len() - 1);
                                ColorFill::RadialGradient(rad)
                            }
                            3 if allow_extended_gradients => {
                                let conic = match stop_source(&fill_snapshot) {
                                    Some(stops) => ConicGradient {
                                        center: st.last_conic.center,
                                        angle: st.last_conic.angle,
                                        spread: st.last_conic.spread,
                                        stops,
                                    },
                                    None if st.has_custom_conic => st.last_conic.clone(),
                                    None => ConicGradient::from_linear(
                                        &default_gradient_from_solid(st.last_solid),
                                    ),
                                };
                                st.has_custom_conic = true;
                                st.last_conic = conic.clone();
                                st.selected_stop = st.selected_stop.min(conic.stops.len() - 1);
                                ColorFill::ConicGradient(conic)
                            }
                            4 if allow_extended_gradients => {
                                let dia = match stop_source(&fill_snapshot) {
                                    Some(stops) => DiamondGradient {
                                        center: st.last_diamond.center,
                                        radius: st.last_diamond.radius,
                                        angle: st.last_diamond.angle,
                                        spread: st.last_diamond.spread,
                                        stops,
                                    },
                                    None if st.has_custom_diamond => st.last_diamond.clone(),
                                    None => DiamondGradient::from_linear(
                                        &default_gradient_from_solid(st.last_solid),
                                    ),
                                };
                                st.has_custom_diamond = true;
                                st.last_diamond = dia.clone();
                                st.selected_stop = st.selected_stop.min(dia.stops.len() - 1);
                                ColorFill::DiamondGradient(dia)
                            }
                            5 if allow_extended_gradients => {
                                let ff = if st.has_custom_freeform {
                                    st.last_freeform.clone()
                                } else {
                                    match &fill_snapshot {
                                        ColorFill::LinearGradient(g) => {
                                            FreeformGradient::from_linear(g)
                                        }
                                        ColorFill::RadialGradient(g) => {
                                            FreeformGradient::from_linear(&g.to_linear(90.0))
                                        }
                                        ColorFill::ConicGradient(g) => {
                                            FreeformGradient::from_linear(&g.to_linear(90.0))
                                        }
                                        ColorFill::DiamondGradient(g) => {
                                            FreeformGradient::from_linear(&g.to_linear(90.0))
                                        }
                                        _ => FreeformGradient::default_four_corner(),
                                    }
                                };
                                st.has_custom_freeform = true;
                                st.last_freeform = ff.clone();
                                st.selected_stop = st.selected_stop.min(ff.points.len() - 1);
                                ColorFill::FreeformGradient(ff)
                            }
                            _ => {
                                let solid = match &fill_snapshot {
                                    ColorFill::Solid(c) => *c,
                                    ColorFill::LinearGradient(g) => {
                                        g.stops[st.selected_stop.min(g.stops.len() - 1)].color
                                    }
                                    ColorFill::RadialGradient(r) => {
                                        r.stops[st.selected_stop.min(r.stops.len() - 1)].color
                                    }
                                    ColorFill::ConicGradient(c) => {
                                        c.stops[st.selected_stop.min(c.stops.len() - 1)].color
                                    }
                                    ColorFill::DiamondGradient(d) => {
                                        d.stops[st.selected_stop.min(d.stops.len() - 1)].color
                                    }
                                    ColorFill::FreeformGradient(f) => {
                                        f.points[st.selected_stop.min(f.points.len() - 1)].color
                                    }
                                };
                                st.last_solid = solid;
                                ColorFill::Solid(solid)
                            }
                        };
                        cx.notify();
                        next_fill
                    });
                    emit_mode(next_fill, w, cx);
                });
            }
            Some(seg)
        } else {
            None
        };

        // 0b. Multi-stop / Freeform Gradient Editor Section
        let gradient_section = match &fill {
            ColorFill::Solid(_) => None,
            ColorFill::LinearGradient(grad) => Some(
                Self::build_gradient_section(
                    id,
                    grad,
                    selected_stop,
                    disabled,
                    &panel_state,
                    effective_emit.clone(),
                    on_select_index.clone(),
                    theme,
                    density,
                    window,
                )
                .into_any_element(),
            ),
            ColorFill::RadialGradient(grad) => Some(
                Self::build_radial_gradient_section(
                    id,
                    grad,
                    selected_stop,
                    disabled,
                    &panel_state,
                    effective_emit.clone(),
                    on_select_index.clone(),
                    theme,
                    density,
                    window,
                )
                .into_any_element(),
            ),
            ColorFill::ConicGradient(grad) => Some(
                Self::build_conic_gradient_section(
                    id,
                    grad,
                    selected_stop,
                    disabled,
                    &panel_state,
                    effective_emit.clone(),
                    on_select_index.clone(),
                    theme,
                    density,
                    window,
                )
                .into_any_element(),
            ),
            ColorFill::DiamondGradient(grad) => Some(
                Self::build_diamond_gradient_section(
                    id,
                    grad,
                    selected_stop,
                    disabled,
                    &panel_state,
                    effective_emit.clone(),
                    on_select_index.clone(),
                    theme,
                    density,
                    window,
                )
                .into_any_element(),
            ),
            ColorFill::FreeformGradient(grad) => Some(
                Self::build_freeform_gradient_section(
                    id,
                    grad,
                    selected_stop,
                    disabled,
                    &panel_state,
                    effective_emit.clone(),
                    on_select_index.clone(),
                    theme,
                    density,
                    window,
                )
                .into_any_element(),
            ),
        };

        // 1. Active-color channels. HSV, HSL, and RGB share Hue / Alpha where they apply.
        let model_ix = match model {
            ColorModel::Hsv => 0,
            ColorModel::Hsl => 1,
            ColorModel::Rgb => 2,
        };
        let is_dragging_panel = panel_state.read(cx).panel_drag.is_some();
        let make_grip_zone = |height: f32| {
            let st_drag = panel_state.clone();
            let hover_bg = to_hsla(theme.field.hover_bg);
            let mut grip = div()
                .id(SharedString::from(format!("{id}-drag-handle")))
                .flex_shrink_0()
                .w(px(sizes.icon_xs + 6.0))
                .h(px(height))
                .rounded(small_r)
                .flex()
                .items_center()
                .justify_center()
                .cursor(if is_dragging_panel {
                    CursorStyle::ClosedHand
                } else {
                    CursorStyle::OpenHand
                })
                .hover(move |s| s.bg(hover_bg))
                .child(
                    Icon::new("grip-vertical")
                        .size(px(sizes.icon_xs))
                        .color(theme.text.muted)
                        .theme(theme.clone()),
                )
                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    cx.stop_propagation();
                    st_drag.update(cx, |st, cx| {
                        st.panel_drag = Some((ev.position, st.drag_offset));
                        cx.notify();
                    });
                    window.refresh();
                });
            if is_dragging_panel {
                grip = grip.bg(hover_bg);
            }
            grip
        };

        let mut model_row = Row::new()
            .fill()
            .gap_small()
            .align_center(true)
            .theme(theme.clone())
            .density(density);
        if floating && draggable && mode_switcher.is_none() {
            model_row = model_row.child(make_grip_zone(sizes.field_row));
        }
        for (ix, label) in ["HSV", "HSL", "RGB"].into_iter().enumerate() {
            let st_model = panel_state.clone();
            model_row = model_row.child(
                div().flex_shrink_0().child(
                    Button::new(label)
                        .id(SharedString::from(format!("{id}-model-{ix}")))
                        .compact()
                        .ghost()
                        .padding(px(sizes.inset_icon_compact))
                        .selected(ix == model_ix)
                        .disabled(disabled)
                        .on_click(move |_, cx| {
                            st_model.update(cx, |st, cx| {
                                st.hsv.model = match ix {
                                    0 => ColorModel::Hsv,
                                    1 => ColorModel::Hsl,
                                    _ => ColorModel::Rgb,
                                };
                                cx.notify();
                            });
                        })
                        .theme(theme.clone())
                        .density(density),
                ),
            );
        }

        let hue_stops = (0..48)
            .map(|i| Color::from_hsv((i as f32 / 47.0) * 360.0, 1.0, 1.0, 1.0))
            .collect::<Vec<_>>();
        let pure_hue = Color::from_hsv(h, 1.0, 1.0, 1.0);
        let sat_start = Color::from_hsv(h, 0.0, v.max(0.25), 1.0);
        let sat_end = Color::from_hsv(h, 1.0, v.max(0.25), 1.0);
        let val_start = Color::BLACK;
        let val_end = pure_hue;
        let hsl_sat_start = Color::from_hsl(h, 0.0, hsl_l, 1.0);
        let hsl_sat_end = Color::from_hsl(h, 1.0, hsl_l, 1.0);
        let light_stops = (0..32)
            .map(|i| Color::from_hsl(h, hsl_s, i as f32 / 31.0, 1.0))
            .collect::<Vec<_>>();
        let alpha_start = active_color.with_alpha(0.0);
        let alpha_end = active_color.with_alpha(1.0);
        let channel = |other_a: f32, other_b: f32, axis: u8| -> (Color, Color) {
            let at = |t: f32| match axis {
                0 => Color {
                    r: t,
                    g: other_a,
                    b: other_b,
                    a: 1.0,
                },
                1 => Color {
                    r: other_a,
                    g: t,
                    b: other_b,
                    a: 1.0,
                },
                _ => Color {
                    r: other_a,
                    g: other_b,
                    b: t,
                    a: 1.0,
                },
            };
            (at(0.0), at(1.0))
        };

        let cb_h = effective_emit.clone().map(|cb| {
            let state_for_h = panel_state.clone();
            let fill_ref = fill.clone();
            Rc::new(move |t: f32, w: &mut Window, cx: &mut App| {
                let next_fill = state_for_h.update(cx, |st, cx| {
                    let next_c = st.hsv.set_hue(t, a);
                    let next_f = emit_active_color(next_c, st, &fill_ref);
                    cx.notify();
                    next_f
                });
                cb(next_fill, w, cx);
            }) as Rc<dyn Fn(f32, &mut Window, &mut App)>
        });
        let cb_s = effective_emit.clone().map(|cb| {
            let state_for_s = panel_state.clone();
            let fill_ref = fill.clone();
            Rc::new(move |t: f32, w: &mut Window, cx: &mut App| {
                let next_fill = state_for_s.update(cx, |st, cx| {
                    let next_c = st.hsv.set_sat(t, a);
                    let next_f = emit_active_color(next_c, st, &fill_ref);
                    cx.notify();
                    next_f
                });
                cb(next_fill, w, cx);
            }) as Rc<dyn Fn(f32, &mut Window, &mut App)>
        });
        let cb_v = effective_emit.clone().map(|cb| {
            let state_for_v = panel_state.clone();
            let fill_ref = fill.clone();
            Rc::new(move |t: f32, w: &mut Window, cx: &mut App| {
                let next_fill = state_for_v.update(cx, |st, cx| {
                    let next_c = st.hsv.set_val(t, a);
                    let next_f = emit_active_color(next_c, st, &fill_ref);
                    cx.notify();
                    next_f
                });
                cb(next_fill, w, cx);
            }) as Rc<dyn Fn(f32, &mut Window, &mut App)>
        });
        let cb_a = effective_emit.clone().map(|cb| {
            let state_for_a = panel_state.clone();
            let fill_ref = fill.clone();
            Rc::new(move |t: f32, w: &mut Window, cx: &mut App| {
                let next_fill = state_for_a.update(cx, |st, cx| {
                    let next_c = st.hsv.set_alpha(active_color, t);
                    let next_f = emit_active_color(next_c, st, &fill_ref);
                    cx.notify();
                    next_f
                });
                cb(next_fill, w, cx);
            }) as Rc<dyn Fn(f32, &mut Window, &mut App)>
        });

        let cb_hsl_s = effective_emit.clone().map(|cb| {
            let state_for_s = panel_state.clone();
            let fill_ref = fill.clone();
            Rc::new(move |t: f32, w: &mut Window, cx: &mut App| {
                let next_fill = state_for_s.update(cx, |st, cx| {
                    let next_c = st.hsv.set_hsl_sat(t, a);
                    let next_f = emit_active_color(next_c, st, &fill_ref);
                    cx.notify();
                    next_f
                });
                cb(next_fill, w, cx);
            }) as Rc<dyn Fn(f32, &mut Window, &mut App)>
        });
        let cb_l = effective_emit.clone().map(|cb| {
            let state_for_l = panel_state.clone();
            let fill_ref = fill.clone();
            Rc::new(move |t: f32, w: &mut Window, cx: &mut App| {
                let next_fill = state_for_l.update(cx, |st, cx| {
                    let next_c = st.hsv.set_lightness(t, a);
                    let next_f = emit_active_color(next_c, st, &fill_ref);
                    cx.notify();
                    next_f
                });
                cb(next_fill, w, cx);
            }) as Rc<dyn Fn(f32, &mut Window, &mut App)>
        });
        let rgb_cb = |setter: fn(&mut HsvSliderState, f32, f32) -> Color| {
            effective_emit.clone().map(|cb| {
                let state_for_ch = panel_state.clone();
                let fill_ref = fill.clone();
                Rc::new(move |t: f32, w: &mut Window, cx: &mut App| {
                    let next_fill = state_for_ch.update(cx, |st, cx| {
                        let next_c = setter(&mut st.hsv, t, a);
                        let next_f = emit_active_color(next_c, st, &fill_ref);
                        cx.notify();
                        next_f
                    });
                    cb(next_fill, w, cx);
                }) as Rc<dyn Fn(f32, &mut Window, &mut App)>
            })
        };
        let cb_red = rgb_cb(HsvSliderState::set_red);
        let cb_green = rgb_cb(HsvSliderState::set_green);
        let cb_blue = rgb_cb(HsvSliderState::set_blue);

        let mut channel_rows = Column::new().fill().theme(theme.clone()).density(density);
        match model {
            ColorModel::Hsv => {
                channel_rows = channel_rows
                    .child(Self::gradient_slider_row(
                        SharedString::from(format!("{id}-hue")).into(),
                        "Hue",
                        h / 360.0,
                        format!("{h:.0}°"),
                        TrackFill::Rainbow(hue_stops),
                        cb_h,
                        theme,
                        density,
                        window,
                    ))
                    .child(Self::gradient_slider_row(
                        SharedString::from(format!("{id}-sat")).into(),
                        "Sat",
                        s,
                        format!("{:.0}", s * 100.0),
                        TrackFill::Gradient(sat_start, sat_end),
                        cb_s,
                        theme,
                        density,
                        window,
                    ))
                    .child(Self::gradient_slider_row(
                        SharedString::from(format!("{id}-val")).into(),
                        "Val",
                        v,
                        format!("{:.0}", v * 100.0),
                        TrackFill::Gradient(val_start, val_end),
                        cb_v,
                        theme,
                        density,
                        window,
                    ));
            }
            ColorModel::Hsl => {
                channel_rows = channel_rows
                    .child(Self::gradient_slider_row(
                        SharedString::from(format!("{id}-hue")).into(),
                        "Hue",
                        h / 360.0,
                        format!("{h:.0}°"),
                        TrackFill::Rainbow(hue_stops),
                        cb_h,
                        theme,
                        density,
                        window,
                    ))
                    .child(Self::gradient_slider_row(
                        SharedString::from(format!("{id}-sat")).into(),
                        "Sat",
                        hsl_s,
                        format!("{:.0}", hsl_s * 100.0),
                        TrackFill::Gradient(hsl_sat_start, hsl_sat_end),
                        cb_hsl_s,
                        theme,
                        density,
                        window,
                    ))
                    .child(Self::gradient_slider_row(
                        SharedString::from(format!("{id}-light")).into(),
                        "Lum",
                        hsl_l,
                        format!("{:.0}", hsl_l * 100.0),
                        TrackFill::Rainbow(light_stops),
                        cb_l,
                        theme,
                        density,
                        window,
                    ));
            }
            ColorModel::Rgb => {
                let (red_start, red_end) = channel(green, blue, 0);
                let (green_start, green_end) = channel(red, blue, 1);
                let (blue_start, blue_end) = channel(red, green, 2);
                let rgb_readout =
                    |value: f32| format!("{}", (value.clamp(0.0, 1.0) * 255.0).round() as u8);
                channel_rows = channel_rows
                    .child(Self::gradient_slider_row(
                        SharedString::from(format!("{id}-red")).into(),
                        "R",
                        red,
                        rgb_readout(red),
                        TrackFill::Gradient(red_start, red_end),
                        cb_red,
                        theme,
                        density,
                        window,
                    ))
                    .child(Self::gradient_slider_row(
                        SharedString::from(format!("{id}-green")).into(),
                        "G",
                        green,
                        rgb_readout(green),
                        TrackFill::Gradient(green_start, green_end),
                        cb_green,
                        theme,
                        density,
                        window,
                    ))
                    .child(Self::gradient_slider_row(
                        SharedString::from(format!("{id}-blue")).into(),
                        "B",
                        blue,
                        rgb_readout(blue),
                        TrackFill::Gradient(blue_start, blue_end),
                        cb_blue,
                        theme,
                        density,
                        window,
                    ));
            }
        }
        let channel_rows = channel_rows.child(Self::gradient_slider_row(
            SharedString::from(format!("{id}-alpha")).into(),
            "A",
            a,
            format!("{:.0}", a * 100.0),
            TrackFill::AlphaGradient(alpha_start, alpha_end),
            cb_a,
            theme,
            density,
            window,
        ));

        // 2. Preview Swatch + Editable Hex Input + Copy Button + Transparency Toggle + Eyedropper
        let state_for_change = panel_state.clone();
        let change_cb = effective_emit.clone();
        let fill_for_change = fill.clone();
        let state_for_submit = panel_state.clone();
        let submit_cb = effective_emit.clone();
        let fill_for_submit = fill.clone();
        let state_for_blur = panel_state.clone();
        let blur_cb = effective_emit.clone();
        let fill_for_blur = fill.clone();
        let state_for_esc = panel_state.clone();

        let hex_input = TextInput::new(SharedString::from(format!("{id}-hex-input")), draft)
            .compact()
            .mono(true)
            .placeholder("#rrggbb")
            .select_all_on_focus(true)
            .invalid(is_invalid)
            .disabled(disabled || effective_emit.is_none())
            .focus_handle(hex_focus)
            .on_change(move |raw, w, cx| {
                let maybe_next = state_for_change.update(cx, |st, cx| {
                    let next = sanitize_hex_edit(&st.draft, &raw)?;
                    st.draft = next.clone();
                    st.invalid = false;
                    let parsed = Color::from_hex(&next).ok();
                    st.last_emitted_hex = parsed.map(|c| c.to_hex());
                    let next_fill = parsed.map(|c| emit_active_color(c, st, &fill_for_change));
                    cx.notify();
                    next_fill
                });
                if let Some(next_fill) = maybe_next
                    && let Some(ref cb) = change_cb
                {
                    cb(next_fill, w, cx);
                }
            })
            .on_submit(move |raw, w, cx| match Color::from_hex(&raw) {
                Ok(parsed) => {
                    let norm = parsed.to_hex();
                    let next_fill = state_for_submit.update(cx, |st, cx| {
                        st.draft = norm.clone();
                        st.last_color_hex = norm;
                        st.last_emitted_hex = None;
                        st.invalid = false;
                        let next_f = emit_active_color(parsed, st, &fill_for_submit);
                        cx.notify();
                        next_f
                    });
                    w.blur(cx);
                    if let Some(ref cb) = submit_cb {
                        cb(next_fill, w, cx);
                    }
                }
                Err(_) => {
                    state_for_submit.update(cx, |st, cx| {
                        st.invalid = true;
                        cx.notify();
                    });
                }
            })
            .on_blur(move |raw, w, cx| match Color::from_hex(&raw) {
                Ok(parsed) => {
                    let norm = parsed.to_hex();
                    let next_fill = state_for_blur.update(cx, |st, cx| {
                        st.draft = norm.clone();
                        st.last_color_hex = norm.clone();
                        st.last_emitted_hex = None;
                        st.invalid = false;
                        let next_f = emit_active_color(parsed, st, &fill_for_blur);
                        cx.notify();
                        next_f
                    });
                    if norm != active_color.to_hex()
                        && let Some(ref cb) = blur_cb
                    {
                        cb(next_fill, w, cx);
                    }
                }
                Err(_) => {
                    let fallback = active_color.to_hex();
                    state_for_blur.update(cx, |st, cx| {
                        st.draft = fallback.clone();
                        st.last_color_hex = fallback;
                        st.last_emitted_hex = None;
                        st.invalid = false;
                        cx.notify();
                    });
                }
            })
            .on_escape(move |w, cx| {
                let fallback = active_color.to_hex();
                state_for_esc.update(cx, |st, cx| {
                    st.draft = fallback.clone();
                    st.last_color_hex = fallback;
                    st.last_emitted_hex = None;
                    st.invalid = false;
                    cx.notify();
                });
                w.blur(cx);
            })
            .theme(theme.clone())
            .density(density);

        let value_to_copy = fill.to_css();
        let copy_tooltip = if fill.is_gradient() {
            "Copy CSS gradient"
        } else {
            "Copy hex"
        };
        let state_for_copy = panel_state.clone();
        let copy_btn = Button::icon_square(if is_copied { "check" } else { "copy" })
            .id(SharedString::from(format!("{id}-copy-hex")))
            .compact()
            .selected(is_copied)
            .disabled(disabled)
            .tooltip(if is_copied { "Copied!" } else { copy_tooltip })
            .on_click(move |w, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(value_to_copy.clone()));
                state_for_copy.update(cx, |st, cx| {
                    st.mark_copied();
                    cx.notify();
                });
                let weak = state_for_copy.downgrade();
                cx.spawn(async move |cx| {
                    cx.background_executor()
                        .timer(COPIED_FEEDBACK_DURATION)
                        .await;
                    cx.update(|cx| {
                        let _ = weak.update(cx, |_, cx| cx.notify());
                    });
                })
                .detach();
                if let Some(ref cb) = on_copy {
                    cb(SharedString::from(value_to_copy.clone()), w, cx);
                }
            })
            .theme(theme.clone())
            .density(density);

        let eye_state = panel_state.clone();
        let eye_emit = sample_emit.clone();
        let eye_fill = fill.clone();
        let eye_restore = active_color;
        let eye_alpha = a;
        let eye_hook = on_eyedropper;
        let (eye_tip, eye_desc) = if eyedropper_active {
            ("Cancel eyedropper", "Esc cancels the sample")
        } else if !crate::screen_sample::supported() {
            (
                "Eyedropper unavailable",
                "Screen sampling is only available on Windows",
            )
        } else {
            (
                "Pick from screen",
                "Enter picks the color under the cursor. Esc cancels.",
            )
        };
        let eye_btn = Button::icon_square("color-picker")
            .id(SharedString::from(format!("{id}-eye")))
            .compact()
            .selected(eyedropper_active)
            .disabled(!can_eyedrop && !eyedropper_active)
            .tooltip(eye_tip)
            .tooltip_description(eye_desc)
            .on_click(move |w, cx| {
                let started = eye_state.update(cx, |st, cx| {
                    if st.eyedropper_active {
                        st.cancel_eyedropper();
                        cx.notify();
                        None
                    } else {
                        let generation = st.begin_eyedropper(eye_restore, eye_alpha);
                        cx.notify();
                        Some(generation)
                    }
                });
                let Some(generation) = started else {
                    return;
                };
                w.blur(cx);
                if let Some(ref hook) = eye_hook {
                    hook(w, cx);
                }
                let weak = eye_state.downgrade();
                let emit = eye_emit.clone();
                let fill_snapshot = eye_fill.clone();
                w.spawn(cx, async move |async_cx| {
                    run_screen_eyedropper(async_cx, weak, generation, emit, fill_snapshot).await;
                })
                .detach();
            })
            .theme(theme.clone())
            .density(density);

        let opacity_btn = if let Some(ref cb) = sample_emit {
            let toggle_cb = cb.clone();
            let st_toggle = panel_state.clone();
            let fill_toggle = fill.clone();
            let next_a = if a > 0.0 { 0.0 } else { 1.0 };
            Some(
                Button::icon_square("opacity")
                    .id(SharedString::from(format!("{id}-alpha-toggle")))
                    .compact()
                    .disabled(disabled)
                    .tooltip("Toggle transparency")
                    .on_click(move |w, cx| {
                        let next_fill = st_toggle.update(cx, |st, cx| {
                            let next_f = emit_active_color(
                                active_color.with_alpha(next_a),
                                st,
                                &fill_toggle,
                            );
                            cx.notify();
                            next_f
                        });
                        toggle_cb(next_fill, w, cx);
                    })
                    .theme(theme.clone())
                    .density(density),
            )
        } else {
            None
        };

        let swatch_side = px(sizes.chip);
        let hex_w = px(Self::hex_field_width(theme, density));
        model_row = model_row
            .child(div().flex_1().min_w_0())
            .child(
                div().flex_shrink_0().child(
                    FillPreview::new(display_color)
                        .width(swatch_side)
                        .height(swatch_side)
                        .radius(px(theme.frame.radius_min))
                        .checkerboard(true)
                        .bordered(true)
                        .theme(theme.clone())
                        .density(density),
                ),
            )
            .child(
                div()
                    .w(hex_w)
                    .min_w_0()
                    .flex_shrink_1()
                    .overflow_hidden()
                    .child(hex_input),
            )
            .child(div().flex_shrink_0().child(copy_btn))
            .child(div().flex_shrink_0().child(eye_btn));
        if let Some(opacity_btn) = opacity_btn {
            model_row = model_row.child(div().flex_shrink_0().child(opacity_btn));
        }

        let mut channel_shell = Frame::medium()
            .surface(SurfaceKind::Field)
            .bordered(true)
            .fill_width()
            .theme(theme.clone())
            .density(density)
            .child(model_row);
        if eyedropper_active {
            channel_shell = channel_shell.child(
                Text::new("Enter to pick  ·  Esc to cancel")
                    .xs()
                    .muted()
                    .theme(theme.clone()),
            );
        }
        let channel_rows = channel_shell.child(channel_rows);

        // 3. Unified Saved Colors & Gradient Presets (Built-in locked + Custom add/remove)
        let mut all_swatches: Vec<Color> = ACCENT_PALETTE.iter().copied().map(Color::hex).collect();
        let builtin_count = all_swatches.len();
        let custom_swatches = sanitize_custom_colors(custom_colors);
        all_swatches.extend(custom_swatches.iter().copied());

        if (custom_swatches.is_empty() || on_remove_color.is_none() || disabled)
            && remove_color_mode
        {
            remove_color_mode = false;
            panel_state.update(cx, |st, _| st.remove_color_mode = false);
        }

        let mut swatch_grid = SwatchGrid::new(
            SharedString::from(format!("{id}-pal")),
            all_swatches,
            display_color,
        )
        .locked_count(builtin_count)
        .show_tooltips(true)
        .locked_tooltip_description("Built-in palette")
        .remove_mode(remove_color_mode)
        .theme(theme.clone())
        .density(density);

        if on_remove_color.is_some() {
            swatch_grid = swatch_grid.tooltip_description("Right-click to remove");
        }

        if let Some(ref emit) = effective_emit {
            let cb = emit.clone();
            let st_sw = panel_state.clone();
            let fill_sw = fill.clone();
            swatch_grid = swatch_grid.on_select(move |swatch, w, cx| {
                w.blur(cx);
                let next_fill = st_sw.update(cx, |st, cx| {
                    let next_f = emit_active_color(swatch.with_alpha(a), st, &fill_sw);
                    cx.notify();
                    next_f
                });
                cb(next_fill, w, cx);
            });
        }

        if !disabled && let Some(rm_cb) = on_remove_color.clone() {
            swatch_grid = swatch_grid.on_remove(move |swatch, w, cx| {
                let norm = normalize_palette_color(swatch);
                if !is_builtin_palette_color(norm) {
                    rm_cb(norm, w, cx);
                }
            });
        }

        let color_title = if fill.is_gradient() {
            "Stop colors"
        } else {
            "Saved colors"
        };
        let mut color_actions = Row::new()
            .gap_small()
            .align_center(true)
            .theme(theme.clone())
            .density(density);

        if let Some(add_cb) = on_add_color {
            let active_opaque = normalize_palette_color(active_color);
            let active_in_builtin = is_builtin_palette_color(active_opaque);
            let active_in_custom = custom_swatches
                .iter()
                .any(|&c| same_palette_color(c, active_opaque));
            let can_add_color = !disabled && !active_in_builtin && !active_in_custom;
            let (add_tip, add_desc) = if active_in_builtin {
                (
                    SharedString::from("In built-in palette"),
                    Some(SharedString::from(format!(
                        "{} is already in the built-in palette",
                        active_opaque.to_hex()
                    ))),
                )
            } else if active_in_custom {
                (
                    SharedString::from("Already in saved colors"),
                    Some(SharedString::from(format!(
                        "{} is already saved",
                        active_opaque.to_hex()
                    ))),
                )
            } else {
                (
                    SharedString::from("Save to palette"),
                    Some(SharedString::from(active_opaque.to_hex())),
                )
            };
            let st_add = panel_state.clone();
            let mut add_btn = Button::icon_square("plus")
                .id(SharedString::from(format!("{id}-add-swatch")))
                .compact()
                .disabled(!can_add_color)
                .tooltip(add_tip)
                .on_click(move |w, cx| {
                    st_add.update(cx, |st, _| st.remove_color_mode = false);
                    add_cb(active_opaque, w, cx);
                })
                .theme(theme.clone())
                .density(density);
            if let Some(desc) = add_desc {
                add_btn = add_btn.tooltip_description(desc);
            }
            color_actions = color_actions.child(add_btn);
        }

        if on_remove_color.is_some() {
            let has_custom = !custom_swatches.is_empty();
            let (del_tip, del_desc) = if !has_custom {
                (
                    "No custom colors",
                    "Built-in colors cannot be deleted. Save a custom color first.",
                )
            } else if remove_color_mode {
                ("Done removing", "Click a custom color to delete it")
            } else {
                (
                    "Remove custom colors",
                    "Toggle delete mode, or right-click a custom color",
                )
            };
            let st_rm = panel_state.clone();
            color_actions = color_actions.child(
                Button::icon_square("trash")
                    .id(SharedString::from(format!("{id}-del-swatch-mode")))
                    .compact()
                    .danger(remove_color_mode)
                    .selected(remove_color_mode)
                    .disabled(disabled || !has_custom)
                    .tooltip(del_tip)
                    .tooltip_description(del_desc)
                    .on_click(move |_, cx| {
                        st_rm.update(cx, |st, cx| {
                            st.remove_color_mode = !st.remove_color_mode;
                            cx.notify();
                        });
                    })
                    .theme(theme.clone())
                    .density(density),
            );
        }

        let colors_hdr = Row::new()
            .fill()
            .justify_between()
            .align_center(true)
            .theme(theme.clone())
            .density(density)
            .child(Text::new(color_title).sm().muted().theme(theme.clone()))
            .child(color_actions);

        let med_pad = px(theme.frame.padding(FrameTier::Medium));
        let large_gap = px(theme.frame.gap(FrameTier::Large));
        let palette_shell = div()
            .w_full()
            .px(med_pad)
            .pb(med_pad)
            .flex()
            .flex_col()
            .gap(large_gap);

        let palette_section = if let Some(active_grad) = fill.as_gradient() {
            let builtin_grads = preset_gradients();
            let custom_grads = sanitize_custom_gradients(custom_gradients);
            if (custom_grads.is_empty() || on_remove_gradient.is_none() || disabled)
                && remove_gradient_mode
            {
                remove_gradient_mode = false;
                panel_state.update(cx, |st, _| st.remove_gradient_mode = false);
            }

            let active_css = active_grad.to_css();
            let active_grad_builtin = is_builtin_gradient(active_grad);
            let active_grad_custom = custom_grads.iter().any(|g| g.to_css() == active_css);
            let mut grad_actions = Row::new()
                .gap_small()
                .align_center(true)
                .theme(theme.clone())
                .density(density);

            if let Some(add_grad_cb) = on_add_gradient {
                let can_add_grad = !disabled && !active_grad_builtin && !active_grad_custom;
                let add_grad_tip = if active_grad_builtin {
                    "In built-in gradients"
                } else if active_grad_custom {
                    "Already in gradient presets"
                } else {
                    "Save gradient preset"
                };
                let grad_to_save = active_grad.clone();
                let st_add_g = panel_state.clone();
                grad_actions = grad_actions.child(
                    Button::icon_square("plus")
                        .id(SharedString::from(format!("{id}-add-grad")))
                        .compact()
                        .disabled(!can_add_grad)
                        .tooltip(add_grad_tip)
                        .on_click(move |w, cx| {
                            st_add_g.update(cx, |st, _| st.remove_gradient_mode = false);
                            add_grad_cb(grad_to_save.clone(), w, cx);
                        })
                        .theme(theme.clone())
                        .density(density),
                );
            }

            if on_remove_gradient.is_some() {
                let has_custom_grads = !custom_grads.is_empty();
                let (del_tip, del_desc) = if !has_custom_grads {
                    (
                        "No custom gradients",
                        "Built-in gradients cannot be deleted. Save a custom gradient first.",
                    )
                } else if remove_gradient_mode {
                    ("Done removing", "Click a custom gradient to delete it")
                } else {
                    (
                        "Remove custom gradients",
                        "Toggle delete mode, or right-click a custom gradient",
                    )
                };
                let st_rm_g = panel_state.clone();
                grad_actions = grad_actions.child(
                    Button::icon_square("trash")
                        .id(SharedString::from(format!("{id}-del-grad-mode")))
                        .compact()
                        .danger(remove_gradient_mode)
                        .selected(remove_gradient_mode)
                        .disabled(disabled || !has_custom_grads)
                        .tooltip(del_tip)
                        .tooltip_description(del_desc)
                        .on_click(move |_, cx| {
                            st_rm_g.update(cx, |st, cx| {
                                st.remove_gradient_mode = !st.remove_gradient_mode;
                                cx.notify();
                            });
                        })
                        .theme(theme.clone())
                        .density(density),
                );
            }

            let presets_hdr = Row::new()
                .fill()
                .justify_between()
                .align_center(true)
                .theme(theme.clone())
                .density(density)
                .child(
                    Text::new("Gradient presets")
                        .sm()
                        .muted()
                        .theme(theme.clone()),
                )
                .child(grad_actions);

            let preset_w = (sizes.swatch * 1.4).round();
            let preset_h = sizes.swatch;
            let remove_grad_active = remove_gradient_mode && on_remove_gradient.is_some();
            let mut preset_row = div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(theme.frame.gap(FrameTier::Medium)));

            let builtin_grad_len = builtin_grads.len();
            let all_gradients = builtin_grads.into_iter().chain(custom_grads);
            for (ix, preset) in all_gradients.enumerate() {
                let is_locked = ix < builtin_grad_len;
                let removable = !is_locked && !disabled && on_remove_gradient.is_some();
                let item_remove_active = remove_grad_active && removable;
                let is_active = !remove_grad_active && preset.to_css() == active_css;
                let preset_id = SharedString::from(format!("{id}-grad-preset-{ix}"));
                let mut chip = div()
                    .id(preset_id)
                    .relative()
                    .w(px(preset_w))
                    .h(px(preset_h))
                    .child(
                        FillPreview::new(preset.clone())
                            .radius(small_r)
                            .checkerboard(true)
                            .bordered(true)
                            .border_color(if item_remove_active {
                                theme.button.danger_fg
                            } else if is_active {
                                theme.text.primary
                            } else {
                                theme.border
                            })
                            .fill_size()
                            .theme(theme.clone())
                            .density(density),
                    );

                if remove_grad_active && is_locked {
                    chip = chip.opacity(0.42);
                }

                if item_remove_active {
                    let badge_side = (preset_h * 0.72).round();
                    chip = chip.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .w(px(badge_side))
                                    .h(px(badge_side))
                                    .rounded_full()
                                    .bg(to_hsla(Color::BLACK.opacity(0.55)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        Icon::new("x")
                                            .size(px((badge_side * 0.7).round()))
                                            .color(Color::WHITE)
                                            .theme(theme.clone()),
                                    ),
                            ),
                    );
                }

                if remove_grad_active {
                    if removable && let Some(ref rm_g) = on_remove_gradient {
                        let rm_left = rm_g.clone();
                        let rm_right = rm_g.clone();
                        let preset_l = preset.clone();
                        let preset_r = preset.clone();
                        chip = chip
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                cx.stop_propagation();
                                if !is_builtin_gradient(&preset_l) {
                                    rm_left(preset_l.clone(), w, cx);
                                }
                            })
                            .on_mouse_down(MouseButton::Right, move |_, w, cx| {
                                cx.stop_propagation();
                                if !is_builtin_gradient(&preset_r) {
                                    rm_right(preset_r.clone(), w, cx);
                                }
                            });
                    } else {
                        chip = chip
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
                    }
                } else {
                    if let Some(ref emit) = effective_emit {
                        let cb = emit.clone();
                        let st_preset = panel_state.clone();
                        let preset_sel = preset.clone();
                        let is_radial_mode = fill.is_radial();
                        let is_conic_mode = fill.is_conic();
                        let is_diamond_mode = fill.is_diamond();
                        let is_freeform_mode = fill.is_freeform();
                        chip = chip.cursor_pointer().on_mouse_down(
                            MouseButton::Left,
                            move |_, w, cx| {
                                cx.stop_propagation();
                                w.blur(cx);
                                let next_fill = st_preset.update(cx, |st, cx| {
                                    st.selected_stop = 0;
                                    let out = if is_radial_mode {
                                        let rad = RadialGradient {
                                            center: st.last_radial.center,
                                            radius: st.last_radial.radius,
                                            spread: st.last_radial.spread,
                                            stops: preset_sel.stops.clone(),
                                        };
                                        st.last_radial = rad.clone();
                                        ColorFill::RadialGradient(rad)
                                    } else if is_conic_mode {
                                        let conic = ConicGradient {
                                            center: st.last_conic.center,
                                            angle: st.last_conic.angle,
                                            spread: st.last_conic.spread,
                                            stops: preset_sel.stops.clone(),
                                        };
                                        st.last_conic = conic.clone();
                                        ColorFill::ConicGradient(conic)
                                    } else if is_diamond_mode {
                                        let dia = DiamondGradient {
                                            center: st.last_diamond.center,
                                            radius: st.last_diamond.radius,
                                            angle: st.last_diamond.angle,
                                            spread: st.last_diamond.spread,
                                            stops: preset_sel.stops.clone(),
                                        };
                                        st.last_diamond = dia.clone();
                                        ColorFill::DiamondGradient(dia)
                                    } else if is_freeform_mode {
                                        let ff = FreeformGradient::from_linear(&preset_sel);
                                        st.last_freeform = ff.clone();
                                        ColorFill::FreeformGradient(ff)
                                    } else {
                                        st.last_gradient = preset_sel.clone();
                                        ColorFill::LinearGradient(preset_sel.clone())
                                    };
                                    cx.notify();
                                    out
                                });
                                cb(next_fill, w, cx);
                            },
                        );
                    }
                    if removable && let Some(ref rm_g) = on_remove_gradient {
                        let rm_right = rm_g.clone();
                        let preset_r = preset.clone();
                        chip = chip.cursor_pointer().on_mouse_down(
                            MouseButton::Right,
                            move |_, w, cx| {
                                cx.stop_propagation();
                                if !is_builtin_gradient(&preset_r) {
                                    rm_right(preset_r.clone(), w, cx);
                                }
                            },
                        );
                    }
                }

                let tip_theme = theme.clone();
                let (tip_title, tip_desc) = if item_remove_active {
                    ("Remove gradient", Some("Click to delete"))
                } else if remove_grad_active && is_locked {
                    ("Built-in gradient", Some("Built-in · cannot be deleted"))
                } else if is_locked {
                    ("Built-in gradient", None)
                } else if on_remove_gradient.is_some() {
                    ("Custom gradient", Some("Right-click to remove"))
                } else {
                    ("Custom gradient", None)
                };
                chip = chip.tooltip(move |_, cx| {
                    let mut tip = Tooltip::new(tip_title)
                        .theme(tip_theme.clone())
                        .density(density);
                    if let Some(d) = tip_desc {
                        tip = tip.description(d);
                    }
                    tip.into_view(cx)
                });
                preset_row = preset_row.child(chip);
            }

            palette_shell
                .child(presets_hdr)
                .child(preset_row)
                .child(Divider::horizontal().theme(theme.clone()))
                .child(colors_hdr)
                .child(swatch_grid)
        } else {
            palette_shell.child(colors_hdr).child(swatch_grid)
        };

        let panel = if floating {
            Frame::floating()
        } else {
            Frame::large()
                .surface(SurfaceKind::Panel)
                .elevation(Elevation::Dock)
        };

        let panel_w = Self::panel_width_for_scale(theme, density, window.scale_factor());
        let mut body = panel
            .width(px(panel_w))
            .theme(theme.clone())
            .density(density);

        if let Some(switcher) = mode_switcher {
            if floating && draggable {
                let st_drag = panel_state.clone();
                let hover_bg = to_hsla(theme.field.hover_bg);
                let mut grip = div()
                    .id(SharedString::from(format!("{id}-drag-handle")))
                    .flex_shrink_0()
                    .w(px(sizes.icon_xs + 6.0))
                    .h(px(sizes.pill))
                    .rounded(small_r)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor(if is_dragging_panel {
                        CursorStyle::ClosedHand
                    } else {
                        CursorStyle::OpenHand
                    })
                    .hover(move |s| s.bg(hover_bg))
                    .child(
                        Icon::new("grip-vertical")
                            .size(px(sizes.icon_xs))
                            .color(theme.text.muted)
                            .theme(theme.clone()),
                    )
                    .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                        cx.stop_propagation();
                        st_drag.update(cx, |st, cx| {
                            st.panel_drag = Some((ev.position, st.drag_offset));
                            cx.notify();
                        });
                        window.refresh();
                    });
                if is_dragging_panel {
                    grip = grip.bg(hover_bg);
                }
                body = body.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(theme.frame.gap(FrameTier::Small)))
                        .child(grip)
                        .child(div().flex_1().min_w_0().child(switcher)),
                );
            } else {
                body = body.child(switcher);
            }
        }
        if let Some(grad_sec) = gradient_section {
            body = body.child(grad_sec);
        }
        body = body
            .child(channel_rows)
            .child(Divider::horizontal().theme(theme.clone()))
            .child(palette_section);

        let panel_drag_tracker = (floating && draggable).then(|| {
            let st_track = panel_state.clone();
            canvas(
                |_, _, _| {},
                move |_, _, window, cx| {
                    let Some((start_pos, start_offset)) = st_track.read(cx).panel_drag else {
                        return;
                    };
                    window.set_window_cursor_style(CursorStyle::ClosedHand);
                    let vp = window.viewport_size();
                    let active = Rc::new(Cell::new(true));

                    let move_active = active.clone();
                    let move_st = st_track.clone();
                    window.on_mouse_event::<MouseMoveEvent>(move |ev, phase, window, cx| {
                        if phase != DispatchPhase::Capture || !move_active.get() {
                            return;
                        }
                        if ev.pressed_button != Some(MouseButton::Left) {
                            move_active.set(false);
                            move_st.update(cx, |st, cx| {
                                st.panel_drag = None;
                                cx.notify();
                            });
                            window.refresh();
                            return;
                        }
                        let dx = ev.position.x - start_pos.x;
                        let dy = ev.position.y - start_pos.y;
                        let next = point(
                            (start_offset.x + dx).clamp(-vp.width, vp.width),
                            (start_offset.y + dy).clamp(-vp.height, vp.height),
                        );
                        move_st.update(cx, |st, cx| {
                            st.drag_offset = next;
                            cx.notify();
                        });
                        window.refresh();
                        cx.stop_propagation();
                    });

                    let up_active = active;
                    let up_st = st_track.clone();
                    window.on_mouse_event::<MouseUpEvent>(move |ev, phase, window, cx| {
                        if phase != DispatchPhase::Capture
                            || ev.button != MouseButton::Left
                            || !up_active.get()
                        {
                            return;
                        }
                        up_active.set(false);
                        up_st.update(cx, |st, cx| {
                            st.panel_drag = None;
                            cx.notify();
                        });
                        window.refresh();
                        cx.stop_propagation();
                    });
                },
            )
            .absolute()
            .size(px(0.0))
        });

        div()
            .relative()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .when(floating, |d| {
                d.on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
            })
            .when(close_on_outside_click, |d| {
                d.when_some(on_close, |d, close| {
                    // Capture-phase outside press. A left press on another activatable
                    // control closes this picker and is delivered to that control.
                    // A press on empty canvas is consumed so it does not also deselect.
                    // The open swatch itself is excluded so its toggle can close the picker.
                    let st_out = panel_state.clone();
                    let trigger_bounds = trigger_bounds.clone();
                    d.on_mouse_down_out(move |ev, w, cx| {
                        // Sampling uses Enter / Esc. An outside press must not close
                        // the popover or fall through to the canvas.
                        let st = st_out.read(cx);
                        if st.eyedropper_active || st.panel_drag.is_some() {
                            cx.stop_propagation();
                            return;
                        }
                        if ev.button == MouseButton::Left
                            && trigger_bounds
                                .as_ref()
                                .and_then(|cell| cell.get())
                                .is_some_and(|bounds| bounds.contains(&ev.position))
                        {
                            return;
                        }
                        stop_outside_press(ev.button, true, w, cx);
                        close(w, cx);
                    })
                })
            })
            .when_some(panel_drag_tracker, |d, tracker| d.child(tracker))
            .child(body)
    }
}

fn eyedropper_alive(st: &ColorPickerPanelState, generation: u64) -> bool {
    st.eyedropper_active && st.eyedropper_generation == generation
}

fn cancel_eyedropper_session(
    cx: &mut App,
    weak: &WeakEntity<ColorPickerPanelState>,
    generation: u64,
) {
    let _ = weak.update(cx, |st, cx| {
        if eyedropper_alive(st, generation) {
            st.cancel_eyedropper();
            cx.notify();
        }
    });
}

fn preview_eyedropper_sample(
    cx: &mut App,
    weak: &WeakEntity<ColorPickerPanelState>,
    generation: u64,
    sample: Option<(u8, u8, u8)>,
) {
    let Some((r, g, b)) = sample else {
        return;
    };
    let _ = weak.update(cx, |st, cx| {
        if !eyedropper_alive(st, generation) {
            return;
        }
        let color = Color::rgb8(r, g, b).with_alpha(st.eyedropper_alpha);
        if st.preview_sampled(color) {
            cx.notify();
        }
    });
}

async fn run_screen_eyedropper(
    async_cx: &mut AsyncWindowContext,
    weak: WeakEntity<ColorPickerPanelState>,
    generation: u64,
    emit: Option<FillCallback>,
    fill: ColorFill,
) {
    let started = Instant::now();

    // Ignore a key that was already down when the session started.
    loop {
        if started.elapsed() > EYEDROPPER_LIMIT {
            let _ = async_cx.update(|_, cx| cancel_eyedropper_session(cx, &weak, generation));
            return;
        }
        let sample = crate::screen_sample::sample_under_cursor();
        let status = async_cx
            .update(|_, cx| {
                preview_eyedropper_sample(cx, &weak, generation, sample);
                weak.update(cx, |st, _| {
                    if !eyedropper_alive(st, generation) {
                        EyeArm::Dead
                    } else if crate::screen_sample::confirm_held()
                        || crate::screen_sample::cancel_held()
                    {
                        EyeArm::Wait
                    } else {
                        EyeArm::Ready
                    }
                })
                .unwrap_or(EyeArm::Dead)
            })
            .unwrap_or(EyeArm::Dead);
        match status {
            EyeArm::Ready => break,
            EyeArm::Dead => return,
            EyeArm::Wait => {}
        }
        async_cx.background_executor().timer(EYEDROPPER_TICK).await;
    }

    loop {
        if started.elapsed() > EYEDROPPER_LIMIT {
            let _ = async_cx.update(|_, cx| cancel_eyedropper_session(cx, &weak, generation));
            return;
        }
        let sample = crate::screen_sample::sample_under_cursor();
        let confirm = crate::screen_sample::confirm_held();
        let cancel = crate::screen_sample::cancel_held();
        let done = async_cx
            .update(|window, cx| {
                if cancel {
                    cancel_eyedropper_session(cx, &weak, generation);
                    return true;
                }
                if confirm {
                    let committed = weak
                        .update(cx, |st, cx| {
                            if !eyedropper_alive(st, generation) {
                                return Some(None);
                            }
                            let color = match sample {
                                Some((r, g, b)) => {
                                    Color::rgb8(r, g, b).with_alpha(st.eyedropper_alpha)
                                }
                                None => st.eyedropper_preview?,
                            };
                            st.eyedropper_active = false;
                            st.eyedropper_preview = None;
                            st.eyedropper_generation = st.eyedropper_generation.wrapping_add(1);
                            let next = st.write_active_color(color, &fill);
                            st.sync_color(color, false, true);
                            cx.notify();
                            Some(Some(next))
                        })
                        .unwrap_or(Some(None));
                    match committed {
                        Some(Some(next)) => {
                            if let Some(ref cb) = emit {
                                cb(next, window, cx);
                            }
                            return true;
                        }
                        Some(None) => return true,
                        // Enter is down, but there is no pixel yet.
                        None => {}
                    }
                } else {
                    preview_eyedropper_sample(cx, &weak, generation, sample);
                }
                weak.update(cx, |st, _| !eyedropper_alive(st, generation))
                    .unwrap_or(true)
            })
            .unwrap_or(true);
        if done {
            return;
        }
        async_cx.background_executor().timer(EYEDROPPER_TICK).await;
    }
}

enum EyeArm {
    Ready,
    Wait,
    Dead,
}

impl RenderOnce for ColorPicker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = theme.control_sizes(density);
        let small_r = px(theme.frame.radius(FrameTier::Small));
        let disabled =
            self.disabled || matches!(self.force_state, Some(InteractionState::Disabled));
        let driven = self.driven || matches!(self.force_state, Some(InteractionState::Driven));
        let forced_hover = matches!(self.force_state, Some(InteractionState::Hover));
        let forced_active = matches!(self.force_state, Some(InteractionState::Active));
        let forced_danger = matches!(self.force_state, Some(InteractionState::Danger));
        let interactive = !disabled && !driven;

        let controlled_open = self.open;
        let open_state = (controlled_open.is_none() && self.force_state.is_none()).then(|| {
            window.use_keyed_state(
                SharedString::from(format!("{}-picker-open", self.id)),
                cx,
                |_, _| false,
            )
        });
        if !interactive
            && let Some(ref st) = open_state
            && *st.read(cx)
        {
            st.update(cx, |open, _| *open = false);
        }
        let is_open = if interactive {
            controlled_open.unwrap_or_else(|| open_state.as_ref().is_some_and(|st| *st.read(cx)))
        } else {
            false
        };

        let color_drop_active = cx.try_global::<ActiveColorDrop>().is_some();
        let drop_on_change = self.on_change.clone();
        let drop_on_fill_change = self.on_fill_change.clone();

        if self.inline_panel {
            let panel = Self::build_panel(
                &self.id,
                self.fill,
                self.allow_gradient,
                self.allow_radial_gradient,
                self.allow_extended_gradients,
                self.selected_index,
                self.on_select_index,
                &self.custom_colors,
                &self.custom_gradients,
                disabled || driven,
                self.on_change,
                self.on_fill_change,
                self.on_add_color,
                self.on_remove_color,
                self.on_add_gradient,
                self.on_remove_gradient,
                self.on_eyedropper,
                self.on_copy,
                None,
                None,
                false,
                false,
                true,
                &theme,
                density,
                window,
                cx,
            );
            if interactive && color_drop_active {
                let drop_accent = to_hsla(theme.accent);
                let drop_bg = to_hsla(theme.accent.with_alpha(0.14));
                return div()
                    .id(SharedString::from(format!("{}-drop-inline", self.id)))
                    .rounded(px(theme.frame.radius(FrameTier::Medium)))
                    .border_1()
                    .border_color(to_hsla(Color::TRANSPARENT))
                    .hover(move |s| s.border_color(drop_accent).bg(drop_bg))
                    .on_mouse_up(MouseButton::Left, move |_, window, cx| {
                        let dropped = cx
                            .try_global::<ActiveColorDrop>()
                            .filter(|d| !d.consumed)
                            .map(|d| d.color);
                        let Some(dropped) = dropped else {
                            return;
                        };
                        cx.global_mut::<ActiveColorDrop>().consumed = true;
                        if let Some(ref cb) = drop_on_fill_change {
                            cb(ColorFill::Solid(dropped), window, cx);
                        } else if let Some(ref cb) = drop_on_change {
                            cb(dropped, window, cx);
                        }
                    })
                    .child(panel)
                    .into_any_element();
            }
            return panel.into_any_element();
        }

        let trigger_h = if self.compact {
            sizes.field_row
        } else {
            sizes.pill
        };
        let swatch_side = if self.compact {
            sizes.icon
        } else {
            sizes.swatch
        };

        let swatch_square = FillPreview::new(self.fill.clone())
            .width(px(swatch_side))
            .height(px(swatch_side))
            .radius(px(theme.frame.radius_min))
            .checkerboard(true)
            .bordered(true)
            .border_color(if (is_open || forced_active) && !self.outline {
                theme.accent
            } else {
                theme.border
            })
            .outline(self.outline)
            .outline_center_bg(theme.field.bg)
            .theme(theme.clone())
            .density(density);

        let tooltip_title = self.tooltip_title.filter(|t| !t.is_empty());
        let tooltip_description = self.tooltip_description.filter(|d| !d.is_empty());
        let swatch_only = !self.show_hex && self.label.is_none() && !driven;
        let hover_border = to_hsla(theme.button.border_hover);
        let has_explicit_width = self.width.is_some();
        let mut trigger = div()
            .id(self.id.clone())
            .relative()
            .flex_shrink_0()
            .h(px(trigger_h))
            .when_some(self.width, |d, w| d.w(w))
            .when(self.width.is_none() && swatch_only, |d| d.w(px(trigger_h)))
            .when(swatch_only, |d| d.justify_center())
            .when(!swatch_only, |d| {
                d.px(px(sizes.inset_x_compact))
                    .gap(px(theme.frame.gap(FrameTier::Small)))
            })
            .flex()
            .flex_row()
            .items_center()
            .rounded(small_r)
            .bg(to_hsla(if forced_hover {
                theme.field.hover_bg
            } else {
                theme.field.bg
            }))
            .border_1()
            .border_color(to_hsla(if driven {
                theme.node.driven_fg.opacity(0.6)
            } else if forced_danger {
                theme.button.danger_fg
            } else if is_open || forced_active {
                theme.accent
            } else if forced_hover {
                theme.button.border_hover
            } else {
                theme.field.border
            }))
            .when(disabled, |d| d.opacity(0.42))
            .when(interactive, |d| {
                let drop_accent = to_hsla(theme.accent);
                let drop_bg = to_hsla(theme.accent.with_alpha(0.14));
                d.cursor_pointer().hover(move |s| {
                    if color_drop_active {
                        s.border_color(drop_accent).bg(drop_bg)
                    } else {
                        s.border_color(hover_border)
                    }
                })
            })
            .child(div().flex_shrink_0().child(swatch_square));

        let trigger_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
        let track_bounds = trigger_bounds.clone();
        let register_press = interactive;
        trigger = trigger.child(
            canvas(
                move |bounds, window, cx| {
                    track_bounds.set(Some(bounds));
                    if register_press {
                        remember_activatable_hitbox(bounds, window, cx);
                    }
                    bounds
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        );

        if self.show_hex {
            let trigger_label = self.fill.trigger_label();
            let readout_text = if self.compact {
                Text::new(trigger_label).sm()
            } else {
                Text::new(trigger_label).md()
            }
            .mono()
            .color(if driven {
                theme.node.driven_fg
            } else if forced_danger {
                theme.button.danger_fg
            } else {
                theme.text.primary
            })
            .theme(theme.clone());

            if has_explicit_width && self.label.is_none() {
                trigger = trigger.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .child(readout_text.truncate()),
                );
            } else {
                let readout_w = Self::readout_slot_width(
                    self.compact,
                    self.allow_gradient || self.fill.is_gradient(),
                    &theme,
                );
                trigger = trigger.child(
                    div()
                        .w(px(readout_w))
                        .flex_shrink_0()
                        .overflow_hidden()
                        .child(readout_text.nowrap()),
                );
            }
        }

        if let Some(lbl) = self.label {
            if has_explicit_width {
                trigger = trigger.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .child(Text::new(lbl).sm().muted().truncate().theme(theme.clone())),
                );
            } else {
                trigger = trigger.child(Text::new(lbl).sm().muted().nowrap().theme(theme.clone()));
            }
        }
        if self.driven {
            trigger = trigger.child(
                div().flex_shrink_0().child(
                    Icon::new("link")
                        .size(px(sizes.icon_xs))
                        .color(theme.node.driven_fg)
                        .theme(theme.clone()),
                ),
            );
        }

        if interactive && (controlled_open.is_none() || self.on_toggle_open.is_some()) {
            let st_toggle = open_state.clone();
            let toggle_cb = self.on_toggle_open.clone();
            trigger = trigger.on_mouse_down(MouseButton::Left, move |_, w, cx| {
                cx.stop_propagation();
                if controlled_open.is_none()
                    && let Some(ref st) = st_toggle
                {
                    st.update(cx, |open, cx| {
                        *open = !*open;
                        cx.notify();
                    });
                }
                if let Some(ref cb) = toggle_cb {
                    cb(w, cx);
                }
            });
        }

        if interactive && color_drop_active {
            trigger = trigger.on_mouse_up(MouseButton::Left, move |_, window, cx| {
                let dropped = cx
                    .try_global::<ActiveColorDrop>()
                    .filter(|d| !d.consumed)
                    .map(|d| d.color);
                let Some(dropped) = dropped else {
                    return;
                };
                cx.global_mut::<ActiveColorDrop>().consumed = true;
                if let Some(ref cb) = drop_on_fill_change {
                    cb(ColorFill::Solid(dropped), window, cx);
                } else if let Some(ref cb) = drop_on_change {
                    cb(dropped, window, cx);
                }
            });
        }

        if !is_open && let Some(tip_title) = tooltip_title {
            let tip_desc = tooltip_description;
            let tip_theme = theme.clone();
            trigger = trigger.tooltip(move |_, cx| {
                let mut t = Tooltip::new(tip_title.clone())
                    .theme(tip_theme.clone())
                    .density(density);
                if let Some(ref d) = tip_desc {
                    t = t.description(d.clone());
                }
                t.into_view(cx)
            });
        }

        let presence = use_presence(
            SharedString::from(format!("{}-cp-presence", self.id)),
            is_open && interactive,
            motion_duration(&theme, MotionDuration::Fast),
            window,
            cx,
        );
        let panel_state = window.use_keyed_state(
            SharedString::from(format!("{}-panel-state", self.id)),
            cx,
            |_, cx| ColorPickerPanelState::new(&self.fill, cx),
        );
        if !presence.is_visible() {
            let needs_reset = {
                let st = panel_state.read(cx);
                st.drag_offset != Point::default() || st.panel_drag.is_some()
            };
            if needs_reset {
                panel_state.update(cx, |st, _| {
                    st.drag_offset = Point::default();
                    st.panel_drag = None;
                });
            }
        }
        if presence.is_visible() {
            let drag_offset = panel_state.read(cx).drag_offset;
            let user_close = self.on_close.or(self.on_toggle_open);
            let close_cb: Option<ActionCallback> = if presence.is_exiting() {
                None
            } else if controlled_open.is_none() {
                let st_close = open_state.clone();
                Some(Rc::new(move |w: &mut Window, cx: &mut App| {
                    if let Some(ref st) = st_close {
                        st.update(cx, |open, cx| {
                            *open = false;
                            cx.notify();
                        });
                    }
                    if let Some(ref cb) = user_close {
                        cb(w, cx);
                    }
                }))
            } else {
                user_close
            };
            let popover_theme = self.panel_theme.as_ref().unwrap_or(&theme);
            let popover = Self::build_panel(
                &self.id,
                self.fill,
                self.allow_gradient,
                self.allow_radial_gradient,
                self.allow_extended_gradients,
                self.selected_index,
                self.on_select_index,
                &self.custom_colors,
                &self.custom_gradients,
                self.disabled || self.driven,
                self.on_change,
                self.on_fill_change,
                self.on_add_color,
                self.on_remove_color,
                self.on_add_gradient,
                self.on_remove_gradient,
                self.on_eyedropper,
                self.on_copy,
                close_cb,
                Some(trigger_bounds.clone()),
                true,
                self.draggable,
                self.close_on_outside_click,
                popover_theme,
                density,
                window,
                cx,
            );
            let popover = with_presence_motion(
                popover,
                SharedString::from(format!("{}-colorpicker-motion", self.id)),
                presence,
                &theme,
                MotionDuration::Base,
                MotionDuration::Fast,
                SlideDirection::Down,
            );
            trigger = trigger.child(
                deferred(
                    anchored()
                        .anchor(Anchor::TopLeft)
                        .offset(point(
                            drag_offset.x,
                            px(trigger_h + theme.frame.medium.padding) + drag_offset.y,
                        ))
                        .snap_to_window_with_margin(px(layout::CHROME_GAP))
                        .child(popover),
                )
                .with_priority(3),
            );
        }

        trigger.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Bounds, point, px, size};
    use gpui_duckx_theme::{Color, Density, FrameRuleInputs, FrameTier, Theme};

    use super::{
        ColorModel, ColorPicker, FillPreview, HsvSliderState, PANEL_BORDER_WIDTH,
        SAVED_SWATCH_COLUMNS, SwatchGrid, is_valid_hex_prefix, sanitize_hex_edit,
        shader_gradient_t, snap_dp, snap_stroke_dp,
    };

    #[test]
    fn hex_field_width_fits_a_full_hex_inside_the_panel() {
        let theme = Theme::duckx_light();
        let desktop = ColorPicker::hex_field_width(&theme, Density::Desktop);
        let touch = ColorPicker::hex_field_width(&theme, Density::Touch);
        assert!(
            (72.0..=120.0).contains(&desktop),
            "desktop hex field {desktop}"
        );
        assert!(touch >= desktop);
        assert!(desktop < ColorPicker::panel_width(&theme, Density::Desktop));
        assert!(touch < ColorPicker::panel_width(&theme, Density::Touch));
    }

    #[test]
    fn panel_width_fits_exactly_11_saved_swatches() {
        let base_theme = Theme::duckx_light();
        let desktop_w = ColorPicker::panel_width(&base_theme, Density::Desktop);
        let touch_w = ColorPicker::panel_width(&base_theme, Density::Touch);
        assert_eq!(desktop_w, 308.0);
        assert_eq!(touch_w, 418.0);

        let mut custom = base_theme.clone();
        custom.set_frame_rules(FrameRuleInputs {
            small_radius: 6.0,
            medium_padding: 6.0,
            large_padding: 10.0,
            radius_min: 2.0,
        });
        let dm = 6.0 - base_theme.frame.padding(FrameTier::Medium);
        let dl = 10.0 - base_theme.frame.padding(FrameTier::Large);
        let expected_delta = (SAVED_SWATCH_COLUMNS as f32 - 1.0) * dm + 2.0 * dm + 2.0 * dl;
        assert_eq!(
            ColorPicker::panel_width(&custom, Density::Desktop),
            desktop_w + expected_delta
        );
        assert_eq!(
            ColorPicker::panel_width(&custom, Density::Touch),
            touch_w + expected_delta
        );
    }

    #[test]
    fn panel_width_for_scale_fits_11_never_12_across_scales_and_frame_rules() {
        let scales = [
            1.0_f32, 1.1, 1.25, 1.3333334, 1.5, 1.75, 2.0, 2.25, 2.5, 3.0,
        ];
        let med_pads = [0.0_f32, 2.0, 4.0, 5.0, 6.0, 8.0];
        let large_pads = [4.0_f32, 8.0, 12.0];

        for density in [Density::Desktop, Density::Touch] {
            let swatch = density.sizes().swatch;
            for &mp in &med_pads {
                for &lp in &large_pads {
                    let mut theme = Theme::duckx_light();
                    theme.set_frame_rules(FrameRuleInputs {
                        small_radius: 6.0,
                        medium_padding: mp,
                        large_padding: lp,
                        radius_min: 2.0,
                    });
                    let base = ColorPicker::panel_width(&theme, density);
                    let gap = theme.frame.gap(FrameTier::Medium);

                    for &s in &scales {
                        let w = ColorPicker::panel_width_for_scale(&theme, density, s);
                        let chrome_dp = 2.0
                            * (snap_dp(lp, s) + snap_stroke_dp(PANEL_BORDER_WIDTH, s))
                            + 2.0 * snap_dp(mp, s);
                        let avail_dp = snap_dp(w, s) - chrome_dp;
                        let need_11_dp = 11.0 * snap_dp(swatch, s) + 10.0 * snap_dp(gap, s);
                        let need_12_dp = 12.0 * snap_dp(swatch, s) + 11.0 * snap_dp(gap, s);

                        assert!(
                            avail_dp >= need_11_dp,
                            "density={density:?} mp={mp} lp={lp} scale={s}: avail_dp={avail_dp} < need_11_dp={need_11_dp}"
                        );
                        assert!(
                            avail_dp < need_12_dp,
                            "density={density:?} mp={mp} lp={lp} scale={s}: avail_dp={avail_dp} >= need_12_dp={need_12_dp}"
                        );
                        if (s - 1.0).abs() < 1e-6
                            || (s - 2.0).abs() < 1e-6
                            || (s - 3.0).abs() < 1e-6
                        {
                            assert_eq!(w, base, "integer scale={s} should match base width");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn fill_preview_outline_defaults_and_ring_width_scaling() {
        let solid = FillPreview::new(Color::WHITE);
        assert!(!solid.outline);
        assert_eq!(solid.outline_width, None);
        assert_eq!(solid.outline_center_bg, None);

        let r16 = FillPreview::new(Color::WHITE)
            .width(px(16.0))
            .height(px(16.0))
            .outline(true);
        assert_eq!(r16.resolved_outline_width(), 3.0);

        let r20 = FillPreview::new(Color::WHITE)
            .width(px(20.0))
            .height(px(20.0))
            .outline(true);
        assert_eq!(r20.resolved_outline_width(), 4.0);

        let r22 = FillPreview::new(Color::WHITE)
            .width(px(22.0))
            .height(px(22.0))
            .outline(true);
        assert_eq!(r22.resolved_outline_width(), 4.0);

        let r32 = FillPreview::new(Color::WHITE)
            .width(px(32.0))
            .height(px(32.0))
            .outline(true);
        assert_eq!(r32.resolved_outline_width(), 6.0);

        // Explicit width clamps to preserve at least a 4px hollow center inside borders
        let clamped = FillPreview::new(Color::WHITE)
            .width(px(16.0))
            .height(px(16.0))
            .outline(true)
            .outline_width(px(12.0));
        assert_eq!(clamped.resolved_outline_width(), 5.0);
    }

    #[test]
    fn color_picker_outline_and_tooltip_defaults_and_builders() {
        let default_solid = ColorPicker::new("a", Color::WHITE);
        let default_fill = ColorPicker::fill("b", Color::WHITE);
        assert!(!default_solid.outline);
        assert!(!default_fill.outline);
        assert_eq!(default_solid.tooltip_title, None);
        assert_eq!(default_solid.tooltip_description, None);
        assert_eq!(default_fill.tooltip_title, None);
        assert_eq!(default_fill.tooltip_description, None);

        let configured = ColorPicker::fill("c", Color::WHITE)
            .outline(true)
            .tooltip("Stroke")
            .tooltip_description("Border color");
        assert!(configured.outline);
        assert_eq!(configured.tooltip_title.as_deref(), Some("Stroke"));
        assert_eq!(
            configured.tooltip_description.as_deref(),
            Some("Border color")
        );
    }

    #[test]
    fn palette_remove_callbacks_default_to_none_and_wire_via_builders() {
        let base = ColorPicker::fill("p", Color::WHITE);
        assert!(base.on_add_color.is_none());
        assert!(base.on_remove_color.is_none());
        assert!(base.on_add_gradient.is_none());
        assert!(base.on_remove_gradient.is_none());

        let wired = base
            .on_add_color(|_, _, _| {})
            .on_remove_color(|_, _, _| {})
            .on_add_gradient(|_, _, _| {})
            .on_remove_gradient(|_, _, _| {});
        assert!(wired.on_add_color.is_some());
        assert!(wired.on_remove_color.is_some());
        assert!(wired.on_add_gradient.is_some());
        assert!(wired.on_remove_gradient.is_some());
    }

    #[test]
    fn swatch_grid_locked_count_defaults_zero_and_sets_via_builder() {
        let grid = SwatchGrid::accent_palette("sg", Color::WHITE);
        assert_eq!(grid.locked_count, 0);
        assert_eq!(grid.locked_tooltip_description, None);
        assert!(!grid.remove_mode);

        let configured = grid
            .locked_count(27)
            .locked_tooltip_description("Built-in palette")
            .remove_mode(true);
        assert_eq!(configured.locked_count, 27);
        assert_eq!(
            configured.locked_tooltip_description.as_deref(),
            Some("Built-in palette")
        );
        assert!(configured.remove_mode);
    }

    #[test]
    fn show_hex_defaults_to_false_and_can_be_toggled() {
        assert!(!ColorPicker::new("a", Color::WHITE).show_hex);
        assert!(!ColorPicker::fill("b", Color::WHITE).show_hex);
        assert!(ColorPicker::new("c", Color::WHITE).show_hex(true).show_hex);
        assert!(
            !ColorPicker::fill("d", Color::WHITE)
                .show_hex(true)
                .show_hex(false)
                .show_hex
        );
    }

    #[test]
    fn width_defaults_to_none_and_can_be_set() {
        assert_eq!(ColorPicker::new("a", Color::WHITE).width, None);
        assert_eq!(ColorPicker::fill("b", Color::WHITE).width, None);
        assert_eq!(
            ColorPicker::new("c", Color::WHITE).width(px(120.0)).width,
            Some(px(120.0))
        );
    }

    #[test]
    fn readout_slot_width_is_fixed_and_scales_with_typography() {
        let mut theme = Theme::duckx_dark();
        let compact_solid = ColorPicker::readout_slot_width(true, false, &theme);
        let std_solid = ColorPicker::readout_slot_width(false, false, &theme);
        let compact_grad = ColorPicker::readout_slot_width(true, true, &theme);
        let std_grad = ColorPicker::readout_slot_width(false, true, &theme);

        assert!(std_solid > compact_solid);
        assert!(compact_grad > compact_solid);
        assert!(std_grad > std_solid);

        theme.typography.sm += 3.0;
        let scaled_compact = ColorPicker::readout_slot_width(true, false, &theme);
        assert!(scaled_compact > compact_solid);
    }

    #[test]
    fn valid_hex_prefixes() {
        assert!(is_valid_hex_prefix(""));
        assert!(is_valid_hex_prefix("#"));
        assert!(is_valid_hex_prefix("#f79"));
        assert!(is_valid_hex_prefix("3b82f6"));
        assert!(is_valid_hex_prefix("#dedede27"));
        assert!(!is_valid_hex_prefix("#123456789"));
        assert!(!is_valid_hex_prefix("#ggg"));
        assert!(!is_valid_hex_prefix("12#34"));
    }

    #[test]
    fn sanitize_typing_and_backspace() {
        assert_eq!(sanitize_hex_edit("#f7995e", ""), Some(String::new()));
        assert_eq!(
            sanitize_hex_edit("#f7995e", "#f7995"),
            Some("#f7995".into())
        );
        assert_eq!(sanitize_hex_edit("#", "#f"), Some("#f".into()));
        assert_eq!(sanitize_hex_edit("#", "##"), None);
        assert_eq!(sanitize_hex_edit("#f7995e", "#f7995eg"), None);
        assert_eq!(sanitize_hex_edit("#dedede27", "#dedede27a"), None);
        assert_eq!(sanitize_hex_edit("", "3"), Some("3".into()));
        assert_eq!(sanitize_hex_edit("3b", "3b8"), Some("3b8".into()));
    }

    #[test]
    fn sanitize_paste_variants() {
        assert_eq!(
            sanitize_hex_edit("#f7995e", "#f7995e#3b82f6"),
            Some("#3b82f6".into())
        );
        assert_eq!(
            sanitize_hex_edit("#f7995e", "#f7995e3b82f6"),
            Some("#3b82f6".into())
        );
        assert_eq!(sanitize_hex_edit("", "  #ff9f43; "), Some("#ff9f43".into()));
        assert_eq!(sanitize_hex_edit("", "ff9f43"), Some("#ff9f43".into()));
        assert_eq!(sanitize_hex_edit("#ff", "#ff00aa"), Some("#ff00aa".into()));
        assert_eq!(sanitize_hex_edit("#f7995e", "#f7995ehello"), None);
        assert_eq!(
            sanitize_hex_edit("#f7995e", "##112233"),
            Some("#112233".into())
        );
    }

    #[test]
    fn hue_clamps_at_360_without_wrapping_to_zero() {
        let mut hsv = HsvSliderState::new(Color::hex(0xff0000));
        let at_end = hsv.set_hue(1.0, 1.0);
        assert_eq!(at_end.to_hex(), "#ff0000");
        hsv.sync(at_end);
        assert!((hsv.hue - 360.0).abs() < 1e-4);

        let overshot = hsv.set_hue(1.5, 1.0);
        hsv.sync(overshot);
        assert!((hsv.hue - 360.0).abs() < 1e-4);

        let undershot = hsv.set_hue(-0.5, 1.0);
        hsv.sync(undershot);
        assert!(hsv.hue.abs() < 1e-4);
    }

    #[test]
    fn sat_and_val_zero_preserve_hue() {
        let mut hsv = HsvSliderState::new(Color::from_hsv(215.0, 0.8, 0.9, 1.0));
        let white = hsv.set_sat(0.0, 1.0);
        hsv.sync(white);
        assert!((hsv.hue - 215.0).abs() < 1e-4);
        assert!(hsv.sat.abs() < 1e-4);

        let moved_hue = hsv.set_hue(0.35, 1.0);
        hsv.sync(moved_hue);
        assert!((hsv.hue - 126.0).abs() < 1e-4);

        let restored = hsv.set_sat(1.0, 1.0);
        hsv.sync(restored);
        assert!((hsv.hue - 126.0).abs() < 1e-4);

        let black = hsv.set_val(0.0, 1.0);
        hsv.sync(black);
        assert!((hsv.hue - 126.0).abs() < 1e-4);
        assert!((hsv.sat - 1.0).abs() < 1e-4);
        assert!(hsv.val.abs() < 1e-4);
    }

    #[test]
    fn external_color_sync_updates_hsv() {
        let mut hsv = HsvSliderState::new(Color::from_hsv(200.0, 0.5, 0.5, 1.0));
        hsv.sync(Color::WHITE);
        assert!((hsv.hue - 200.0).abs() < 1e-4);
        assert!(hsv.sat.abs() < 1e-4);
        assert!((hsv.val - 1.0).abs() < 1e-4);

        hsv.sync(Color::BLACK);
        assert!((hsv.hue - 200.0).abs() < 1e-4);
        assert!(hsv.sat.abs() < 1e-4);
        assert!(hsv.val.abs() < 1e-4);

        let blue = Color::hex(0x3b82f6);
        let (bh, bs, bv) = blue.to_hsv();
        hsv.sync(blue);
        assert!((hsv.hue - bh).abs() < 1e-4);
        assert!((hsv.sat - bs).abs() < 1e-4);
        assert!((hsv.val - bv).abs() < 1e-4);
    }

    #[test]
    fn hsl_and_rgb_edits_round_trip_without_dropping_hue() {
        let source = Color::from_hsl(200.0, 0.65, 0.42, 1.0);
        let mut st = HsvSliderState::new(source);
        st.model = ColorModel::Hsl;
        let kept_s = st.hsl_s;
        let black = st.set_lightness(0.0, 1.0);
        st.sync(black);
        assert!((st.hue - 200.0).abs() < 1e-3);
        assert!(st.hsl_l.abs() < 1e-4);
        assert!((st.hsl_s - kept_s).abs() < 1e-4);

        let restored = st.set_lightness(0.42, 1.0);
        st.sync(restored);
        let (h, s, l) = restored.to_hsl();
        assert!((h - 200.0).abs() < 1.0);
        assert!((s - 0.65).abs() < 0.02);
        assert!((l - 0.42).abs() < 0.02);

        st.model = ColorModel::Rgb;
        let red = st.set_red(1.0, 0.5);
        st.sync(red);
        assert!((st.red - 1.0).abs() < 1e-4);
        assert!((red.a - 0.5).abs() < 1e-4);
        assert_eq!(red.to_rgb8()[0], 255);
    }

    #[test]
    fn shader_gradient_t_is_centered_and_monotonic() {
        let bounds = Bounds::new(point(px(10.0), px(20.0)), size(px(200.0), px(80.0)));
        for angle in [0.0_f32, 45.0, 90.0, 135.0, 180.0, 225.0, 270.0, 315.0] {
            let cx = 10.0 + 100.0;
            let cy = 20.0 + 40.0;
            let center = shader_gradient_t(cx, cy, bounds, angle);
            assert!((center - 0.5).abs() < 1e-4, "angle={angle} center={center}");
        }

        let left = shader_gradient_t(10.0, 60.0, bounds, 90.0);
        let right = shader_gradient_t(210.0, 60.0, bounds, 90.0);
        assert!(left < 0.05, "left={left}");
        assert!(right > 0.95, "right={right}");
    }

    #[test]
    fn open_defaults_to_none_and_panel_theme_sets_override() {
        let uncontrolled = ColorPicker::new("u", Color::WHITE);
        let uncontrolled_fill = ColorPicker::fill("uf", Color::WHITE);
        assert_eq!(uncontrolled.open, None);
        assert_eq!(uncontrolled_fill.open, None);
        assert!(uncontrolled.panel_theme.is_none());

        let controlled_closed = ColorPicker::new("cc", Color::WHITE).open(false);
        let controlled_open = ColorPicker::new("co", Color::WHITE).open(true);
        assert_eq!(controlled_closed.open, Some(false));
        assert_eq!(controlled_open.open, Some(true));

        let with_panel_theme =
            ColorPicker::new("pt", Color::WHITE).panel_theme(Theme::duckx_dark());
        assert!(with_panel_theme.panel_theme.is_some());
    }

    #[test]
    fn ordered_two_stops_sorts_descending_positions_ascending() {
        let hi = gpui_duckx_theme::GradientStop::new(0.8, Color::WHITE);
        let lo = gpui_duckx_theme::GradientStop::new(0.2, Color::BLACK);
        let (first, second) = super::ordered_two_stops(hi, lo);
        assert_eq!(first, lo);
        assert_eq!(second, hi);

        let (already_first, already_second) = super::ordered_two_stops(lo, hi);
        assert_eq!(already_first, lo);
        assert_eq!(already_second, hi);
    }
}
