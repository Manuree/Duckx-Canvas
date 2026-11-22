//! ColorPicker swatch, solid & multi-stop linear gradient editor (with per-stop opacity),
//! and reusable `FillPreview` / `paint_linear_gradient` helpers (DESIGN.md §6.5, §9.1).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    Anchor, App, Background, BorderStyle, Bounds, ClipboardItem, Context, Corners, CursorStyle,
    DragMoveEvent, Edges, ElementId, FocusHandle, IntoElement, MouseButton, ParentElement, Pixels,
    Render, RenderImage, RenderOnce, SharedString, Styled, Window, anchored, canvas, checkerboard,
    deferred, div, linear_color_stop, linear_gradient, point, px, quad, relative,
    transparent_black,
};
use gpui_duckx_theme::{
    ACCENT_PALETTE, Color, ColorFill, Density, Elevation, FrameTier, LinearGradient,
    MAX_GRADIENT_STOPS, MIN_GRADIENT_STOPS, TextSize, Theme, layout, preset_gradients,
};
use image::{Frame as ImageFrame, ImageBuffer, Rgba};
use smallvec::SmallVec;

use crate::button::Button;
use crate::icon::Icon;
use crate::inputs::{SegmentedControl, SegmentedOption, TextInput};
use crate::layout::{Column, Divider, Row};
use crate::panel::{Frame, SurfaceKind};
use crate::text::Text;
use crate::theme_ext::{resolve_theme, to_hsla};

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
pub type CopyCallback = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;
type RatioCallback = Rc<dyn Fn(f32, &mut Window, &mut App)>;

const COPIED_FEEDBACK_DURATION: Duration = Duration::from_millis(1500);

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
        let bg = linear_gradient(
            gradient.angle,
            linear_color_stop(to_hsla(gradient.stops[0].color), gradient.stops[0].position),
            linear_color_stop(to_hsla(gradient.stops[1].color), gradient.stops[1].position),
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
    let _ = window.paint_image(bounds, Corners::all(corner_radius), image, 0, false);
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
}

fn checker_background(theme: &Theme, window: &Window) -> Background {
    checkerboard(
        to_hsla(theme.text.muted.opacity(0.22)),
        5.0 * window.scale_factor(),
    )
}

impl RenderOnce for FillPreview {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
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
                let s0 = g.stops[0];
                let s1 = g.stops.get(1).copied().unwrap_or(s0);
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
        };

        root = root.child(fill_layer);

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
    if raw_next.len() < prev.len() && prev.starts_with(raw_next) {
        return Some(raw_next.to_string());
    }

    // When pasting into a non-selected field, TextInput appends the pasted snippet to `prev`.
    // If the pasted snippet itself parses as a hex color, replace rather than concatenate.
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
    has_custom_gradient: bool,
}

impl ColorPickerPanelState {
    fn new(fill: &ColorFill, cx: &mut Context<Self>) -> Self {
        let initial_color = fill.primary_color();
        let hex = initial_color.to_hex();
        let (last_solid, last_gradient, has_custom_gradient) = match fill {
            ColorFill::Solid(c) => (*c, default_gradient_from_solid(*c), false),
            ColorFill::LinearGradient(g) => (g.stops[0].color, g.clone(), true),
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
            has_custom_gradient,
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
                self.sync_color(*c, is_focused, false);
            }
            ColorFill::LinearGradient(g) => {
                self.last_gradient = g.clone();
                self.has_custom_gradient = true;
                let max_idx = g.stops.len().saturating_sub(1);
                self.selected_stop = self.selected_stop.min(max_idx);
                let stop_changed = self.selected_stop != self.last_selected_stop;
                self.last_selected_stop = self.selected_stop;
                let c = g.stops[self.selected_stop].color;
                self.sync_color(c, is_focused, stop_changed);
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
    on_select: Option<ColorCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl SwatchGrid {
    pub fn new(id: impl Into<ElementId>, colors: Vec<Color>, selected: Color) -> Self {
        Self {
            id: id.into(),
            colors,
            selected,
            on_select: None,
            theme: None,
            density: None,
        }
    }

    pub fn accent_palette(id: impl Into<ElementId>, selected: Color) -> Self {
        let colors = ACCENT_PALETTE.iter().copied().map(Color::hex).collect();
        Self::new(id, colors, selected)
    }

    pub fn on_select(mut self, cb: impl Fn(Color, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(cb));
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
        let sizes = density.sizes();

        let mut grid = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(theme.frame.gap(FrameTier::Medium)));

        for (ix, swatch) in self.colors.into_iter().enumerate() {
            let active = (swatch.r - self.selected.r).abs() < 0.02
                && (swatch.g - self.selected.g).abs() < 0.02
                && (swatch.b - self.selected.b).abs() < 0.02;
            let rim = swatch.mix(Color::BLACK, 0.18);
            let cb = self.on_select.clone();
            let swatch_id: SharedString = format!("{}-{ix}", self.id).into();
            grid = grid.child(
                div()
                    .id(swatch_id)
                    .w(px(sizes.swatch))
                    .h(px(sizes.swatch))
                    .rounded_full()
                    .bg(to_hsla(swatch))
                    .when(active, |d| {
                        d.border_2().border_color(to_hsla(theme.text.primary))
                    })
                    .when(!active, |d| d.border_1().border_color(to_hsla(rim)))
                    .when_some(cb, |d, f| {
                        d.cursor_pointer()
                            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                cx.stop_propagation();
                                f(swatch, w, cx);
                            })
                    }),
            );
        }

        grid
    }
}

/// Swatch trigger + floating popover (or inline panel) supporting Solid colors and
/// multi-stop Linear Gradients (per-stop color + opacity), editable hex input with copy button,
/// transparency toggle, eyedropper slot, presets, and the 27-color saved palette.
#[derive(IntoElement)]
pub struct ColorPicker {
    id: ElementId,
    fill: ColorFill,
    allow_gradient: bool,
    show_hex: bool,
    label: Option<SharedString>,
    open: bool,
    inline_panel: bool,
    compact: bool,
    width: Option<Pixels>,
    disabled: bool,
    driven: bool,
    custom_colors: Vec<Color>,
    custom_gradients: Vec<LinearGradient>,
    on_toggle_open: Option<ActionCallback>,
    on_close: Option<ActionCallback>,
    on_change: Option<ColorCallback>,
    on_fill_change: Option<FillCallback>,
    on_add_color: Option<ColorCallback>,
    on_add_gradient: Option<GradientCallback>,
    on_eyedropper: Option<ActionCallback>,
    on_copy: Option<CopyCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl ColorPicker {
    pub fn new(id: impl Into<ElementId>, color: Color) -> Self {
        Self {
            id: id.into(),
            fill: ColorFill::Solid(color),
            allow_gradient: false,
            show_hex: false,
            label: None,
            open: false,
            inline_panel: false,
            compact: false,
            width: None,
            disabled: false,
            driven: false,
            custom_colors: Vec::new(),
            custom_gradients: Vec::new(),
            on_toggle_open: None,
            on_close: None,
            on_change: None,
            on_fill_change: None,
            on_add_color: None,
            on_add_gradient: None,
            on_eyedropper: None,
            on_copy: None,
            theme: None,
            density: None,
        }
    }

    /// Creates a `ColorPicker` configured for both Solid and LinearGradient fills.
    pub fn fill(id: impl Into<ElementId>, fill: impl Into<ColorFill>) -> Self {
        Self {
            id: id.into(),
            fill: fill.into(),
            allow_gradient: true,
            show_hex: false,
            label: None,
            open: false,
            inline_panel: false,
            compact: false,
            width: None,
            disabled: false,
            driven: false,
            custom_colors: Vec::new(),
            custom_gradients: Vec::new(),
            on_toggle_open: None,
            on_close: None,
            on_change: None,
            on_fill_change: None,
            on_add_color: None,
            on_add_gradient: None,
            on_eyedropper: None,
            on_copy: None,
            theme: None,
            density: None,
        }
    }

    pub fn allow_gradient(mut self, allow: bool) -> Self {
        self.allow_gradient = allow;
        self
    }

    /// Shows the trigger value readout (HEX for solid colors, angle summary for gradients)
    /// next to the swatch. Defaults to `false`.
    pub fn show_hex(mut self, show: bool) -> Self {
        self.show_hex = show;
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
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

    pub fn on_add_gradient(
        mut self,
        cb: impl Fn(LinearGradient, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_add_gradient = Some(Rc::new(cb));
        self
    }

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

    pub fn density(mut self, density: Density) -> Self {
        self.density = Some(density);
        self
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
        let sizes = density.sizes();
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
                    .w(px(32.0))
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
        theme: &Theme,
        density: Density,
        window: &Window,
    ) -> impl IntoElement {
        let sizes = density.sizes();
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
            Button::icon_square("plus")
                .id(SharedString::from(format!("{id}-stop-add")))
                .compact()
                .disabled(!can_add)
                .tooltip("Add stop")
                .on_click(move |w, cx| {
                    if let Some(ref cb) = emit {
                        w.blur();
                        let next = st_ent.update(cx, |st, cx| {
                            let s = st.selected_stop.min(g_clone.stops.len().saturating_sub(1));
                            let (next, new_idx) = g_clone.add_stop_midpoint(s);
                            st.selected_stop = new_idx;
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

        let reverse_btn = {
            let st_ent = panel_state.clone();
            let g_clone = grad.clone();
            let emit = emit_fill.clone();
            Button::icon_square("arrows-left-right")
                .id(SharedString::from(format!("{id}-stop-rev")))
                .compact()
                .disabled(!can_edit)
                .tooltip("Reverse stops")
                .on_click(move |w, cx| {
                    if let Some(ref cb) = emit {
                        w.blur();
                        let next = st_ent.update(cx, |st, cx| {
                            let next = g_clone.reversed();
                            let count = next.stops.len();
                            if count > 0 {
                                st.selected_stop =
                                    (count - 1).saturating_sub(st.selected_stop.min(count - 1));
                            }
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
            Button::icon_square("trash")
                .id(SharedString::from(format!("{id}-stop-del")))
                .compact()
                .danger(true)
                .disabled(!can_remove)
                .tooltip("Remove stop")
                .on_click(move |w, cx| {
                    if let Some(ref cb) = emit {
                        w.blur();
                        let next = st_ent.update(cx, |st, cx| {
                            let s = st.selected_stop.min(g_clone.stops.len().saturating_sub(1));
                            let (next, next_sel) = g_clone.remove_stop(s);
                            st.selected_stop = next_sel;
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

            ramp_track = ramp_track
                .cursor(CursorStyle::PointingHand)
                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    cx.stop_propagation();
                    window.blur();
                    if let Some(b) = cell.get() {
                        let ratio = Self::ratio_for_x(ev.position.x.as_f32(), b);
                        let next = st_down.update(cx, |st, cx| {
                            let (next, new_idx) = g_down.add_stop_at(ratio);
                            st.selected_stop = new_idx;
                            st.last_gradient = next.clone();
                            cx.notify();
                            next
                        });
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
                            let next = st_move.update(cx, |st, cx| {
                                let cur_idx = st
                                    .selected_stop
                                    .min(st.last_gradient.stops.len().saturating_sub(1));
                                let (next, next_idx) = st.last_gradient.move_stop(cur_idx, ratio);
                                st.selected_stop = next_idx;
                                st.last_gradient = next.clone();
                                cx.notify();
                                next
                            });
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
            let handle_id = SharedString::from(format!("{id}-stop-handle-{i}"));
            let mut handle = div()
                .id(handle_id)
                .absolute()
                .left(relative(stop.position))
                .ml(px(-thumb_size * 0.5))
                .w(px(thumb_size))
                .h(px(thumb_size))
                .p(px(2.0))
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
                handle = handle.cursor(CursorStyle::PointingHand).on_mouse_down(
                    MouseButton::Left,
                    move |_, window, cx| {
                        cx.stop_propagation();
                        window.blur();
                        st_select.update(cx, |st, cx| {
                            st.selected_stop = i;
                            cx.notify();
                        });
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
    fn build_panel(
        id: &ElementId,
        fill: ColorFill,
        allow_gradient: bool,
        custom_colors: &[Color],
        custom_gradients: &[LinearGradient],
        disabled: bool,
        on_change: Option<ColorCallback>,
        on_fill_change: Option<FillCallback>,
        on_add_color: Option<ColorCallback>,
        on_add_gradient: Option<GradientCallback>,
        on_eyedropper: Option<ActionCallback>,
        on_copy: Option<CopyCallback>,
        on_close: Option<ActionCallback>,
        floating: bool,
        theme: &Theme,
        density: Density,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let small_r = px(theme.frame.radius(FrameTier::Small));
        let sizes = density.sizes();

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
        panel_state.update(cx, |st, _| st.sync_fill(&fill, is_focused));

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
            )
        };

        let active_color = match &fill {
            ColorFill::Solid(c) => *c,
            ColorFill::LinearGradient(g) => g.stops[selected_stop.min(g.stops.len() - 1)].color,
        };
        let a = active_color.a;

        // Helper that wraps an updated active `Color` back into `ColorFill` (Solid or selected stop).
        let emit_active_color = |color_next: Color,
                                 st: &mut ColorPickerPanelState,
                                 fill_ref: &ColorFill|
         -> ColorFill {
            match fill_ref {
                ColorFill::Solid(_) => {
                    st.last_solid = color_next;
                    ColorFill::Solid(color_next)
                }
                ColorFill::LinearGradient(g) => {
                    let idx = st.selected_stop.min(g.stops.len().saturating_sub(1));
                    let next_g = g.set_stop_color(idx, color_next);
                    st.last_gradient = next_g.clone();
                    ColorFill::LinearGradient(next_g)
                }
            }
        };

        // 0. Mode switcher (Solid / Gradient) when `allow_gradient` is true
        let mode_switcher = if allow_gradient {
            let selected_mode = if fill.is_gradient() { 1 } else { 0 };
            let mut seg = SegmentedControl::new(
                SharedString::from(format!("{id}-mode")),
                vec![
                    SegmentedOption::new("Solid").icon("circle"),
                    SegmentedOption::new("Gradient").icon("blend-mode"),
                ],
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
                seg = seg.on_select(move |ix, w, cx| {
                    let currently_grad = fill_snapshot.is_gradient();
                    if (ix == 1) == currently_grad {
                        return;
                    }
                    w.blur();
                    let next_fill = st_mode.update(cx, |st, cx| {
                        let next_fill = if ix == 1 {
                            let grad = if st.has_custom_gradient {
                                st.last_gradient.clone()
                            } else {
                                default_gradient_from_solid(st.last_solid)
                            };
                            st.has_custom_gradient = true;
                            st.last_gradient = grad.clone();
                            st.selected_stop = st.selected_stop.min(grad.stops.len() - 1);
                            ColorFill::LinearGradient(grad)
                        } else {
                            let solid = match &fill_snapshot {
                                ColorFill::Solid(c) => *c,
                                ColorFill::LinearGradient(g) => {
                                    g.stops[st.selected_stop.min(g.stops.len() - 1)].color
                                }
                            };
                            st.last_solid = solid;
                            ColorFill::Solid(solid)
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

        // 0b. Multi-stop Gradient Editor Section (when in Gradient mode)
        let gradient_section = fill.as_gradient().map(|grad| {
            Self::build_gradient_section(
                id,
                grad,
                selected_stop,
                disabled,
                &panel_state,
                effective_emit.clone(),
                theme,
                density,
                window,
            )
        });

        // 1. Active-color channels. HSV, HSL, and RGB share Hue / Alpha where they apply.
        let model_ix = match model {
            ColorModel::Hsv => 0,
            ColorModel::Hsl => 1,
            ColorModel::Rgb => 2,
        };
        let mut model_row = Row::new()
            .gap_small()
            .align_center(true)
            .theme(theme.clone())
            .density(density);
        for (ix, label) in ["HSV", "HSL", "RGB"].into_iter().enumerate() {
            let st_model = panel_state.clone();
            model_row = model_row.child(
                Button::new(label)
                    .id(SharedString::from(format!("{id}-model-{ix}")))
                    .compact()
                    .ghost()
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
            .width(px(84.0))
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
                    w.blur();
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
                w.blur();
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

        let mut tools = Row::new().gap_small().theme(theme.clone());
        let mut has_tools = false;
        if let Some(ref cb) = effective_emit {
            has_tools = true;
            let toggle_cb = cb.clone();
            let st_toggle = panel_state.clone();
            let fill_toggle = fill.clone();
            let next_a = if a > 0.0 { 0.0 } else { 1.0 };
            tools = tools.child(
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
            );
        }
        if let Some(eye) = on_eyedropper {
            has_tools = true;
            tools = tools.child(
                Button::icon_square("color-picker")
                    .id(SharedString::from(format!("{id}-eye")))
                    .compact()
                    .disabled(disabled)
                    .tooltip("Screen Eyedropper")
                    .on_click(move |w, cx| eye(w, cx))
                    .theme(theme.clone())
                    .density(density),
            );
        }

        let swatch_side = px(sizes.chip);
        model_row = model_row
            .child(
                div().flex_shrink_0().child(
                    FillPreview::new(active_color)
                        .width(swatch_side)
                        .height(swatch_side)
                        .radius(px(theme.frame.radius_min))
                        .checkerboard(true)
                        .bordered(true)
                        .theme(theme.clone())
                        .density(density),
                ),
            )
            .child(hex_input)
            .child(copy_btn);
        if has_tools {
            model_row = model_row.child(tools);
        }

        let channel_rows = Frame::medium()
            .surface(SurfaceKind::Field)
            .bordered(true)
            .fill_width()
            .theme(theme.clone())
            .density(density)
            .child(model_row)
            .child(channel_rows);

        // 3. Presets & Saved Colors
        let mut all_swatches: Vec<Color> = ACCENT_PALETTE.iter().copied().map(Color::hex).collect();
        for &c in custom_colors {
            let dup = all_swatches.iter().any(|x| {
                (x.r - c.r).abs() < 0.02 && (x.g - c.g).abs() < 0.02 && (x.b - c.b).abs() < 0.02
            });
            if !dup {
                all_swatches.push(c);
            }
        }

        let mut swatch_grid = SwatchGrid::new(
            SharedString::from(format!("{id}-pal")),
            all_swatches,
            active_color,
        )
        .theme(theme.clone())
        .density(density);
        if let Some(ref emit) = effective_emit {
            let cb = emit.clone();
            let st_sw = panel_state.clone();
            let fill_sw = fill.clone();
            swatch_grid = swatch_grid.on_select(move |swatch, w, cx| {
                w.blur();
                let next_fill = st_sw.update(cx, |st, cx| {
                    let next_f = emit_active_color(swatch.with_alpha(a), st, &fill_sw);
                    cx.notify();
                    next_f
                });
                cb(next_fill, w, cx);
            });
        }

        let palette_section = if let Some(active_grad) = fill.as_gradient() {
            let mut all_gradients = preset_gradients();
            for g in custom_gradients {
                let css = g.to_css();
                if !all_gradients
                    .iter()
                    .any(|existing| existing.to_css() == css)
                {
                    all_gradients.push(g.clone());
                }
            }

            let mut presets_hdr = Row::new()
                .fill()
                .justify_between()
                .theme(theme.clone())
                .child(
                    Text::new("Gradient presets:")
                        .sm()
                        .muted()
                        .theme(theme.clone()),
                );
            if let Some(add_grad_cb) = on_add_gradient {
                let grad_to_save = active_grad.clone();
                presets_hdr = presets_hdr.child(
                    Button::new("+ Add")
                        .id(SharedString::from(format!("{id}-add-grad")))
                        .compact()
                        .ghost()
                        .disabled(disabled)
                        .on_click(move |w, cx| add_grad_cb(grad_to_save.clone(), w, cx))
                        .theme(theme.clone())
                        .density(density),
                );
            }

            let active_css = active_grad.to_css();
            let preset_w = (sizes.swatch * 1.4).round();
            let preset_h = sizes.swatch;
            let mut preset_row = div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(theme.frame.gap(FrameTier::Medium)));

            for (ix, preset) in all_gradients.into_iter().enumerate() {
                let is_active = preset.to_css() == active_css;
                let preset_id = SharedString::from(format!("{id}-grad-preset-{ix}"));
                let mut item = div().id(preset_id).w(px(preset_w)).h(px(preset_h)).child(
                    FillPreview::new(preset.clone())
                        .radius(small_r)
                        .checkerboard(true)
                        .bordered(true)
                        .border_color(if is_active {
                            theme.text.primary
                        } else {
                            theme.border
                        })
                        .fill_size()
                        .theme(theme.clone())
                        .density(density),
                );
                if let Some(ref emit) = effective_emit {
                    let cb = emit.clone();
                    let st_preset = panel_state.clone();
                    item =
                        item.cursor_pointer()
                            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                cx.stop_propagation();
                                w.blur();
                                st_preset.update(cx, |st, cx| {
                                    st.selected_stop = 0;
                                    st.last_gradient = preset.clone();
                                    cx.notify();
                                });
                                cb(ColorFill::LinearGradient(preset.clone()), w, cx);
                            });
                }
                preset_row = preset_row.child(item);
            }

            Frame::medium()
                .transparent()
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .child(presets_hdr)
                .child(preset_row)
                .child(Text::new("Stop colors:").sm().muted().theme(theme.clone()))
                .child(swatch_grid)
        } else {
            let mut saved_hdr = Row::new()
                .fill()
                .justify_between()
                .theme(theme.clone())
                .child(Text::new("Saved colors:").sm().muted().theme(theme.clone()));

            if let Some(add_cb) = on_add_color {
                saved_hdr = saved_hdr.child(
                    Button::new("+ Add")
                        .id(SharedString::from(format!("{id}-add-swatch")))
                        .compact()
                        .ghost()
                        .disabled(disabled)
                        .on_click(move |w, cx| add_cb(active_color.with_alpha(1.0), w, cx))
                        .theme(theme.clone())
                        .density(density),
                );
            }

            Frame::medium()
                .transparent()
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .child(saved_hdr)
                .child(swatch_grid)
        };

        let panel = if floating {
            Frame::floating()
        } else {
            Frame::large()
                .surface(SurfaceKind::Panel)
                .elevation(Elevation::Dock)
        };

        let mut body = panel.width(px(304.0)).theme(theme.clone()).density(density);
        if let Some(switcher) = mode_switcher {
            body = body.child(switcher);
        }
        if let Some(grad_sec) = gradient_section {
            body = body.child(grad_sec);
        }
        body = body
            .child(channel_rows)
            .child(Divider::horizontal().theme(theme.clone()))
            .child(palette_section);

        div()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when_some(on_close, |d, close| {
                d.on_mouse_down_out(move |_, w, cx| close(w, cx))
            })
            .child(body)
    }
}

impl RenderOnce for ColorPicker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = density.sizes();
        let small_r = px(theme.frame.radius(FrameTier::Small));
        let interactive = !self.disabled && !self.driven;

        if self.inline_panel {
            return Self::build_panel(
                &self.id,
                self.fill,
                self.allow_gradient,
                &self.custom_colors,
                &self.custom_gradients,
                self.disabled || self.driven,
                self.on_change,
                self.on_fill_change,
                self.on_add_color,
                self.on_add_gradient,
                self.on_eyedropper,
                self.on_copy,
                None,
                false,
                &theme,
                density,
                window,
                cx,
            )
            .into_any_element();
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
            .border_color(if self.open {
                theme.accent
            } else {
                theme.border
            })
            .theme(theme.clone())
            .density(density);

        let swatch_only = !self.show_hex && self.label.is_none() && !self.driven;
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
            .bg(to_hsla(theme.field.bg))
            .border_1()
            .border_color(to_hsla(if self.driven {
                theme.node.driven_fg.opacity(0.6)
            } else if self.open {
                theme.accent
            } else {
                theme.field.border
            }))
            .when(self.disabled, |d| d.opacity(0.42))
            .when(interactive, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.border_color(hover_border))
            })
            .child(div().flex_shrink_0().child(swatch_square));

        if self.show_hex {
            let trigger_label = self.fill.trigger_label();
            let readout_text = if self.compact {
                Text::new(trigger_label).sm()
            } else {
                Text::new(trigger_label).md()
            }
            .mono()
            .color(if self.driven {
                theme.node.driven_fg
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

        if interactive && let Some(cb) = self.on_toggle_open.clone() {
            trigger = trigger.on_mouse_down(MouseButton::Left, move |_, w, cx| {
                cx.stop_propagation();
                cb(w, cx);
            });
        }

        if self.open && interactive {
            let close_cb = self.on_close.or(self.on_toggle_open);
            let popover = Self::build_panel(
                &self.id,
                self.fill,
                self.allow_gradient,
                &self.custom_colors,
                &self.custom_gradients,
                self.disabled || self.driven,
                self.on_change,
                self.on_fill_change,
                self.on_add_color,
                self.on_add_gradient,
                self.on_eyedropper,
                self.on_copy,
                close_cb,
                true,
                &theme,
                density,
                window,
                cx,
            );
            trigger = trigger.child(
                deferred(
                    anchored()
                        .anchor(Anchor::TopLeft)
                        .offset(point(px(0.0), px(trigger_h + theme.frame.medium.padding)))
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
    use gpui_duckx_theme::{Color, Theme};

    use super::{
        ColorModel, ColorPicker, HsvSliderState, is_valid_hex_prefix, sanitize_hex_edit,
        shader_gradient_t,
    };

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
}
