//! Click-through scroll edge gradient fade overlay (`ScrollEdgeFade`).
//!
//! Mounts inside a `.relative()` parent container beside a scrollable child bound to
//! the same [`ScrollHandle`], fading edges dynamically where more content remains.

use gpui::{
    App, Bounds, IntoElement, Pixels, RenderOnce, ScrollHandle, Styled, Window, canvas, fill,
    linear_color_stop, linear_gradient, point, px, size,
};
use gpui_duckx_theme::{Color, Density, Theme};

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

fn paint_translucent_edge_cue(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    angle: f32,
    border_color: Color,
    is_dark: bool,
    strength: f32,
) {
    if strength <= STRENGTH_EPSILON || bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0)
    {
        return;
    }
    let shadow_alpha = if is_dark { 0.18 } else { 0.06 } * strength;
    let recess = linear_gradient(
        angle,
        linear_color_stop(to_hsla(Color::BLACK.with_alpha(shadow_alpha)), 0.0),
        linear_color_stop(to_hsla(Color::BLACK.with_alpha(0.0)), 1.0),
    );
    window.paint_quad(fill(bounds, recess));

    let hairline_bounds = match angle as i32 {
        180 => Bounds::new(bounds.origin, size(bounds.size.width, px(1.0))),
        0 => Bounds::new(
            point(bounds.origin.x, bounds.bottom() - px(1.0)),
            size(bounds.size.width, px(1.0)),
        ),
        90 => Bounds::new(bounds.origin, size(px(1.0), bounds.size.height)),
        270 => Bounds::new(
            point(bounds.right() - px(1.0), bounds.origin.y),
            size(px(1.0), bounds.size.height),
        ),
        _ => bounds,
    };
    let hairline_alpha = if is_dark { 0.55 } else { 0.45 } * strength;
    window.paint_quad(fill(
        hairline_bounds,
        to_hsla(border_color.opacity(hairline_alpha)),
    ));
}

fn paint_edge_fade(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    angle: f32,
    base: Color,
    strength: f32,
) {
    if strength <= STRENGTH_EPSILON || bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0)
    {
        return;
    }
    // Two-layer soft ease-out fade so content melts smoothly into the surface.
    let soft = linear_gradient(
        angle,
        linear_color_stop(to_hsla(base.with_alpha(0.85 * strength)), 0.0),
        linear_color_stop(to_hsla(base.with_alpha(0.0)), 1.0),
    );
    window.paint_quad(fill(bounds, soft));

    let inner_bounds = match angle as i32 {
        180 => Bounds::new(
            bounds.origin,
            size(bounds.size.width, bounds.size.height * 0.45),
        ),
        0 => {
            let h = bounds.size.height * 0.45;
            Bounds::new(
                point(bounds.origin.x, bounds.bottom() - h),
                size(bounds.size.width, h),
            )
        }
        90 => Bounds::new(
            bounds.origin,
            size(bounds.size.width * 0.45, bounds.size.height),
        ),
        270 => {
            let w = bounds.size.width * 0.45;
            Bounds::new(
                point(bounds.right() - w, bounds.origin.y),
                size(w, bounds.size.height),
            )
        }
        _ => bounds,
    };
    let core = linear_gradient(
        angle,
        linear_color_stop(to_hsla(base.with_alpha(0.65 * strength)), 0.0),
        linear_color_stop(to_hsla(base.with_alpha(0.0)), 1.0),
    );
    window.paint_quad(fill(inner_bounds, core));
}

/// Click-through gradient edge fade bound to a [`ScrollHandle`] inside a `.relative()` container.
#[derive(IntoElement)]
pub struct ScrollEdgeFade {
    scroll_handle: ScrollHandle,
    axis: ScrollbarAxis,
    surface: SurfaceKind,
    color: Option<Color>,
    fade_size: Option<Pixels>,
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
                        let top_bounds =
                            Bounds::new(bounds.origin, size(bounds.size.width, px(fade_h)));
                        let bottom_bounds = Bounds::new(
                            point(bounds.origin.x, bounds.bottom() - px(fade_h)),
                            size(bounds.size.width, px(fade_h)),
                        );
                        if translucent {
                            paint_translucent_edge_cue(
                                window,
                                top_bounds,
                                180.0,
                                cue_border,
                                is_dark,
                                top_strength,
                            );
                            paint_translucent_edge_cue(
                                window,
                                bottom_bounds,
                                0.0,
                                cue_border,
                                is_dark,
                                bottom_strength,
                            );
                        } else {
                            paint_edge_fade(window, top_bounds, 180.0, base_color, top_strength);
                            paint_edge_fade(
                                window,
                                bottom_bounds,
                                0.0,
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
                        let left_bounds =
                            Bounds::new(bounds.origin, size(px(fade_w), bounds.size.height));
                        let right_bounds = Bounds::new(
                            point(bounds.right() - px(fade_w), bounds.origin.y),
                            size(px(fade_w), bounds.size.height),
                        );
                        if translucent {
                            paint_translucent_edge_cue(
                                window,
                                left_bounds,
                                90.0,
                                cue_border,
                                is_dark,
                                left_strength,
                            );
                            paint_translucent_edge_cue(
                                window,
                                right_bounds,
                                270.0,
                                cue_border,
                                is_dark,
                                right_strength,
                            );
                        } else {
                            paint_edge_fade(window, left_bounds, 90.0, base_color, left_strength);
                            paint_edge_fade(
                                window,
                                right_bounds,
                                270.0,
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
        compute_fade_extent, compute_translucent_cue_extent, is_translucent_color,
        is_translucent_surface, scroll_edge_fade_strengths, scroll_edge_item_opacity,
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
}
