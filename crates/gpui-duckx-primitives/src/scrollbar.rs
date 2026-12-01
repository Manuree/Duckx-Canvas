//! Interactive `Scrollbar` primitive (`DESIGN.md` §3.3, §4.2, §9.1).
//!
//! Renders vertical, horizontal, or dual overlay scrollbars bound to a GPUI [`ScrollHandle`],
//! driven cleanly by `theme.scrollbar.*`, `sizes.scrollbar`, and `theme.frame.radius_min`.

use gpui::{
    App, Axis, Bounds, CursorStyle, DispatchPhase, Edges, Element, Entity, GlobalElementId,
    Hitbox, HitboxBehavior, InspectorElementId, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Position, RenderOnce, ScrollHandle, SharedString, Style,
    Window, fill, point, px, relative, size,
};
use gpui_duckx_theme::{Density, Theme};

use crate::theme_ext::{resolve_theme, to_hsla};

const RAIL_INSET_PX: f32 = 2.0;
const MIN_HIT_LANE_PX: f32 = 12.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ScrollbarAxis {
    #[default]
    Vertical,
    Horizontal,
    Both,
}

impl ScrollbarAxis {
    fn includes_vertical(self) -> bool {
        matches!(self, Self::Vertical | Self::Both)
    }

    fn includes_horizontal(self) -> bool {
        matches!(self, Self::Horizontal | Self::Both)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ScrollbarVisibility {
    /// Visible whenever the content overflows the viewport.
    #[default]
    Auto,
    /// Visible whenever overflowing, with track permanently rendered.
    Always,
    /// Fades out unless hovering the scroll viewport, hovering the rail, or dragging the thumb.
    OnHover,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollbarThumbMetrics {
    pub track_length: f32,
    pub thumb_offset: f32,
    pub thumb_length: f32,
    pub max_scroll: f32,
}

/// Computes track-local thumb position and length for a single axis.
/// Returns `None` when the viewport fits all content (no overflow).
pub fn compute_scrollbar_thumb(
    viewport: f32,
    max_scroll: f32,
    scroll_offset: f32,
    min_thumb: f32,
) -> Option<ScrollbarThumbMetrics> {
    if !viewport.is_finite()
        || !max_scroll.is_finite()
        || !scroll_offset.is_finite()
        || viewport <= 0.0
        || max_scroll <= 0.5
    {
        return None;
    }
    let content = viewport + max_scroll;
    let clamped_min = min_thumb.max(4.0).min(viewport);
    let thumb_length = ((viewport / content) * viewport).clamp(clamped_min, viewport);
    let travel = (viewport - thumb_length).max(0.0);
    let progress = (-scroll_offset / max_scroll).clamp(0.0, 1.0);
    let thumb_offset = progress * travel;
    Some(ScrollbarThumbMetrics {
        track_length: viewport,
        thumb_offset,
        thumb_length,
        max_scroll,
    })
}

/// Maps a track-local thumb start coordinate back into a GPUI scroll offset (`<= 0`).
pub fn scroll_offset_for_thumb_position(
    thumb_pos: f32,
    track_length: f32,
    thumb_length: f32,
    max_scroll: f32,
) -> f32 {
    if !max_scroll.is_finite() || max_scroll <= 0.0 {
        return 0.0;
    }
    let travel = track_length - thumb_length;
    if !travel.is_finite() || travel <= 0.0 {
        return 0.0;
    }
    let progress = (thumb_pos / travel).clamp(0.0, 1.0);
    -(progress * max_scroll)
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ScrollbarDrag {
    axis: Axis,
    grab_offset: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct ScrollbarState {
    hovered_container: bool,
    hovered_track: Option<Axis>,
    hovered_thumb: Option<Axis>,
    drag: Option<ScrollbarDrag>,
}

/// Overlay scrollbar bound to a [`ScrollHandle`] inside a `.relative()` parent container.
#[derive(IntoElement)]
pub struct Scrollbar {
    id: SharedString,
    scroll_handle: ScrollHandle,
    axis: ScrollbarAxis,
    visibility: ScrollbarVisibility,
    show_track: bool,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl Scrollbar {
    pub fn vertical(id: impl Into<SharedString>, handle: &ScrollHandle) -> Self {
        Self {
            id: id.into(),
            scroll_handle: handle.clone(),
            axis: ScrollbarAxis::Vertical,
            visibility: ScrollbarVisibility::Auto,
            show_track: false,
            theme: None,
            density: None,
        }
    }

    pub fn horizontal(id: impl Into<SharedString>, handle: &ScrollHandle) -> Self {
        Self::vertical(id, handle).axis(ScrollbarAxis::Horizontal)
    }

    pub fn both(id: impl Into<SharedString>, handle: &ScrollHandle) -> Self {
        Self::vertical(id, handle).axis(ScrollbarAxis::Both)
    }

    pub fn axis(mut self, axis: ScrollbarAxis) -> Self {
        self.axis = axis;
        self
    }

    pub fn visibility(mut self, visibility: ScrollbarVisibility) -> Self {
        self.visibility = visibility;
        self
    }

    pub fn show_track(mut self, show: bool) -> Self {
        self.show_track = show;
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

impl RenderOnce for Scrollbar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let state = window.use_keyed_state(
            SharedString::from(format!("{}-scrollbar-state", self.id)),
            cx,
            |_, _| ScrollbarState::default(),
        );
        ScrollbarElement {
            scroll_handle: self.scroll_handle,
            axis: self.axis,
            visibility: self.visibility,
            show_track: self.show_track,
            theme,
            density,
            state,
        }
    }
}

struct AxisPrepared {
    axis: Axis,
    bar_hitbox: Hitbox,
    track_hit_bounds: Bounds<Pixels>,
    track_paint_bounds: Bounds<Pixels>,
    thumb_hit_bounds: Bounds<Pixels>,
    thumb_paint_bounds: Bounds<Pixels>,
    metrics: ScrollbarThumbMetrics,
}

struct ScrollbarPrepaint {
    container_bounds: Bounds<Pixels>,
    axes: Vec<AxisPrepared>,
}

struct ScrollbarElement {
    scroll_handle: ScrollHandle,
    axis: ScrollbarAxis,
    visibility: ScrollbarVisibility,
    show_track: bool,
    theme: Theme,
    density: Density,
    state: Entity<ScrollbarState>,
}

impl IntoElement for ScrollbarElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for ScrollbarElement {
    type RequestLayoutState = ();
    type PrepaintState = ScrollbarPrepaint;

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        (window.request_layout(overlay_style(), [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let sizes = self.theme.control_sizes(self.density);
        let thumb_thickness = sizes.scrollbar.max(2.0);
        let lane_width = (thumb_thickness + RAIL_INSET_PX * 2.0).max(MIN_HIT_LANE_PX);
        let paint_inset = ((lane_width - thumb_thickness) * 0.5).max(0.0);
        let min_thumb = match self.density {
            Density::Desktop => 32.0,
            Density::Touch => 40.0,
        };

        let max_offset = self.scroll_handle.max_offset();
        let offset = self.scroll_handle.offset();
        let show_v = self.axis.includes_vertical() && max_offset.y.as_f32() > 0.5;
        let show_h = self.axis.includes_horizontal() && max_offset.x.as_f32() > 0.5;
        let v_reserve = if show_h { lane_width } else { 0.0 };
        let h_reserve = if show_v { lane_width } else { 0.0 };

        let mut axes = Vec::new();
        if show_v {
            let track_len = (bounds.size.height.as_f32() - RAIL_INSET_PX * 2.0 - v_reserve).max(0.0);
            if let Some(metrics) = compute_scrollbar_thumb(
                track_len,
                max_offset.y.as_f32(),
                offset.y.as_f32(),
                min_thumb,
            ) {
                let x_hit = bounds.right().as_f32() - lane_width;
                let y_hit = bounds.top().as_f32() + RAIL_INSET_PX;
                let track_hit_bounds = Bounds::new(
                    point(px(x_hit), px(y_hit)),
                    size(px(lane_width), px(metrics.track_length)),
                );
                let track_paint_bounds = Bounds::new(
                    point(px(x_hit + paint_inset), px(y_hit)),
                    size(px(thumb_thickness), px(metrics.track_length)),
                );
                let thumb_hit_bounds = Bounds::new(
                    point(px(x_hit), px(y_hit + metrics.thumb_offset)),
                    size(px(lane_width), px(metrics.thumb_length)),
                );
                let thumb_paint_bounds = Bounds::new(
                    point(px(x_hit + paint_inset), px(y_hit + metrics.thumb_offset)),
                    size(px(thumb_thickness), px(metrics.thumb_length)),
                );
                let bar_hitbox = window.insert_hitbox(track_hit_bounds, HitboxBehavior::Normal);
                axes.push(AxisPrepared {
                    axis: Axis::Vertical,
                    bar_hitbox,
                    track_hit_bounds,
                    track_paint_bounds,
                    thumb_hit_bounds,
                    thumb_paint_bounds,
                    metrics,
                });
            }
        }
        if show_h {
            let track_len = (bounds.size.width.as_f32() - RAIL_INSET_PX * 2.0 - h_reserve).max(0.0);
            if let Some(metrics) = compute_scrollbar_thumb(
                track_len,
                max_offset.x.as_f32(),
                offset.x.as_f32(),
                min_thumb,
            ) {
                let x_hit = bounds.left().as_f32() + RAIL_INSET_PX;
                let y_hit = bounds.bottom().as_f32() - lane_width;
                let track_hit_bounds = Bounds::new(
                    point(px(x_hit), px(y_hit)),
                    size(px(metrics.track_length), px(lane_width)),
                );
                let track_paint_bounds = Bounds::new(
                    point(px(x_hit), px(y_hit + paint_inset)),
                    size(px(metrics.track_length), px(thumb_thickness)),
                );
                let thumb_hit_bounds = Bounds::new(
                    point(px(x_hit + metrics.thumb_offset), px(y_hit)),
                    size(px(metrics.thumb_length), px(lane_width)),
                );
                let thumb_paint_bounds = Bounds::new(
                    point(px(x_hit + metrics.thumb_offset), px(y_hit + paint_inset)),
                    size(px(metrics.thumb_length), px(thumb_thickness)),
                );
                let bar_hitbox = window.insert_hitbox(track_hit_bounds, HitboxBehavior::Normal);
                axes.push(AxisPrepared {
                    axis: Axis::Horizontal,
                    bar_hitbox,
                    track_hit_bounds,
                    track_paint_bounds,
                    thumb_hit_bounds,
                    thumb_paint_bounds,
                    metrics,
                });
            }
        }

        ScrollbarPrepaint {
            container_bounds: bounds,
            axes,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if prepaint.axes.is_empty() {
            return;
        }

        let snapshot = *self.state.read(cx);
        let radius = px(self.theme.frame.radius_min);
        let track_color = to_hsla(self.theme.scrollbar.track);
        let thumb_color = to_hsla(self.theme.scrollbar.thumb);
        let thumb_hover_color = to_hsla(self.theme.scrollbar.thumb_hover);
        let container_bounds = prepaint.container_bounds;

        for axis_state in &prepaint.axes {
            let axis = axis_state.axis;
            let is_dragging = snapshot.drag.is_some_and(|d| d.axis == axis);
            let is_hovered_track = snapshot.hovered_track == Some(axis);
            let is_hovered_thumb = snapshot.hovered_thumb == Some(axis);
            let visible = match self.visibility {
                ScrollbarVisibility::Auto | ScrollbarVisibility::Always => true,
                ScrollbarVisibility::OnHover => {
                    snapshot.hovered_container || is_hovered_track || is_dragging
                }
            };

            window.set_cursor_style(CursorStyle::Arrow, &axis_state.bar_hitbox);

            if visible {
                let draw_track = self.show_track
                    || self.visibility == ScrollbarVisibility::Always
                    || is_hovered_track
                    || is_dragging;
                if draw_track {
                    window.paint_quad(
                        fill(axis_state.track_paint_bounds, track_color).corner_radii(radius),
                    );
                }
                let active_thumb = if is_hovered_thumb || is_dragging {
                    thumb_hover_color
                } else {
                    thumb_color
                };
                window.paint_quad(
                    fill(axis_state.thumb_paint_bounds, active_thumb).corner_radii(radius),
                );
            }

            let track_bounds = axis_state.track_hit_bounds;
            let thumb_bounds = axis_state.thumb_hit_bounds;
            let metrics = axis_state.metrics;
            let scroll_handle = self.scroll_handle.clone();
            let state = self.state.clone();

            window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble
                    || ev.button != MouseButton::Left
                    || !track_bounds.contains(&ev.position)
                {
                    return;
                }
                cx.stop_propagation();
                let (pointer_pos, track_origin, thumb_origin) = match axis {
                    Axis::Vertical => (
                        ev.position.y.as_f32(),
                        track_bounds.top().as_f32(),
                        thumb_bounds.top().as_f32(),
                    ),
                    Axis::Horizontal => (
                        ev.position.x.as_f32(),
                        track_bounds.left().as_f32(),
                        thumb_bounds.left().as_f32(),
                    ),
                };

                let grab_offset = if thumb_bounds.contains(&ev.position) {
                    (pointer_pos - thumb_origin).clamp(0.0, metrics.thumb_length)
                } else {
                    let half = metrics.thumb_length * 0.5;
                    let target_pos = pointer_pos - track_origin - half;
                    let next_offset = scroll_offset_for_thumb_position(
                        target_pos,
                        metrics.track_length,
                        metrics.thumb_length,
                        metrics.max_scroll,
                    );
                    apply_axis_offset(&scroll_handle, axis, next_offset);
                    half
                };

                state.update(cx, |s, _| {
                    s.hovered_container = true;
                    s.hovered_track = Some(axis);
                    s.hovered_thumb = Some(axis);
                    s.drag = Some(ScrollbarDrag { axis, grab_offset });
                });
                window.refresh();
            });

            let scroll_handle = self.scroll_handle.clone();
            let state = self.state.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                let in_container = container_bounds.contains(&ev.position);
                let in_track = track_bounds.contains(&ev.position);
                let in_thumb = thumb_bounds.contains(&ev.position);
                let prev = *state.read(cx);
                let mut dragging = prev.drag.filter(|d| d.axis == axis);

                if let Some(drag) = dragging {
                    if ev.pressed_button != Some(MouseButton::Left) {
                        dragging = None;
                    } else {
                        cx.stop_propagation();
                        let (pointer_pos, track_origin) = match axis {
                            Axis::Vertical => (ev.position.y.as_f32(), track_bounds.top().as_f32()),
                            Axis::Horizontal => {
                                (ev.position.x.as_f32(), track_bounds.left().as_f32())
                            }
                        };
                        let thumb_pos = pointer_pos - track_origin - drag.grab_offset;
                        let next_offset = scroll_offset_for_thumb_position(
                            thumb_pos,
                            metrics.track_length,
                            metrics.thumb_length,
                            metrics.max_scroll,
                        );
                        apply_axis_offset(&scroll_handle, axis, next_offset);
                        window.refresh();
                    }
                }

                let mut next = prev;
                next.hovered_container = in_container;
                next.hovered_track = if in_track {
                    Some(axis)
                } else if prev.hovered_track == Some(axis) {
                    None
                } else {
                    prev.hovered_track
                };
                next.hovered_thumb = if in_thumb {
                    Some(axis)
                } else if prev.hovered_thumb == Some(axis) {
                    None
                } else {
                    prev.hovered_thumb
                };
                if prev.drag.is_some_and(|d| d.axis == axis) {
                    next.drag = dragging;
                }
                if next != prev {
                    state.update(cx, |s, _| *s = next);
                    window.refresh();
                }
            });

            let state = self.state.clone();
            window.on_mouse_event(move |_ev: &MouseUpEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                let prev = *state.read(cx);
                if prev.drag.is_some_and(|d| d.axis == axis) {
                    state.update(cx, |s, _| s.drag = None);
                    window.refresh();
                }
            });
        }
    }
}

fn overlay_style() -> Style {
    Style {
        position: Position::Absolute,
        inset: Edges::all(px(0.0).into()),
        size: size(relative(1.0).into(), relative(1.0).into()),
        ..Style::default()
    }
}

fn apply_axis_offset(handle: &ScrollHandle, axis: Axis, axis_offset: f32) {
    let cur = handle.offset();
    let max = handle.max_offset();
    match axis {
        Axis::Vertical => {
            let clamped = axis_offset.clamp(-max.y.as_f32().max(0.0), 0.0);
            handle.set_offset(point(cur.x, px(clamped)));
        }
        Axis::Horizontal => {
            let clamped = axis_offset.clamp(-max.x.as_f32().max(0.0), 0.0);
            handle.set_offset(point(px(clamped), cur.y));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_hidden_when_content_fits_viewport() {
        assert_eq!(compute_scrollbar_thumb(240.0, 0.0, 0.0, 32.0), None);
        assert_eq!(compute_scrollbar_thumb(240.0, 0.25, 0.0, 32.0), None);
        assert_eq!(compute_scrollbar_thumb(0.0, 100.0, 0.0, 32.0), None);
    }

    #[test]
    fn thumb_scales_proportionally_and_clamps_to_min_thumb() {
        // viewport=200, max_scroll=200 -> content=400 -> 50% thumb = 100px.
        let half = compute_scrollbar_thumb(200.0, 200.0, -100.0, 32.0).unwrap();
        assert!((half.thumb_length - 100.0).abs() < 0.01);
        assert!((half.thumb_offset - 50.0).abs() < 0.01);

        // Huge content clamps thumb at min_thumb=32px.
        let tiny = compute_scrollbar_thumb(200.0, 50_000.0, -50_000.0, 32.0).unwrap();
        assert!((tiny.thumb_length - 32.0).abs() < 0.01);
        assert!((tiny.thumb_offset - 168.0).abs() < 0.01);
    }

    #[test]
    fn thumb_position_and_scroll_offset_round_trip() {
        let viewport = 300.0_f32;
        let max_scroll = 900.0_f32;
        let offset = -450.0_f32;
        let m = compute_scrollbar_thumb(viewport, max_scroll, offset, 32.0).unwrap();
        let restored = scroll_offset_for_thumb_position(
            m.thumb_offset,
            m.track_length,
            m.thumb_length,
            m.max_scroll,
        );
        assert!((restored - offset).abs() < 0.01);
        assert_eq!(scroll_offset_for_thumb_position(-10.0, 300.0, 50.0, 900.0), 0.0);
        assert_eq!(
            scroll_offset_for_thumb_position(500.0, 300.0, 50.0, 900.0),
            -900.0
        );
    }

    #[test]
    fn overlay_style_pins_all_four_edges_to_zero() {
        let style = overlay_style();
        assert_eq!(style.position, Position::Absolute);
        assert_eq!(style.inset, Edges::all(px(0.0).into()));
    }
}
