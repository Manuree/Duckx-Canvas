//! Input primitives: Switch, Checkbox, ToggleButton, SegmentedControl, Slider, NumberInput, VectorInput, TextInput (DESIGN.md §9.1).

use std::cell::{Cell, RefCell};
use std::ops::{Range, RangeInclusive};
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnimationExt as _, AnimationPhase, App, Bounds, ClipboardItem, Context, CursorStyle,
    DragMoveEvent, ElementId, Entity, FocusHandle, Font, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Render, RenderOnce, SharedString, Styled, Window,
    canvas, div, px, relative,
};
use gpui_duckx_theme::{
    Color, Density, FrameTier, MONO_FONT_FAMILY, TextSize, Theme, UI_FONT_FAMILY,
};

use crate::button::{Button, ButtonSize};
use crate::feedback::Tooltip;
use crate::icon::Icon;
use crate::motion::SpringPreset;
use crate::number_scrub::{self, scrub_delta, scrub_multiplier};
use crate::panel::Frame;
use crate::text::Text;
use crate::text_edit_line::{
    EditableLine, LineAlign, LineDragHandler, LineEditSelection, LineLayoutCache,
    clamp_char_boundary, word_range_at,
};
use crate::theme_ext::{InteractionState, resolve_theme, to_hsla};

#[derive(Clone)]
struct ScrubDrag {
    id: ElementId,
}

struct NumberScrubDrag {
    id: ElementId,
    raw: Cell<f32>,
    last_x: Cell<Option<f32>>,
    locked: Cell<bool>,
}

struct EmptyDragPreview;

impl Render for EmptyDragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_0()
    }
}

type BoolCallback = Rc<dyn Fn(bool, &mut Window, &mut App)>;
type IndexCallback = Rc<dyn Fn(usize, &mut Window, &mut App)>;
type FloatCallback = Rc<dyn Fn(f32, &mut Window, &mut App)>;
type VecFloatCallback = Rc<dyn Fn(Vec<f32>, &mut Window, &mut App)>;
type ActionCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Binary toggle switch (`switch.active_bg`, circular knob per DESIGN.md §3.2 rule 5).
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    checked: bool,
    label: Option<SharedString>,
    disabled: bool,
    driven: bool,
    force_state: Option<InteractionState>,
    on_toggle: Option<BoolCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl Switch {
    pub fn new(id: impl Into<ElementId>, checked: bool) -> Self {
        Self {
            id: id.into(),
            checked,
            label: None,
            disabled: false,
            driven: false,
            force_state: None,
            on_toggle: None,
            theme: None,
            density: None,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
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

    pub fn force_state(mut self, state: Option<InteractionState>) -> Self {
        self.force_state = state;
        self
    }

    pub fn on_toggle(mut self, cb: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(cb));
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

impl RenderOnce for Switch {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = theme.control_sizes(density);
        let is_disabled = self.disabled || self.force_state == Some(InteractionState::Disabled);
        let is_driven = self.driven || self.force_state == Some(InteractionState::Driven);
        let is_active = self.checked || self.force_state == Some(InteractionState::Active);
        let is_hover = self.force_state == Some(InteractionState::Hover);
        let interactive = !is_disabled && !is_driven && self.force_state.is_none();

        const TRACK_BORDER: f32 = 1.0;
        let track_w = sizes.switch_width;
        let track_h = sizes.switch_height;
        let pad = sizes.switch_inset;
        let inner_pad = (pad - TRACK_BORDER).max(0.0);
        let knob = (track_h - (inner_pad + TRACK_BORDER) * 2.0).max(2.0);

        let track_bg = if is_driven {
            theme.node.driven_fg.opacity(0.25)
        } else if is_active {
            theme.switch_active_bg
        } else if is_hover {
            theme.field.hover_bg.opacity(0.28)
        } else {
            theme.field.bg
        };
        let track_border = if is_driven {
            theme.node.driven_fg
        } else if is_active {
            theme.switch_active_bg
        } else if is_hover {
            theme.button.border_hover
        } else {
            theme.field.border
        };

        let spring_id: SharedString = format!("{}-spring", self.id).into();
        let next_state = !self.checked;
        let mut row = div()
            .id(self.id)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(theme.frame.gap(FrameTier::Small)))
            .when(is_disabled, |d| d.opacity(0.42));

        let track = if self.force_state.is_none() && !is_driven {
            let knob_travel = (track_w - (inner_pad + TRACK_BORDER) * 2.0 - knob).max(0.0);
            let idle_bg = theme.field.bg;
            let active_bg = theme.switch_active_bg;
            let idle_border = theme.field.border;
            let active_border = theme.switch_active_bg;
            let thumb_bg = theme.slider.thumb_bg;
            div()
                .relative()
                .w(px(track_w))
                .h(px(track_h))
                .rounded_full()
                .border_1()
                .flex_shrink_0()
                .with_spring(
                    spring_id,
                    SpringPreset::Snappy.animation(is_active),
                    move |el, phase: AnimationPhase| {
                        let t = phase.clamp(0.0..=1.0).0;
                        let bg = idle_bg.mix(active_bg, t);
                        let border = idle_border.mix(active_border, t);
                        let knob_x = inner_pad + knob_travel * t;
                        el.bg(to_hsla(bg)).border_color(to_hsla(border)).child(
                            div()
                                .absolute()
                                .top(px(inner_pad))
                                .left(px(knob_x))
                                .w(px(knob))
                                .h(px(knob))
                                .rounded_full()
                                .bg(to_hsla(thumb_bg)),
                        )
                    },
                )
                .into_any_element()
        } else {
            div()
                .w(px(track_w))
                .h(px(track_h))
                .p(px(inner_pad))
                .rounded_full()
                .bg(to_hsla(track_bg))
                .border_1()
                .border_color(to_hsla(track_border))
                .flex()
                .flex_row()
                .items_center()
                .flex_shrink_0()
                .when(is_active, |d| d.justify_end())
                .child(
                    div()
                        .w(px(knob))
                        .h(px(knob))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(to_hsla(theme.slider.thumb_bg)),
                )
                .into_any_element()
        };

        row = row.child(track);

        if let Some(lbl) = self.label {
            row = row.child(Text::new(lbl).base().primary().theme(theme.clone()));
        }
        if is_driven {
            row = row.child(
                Icon::new("link")
                    .size(px(sizes.icon_xs))
                    .color(theme.node.driven_fg)
                    .theme(theme),
            );
        }

        if interactive {
            row = row.cursor_pointer();
            if let Some(cb) = self.on_toggle {
                row = row.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    cb(next_state, window, cx);
                });
            }
        }
        row
    }
}

/// Binary checkbox supporting checked, unchecked, and indeterminate states (DESIGN.md §9.1).
#[derive(IntoElement)]
pub struct Checkbox {
    id: ElementId,
    checked: bool,
    indeterminate: bool,
    label: Option<SharedString>,
    disabled: bool,
    driven: bool,
    force_state: Option<InteractionState>,
    on_toggle: Option<BoolCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl Checkbox {
    pub fn new(id: impl Into<ElementId>, checked: bool) -> Self {
        Self {
            id: id.into(),
            checked,
            indeterminate: false,
            label: None,
            disabled: false,
            driven: false,
            force_state: None,
            on_toggle: None,
            theme: None,
            density: None,
        }
    }

    pub fn indeterminate(mut self, indeterminate: bool) -> Self {
        self.indeterminate = indeterminate;
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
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

    pub fn force_state(mut self, state: Option<InteractionState>) -> Self {
        self.force_state = state;
        self
    }

    pub fn on_toggle(mut self, cb: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(cb));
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

impl RenderOnce for Checkbox {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = theme.control_sizes(density);
        let is_disabled = self.disabled || self.force_state == Some(InteractionState::Disabled);
        let is_driven = self.driven || self.force_state == Some(InteractionState::Driven);
        let is_active = self.checked
            || self.indeterminate
            || self.force_state == Some(InteractionState::Active);
        let is_hover = self.force_state == Some(InteractionState::Hover);
        let interactive = !is_disabled && !is_driven && self.force_state.is_none();

        let box_side = sizes.switch_height;
        let radius = px(theme.frame.radius(FrameTier::Small));
        let icon_side = if matches!(density, Density::Touch) {
            sizes.icon_small
        } else {
            sizes.icon_xs
        };
        let active_fg = if Color::contrast_ratio(theme.slider.thumb_bg, theme.switch_active_bg)
            >= Color::contrast_ratio(theme.text.primary, theme.switch_active_bg)
        {
            theme.slider.thumb_bg
        } else {
            theme.text.primary
        };

        let box_bg = if is_driven {
            theme.node.driven_fg.opacity(0.25)
        } else if is_active {
            theme.switch_active_bg
        } else if is_hover {
            theme.field.hover_bg.opacity(0.28)
        } else {
            theme.field.bg
        };
        let box_border = if is_driven {
            theme.node.driven_fg
        } else if is_active {
            theme.switch_active_bg
        } else if is_hover {
            theme.button.border_hover
        } else {
            theme.field.border
        };
        let icon_color = if is_driven {
            theme.node.driven_fg
        } else {
            active_fg
        };

        let hover_border = to_hsla(theme.button.border_hover);
        let spring_id: SharedString = format!("{}-spring", self.id).into();
        let next_state = !self.checked;
        let mut row = div()
            .id(self.id)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(theme.frame.gap(FrameTier::Small)))
            .when(is_disabled, |d| d.opacity(0.42));

        let check_box = if self.force_state.is_none() && !is_driven {
            let idle_bg = theme.field.bg;
            let active_bg = theme.switch_active_bg;
            let idle_border = theme.field.border;
            let active_border = theme.switch_active_bg;
            let icon_name = if self.indeterminate { "minus" } else { "check" };
            let icon_theme = theme.clone();
            div()
                .w(px(box_side))
                .h(px(box_side))
                .flex_shrink_0()
                .rounded(radius)
                .border_1()
                .flex()
                .items_center()
                .justify_center()
                .when(interactive && !is_active, |d| {
                    d.hover(move |s| s.border_color(hover_border))
                })
                .with_spring(
                    spring_id,
                    SpringPreset::Snappy.animation(is_active),
                    move |el, phase: AnimationPhase| {
                        let t = phase.clamp(0.0..=1.0).0;
                        let bg = idle_bg.mix(active_bg, t);
                        let border = idle_border.mix(active_border, t);
                        let mut el = el.bg(to_hsla(bg)).border_color(to_hsla(border));
                        if t > 0.02 {
                            el = el.child(
                                Icon::new(icon_name)
                                    .size(px(icon_side))
                                    .color(icon_color.opacity(t))
                                    .theme(icon_theme.clone()),
                            );
                        }
                        el
                    },
                )
                .into_any_element()
        } else {
            let mut static_box = div()
                .w(px(box_side))
                .h(px(box_side))
                .flex_shrink_0()
                .rounded(radius)
                .bg(to_hsla(box_bg))
                .border_1()
                .border_color(to_hsla(box_border))
                .flex()
                .items_center()
                .justify_center()
                .when(interactive && !is_active, |d| {
                    d.hover(move |s| s.border_color(hover_border))
                });

            if is_active {
                let icon_name = if self.indeterminate { "minus" } else { "check" };
                static_box = static_box.child(
                    Icon::new(icon_name)
                        .size(px(icon_side))
                        .color(icon_color)
                        .theme(theme.clone()),
                );
            }
            static_box.into_any_element()
        };

        row = row.child(check_box);

        if let Some(lbl) = self.label {
            row = row.child(Text::new(lbl).base().primary().theme(theme.clone()));
        }
        if is_driven {
            row = row.child(
                Icon::new("link")
                    .size(px(sizes.icon_xs))
                    .color(theme.node.driven_fg)
                    .theme(theme),
            );
        }

        if interactive {
            row = row.cursor_pointer();
            if let Some(cb) = self.on_toggle {
                row = row.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    cb(next_state, window, cx);
                });
            }
        }
        row
    }
}

/// Binary toggle button (`Small` frame, DESIGN.md §9.1).
#[derive(IntoElement)]
pub struct ToggleButton {
    id: ElementId,
    label: SharedString,
    icon: Option<SharedString>,
    size: ButtonSize,
    selected: bool,
    disabled: bool,
    force_state: Option<InteractionState>,
    on_toggle: Option<BoolCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl ToggleButton {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, selected: bool) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            size: ButtonSize::Large,
            selected,
            disabled: false,
            force_state: None,
            on_toggle: None,
            theme: None,
            density: None,
        }
    }

    pub fn icon(mut self, name: impl Into<SharedString>) -> Self {
        self.icon = Some(name.into());
        self
    }

    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    pub fn small(self) -> Self {
        self.size(ButtonSize::Small)
    }

    pub fn medium(self) -> Self {
        self.size(ButtonSize::Medium)
    }

    pub fn large(self) -> Self {
        self.size(ButtonSize::Large)
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn force_state(mut self, state: Option<InteractionState>) -> Self {
        self.force_state = state;
        self
    }

    pub fn on_toggle(mut self, cb: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(cb));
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

impl RenderOnce for ToggleButton {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let next = !self.selected;
        let mut btn = Button::new(self.label)
            .id(self.id)
            .size(self.size)
            .selected(self.selected)
            .disabled(self.disabled)
            .force_state(self.force_state);
        if let Some(ic) = self.icon {
            btn = btn.icon(ic);
        }
        if let Some(cb) = self.on_toggle {
            btn = btn.on_click(move |w, cx| cb(next, w, cx));
        }
        if let Some(theme) = self.theme {
            btn = btn.theme(theme);
        }
        if let Some(density) = self.density {
            btn = btn.density(density);
        }
        btn
    }
}

#[derive(Clone, Debug)]
pub struct SegmentedOption {
    pub label: SharedString,
    pub icon: Option<SharedString>,
    pub tooltip: Option<SharedString>,
}

impl SegmentedOption {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            tooltip: None,
        }
    }

    /// Tabler icon with no text label. The control sizes it with `IconSize::FillHeight`.
    pub fn icon_only(name: impl Into<SharedString>) -> Self {
        Self {
            label: SharedString::default(),
            icon: Some(name.into()),
            tooltip: None,
        }
    }

    pub fn icon(mut self, name: impl Into<SharedString>) -> Self {
        self.icon = Some(name.into());
        self
    }

    pub fn tooltip(mut self, title: impl Into<SharedString>) -> Self {
        self.tooltip = Some(title.into());
        self
    }

    pub fn is_icon_only(&self) -> bool {
        self.icon.is_some() && self.label.is_empty()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SegmentedOrientation {
    #[default]
    Horizontal,
    Vertical,
}

/// Radio-group control (`FrameTier::Medium` track wrapping `FrameTier::Small` items).
#[derive(IntoElement)]
pub struct SegmentedControl {
    id: ElementId,
    options: Vec<SegmentedOption>,
    selected: usize,
    orientation: SegmentedOrientation,
    fill: bool,
    disabled: bool,
    force_state: Option<InteractionState>,
    on_select: Option<IndexCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl SegmentedControl {
    pub fn new(id: impl Into<ElementId>, options: Vec<SegmentedOption>, selected: usize) -> Self {
        Self {
            id: id.into(),
            options,
            selected,
            orientation: SegmentedOrientation::Horizontal,
            fill: false,
            disabled: false,
            force_state: None,
            on_select: None,
            theme: None,
            density: None,
        }
    }

    pub fn orientation(mut self, orientation: SegmentedOrientation) -> Self {
        self.orientation = orientation;
        self
    }

    pub fn vertical(self) -> Self {
        self.orientation(SegmentedOrientation::Vertical)
    }

    pub fn fill(mut self, fill: bool) -> Self {
        self.fill = fill;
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

    pub fn on_select(mut self, cb: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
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

impl RenderOnce for SegmentedControl {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = theme.control_sizes(density);
        let item_h = (sizes.pill - theme.frame.medium.padding * 2.0).max(sizes.chip);
        let item_radius = px(theme.frame.radius(FrameTier::Small));
        let hover_bg = to_hsla(theme.button_hover_bg());

        let mut track = Frame::medium()
            .surface(crate::panel::SurfaceKind::Field)
            .bordered(true)
            .theme(theme.clone())
            .density(density);

        if self.orientation == SegmentedOrientation::Horizontal {
            track = track.row();
        } else {
            track = track.col();
        }
        if self.fill {
            track = track.fill_width();
        }

        let on_select = self.on_select;
        let force_state = self.force_state;
        let disabled = self.disabled || matches!(force_state, Some(InteractionState::Disabled));
        let is_driven = matches!(force_state, Some(InteractionState::Driven));
        let fill_horizontal = self.fill && self.orientation == SegmentedOrientation::Horizontal;
        let icon_pad = if item_h < sizes.button_md {
            sizes.inset_icon_compact
        } else if item_h < sizes.button_lg {
            sizes.inset_icon_medium
        } else {
            sizes.inset_icon
        };

        for (ix, opt) in self.options.into_iter().enumerate() {
            let active = ix == self.selected;
            let is_forced_hover = !active && matches!(force_state, Some(InteractionState::Hover));
            let is_forced_danger = active && matches!(force_state, Some(InteractionState::Danger));
            let bg = if is_forced_danger {
                theme.button.danger_hover_bg
            } else if active {
                theme.button_active_bg()
            } else if is_forced_hover {
                theme.button_hover_bg()
            } else {
                Color::TRANSPARENT
            };
            let fg = if is_driven {
                theme.node.driven_fg
            } else if is_forced_danger {
                theme.button.danger_hover_fg
            } else if active {
                theme.button.active_fg
            } else if is_forced_hover {
                theme.text.primary
            } else {
                theme.text.secondary
            };
            let border = if is_driven && active {
                theme.node.driven_fg.opacity(0.6)
            } else if is_forced_danger {
                theme.button.danger_border_hover
            } else if active {
                theme.button.border_active
            } else if is_forced_hover {
                theme.button.border_hover
            } else {
                Color::TRANSPARENT
            };
            let item_id: SharedString = format!("{}-seg-{ix}", self.id).into();
            let cb = on_select.clone();
            let icon_only = opt.is_icon_only();
            // Filled segments share the track. Without a zero minimum, each
            // option keeps its label width and the last one paints past the border.
            let item_pad = if fill_horizontal {
                theme.frame.gap(FrameTier::Small)
            } else {
                sizes.inset_x_compact
            };

            let mut item = div()
                .id(item_id)
                .h(px(item_h))
                .when(!icon_only, |d| d.px(px(item_pad)))
                .when(icon_only, |d| {
                    // Icon-only segments use the same padding scale as icon-only
                    // buttons so the glyph fills the row instead of a fixed pixel size.
                    d.p(px(icon_pad)).min_h(px(item_h)).min_w(px(item_h))
                })
                .when(fill_horizontal && !icon_only, |d| {
                    d.flex_1().min_w_0().overflow_hidden()
                })
                .when(fill_horizontal && icon_only, |d| d.flex_1().flex_shrink_0())
                .flex()
                .flex_row()
                .items_center()
                .justify_center()
                .gap(px(theme.frame.gap(FrameTier::Small)))
                .rounded(item_radius)
                .bg(to_hsla(bg))
                .border_1()
                .border_color(to_hsla(border))
                .when(disabled, |d| d.opacity(0.42))
                .when(!disabled && !is_driven && !active, |d| {
                    d.cursor_pointer().hover(move |s| s.bg(hover_bg))
                })
                .when(!disabled && !is_driven, |d| {
                    d.cursor_pointer().when_some(cb, |el, f| {
                        el.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cx.stop_propagation();
                            f(ix, window, cx);
                        })
                    })
                });

            if let Some(ic) = opt.icon {
                let icon = Icon::new(ic).color(fg).theme(theme.clone());
                let icon = if icon_only {
                    icon.fill_height()
                } else {
                    icon.size(px(sizes.icon_small))
                };
                item = item.child(icon);
            }
            if !opt.label.is_empty() {
                let mut label = Text::new(opt.label)
                    .sm()
                    .medium()
                    .color(fg)
                    .nowrap()
                    .theme(theme.clone());
                if fill_horizontal {
                    label = label.truncate();
                }
                item = item.child(
                    div()
                        .when(fill_horizontal, |d| d.min_w_0().overflow_hidden())
                        .child(label),
                );
            }
            if let Some(tip) = opt.tooltip {
                let tip_theme = theme.clone();
                item = item.tooltip(move |_, cx| {
                    Tooltip::new(tip.clone())
                        .theme(tip_theme.clone())
                        .density(density)
                        .into_view(cx)
                });
            }

            track = track.child(item);
        }

        track
    }
}

/// Interactive horizontal slider (DESIGN.md §4.2, §9.1).
#[derive(IntoElement)]
pub struct Slider {
    id: ElementId,
    value: f32,
    range: RangeInclusive<f32>,
    label: Option<SharedString>,
    unit: SharedString,
    precision: usize,
    width: Option<Pixels>,
    track_gradient: Option<Vec<Color>>,
    bipolar: bool,
    disabled: bool,
    driven: bool,
    force_state: Option<InteractionState>,
    on_change: Option<FloatCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl Slider {
    pub fn new(id: impl Into<ElementId>, value: f32, range: RangeInclusive<f32>) -> Self {
        Self {
            id: id.into(),
            value,
            range,
            label: None,
            unit: "".into(),
            precision: 2,
            width: None,
            track_gradient: None,
            bipolar: false,
            disabled: false,
            driven: false,
            force_state: None,
            on_change: None,
            theme: None,
            density: None,
        }
    }

    pub fn track_gradient(mut self, stops: Vec<Color>) -> Self {
        self.track_gradient = if stops.len() >= 2 { Some(stops) } else { None };
        self
    }

    pub fn bipolar(mut self, enabled: bool) -> Self {
        self.bipolar = enabled;
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn unit(mut self, unit: impl Into<SharedString>) -> Self {
        self.unit = unit.into();
        self
    }

    pub fn precision(mut self, decimals: usize) -> Self {
        self.precision = decimals;
        self
    }

    pub fn width(mut self, w: Pixels) -> Self {
        self.width = Some(w);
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

    pub fn force_state(mut self, state: Option<InteractionState>) -> Self {
        self.force_state = state;
        self
    }

    pub fn on_change(mut self, cb: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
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

    fn value_for_x(x: f32, bounds: Bounds<Pixels>, min: f32, max: f32) -> f32 {
        let w = bounds.size.width.as_f32().max(1.0);
        let t = ((x - bounds.left().as_f32()) / w).clamp(0.0, 1.0);
        min + t * (max - min)
    }
}

impl RenderOnce for Slider {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = theme.control_sizes(density);
        let min = *self.range.start();
        let max = *self.range.end();
        let span = (max - min).abs().max(f32::EPSILON);
        let ratio = ((self.value - min) / span).clamp(0.0, 1.0);

        let is_disabled = self.disabled || self.force_state == Some(InteractionState::Disabled);
        let is_driven = self.driven || self.force_state == Some(InteractionState::Driven);
        let is_hover = self.force_state == Some(InteractionState::Hover);
        let is_active = self.force_state == Some(InteractionState::Active);
        let interactive = !is_disabled && !is_driven && self.force_state.is_none();

        let fill_color = if is_driven {
            theme.node.driven_fg
        } else {
            theme.slider.active_bg
        };
        let gradient_def = self.track_gradient.as_ref().map(|cols| {
            let last = (cols.len() - 1).max(1) as f32;
            let stops = cols
                .iter()
                .enumerate()
                .map(|(i, c)| gpui_duckx_theme::GradientStop {
                    position: i as f32 / last,
                    color: *c,
                })
                .collect();
            gpui_duckx_theme::LinearGradient { angle: 90.0, stops }
        });
        let grad_radius = px(theme.frame.radius_min);
        let has_gradient = gradient_def.is_some();
        // Color-spectrum rails stay fully saturated; the thumb marks the pick.
        // Numeric rails still paint a min/max (or bipolar) progress fill.
        let fill_geom = if has_gradient {
            None
        } else {
            let is_bipolar = self.bipolar && min < 0.0 && max > 0.0;
            let zero_ratio = if is_bipolar {
                (-min / span).clamp(0.0, 1.0)
            } else {
                0.0
            };
            Some((zero_ratio.min(ratio), (ratio - zero_ratio).abs()))
        };
        let thumb_size = sizes.slider_thumb;
        let rail_h = sizes.slider_rail;
        let hit_h = thumb_size.max(sizes.min_hit_target);
        let thumb_radius = px(theme.slider.thumb_radius.min(thumb_size * 0.5));
        let bounds_cell: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));

        let mut root = div()
            .flex()
            .flex_col()
            .gap(px(theme.frame.medium.padding))
            .when(is_disabled, |d| d.opacity(0.42));

        if let Some(w) = self.width {
            root = root.w(w);
        } else {
            root = root.w_full();
        }

        if self.label.is_some() || is_driven {
            let formatted = format!("{:.*} {}", self.precision, self.value, self.unit)
                .trim()
                .to_string();
            let mut header = div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .w_full();
            let mut left = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(theme.frame.gap(FrameTier::Small)));
            if let Some(lbl) = self.label {
                left = left.child(Text::new(lbl).sm().secondary().theme(theme.clone()));
            }
            if is_driven {
                left = left.child(
                    Icon::new("link")
                        .size(px(sizes.icon_xs))
                        .color(theme.node.driven_fg)
                        .theme(theme.clone()),
                );
            }
            header = header.child(left).child(
                Text::new(formatted)
                    .sm()
                    .mono()
                    .color(if is_driven {
                        theme.node.driven_fg
                    } else if is_active {
                        theme.accent
                    } else {
                        theme.text.muted
                    })
                    .theme(theme.clone()),
            );
            root = root.child(header);
        }

        let bounds_writer = bounds_cell.clone();
        let tracker = canvas(
            move |bounds, _, _| bounds,
            move |bounds, _, _, _| {
                bounds_writer.set(Some(bounds));
            },
        );

        let track_id = self.id.clone();
        let mut track = div()
            .id(self.id)
            .relative()
            .w_full()
            .h(px(hit_h))
            .flex()
            .items_center()
            .child(div().absolute().inset_0().child(tracker))
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(rail_h))
                    .rounded(px(theme.frame.radius_min))
                    .bg(to_hsla(theme.scrollbar.track))
                    .border_1()
                    .border_color(to_hsla(if is_hover || is_active {
                        theme.accent.opacity(0.6)
                    } else {
                        theme.border
                    }))
                    .overflow_hidden()
                    .when_some(gradient_def, |d, grad| {
                        d.child(
                            div().absolute().inset_0().child(
                                canvas(
                                    move |bounds, _, _| bounds,
                                    move |bounds, _, window, _| {
                                        crate::color_picker::paint_linear_gradient(
                                            window,
                                            bounds,
                                            grad_radius,
                                            &grad,
                                        );
                                    },
                                )
                                .size_full(),
                            ),
                        )
                    })
                    .when_some(fill_geom, |d, (fill_left, fill_width)| {
                        d.child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(relative(fill_left))
                                .w(relative(fill_width))
                                .rounded(px(theme.frame.radius_min))
                                .bg(to_hsla(fill_color)),
                        )
                    }),
            )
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
                    .border_color(to_hsla(if is_hover || is_active {
                        theme.accent
                    } else {
                        fill_color
                    })),
            );

        if interactive {
            track = track.cursor(CursorStyle::PointingHand);
            if let Some(cb) = self.on_change {
                let cb_down = cb.clone();
                let cell = bounds_cell;
                track = track.on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    cx.stop_propagation();
                    if let Some(b) = cell.get() {
                        let v = Self::value_for_x(ev.position.x.as_f32(), b, min, max);
                        cb_down(v, window, cx);
                    }
                });
                let drag_id = track_id.clone();
                track = track.on_drag(ScrubDrag { id: drag_id }, |_, _, _, cx| {
                    cx.new(|_| EmptyDragPreview)
                });
                let cb_move = cb;
                track = track.on_drag_move::<ScrubDrag>(
                    move |ev: &DragMoveEvent<ScrubDrag>, window, cx| {
                        if ev.drag(cx).id == track_id {
                            let v = Self::value_for_x(
                                ev.event.position.x.as_f32(),
                                ev.bounds,
                                min,
                                max,
                            );
                            cb_move(v, window, cx);
                        }
                    },
                );
            }
        }

        root.child(track)
    }
}

struct NumberInputState {
    fallback_focus: FocusHandle,
    editing: bool,
    draft: String,
    selection: LineEditSelection,
    layout: Rc<RefCell<LineLayoutCache>>,
    invalid: bool,
    dirty: bool,
}

impl NumberInputState {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            fallback_focus: cx.focus_handle(),
            editing: false,
            draft: String::new(),
            selection: LineEditSelection::default(),
            layout: Rc::new(RefCell::new(LineLayoutCache::new())),
            invalid: false,
            dirty: false,
        }
    }

    fn begin(&mut self, initial: String) {
        self.editing = true;
        self.draft = initial;
        self.selection.select_all(&self.draft);
        self.selection.is_selecting = false;
        self.selection.scroll_x = 0.0;
        self.invalid = false;
        self.dirty = false;
    }

    fn reset(&mut self) {
        self.editing = false;
        self.selection = LineEditSelection::default();
        self.invalid = false;
        self.dirty = false;
    }
}

fn format_number_draft(value: f32, precision: usize) -> String {
    let formatted = format!("{:.*}", precision, value);
    if formatted.starts_with('-') && formatted.parse::<f32>().ok() == Some(0.0) {
        formatted
            .strip_prefix('-')
            .unwrap_or(&formatted)
            .to_string()
    } else {
        formatted
    }
}

fn format_number_display(value: f32, precision: usize, signed: bool) -> String {
    let formatted = format_number_draft(value, precision);
    if signed && value > 0.0 && formatted.parse::<f32>().ok().is_some_and(|v| v > 0.0) {
        format!("+{formatted}")
    } else {
        formatted
    }
}

fn normalize_number_value(value: f32, min: f32, max: f32, allow_decimal: bool) -> f32 {
    let clamped = value.clamp(min, max);
    if allow_decimal {
        clamped
    } else {
        clamped.round().clamp(min, max)
    }
}

/// Advances the unrounded scrub accumulator and returns the value to publish.
///
/// At either end of the range the accumulator snaps to that end, so dragging
/// back does not first have to unwind travel that was already clamped away.
fn apply_scrub(raw: f32, delta: f32, min: f32, max: f32, allow_decimal: bool) -> (f32, f32) {
    let next = raw + delta;
    let shown = normalize_number_value(next, min, max, allow_decimal);
    // Snap only when travel went outside the range. Rounding onto an integer
    // bound must keep the fraction, or fine drags could never leave that bound.
    let stored = if next < min || next > max {
        shown
    } else {
        next
    };
    (stored, shown)
}

fn strip_trailing_unit<'a>(raw: &'a str, unit: &str) -> &'a str {
    let trimmed = raw.trim();
    let unit = unit.trim();
    if unit.is_empty() {
        return trimmed;
    }
    if let Some(idx) = trimmed.len().checked_sub(unit.len())
        && let Some(suffix) = trimmed.get(idx..)
        && suffix.eq_ignore_ascii_case(unit)
    {
        return trimmed[..idx].trim();
    }
    trimmed
}

fn parse_number_draft(raw: &str, unit: &str, min: f32, max: f32) -> Option<f32> {
    let num_str = strip_trailing_unit(raw, unit);
    if num_str.is_empty() {
        return None;
    }
    let val = num_str.parse::<f32>().ok()?;
    val.is_finite().then(|| val.clamp(min, max))
}

fn insert_number_text_range(
    draft: &str,
    range: Range<usize>,
    incoming: &str,
    unit: &str,
    allow_negative: bool,
    allow_decimal: bool,
) -> Option<(String, usize)> {
    let start = clamp_char_boundary(draft, range.start.min(range.end));
    let end = clamp_char_boundary(draft, range.start.max(range.end));
    let (prefix, suffix) = (&draft[..start], &draft[end..]);
    let source = if incoming.len() > 1 {
        strip_trailing_unit(incoming, unit)
    } else {
        incoming
    };

    let mut inserted = String::new();
    for ch in source.chars() {
        match ch {
            '0'..='9' => inserted.push(ch),
            '.' if allow_decimal
                && !prefix.contains('.')
                && !suffix.contains('.')
                && !inserted.contains('.') =>
            {
                inserted.push('.');
            }
            '-' if allow_negative
                && prefix.is_empty()
                && inserted.is_empty()
                && !suffix.starts_with('-') =>
            {
                inserted.push('-');
            }
            _ => {}
        }
    }

    if inserted.is_empty() {
        return None;
    }
    let next = format!("{prefix}{inserted}{suffix}");
    let next_cursor = prefix.len() + inserted.len();
    Some((next, next_cursor))
}

#[cfg(test)]
fn insert_number_text(
    draft: &str,
    cursor: usize,
    selected_all: bool,
    incoming: &str,
    unit: &str,
    allow_negative: bool,
    allow_decimal: bool,
) -> Option<(String, usize)> {
    let range = if selected_all {
        0..draft.len()
    } else {
        let idx = clamp_char_boundary(draft, cursor);
        idx..idx
    };
    insert_number_text_range(draft, range, incoming, unit, allow_negative, allow_decimal)
}

fn commit_and_exit_number_edit(ctx: &NumberKeyContext, window: &mut Window, cx: &mut App) {
    let parsed = ctx.state.update(cx, |s, cx| {
        if !s.editing {
            return None;
        }
        let next = if s.dirty {
            parse_number_draft(&s.draft, &ctx.unit, ctx.min, ctx.max)
                .map(|v| normalize_number_value(v, ctx.min, ctx.max, ctx.allow_decimal))
        } else {
            None
        };
        s.reset();
        cx.notify();
        next
    });
    if ctx.focus_handle.is_focused(window) {
        window.blur(cx);
    }
    if let (Some(next), Some(cb)) = (parsed, ctx.on_change.as_ref()) {
        cb(next, window, cx);
    }
}

#[derive(Clone)]
struct NumberKeyContext {
    state: Entity<NumberInputState>,
    focus_handle: FocusHandle,
    unit: String,
    min: f32,
    max: f32,
    step: f32,
    precision: usize,
    allow_decimal: bool,
    fallback_val: f32,
    on_change: Option<FloatCallback>,
}

fn handle_number_key_down(
    ev: &KeyDownEvent,
    ctx: &NumberKeyContext,
    window: &mut Window,
    cx: &mut App,
) {
    let key = ev.keystroke.key.as_str();
    let mods = ev.keystroke.modifiers;
    let primary_mod = mods.control || mods.platform;
    let allow_negative = ctx.min < 0.0;

    if key == "enter" {
        cx.stop_propagation();
        enum EnterOutcome {
            Cancel,
            Commit(Option<f32>),
            Invalid,
        }
        let outcome = ctx.state.update(cx, |s, cx| {
            if s.draft.trim().is_empty() {
                s.reset();
                cx.notify();
                return EnterOutcome::Cancel;
            }
            if let Some(next) = parse_number_draft(&s.draft, &ctx.unit, ctx.min, ctx.max) {
                let next = normalize_number_value(next, ctx.min, ctx.max, ctx.allow_decimal);
                let was_dirty = s.dirty;
                s.reset();
                cx.notify();
                EnterOutcome::Commit(was_dirty.then_some(next))
            } else {
                s.invalid = true;
                cx.notify();
                EnterOutcome::Invalid
            }
        });
        match outcome {
            EnterOutcome::Cancel => window.blur(cx),
            EnterOutcome::Commit(next) => {
                window.blur(cx);
                if let (Some(v), Some(cb)) = (next, ctx.on_change.as_ref()) {
                    cb(v, window, cx);
                }
            }
            EnterOutcome::Invalid => {}
        }
        return;
    }

    if key == "escape" {
        cx.stop_propagation();
        ctx.state.update(cx, |s, cx| {
            s.reset();
            cx.notify();
        });
        window.blur(cx);
        return;
    }

    if key == "tab" {
        cx.stop_propagation();
        let parsed = ctx.state.update(cx, |s, cx| {
            let next = if s.dirty {
                parse_number_draft(&s.draft, &ctx.unit, ctx.min, ctx.max)
                    .map(|v| normalize_number_value(v, ctx.min, ctx.max, ctx.allow_decimal))
            } else {
                None
            };
            s.reset();
            cx.notify();
            next
        });
        if mods.shift {
            window.focus_prev(cx);
        } else {
            window.focus_next(cx);
        }
        if ctx.focus_handle.is_focused(window) {
            window.blur(cx);
        }
        if let (Some(next), Some(cb)) = (parsed, ctx.on_change.as_ref()) {
            cb(next, window, cx);
        }
        return;
    }

    if key == "up" || key == "down" {
        cx.stop_propagation();
        let mult = if mods.shift { 10.0 } else { 1.0 };
        let delta = if key == "up" {
            ctx.step * mult
        } else {
            -ctx.step * mult
        };
        let next = ctx.state.update(cx, |s, cx| {
            let base = parse_number_draft(&s.draft, &ctx.unit, ctx.min, ctx.max)
                .unwrap_or(ctx.fallback_val);
            let next = normalize_number_value(base + delta, ctx.min, ctx.max, ctx.allow_decimal);
            let formatted = format_number_draft(next, ctx.precision);
            let len = formatted.len();
            s.draft = formatted;
            s.selection.move_to(len, &s.draft);
            s.invalid = false;
            s.dirty = false;
            cx.notify();
            next
        });
        if let Some(ref cb) = ctx.on_change {
            cb(next, window, cx);
        }
        return;
    }

    if primary_mod && key.eq_ignore_ascii_case("a") {
        cx.stop_propagation();
        ctx.state.update(cx, |s, cx| {
            if !s.draft.is_empty() {
                s.selection.select_all(&s.draft);
                cx.notify();
            }
        });
        return;
    }

    if primary_mod && key.eq_ignore_ascii_case("c") {
        let text = {
            let s = ctx.state.read(cx);
            if !s.selection.is_empty() {
                s.selection.selected_text(&s.draft).to_string()
            } else {
                s.draft.clone()
            }
        };
        if !text.is_empty() {
            cx.stop_propagation();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        return;
    }

    if primary_mod && key.eq_ignore_ascii_case("x") {
        let cut = ctx.state.update(cx, |s, cx| {
            if !s.selection.is_empty() {
                let text = s.selection.selected_text(&s.draft).to_string();
                s.draft = s.selection.replace_selection(&s.draft, "");
                s.invalid = false;
                s.dirty = true;
                cx.notify();
                Some(text)
            } else {
                None
            }
        });
        if let Some(text) = cut {
            cx.stop_propagation();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        return;
    }

    if primary_mod && key.eq_ignore_ascii_case("v") {
        cx.stop_propagation();
        if let Some(clip) = cx.read_from_clipboard().and_then(|c| c.text()) {
            ctx.state.update(cx, |s, cx| {
                s.selection.clamp(&s.draft);
                if let Some((next, cur)) = insert_number_text_range(
                    &s.draft,
                    s.selection.range.clone(),
                    &clip,
                    &ctx.unit,
                    allow_negative,
                    ctx.allow_decimal,
                ) {
                    s.draft = next;
                    s.selection.move_to(cur, &s.draft);
                    s.invalid = false;
                    s.dirty = true;
                    cx.notify();
                }
            });
        }
        return;
    }

    if key == "backspace" || key == "delete" {
        cx.stop_propagation();
        ctx.state.update(cx, |s, cx| {
            let next = if key == "backspace" {
                s.selection.delete_backward(&s.draft, primary_mod)
            } else {
                s.selection.delete_forward(&s.draft, primary_mod)
            };
            if let Some(next_draft) = next {
                s.draft = next_draft;
                s.dirty = true;
            }
            s.invalid = false;
            cx.notify();
        });
        return;
    }

    if matches!(key, "left" | "right" | "home" | "end") {
        cx.stop_propagation();
        ctx.state.update(cx, |s, cx| {
            s.selection
                .handle_nav_key(key, mods.shift, primary_mod, &s.draft);
            cx.notify();
        });
        return;
    }

    if !mods.control
        && !mods.platform
        && !mods.alt
        && let Some(ref ch) = ev.keystroke.key_char
        && !ch.chars().any(|c| c.is_control())
    {
        cx.stop_propagation();
        ctx.state.update(cx, |s, cx| {
            s.selection.clamp(&s.draft);
            if let Some((next, cur)) = insert_number_text_range(
                &s.draft,
                s.selection.range.clone(),
                ch,
                &ctx.unit,
                allow_negative,
                ctx.allow_decimal,
            ) {
                s.draft = next;
                s.selection.move_to(cur, &s.draft);
                s.invalid = false;
                s.dirty = true;
                cx.notify();
            }
        });
    }

    // Keep canvas Delete (`X`) from firing while this field is editing, even
    // when the platform keystroke has no typed character.
    if !primary_mod && !mods.alt && key.eq_ignore_ascii_case("x") {
        cx.stop_propagation();
    }
}

/// Draggable numeric field with optional `-`/`+` steppers, inline label, hover tooltip, and double-click typing (DESIGN.md §9.1).
///
/// Horizontal drags accumulate pointer travel. Shift multiplies that travel by 10 and Ctrl or Cmd by 0.1.
/// On Windows the pointer stays on the field, so the value keeps changing past the screen edge, and the
/// pointer returns to the field when the button is released or the window loses focus.
#[derive(IntoElement)]
pub struct NumberInput {
    id: ElementId,
    value: f32,
    range: RangeInclusive<f32>,
    step: f32,
    precision: usize,
    allow_decimal: bool,
    signed: bool,
    scrub_speed: f32,
    label: Option<SharedString>,
    unit: SharedString,
    focus_handle: Option<FocusHandle>,
    width: Option<Pixels>,
    compact: bool,
    show_label: bool,
    show_steppers: bool,
    disabled: bool,
    driven: bool,
    active: bool,
    force_state: Option<InteractionState>,
    tooltip_title: Option<SharedString>,
    tooltip_description: Option<SharedString>,
    on_change: Option<FloatCallback>,
    on_click: Option<ActionCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl NumberInput {
    pub fn new(id: impl Into<ElementId>, value: f32, range: RangeInclusive<f32>) -> Self {
        Self {
            id: id.into(),
            value,
            range,
            step: 1.0,
            precision: 1,
            allow_decimal: true,
            signed: false,
            scrub_speed: 1.0,
            label: None,
            unit: "".into(),
            focus_handle: None,
            width: Some(px(108.0)),
            compact: false,
            show_label: true,
            show_steppers: true,
            disabled: false,
            driven: false,
            active: false,
            force_state: None,
            tooltip_title: None,
            tooltip_description: None,
            on_change: None,
            on_click: None,
            theme: None,
            density: None,
        }
    }

    pub fn step(mut self, step: f32) -> Self {
        self.step = step;
        self
    }

    pub fn precision(mut self, decimals: usize) -> Self {
        self.precision = decimals;
        self
    }

    /// Controls whether decimal points are accepted and fractional values preserved (defaults to `true`).
    pub fn allow_decimal(mut self, allow: bool) -> Self {
        self.allow_decimal = allow;
        self
    }

    /// Configures this field for integer input (`allow_decimal = false`, `precision = 0`, integer `step >= 1`).
    pub fn integer(mut self) -> Self {
        self.allow_decimal = false;
        self.precision = 0;
        self.step = self.step.round().max(1.0);
        self
    }

    /// Prefixes positive formatted values with `+` when not editing (defaults to `false`).
    pub fn signed(mut self, signed: bool) -> Self {
        self.signed = signed;
        self
    }

    /// Multiplies horizontal drag-scrub sensitivity (defaults to `1.0`).
    pub fn scrub_speed(mut self, speed: f32) -> Self {
        self.scrub_speed = speed.max(0.05);
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn unit(mut self, unit: impl Into<SharedString>) -> Self {
        self.unit = unit.into();
        self
    }

    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus_handle = Some(handle);
        self
    }

    pub fn width(mut self, w: Pixels) -> Self {
        self.width = Some(w);
        self
    }

    /// Expands this field to fill its parent container (`w_full().min_w_0()`).
    pub fn fill_width(mut self) -> Self {
        self.width = None;
        self
    }

    /// Returns the outer width for a compact, label-less, stepper-less [`NumberInput`] sized to
    /// display `digits` monospace characters plus the inline editing caret without clipping,
    /// derived from `theme.typography.md` and `density.sizes().inset_x_compact`.
    pub fn compact_digits_width(digits: usize, theme: &Theme, density: Density) -> Pixels {
        let sizes = theme.control_sizes(density);
        let font_size = theme.typography.size(TextSize::Md);
        let chars = digits.max(1) as f32;
        let content_w = (chars * 0.65 * font_size + 2.0).ceil();
        px(2.0 + 2.0 * sizes.inset_x_compact + content_w)
    }

    /// Uses compact field-row height (`sizes.field_row`: `24px` Desktop / `36px` Touch).
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    /// Controls whether an inline [`label`](Self::label) is displayed (defaults to `true`).
    pub fn show_label(mut self, show: bool) -> Self {
        self.show_label = show;
        self
    }

    /// Controls whether `-` / `+` stepper buttons are displayed (defaults to `true`).
    ///
    /// When `false`, horizontal drag scrubbing and double-click inline editing remain active.
    pub fn show_steppers(mut self, show: bool) -> Self {
        self.show_steppers = show;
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

    /// Highlights the field border with the active accent color while keeping it interactive
    /// (for example, while an anchored popup is open).
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn force_state(mut self, state: Option<InteractionState>) -> Self {
        self.force_state = state;
        self
    }

    /// Attaches a floating [`Tooltip`] shown on hover (hidden while inline editing).
    pub fn tooltip(mut self, title: impl Into<SharedString>) -> Self {
        self.tooltip_title = Some(title.into());
        self
    }

    /// Optional secondary description or shortcut badge shown inside the hover [`Tooltip`].
    pub fn tooltip_description(mut self, description: impl Into<SharedString>) -> Self {
        self.tooltip_description = Some(description.into());
        self
    }

    pub fn on_change(mut self, cb: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(cb));
        self
    }

    /// Fires when the center display region is clicked without initiating a drag-scrub.
    pub fn on_click(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(cb));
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

impl RenderOnce for NumberInput {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = theme.control_sizes(density);
        let min = *self.range.start();
        let max = *self.range.end();
        let allow_decimal = self.allow_decimal;
        let eff_precision = if allow_decimal { self.precision } else { 0 };
        let eff_value = if allow_decimal {
            self.value
        } else {
            self.value.round()
        };
        let is_disabled = self.disabled || self.force_state == Some(InteractionState::Disabled);
        let is_driven = self.driven || self.force_state == Some(InteractionState::Driven);
        let is_hover = self.force_state == Some(InteractionState::Hover);
        let is_active = self.active || self.force_state == Some(InteractionState::Active);
        let interactive = !is_disabled && !is_driven && self.force_state.is_none();
        let can_edit = interactive && self.on_change.is_some();
        let visible_label = self.label.filter(|l| self.show_label && !l.is_empty());
        let tooltip_title = self.tooltip_title.filter(|t| !t.is_empty());
        let tooltip_description = self.tooltip_description.filter(|d| !d.is_empty());

        let edit_state = self.force_state.is_none().then(|| {
            window.use_keyed_state(
                SharedString::from(format!("{}-edit-state", self.id)),
                cx,
                |_, cx| NumberInputState::new(cx),
            )
        });

        let has_external_focus = self.focus_handle.is_some();
        let active_focus = self.focus_handle.or_else(|| {
            edit_state
                .as_ref()
                .map(|st| st.read(cx).fallback_focus.clone())
        });
        let is_focused = active_focus.as_ref().is_some_and(|h| h.is_focused(window));

        if let Some(ref st) = edit_state {
            let was_editing = st.read(cx).editing;
            if was_editing && (!can_edit || !is_focused) {
                st.update(cx, |s, _| s.reset());
            } else if !was_editing && can_edit && has_external_focus && is_focused {
                let initial = format_number_draft(eff_value, eff_precision);
                st.update(cx, |s, _| s.begin(initial));
            }
        }

        let (is_editing, draft, selection, layout_cache, is_invalid) = edit_state
            .as_ref()
            .filter(|_| can_edit)
            .map(|st| {
                let s = st.read(cx);
                let mut sel = s.selection.clone();
                sel.clamp(&s.draft);
                (
                    s.editing,
                    s.draft.clone(),
                    sel,
                    s.layout.clone(),
                    s.invalid,
                )
            })
            .unwrap_or_else(|| {
                (
                    false,
                    String::new(),
                    LineEditSelection::default(),
                    Rc::new(RefCell::new(LineLayoutCache::new())),
                    false,
                )
            });

        let border = if is_driven {
            theme.node.driven_fg.opacity(0.6)
        } else if is_editing && is_invalid {
            theme.status.error
        } else if is_editing || is_active {
            theme.accent
        } else if is_hover {
            theme.button.border_hover
        } else {
            theme.field.border
        };

        let radius = px(theme.frame.radius(FrameTier::Small));
        let hover_bg = to_hsla(theme.button_hover_bg());
        let hover_border = to_hsla(theme.button.border_hover);
        let step = if allow_decimal {
            self.step
        } else {
            self.step.round().max(1.0)
        };
        let scrub_speed = self.scrub_speed.max(0.05);
        let val = eff_value;
        let unit = self.unit;
        let unit_str = unit.to_string();

        let field_h = if self.compact {
            px(sizes.field_row)
        } else {
            px(sizes.input)
        };
        let stepper_side = if self.compact {
            px((sizes.field_row - 2.0).max(sizes.icon))
        } else {
            px(sizes.field_row)
        };
        let caret_h = if self.compact {
            px(sizes.icon_xs)
        } else {
            px(sizes.icon_small)
        };

        let mut field = div()
            .id(self.id.clone())
            .when_some(self.width, |d, w| d.w(w))
            .when(self.width.is_none(), |d| d.w_full().min_w_0())
            .h(field_h)
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(theme.frame.gap(FrameTier::Small)))
            .rounded(radius)
            .bg(to_hsla(theme.field.bg))
            .border_1()
            .border_color(to_hsla(border))
            .when(is_disabled, |d| d.opacity(0.42));

        if is_editing {
            field = field
                .px(px(sizes.inset_x_compact))
                .cursor(CursorStyle::IBeam);

            if let Some(lbl) = visible_label {
                field = field.child(Text::new(lbl).xs().muted().nowrap().theme(theme.clone()));
            }

            let drag_handler = edit_state.as_ref().map(|st| {
                let st_check = st.clone();
                let st_sel = st.clone();
                let st_end = st.clone();
                LineDragHandler {
                    is_selecting: Rc::new(move |cx| st_check.read(cx).selection.is_selecting),
                    on_select_index: Rc::new(move |idx, _, cx| {
                        st_sel.update(cx, |s, cx| {
                            s.selection.select_to(idx, &s.draft);
                            cx.notify();
                        });
                    }),
                    on_end_select: Rc::new(move |_, cx| {
                        st_end.update(cx, |s, _| s.selection.is_selecting = false);
                    }),
                }
            });
            let on_scroll_change = edit_state.as_ref().map(|st| {
                let st_scroll = st.clone();
                Rc::new(move |sx: f32, cx: &mut App| {
                    st_scroll.update(cx, |s, _| s.selection.scroll_x = sx);
                }) as Rc<dyn Fn(f32, &mut App)>
            });

            let draft_shared: SharedString = draft.into();
            let line = EditableLine {
                logical: draft_shared.clone(),
                display: draft_shared,
                placeholder: SharedString::default(),
                masked: false,
                font: Font {
                    family: MONO_FONT_FAMILY.into(),
                    ..Default::default()
                },
                font_size: px(theme.typography.size(TextSize::Md)),
                text_color: to_hsla(theme.text.primary),
                placeholder_color: to_hsla(theme.text.muted),
                selection_bg: to_hsla(theme.accent.opacity(0.24)),
                selection_radius: px(theme.frame.radius_min),
                caret_color: to_hsla(theme.accent),
                caret_height: caret_h,
                align: LineAlign::Center,
                focused: true,
                selection,
                layout_cache: layout_cache.clone(),
                on_scroll_change,
                drag_handler,
            };

            let value_row = div()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .child(line);

            field = field.child(value_row);

            if !unit.is_empty() {
                field = field.child(Text::new(unit).xs().muted().nowrap().theme(theme));
            }

            if let (Some(handle), Some(st)) = (active_focus, edit_state) {
                let focus_target = handle.clone();
                let mouse_state = st.clone();
                let hit_cache = layout_cache;
                let key_ctx = NumberKeyContext {
                    state: st,
                    focus_handle: handle.clone(),
                    unit: unit_str,
                    min,
                    max,
                    step,
                    precision: eff_precision,
                    allow_decimal,
                    fallback_val: val,
                    on_change: self.on_change,
                };
                let out_ctx = key_ctx.clone();

                field = field
                    .track_focus(&handle)
                    .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        window.focus(&focus_target, cx);
                        mouse_state.update(cx, |s, cx| {
                            let idx = hit_cache.borrow().hit_test_x(ev.position.x, &s.draft, false);
                            if ev.click_count >= 2 {
                                s.selection.select_all(&s.draft);
                                s.selection.is_selecting = false;
                            } else if ev.modifiers.shift {
                                s.selection.select_to(idx, &s.draft);
                                s.selection.is_selecting = true;
                            } else {
                                s.selection.move_to(idx, &s.draft);
                                s.selection.is_selecting = true;
                            }
                            cx.notify();
                        });
                    })
                    .on_mouse_down_out(move |_, window, cx| {
                        commit_and_exit_number_edit(&out_ctx, window, cx);
                    })
                    .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                        handle_number_key_down(ev, &key_ctx, window, cx);
                    });
            }

            return field;
        }

        field = field
            .when(self.show_steppers, |d| d.px(px(theme.frame.medium.padding)))
            .when(interactive && !is_active, |d| {
                d.hover(move |s| s.border_color(hover_border))
            });

        let formatted_num = format_number_display(eff_value, eff_precision, self.signed);
        let formatted = if unit.is_empty() {
            formatted_num
        } else {
            format!("{formatted_num} {unit}")
        };

        // Draggable value display
        let mut center = div()
            .id(SharedString::from(format!("{}-drag", self.id)))
            .flex_1()
            .h_full()
            .min_w_0()
            .overflow_hidden()
            .when(!self.show_steppers, |d| d.px(px(sizes.inset_x_compact)))
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .gap(px(theme.frame.gap(FrameTier::Small)))
            .when(interactive, |d| d.cursor(CursorStyle::ResizeLeftRight))
            .when_some(visible_label, |d, lbl| {
                d.child(Text::new(lbl).xs().muted().nowrap().theme(theme.clone()))
            })
            .child(
                Text::new(formatted)
                    .md()
                    .mono()
                    .color(if is_driven {
                        theme.node.driven_fg
                    } else {
                        theme.text.primary
                    })
                    .nowrap()
                    .theme(theme.clone()),
            );

        if is_driven {
            center = center.child(
                Icon::new("link")
                    .size(px(sizes.icon_xs))
                    .color(theme.node.driven_fg)
                    .theme(theme.clone()),
            );
        } else if can_edit && let Some(cb) = self.on_change.clone() {
            let drag_id = self.id.clone();
            let dbl_state = edit_state.clone();
            let dbl_focus = active_focus;
            let drag_edit_state = edit_state;
            center = center
                .when_some(dbl_state.zip(dbl_focus), |el, (st, focus_target)| {
                    el.on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        if ev.click_count >= 2 {
                            window.prevent_default();
                            let initial = format_number_draft(val, eff_precision);
                            st.update(cx, |s, cx| {
                                s.begin(initial);
                                cx.notify();
                            });
                            window.focus(&focus_target, cx);
                        }
                    })
                })
                .on_drag(
                    NumberScrubDrag {
                        id: drag_id.clone(),
                        raw: Cell::new(val),
                        last_x: Cell::new(None),
                        locked: Cell::new(false),
                    },
                    |_, _, _, cx| cx.new(|_| EmptyDragPreview),
                )
                .on_drag_move::<NumberScrubDrag>(
                    move |ev: &DragMoveEvent<NumberScrubDrag>, window, cx| {
                        if drag_edit_state
                            .as_ref()
                            .is_some_and(|st| st.read(cx).editing)
                        {
                            number_scrub::end();
                            return;
                        }
                        let mods = ev.event.modifiers;
                        let pointer_x = ev.event.position.x.as_f32();
                        let field_bounds = ev.bounds;
                        let next = {
                            let drag = ev.drag(cx);
                            if drag.id != drag_id {
                                return;
                            }
                            if !drag.locked.get() && drag.last_x.get().is_none() {
                                // Claim the gesture before `begin`. A nested mouse move from
                                // the cursor clip must not start a second lock.
                                drag.locked.set(true);
                                if !number_scrub::begin(window, field_bounds) {
                                    drag.locked.set(false);
                                    drag.last_x.set(Some(pointer_x));
                                }
                            }
                            let dx = if drag.locked.get() {
                                match number_scrub::sample_dx() {
                                    Some(dx) => dx,
                                    None => return,
                                }
                            } else {
                                let last = drag.last_x.get().unwrap_or(pointer_x);
                                drag.last_x.set(Some(pointer_x));
                                pointer_x - last
                            };
                            if dx == 0.0 {
                                None
                            } else {
                                let (next, shown) = apply_scrub(
                                    drag.raw.get(),
                                    scrub_delta(
                                        dx,
                                        step,
                                        scrub_speed,
                                        scrub_multiplier(mods.shift, mods.control || mods.platform),
                                    ),
                                    min,
                                    max,
                                    allow_decimal,
                                );
                                drag.raw.set(next);
                                Some(shown)
                            }
                        };
                        if number_scrub::warp_ready() {
                            cx.foreground_executor()
                                .spawn(async { number_scrub::flush_warp() })
                                .detach();
                        }
                        let Some(next) = next else {
                            return;
                        };
                        cb(next, window, cx);
                    },
                );
        }

        if interactive && let Some(on_click) = self.on_click {
            if !(can_edit && self.on_change.is_some()) {
                center = center.on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                });
            }
            center = center.on_click(move |_, window, cx| {
                on_click(window, cx);
            });
        }

        if self.show_steppers {
            // Minus button
            let dec_btn = div()
                .id(SharedString::from(format!("{}-dec", self.id)))
                .w(stepper_side)
                .h(stepper_side)
                .min_w(stepper_side)
                .min_h(stepper_side)
                .p(px(sizes.inset_icon_compact))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(theme.frame.radius_min))
                .when(interactive, |d| {
                    d.cursor_pointer().hover(move |s| s.bg(hover_bg)).when_some(
                        self.on_change.clone(),
                        |el, cb| {
                            el.on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                cx.stop_propagation();
                                cb(
                                    normalize_number_value(val - step, min, max, allow_decimal),
                                    w,
                                    cx,
                                );
                            })
                        },
                    )
                })
                .child(
                    Icon::new("minus")
                        .fill_height()
                        .color(theme.text.muted)
                        .theme(theme.clone()),
                );

            // Plus button
            let inc_btn = div()
                .id(SharedString::from(format!("{}-inc", self.id)))
                .w(stepper_side)
                .h(stepper_side)
                .min_w(stepper_side)
                .min_h(stepper_side)
                .p(px(sizes.inset_icon_compact))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(theme.frame.radius_min))
                .when(interactive, |d| {
                    d.cursor_pointer().hover(move |s| s.bg(hover_bg)).when_some(
                        self.on_change.clone(),
                        |el, cb| {
                            el.on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                cx.stop_propagation();
                                cb(
                                    normalize_number_value(val + step, min, max, allow_decimal),
                                    w,
                                    cx,
                                );
                            })
                        },
                    )
                })
                .child(
                    Icon::new("plus")
                        .fill_height()
                        .color(theme.text.muted)
                        .theme(theme.clone()),
                );

            field = field.child(dec_btn).child(center).child(inc_btn);
        } else {
            field = field.child(center);
        }

        if let Some(tip_title) = tooltip_title {
            let tip_desc = tooltip_description;
            let tip_theme = theme;
            field = field.tooltip(move |_, cx| {
                let mut t = Tooltip::new(tip_title.clone())
                    .theme(tip_theme.clone())
                    .density(density);
                if let Some(ref d) = tip_desc {
                    t = t.description(d.clone());
                }
                t.into_view(cx)
            });
        }

        field
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VectorOrientation {
    #[default]
    Horizontal,
    Vertical,
}

pub(crate) fn apply_vector_axis_change(
    values: &[f32],
    axis: usize,
    new_val: f32,
    range: RangeInclusive<f32>,
    allow_decimal: bool,
    linked: bool,
) -> Vec<f32> {
    let min = *range.start();
    let max = *range.end();
    let mut next = values.to_vec();
    let Some(&old_val) = next.get(axis) else {
        return next;
    };
    let clamped_new = normalize_number_value(new_val, min, max, allow_decimal);
    next[axis] = clamped_new;

    if linked {
        if old_val.abs() > f32::EPSILON {
            let ratio = clamped_new / old_val;
            for (ix, v) in next.iter_mut().enumerate() {
                if ix != axis {
                    *v = normalize_number_value(*v * ratio, min, max, allow_decimal);
                }
            }
        } else {
            let delta = clamped_new - old_val;
            for (ix, v) in next.iter_mut().enumerate() {
                if ix != axis {
                    *v = normalize_number_value(*v + delta, min, max, allow_decimal);
                }
            }
        }
    }
    next
}

pub(crate) fn resolve_vector_axis_color(
    show_axis_colors: bool,
    custom_colors: &[Color],
    theme: &Theme,
    index: usize,
) -> Option<Color> {
    if !show_axis_colors {
        return None;
    }
    if !custom_colors.is_empty() {
        custom_colors.get(index).copied()
    } else {
        theme.vector.get(index)
    }
}

/// Multi-axis numeric vector input composing [`NumberInput`] fields (`Vec2`, `Vec3`, `Vec4`, `IVec2`, DESIGN.md §9.1).
#[derive(IntoElement)]
pub struct VectorInput {
    id: ElementId,
    values: Vec<f32>,
    range: RangeInclusive<f32>,
    axes: Vec<SharedString>,
    show_axis_colors: bool,
    axis_colors: Vec<Color>,
    step: f32,
    precision: usize,
    allow_decimal: bool,
    unit: SharedString,
    orientation: VectorOrientation,
    compact: bool,
    show_steppers: bool,
    width: Option<Pixels>,
    linkable: bool,
    linked: bool,
    /// When set on a horizontal vector, the ratio lock sits between the first two axes.
    link_between: bool,
    /// Per-axis disable flags. A missing entry leaves that axis enabled.
    axis_disabled: Vec<bool>,
    disabled: bool,
    driven: bool,
    force_state: Option<InteractionState>,
    on_change: Option<VecFloatCallback>,
    on_toggle_link: Option<BoolCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl VectorInput {
    pub fn new(id: impl Into<ElementId>, values: Vec<f32>, range: RangeInclusive<f32>) -> Self {
        let default_axes: Vec<SharedString> = ["X", "Y", "Z", "W"]
            .iter()
            .take(values.len())
            .map(|&s| SharedString::from(s))
            .collect();
        Self {
            id: id.into(),
            values,
            range,
            axes: default_axes,
            show_axis_colors: false,
            axis_colors: Vec::new(),
            step: 0.5,
            precision: 1,
            allow_decimal: true,
            unit: "".into(),
            orientation: VectorOrientation::Horizontal,
            compact: false,
            show_steppers: false,
            width: None,
            linkable: false,
            linked: false,
            link_between: false,
            axis_disabled: Vec::new(),
            disabled: false,
            driven: false,
            force_state: None,
            on_change: None,
            on_toggle_link: None,
            theme: None,
            density: None,
        }
    }

    pub fn vec2(id: impl Into<ElementId>, values: [f32; 2], range: RangeInclusive<f32>) -> Self {
        Self::new(id, values.to_vec(), range).axes(["X", "Y"])
    }

    pub fn vec3(id: impl Into<ElementId>, values: [f32; 3], range: RangeInclusive<f32>) -> Self {
        Self::new(id, values.to_vec(), range).axes(["X", "Y", "Z"])
    }

    pub fn vec4(id: impl Into<ElementId>, values: [f32; 4], range: RangeInclusive<f32>) -> Self {
        Self::new(id, values.to_vec(), range)
            .axes(["X", "Y", "Z", "W"])
            .vertical()
    }

    pub fn ivec2(id: impl Into<ElementId>, values: [i32; 2], range: RangeInclusive<i32>) -> Self {
        Self::new(
            id,
            vec![values[0] as f32, values[1] as f32],
            (*range.start() as f32)..=(*range.end() as f32),
        )
        .axes(["X", "Y"])
        .integer()
    }

    pub fn axes<I>(mut self, axes: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<SharedString>,
    {
        self.axes = axes.into_iter().map(Into::into).collect();
        self
    }

    /// Shows or hides per-axis indicator color bars. When enabled without explicit
    /// [`axis_colors`](Self::axis_colors), colors are read from `theme.vector` (`vector.x/y/z/w`).
    pub fn show_axis_colors(mut self, show: bool) -> Self {
        self.show_axis_colors = show;
        self
    }

    pub fn axis_colors(mut self, colors: Vec<Color>) -> Self {
        self.show_axis_colors = !colors.is_empty();
        self.axis_colors = colors;
        self
    }

    pub fn step(mut self, step: f32) -> Self {
        self.step = step;
        self
    }

    pub fn precision(mut self, decimals: usize) -> Self {
        self.precision = decimals;
        self
    }

    pub fn allow_decimal(mut self, allow: bool) -> Self {
        self.allow_decimal = allow;
        self
    }

    pub fn integer(mut self) -> Self {
        self.allow_decimal = false;
        self.precision = 0;
        self.step = self.step.round().max(1.0);
        self
    }

    pub fn unit(mut self, unit: impl Into<SharedString>) -> Self {
        self.unit = unit.into();
        self
    }

    pub fn orientation(mut self, orientation: VectorOrientation) -> Self {
        self.orientation = orientation;
        self
    }

    pub fn horizontal(self) -> Self {
        self.orientation(VectorOrientation::Horizontal)
    }

    pub fn vertical(self) -> Self {
        self.orientation(VectorOrientation::Vertical)
    }

    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    pub fn show_steppers(mut self, show: bool) -> Self {
        self.show_steppers = show;
        self
    }

    pub fn width(mut self, w: Pixels) -> Self {
        self.width = Some(w);
        self
    }

    pub fn fill_width(mut self) -> Self {
        self.width = None;
        self
    }

    pub fn linkable(mut self, linkable: bool) -> Self {
        self.linkable = linkable;
        self
    }

    pub fn linked(mut self, linked: bool) -> Self {
        self.linked = linked;
        self
    }

    /// Places the ratio lock between the first two axes (`[W] lock [H]`) instead of after them.
    ///
    /// Applies to horizontal vectors with at least two axes. Other layouts keep the lock trailing.
    pub fn link_between(mut self, between: bool) -> Self {
        self.link_between = between;
        self
    }

    /// Disables individual axes. Entries past `values.len()` are ignored; missing entries stay enabled.
    pub fn axis_disabled(mut self, flags: impl IntoIterator<Item = bool>) -> Self {
        self.axis_disabled = flags.into_iter().collect();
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

    pub fn force_state(mut self, state: Option<InteractionState>) -> Self {
        self.force_state = state;
        self
    }

    pub fn on_change(mut self, cb: impl Fn(Vec<f32>, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(cb));
        self
    }

    pub fn on_change_vec2(self, cb: impl Fn([f32; 2], &mut Window, &mut App) + 'static) -> Self {
        self.on_change(move |vals, w, cx| {
            if vals.len() >= 2 {
                cb([vals[0], vals[1]], w, cx);
            }
        })
    }

    pub fn on_change_vec3(self, cb: impl Fn([f32; 3], &mut Window, &mut App) + 'static) -> Self {
        self.on_change(move |vals, w, cx| {
            if vals.len() >= 3 {
                cb([vals[0], vals[1], vals[2]], w, cx);
            }
        })
    }

    pub fn on_change_vec4(self, cb: impl Fn([f32; 4], &mut Window, &mut App) + 'static) -> Self {
        self.on_change(move |vals, w, cx| {
            if vals.len() >= 4 {
                cb([vals[0], vals[1], vals[2], vals[3]], w, cx);
            }
        })
    }

    pub fn on_change_ivec2(self, cb: impl Fn([i32; 2], &mut Window, &mut App) + 'static) -> Self {
        self.on_change(move |vals, w, cx| {
            if vals.len() >= 2 {
                cb([vals[0].round() as i32, vals[1].round() as i32], w, cx);
            }
        })
    }

    pub fn on_toggle_link(mut self, cb: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle_link = Some(Rc::new(cb));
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

impl RenderOnce for VectorInput {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = theme.control_sizes(density);
        let gap = theme.frame.gap(FrameTier::Small);
        let is_disabled = self.disabled || self.force_state == Some(InteractionState::Disabled);
        let is_driven = self.driven || self.force_state == Some(InteractionState::Driven);
        let bar_h = if self.compact {
            (sizes.field_row - 6.0).max(sizes.icon_xs)
        } else {
            (sizes.input - 8.0).max(sizes.icon_small)
        };
        let is_horizontal = self.orientation == VectorOrientation::Horizontal;

        let mut axes_container = div()
            .flex_1()
            .min_w_0()
            .flex()
            .when(is_horizontal, |d| d.flex_row().items_center())
            .when(!is_horizontal, |d| d.flex_col())
            .gap(px(gap));

        let values_snapshot = Rc::new(self.values.clone());
        let range = self.range.clone();
        let allow_decimal = self.allow_decimal;
        let axis_locked_off = self.axis_disabled.iter().any(|disabled| *disabled);
        let link_active = self.linked && !axis_locked_off;
        let place_link_between =
            self.linkable && self.link_between && is_horizontal && self.values.len() >= 2;
        let linked = link_active;

        for (ix, val) in self.values.into_iter().enumerate() {
            let axis_off = self.axis_disabled.get(ix).copied().unwrap_or(false);
            let axis_id = SharedString::from(format!("{}-axis-{ix}", self.id));
            let mut num = NumberInput::new(axis_id, val, range.clone())
                .fill_width()
                .show_steppers(self.show_steppers)
                .step(self.step)
                .precision(self.precision)
                .allow_decimal(allow_decimal)
                .disabled(self.disabled || axis_off)
                .driven(self.driven)
                .force_state(self.force_state)
                .theme(theme.clone())
                .density(density);

            if self.compact {
                num = num.compact();
            }
            if let Some(axis_lbl) = self.axes.get(ix)
                && !axis_lbl.is_empty()
            {
                num = num.label(axis_lbl.clone());
            }
            if !self.unit.is_empty() {
                num = num.unit(self.unit.clone());
            }
            if let Some(cb) = self.on_change.clone() {
                let vals_ref = values_snapshot.clone();
                let r_clone = range.clone();
                num = num.on_change(move |next_val, w, cx| {
                    let updated = apply_vector_axis_change(
                        &vals_ref,
                        ix,
                        next_val,
                        r_clone.clone(),
                        allow_decimal,
                        linked,
                    );
                    cb(updated, w, cx);
                });
            }

            let slot = if let Some(axis_col) =
                resolve_vector_axis_color(self.show_axis_colors, &self.axis_colors, &theme, ix)
            {
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(theme.frame.medium.padding))
                    .when(is_horizontal, |d| d.flex_1().min_w_0())
                    .when(!is_horizontal, |d| d.w_full())
                    .child(
                        div()
                            .w(px(2.0))
                            .h(px(bar_h))
                            .flex_shrink_0()
                            .rounded(px(theme.frame.radius_min))
                            .bg(to_hsla(axis_col))
                            .when(is_disabled, |d| d.opacity(0.42)),
                    )
                    .child(div().flex_1().min_w_0().child(num))
                    .into_any_element()
            } else {
                div()
                    .when(is_horizontal, |d| d.flex_1().min_w_0())
                    .when(!is_horizontal, |d| d.w_full())
                    .child(num)
                    .into_any_element()
            };

            axes_container = axes_container.child(slot);
            if place_link_between && ix == 0 {
                axes_container = axes_container.child(vector_link_button(
                    &self.id,
                    link_active,
                    is_disabled || axis_locked_off,
                    is_driven,
                    &self.on_toggle_link,
                    &theme,
                    density,
                ));
            }
        }

        let mut root = div()
            .id(self.id.clone())
            .when_some(self.width, |d, w| d.w(w))
            .when(self.width.is_none(), |d| d.w_full().min_w_0())
            .flex()
            .flex_row()
            .items_center()
            .gap(px(gap))
            .child(axes_container);

        if self.linkable && !place_link_between {
            root = root.child(vector_link_button(
                &self.id,
                link_active,
                is_disabled || axis_locked_off,
                is_driven,
                &self.on_toggle_link,
                &theme,
                density,
            ));
        }

        root
    }
}

fn vector_link_button(
    id: &ElementId,
    linked: bool,
    disabled: bool,
    driven: bool,
    on_toggle: &Option<BoolCallback>,
    theme: &Theme,
    density: Density,
) -> gpui::AnyElement {
    let next_linked = !linked;
    let mut link_btn = Button::icon_square(if linked { "link" } else { "unlink" })
        .id(SharedString::from(format!("{id}-link")))
        .small()
        .selected(linked)
        .disabled(disabled)
        .driven(driven)
        .tooltip(if linked { "Unlock ratio" } else { "Lock ratio" })
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_toggle.clone() {
        link_btn = link_btn.on_click(move |window, cx| cb(next_linked, window, cx));
    }
    div().flex_shrink_0().child(link_btn).into_any_element()
}

type TextCallback = Rc<dyn Fn(String, &mut Window, &mut App)>;
type VoidCallback = Rc<dyn Fn(&mut Window, &mut App)>;

struct TextInputState {
    fallback_focus: FocusHandle,
    was_focused: bool,
    selection: LineEditSelection,
    layout: Rc<RefCell<LineLayoutCache>>,
    pending_edit: Option<(String, String, LineEditSelection)>,
}

impl TextInputState {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            fallback_focus: cx.focus_handle(),
            was_focused: false,
            selection: LineEditSelection::default(),
            layout: Rc::new(RefCell::new(LineLayoutCache::new())),
            pending_edit: None,
        }
    }

    fn reset_selection(&mut self) {
        self.was_focused = false;
        self.selection.is_selecting = false;
        self.selection.move_to(0, "");
        self.selection.scroll_x = 0.0;
        self.pending_edit = None;
    }
}

/// Single-line text input using field tokens (DESIGN.md §6.2, §9.1).
#[derive(IntoElement)]
pub struct TextInput {
    id: ElementId,
    value: SharedString,
    placeholder: SharedString,
    leading_icon: Option<SharedString>,
    focus_handle: Option<FocusHandle>,
    width: Option<Pixels>,
    clearable: bool,
    mono: bool,
    masked: bool,
    compact: bool,
    select_all_on_focus: bool,
    invalid: bool,
    disabled: bool,
    driven: bool,
    force_state: Option<InteractionState>,
    on_change: Option<TextCallback>,
    on_submit: Option<TextCallback>,
    on_blur: Option<TextCallback>,
    on_escape: Option<VoidCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl TextInput {
    pub fn new(id: impl Into<ElementId>, value: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            value: value.into(),
            placeholder: "Type here…".into(),
            leading_icon: None,
            focus_handle: None,
            width: None,
            clearable: false,
            mono: false,
            masked: false,
            compact: false,
            select_all_on_focus: false,
            invalid: false,
            disabled: false,
            driven: false,
            force_state: None,
            on_change: None,
            on_submit: None,
            on_blur: None,
            on_escape: None,
            theme: None,
            density: None,
        }
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn icon(mut self, name: impl Into<SharedString>) -> Self {
        self.leading_icon = Some(name.into());
        self
    }

    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus_handle = Some(handle);
        self
    }

    pub fn width(mut self, w: Pixels) -> Self {
        self.width = Some(w);
        self
    }

    pub fn clearable(mut self, clearable: bool) -> Self {
        self.clearable = clearable;
        self
    }

    pub fn mono(mut self, mono: bool) -> Self {
        self.mono = mono;
        self
    }

    /// Mask characters as bullets (`•`) and prevent copying the value out.
    pub fn masked(mut self, masked: bool) -> Self {
        self.masked = masked;
        self
    }

    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    pub fn select_all_on_focus(mut self, select: bool) -> Self {
        self.select_all_on_focus = select;
        self
    }

    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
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

    pub fn force_state(mut self, state: Option<InteractionState>) -> Self {
        self.force_state = state;
        self
    }

    pub fn on_change(mut self, cb: impl Fn(String, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(cb));
        self
    }

    pub fn on_submit(mut self, cb: impl Fn(String, &mut Window, &mut App) + 'static) -> Self {
        self.on_submit = Some(Rc::new(cb));
        self
    }

    pub fn on_blur(mut self, cb: impl Fn(String, &mut Window, &mut App) + 'static) -> Self {
        self.on_blur = Some(Rc::new(cb));
        self
    }

    pub fn on_escape(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_escape = Some(Rc::new(cb));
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

impl RenderOnce for TextInput {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = theme.control_sizes(density);
        let is_disabled = self.disabled || self.force_state == Some(InteractionState::Disabled);
        let is_driven = self.driven || self.force_state == Some(InteractionState::Driven);
        let is_hover = self.force_state == Some(InteractionState::Hover);
        let interactive = !is_disabled && !is_driven && self.force_state.is_none();

        let edit_state = self.force_state.is_none().then(|| {
            window.use_keyed_state(
                SharedString::from(format!("{}-edit-state", self.id)),
                cx,
                |_, cx| TextInputState::new(cx),
            )
        });

        let active_focus = self.focus_handle.or_else(|| {
            edit_state
                .as_ref()
                .map(|st| st.read(cx).fallback_focus.clone())
        });

        let is_focused = active_focus.as_ref().is_some_and(|h| h.is_focused(window))
            || self.force_state == Some(InteractionState::Active);

        if let Some(ref st) = edit_state {
            st.update(cx, |s, _| {
                if let Some((prev_val, expected_val, prev_sel)) = s.pending_edit.take()
                    && self.value.as_ref() != expected_val
                    && self.value.as_ref() == prev_val
                {
                    s.selection = prev_sel;
                }
                if is_focused && interactive && !s.was_focused {
                    s.was_focused = true;
                    if self.select_all_on_focus && !self.value.is_empty() {
                        s.selection.select_all(&self.value);
                    } else {
                        s.selection.move_to(self.value.len(), &self.value);
                    }
                } else if (!is_focused || !interactive)
                    && (s.was_focused || !s.selection.is_empty() || s.selection.is_selecting)
                {
                    s.reset_selection();
                }
                s.selection.clamp(&self.value);
            });
        }

        let (selection, layout_cache) = edit_state
            .as_ref()
            .map(|st| {
                let s = st.read(cx);
                (s.selection.clone(), s.layout.clone())
            })
            .unwrap_or_else(|| {
                (
                    LineEditSelection::default(),
                    Rc::new(RefCell::new(LineLayoutCache::new())),
                )
            });

        let border = if is_driven {
            theme.node.driven_fg.opacity(0.6)
        } else if self.invalid {
            theme.status.error
        } else if is_focused {
            theme.accent
        } else if is_hover {
            theme.button.border_hover
        } else {
            theme.field.border
        };

        let bg = if is_hover && !theme.appearance.is_dark() {
            theme.field.hover_bg
        } else if is_hover {
            theme.field.bg.mix(theme.field.hover_bg, 0.08)
        } else {
            theme.field.bg
        };

        let radius = px(theme.frame.radius(FrameTier::Small));
        let hover_border = to_hsla(theme.accent.opacity(0.55));
        let current = self.value.to_string();
        let height = if self.compact {
            px(sizes.field_row)
        } else {
            px(sizes.input)
        };
        let text_size = if self.compact {
            TextSize::Md
        } else {
            TextSize::Base
        };
        let caret_h = if self.compact {
            px(sizes.icon_small)
        } else {
            px(sizes.icon)
        };

        let mut d = div()
            .id(self.id.clone())
            .h(height)
            .px(px(sizes.inset_x_compact))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(theme.frame.gap(FrameTier::Small)))
            .rounded(radius)
            .bg(to_hsla(bg))
            .border_1()
            .border_color(to_hsla(border))
            .when(is_disabled, |el| el.opacity(0.42));

        if let Some(w) = self.width {
            d = d.w(w);
        } else {
            d = d.w_full();
        }

        if let Some(ic) = self.leading_icon {
            d = d.child(
                Icon::new(ic)
                    .size(px(sizes.icon_small))
                    .color(if is_focused {
                        theme.accent
                    } else {
                        theme.text.muted
                    })
                    .theme(theme.clone()),
            );
        }

        let display_value: SharedString = if self.masked {
            SharedString::from("•".repeat(self.value.chars().count()))
        } else {
            self.value.clone()
        };
        let line_font = Font {
            family: if self.mono {
                MONO_FONT_FAMILY.into()
            } else {
                UI_FONT_FAMILY.into()
            },
            ..Default::default()
        };
        let line_text_color = to_hsla(if is_driven {
            theme.node.driven_fg
        } else {
            theme.text.primary
        });
        let show_editing = is_focused && !is_disabled && !is_driven;
        let drag_handler = if interactive {
            edit_state.as_ref().map(|st| {
                let current_drag = current.clone();
                let st_check = st.clone();
                let st_sel = st.clone();
                let st_end = st.clone();
                LineDragHandler {
                    is_selecting: Rc::new(move |cx| st_check.read(cx).selection.is_selecting),
                    on_select_index: Rc::new(move |idx, _, cx| {
                        st_sel.update(cx, |s, cx| {
                            s.selection.select_to(idx, &current_drag);
                            cx.notify();
                        });
                    }),
                    on_end_select: Rc::new(move |_, cx| {
                        st_end.update(cx, |s, _| s.selection.is_selecting = false);
                    }),
                }
            })
        } else {
            None
        };
        let on_scroll_change = edit_state.as_ref().map(|st| {
            let st_scroll = st.clone();
            Rc::new(move |sx: f32, cx: &mut App| {
                st_scroll.update(cx, |s, _| s.selection.scroll_x = sx);
            }) as Rc<dyn Fn(f32, &mut App)>
        });

        let line = EditableLine {
            logical: self.value.clone(),
            display: display_value,
            placeholder: self.placeholder,
            masked: self.masked,
            font: line_font,
            font_size: px(theme.typography.size(text_size)),
            text_color: line_text_color,
            placeholder_color: to_hsla(theme.text.muted),
            selection_bg: to_hsla(theme.accent.opacity(0.24)),
            selection_radius: px(theme.frame.radius_min),
            caret_color: to_hsla(theme.accent),
            caret_height: caret_h,
            align: LineAlign::Left,
            focused: show_editing,
            selection,
            layout_cache: layout_cache.clone(),
            on_scroll_change,
            drag_handler,
        };

        let content_row = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .child(line);

        d = d.child(content_row);

        if is_driven {
            d = d.child(
                Icon::new("link")
                    .size(px(sizes.icon_xs))
                    .color(theme.node.driven_fg)
                    .theme(theme.clone()),
            );
        } else if self.clearable && !self.value.is_empty() && interactive {
            let clear_cb = self.on_change.clone();
            let clear_state = edit_state.clone();
            let hover_bg = to_hsla(theme.button_hover_bg());
            d = d.child(
                div()
                    .id(SharedString::from(format!("{}-clear", self.id)))
                    .w(px(sizes.field_row))
                    .h(px(sizes.field_row))
                    .p(px(sizes.inset_icon_compact))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(theme.frame.radius_min))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
                    .when_some(clear_cb, |el, cb| {
                        el.on_mouse_down(MouseButton::Left, move |_, w, cx| {
                            cx.stop_propagation();
                            if let Some(ref st) = clear_state {
                                st.update(cx, |s, _| {
                                    s.selection.is_selecting = false;
                                    s.selection.move_to(0, "");
                                    s.selection.scroll_x = 0.0;
                                    s.pending_edit = None;
                                });
                            }
                            cb(String::new(), w, cx);
                        })
                    })
                    .child(
                        Icon::new("x")
                            .fill_height()
                            .color(theme.text.muted)
                            .theme(theme),
                    ),
            );
        }

        if interactive {
            d = d.cursor(CursorStyle::IBeam).when(!is_focused, |el| {
                el.hover(move |s| s.border_color(hover_border))
            });

            if let Some(handle) = active_focus {
                let focus_target = handle.clone();
                let focus_out_handle = handle.clone();
                let mouse_state = edit_state.clone();
                let blur_state = edit_state.clone();
                let select_on_focus = self.select_all_on_focus;
                let current_for_mouse = current.clone();
                let is_masked_mouse = self.masked;
                let hit_cache = layout_cache;
                let on_blur = self.on_blur;
                let current_for_blur = current.clone();

                d = d
                    .track_focus(&handle)
                    .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        let was_focused = focus_target.is_focused(window);
                        window.focus(&focus_target, cx);
                        if let Some(ref st) = mouse_state {
                            st.update(cx, |s, cx| {
                                s.was_focused = true;
                                let idx = hit_cache.borrow().hit_test_x(
                                    ev.position.x,
                                    &current_for_mouse,
                                    is_masked_mouse,
                                );
                                if (!was_focused && select_on_focus && !current_for_mouse.is_empty())
                                    || ev.click_count >= 3
                                {
                                    s.selection.select_all(&current_for_mouse);
                                    s.selection.is_selecting = false;
                                } else if ev.click_count == 2 {
                                    if is_masked_mouse {
                                        s.selection.select_all(&current_for_mouse);
                                    } else {
                                        let range = word_range_at(&current_for_mouse, idx);
                                        s.selection.select_range(range, &current_for_mouse);
                                    }
                                    s.selection.is_selecting = false;
                                } else if ev.modifiers.shift && was_focused {
                                    s.selection.select_to(idx, &current_for_mouse);
                                    s.selection.is_selecting = true;
                                } else {
                                    s.selection.move_to(idx, &current_for_mouse);
                                    s.selection.is_selecting = true;
                                }
                                cx.notify();
                            });
                        }
                    })
                    .on_mouse_down_out(move |_, window, cx| {
                        if focus_out_handle.is_focused(window) {
                            if let Some(ref st) = blur_state {
                                st.update(cx, |s, cx| {
                                    s.reset_selection();
                                    cx.notify();
                                });
                            }
                            window.blur(cx);
                            if let Some(ref blur_cb) = on_blur {
                                blur_cb(current_for_blur.clone(), window, cx);
                            }
                        }
                    });
            }

            let on_change = self.on_change;
            let on_submit = self.on_submit;
            let on_escape = self.on_escape;
            let is_masked = self.masked;
            let key_state = edit_state;
            d = d.on_key_down(move |ev: &KeyDownEvent, window, cx| {
                let key = ev.keystroke.key.as_str();
                let mods = ev.keystroke.modifiers;
                let primary_mod = mods.control || mods.platform;

                let commit_edit = |next: String, prev_sel: LineEditSelection, window: &mut Window, cx: &mut App| {
                    if let Some(ref st) = key_state {
                        st.update(cx, |s, _| {
                            s.pending_edit = Some((current.clone(), next.clone(), prev_sel));
                        });
                    }
                    if let Some(ref cb) = on_change {
                        cb(next, window, cx);
                    }
                };

                if key == "enter" {
                    cx.stop_propagation();
                    if let Some(ref st) = key_state {
                        st.update(cx, |s, _| s.selection.is_selecting = false);
                    }
                    if let Some(ref submit) = on_submit {
                        submit(current.clone(), window, cx);
                    }
                    return;
                }

                if key == "escape" {
                    cx.stop_propagation();
                    if let Some(ref st) = key_state {
                        st.update(cx, |s, _| {
                            s.selection.is_selecting = false;
                            let cur = s.selection.cursor();
                            s.selection.move_to(cur, &current);
                        });
                    }
                    if let Some(ref esc) = on_escape {
                        esc(window, cx);
                    } else {
                        window.blur(cx);
                    }
                    return;
                }

                if primary_mod && key.eq_ignore_ascii_case("a") {
                    cx.stop_propagation();
                    if !current.is_empty()
                        && let Some(ref st) = key_state
                    {
                        st.update(cx, |s, cx| {
                            s.selection.select_all(&current);
                            cx.notify();
                        });
                    }
                    return;
                }

                if primary_mod && key.eq_ignore_ascii_case("c") {
                    if !is_masked
                        && let Some(ref st) = key_state
                    {
                        let selected = {
                            let s = st.read(cx);
                            (!s.selection.is_empty())
                                .then(|| s.selection.selected_text(&current).to_string())
                        };
                        if let Some(selected) = selected {
                            cx.stop_propagation();
                            cx.write_to_clipboard(ClipboardItem::new_string(selected));
                        }
                    }
                    return;
                }

                if primary_mod && key.eq_ignore_ascii_case("x") {
                    if let Some(ref st) = key_state {
                        let cut = st.update(cx, |s, _| {
                            s.selection.clamp(&current);
                            if s.selection.is_empty() {
                                return None;
                            }
                            let prev_sel = s.selection.clone();
                            let selected = s.selection.selected_text(&current).to_string();
                            let next = s.selection.replace_selection(&current, "");
                            Some((selected, next, prev_sel))
                        });
                        if let Some((selected, next, prev_sel)) = cut {
                            cx.stop_propagation();
                            if !is_masked {
                                cx.write_to_clipboard(ClipboardItem::new_string(selected));
                            }
                            commit_edit(next, prev_sel, window, cx);
                        }
                    }
                    return;
                }

                if primary_mod && key.eq_ignore_ascii_case("v") {
                    if on_change.is_none() {
                        return;
                    }
                    if let Some(clip) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        cx.stop_propagation();
                        let sanitized = clip.replace("\r\n", " ").replace(['\r', '\n'], " ");
                        let (next, prev_sel) = if let Some(ref st) = key_state {
                            st.update(cx, |s, _| {
                                s.selection.clamp(&current);
                                let prev = s.selection.clone();
                                let next = s.selection.replace_selection(&current, &sanitized);
                                (next, prev)
                            })
                        } else {
                            let mut next = current.clone();
                            next.push_str(&sanitized);
                            (next, LineEditSelection::default())
                        };
                        commit_edit(next, prev_sel, window, cx);
                    }
                    return;
                }

                if key == "backspace" || key == "delete" {
                    if on_change.is_none() {
                        return;
                    }
                    cx.stop_propagation();
                    let edit = if let Some(ref st) = key_state {
                        st.update(cx, |s, _| {
                            s.selection.clamp(&current);
                            let prev = s.selection.clone();
                            let next = if key == "backspace" {
                                s.selection.delete_backward(&current, primary_mod)
                            } else {
                                s.selection.delete_forward(&current, primary_mod)
                            };
                            next.map(|n| (n, prev))
                        })
                    } else if key == "backspace" {
                        let mut next = current.clone();
                        next.pop();
                        Some((next, LineEditSelection::default()))
                    } else {
                        None
                    };
                    if let Some((next, prev_sel)) = edit {
                        commit_edit(next, prev_sel, window, cx);
                    }
                    return;
                }

                if matches!(key, "left" | "right" | "home" | "end") {
                    if matches!(key, "home" | "end") && current.is_empty() && !mods.shift {
                        return;
                    }
                    cx.stop_propagation();
                    if let Some(ref st) = key_state {
                        st.update(cx, |s, cx| {
                            s.selection
                                .handle_nav_key(key, mods.shift, primary_mod, &current);
                            cx.notify();
                        });
                    }
                    return;
                }

                if on_change.is_none() {
                    if !mods.control && !mods.platform && !mods.alt && key.eq_ignore_ascii_case("x")
                    {
                        cx.stop_propagation();
                    }
                    return;
                }
                if !mods.control
                    && !mods.platform
                    && !mods.alt
                    && let Some(ref ch) = ev.keystroke.key_char
                    && !ch.chars().any(|c| c.is_control())
                {
                    cx.stop_propagation();
                    let (next, prev_sel) = if let Some(ref st) = key_state {
                        st.update(cx, |s, _| {
                            s.selection.clamp(&current);
                            let prev = s.selection.clone();
                            let next = s.selection.replace_selection(&current, ch);
                            (next, prev)
                        })
                    } else {
                        let mut next = current.clone();
                        next.push_str(ch);
                        (next, LineEditSelection::default())
                    };
                    commit_edit(next, prev_sel, window, cx);
                }
                // Keep canvas Delete (`X`) from firing while this field is focused,
                // even when the platform keystroke has no typed character.
                if !mods.control && !mods.platform && !mods.alt && key.eq_ignore_ascii_case("x") {
                    cx.stop_propagation();
                }
            });
        }

        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segmented_option_icon_only_hides_the_label() {
        let opt = SegmentedOption::icon_only("plus").tooltip("Add");
        assert!(opt.is_icon_only());
        assert!(opt.label.is_empty());
        assert_eq!(opt.icon.as_deref(), Some("plus"));
        assert_eq!(opt.tooltip.as_deref(), Some("Add"));

        let labeled = SegmentedOption::new("Add").icon("plus");
        assert!(!labeled.is_icon_only());
        assert!(labeled.tooltip.is_none());
    }

    #[test]
    fn number_draft_formatting_normalizes_negative_zero() {
        assert_eq!(format_number_draft(-0.0, 0), "0");
        assert_eq!(format_number_draft(-0.0, 1), "0.0");
        assert_eq!(format_number_draft(-0.004, 1), "0.0");
        assert_eq!(format_number_draft(34.0, 0), "34");
        assert_eq!(format_number_draft(2.4, 1), "2.4");
        assert_eq!(format_number_draft(-12.5, 1), "-12.5");
    }

    #[test]
    fn number_draft_parsing_handles_units_clamping_and_invalid() {
        assert_eq!(parse_number_draft("34", "px", 0.0, 100.0), Some(34.0));
        assert_eq!(parse_number_draft(" 42 PX ", "px", 0.0, 100.0), Some(42.0));
        assert_eq!(parse_number_draft("150px", "px", 0.0, 100.0), Some(100.0));
        assert_eq!(parse_number_draft("-10", "px", 0.0, 100.0), Some(0.0));
        assert_eq!(parse_number_draft("-10", "px", -50.0, 50.0), Some(-10.0));
        assert_eq!(parse_number_draft(".5", "px", 0.0, 10.0), Some(0.5));
        assert_eq!(parse_number_draft("", "px", 0.0, 100.0), None);
        assert_eq!(parse_number_draft("   px  ", "px", 0.0, 100.0), None);
        assert_eq!(parse_number_draft("-", "px", -10.0, 10.0), None);
        assert_eq!(parse_number_draft(".", "px", 0.0, 10.0), None);
        assert_eq!(parse_number_draft("NaN", "px", 0.0, 10.0), None);
        assert_eq!(parse_number_draft("inf", "px", 0.0, 10.0), None);
        assert_eq!(parse_number_draft("abc", "px", 0.0, 10.0), None);
    }

    #[test]
    fn number_text_insertion_filters_replaces_and_inserts_at_cursor() {
        // Replacing all selected text on digit input
        assert_eq!(
            insert_number_text("34", 2, true, "7", "px", false, true),
            Some(("7".to_string(), 1))
        );
        // Ignored characters must return None (preserving selected_all)
        assert_eq!(
            insert_number_text("34", 2, true, "a", "px", false, true),
            None
        );
        // Cursor insertion in middle
        assert_eq!(
            insert_number_text("34", 1, false, "9", "px", false, true),
            Some(("394".to_string(), 2))
        );
        // Single decimal point only when allow_decimal is true
        assert_eq!(
            insert_number_text("24", 1, false, ".", "px", false, true),
            Some(("2.4".to_string(), 2))
        );
        assert_eq!(
            insert_number_text("24", 1, false, ".", "px", false, false),
            None
        );
        assert_eq!(
            insert_number_text("24", 2, false, "12.5", "px", false, false),
            Some(("24125".to_string(), 5))
        );
        assert_eq!(
            insert_number_text("2.4", 3, false, ".", "px", false, true),
            None
        );
        // Leading negative sign only when allow_negative is true
        assert_eq!(
            insert_number_text("12", 0, false, "-", "px", false, true),
            None
        );
        assert_eq!(
            insert_number_text("12", 0, false, "-", "px", true, true),
            Some(("-12".to_string(), 1))
        );
        assert_eq!(
            insert_number_text("12", 1, false, "-", "px", true, true),
            None
        );
        assert_eq!(
            insert_number_text("-12", 0, false, "-", "px", true, true),
            None
        );
        // Pasting formatted value with unit strips unit and non-numeric chars
        assert_eq!(
            insert_number_text("10", 2, true, " 12.5 px ", "px", false, true),
            Some(("12.5".to_string(), 4))
        );
    }

    #[test]
    fn number_input_compact_defaults_false_and_toggles() {
        assert!(!NumberInput::new("n-default", 12.0, 0.0..=100.0).compact);
        assert!(
            NumberInput::new("n-compact", 12.0, 0.0..=100.0)
                .compact()
                .compact
        );
    }

    #[test]
    fn number_input_visibility_and_tooltip_defaults_and_builders() {
        let default = NumberInput::new("n-vis-default", 12.0, 0.0..=100.0);
        assert!(default.show_label);
        assert!(default.show_steppers);
        assert!(default.allow_decimal);
        assert!(!default.signed);
        assert_eq!(default.scrub_speed, 1.0);
        assert_eq!(default.width, Some(px(108.0)));
        assert!(default.tooltip_title.is_none());
        assert!(default.tooltip_description.is_none());

        let configured = NumberInput::new("n-vis-custom", 12.0, 0.0..=100.0)
            .label("R")
            .show_label(false)
            .show_steppers(false)
            .fill_width()
            .integer()
            .signed(true)
            .scrub_speed(0.5)
            .tooltip("Corner Radius")
            .tooltip_description("px");
        assert!(!configured.show_label);
        assert!(!configured.show_steppers);
        assert!(!configured.allow_decimal);
        assert_eq!(configured.precision, 0);
        assert_eq!(configured.step, 1.0);
        assert!(configured.signed);
        assert_eq!(configured.scrub_speed, 0.5);
        assert_eq!(configured.width, None);
        assert_eq!(configured.tooltip_title.as_deref(), Some("Corner Radius"));
        assert_eq!(configured.tooltip_description.as_deref(), Some("px"));
    }

    #[test]
    fn number_input_signed_display_avoids_plus_zero() {
        assert_eq!(format_number_display(12.0, 0, true), "+12");
        assert_eq!(format_number_display(0.0, 0, true), "0");
        assert_eq!(format_number_display(0.001, 1, true), "0.0");
        assert_eq!(format_number_display(-4.0, 0, true), "-4");
        assert_eq!(normalize_number_value(12.6, 0.0, 100.0, false), 13.0);
    }

    #[test]
    fn number_input_compact_digits_width_scales_with_density_and_typography() {
        let mut theme = Theme::duckx_light();
        let w_desktop = NumberInput::compact_digits_width(3, &theme, Density::Desktop);
        let w_touch = NumberInput::compact_digits_width(3, &theme, Density::Touch);
        assert_eq!(w_desktop, px(44.0));
        assert_eq!(w_touch, px(52.0));
        assert!(
            NumberInput::compact_digits_width(0, &theme, Density::Desktop)
                == NumberInput::compact_digits_width(1, &theme, Density::Desktop)
        );

        theme.typography.md = 14.0;
        let w_larger_font = NumberInput::compact_digits_width(3, &theme, Density::Desktop);
        assert!(w_larger_font > w_desktop);
    }

    #[test]
    fn checkbox_defaults_and_builders() {
        let cb = Checkbox::new("cb-1", true)
            .indeterminate(true)
            .label("Enabled")
            .disabled(true)
            .driven(true);
        assert!(cb.checked);
        assert!(cb.indeterminate);
        assert_eq!(cb.label.as_deref(), Some("Enabled"));
        assert!(cb.disabled);
        assert!(cb.driven);
    }

    #[test]
    fn scrub_snaps_the_accumulator_at_the_ends_and_keeps_integer_fractions() {
        let (raw, shown) = apply_scrub(10.0, 0.4, 0.0, 100.0, false);
        assert!((raw - 10.4).abs() < 1e-4);
        assert_eq!(shown, 10.0);

        let (raw, shown) = apply_scrub(raw, 0.2, 0.0, 100.0, false);
        assert!((raw - 10.6).abs() < 1e-4);
        assert_eq!(shown, 11.0);

        let (raw, shown) = apply_scrub(99.0, 5.0, 0.0, 100.0, true);
        assert_eq!(shown, 100.0);
        assert_eq!(raw, 100.0);
        let (raw, shown) = apply_scrub(raw, -1.0, 0.0, 100.0, true);
        assert_eq!(shown, 99.0);
        assert_eq!(raw, 99.0);

        let (raw, shown) = apply_scrub(0.0, 0.4, 0.0, 100.0, false);
        assert!((raw - 0.4).abs() < 1e-4);
        assert_eq!(shown, 0.0);
        let (_, shown) = apply_scrub(raw, 0.2, 0.0, 100.0, false);
        assert_eq!(shown, 1.0);
    }

    #[test]
    fn vector_axis_change_handles_linked_scaling_zero_fallback_and_integer_rounding() {
        // Unlinked edit only changes target axis
        assert_eq!(
            apply_vector_axis_change(&[10.0, 20.0], 0, 15.5, 0.0..=100.0, true, false),
            vec![15.5, 20.0]
        );
        // Linked edit scales proportionally when old_val != 0
        assert_eq!(
            apply_vector_axis_change(&[10.0, 20.0], 0, 20.0, 0.0..=100.0, true, true),
            vec![20.0, 40.0]
        );
        // Linked edit falls back to additive delta when old_val == 0
        assert_eq!(
            apply_vector_axis_change(&[0.0, 15.0], 0, 5.0, 0.0..=100.0, true, true),
            vec![5.0, 20.0]
        );
        // Integer mode rounds and clamps
        assert_eq!(
            apply_vector_axis_change(&[10.0, 20.0], 0, 15.4, 0.0..=35.0, false, true),
            vec![15.0, 30.0]
        );
        assert_eq!(
            apply_vector_axis_change(&[10.0, 20.0], 0, 25.0, 0.0..=35.0, false, true),
            vec![25.0, 35.0]
        );
    }

    #[test]
    fn vector_axis_color_resolution_uses_theme_vector_and_custom_overrides() {
        let theme = Theme::duckx_light();

        // Default: axis color bars hidden
        let default_vec = VectorInput::vec3("v-def", [1.0, 2.0, 3.0], 0.0..=10.0);
        assert!(!default_vec.show_axis_colors);
        assert_eq!(
            resolve_vector_axis_color(
                default_vec.show_axis_colors,
                &default_vec.axis_colors,
                &theme,
                0
            ),
            None
        );

        // show_axis_colors(true) resolves theme.vector.x/y/z/w and None beyond 4 axes
        let themed_vec =
            VectorInput::vec4("v-themed", [1.0, 2.0, 3.0, 4.0], 0.0..=10.0).show_axis_colors(true);
        assert_eq!(
            (0..5)
                .map(|ix| resolve_vector_axis_color(
                    themed_vec.show_axis_colors,
                    &themed_vec.axis_colors,
                    &theme,
                    ix
                ))
                .collect::<Vec<_>>(),
            vec![
                Some(theme.vector.x),
                Some(theme.vector.y),
                Some(theme.vector.z),
                Some(theme.vector.w),
                None,
            ]
        );

        // Explicit axis_colors overrides theme.vector and enables bars for provided length
        let c0 = Color::hex(0x111111);
        let c1 = Color::hex(0x222222);
        let custom_vec =
            VectorInput::vec3("v-custom", [1.0, 2.0, 3.0], 0.0..=10.0).axis_colors(vec![c0, c1]);
        assert!(custom_vec.show_axis_colors);
        assert_eq!(
            resolve_vector_axis_color(
                custom_vec.show_axis_colors,
                &custom_vec.axis_colors,
                &theme,
                0
            ),
            Some(c0)
        );
        assert_eq!(
            resolve_vector_axis_color(
                custom_vec.show_axis_colors,
                &custom_vec.axis_colors,
                &theme,
                1
            ),
            Some(c1)
        );
        assert_eq!(
            resolve_vector_axis_color(
                custom_vec.show_axis_colors,
                &custom_vec.axis_colors,
                &theme,
                2
            ),
            None
        );

        // Explicitly disabling hides bars even if custom colors were set
        let hidden_vec = VectorInput::vec2("v-hidden", [1.0, 2.0], 0.0..=10.0)
            .axis_colors(vec![c0])
            .show_axis_colors(false);
        assert_eq!(
            resolve_vector_axis_color(
                hidden_vec.show_axis_colors,
                &hidden_vec.axis_colors,
                &theme,
                0
            ),
            None
        );

        // Passing an empty Vec to axis_colors disables bars
        let empty_vec = VectorInput::vec2("v-empty", [1.0, 2.0], 0.0..=10.0)
            .show_axis_colors(true)
            .axis_colors(vec![]);
        assert!(!empty_vec.show_axis_colors);
        assert_eq!(
            resolve_vector_axis_color(
                empty_vec.show_axis_colors,
                &empty_vec.axis_colors,
                &theme,
                0
            ),
            None
        );
    }

    #[test]
    fn number_input_supports_active_and_on_click() {
        let default_num = NumberInput::new("num-default", 4.0, 0.0..=64.0);
        assert!(!default_num.active);
        assert!(default_num.on_click.is_none());

        let active_num = NumberInput::new("num-active", 4.0, 0.0..=64.0)
            .active(true)
            .on_click(|_, _| {});
        assert!(active_num.active);
        assert!(active_num.on_click.is_some());
    }

    #[test]
    fn text_input_masked_defaults_false_and_toggles() {
        let default_input = TextInput::new("txt-default", "secret");
        assert!(!default_input.masked);

        let masked_input = TextInput::new("txt-masked", "secret").masked(true);
        assert!(masked_input.masked);
    }
}
