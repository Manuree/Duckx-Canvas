//! Anchored floating [`Popover`] primitive (`DESIGN.md` §3.3, §9.1).
//!
//! Renders arbitrary caller-supplied content inside a customizable [`Frame`]
//! anchored to a trigger element (or an explicit window point / bounds) at any of
//! 12 placements (`TopLeft`, `TopCenter`, `BottomLeft`, `BottomCenter`, etc.).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Element, GlobalElementId, InspectorElementId,
    IntoElement, KeyDownEvent, MouseButton, ParentElement, Pixels, Point, Position, RenderOnce,
    SharedString, Size, Style, Styled, Window, div, point, px, size,
};
use gpui_duckx_theme::{Density, Elevation, FrameTier, MotionDuration, Theme, layout};

use crate::activatable_press::{remember_activatable_hitbox, stop_outside_press};
use crate::motion::{
    SlideDirection, motion_duration, use_presence, with_presence_motion,
};
use crate::panel::{Axis, Frame, SurfaceKind};
use crate::theme_ext::resolve_theme;

pub type PopoverCloseCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Placement of a [`Popover`] relative to its anchor element or bounds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PopoverPlacement {
    TopLeft,
    TopCenter,
    TopRight,
    #[default]
    BottomLeft,
    BottomCenter,
    BottomRight,
    LeftTop,
    LeftCenter,
    LeftBottom,
    RightTop,
    RightCenter,
    RightBottom,
}

impl PopoverPlacement {
    pub const ALL: [PopoverPlacement; 12] = [
        PopoverPlacement::TopLeft,
        PopoverPlacement::TopCenter,
        PopoverPlacement::TopRight,
        PopoverPlacement::BottomLeft,
        PopoverPlacement::BottomCenter,
        PopoverPlacement::BottomRight,
        PopoverPlacement::LeftTop,
        PopoverPlacement::LeftCenter,
        PopoverPlacement::LeftBottom,
        PopoverPlacement::RightTop,
        PopoverPlacement::RightCenter,
        PopoverPlacement::RightBottom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PopoverPlacement::TopLeft => "Top Left",
            PopoverPlacement::TopCenter => "Top Center",
            PopoverPlacement::TopRight => "Top Right",
            PopoverPlacement::BottomLeft => "Bottom Left",
            PopoverPlacement::BottomCenter => "Bottom Center",
            PopoverPlacement::BottomRight => "Bottom Right",
            PopoverPlacement::LeftTop => "Left Top",
            PopoverPlacement::LeftCenter => "Left Center",
            PopoverPlacement::LeftBottom => "Left Bottom",
            PopoverPlacement::RightTop => "Right Top",
            PopoverPlacement::RightCenter => "Right Center",
            PopoverPlacement::RightBottom => "Right Bottom",
        }
    }

    /// Returns the mirrored placement across the primary axis (`Top* <-> Bottom*`, `Left* <-> Right*`),
    /// preserving cross-axis alignment.
    pub fn opposite(self) -> Self {
        match self {
            PopoverPlacement::TopLeft => PopoverPlacement::BottomLeft,
            PopoverPlacement::TopCenter => PopoverPlacement::BottomCenter,
            PopoverPlacement::TopRight => PopoverPlacement::BottomRight,
            PopoverPlacement::BottomLeft => PopoverPlacement::TopLeft,
            PopoverPlacement::BottomCenter => PopoverPlacement::TopCenter,
            PopoverPlacement::BottomRight => PopoverPlacement::TopRight,
            PopoverPlacement::LeftTop => PopoverPlacement::RightTop,
            PopoverPlacement::LeftCenter => PopoverPlacement::RightCenter,
            PopoverPlacement::LeftBottom => PopoverPlacement::RightBottom,
            PopoverPlacement::RightTop => PopoverPlacement::LeftTop,
            PopoverPlacement::RightCenter => PopoverPlacement::LeftCenter,
            PopoverPlacement::RightBottom => PopoverPlacement::LeftBottom,
        }
    }

    /// Returns `true` for placements above or below the anchor (`Top*` / `Bottom*`).
    pub fn is_vertical(self) -> bool {
        matches!(
            self,
            PopoverPlacement::TopLeft
                | PopoverPlacement::TopCenter
                | PopoverPlacement::TopRight
                | PopoverPlacement::BottomLeft
                | PopoverPlacement::BottomCenter
                | PopoverPlacement::BottomRight
        )
    }

    /// Returns the subtle enter slide direction matching this placement side.
    pub fn enter_slide_direction(self) -> SlideDirection {
        match self {
            PopoverPlacement::TopLeft
            | PopoverPlacement::TopCenter
            | PopoverPlacement::TopRight => SlideDirection::Up,
            PopoverPlacement::BottomLeft
            | PopoverPlacement::BottomCenter
            | PopoverPlacement::BottomRight => SlideDirection::Down,
            PopoverPlacement::LeftTop
            | PopoverPlacement::LeftCenter
            | PopoverPlacement::LeftBottom => SlideDirection::Left,
            PopoverPlacement::RightTop
            | PopoverPlacement::RightCenter
            | PopoverPlacement::RightBottom => SlideDirection::Right,
        }
    }
}

fn raw_popover_origin(
    anchor_bounds: Bounds<Pixels>,
    popup_size: Size<Pixels>,
    placement: PopoverPlacement,
    gap: Pixels,
    offset: Point<Pixels>,
) -> Point<Pixels> {
    let base = match placement {
        PopoverPlacement::TopLeft => point(
            anchor_bounds.left(),
            anchor_bounds.top() - gap - popup_size.height,
        ),
        PopoverPlacement::TopCenter => point(
            anchor_bounds.left() + (anchor_bounds.size.width - popup_size.width) * 0.5,
            anchor_bounds.top() - gap - popup_size.height,
        ),
        PopoverPlacement::TopRight => point(
            anchor_bounds.right() - popup_size.width,
            anchor_bounds.top() - gap - popup_size.height,
        ),
        PopoverPlacement::BottomLeft => point(anchor_bounds.left(), anchor_bounds.bottom() + gap),
        PopoverPlacement::BottomCenter => point(
            anchor_bounds.left() + (anchor_bounds.size.width - popup_size.width) * 0.5,
            anchor_bounds.bottom() + gap,
        ),
        PopoverPlacement::BottomRight => point(
            anchor_bounds.right() - popup_size.width,
            anchor_bounds.bottom() + gap,
        ),
        PopoverPlacement::LeftTop => point(
            anchor_bounds.left() - gap - popup_size.width,
            anchor_bounds.top(),
        ),
        PopoverPlacement::LeftCenter => point(
            anchor_bounds.left() - gap - popup_size.width,
            anchor_bounds.top() + (anchor_bounds.size.height - popup_size.height) * 0.5,
        ),
        PopoverPlacement::LeftBottom => point(
            anchor_bounds.left() - gap - popup_size.width,
            anchor_bounds.bottom() - popup_size.height,
        ),
        PopoverPlacement::RightTop => point(anchor_bounds.right() + gap, anchor_bounds.top()),
        PopoverPlacement::RightCenter => point(
            anchor_bounds.right() + gap,
            anchor_bounds.top() + (anchor_bounds.size.height - popup_size.height) * 0.5,
        ),
        PopoverPlacement::RightBottom => point(
            anchor_bounds.right() + gap,
            anchor_bounds.bottom() - popup_size.height,
        ),
    };
    base + offset
}

fn primary_axis_overflow(
    origin: Point<Pixels>,
    popup_size: Size<Pixels>,
    placement: PopoverPlacement,
    viewport: Size<Pixels>,
    margin: Pixels,
) -> (Pixels, Pixels) {
    if placement.is_vertical() {
        let min_y = margin;
        let max_y = viewport.height - margin;
        let top_over = (min_y - origin.y).max(px(0.0));
        let bot_over = (origin.y + popup_size.height - max_y).max(px(0.0));
        let side_over = match placement {
            PopoverPlacement::TopLeft
            | PopoverPlacement::TopCenter
            | PopoverPlacement::TopRight => top_over,
            _ => bot_over,
        };
        (side_over, top_over + bot_over)
    } else {
        let min_x = margin;
        let max_x = viewport.width - margin;
        let left_over = (min_x - origin.x).max(px(0.0));
        let right_over = (origin.x + popup_size.width - max_x).max(px(0.0));
        let side_over = match placement {
            PopoverPlacement::LeftTop
            | PopoverPlacement::LeftCenter
            | PopoverPlacement::LeftBottom => left_over,
            _ => right_over,
        };
        (side_over, left_over + right_over)
    }
}

/// Computes the pixel-rounded window origin for a popover given its anchor bounds,
/// measured popup size, placement, gap, offset, viewport bounds, flip, and clamp settings.
#[allow(clippy::too_many_arguments)]
pub fn compute_popover_origin(
    anchor_bounds: Bounds<Pixels>,
    popup_size: Size<Pixels>,
    placement: PopoverPlacement,
    gap: Pixels,
    offset: Point<Pixels>,
    viewport: Size<Pixels>,
    margin: Pixels,
    auto_flip: bool,
    snap_to_window: bool,
) -> Point<Pixels> {
    let mut origin = raw_popover_origin(anchor_bounds, popup_size, placement, gap, offset);

    if auto_flip {
        let (side_over, total_over) =
            primary_axis_overflow(origin, popup_size, placement, viewport, margin);
        if side_over > px(0.0) {
            let opposite = placement.opposite();
            let opp_origin = raw_popover_origin(anchor_bounds, popup_size, opposite, gap, offset);
            let (_, opp_total_over) =
                primary_axis_overflow(opp_origin, popup_size, opposite, viewport, margin);
            if opp_total_over < total_over {
                origin = opp_origin;
            }
        }
    }

    if snap_to_window {
        let max_x = (viewport.width - margin - popup_size.width).max(margin);
        let max_y = (viewport.height - margin - popup_size.height).max(margin);
        origin.x = origin.x.clamp(margin, max_x);
        origin.y = origin.y.clamp(margin, max_y);
    }

    point(origin.x.round(), origin.y.round())
}

/// Anchored floating popover primitive with customizable [`Frame`] and caller-supplied content.
///
/// The trigger element is laid out directly in its parent container without extra wrapper `div`s,
/// while the floating popup measures its intrinsic size and paints in a deferred window layer on
/// the same frame. Set `.dismiss_on_outside_click(false)` or omit `.on_close(...)` for non-modal
/// canvas tool popovers that should stay open until dismissed explicitly.
/// A left press on another activatable control closes this popup and is delivered to that
/// control. A press that misses those controls is consumed when `.consume_outside_press(true)`.
#[derive(IntoElement)]
pub struct Popover {
    id: SharedString,
    trigger: Option<AnyElement>,
    anchor_bounds: Option<Bounds<Pixels>>,
    open: bool,
    placement: PopoverPlacement,
    gap: Option<Pixels>,
    offset: Point<Pixels>,
    viewport_margin: Option<Pixels>,
    auto_flip: bool,
    snap_to_window: bool,
    priority: usize,
    frame: Option<Frame>,
    frame_tier: FrameTier,
    surface: Option<SurfaceKind>,
    elevation: Option<Elevation>,
    bordered: Option<bool>,
    axis: Option<Axis>,
    align_center: bool,
    justify_between: bool,
    width: Option<Pixels>,
    height: Option<Pixels>,
    min_width: Option<Pixels>,
    max_width: Option<Pixels>,
    children: Vec<AnyElement>,
    on_close: Option<PopoverCloseCallback>,
    extra_inside_bounds: Option<Rc<Cell<Option<Bounds<Pixels>>>>>,
    extra_inside_bounds_list: Option<Rc<RefCell<Vec<Bounds<Pixels>>>>>,
    dismiss_on_outside_click: bool,
    consume_outside_press: bool,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl Popover {
    /// Creates a new popover anchored to its `.trigger(...)` (closed by default).
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            trigger: None,
            anchor_bounds: None,
            open: false,
            placement: PopoverPlacement::BottomLeft,
            gap: None,
            offset: Point::default(),
            viewport_margin: None,
            auto_flip: true,
            snap_to_window: true,
            priority: 3,
            frame: None,
            frame_tier: FrameTier::Medium,
            surface: None,
            elevation: None,
            bordered: None,
            axis: None,
            align_center: false,
            justify_between: false,
            width: None,
            height: None,
            min_width: None,
            max_width: None,
            children: Vec::new(),
            on_close: None,
            extra_inside_bounds: None,
            extra_inside_bounds_list: None,
            dismiss_on_outside_click: true,
            consume_outside_press: true,
            theme: None,
            density: None,
        }
    }

    /// Creates a popover anchored at an explicit window coordinate (open by default).
    pub fn at(id: impl Into<SharedString>, position: Point<Pixels>) -> Self {
        Self::new(id).position(position).open(true)
    }

    /// Sets the trigger element rendered inline and used as the anchor bounds.
    pub fn trigger(mut self, trigger: impl IntoElement) -> Self {
        self.trigger = Some(trigger.into_any_element());
        self
    }

    /// Anchors the popover to a zero-size point in window coordinates.
    pub fn position(mut self, position: Point<Pixels>) -> Self {
        self.anchor_bounds = Some(Bounds::new(position, Size::default()));
        self
    }

    /// Anchors the popover to explicit window bounds instead of (or in addition to) a trigger.
    pub fn anchor_bounds(mut self, bounds: Bounds<Pixels>) -> Self {
        self.anchor_bounds = Some(bounds);
        self
    }

    /// Controls whether the floating popup is shown.
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// Sets where the popup is placed relative to the anchor (`TopLeft`, `TopCenter`, `BottomLeft`, `BottomCenter`, etc.).
    pub fn placement(mut self, placement: PopoverPlacement) -> Self {
        self.placement = placement;
        self
    }

    /// Sets the distance between the anchor edge and the popup edge (defaults to `theme.frame.gap(FrameTier::Medium)`).
    pub fn gap(mut self, gap: Pixels) -> Self {
        self.gap = Some(gap);
        self
    }

    /// Adds a fine-grained pixel offset after placement calculation.
    pub fn offset(mut self, offset: Point<Pixels>) -> Self {
        self.offset = offset;
        self
    }

    /// Sets the minimum margin from the window edges (defaults to `chrome_layout::CHROME_GAP`).
    pub fn viewport_margin(mut self, margin: Pixels) -> Self {
        self.viewport_margin = Some(margin);
        self
    }

    /// Enables or disables flipping to the opposite side when overflowing the viewport along the primary axis.
    pub fn auto_flip(mut self, flip: bool) -> Self {
        self.auto_flip = flip;
        self
    }

    /// Enables or disables clamping the popup bounds inside the viewport margin.
    pub fn snap_to_window(mut self, snap: bool) -> Self {
        self.snap_to_window = snap;
        self
    }

    /// Sets the GPUI deferred draw priority (defaults to `3`).
    pub fn priority(mut self, priority: usize) -> Self {
        self.priority = priority;
        self
    }

    /// Supplies a custom configured [`Frame`] shell for the popup.
    ///
    /// Any surface/elevation/border not explicitly configured on `frame` defaults to floating
    /// popover chrome (`SurfaceKind::Floating`, `Elevation::Floating`, `bordered = true`).
    pub fn frame(mut self, frame: Frame) -> Self {
        self.frame = Some(frame);
        self
    }

    /// Sets the [`FrameTier`] for the default popup [`Frame`] (`Medium` by default).
    pub fn frame_tier(mut self, tier: FrameTier) -> Self {
        self.frame_tier = tier;
        self
    }

    pub fn surface(mut self, surface: SurfaceKind) -> Self {
        self.surface = Some(surface);
        self
    }

    pub fn elevation(mut self, elevation: Elevation) -> Self {
        self.elevation = Some(elevation);
        self
    }

    pub fn bordered(mut self, bordered: bool) -> Self {
        self.bordered = Some(bordered);
        self
    }

    pub fn row(mut self) -> Self {
        self.axis = Some(Axis::Row);
        self
    }

    pub fn col(mut self) -> Self {
        self.axis = Some(Axis::Column);
        self
    }

    pub fn axis(mut self, axis: Axis) -> Self {
        self.axis = Some(axis);
        self
    }

    pub fn align_center(mut self) -> Self {
        self.align_center = true;
        self
    }

    pub fn justify_between(mut self) -> Self {
        self.justify_between = true;
        self
    }

    pub fn width(mut self, w: Pixels) -> Self {
        self.width = Some(w);
        self
    }

    pub fn height(mut self, h: Pixels) -> Self {
        self.height = Some(h);
        self
    }

    pub fn min_width(mut self, w: Pixels) -> Self {
        self.min_width = Some(w);
        self
    }

    pub fn max_width(mut self, w: Pixels) -> Self {
        self.max_width = Some(w);
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    pub fn children<I>(mut self, children: impl IntoIterator<Item = I>) -> Self
    where
        I: IntoElement,
    {
        for child in children {
            self.children.push(child.into_any_element());
        }
        self
    }

    /// Callback invoked when the popover is dismissed (outside click or Escape key).
    pub fn on_close(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(cb));
        self
    }

    /// Registers an additional deferred bounds region (e.g. a nested flyout submenu)
    /// whose hits should not be treated as outside clicks.
    pub fn extra_inside_bounds(mut self, bounds: Rc<Cell<Option<Bounds<Pixels>>>>) -> Self {
        self.extra_inside_bounds = Some(bounds);
        self
    }

    /// Registers a shared list of deferred bounds regions (e.g. multi-level nested flyout
    /// submenus) whose hits should not be treated as outside clicks.
    pub fn extra_inside_bounds_list(
        mut self,
        bounds: Rc<RefCell<Vec<Bounds<Pixels>>>>,
    ) -> Self {
        self.extra_inside_bounds_list = Some(bounds);
        self
    }

    /// Controls whether an outside mouse-down invokes `on_close` (defaults to `true`).
    pub fn dismiss_on_outside_click(mut self, dismiss: bool) -> Self {
        self.dismiss_on_outside_click = dismiss;
        self
    }

    /// Controls whether an outside mouse-down that dismisses the popover stops propagation
    /// (defaults to `true`). A left press on another activatable control is still delivered.
    pub fn consume_outside_press(mut self, consume: bool) -> Self {
        self.consume_outside_press = consume;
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

    fn build_frame(self, theme: Theme, density: Density) -> Frame {
        let base_frame = self.frame.unwrap_or_else(|| Frame::new(self.frame_tier));
        base_frame
            .into_popover_frame(
                self.surface,
                self.elevation,
                self.bordered,
                self.axis,
                self.align_center,
                self.justify_between,
                self.width,
                self.height,
                self.min_width,
                self.max_width,
                theme,
                density,
            )
            .children(self.children)
    }

    #[cfg(test)]
    pub(crate) fn resolved_frame_spec_for_test(
        self,
        theme: Theme,
        density: Density,
    ) -> (FrameTier, SurfaceKind, Option<Elevation>, bool, Axis) {
        self.build_frame(theme, density).popover_debug_spec()
    }
}

impl RenderOnce for Popover {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme.take(), self.density.take());
        let can_exit = !self.children.is_empty();
        let exit_dur = if can_exit {
            motion_duration(&theme, MotionDuration::Fast)
        } else {
            Duration::ZERO
        };
        let presence = use_presence(
            SharedString::from(format!("{}-presence", self.id)),
            self.open,
            exit_dur,
            window,
            cx,
        );
        if !presence.is_visible() {
            let trigger = self.trigger.take();
            if trigger.is_none() {
                return div().into_any_element();
            }
            // Closed triggers still register so a press can open them while another popup is up.
            return PopoverAnchorElement {
                trigger,
                explicit_anchor: None,
                trigger_bounds_cell: Rc::new(Cell::new(None)),
                popup: None,
                placement: PopoverPlacement::BottomLeft,
                gap: px(0.0),
                offset: Point::default(),
                margin: px(0.0),
                auto_flip: false,
                snap_to_window: false,
                priority: 0,
            }
            .into_any_element();
        }

        let trigger = self.trigger.take();
        let explicit_anchor = self.anchor_bounds;
        let id = self.id.clone();
        let placement = self.placement;
        let explicit_gap = self.gap;
        let offset = self.offset;
        let viewport_margin = self.viewport_margin;
        let auto_flip = self.auto_flip;
        let snap_to_window = self.snap_to_window;
        let priority = self.priority;
        let on_close = self.on_close.take();
        let extra_inside_bounds = self.extra_inside_bounds.take();
        let extra_inside_bounds_list = self.extra_inside_bounds_list.take();
        let dismiss_on_outside_click = self.dismiss_on_outside_click;
        let consume_outside_press = self.consume_outside_press;

        let frame = self.build_frame(theme.clone(), density);
        let gap = explicit_gap.unwrap_or_else(|| px(theme.frame.gap(FrameTier::Medium)));

        let client_inset = window.client_inset().unwrap_or(px(0.0));
        let effective_margin =
            viewport_margin.unwrap_or_else(|| px(layout::CHROME_GAP)) + client_inset;
        let max_vp_w = (window.viewport_size().width - effective_margin * 2.0).max(px(1.0));

        let trigger_bounds_cell: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));

        let mut popup_wrap = div()
            .id(SharedString::from(format!("{id}-popover")))
            .flex()
            .flex_col()
            .max_w(max_vp_w);

        if presence.is_entering() {
            popup_wrap = popup_wrap
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation());

            if let Some(close) = on_close {
                if dismiss_on_outside_click {
                    let trigger_bounds_out = trigger_bounds_cell.clone();
                    let extra_bounds_out = extra_inside_bounds;
                    let extra_bounds_list_out = extra_inside_bounds_list;
                    let close_out = close.clone();
                    popup_wrap = popup_wrap.on_mouse_down_out(move |ev, w, cx| {
                        if trigger_bounds_out
                            .get()
                            .is_some_and(|b| b.contains(&ev.position))
                        {
                            return;
                        }
                        if extra_bounds_out
                            .as_ref()
                            .and_then(|c| c.get())
                            .is_some_and(|b| b.contains(&ev.position))
                        {
                            return;
                        }
                        if extra_bounds_list_out
                            .as_ref()
                            .is_some_and(|list| list.borrow().iter().any(|b| b.contains(&ev.position)))
                        {
                            return;
                        }
                        stop_outside_press(ev.button, consume_outside_press, w, cx);
                        close_out(w, cx);
                    });
                }

                popup_wrap = popup_wrap.on_key_down(move |ev: &KeyDownEvent, w, cx| {
                    if ev.keystroke.key.as_str() == "escape" {
                        cx.stop_propagation();
                        close(w, cx);
                    }
                });
            }
        }

        popup_wrap = popup_wrap.child(with_presence_motion(
            frame,
            SharedString::from(format!("{id}-popover-motion")),
            presence,
            &theme,
            MotionDuration::Base,
            MotionDuration::Fast,
            placement.enter_slide_direction(),
        ));

        PopoverAnchorElement {
            trigger,
            explicit_anchor,
            trigger_bounds_cell,
            popup: Some(popup_wrap.into_any_element()),
            placement,
            gap,
            offset,
            margin: effective_margin,
            auto_flip,
            snap_to_window,
            priority,
        }
        .into_any_element()
    }
}

struct PopoverAnchorElement {
    trigger: Option<AnyElement>,
    explicit_anchor: Option<Bounds<Pixels>>,
    trigger_bounds_cell: Rc<Cell<Option<Bounds<Pixels>>>>,
    popup: Option<AnyElement>,
    placement: PopoverPlacement,
    gap: Pixels,
    offset: Point<Pixels>,
    margin: Pixels,
    auto_flip: bool,
    snap_to_window: bool,
    priority: usize,
}

impl Element for PopoverAnchorElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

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
        if let Some(trigger) = self.trigger.as_mut() {
            (trigger.request_layout(window, cx), ())
        } else {
            let layout_id = window.request_layout(
                Style {
                    position: Position::Absolute,
                    ..Style::default()
                },
                [],
                cx,
            );
            (layout_id, ())
        }
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(trigger) = self.trigger.as_mut() {
            trigger.prepaint(window, cx);
            self.trigger_bounds_cell.set(Some(bounds));
            remember_activatable_hitbox(bounds, window, cx);
        }

        let anchor = self.explicit_anchor.unwrap_or(bounds);
        if let Some(mut popup) = self.popup.take() {
            let popup_size = popup.layout_as_root(
                size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                window,
                cx,
            );
            let origin = compute_popover_origin(
                anchor,
                popup_size,
                self.placement,
                self.gap,
                self.offset,
                window.viewport_size(),
                self.margin,
                self.auto_flip,
                self.snap_to_window,
            );
            window.defer_draw(popup, origin, self.priority, None);
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(trigger) = self.trigger.as_mut() {
            trigger.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Bounds, point, px, size};
    use gpui_duckx_theme::{Density, Elevation, FrameTier, Theme};

    use super::{Popover, PopoverPlacement, compute_popover_origin};
    use crate::panel::{Axis, Frame, SurfaceKind};

    fn test_anchor() -> Bounds<gpui::Pixels> {
        Bounds::new(point(px(400.0), px(300.0)), size(px(100.0), px(40.0)))
    }

    fn test_popup() -> gpui::Size<gpui::Pixels> {
        size(px(160.0), px(60.0))
    }

    fn test_viewport() -> gpui::Size<gpui::Pixels> {
        size(px(1200.0), px(800.0))
    }

    #[test]
    fn computes_all_twelve_placements_around_anchor() {
        let anchor = test_anchor();
        let popup = test_popup();
        let vp = test_viewport();
        let gap = px(4.0);
        let margin = px(5.0);

        let expected = [
            (PopoverPlacement::TopLeft, point(px(400.0), px(236.0))),
            (PopoverPlacement::TopCenter, point(px(370.0), px(236.0))),
            (PopoverPlacement::TopRight, point(px(340.0), px(236.0))),
            (PopoverPlacement::BottomLeft, point(px(400.0), px(344.0))),
            (PopoverPlacement::BottomCenter, point(px(370.0), px(344.0))),
            (PopoverPlacement::BottomRight, point(px(340.0), px(344.0))),
            (PopoverPlacement::LeftTop, point(px(236.0), px(300.0))),
            (PopoverPlacement::LeftCenter, point(px(236.0), px(290.0))),
            (PopoverPlacement::LeftBottom, point(px(236.0), px(280.0))),
            (PopoverPlacement::RightTop, point(px(504.0), px(300.0))),
            (PopoverPlacement::RightCenter, point(px(504.0), px(290.0))),
            (PopoverPlacement::RightBottom, point(px(504.0), px(280.0))),
        ];

        for (placement, exp) in expected {
            let got = compute_popover_origin(
                anchor,
                popup,
                placement,
                gap,
                point(px(0.0), px(0.0)),
                vp,
                margin,
                true,
                true,
            );
            assert_eq!(got, exp, "mismatch for {placement:?}");
        }
    }

    #[test]
    fn point_anchored_origin_uses_zero_size_anchor() {
        let anchor = Bounds::new(point(px(300.0), px(250.0)), size(px(0.0), px(0.0)));
        let popup = size(px(120.0), px(50.0));
        let vp = test_viewport();

        let bottom_center = compute_popover_origin(
            anchor,
            popup,
            PopoverPlacement::BottomCenter,
            px(6.0),
            point(px(0.0), px(0.0)),
            vp,
            px(5.0),
            true,
            true,
        );
        assert_eq!(bottom_center, point(px(240.0), px(256.0)));

        let top_left = compute_popover_origin(
            anchor,
            popup,
            PopoverPlacement::TopLeft,
            px(6.0),
            point(px(4.0), px(-2.0)),
            vp,
            px(5.0),
            true,
            true,
        );
        assert_eq!(top_left, point(px(304.0), px(192.0)));
    }

    #[test]
    fn auto_flip_mirrors_when_primary_axis_overflows_and_respects_disable() {
        let vp = size(px(800.0), px(400.0));
        let popup = size(px(120.0), px(80.0));
        let margin = px(5.0);
        let gap = px(4.0);

        // Near bottom: BottomLeft flips to TopLeft.
        let near_bottom = Bounds::new(point(px(100.0), px(340.0)), size(px(80.0), px(30.0)));
        let flipped_up = compute_popover_origin(
            near_bottom,
            popup,
            PopoverPlacement::BottomLeft,
            gap,
            point(px(0.0), px(0.0)),
            vp,
            margin,
            true,
            true,
        );
        assert_eq!(flipped_up, point(px(100.0), px(256.0)));

        // Near top: TopCenter flips to BottomCenter.
        let near_top = Bounds::new(point(px(200.0), px(30.0)), size(px(80.0), px(30.0)));
        let flipped_down = compute_popover_origin(
            near_top,
            popup,
            PopoverPlacement::TopCenter,
            gap,
            point(px(0.0), px(0.0)),
            vp,
            margin,
            true,
            true,
        );
        assert_eq!(flipped_down, point(px(180.0), px(64.0)));

        // With auto_flip = false, near bottom clamps inside viewport instead of flipping.
        let clamped_no_flip = compute_popover_origin(
            near_bottom,
            popup,
            PopoverPlacement::BottomLeft,
            gap,
            point(px(0.0), px(0.0)),
            vp,
            margin,
            false,
            true,
        );
        assert_eq!(clamped_no_flip, point(px(100.0), px(315.0)));
    }

    #[test]
    fn snap_to_window_clamps_cross_axis_with_margin() {
        let vp = size(px(500.0), px(400.0));
        let popup = size(px(160.0), px(60.0));
        let margin = px(8.0);
        let gap = px(4.0);

        // Near right edge with TopLeft should stay above anchor and clamp X to 500 - 8 - 160 = 332.
        let near_right = Bounds::new(point(px(430.0), px(200.0)), size(px(50.0), px(30.0)));
        let clamped = compute_popover_origin(
            near_right,
            popup,
            PopoverPlacement::TopLeft,
            gap,
            point(px(0.0), px(0.0)),
            vp,
            margin,
            true,
            true,
        );
        assert_eq!(clamped, point(px(332.0), px(136.0)));

        // With snap_to_window = false, X stays un-clamped at 430.
        let unclamped = compute_popover_origin(
            near_right,
            popup,
            PopoverPlacement::TopLeft,
            gap,
            point(px(0.0), px(0.0)),
            vp,
            margin,
            true,
            false,
        );
        assert_eq!(unclamped, point(px(430.0), px(136.0)));
    }

    #[test]
    fn popover_frame_respects_explicit_transparent_and_upgrades_defaults() {
        let theme = Theme::duckx_light();
        let density = Density::Desktop;

        // Default Popover upgrades to Medium Floating bordered with Floating elevation.
        let default_spec = Popover::new("def").resolved_frame_spec_for_test(theme.clone(), density);
        assert_eq!(
            default_spec,
            (
                FrameTier::Medium,
                SurfaceKind::Floating,
                Some(Elevation::Floating),
                true,
                Axis::Column
            )
        );

        // Passing Frame::medium().row() upgrades surface/elevation/border to Floating while keeping Row.
        let row_spec = Popover::new("row")
            .frame(Frame::medium().row())
            .resolved_frame_spec_for_test(theme.clone(), density);
        assert_eq!(
            row_spec,
            (
                FrameTier::Medium,
                SurfaceKind::Floating,
                Some(Elevation::Floating),
                true,
                Axis::Row
            )
        );

        // Passing Frame::medium().transparent() preserves transparent non-bordered look.
        let transparent_spec = Popover::new("trans")
            .frame(Frame::medium().transparent())
            .resolved_frame_spec_for_test(theme.clone(), density);
        assert_eq!(
            transparent_spec,
            (
                FrameTier::Medium,
                SurfaceKind::Transparent,
                None,
                false,
                Axis::Column
            )
        );

        // Popover::at sets open = true and explicit zero-size bounds.
        let at_pop = Popover::at("pt", point(px(12.0), px(34.0)));
        assert!(at_pop.open);
        assert_eq!(
            at_pop.anchor_bounds,
            Some(Bounds::new(
                point(px(12.0), px(34.0)),
                size(px(0.0), px(0.0))
            ))
        );
    }

    #[test]
    fn placement_enter_slide_direction_covers_all_twelve_placements() {
        use crate::motion::SlideDirection;

        for p in [
            PopoverPlacement::TopLeft,
            PopoverPlacement::TopCenter,
            PopoverPlacement::TopRight,
        ] {
            assert_eq!(p.enter_slide_direction(), SlideDirection::Up);
        }
        for p in [
            PopoverPlacement::BottomLeft,
            PopoverPlacement::BottomCenter,
            PopoverPlacement::BottomRight,
        ] {
            assert_eq!(p.enter_slide_direction(), SlideDirection::Down);
        }
        for p in [
            PopoverPlacement::LeftTop,
            PopoverPlacement::LeftCenter,
            PopoverPlacement::LeftBottom,
        ] {
            assert_eq!(p.enter_slide_direction(), SlideDirection::Left);
        }
        for p in [
            PopoverPlacement::RightTop,
            PopoverPlacement::RightCenter,
            PopoverPlacement::RightBottom,
        ] {
            assert_eq!(p.enter_slide_direction(), SlideDirection::Right);
        }
    }
}
