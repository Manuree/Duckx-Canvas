//! Feedback & overlay primitives: Tooltip, Snackbar, ProgressBar, Modal, Badge (DESIGN.md §9.1).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnimationExt as _, AnyElement, AnyView, App, Context, CursorStyle, DispatchPhase, ElementId,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels,
    Point, Render, RenderOnce, SharedString, Size, Styled, Window, canvas, div, point, px, size,
};
use gpui_duckx_theme::{
    Color, Density, Elevation, FrameTier, MotionDuration, TextSize, Theme, layout,
};

use crate::button::{Button, ButtonSize};
use crate::icon::{Icon, IconVariant};
use crate::layout::Divider;
use crate::motion::{
    DEFAULT_SLIDE_DISTANCE_PX, SlideDirection, SpringPreset, enter_animation, enter_slide_offset,
    synced_loop_animation, with_enter_motion, with_exit_motion,
};
use crate::panel::{Frame, SurfaceKind};
use crate::text::Text;
use crate::theme_ext::{resolve_theme, to_hsla};

pub type ClickCallback = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TooltipPlacement {
    #[default]
    Right,
    Bottom,
}

/// Floating tooltip showing a title and optional shortcut/description (defaults to [`FrameTier::Medium`], DESIGN.md §9.1).
#[derive(Clone, IntoElement)]
pub struct Tooltip {
    title: SharedString,
    description: Option<SharedString>,
    placement: TooltipPlacement,
    frame_tier: FrameTier,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl Tooltip {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            description: None,
            placement: TooltipPlacement::Right,
            frame_tier: FrameTier::Medium,
            theme: None,
            density: None,
        }
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn placement(mut self, placement: TooltipPlacement) -> Self {
        self.placement = placement;
        self
    }

    /// Sets the outermost [`FrameTier`] of this tooltip (defaults to [`FrameTier::Medium`]).
    pub fn frame_tier(mut self, tier: FrameTier) -> Self {
        self.frame_tier = tier;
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

    /// Wraps this tooltip into a GPUI [`AnyView`] for `.tooltip(...)` builders.
    pub fn into_view(self, cx: &mut App) -> AnyView {
        cx.new(|_| TooltipView(self)).into()
    }
}

/// View wrapper so [`Tooltip`] can be returned from GPUI's `.tooltip(...)` closure.
pub struct TooltipView(pub Tooltip);

impl Render for TooltipView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().p(px(layout::CHROME_GAP)).child(self.0.clone())
    }
}

impl RenderOnce for Tooltip {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = theme.control_sizes(density);
        let has_desc = self.description.is_some();

        let enter_id: SharedString = format!("tooltip-enter-{}", self.title).into();
        let title_text = Text::new(self.title)
            .md()
            .medium()
            .primary()
            .nowrap()
            .theme(theme.clone());

        let slide = match self.placement {
            TooltipPlacement::Right => SlideDirection::Right,
            TooltipPlacement::Bottom => SlideDirection::Down,
        };
        let frame_theme = theme.clone();
        let tooltip_frame = match self.frame_tier {
            FrameTier::Medium => {
                let title_slot = div()
                    .h(px(sizes.chip))
                    .flex()
                    .items_center()
                    .pl(px(sizes.inset_x_compact))
                    .when(!has_desc, |d| d.pr(px(sizes.inset_x_compact)))
                    .child(title_text);

                let mut frame = Frame::medium()
                    .surface(SurfaceKind::Floating)
                    .bordered(true)
                    .elevation(Elevation::Floating)
                    .row()
                    .align_center()
                    .theme(theme.clone())
                    .density(density)
                    .child(title_slot);

                if let Some(desc) = self.description {
                    frame = frame.child(Badge::new(desc).mono().theme(theme).density(density));
                }

                frame
            }
            FrameTier::Large => {
                let title_slot = div()
                    .h(px(sizes.chip))
                    .flex()
                    .items_center()
                    .child(title_text);

                let mut inner = Frame::medium()
                    .transparent()
                    .row()
                    .align_center()
                    .theme(theme.clone())
                    .density(density)
                    .child(title_slot);

                if let Some(desc) = self.description {
                    inner = inner.child(
                        Badge::new(desc)
                            .mono()
                            .theme(theme.clone())
                            .density(density),
                    );
                }

                Frame::floating().theme(theme).density(density).child(inner)
            }
            FrameTier::Small => {
                let mut row = div()
                    .h(px(sizes.chip))
                    .px(px(sizes.inset_x_compact))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(theme.frame.gap(FrameTier::Small)))
                    .child(title_text);

                if let Some(desc) = self.description {
                    row = row.child(
                        Text::new(desc)
                            .xs()
                            .mono()
                            .muted()
                            .nowrap()
                            .theme(theme.clone()),
                    );
                }

                Frame::small()
                    .surface(SurfaceKind::Floating)
                    .bordered(true)
                    .elevation(Elevation::Floating)
                    .row()
                    .align_center()
                    .theme(theme)
                    .density(density)
                    .child(row)
            }
        };
        with_enter_motion(
            tooltip_frame,
            enter_id,
            &frame_theme,
            MotionDuration::Fast,
            slide,
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SnackbarKind {
    Success,
    Warning,
    Error,
    #[default]
    Info,
}

impl SnackbarKind {
    pub const ALL: [SnackbarKind; 4] = [
        SnackbarKind::Success,
        SnackbarKind::Warning,
        SnackbarKind::Error,
        SnackbarKind::Info,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SnackbarKind::Success => "Success",
            SnackbarKind::Warning => "Warning",
            SnackbarKind::Error => "Error",
            SnackbarKind::Info => "Info",
        }
    }

    pub fn icon_name(self) -> &'static str {
        match self {
            SnackbarKind::Success => "check",
            SnackbarKind::Warning => "alert-triangle",
            SnackbarKind::Error => "alert-circle",
            SnackbarKind::Info => "info-circle",
        }
    }

    pub fn accent(self, theme: &Theme) -> Color {
        match self {
            SnackbarKind::Success => theme.status.success,
            SnackbarKind::Warning => theme.status.warning,
            SnackbarKind::Error => theme.status.error,
            SnackbarKind::Info => theme.status.info,
        }
    }
}

/// Floating toast notification (`Success | Warning | Error | Info`, DESIGN.md §9.1).
#[derive(IntoElement)]
pub struct Snackbar {
    id: Option<ElementId>,
    exiting: bool,
    kind: SnackbarKind,
    message: SharedString,
    action_label: Option<SharedString>,
    on_action: Option<ClickCallback>,
    on_dismiss: Option<ClickCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl Snackbar {
    pub fn new(kind: SnackbarKind, message: impl Into<SharedString>) -> Self {
        Self {
            id: None,
            exiting: false,
            kind,
            message: message.into(),
            action_label: None,
            on_action: None,
            on_dismiss: None,
            theme: None,
            density: None,
        }
    }

    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Plays the subtle fade + slide exit transition instead of the enter transition.
    pub fn exiting(mut self, exiting: bool) -> Self {
        self.exiting = exiting;
        self
    }

    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        cb: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.action_label = Some(label.into());
        self.on_action = Some(Rc::new(cb));
        self
    }

    pub fn on_dismiss(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(cb));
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

impl RenderOnce for Snackbar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = theme.control_sizes(density);
        let accent = self.kind.accent(&theme);
        let enter_id = self.id.unwrap_or_else(|| {
            ElementId::Name(SharedString::from(format!(
                "snackbar-{:?}-{}",
                self.kind, self.message
            )))
        });

        let mut row = Frame::medium()
            .transparent()
            .row()
            .align_center()
            .fill_width()
            .theme(theme.clone())
            .density(density)
            .child(
                div()
                    .w(px(sizes.chip))
                    .h(px(sizes.chip))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(theme.frame.radius(FrameTier::Small)))
                    .bg(to_hsla(accent.opacity(0.16)))
                    .child(
                        Icon::new(self.kind.icon_name())
                            .size(px(sizes.icon_small))
                            .color(accent)
                            .theme(theme.clone()),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Text::new(self.message).md().primary().theme(theme.clone())),
            );

        if let Some(action_label) = self.action_label {
            let mut action_btn = Button::new(action_label.clone())
                .id(SharedString::from(format!("snackbar-act-{action_label}")))
                .compact()
                .ghost()
                .theme(theme.clone())
                .density(density);
            if let Some(cb) = self.on_action {
                action_btn = action_btn.on_click(move |w, cx| cb(w, cx));
            }
            row = row.child(action_btn);
        }

        if let Some(dismiss) = self.on_dismiss {
            row = row.child(
                Button::close()
                    .id("snackbar-dismiss")
                    .compact()
                    .ghost()
                    .on_click(move |w, cx| dismiss(w, cx))
                    .theme(theme.clone())
                    .density(density),
            );
        }

        let frame = Frame::large()
            .surface(SurfaceKind::Snackbar)
            .elevation(Elevation::Floating)
            .theme(theme.clone())
            .density(density)
            .child(row);
        if self.exiting {
            with_exit_motion(
                frame,
                SharedString::from(format!("{enter_id}-exit")),
                &theme,
                MotionDuration::Fast,
                SlideDirection::Up,
            )
        } else {
            with_enter_motion(frame, enter_id, &theme, MotionDuration::Base, SlideDirection::Up)
        }
    }
}

/// Visible `(left, width)` fractions of the sliding indeterminate bar for `phase` (`0.0..1.0`).
///
/// The bar is geometrically intersected with the track instead of relying on
/// `overflow_hidden`, because GPUI content masks are rectangular and would drop the
/// track's corner radius where the bar is cut off.
fn indeterminate_segment(phase: f32) -> (f32, f32) {
    const BAR: f32 = 0.35;
    let left = -BAR + phase * (1.0 + BAR);
    let start = left.max(0.0);
    let end = (left + BAR).min(1.0);
    (start, (end - start).max(0.0))
}

/// Progress bar using `frame.radius_min` (`2px`, DESIGN.md §3.3).
#[derive(IntoElement)]
pub struct ProgressBar {
    id: Option<ElementId>,
    progress: f32,
    indeterminate_phase: Option<f32>,
    indeterminate_auto: bool,
    label: Option<SharedString>,
    show_percent: bool,
    width: Option<gpui::Pixels>,
    color: Option<Color>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl ProgressBar {
    pub fn new(progress: f32) -> Self {
        Self {
            id: None,
            progress: progress.clamp(0.0, 1.0),
            indeterminate_phase: None,
            indeterminate_auto: false,
            label: None,
            show_percent: true,
            width: None,
            color: None,
            theme: None,
            density: None,
        }
    }

    /// Indeterminate sliding progress bar driven by a normalized animation phase (`0.0..1.0`).
    pub fn indeterminate(phase: f32) -> Self {
        Self {
            id: None,
            progress: 0.0,
            indeterminate_phase: Some(phase),
            indeterminate_auto: false,
            label: None,
            show_percent: false,
            width: None,
            color: None,
            theme: None,
            density: None,
        }
    }

    /// Indeterminate sliding progress bar driven by a phase-locked 60 FPS GPUI animation.
    pub fn indeterminate_auto(id: impl Into<ElementId>) -> Self {
        Self {
            id: Some(id.into()),
            progress: 0.0,
            indeterminate_phase: None,
            indeterminate_auto: true,
            label: None,
            show_percent: false,
            width: None,
            color: None,
            theme: None,
            density: None,
        }
    }

    /// Assigns an element ID, enabling smooth spring transitions for determinate progress updates.
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Switches this bar into self-animated indeterminate mode keyed by `id`.
    pub fn with_indeterminate_auto(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self.indeterminate_phase = None;
        self.indeterminate_auto = true;
        self.show_percent = false;
        self
    }

    pub fn with_indeterminate(mut self, phase: Option<f32>) -> Self {
        self.indeterminate_phase = phase;
        if phase.is_some() {
            self.indeterminate_auto = false;
            self.show_percent = false;
        }
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn show_percent(mut self, show: bool) -> Self {
        self.show_percent = show;
        self
    }

    pub fn width(mut self, w: gpui::Pixels) -> Self {
        self.width = Some(w);
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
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

impl RenderOnce for ProgressBar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = theme.control_sizes(density);
        let fill_color = self.color.unwrap_or(theme.accent);
        let radius = px(theme.frame.radius_min);
        let pct = (self.progress * 100.0).round() as u32;

        let mut root = div().flex().flex_col().gap(px(theme.frame.medium.padding));
        if let Some(w) = self.width {
            root = root.w(w);
        } else {
            root = root.w_full();
        }

        let show_percent =
            self.show_percent && self.indeterminate_phase.is_none() && !self.indeterminate_auto;
        if self.label.is_some() || show_percent {
            let mut header = div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between();
            if let Some(lbl) = self.label {
                header = header.child(Text::new(lbl).sm().secondary().theme(theme.clone()));
            } else {
                header = header.child(div());
            }
            if show_percent {
                header = header.child(
                    Text::new(format!("{pct}%"))
                        .sm()
                        .mono()
                        .muted()
                        .theme(theme.clone()),
                );
            }
            root = root.child(header);
        }

        let track = if self.indeterminate_auto {
            let anim_id = self
                .id
                .unwrap_or_else(|| ElementId::Name("progress-indet-auto".into()));
            div()
                .relative()
                .w_full()
                .h(px(sizes.slider_rail))
                .rounded(radius)
                .bg(to_hsla(theme.scrollbar.track))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .rounded(radius)
                        .bg(to_hsla(fill_color))
                        .with_animation(
                            anim_id,
                            synced_loop_animation(Duration::from_millis(1400)),
                            |el, phase| {
                                let (start, len) = indeterminate_segment(phase);
                                el.left(gpui::relative(start)).w(gpui::relative(len))
                            },
                        ),
                )
        } else if let Some(phase) = self.indeterminate_phase {
            let phase = if phase.is_finite() {
                phase.rem_euclid(1.0)
            } else {
                0.0
            };
            div()
                .relative()
                .w_full()
                .h(px(sizes.slider_rail))
                .rounded(radius)
                .bg(to_hsla(theme.scrollbar.track))
                .child({
                    let (start, len) = indeterminate_segment(phase);
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(gpui::relative(start))
                        .w(gpui::relative(len))
                        .rounded(radius)
                        .bg(to_hsla(fill_color))
                })
        } else if let Some(id) = self.id {
            let fill_id: SharedString = format!("{id}-fill").into();
            div()
                .w_full()
                .h(px(sizes.slider_rail))
                .rounded(radius)
                .bg(to_hsla(theme.scrollbar.track))
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .rounded(radius)
                        .bg(to_hsla(fill_color))
                        .with_spring(
                            fill_id,
                            SpringPreset::Smooth.animation(self.progress),
                            |el, v: f32| el.w(gpui::relative(v.clamp(0.0, 1.0))),
                        ),
                )
        } else {
            div()
                .w_full()
                .h(px(sizes.slider_rail))
                .rounded(radius)
                .bg(to_hsla(theme.scrollbar.track))
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .rounded(radius)
                        .bg(to_hsla(fill_color))
                        .w(gpui::relative(self.progress)),
                )
        };

        root.child(track)
    }
}

/// Compact chip / badge (`22px` desktop, `FrameTier::Small` radius).
#[derive(IntoElement)]
pub struct Badge {
    label: SharedString,
    icon: Option<SharedString>,
    icon_variant: IconVariant,
    icon_spin: bool,
    color: Option<Color>,
    filled: bool,
    mono: bool,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl Badge {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            icon_variant: IconVariant::Outline,
            icon_spin: false,
            color: None,
            filled: false,
            mono: false,
            theme: None,
            density: None,
        }
    }

    pub fn icon(mut self, name: impl Into<SharedString>) -> Self {
        self.icon = Some(name.into());
        self
    }

    pub fn icon_variant(mut self, variant: IconVariant) -> Self {
        self.icon_variant = variant;
        self
    }

    /// Spins the badge's leading icon clockwise in the scene (honoring reduced motion).
    pub fn icon_spin(mut self, spin: bool) -> Self {
        self.icon_spin = spin;
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    pub fn filled(mut self, filled: bool) -> Self {
        self.filled = filled;
        self
    }

    pub fn mono(mut self) -> Self {
        self.mono = true;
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

impl RenderOnce for Badge {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = theme.control_sizes(density);
        let tint = self.color.unwrap_or(theme.accent);
        let (bg, border, fg) = if self.filled {
            (tint.opacity(0.18), tint.opacity(0.45), tint)
        } else {
            (theme.field.bg, theme.border, theme.text.secondary)
        };

        let mut d = div()
            .h(px(sizes.chip))
            .max_w_full()
            .overflow_hidden()
            .px(px(sizes.inset_x_compact))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(theme.frame.gap(FrameTier::Small)))
            .rounded(px(theme.frame.radius(FrameTier::Small)))
            .bg(to_hsla(bg))
            .border_1()
            .border_color(to_hsla(border));

        if let Some(ic) = self.icon {
            d = d.child(
                div().flex_shrink_0().child(
                    Icon::new(ic)
                        .variant(self.icon_variant)
                        .spin(self.icon_spin)
                        .size(px(sizes.icon_xs))
                        .color(fg)
                        .theme(theme.clone()),
                ),
            );
        }

        let mut text = Text::new(self.label)
            .size(TextSize::Xs)
            .medium()
            .color(fg)
            .nowrap()
            .truncate()
            .theme(theme);
        if self.mono {
            text = text.mono();
        }
        d.child(div().min_w_0().overflow_hidden().child(text))
    }
}

/// Callback invoked when a floating [`Modal`] moves, resizes, or finishes a drag.
pub type ModalGeometryCallback = Rc<dyn Fn(ModalGeometry, &mut Window, &mut App)>;
/// Callback invoked on left mouse-down over the modal shell.
pub type ModalMouseDownCallback = Rc<dyn Fn(&MouseDownEvent, &mut Window, &mut App)>;

/// Active drag interaction kind for a floating [`Modal`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModalDragKind {
    Move,
    ResizeLeft,
    ResizeRight,
    ResizeTop,
    ResizeBottom,
    ResizeTopLeft,
    ResizeTopRight,
    ResizeBottomLeft,
    ResizeBottomRight,
}

impl ModalDragKind {
    const RESIZE_GRIPS: [ModalDragKind; 8] = [
        ModalDragKind::ResizeLeft,
        ModalDragKind::ResizeRight,
        ModalDragKind::ResizeTop,
        ModalDragKind::ResizeBottom,
        ModalDragKind::ResizeTopLeft,
        ModalDragKind::ResizeTopRight,
        ModalDragKind::ResizeBottomLeft,
        ModalDragKind::ResizeBottomRight,
    ];

    /// Cursor displayed when hovering the drag target before pressing.
    pub fn hover_cursor(self) -> CursorStyle {
        match self {
            ModalDragKind::Move => CursorStyle::OpenHand,
            ModalDragKind::ResizeLeft | ModalDragKind::ResizeRight => CursorStyle::ResizeLeftRight,
            ModalDragKind::ResizeTop | ModalDragKind::ResizeBottom => CursorStyle::ResizeUpDown,
            ModalDragKind::ResizeTopLeft | ModalDragKind::ResizeBottomRight => {
                CursorStyle::ResizeUpLeftDownRight
            }
            ModalDragKind::ResizeTopRight | ModalDragKind::ResizeBottomLeft => {
                CursorStyle::ResizeUpRightDownLeft
            }
        }
    }

    /// Cursor displayed across the window while the drag is active.
    pub fn active_cursor(self) -> CursorStyle {
        match self {
            ModalDragKind::Move => CursorStyle::ClosedHand,
            other => other.hover_cursor(),
        }
    }
}

/// Snapshot captured at the start of a modal move or resize drag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModalDrag {
    pub kind: ModalDragKind,
    pub start_cursor: Point<Pixels>,
    pub start_position: Point<Pixels>,
    pub start_size: Size<Pixels>,
}

fn resize_axis(
    start_pos: Pixels,
    start_len: Pixels,
    delta: Pixels,
    min_len: Pixels,
    max_len: Option<Pixels>,
    viewport_len: Pixels,
    from_leading_edge: bool,
) -> (Pixels, Pixels) {
    let min_len = min_len.max(px(1.0));
    if from_leading_edge {
        let trailing = start_pos + start_len;
        let avail = trailing.max(min_len);
        let upper = max_len.map_or(avail, |m| avail.min(m)).max(min_len);
        let new_len = (start_len - delta).clamp(min_len, upper);
        ((trailing - new_len).max(px(0.0)), new_len)
    } else {
        let avail = (viewport_len - start_pos).max(min_len);
        let upper = max_len.map_or(avail, |m| avail.min(m)).max(min_len);
        let new_len = (start_len + delta).clamp(min_len, upper);
        (start_pos, new_len)
    }
}

/// Position, size, constraints, and active drag state for a floating [`Modal`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModalGeometry {
    pub position: Point<Pixels>,
    pub size: Size<Pixels>,
    pub min_size: Size<Pixels>,
    pub max_size: Option<Size<Pixels>>,
    pub drag: Option<ModalDrag>,
}

impl ModalGeometry {
    pub fn new(position: Point<Pixels>, modal_size: Size<Pixels>) -> Self {
        Self {
            position,
            size: modal_size,
            min_size: modal_size,
            max_size: None,
            drag: None,
        }
    }

    /// Creates a modal geometry centered in `viewport`, inset by `MODAL_VIEWPORT_PADDING`
    /// (`40px`) when constrained, while never dropping below `min_size`.
    pub fn centered(
        viewport: Size<Pixels>,
        preferred_size: Size<Pixels>,
        min_size: Size<Pixels>,
    ) -> Self {
        let pad = px(layout::MODAL_VIEWPORT_PADDING);
        let min_w = min_size.width.max(px(1.0));
        let min_h = min_size.height.max(px(1.0));
        let max_w = (viewport.width - pad * 2.0).max(min_w);
        let max_h = (viewport.height - pad * 2.0).max(min_h);
        let modal_size = size(
            preferred_size.width.clamp(min_w, max_w),
            preferred_size.height.clamp(min_h, max_h),
        );
        let position = point(
            ((viewport.width - modal_size.width) * 0.5).max(px(0.0)),
            ((viewport.height - modal_size.height) * 0.5).max(px(0.0)),
        );
        Self {
            position,
            size: modal_size,
            min_size: size(min_w, min_h),
            max_size: None,
            drag: None,
        }
    }

    pub fn min_size(mut self, min_size: Size<Pixels>) -> Self {
        self.min_size = min_size;
        self
    }

    pub fn max_size(mut self, max_size: Size<Pixels>) -> Self {
        self.max_size = Some(max_size);
        self
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn active_drag_kind(&self) -> Option<ModalDragKind> {
        self.drag.map(|d| d.kind)
    }

    pub fn begin_drag(&mut self, kind: ModalDragKind, cursor: Point<Pixels>) {
        self.drag = Some(ModalDrag {
            kind,
            start_cursor: cursor,
            start_position: self.position,
            start_size: self.size,
        });
    }

    /// Updates position and/or size from the current window-relative cursor, clamped to `viewport`.
    pub fn update_drag(&mut self, cursor: Point<Pixels>, viewport: Size<Pixels>) {
        let Some(drag) = self.drag else {
            return;
        };
        let dx = cursor.x - drag.start_cursor.x;
        let dy = cursor.y - drag.start_cursor.y;
        let max_w = self.max_size.map(|m| m.width);
        let max_h = self.max_size.map(|m| m.height);

        match drag.kind {
            ModalDragKind::Move => {
                let max_x = (viewport.width - self.size.width).max(px(0.0));
                let max_y = (viewport.height - self.size.height).max(px(0.0));
                self.position = point(
                    (drag.start_position.x + dx).clamp(px(0.0), max_x),
                    (drag.start_position.y + dy).clamp(px(0.0), max_y),
                );
            }
            ModalDragKind::ResizeLeft => {
                let (x, w) = resize_axis(
                    drag.start_position.x,
                    drag.start_size.width,
                    dx,
                    self.min_size.width,
                    max_w,
                    viewport.width,
                    true,
                );
                self.position.x = x;
                self.size.width = w;
            }
            ModalDragKind::ResizeRight => {
                let (x, w) = resize_axis(
                    drag.start_position.x,
                    drag.start_size.width,
                    dx,
                    self.min_size.width,
                    max_w,
                    viewport.width,
                    false,
                );
                self.position.x = x;
                self.size.width = w;
            }
            ModalDragKind::ResizeTop => {
                let (y, h) = resize_axis(
                    drag.start_position.y,
                    drag.start_size.height,
                    dy,
                    self.min_size.height,
                    max_h,
                    viewport.height,
                    true,
                );
                self.position.y = y;
                self.size.height = h;
            }
            ModalDragKind::ResizeBottom => {
                let (y, h) = resize_axis(
                    drag.start_position.y,
                    drag.start_size.height,
                    dy,
                    self.min_size.height,
                    max_h,
                    viewport.height,
                    false,
                );
                self.position.y = y;
                self.size.height = h;
            }
            ModalDragKind::ResizeTopLeft => {
                let (x, w) = resize_axis(
                    drag.start_position.x,
                    drag.start_size.width,
                    dx,
                    self.min_size.width,
                    max_w,
                    viewport.width,
                    true,
                );
                let (y, h) = resize_axis(
                    drag.start_position.y,
                    drag.start_size.height,
                    dy,
                    self.min_size.height,
                    max_h,
                    viewport.height,
                    true,
                );
                self.position = point(x, y);
                self.size = size(w, h);
            }
            ModalDragKind::ResizeTopRight => {
                let (x, w) = resize_axis(
                    drag.start_position.x,
                    drag.start_size.width,
                    dx,
                    self.min_size.width,
                    max_w,
                    viewport.width,
                    false,
                );
                let (y, h) = resize_axis(
                    drag.start_position.y,
                    drag.start_size.height,
                    dy,
                    self.min_size.height,
                    max_h,
                    viewport.height,
                    true,
                );
                self.position = point(x, y);
                self.size = size(w, h);
            }
            ModalDragKind::ResizeBottomLeft => {
                let (x, w) = resize_axis(
                    drag.start_position.x,
                    drag.start_size.width,
                    dx,
                    self.min_size.width,
                    max_w,
                    viewport.width,
                    true,
                );
                let (y, h) = resize_axis(
                    drag.start_position.y,
                    drag.start_size.height,
                    dy,
                    self.min_size.height,
                    max_h,
                    viewport.height,
                    false,
                );
                self.position = point(x, y);
                self.size = size(w, h);
            }
            ModalDragKind::ResizeBottomRight => {
                let (x, w) = resize_axis(
                    drag.start_position.x,
                    drag.start_size.width,
                    dx,
                    self.min_size.width,
                    max_w,
                    viewport.width,
                    false,
                );
                let (y, h) = resize_axis(
                    drag.start_position.y,
                    drag.start_size.height,
                    dy,
                    self.min_size.height,
                    max_h,
                    viewport.height,
                    false,
                );
                self.position = point(x, y);
                self.size = size(w, h);
            }
        }
    }

    pub fn end_drag(&mut self) {
        self.drag = None;
    }

    /// Clamps size and position into `viewport` while honoring `min_size` and `max_size`.
    pub fn clamp_to_viewport(&mut self, viewport: Size<Pixels>) {
        let min_w = self.min_size.width.max(px(1.0));
        let min_h = self.min_size.height.max(px(1.0));
        let vp_w = viewport.width.max(min_w);
        let vp_h = viewport.height.max(min_h);
        let upper_w = self.max_size.map_or(vp_w, |m| vp_w.min(m.width)).max(min_w);
        let upper_h = self
            .max_size
            .map_or(vp_h, |m| vp_h.min(m.height))
            .max(min_h);
        self.size = size(
            self.size.width.clamp(min_w, upper_w),
            self.size.height.clamp(min_h, upper_h),
        );
        let max_x = (viewport.width - self.size.width).max(px(0.0));
        let max_y = (viewport.height - self.size.height).max(px(0.0));
        self.position = point(
            self.position.x.clamp(px(0.0), max_x),
            self.position.y.clamp(px(0.0), max_y),
        );
    }
}

fn attach_drag_handlers(
    el: gpui::Div,
    kind: ModalDragKind,
    base_geom: ModalGeometry,
    on_change: &ModalGeometryCallback,
) -> gpui::Div {
    let same_frame_drag = Rc::new(Cell::new(None::<ModalGeometry>));
    let on_down = on_change.clone();
    let down_state = same_frame_drag.clone();
    let on_up = on_change.clone();
    let up_state = same_frame_drag.clone();
    let on_up_out = on_change.clone();
    let up_out_state = same_frame_drag;

    el.on_mouse_down(MouseButton::Left, move |ev, window, cx| {
        cx.stop_propagation();
        let mut next = base_geom;
        next.begin_drag(kind, ev.position);
        down_state.set(Some(next));
        on_down(next, window, cx);
    })
    .on_mouse_up(MouseButton::Left, move |_, window, cx| {
        if let Some(mut next) = up_state.take() {
            cx.stop_propagation();
            next.end_drag();
            on_up(next, window, cx);
        }
    })
    .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
        if let Some(mut next) = up_out_state.take() {
            next.end_drag();
            on_up_out(next, window, cx);
        }
    })
}

fn modal_resize_grip(
    kind: ModalDragKind,
    base_geom: ModalGeometry,
    on_change: &ModalGeometryCallback,
) -> gpui::Div {
    let edge = px(layout::MODAL_EDGE_GRIP);
    let top_edge = px(layout::MODAL_TOP_EDGE_GRIP);
    let top_corner = px(layout::MODAL_TOP_CORNER_GRIP);
    let corner = px(layout::MODAL_CORNER_GRIP);

    let grip = match kind {
        ModalDragKind::ResizeLeft => div().top_0().left_0().w(edge).h_full(),
        ModalDragKind::ResizeRight => div().top_0().right_0().w(edge).h_full(),
        ModalDragKind::ResizeTop => div().top_0().left_0().w_full().h(top_edge),
        ModalDragKind::ResizeBottom => div().bottom_0().left_0().w_full().h(edge),
        ModalDragKind::ResizeTopLeft => div().top_0().left_0().w(top_corner).h(top_corner),
        ModalDragKind::ResizeTopRight => div().top_0().right_0().w(top_corner).h(top_corner),
        ModalDragKind::ResizeBottomLeft => div().bottom_0().left_0().w(corner).h(corner),
        ModalDragKind::ResizeBottomRight => div().bottom_0().right_0().w(corner).h(corner),
        ModalDragKind::Move => div(),
    }
    .absolute()
    .cursor(kind.hover_cursor());

    attach_drag_handlers(grip, kind, base_geom, on_change)
}

/// Modal shell (`FrameTier::Large`, `Elevation::Modal`, DESIGN.md §9.1).
///
/// Supports both static inline placement and non-blocking floating placement
/// (via `.floating(ModalGeometry)` + `.on_geometry_change(...)`) with header
/// drag-to-move and edge/corner resizing. Body children should be
/// [`Frame::medium()`] sections so `Large → Medium → Small` Nested Curves hold
/// without double padding.
#[derive(IntoElement)]
pub struct Modal {
    id: Option<SharedString>,
    title: SharedString,
    subtitle: Option<SharedString>,
    icon: Option<SharedString>,
    icon_color: Option<Color>,
    width: gpui::Pixels,
    height: Option<gpui::Pixels>,
    compact_header: bool,
    fill_body: Option<bool>,
    title_actions: Vec<AnyElement>,
    tab_bar: Option<AnyElement>,
    body: Vec<AnyElement>,
    leading: Vec<AnyElement>,
    actions: Vec<AnyElement>,
    overlays: Vec<AnyElement>,
    geometry: Option<ModalGeometry>,
    draggable: bool,
    resizable: bool,
    on_close: Option<ClickCallback>,
    on_geometry_change: Option<ModalGeometryCallback>,
    on_shell_mouse_down: Option<ModalMouseDownCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl Modal {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            id: None,
            title: title.into(),
            subtitle: None,
            icon: None,
            icon_color: None,
            width: px(460.0),
            height: None,
            compact_header: false,
            fill_body: None,
            title_actions: Vec::new(),
            tab_bar: None,
            body: Vec::new(),
            leading: Vec::new(),
            actions: Vec::new(),
            overlays: Vec::new(),
            geometry: None,
            draggable: true,
            resizable: true,
            on_close: None,
            on_geometry_change: None,
            on_shell_mouse_down: None,
            theme: None,
            density: None,
        }
    }

    pub fn id(mut self, id: impl Into<SharedString>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn icon_color(mut self, color: Color) -> Self {
        self.icon_color = Some(color);
        self
    }

    pub fn width(mut self, w: gpui::Pixels) -> Self {
        self.width = w;
        self
    }

    pub fn height(mut self, h: gpui::Pixels) -> Self {
        self.height = Some(h);
        self
    }

    pub fn compact_header(mut self, compact: bool) -> Self {
        self.compact_header = compact;
        self
    }

    pub fn fill_body(mut self, fill: bool) -> Self {
        self.fill_body = Some(fill);
        self
    }

    pub fn title_action(mut self, el: impl IntoElement) -> Self {
        self.title_actions.push(el.into_any_element());
        self
    }

    pub fn tab_bar(mut self, el: impl IntoElement) -> Self {
        self.tab_bar = Some(el.into_any_element());
        self
    }

    pub fn child(mut self, el: impl IntoElement) -> Self {
        self.body.push(el.into_any_element());
        self
    }

    /// Footer content placed at the leading edge, opposite [`.action`](Self::action).
    pub fn leading(mut self, el: impl IntoElement) -> Self {
        self.leading.push(el.into_any_element());
        self
    }

    pub fn action(mut self, el: impl IntoElement) -> Self {
        self.actions.push(el.into_any_element());
        self
    }

    pub fn overlay(mut self, el: impl IntoElement) -> Self {
        self.overlays.push(el.into_any_element());
        self
    }

    pub fn overlays(mut self, els: impl IntoIterator<Item = impl IntoElement>) -> Self {
        self.overlays
            .extend(els.into_iter().map(IntoElement::into_any_element));
        self
    }

    /// Enables floating placement at `geometry` with title-drag move and edge/corner resize.
    pub fn floating(mut self, geometry: ModalGeometry) -> Self {
        self.geometry = Some(geometry);
        self
    }

    pub fn draggable(mut self, draggable: bool) -> Self {
        self.draggable = draggable;
        self
    }

    pub fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    pub fn on_close(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(cb));
        self
    }

    pub fn on_geometry_change(
        mut self,
        cb: impl Fn(ModalGeometry, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_geometry_change = Some(Rc::new(cb));
        self
    }

    pub fn on_shell_mouse_down(
        mut self,
        cb: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_shell_mouse_down = Some(Rc::new(cb));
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

impl RenderOnce for Modal {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = theme.control_sizes(density);
        let is_floating = self.geometry.is_some();
        let fill_body = self
            .fill_body
            .unwrap_or(is_floating || self.height.is_some());

        let mut title_row = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(theme.frame.gap(FrameTier::Medium)));

        if let Some(icon_name) = self.icon {
            let icon_size = if self.compact_header {
                sizes.icon_small
            } else {
                sizes.icon
            };
            title_row = title_row.child(
                div().flex_shrink_0().child(
                    Icon::new(icon_name)
                        .size(px(icon_size))
                        .color(self.icon_color.unwrap_or(theme.text.primary))
                        .theme(theme.clone()),
                ),
            );
        }

        title_row = title_row.child(
            div().flex_1().min_w_0().child(
                Text::new(self.title.clone())
                    .size(if self.compact_header {
                        TextSize::Md
                    } else {
                        TextSize::Lg
                    })
                    .semibold()
                    .primary()
                    .truncate()
                    .theme(theme.clone()),
            ),
        );

        let close_id: SharedString = match self.id {
            Some(ref id) => SharedString::from(format!("{id}-close")),
            None => SharedString::from(format!("modal-close-{}", self.title)),
        };

        let close_size = match density {
            Density::Desktop => ButtonSize::Medium,
            Density::Touch => ButtonSize::Large,
        };

        let mut close_btn = Button::close()
            .id(close_id)
            .size(close_size)
            .ghost()
            .theme(theme.clone())
            .density(density);
        if let Some(cb) = self.on_close {
            close_btn = close_btn.on_click(move |w, cx| cb(w, cx));
        }

        let right_cluster = div()
            .flex()
            .flex_row()
            .items_center()
            .flex_shrink_0()
            .gap(px(theme.frame.gap(FrameTier::Small)))
            .cursor(CursorStyle::Arrow)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(self.title_actions)
            .child(close_btn);

        let top_row = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(theme.frame.gap(FrameTier::Medium)))
            .child(title_row)
            .child(right_cluster);

        let header_frame = Frame::medium()
            .transparent()
            .col()
            .fill_width()
            .theme(theme.clone())
            .density(density)
            .child(top_row)
            .when_some(self.subtitle, |f, sub| {
                f.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .child(Text::new(sub).sm().muted().truncate().theme(theme.clone())),
                )
            });

        let header = if let (Some(geom), Some(on_change)) =
            (self.geometry, self.on_geometry_change.as_ref())
            && self.draggable
        {
            let active_cursor = if geom.active_drag_kind() == Some(ModalDragKind::Move) {
                ModalDragKind::Move.active_cursor()
            } else {
                ModalDragKind::Move.hover_cursor()
            };
            attach_drag_handlers(
                div().w_full().flex_shrink_0().cursor(active_cursor),
                ModalDragKind::Move,
                geom,
                on_change,
            )
            .child(header_frame)
            .into_any_element()
        } else {
            div()
                .w_full()
                .flex_shrink_0()
                .child(header_frame)
                .into_any_element()
        };

        let mut shell = Frame::large()
            .surface(SurfaceKind::Modal)
            .elevation(Elevation::Modal)
            .theme(theme.clone())
            .density(density);

        if is_floating {
            shell = shell.fill_width().fill_height();
        } else {
            shell = shell.width(self.width).max_w_full();
            if let Some(h) = self.height {
                shell = shell.height(h);
            }
        }

        shell = shell.child(header).child(
            div()
                .w_full()
                .flex_shrink_0()
                .child(Divider::horizontal().theme(theme.clone())),
        );

        if let Some(tabs) = self.tab_bar {
            shell = shell
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .flex_shrink_0()
                        .child(tabs),
                )
                .child(
                    div()
                        .w_full()
                        .flex_shrink_0()
                        .child(Divider::horizontal().theme(theme.clone())),
                );
        }

        if fill_body {
            let body_wrap = div()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(theme.frame.gap(FrameTier::Large)))
                .children(self.body);
            shell = shell.child(body_wrap);
        } else {
            shell = shell.children(self.body);
        }

        if !self.actions.is_empty() || !self.leading.is_empty() {
            let footer = Frame::medium()
                .transparent()
                .row()
                .align_center()
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .children(self.leading)
                .child(div().flex_1())
                .children(self.actions);
            shell = shell
                .child(
                    div()
                        .w_full()
                        .flex_shrink_0()
                        .child(Divider::horizontal().theme(theme.clone())),
                )
                .child(div().w_full().flex_shrink_0().child(footer));
        }

        let modal_id = self.id.clone().unwrap_or_else(|| self.title.clone());
        let enter_id: SharedString = format!("{modal_id}-enter").into();

        if let Some(geometry) = self.geometry {
            let is_dragging = geometry.is_dragging();
            let on_geometry_change = self.on_geometry_change;

            let bounds_tracker = on_geometry_change.as_ref().map(|on_change| {
                let tracker_geom = geometry;
                let tracker_cb = on_change.clone();
                canvas(
                    |bounds, _, _| bounds,
                    move |bounds, _, window, _| {
                        if let Some(drag) = tracker_geom.drag {
                            window.set_window_cursor_style(drag.kind.active_cursor());
                            let container_size =
                                if bounds.size.width > px(0.0) && bounds.size.height > px(0.0) {
                                    bounds.size
                                } else {
                                    window.viewport_size()
                                };
                            let active = Rc::new(Cell::new(true));
                            let latest_geom = Rc::new(Cell::new(tracker_geom));

                            let move_active = active.clone();
                            let move_geom = latest_geom.clone();
                            let move_cb = tracker_cb.clone();
                            window.on_mouse_event::<MouseMoveEvent>(
                                move |ev, phase, window, cx| {
                                    if phase != DispatchPhase::Capture || !move_active.get() {
                                        return;
                                    }
                                    if ev.pressed_button != Some(MouseButton::Left) {
                                        move_active.set(false);
                                        let mut ended = move_geom.get();
                                        ended.end_drag();
                                        move_geom.set(ended);
                                        move_cb(ended, window, cx);
                                        return;
                                    }
                                    let mut next = move_geom.get();
                                    next.update_drag(ev.position, container_size);
                                    move_geom.set(next);
                                    move_cb(next, window, cx);
                                    cx.stop_propagation();
                                },
                            );

                            let up_active = active;
                            let up_geom = latest_geom;
                            let up_cb = tracker_cb;
                            window.on_mouse_event::<MouseUpEvent>(move |ev, phase, window, cx| {
                                if phase != DispatchPhase::Capture
                                    || ev.button != MouseButton::Left
                                    || !up_active.get()
                                {
                                    return;
                                }
                                up_active.set(false);
                                let mut ended = up_geom.get();
                                ended.end_drag();
                                up_geom.set(ended);
                                up_cb(ended, window, cx);
                                cx.stop_propagation();
                            });
                        }
                    },
                )
                .absolute()
                .inset_0()
            });

            let mut shell_box = div()
                .absolute()
                .left(geometry.position.x)
                .top(geometry.position.y)
                .w(geometry.size.width)
                .h(geometry.size.height)
                .occlude()
                .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation());

            shell_box = match self.on_shell_mouse_down {
                Some(handler) => {
                    shell_box.on_mouse_down(MouseButton::Left, move |ev, w, cx| handler(ev, w, cx))
                }
                None => {
                    shell_box.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                }
            };

            if !is_dragging {
                shell_box = shell_box
                    .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_move(|_, _, cx| cx.stop_propagation());
            }

            let animated_shell = div()
                .relative()
                .size_full()
                .child(shell)
                .with_animation(
                    enter_id,
                    enter_animation(&theme, MotionDuration::Slow),
                    |el, t| {
                        let (_, dy) =
                            enter_slide_offset(SlideDirection::Up, DEFAULT_SLIDE_DISTANCE_PX, t);
                        let mut el = el.opacity(t.clamp(0.0, 1.0));
                        if dy != 0.0 {
                            el = el.top(px(dy));
                        }
                        el
                    },
                );
            shell_box = shell_box.child(animated_shell);

            if self.resizable
                && let Some(ref on_change) = on_geometry_change
            {
                for kind in ModalDragKind::RESIZE_GRIPS {
                    shell_box = shell_box.child(modal_resize_grip(kind, geometry, on_change));
                }
            }

            div()
                .absolute()
                .inset_0()
                .when_some(bounds_tracker, |d, tracker| d.child(tracker))
                .child(shell_box)
                .children(self.overlays)
                .into_any_element()
        } else {
            let mut wrap = div();
            wrap = match self.on_shell_mouse_down {
                Some(handler) => {
                    wrap.on_mouse_down(MouseButton::Left, move |ev, w, cx| handler(ev, w, cx))
                }
                None => wrap.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
            };
            wrap.child(with_enter_motion(
                shell,
                enter_id,
                &theme,
                MotionDuration::Slow,
                SlideDirection::Up,
            ))
            .into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{point, px, size};
    use gpui_duckx_theme::{FrameTier, layout};

    use super::{
        Badge, ModalDragKind, ModalGeometry, ProgressBar, Snackbar, SnackbarKind, Tooltip,
        TooltipPlacement,
    };

    #[test]
    fn tooltip_defaults_to_medium_frame_and_supports_overrides() {
        let default = Tooltip::new("Rectangle Tool");
        assert_eq!(default.frame_tier, FrameTier::Medium);
        assert_eq!(default.placement, TooltipPlacement::Right);
        assert!(default.description.is_none());

        let large = Tooltip::new("Rectangle Tool")
            .description("R")
            .placement(TooltipPlacement::Bottom)
            .frame_tier(FrameTier::Large);
        assert_eq!(large.frame_tier, FrameTier::Large);
        assert_eq!(large.placement, TooltipPlacement::Bottom);
        assert_eq!(large.description.as_deref(), Some("R"));

        let small = Tooltip::new("Compact").frame_tier(FrameTier::Small);
        assert_eq!(small.frame_tier, FrameTier::Small);
    }

    #[test]
    fn modal_geometry_centered_normal_small_and_tiny_viewports() {
        let normal = ModalGeometry::centered(
            size(px(1200.0), px(800.0)),
            size(px(600.0), px(400.0)),
            size(px(300.0), px(200.0)),
        );
        assert_eq!(normal.size, size(px(600.0), px(400.0)));
        assert_eq!(normal.position, point(px(300.0), px(200.0)));

        let pad = layout::MODAL_VIEWPORT_PADDING;
        let small = ModalGeometry::centered(
            size(px(500.0), px(400.0)),
            size(px(600.0), px(500.0)),
            size(px(300.0), px(200.0)),
        );
        assert_eq!(
            small.size,
            size(px(500.0 - 2.0 * pad), px(400.0 - 2.0 * pad))
        );
        assert_eq!(small.position, point(px(pad), px(pad)));

        // Viewport smaller than min_size must not panic on clamp.
        let tiny = ModalGeometry::centered(
            size(px(200.0), px(150.0)),
            size(px(400.0), px(300.0)),
            size(px(300.0), px(200.0)),
        );
        assert_eq!(tiny.size, size(px(300.0), px(200.0)));
        assert_eq!(tiny.position, point(px(0.0), px(0.0)));
    }

    #[test]
    fn modal_geometry_move_clamps_inside_viewport() {
        let viewport = size(px(800.0), px(600.0));
        let mut geom = ModalGeometry::new(point(px(100.0), px(100.0)), size(px(300.0), px(200.0)));
        geom.begin_drag(ModalDragKind::Move, point(px(150.0), px(120.0)));
        assert!(geom.is_dragging());

        // Drag far right/bottom -> clamped to viewport - size
        geom.update_drag(point(px(900.0), px(800.0)), viewport);
        assert_eq!(geom.position, point(px(500.0), px(400.0)));
        assert_eq!(geom.size, size(px(300.0), px(200.0)));

        // Drag far negative -> clamped to (0, 0)
        geom.update_drag(point(px(-200.0), px(-200.0)), viewport);
        assert_eq!(geom.position, point(px(0.0), px(0.0)));

        geom.end_drag();
        assert!(!geom.is_dragging());
    }

    #[test]
    fn modal_geometry_resize_trailing_edges_and_tiny_viewport() {
        let viewport = size(px(800.0), px(600.0));
        let mut geom = ModalGeometry::new(point(px(100.0), px(80.0)), size(px(300.0), px(200.0)))
            .min_size(size(px(200.0), px(140.0)));

        geom.begin_drag(ModalDragKind::ResizeRight, point(px(400.0), px(150.0)));
        geom.update_drag(point(px(200.0), px(150.0)), viewport);
        assert_eq!(geom.size.width, px(200.0));
        geom.update_drag(point(px(950.0), px(150.0)), viewport);
        assert_eq!(geom.size.width, px(700.0));

        geom.begin_drag(ModalDragKind::ResizeBottom, point(px(200.0), px(280.0)));
        geom.update_drag(point(px(200.0), px(100.0)), viewport);
        assert_eq!(geom.size.height, px(140.0));
        geom.update_drag(point(px(200.0), px(700.0)), viewport);
        assert_eq!(geom.size.height, px(520.0));

        geom.begin_drag(
            ModalDragKind::ResizeBottomRight,
            point(px(800.0), px(600.0)),
        );
        // Tiny viewport smaller than start_position + min_size clamps safely to min_size without panicking.
        geom.update_drag(point(px(500.0), px(400.0)), size(px(150.0), px(100.0)));
        assert_eq!(geom.size, size(px(200.0), px(140.0)));
    }

    #[test]
    fn modal_geometry_resize_leading_edges_anchor_opposite_edge() {
        let viewport = size(px(800.0), px(600.0));
        let mut geom = ModalGeometry::new(point(px(200.0), px(150.0)), size(px(300.0), px(200.0)))
            .min_size(size(px(180.0), px(120.0)));
        let orig_right = px(500.0);
        let orig_bottom = px(350.0);

        // ResizeLeft: shrink past min_size
        geom.begin_drag(ModalDragKind::ResizeLeft, point(px(200.0), px(200.0)));
        geom.update_drag(point(px(450.0), px(200.0)), viewport);
        assert_eq!(geom.size.width, px(180.0));
        assert_eq!(geom.position.x + geom.size.width, orig_right);

        // ResizeLeft: expand past left edge of viewport
        geom.update_drag(point(px(-100.0), px(200.0)), viewport);
        assert_eq!(geom.position.x, px(0.0));
        assert_eq!(geom.size.width, orig_right);

        // ResizeTop: shrink & expand
        geom.begin_drag(ModalDragKind::ResizeTop, point(px(300.0), px(150.0)));
        geom.update_drag(point(px(300.0), px(300.0)), viewport);
        assert_eq!(geom.size.height, px(120.0));
        assert_eq!(geom.position.y + geom.size.height, orig_bottom);
        geom.update_drag(point(px(300.0), px(-50.0)), viewport);
        assert_eq!(geom.position.y, px(0.0));
        assert_eq!(geom.size.height, orig_bottom);

        // ResizeTopLeft, ResizeTopRight, ResizeBottomLeft
        geom.position = point(px(200.0), px(150.0));
        geom.size = size(px(300.0), px(200.0));
        geom.begin_drag(ModalDragKind::ResizeTopLeft, point(px(200.0), px(150.0)));
        geom.update_drag(point(px(150.0), px(100.0)), viewport);
        assert_eq!(geom.position, point(px(150.0), px(100.0)));
        assert_eq!(geom.size, size(px(350.0), px(250.0)));

        geom.position = point(px(200.0), px(150.0));
        geom.size = size(px(300.0), px(200.0));
        geom.begin_drag(ModalDragKind::ResizeTopRight, point(px(500.0), px(150.0)));
        geom.update_drag(point(px(550.0), px(120.0)), viewport);
        assert_eq!(geom.position, point(px(200.0), px(120.0)));
        assert_eq!(geom.size, size(px(350.0), px(230.0)));

        geom.position = point(px(200.0), px(150.0));
        geom.size = size(px(300.0), px(200.0));
        geom.begin_drag(ModalDragKind::ResizeBottomLeft, point(px(200.0), px(350.0)));
        geom.update_drag(point(px(160.0), px(400.0)), viewport);
        assert_eq!(geom.position, point(px(160.0), px(150.0)));
        assert_eq!(geom.size, size(px(340.0), px(250.0)));
    }

    #[test]
    fn modal_geometry_max_size_and_clamp_to_viewport() {
        let mut geom = ModalGeometry::new(point(px(600.0), px(500.0)), size(px(400.0), px(300.0)))
            .min_size(size(px(200.0), px(150.0)))
            .max_size(size(px(450.0), px(350.0)));

        geom.begin_drag(
            ModalDragKind::ResizeBottomRight,
            point(px(1000.0), px(800.0)),
        );
        geom.update_drag(point(px(1400.0), px(1200.0)), size(px(1600.0), px(1200.0)));
        assert_eq!(geom.size, size(px(450.0), px(350.0)));

        geom.clamp_to_viewport(size(px(800.0), px(600.0)));
        assert_eq!(geom.size, size(px(450.0), px(350.0)));
        assert_eq!(geom.position, point(px(350.0), px(250.0)));
    }

    #[test]
    fn progress_bar_indeterminate_auto_and_snackbar_id() {
        let auto = ProgressBar::indeterminate_auto("pb-auto");
        assert!(auto.indeterminate_auto);
        assert!(auto.indeterminate_phase.is_none());
        assert!(!auto.show_percent);
        assert!(auto.id.is_some());

        let det = ProgressBar::new(0.5).id("pb-det").with_indeterminate_auto("pb-switch");
        assert!(det.indeterminate_auto);
        assert!(det.indeterminate_phase.is_none());
        assert!(!det.show_percent);

        let sb = Snackbar::new(SnackbarKind::Success, "Saved")
            .id("sb-save")
            .exiting(true);
        assert!(sb.id.is_some());
        assert!(sb.exiting);
    }

    #[test]
    fn badge_icon_spin_defaults_false_and_toggles() {
        let ready = Badge::new("Ready");
        assert!(!ready.icon_spin);

        let working = Badge::new("Working…").icon("loader").icon_spin(true);
        assert!(working.icon_spin);
    }
}
