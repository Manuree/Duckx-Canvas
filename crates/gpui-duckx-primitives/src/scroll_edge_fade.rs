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
                    let fade_h = compute_fade_extent(bounds.size.height.as_f32(), explicit_size);
                    if fade_h > 0.0 {
                        paint_edge_fade(
                            window,
                            Bounds::new(bounds.origin, size(bounds.size.width, px(fade_h))),
                            180.0,
                            base_color,
                            top_strength,
                        );
                        paint_edge_fade(
                            window,
                            Bounds::new(
                                point(bounds.origin.x, bounds.bottom() - px(fade_h)),
                                size(bounds.size.width, px(fade_h)),
                            ),
                            0.0,
                            base_color,
                            bottom_strength,
                        );
                    }
                }

                if matches!(axis, ScrollbarAxis::Horizontal | ScrollbarAxis::Both) {
                    let (left_strength, right_strength) = scroll_edge_fade_strengths(
                        offset.x.as_f32(),
                        max_offset.x.as_f32(),
                        ramp_px,
                    );
                    let fade_w = compute_fade_extent(bounds.size.width.as_f32(), explicit_size);
                    if fade_w > 0.0 {
                        paint_edge_fade(
                            window,
                            Bounds::new(bounds.origin, size(px(fade_w), bounds.size.height)),
                            90.0,
                            base_color,
                            left_strength,
                        );
                        paint_edge_fade(
                            window,
                            Bounds::new(
                                point(bounds.right() - px(fade_w), bounds.origin.y),
                                size(px(fade_w), bounds.size.height),
                            ),
                            270.0,
                            base_color,
                            right_strength,
                        );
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

    use super::{compute_fade_extent, scroll_edge_fade_strengths};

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
}
