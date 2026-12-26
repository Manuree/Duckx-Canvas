//! Click-through scroll edge gradient fade overlay (`ScrollEdgeFade`).
//!
//! Mounts inside a `.relative()` parent container beside a scrollable child bound to
//! the same [`ScrollHandle`], fading edges dynamically where more content remains.

use gpui::{
    App, BorderStyle, Bounds, Corners, Edges, IntoElement, PaintQuad, Pixels, RenderOnce,
    ScrollHandle, Styled, Window, canvas, fill, linear_color_stop, linear_gradient, point, px,
    size,
};
use gpui_duckx_theme::{Color, Density, FrameTier, Theme};

use crate::panel::SurfaceKind;
use crate::scrollbar::ScrollbarAxis;
use crate::theme_ext::{resolve_theme, to_hsla};

const DEFAULT_RAMP_PX: f32 = 16.0;
const STRENGTH_EPSILON: f32 = 0.005;
const TRANSLUCENT_ALPHA_THRESHOLD: f32 = 0.99;
const TRANSLUCENT_CUE_MIN_PX: f32 = 6.0;
const TRANSLUCENT_CUE_MAX_PX: f32 = 12.0;

/// Returns `true` when `color` is translucent (alpha `< 0.99`).
pub fn is_translucent_color(color: Color) -> bool {
    color.a.is_finite() && color.a < TRANSLUCENT_ALPHA_THRESHOLD
}

/// Returns `true` when the resolved surface background color for `surface` is translucent.
pub fn is_translucent_surface(theme: &Theme, surface: SurfaceKind) -> bool {
    is_translucent_color(surface_fade_color(theme, surface))
}

/// Returns `(start_strength, end_strength)` in `0.0..=1.0`, ramping smoothly
/// across `ramp_px` of scroll travel on each side where more content remains.
pub fn scroll_edge_fade_strengths(offset: f32, max_offset: f32, ramp_px: f32) -> (f32, f32) {
    if !offset.is_finite() || !max_offset.is_finite() || max_offset <= 0.5 {
        return (0.0, 0.0);
    }
    let ramp = if ramp_px.is_finite() {
        ramp_px.max(1.0)
    } else {
        DEFAULT_RAMP_PX
    };
    let start = ((-offset).max(0.0) / ramp).clamp(0.0, 1.0);
    let end = ((max_offset + offset).max(0.0) / ramp).clamp(0.0, 1.0);
    (start, end)
}

fn compute_fade_extent(axis_len: f32, explicit: Option<Pixels>) -> f32 {
    if !axis_len.is_finite() || axis_len <= 2.0 {
        return 0.0;
    }
    let raw = match explicit {
        Some(px_val) => {
            let v = px_val.as_f32();
            if v.is_finite() { v.max(0.0) } else { 0.0 }
        }
        None => (axis_len * 0.24).clamp(16.0, 34.0),
    };
    raw.min(axis_len * 0.5)
}

fn compute_translucent_cue_extent(axis_len: f32, explicit: Option<Pixels>) -> f32 {
    if !axis_len.is_finite() || axis_len <= 2.0 {
        return 0.0;
    }
    let raw = match explicit {
        Some(px_val) => {
            let v = px_val.as_f32();
            if v.is_finite() {
                v.clamp(0.0, TRANSLUCENT_CUE_MAX_PX)
            } else {
                0.0
            }
        }
        None => (axis_len * 0.10).clamp(TRANSLUCENT_CUE_MIN_PX, TRANSLUCENT_CUE_MAX_PX),
    };
    raw.min(axis_len * 0.25)
}

fn surface_fade_color(theme: &Theme, surface: SurfaceKind) -> Color {
    match surface {
        SurfaceKind::Panel => theme.panel_surface_with_blur_fallback(),
        SurfaceKind::Floating => theme.floating_surface_with_blur_fallback(),
        SurfaceKind::Modal => theme.modal_surface(),
        SurfaceKind::Toolbar => theme.toolbar_bg,
        SurfaceKind::Snackbar => theme.snackbar_bg,
        SurfaceKind::Field => theme.field.bg,
        SurfaceKind::Transparent => theme.canvas.bg,
    }
}

/// Computes content-only opacity for an item spanning `[item_start, item_end]`
/// relative to a viewport of length `viewport_len` (origin `0.0`).
///
/// Items fully inside the viewport stay at `1.0` so they never read as disabled;
/// only items crossing an overflowing edge fade out smoothly.
pub fn scroll_edge_item_opacity(
    item_start: f32,
    item_end: f32,
    viewport_len: f32,
    start_strength: f32,
    end_strength: f32,
) -> f32 {
    if !item_start.is_finite()
        || !item_end.is_finite()
        || !viewport_len.is_finite()
        || !start_strength.is_finite()
        || !end_strength.is_finite()
        || viewport_len <= 2.0
    {
        return 1.0;
    }
    let item_len = item_end - item_start;
    if item_len <= 0.0 || item_len >= viewport_len * 0.75 {
        return 1.0;
    }
    if item_end <= 0.0 || item_start >= viewport_len {
        return 0.0;
    }
    let soft_margin = (item_len * 0.15).clamp(2.0, 6.0);
    let start_factor = if start_strength > STRENGTH_EPSILON && item_start < soft_margin {
        let clip_t = ((soft_margin - item_start) / (item_len + soft_margin)).clamp(0.0, 1.0);
        1.0 - clip_t * 0.92 * start_strength.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let end_factor = if end_strength > STRENGTH_EPSILON && item_end > viewport_len - soft_margin {
        let clip_t =
            ((item_end - (viewport_len - soft_margin)) / (item_len + soft_margin)).clamp(0.0, 1.0);
        1.0 - clip_t * 0.92 * end_strength.clamp(0.0, 1.0)
    } else {
        1.0
    };
    (start_factor * end_factor).clamp(0.08, 1.0)
}

/// Zero-allocation snapshot used by structured lists and grids on translucent
/// surfaces to fade items crossing an overflowing scroll edge without painting
/// surface tint over glass.
#[derive(Clone, Copy, Debug)]
pub struct ScrollEdgeOpacity {
    active: bool,
    horizontal: bool,
    viewport_start: f32,
    viewport_len: f32,
    offset: f32,
    start_strength: f32,
    end_strength: f32,
}

impl ScrollEdgeOpacity {
    /// Returns an inactive snapshot whose opacity methods always return `1.0`.
    pub fn inactive() -> Self {
        Self {
            active: false,
            horizontal: false,
            viewport_start: 0.0,
            viewport_len: 0.0,
            offset: 0.0,
            start_strength: 0.0,
            end_strength: 0.0,
        }
    }

    pub fn vertical(handle: &ScrollHandle, theme: &Theme, surface: SurfaceKind) -> Self {
        Self::new_axis(handle, surface_fade_color(theme, surface), false)
    }

    pub fn horizontal(handle: &ScrollHandle, theme: &Theme, surface: SurfaceKind) -> Self {
        Self::new_axis(handle, surface_fade_color(theme, surface), true)
    }

    pub fn vertical_with_color(handle: &ScrollHandle, color: Color) -> Self {
        Self::new_axis(handle, color, false)
    }

    pub fn horizontal_with_color(handle: &ScrollHandle, color: Color) -> Self {
        Self::new_axis(handle, color, true)
    }

    fn new_axis(handle: &ScrollHandle, color: Color, horizontal: bool) -> Self {
        if !is_translucent_color(color) {
            return Self::inactive();
        }
        let bounds = handle.bounds();
        let offset = handle.offset();
        let max_offset = handle.max_offset();
        let (viewport_start, viewport_len, axis_offset, axis_max) = if horizontal {
            (
                bounds.left().as_f32(),
                bounds.size.width.as_f32(),
                offset.x.as_f32(),
                max_offset.x.as_f32(),
            )
        } else {
            (
                bounds.top().as_f32(),
                bounds.size.height.as_f32(),
                offset.y.as_f32(),
                max_offset.y.as_f32(),
            )
        };
        if !viewport_len.is_finite() || viewport_len <= 2.0 {
            return Self::inactive();
        }
        let (start_strength, end_strength) =
            scroll_edge_fade_strengths(axis_offset, axis_max, DEFAULT_RAMP_PX);
        if start_strength <= STRENGTH_EPSILON && end_strength <= STRENGTH_EPSILON {
            return Self::inactive();
        }
        Self {
            active: true,
            horizontal,
            viewport_start,
            viewport_len,
            offset: axis_offset,
            start_strength,
            end_strength,
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn item_opacity(&self, handle: &ScrollHandle, child_index: usize) -> f32 {
        if !self.active {
            return 1.0;
        }
        let Some(child) = handle.bounds_for_item(child_index) else {
            return 1.0;
        };
        let (start, end) = if self.horizontal {
            (
                child.left().as_f32() + self.offset - self.viewport_start,
                child.right().as_f32() + self.offset - self.viewport_start,
            )
        } else {
            (
                child.top().as_f32() + self.offset - self.viewport_start,
                child.bottom().as_f32() + self.offset - self.viewport_start,
            )
        };
        scroll_edge_item_opacity(
            start,
            end,
            self.viewport_len,
            self.start_strength,
            self.end_strength,
        )
    }

    pub fn content_span_opacity(&self, content_start: f32, content_end: f32) -> f32 {
        if !self.active {
            return 1.0;
        }
        scroll_edge_item_opacity(
            content_start + self.offset,
            content_end + self.offset,
            self.viewport_len,
            self.start_strength,
            self.end_strength,
        )
    }
}

fn edge_corners(angle: f32, radius: Pixels) -> Corners<Pixels> {
    let zero = px(0.0);
    match angle as i32 {
        180 => Corners {
            top_left: radius,
            top_right: radius,
            bottom_right: zero,
            bottom_left: zero,
        },
        0 => Corners {
            top_left: zero,
            top_right: zero,
            bottom_right: radius,
            bottom_left: radius,
        },
        90 => Corners {
            top_left: radius,
            top_right: zero,
            bottom_right: zero,
            bottom_left: radius,
        },
        270 => Corners {
            top_left: zero,
            top_right: radius,
            bottom_right: radius,
            bottom_left: zero,
        },
        _ => Corners::default(),
    }
}

fn edge_border_widths(angle: f32, width: Pixels) -> Edges<Pixels> {
    let zero = px(0.0);
    match angle as i32 {
        180 => Edges {
            top: width,
            right: zero,
            bottom: zero,
            left: zero,
        },
        0 => Edges {
            top: zero,
            right: zero,
            bottom: width,
            left: zero,
        },
        90 => Edges {
            top: zero,
            right: zero,
            bottom: zero,
            left: width,
        },
        270 => Edges {
            top: zero,
            right: width,
            bottom: zero,
            left: zero,
        },
        _ => Edges::default(),
    }
}

fn rounded_band_metrics(extent: f32, axis_len: f32, cross_len: f32, radius: f32) -> (f32, f32, f32) {
    if !extent.is_finite() || extent <= 0.0 || !axis_len.is_finite() || axis_len <= 0.0 {
        return (0.0, 1.0, 0.0);
    }
    let r = if radius.is_finite() {
        radius.max(0.0)
    } else {
        0.0
    }
    .min(cross_len.max(0.0) * 0.5)
    .min(axis_len * 0.5);
    let band = extent.max(r * 2.0).min(axis_len);
    let stop_end = if band > 0.0 {
        (extent / band).clamp(0.0, 1.0)
    } else {
        1.0
    };
    (band, stop_end, r)
}

fn edge_band_bounds(container: Bounds<Pixels>, angle: f32, band: f32) -> Bounds<Pixels> {
    match angle as i32 {
        180 => Bounds::new(container.origin, size(container.size.width, px(band))),
        0 => Bounds::new(
            point(container.origin.x, container.bottom() - px(band)),
            size(container.size.width, px(band)),
        ),
        90 => Bounds::new(container.origin, size(px(band), container.size.height)),
        270 => Bounds::new(
            point(container.right() - px(band), container.origin.y),
            size(px(band), container.size.height),
        ),
        _ => container,
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_translucent_edge_cue(
    window: &mut Window,
    container: Bounds<Pixels>,
    angle: f32,
    extent: f32,
    radius: f32,
    border_color: Color,
    is_dark: bool,
    strength: f32,
) {
    if strength <= STRENGTH_EPSILON
        || extent <= 0.0
        || container.size.width <= px(0.0)
        || container.size.height <= px(0.0)
    {
        return;
    }
    let (axis_len, cross_len) = match angle as i32 {
        180 | 0 => (
            container.size.height.as_f32(),
            container.size.width.as_f32(),
        ),
        90 | 270 => (
            container.size.width.as_f32(),
            container.size.height.as_f32(),
        ),
        _ => (0.0, 0.0),
    };
    let (band, stop_end, eff_r) = rounded_band_metrics(extent, axis_len, cross_len, radius);
    if band <= 0.0 {
        return;
    }
    let band_bounds = edge_band_bounds(container, angle, band);
    let shadow_alpha = if is_dark { 0.16 } else { 0.055 } * strength;
    let hairline_alpha = if is_dark { 0.50 } else { 0.38 } * strength;
    let recess = linear_gradient(
        angle,
        linear_color_stop(to_hsla(Color::BLACK.with_alpha(shadow_alpha)), 0.0),
        linear_color_stop(to_hsla(Color::BLACK.with_alpha(0.0)), stop_end),
    );
    window.paint_quad(PaintQuad {
        bounds: band_bounds,
        corner_radii: edge_corners(angle, px(eff_r)),
        background: recess,
        border_widths: edge_border_widths(angle, px(1.0)),
        border_color: to_hsla(border_color.opacity(hairline_alpha)),
        border_style: BorderStyle::Solid,
    });
}

fn paint_edge_fade(
    window: &mut Window,
    container: Bounds<Pixels>,
    angle: f32,
    extent: f32,
    radius: f32,
    base: Color,
    strength: f32,
) {
    if strength <= STRENGTH_EPSILON
        || extent <= 0.0
        || container.size.width <= px(0.0)
        || container.size.height <= px(0.0)
    {
        return;
    }
    let (axis_len, cross_len) = match angle as i32 {
        180 | 0 => (
            container.size.height.as_f32(),
            container.size.width.as_f32(),
        ),
        90 | 270 => (
            container.size.width.as_f32(),
            container.size.height.as_f32(),
        ),
        _ => (0.0, 0.0),
    };
    let (soft_band, soft_stop, soft_r) = rounded_band_metrics(extent, axis_len, cross_len, radius);
    if soft_band <= 0.0 {
        return;
    }
    // Two-layer soft ease-out fade so content melts smoothly into the surface.
    let soft = linear_gradient(
        angle,
        linear_color_stop(to_hsla(base.with_alpha(0.85 * strength)), 0.0),
        linear_color_stop(to_hsla(base.with_alpha(0.0)), soft_stop),
    );
    window.paint_quad(
        fill(edge_band_bounds(container, angle, soft_band), soft)
            .corner_radii(edge_corners(angle, px(soft_r))),
    );

    let (core_band, core_stop, core_r) =
        rounded_band_metrics(extent * 0.45, axis_len, cross_len, radius);
    if core_band <= 0.0 {
        return;
    }
    let core = linear_gradient(
        angle,
        linear_color_stop(to_hsla(base.with_alpha(0.65 * strength)), 0.0),
        linear_color_stop(to_hsla(base.with_alpha(0.0)), core_stop),
    );
    window.paint_quad(
        fill(edge_band_bounds(container, angle, core_band), core)
            .corner_radii(edge_corners(angle, px(core_r))),
    );
}

/// Click-through gradient edge fade bound to a [`ScrollHandle`] inside a `.relative()` container.
#[derive(IntoElement)]
pub struct ScrollEdgeFade {
    scroll_handle: ScrollHandle,
    axis: ScrollbarAxis,
    surface: SurfaceKind,
    color: Option<Color>,
    fade_size: Option<Pixels>,
    corner_radius: Option<Pixels>,
    frame_tier: FrameTier,
    ramp: Pixels,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl ScrollEdgeFade {
    pub fn vertical(handle: &ScrollHandle) -> Self {
        Self {
            scroll_handle: handle.clone(),
            axis: ScrollbarAxis::Vertical,
            surface: SurfaceKind::Panel,
            color: None,
            fade_size: None,
            corner_radius: None,
            frame_tier: FrameTier::Small,
            ramp: px(DEFAULT_RAMP_PX),
            theme: None,
            density: None,
        }
    }

    pub fn horizontal(handle: &ScrollHandle) -> Self {
        Self {
            axis: ScrollbarAxis::Horizontal,
            ..Self::vertical(handle)
        }
    }

    pub fn both(handle: &ScrollHandle) -> Self {
        Self {
            axis: ScrollbarAxis::Both,
            ..Self::vertical(handle)
        }
    }

    pub fn axis(mut self, axis: ScrollbarAxis) -> Self {
        self.axis = axis;
        self
    }

    pub fn surface(mut self, surface: SurfaceKind) -> Self {
        self.surface = surface;
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    pub fn fade_size(mut self, size: Pixels) -> Self {
        self.fade_size = Some(size);
        self
    }

    pub fn corner_radius(mut self, radius: Pixels) -> Self {
        self.corner_radius = Some(radius);
        self
    }

    pub fn frame_tier(mut self, tier: FrameTier) -> Self {
        self.frame_tier = tier;
        self
    }

    pub fn ramp(mut self, ramp: Pixels) -> Self {
        self.ramp = ramp;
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

impl RenderOnce for ScrollEdgeFade {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, _) = resolve_theme(cx, self.theme, self.density);
        let base_color = self
            .color
            .unwrap_or_else(|| surface_fade_color(&theme, self.surface));
        let translucent = is_translucent_color(base_color);
        let cue_border = theme.border;
        let is_dark = theme.appearance.is_dark();
        let corner_r = self
            .corner_radius
            .map(|r| r.as_f32())
            .unwrap_or_else(|| theme.frame.radius(self.frame_tier));
        let handle = self.scroll_handle;
        let axis = self.axis;
        let explicit_size = self.fade_size;
        let ramp_px = self.ramp.as_f32();

        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let max_offset = handle.max_offset();
                let offset = handle.offset();

                if matches!(axis, ScrollbarAxis::Vertical | ScrollbarAxis::Both) {
                    let (top_strength, bottom_strength) = scroll_edge_fade_strengths(
                        offset.y.as_f32(),
                        max_offset.y.as_f32(),
                        ramp_px,
                    );
                    let fade_h = if translucent {
                        compute_translucent_cue_extent(bounds.size.height.as_f32(), explicit_size)
                    } else {
                        compute_fade_extent(bounds.size.height.as_f32(), explicit_size)
                    };
                    if fade_h > 0.0 {
                        if translucent {
                            paint_translucent_edge_cue(
                                window,
                                bounds,
                                180.0,
                                fade_h,
                                corner_r,
                                cue_border,
                                is_dark,
                                top_strength,
                            );
                            paint_translucent_edge_cue(
                                window,
                                bounds,
                                0.0,
                                fade_h,
                                corner_r,
                                cue_border,
                                is_dark,
                                bottom_strength,
                            );
                        } else {
                            paint_edge_fade(
                                window,
                                bounds,
                                180.0,
                                fade_h,
                                corner_r,
                                base_color,
                                top_strength,
                            );
                            paint_edge_fade(
                                window,
                                bounds,
                                0.0,
                                fade_h,
                                corner_r,
                                base_color,
                                bottom_strength,
                            );
                        }
                    }
                }

                if matches!(axis, ScrollbarAxis::Horizontal | ScrollbarAxis::Both) {
                    let (left_strength, right_strength) = scroll_edge_fade_strengths(
                        offset.x.as_f32(),
                        max_offset.x.as_f32(),
                        ramp_px,
                    );
                    let fade_w = if translucent {
                        compute_translucent_cue_extent(bounds.size.width.as_f32(), explicit_size)
                    } else {
                        compute_fade_extent(bounds.size.width.as_f32(), explicit_size)
                    };
                    if fade_w > 0.0 {
                        if translucent {
                            paint_translucent_edge_cue(
                                window,
                                bounds,
                                90.0,
                                fade_w,
                                corner_r,
                                cue_border,
                                is_dark,
                                left_strength,
                            );
                            paint_translucent_edge_cue(
                                window,
                                bounds,
                                270.0,
                                fade_w,
                                corner_r,
                                cue_border,
                                is_dark,
                                right_strength,
                            );
                        } else {
                            paint_edge_fade(
                                window,
                                bounds,
                                90.0,
                                fade_w,
                                corner_r,
                                base_color,
                                left_strength,
                            );
                            paint_edge_fade(
                                window,
                                bounds,
                                270.0,
                                fade_w,
                                corner_r,
                                base_color,
                                right_strength,
                            );
                        }
                    }
                }
            },
        )
        .absolute()
        .inset_0()
    }
}

#[cfg(test)]
mod tests {
    use gpui::px;
    use gpui_duckx_theme::{Color, Theme};

    use crate::panel::SurfaceKind;

    use super::{
        compute_fade_extent, compute_translucent_cue_extent, edge_border_widths, edge_corners,
        is_translucent_color, is_translucent_surface, rounded_band_metrics,
        scroll_edge_fade_strengths, scroll_edge_item_opacity,
    };

    #[test]
    fn scroll_edge_fade_strengths_tracks_overflow_and_ramp() {
        assert_eq!(scroll_edge_fade_strengths(0.0, 0.0, 16.0), (0.0, 0.0));
        assert_eq!(scroll_edge_fade_strengths(0.0, 0.5, 16.0), (0.0, 0.0));
        assert_eq!(scroll_edge_fade_strengths(0.0, 100.0, 16.0), (0.0, 1.0));
        assert_eq!(scroll_edge_fade_strengths(-100.0, 100.0, 16.0), (1.0, 0.0));
        assert_eq!(scroll_edge_fade_strengths(-50.0, 100.0, 16.0), (1.0, 1.0));
        assert_eq!(scroll_edge_fade_strengths(-8.0, 100.0, 16.0), (0.5, 1.0));
        assert_eq!(
            scroll_edge_fade_strengths(f32::NAN, 100.0, 16.0),
            (0.0, 0.0)
        );
        assert_eq!(
            scroll_edge_fade_strengths(0.0, f32::INFINITY, 16.0),
            (0.0, 0.0)
        );
    }

    #[test]
    fn compute_fade_extent_clamps_adaptively_and_caps_at_half_axis() {
        assert_eq!(compute_fade_extent(0.0, None), 0.0);
        assert_eq!(compute_fade_extent(2.0, None), 0.0);
        assert_eq!(compute_fade_extent(20.0, None), 10.0);
        assert_eq!(compute_fade_extent(50.0, None), 16.0);
        assert_eq!(compute_fade_extent(200.0, None), 34.0);
        assert_eq!(compute_fade_extent(30.0, Some(px(24.0))), 15.0);
        assert_eq!(compute_fade_extent(100.0, Some(px(20.0))), 20.0);
    }

    #[test]
    fn translucent_detection_checks_alpha_threshold() {
        assert!(is_translucent_color(Color::WHITE.with_alpha(0.75)));
        assert!(is_translucent_color(Color::WHITE.with_alpha(0.989)));
        assert!(!is_translucent_color(Color::WHITE.with_alpha(0.99)));
        assert!(!is_translucent_color(Color::WHITE));
        assert!(!is_translucent_color(Color::WHITE.with_alpha(f32::NAN)));

        let mut theme = Theme::duckx_light();
        theme.floating.opacity = 1.0;
        assert!(!is_translucent_surface(&theme, SurfaceKind::Floating));
        theme.floating.opacity = 0.75;
        assert!(is_translucent_surface(&theme, SurfaceKind::Floating));
    }

    #[test]
    fn translucent_cue_extent_stays_compact() {
        assert_eq!(compute_translucent_cue_extent(0.0, None), 0.0);
        assert_eq!(compute_translucent_cue_extent(2.0, None), 0.0);
        assert_eq!(compute_translucent_cue_extent(20.0, None), 5.0);
        assert_eq!(compute_translucent_cue_extent(80.0, None), 8.0);
        assert_eq!(compute_translucent_cue_extent(300.0, None), 12.0);
        assert_eq!(compute_translucent_cue_extent(300.0, Some(px(34.0))), 12.0);
        assert_eq!(compute_translucent_cue_extent(300.0, Some(px(8.0))), 8.0);
    }

    #[test]
    fn scroll_edge_item_opacity_fades_only_edge_crossing_items() {
        // Fully inside viewport stays completely opaque.
        assert_eq!(scroll_edge_item_opacity(40.0, 72.0, 200.0, 1.0, 1.0), 1.0);
        // Settled edge (strength 0.0) never dims flush item.
        assert_eq!(scroll_edge_item_opacity(0.0, 32.0, 200.0, 0.0, 1.0), 1.0);
        assert_eq!(scroll_edge_item_opacity(168.0, 200.0, 200.0, 1.0, 0.0), 1.0);
        // Half-clipped at top and bottom dims smoothly into (0.08, 1.0).
        let top_op = scroll_edge_item_opacity(-16.0, 16.0, 200.0, 1.0, 1.0);
        let bottom_op = scroll_edge_item_opacity(184.0, 216.0, 200.0, 1.0, 1.0);
        assert!(top_op > 0.08 && top_op < 0.7, "top_op={top_op}");
        assert!((top_op - bottom_op).abs() < 0.001);
        // Completely off-screen returns 0.0.
        assert_eq!(scroll_edge_item_opacity(-40.0, -4.0, 200.0, 1.0, 1.0), 0.0);
        assert_eq!(scroll_edge_item_opacity(204.0, 240.0, 200.0, 1.0, 1.0), 0.0);
        // Oversized item (>= 75% of viewport) never fades out.
        assert_eq!(scroll_edge_item_opacity(-10.0, 160.0, 200.0, 1.0, 1.0), 1.0);
        // Non-finite inputs fail open to 1.0.
        assert_eq!(scroll_edge_item_opacity(f32::NAN, 32.0, 200.0, 1.0, 1.0), 1.0);
        assert_eq!(scroll_edge_item_opacity(0.0, 32.0, f32::INFINITY, 1.0, 1.0), 1.0);
    }

    #[test]
    fn rounded_band_metrics_preserves_full_corner_radius_and_stop_ratio() {
        // Extent smaller than 2 * radius expands band so full radius survives clamping.
        let (band, stop_end, eff_r) = rounded_band_metrics(10.0, 200.0, 120.0, 10.0);
        assert_eq!(band, 20.0);
        assert!((stop_end - 0.5).abs() < 0.001);
        assert_eq!(eff_r, 10.0);

        // Zero radius keeps exact extent and full stop_end = 1.0.
        assert_eq!(rounded_band_metrics(12.0, 200.0, 120.0, 0.0), (12.0, 1.0, 0.0));

        // Radius clamps to half of cross_len and half of axis_len.
        let (band2, stop2, eff_r2) = rounded_band_metrics(10.0, 16.0, 20.0, 30.0);
        assert_eq!(eff_r2, 8.0);
        assert_eq!(band2, 16.0);
        assert!((stop2 - 0.625).abs() < 0.001);
    }

    #[test]
    fn edge_corners_and_borders_target_only_the_active_edge() {
        let r = px(6.0);
        let w = px(1.0);
        let z = px(0.0);

        let top_c = edge_corners(180.0, r);
        assert_eq!((top_c.top_left, top_c.top_right, top_c.bottom_right, top_c.bottom_left), (r, r, z, z));
        let top_b = edge_border_widths(180.0, w);
        assert_eq!((top_b.top, top_b.right, top_b.bottom, top_b.left), (w, z, z, z));

        let bot_c = edge_corners(0.0, r);
        assert_eq!((bot_c.top_left, bot_c.top_right, bot_c.bottom_right, bot_c.bottom_left), (z, z, r, r));
        let bot_b = edge_border_widths(0.0, w);
        assert_eq!((bot_b.top, bot_b.right, bot_b.bottom, bot_b.left), (z, z, w, z));

        let left_c = edge_corners(90.0, r);
        assert_eq!((left_c.top_left, left_c.top_right, left_c.bottom_right, left_c.bottom_left), (r, z, z, r));
        let left_b = edge_border_widths(90.0, w);
        assert_eq!((left_b.top, left_b.right, left_b.bottom, left_b.left), (z, z, z, w));

        let right_c = edge_corners(270.0, r);
        assert_eq!((right_c.top_left, right_c.top_right, right_c.bottom_right, right_c.bottom_left), (z, r, r, z));
        let right_b = edge_border_widths(270.0, w);
        assert_eq!((right_b.top, right_b.right, right_b.bottom, right_b.left), (z, w, z, z));
    }
}
