//! Composable Item-Builder sub-components (`ObjectBarItem` & `ObjectBarGroup`) for
//! [`ObjectBar`](crate::object_bar::ObjectBar).
//!
//! Wraps `gpui-duckx-primitives` controls so object toolbars share consistent `Small` / `compact`
//! sizing, automatic `theme` and `density` propagation, `.visible(bool)` gating, `DrivenBadge`
//! indicators, and toolbar-aware `ObjectBarPopover` spacing without boilerplate.

use std::ops::RangeInclusive;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ElementId, FocusHandle, IntoElement, Pixels, Point, SharedString,
    Window, div, px,
};
use gpui_duckx_primitives::{
    Axis, Badge, Button, ButtonVariant, ColorPicker, Dropdown, DropdownItem, DropdownOption, Frame,
    Icon, IconVariant, NumberInput, Popover, PopoverPlacement, Slider, SurfaceKind, Text, TextTone,
    Tooltip,
};
use gpui_duckx_theme::{
    Color, ColorFill, ControlSizes, Density, Elevation, FrameTier, LinearGradient, Theme,
};

use crate::nodes::DrivenBadge;

type ActionCallback = Rc<dyn Fn(&mut Window, &mut App)>;
type IndexCallback = Rc<dyn Fn(usize, &mut Window, &mut App)>;
type FloatCallback = Rc<dyn Fn(f32, &mut Window, &mut App)>;
type ColorCallback = Rc<dyn Fn(Color, &mut Window, &mut App)>;
type FillCallback = Rc<dyn Fn(ColorFill, &mut Window, &mut App)>;
type GradientCallback = Rc<dyn Fn(LinearGradient, &mut Window, &mut App)>;
type SelectCallback = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;
type CopyCallback = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;
type OpenChangeCallback = Rc<dyn Fn(bool, &mut Window, &mut App)>;
type CustomBuilder = Box<dyn FnOnce(&Theme, Density) -> AnyElement>;

/// Typed item descriptor rendered inside an [`ObjectBar`](crate::object_bar::ObjectBar) section or
/// trailing slot.
pub enum ObjectBarItem {
    Badge(ObjectBarBadge),
    Button(ObjectBarButton),
    Number(ObjectBarNumber),
    Color(ObjectBarColor),
    Slider(ObjectBarSlider),
    Dropdown(ObjectBarDropdown),
    Popover(ObjectBarPopover),
    Text(ObjectBarText),
    Custom(ObjectBarCustom),
}

impl ObjectBarItem {
    /// Creates a status/object-kind [`ObjectBarBadge`].
    pub fn badge(label: impl Into<SharedString>) -> ObjectBarBadge {
        ObjectBarBadge::new(label)
    }

    /// Creates a `Small` icon-only [`ObjectBarButton`].
    pub fn icon_button(
        id: impl Into<SharedString>,
        icon: impl Into<SharedString>,
    ) -> ObjectBarButton {
        ObjectBarButton::icon_square(id, icon)
    }

    /// Creates a `Small` labeled pill [`ObjectBarButton`].
    pub fn button(id: impl Into<SharedString>, label: impl Into<SharedString>) -> ObjectBarButton {
        ObjectBarButton::new(id, label)
    }

    /// Creates a toolbar-compact [`ObjectBarNumber`] (steppers hidden by default).
    pub fn number(
        id: impl Into<SharedString>,
        value: f32,
        range: RangeInclusive<f32>,
    ) -> ObjectBarNumber {
        ObjectBarNumber::new(id, value, range)
    }

    /// Creates a compact [`ObjectBarColor`] picker bound to a solid [`Color`].
    pub fn color(id: impl Into<SharedString>, color: Color) -> ObjectBarColor {
        ObjectBarColor::new(id, color)
    }

    /// Creates a compact [`ObjectBarColor`] picker bound to a [`ColorFill`] (solid or gradient).
    pub fn color_fill(id: impl Into<SharedString>, fill: ColorFill) -> ObjectBarColor {
        ObjectBarColor::fill(id, fill)
    }

    /// Creates a toolbar [`ObjectBarSlider`].
    pub fn slider(
        id: impl Into<SharedString>,
        value: f32,
        range: RangeInclusive<f32>,
    ) -> ObjectBarSlider {
        ObjectBarSlider::new(id, value, range)
    }

    /// Creates a compact [`ObjectBarDropdown`] from [`DropdownOption`] items.
    pub fn dropdown(
        id: impl Into<SharedString>,
        options: Vec<DropdownOption>,
        selected: Option<SharedString>,
    ) -> ObjectBarDropdown {
        ObjectBarDropdown::new(id, options, selected)
    }

    /// Creates a compact [`ObjectBarDropdown`] from [`DropdownItem`] entries (groups/separators).
    pub fn dropdown_items(
        id: impl Into<SharedString>,
        items: Vec<DropdownItem>,
        selected: Option<SharedString>,
    ) -> ObjectBarDropdown {
        ObjectBarDropdown::from_items(id, items, selected)
    }

    /// Creates an icon-square trigger + anchored floating [`Popover`](gpui_duckx_primitives::Popover).
    pub fn popover(id: impl Into<SharedString>, icon: impl Into<SharedString>) -> ObjectBarPopover {
        ObjectBarPopover::icon_square(id, icon)
    }

    /// Creates a labeled pill trigger + anchored floating [`Popover`](gpui_duckx_primitives::Popover).
    pub fn popover_button(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
    ) -> ObjectBarPopover {
        ObjectBarPopover::new(id, label)
    }

    /// Wraps any [`ObjectBarItem`] trigger with an anchored floating
    /// [`Popover`](gpui_duckx_primitives::Popover).
    pub fn popover_for(
        id: impl Into<SharedString>,
        trigger: impl Into<ObjectBarItem>,
    ) -> ObjectBarPopover {
        ObjectBarPopover::for_item(id, trigger)
    }

    /// Creates a compact toolbar readout [`ObjectBarText`].
    pub fn text(content: impl Into<SharedString>) -> ObjectBarText {
        ObjectBarText::new(content)
    }

    /// Wraps any pre-built GPUI element as a custom toolbar item.
    pub fn custom(el: impl IntoElement) -> ObjectBarCustom {
        ObjectBarCustom::new(el)
    }

    /// Wraps a lazy closure that receives the resolved `Theme` and `Density` from `ObjectBar`.
    pub fn custom_with(f: impl FnOnce(&Theme, Density) -> AnyElement + 'static) -> ObjectBarCustom {
        ObjectBarCustom::with_theme(f)
    }

    /// Returns `false` if `.visible(false)` was configured on the item.
    pub fn is_visible(&self) -> bool {
        match self {
            ObjectBarItem::Badge(b) => b.visible,
            ObjectBarItem::Button(b) => b.visible,
            ObjectBarItem::Number(n) => n.visible,
            ObjectBarItem::Color(c) => c.visible,
            ObjectBarItem::Slider(s) => s.visible,
            ObjectBarItem::Dropdown(d) => d.visible,
            ObjectBarItem::Popover(p) => {
                p.visible && p.trigger_item.as_ref().is_none_or(|t| t.is_visible())
            }
            ObjectBarItem::Text(t) => t.visible,
            ObjectBarItem::Custom(c) => c.visible,
        }
    }

    pub(crate) fn render_into(self, theme: &Theme, density: Density) -> Option<AnyElement> {
        if !self.is_visible() {
            return None;
        }
        let el = match self {
            ObjectBarItem::Badge(b) => b.render_into(theme, density),
            ObjectBarItem::Button(b) => b.render_into(theme, density),
            ObjectBarItem::Number(n) => n.render_into(theme, density),
            ObjectBarItem::Color(c) => c.render_into(theme, density),
            ObjectBarItem::Slider(s) => s.render_into(theme, density),
            ObjectBarItem::Dropdown(d) => d.render_into(theme, density),
            ObjectBarItem::Popover(p) => p.render_into(theme, density),
            ObjectBarItem::Text(t) => t.render_into(theme),
            ObjectBarItem::Custom(c) => c.render_into(theme, density),
        };
        Some(el)
    }

    /// Renders this item with an explicit theme so it can sit inside another popover.
    pub fn into_any_element(self, theme: &Theme, density: Density) -> AnyElement {
        self.render_into(theme, density)
            .unwrap_or_else(|| div().into_any_element())
    }
}

/// Group of [`ObjectBarItem`] controls rendered inside a transparent `Frame::small()` row and
/// automatically separated from sibling groups by a vertical divider.
pub struct ObjectBarGroup {
    pub(crate) items: Vec<ObjectBarItem>,
    pub(crate) visible: bool,
}

impl Default for ObjectBarGroup {
    fn default() -> Self {
        Self::new()
    }
}

impl ObjectBarGroup {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            visible: true,
        }
    }

    pub fn item(mut self, item: impl Into<ObjectBarItem>) -> Self {
        self.items.push(item.into());
        self
    }

    pub fn optional_item(mut self, item: Option<impl Into<ObjectBarItem>>) -> Self {
        if let Some(item) = item {
            self.items.push(item.into());
        }
        self
    }

    pub fn items<I>(mut self, items: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<ObjectBarItem>,
    {
        for item in items {
            self.items.push(item.into());
        }
        self
    }

    pub fn when(self, condition: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if condition { f(self) } else { self }
    }

    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    /// Returns `true` when the group is hidden or contains no visible items.
    pub fn is_empty(&self) -> bool {
        !self.visible || !self.items.iter().any(ObjectBarItem::is_visible)
    }
}

/// Compact badge item inside [`ObjectBar`](crate::object_bar::ObjectBar).
pub struct ObjectBarBadge {
    label: SharedString,
    icon: Option<SharedString>,
    icon_variant: IconVariant,
    color: Option<Color>,
    filled: bool,
    mono: bool,
    visible: bool,
}

impl ObjectBarBadge {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            icon_variant: IconVariant::Outline,
            color: None,
            filled: false,
            mono: false,
            visible: true,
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

    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    fn render_into(self, theme: &Theme, density: Density) -> AnyElement {
        let mut badge = Badge::new(self.label)
            .icon_variant(self.icon_variant)
            .filled(self.filled)
            .theme(theme.clone())
            .density(density);
        if let Some(ic) = self.icon {
            badge = badge.icon(ic);
        }
        if let Some(color) = self.color {
            badge = badge.color(color);
        }
        if self.mono {
            badge = badge.mono();
        }
        badge.into_any_element()
    }
}

impl From<ObjectBarBadge> for ObjectBarItem {
    fn from(value: ObjectBarBadge) -> Self {
        ObjectBarItem::Badge(value)
    }
}

/// Small toolbar button (icon-square or labeled pill) inside [`ObjectBar`](crate::object_bar::ObjectBar).
pub struct ObjectBarButton {
    id: SharedString,
    label: Option<SharedString>,
    icon: Option<SharedString>,
    icon_variant: IconVariant,
    variant: Option<ButtonVariant>,
    selected: bool,
    disabled: bool,
    danger: bool,
    driven: bool,
    width: Option<Pixels>,
    tooltip_title: Option<SharedString>,
    tooltip_shortcut: Option<SharedString>,
    tooltip_description: Option<SharedString>,
    on_click: Option<ActionCallback>,
    visible: bool,
}

impl ObjectBarButton {
    /// Creates a `Small` labeled button.
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: Some(label.into()),
            icon: None,
            icon_variant: IconVariant::Outline,
            variant: None,
            selected: false,
            disabled: false,
            danger: false,
            driven: false,
            width: None,
            tooltip_title: None,
            tooltip_shortcut: None,
            tooltip_description: None,
            on_click: None,
            visible: true,
        }
    }

    /// Creates a `Small` icon-square button.
    pub fn icon_square(id: impl Into<SharedString>, icon: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: None,
            icon: Some(icon.into()),
            icon_variant: IconVariant::Outline,
            variant: None,
            selected: false,
            disabled: false,
            danger: false,
            driven: false,
            width: None,
            tooltip_title: None,
            tooltip_shortcut: None,
            tooltip_description: None,
            on_click: None,
            visible: true,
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

    pub fn primary(mut self) -> Self {
        self.variant = Some(ButtonVariant::Primary);
        self
    }

    pub fn ghost(mut self) -> Self {
        self.variant = Some(ButtonVariant::Ghost);
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn danger(mut self, danger: bool) -> Self {
        self.danger = danger;
        self
    }

    pub fn driven(mut self, driven: bool) -> Self {
        self.driven = driven;
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    pub fn tooltip(mut self, title: impl Into<SharedString>) -> Self {
        self.tooltip_title = Some(title.into());
        self
    }

    pub fn tooltip_shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.tooltip_shortcut = Some(shortcut.into());
        self
    }

    pub fn tooltip_description(mut self, description: impl Into<SharedString>) -> Self {
        self.tooltip_description = Some(description.into());
        self
    }

    pub fn on_click(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(cb));
        self
    }

    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    fn render_into(self, theme: &Theme, density: Density) -> AnyElement {
        let mut btn = if let Some(label) = self.label {
            let mut b = Button::new(label);
            if let Some(ic) = self.icon {
                b = b.icon(ic);
            }
            b
        } else {
            Button::icon_square(self.icon.unwrap_or_else(|| "circle".into()))
        }
        .id(ElementId::Name(self.id))
        .small()
        .icon_variant(self.icon_variant)
        .selected(self.selected)
        .disabled(self.disabled)
        .danger(self.danger)
        .driven(self.driven)
        .theme(theme.clone())
        .density(density);

        if let Some(variant) = self.variant {
            btn = btn.variant(variant);
        }
        if let Some(w) = self.width {
            btn = btn.width(w);
        }
        if let Some(tip) = self.tooltip_title {
            btn = btn.tooltip(tip);
        }
        if let Some(sc) = self.tooltip_shortcut {
            btn = btn.tooltip_shortcut(sc);
        }
        if let Some(desc) = self.tooltip_description {
            btn = btn.tooltip_description(desc);
        }
        if let Some(cb) = self.on_click {
            btn = btn.on_click(move |w, cx| cb(w, cx));
        }
        btn.into_any_element()
    }
}

impl From<ObjectBarButton> for ObjectBarItem {
    fn from(value: ObjectBarButton) -> Self {
        ObjectBarItem::Button(value)
    }
}

/// Compact numeric scrubber/input item inside [`ObjectBar`](crate::object_bar::ObjectBar).
pub struct ObjectBarNumber {
    id: SharedString,
    value: f32,
    range: RangeInclusive<f32>,
    icon: Option<SharedString>,
    label: Option<SharedString>,
    show_label: Option<bool>,
    unit: Option<SharedString>,
    step: Option<f32>,
    precision: Option<usize>,
    allow_decimal: Option<bool>,
    integer: bool,
    signed: Option<bool>,
    scrub_speed: Option<f32>,
    show_steppers: bool,
    width: Option<Pixels>,
    tooltip_title: Option<SharedString>,
    tooltip_description: Option<SharedString>,
    disabled: bool,
    driven: bool,
    active: bool,
    driven_by: Option<SharedString>,
    focus_handle: Option<FocusHandle>,
    on_change: Option<FloatCallback>,
    on_click: Option<ActionCallback>,
    on_icon_click: Option<ActionCallback>,
    visible: bool,
}

impl ObjectBarNumber {
    pub fn new(id: impl Into<SharedString>, value: f32, range: RangeInclusive<f32>) -> Self {
        Self {
            id: id.into(),
            value,
            range,
            icon: None,
            label: None,
            show_label: None,
            unit: None,
            step: None,
            precision: None,
            allow_decimal: None,
            integer: false,
            signed: None,
            scrub_speed: None,
            show_steppers: false,
            width: None,
            tooltip_title: None,
            tooltip_description: None,
            disabled: false,
            driven: false,
            active: false,
            driven_by: None,
            focus_handle: None,
            on_change: None,
            on_click: None,
            on_icon_click: None,
            visible: true,
        }
    }

    pub fn icon(mut self, name: impl Into<SharedString>) -> Self {
        self.icon = Some(name.into());
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn show_label(mut self, show: bool) -> Self {
        self.show_label = Some(show);
        self
    }

    pub fn unit(mut self, unit: impl Into<SharedString>) -> Self {
        self.unit = Some(unit.into());
        self
    }

    pub fn step(mut self, step: f32) -> Self {
        self.step = Some(step);
        self
    }

    pub fn precision(mut self, decimals: usize) -> Self {
        self.precision = Some(decimals);
        self
    }

    pub fn allow_decimal(mut self, allow: bool) -> Self {
        self.allow_decimal = Some(allow);
        self
    }

    pub fn integer(mut self) -> Self {
        self.integer = true;
        self
    }

    pub fn signed(mut self, signed: bool) -> Self {
        self.signed = Some(signed);
        self
    }

    pub fn scrub_speed(mut self, speed: f32) -> Self {
        self.scrub_speed = Some(speed);
        self
    }

    pub fn show_steppers(mut self, show: bool) -> Self {
        self.show_steppers = show;
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    pub fn tooltip(mut self, title: impl Into<SharedString>) -> Self {
        self.tooltip_title = Some(title.into());
        self
    }

    pub fn tooltip_description(mut self, description: impl Into<SharedString>) -> Self {
        self.tooltip_description = Some(description.into());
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

    pub fn driven_by(mut self, driver: Option<impl Into<SharedString>>) -> Self {
        self.driven_by = driver.map(Into::into);
        self
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus_handle = Some(handle);
        self
    }

    pub fn on_change(mut self, cb: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(cb));
        self
    }

    pub fn on_click(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(cb));
        self
    }

    pub fn on_icon_click(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_icon_click = Some(Rc::new(cb));
        self
    }

    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    /// Resolves the effective outer width for the numeric field itself:
    /// explicit `.width(...)` if set, otherwise 3-digit compact width when bare (no label,
    /// unit, or steppers), or `72px` Desktop / `80px` Touch when labeled, with unit, or steppers.
    /// Any `.icon(...)` renders outside the input box and does not consume field width.
    pub fn resolved_width(&self, theme: &Theme, density: Density) -> Pixels {
        if let Some(w) = self.width {
            return w;
        }
        let has_label = self.show_label.unwrap_or_else(|| self.label.is_some())
            && self.label.as_deref().is_some_and(|l| !l.is_empty());
        let has_unit = self.unit.as_deref().is_some_and(|u| !u.is_empty());
        if !has_label && !has_unit && !self.show_steppers {
            NumberInput::compact_digits_width(3, theme, density)
        } else {
            let extra_inset = 2.0
                * (density.sizes().inset_x_compact - ControlSizes::DESKTOP.inset_x_compact)
                    .max(0.0);
            px(72.0 + extra_inset)
        }
    }

    fn render_into(self, theme: &Theme, density: Density) -> AnyElement {
        let width = self.resolved_width(theme, density);
        let is_driven = self.driven || self.driven_by.is_some();
        let show_label = self.show_label.unwrap_or_else(|| self.label.is_some());
        let leading_icon = self.icon.filter(|i| !i.is_empty());
        let icon_id = SharedString::from(format!("{}-icon", self.id));
        let tooltip_title = self.tooltip_title.filter(|t| !t.is_empty());
        let tooltip_description = self.tooltip_description.filter(|d| !d.is_empty());
        let icon_click = self.on_icon_click.or_else(|| self.on_click.clone());

        let mut input = NumberInput::new(ElementId::Name(self.id), self.value, self.range)
            .compact()
            .show_steppers(self.show_steppers)
            .show_label(show_label)
            .width(width)
            .disabled(self.disabled)
            .driven(is_driven)
            .active(self.active)
            .theme(theme.clone())
            .density(density);

        if self.integer {
            input = input.integer();
        }
        if let Some(allow) = self.allow_decimal {
            input = input.allow_decimal(allow);
        }
        if let Some(step) = self.step {
            input = input.step(step);
        }
        if let Some(precision) = self.precision {
            input = input.precision(precision);
        }
        if let Some(signed) = self.signed {
            input = input.signed(signed);
        }
        if let Some(speed) = self.scrub_speed {
            input = input.scrub_speed(speed);
        }
        if let Some(label) = self.label {
            input = input.label(label);
        }
        if let Some(unit) = self.unit {
            input = input.unit(unit);
        }
        if let Some(tip) = tooltip_title.clone() {
            input = input.tooltip(tip);
        }
        if let Some(desc) = tooltip_description.clone() {
            input = input.tooltip_description(desc);
        }
        if let Some(handle) = self.focus_handle {
            input = input.focus_handle(handle);
        }
        if let Some(cb) = self.on_change {
            input = input.on_change(move |v, w, cx| cb(v, w, cx));
        }
        if let Some(cb) = self.on_click {
            input = input.on_click(move |w, cx| cb(w, cx));
        }

        if leading_icon.is_some() || self.driven_by.is_some() {
            let mut row = Frame::small()
                .transparent()
                .row()
                .align_center()
                .theme(theme.clone())
                .density(density);

            if let Some(ic) = leading_icon {
                if let Some(cb) = icon_click {
                    let mut icon_btn = Button::icon_square(ic)
                        .id(ElementId::Name(icon_id))
                        .small()
                        .selected(self.active)
                        .disabled(self.disabled)
                        .driven(is_driven)
                        .on_click(move |w, cx| cb(w, cx))
                        .theme(theme.clone())
                        .density(density);
                    if let Some(tip_title) = tooltip_title {
                        icon_btn = icon_btn.tooltip(tip_title);
                    }
                    if let Some(tip_desc) = tooltip_description {
                        icon_btn = icon_btn.tooltip_description(tip_desc);
                    }
                    row = row.child(icon_btn);
                } else {
                    let icon_color = if self.active && !self.disabled {
                        theme.accent
                    } else {
                        theme.text.secondary
                    };
                    let mut icon_wrap = div()
                        .id(icon_id)
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(self.disabled, |d| d.opacity(0.42))
                        .child(
                            Icon::new(ic)
                                .size(px(density.sizes().icon_small))
                                .color(icon_color)
                                .theme(theme.clone()),
                        );
                    if let Some(tip_title) = tooltip_title {
                        let tip_desc = tooltip_description;
                        let tip_theme = theme.clone();
                        icon_wrap = icon_wrap.tooltip(move |_, cx| {
                            let mut t = Tooltip::new(tip_title.clone())
                                .theme(tip_theme.clone())
                                .density(density);
                            if let Some(ref d) = tip_desc {
                                t = t.description(d.clone());
                            }
                            t.into_view(cx)
                        });
                    }
                    row = row.child(icon_wrap);
                }
            }

            row = row.child(input);

            if let Some(driver) = self.driven_by {
                row = row.child(
                    DrivenBadge::new(driver)
                        .theme(theme.clone())
                        .density(density),
                );
            }
            row.into_any_element()
        } else {
            input.into_any_element()
        }
    }
}

impl From<ObjectBarNumber> for ObjectBarItem {
    fn from(value: ObjectBarNumber) -> Self {
        ObjectBarItem::Number(value)
    }
}

/// Compact color/fill picker item inside [`ObjectBar`](crate::object_bar::ObjectBar), with
/// automatic `DrivenBadge` swap when `driven_by` is set.
pub struct ObjectBarColor {
    id: SharedString,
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
    open: bool,
    draggable: bool,
    close_on_outside_click: bool,
    width: Option<Pixels>,
    disabled: bool,
    driven: bool,
    driven_by: Option<SharedString>,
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
    visible: bool,
}

impl ObjectBarColor {
    pub fn new(id: impl Into<SharedString>, color: Color) -> Self {
        Self::fill(id, ColorFill::Solid(color))
    }

    pub fn fill(id: impl Into<SharedString>, fill: impl Into<ColorFill>) -> Self {
        Self {
            id: id.into(),
            fill: fill.into(),
            allow_gradient: false,
            allow_radial_gradient: false,
            allow_extended_gradients: false,
            selected_index: None,
            show_hex: false,
            outline: false,
            label: None,
            tooltip_title: None,
            tooltip_description: None,
            open: false,
            draggable: true,
            close_on_outside_click: true,
            width: None,
            disabled: false,
            driven: false,
            driven_by: None,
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
            visible: true,
        }
    }

    pub fn allow_gradient(mut self, allow: bool) -> Self {
        self.allow_gradient = allow;
        self
    }

    pub fn allow_radial_gradient(mut self, allow: bool) -> Self {
        self.allow_radial_gradient = allow;
        self
    }

    pub fn allow_extended_gradients(mut self, allow: bool) -> Self {
        self.allow_extended_gradients = allow;
        self
    }

    pub fn selected_index(mut self, index: Option<usize>) -> Self {
        self.selected_index = index;
        self
    }

    pub fn on_select_index(mut self, cb: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select_index = Some(Rc::new(cb));
        self
    }

    pub fn draggable(mut self, draggable: bool) -> Self {
        self.draggable = draggable;
        self
    }

    pub fn close_on_outside_click(mut self, close: bool) -> Self {
        self.close_on_outside_click = close;
        self
    }

    pub fn show_hex(mut self, show: bool) -> Self {
        self.show_hex = show;
        self
    }

    pub fn outline(mut self, outline: bool) -> Self {
        self.outline = outline;
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn tooltip(mut self, title: impl Into<SharedString>) -> Self {
        self.tooltip_title = Some(title.into());
        self
    }

    pub fn tooltip_description(mut self, description: impl Into<SharedString>) -> Self {
        self.tooltip_description = Some(description.into());
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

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

    pub fn driven_by(mut self, driver: Option<impl Into<SharedString>>) -> Self {
        self.driven_by = driver.map(Into::into);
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

    pub fn on_eyedropper(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_eyedropper = Some(Rc::new(cb));
        self
    }

    pub fn on_copy(mut self, cb: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_copy = Some(Rc::new(cb));
        self
    }

    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    fn render_into(self, theme: &Theme, density: Density) -> AnyElement {
        if let Some(driver) = self.driven_by {
            let text = match self.label.or(self.tooltip_title) {
                Some(lbl) => SharedString::from(format!("{lbl} ← {driver}")),
                None => driver,
            };
            return DrivenBadge::new(text)
                .theme(theme.clone())
                .density(density)
                .into_any_element();
        }

        let mut picker = ColorPicker::fill(ElementId::Name(self.id), self.fill)
            .compact()
            .allow_gradient(self.allow_gradient)
            .allow_radial_gradient(self.allow_radial_gradient)
            .allow_extended_gradients(self.allow_extended_gradients)
            .selected_index(self.selected_index)
            .draggable(self.draggable)
            .close_on_outside_click(self.close_on_outside_click)
            .show_hex(self.show_hex)
            .outline(self.outline)
            .open(self.open)
            .disabled(self.disabled)
            .driven(self.driven)
            .custom_colors(self.custom_colors)
            .custom_gradients(self.custom_gradients)
            .theme(theme.clone())
            .density(density);

        if let Some(label) = self.label {
            picker = picker.label(label);
        }
        if let Some(tip) = self.tooltip_title {
            picker = picker.tooltip(tip);
        }
        if let Some(desc) = self.tooltip_description {
            picker = picker.tooltip_description(desc);
        }
        if let Some(w) = self.width {
            picker = picker.width(w);
        }
        if let Some(cb) = self.on_toggle_open {
            picker = picker.on_toggle_open(move |w, cx| cb(w, cx));
        }
        if let Some(cb) = self.on_close {
            picker = picker.on_close(move |w, cx| cb(w, cx));
        }
        if let Some(cb) = self.on_select_index {
            picker = picker.on_select_index(move |idx, w, cx| cb(idx, w, cx));
        }
        if let Some(cb) = self.on_change {
            picker = picker.on_change(move |c, w, cx| cb(c, w, cx));
        }
        if let Some(cb) = self.on_fill_change {
            picker = picker.on_fill_change(move |f, w, cx| cb(f, w, cx));
        }
        if let Some(cb) = self.on_add_color {
            picker = picker.on_add_color(move |c, w, cx| cb(c, w, cx));
        }
        if let Some(cb) = self.on_remove_color {
            picker = picker.on_remove_color(move |c, w, cx| cb(c, w, cx));
        }
        if let Some(cb) = self.on_add_gradient {
            picker = picker.on_add_gradient(move |g, w, cx| cb(g, w, cx));
        }
        if let Some(cb) = self.on_remove_gradient {
            picker = picker.on_remove_gradient(move |g, w, cx| cb(g, w, cx));
        }
        if let Some(cb) = self.on_eyedropper {
            picker = picker.on_eyedropper(move |w, cx| cb(w, cx));
        }
        if let Some(cb) = self.on_copy {
            picker = picker.on_copy(move |s, w, cx| cb(s, w, cx));
        }
        picker.into_any_element()
    }
}

impl From<ObjectBarColor> for ObjectBarItem {
    fn from(value: ObjectBarColor) -> Self {
        ObjectBarItem::Color(value)
    }
}

/// Toolbar slider item inside [`ObjectBar`](crate::object_bar::ObjectBar).
pub struct ObjectBarSlider {
    id: SharedString,
    value: f32,
    range: RangeInclusive<f32>,
    label: Option<SharedString>,
    unit: Option<SharedString>,
    precision: Option<usize>,
    width: Pixels,
    disabled: bool,
    driven: bool,
    on_change: Option<FloatCallback>,
    visible: bool,
}

impl ObjectBarSlider {
    pub fn new(id: impl Into<SharedString>, value: f32, range: RangeInclusive<f32>) -> Self {
        Self {
            id: id.into(),
            value,
            range,
            label: None,
            unit: None,
            precision: None,
            width: px(84.0),
            disabled: false,
            driven: false,
            on_change: None,
            visible: true,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn unit(mut self, unit: impl Into<SharedString>) -> Self {
        self.unit = Some(unit.into());
        self
    }

    pub fn precision(mut self, decimals: usize) -> Self {
        self.precision = Some(decimals);
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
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

    pub fn on_change(mut self, cb: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(cb));
        self
    }

    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    fn render_into(self, theme: &Theme, density: Density) -> AnyElement {
        let mut slider = Slider::new(ElementId::Name(self.id), self.value, self.range)
            .width(self.width)
            .disabled(self.disabled)
            .driven(self.driven)
            .theme(theme.clone())
            .density(density);

        if let Some(label) = self.label {
            slider = slider.label(label);
        }
        if let Some(unit) = self.unit {
            slider = slider.unit(unit);
        }
        if let Some(precision) = self.precision {
            slider = slider.precision(precision);
        }
        if let Some(cb) = self.on_change {
            slider = slider.on_change(move |v, w, cx| cb(v, w, cx));
        }
        slider.into_any_element()
    }
}

impl From<ObjectBarSlider> for ObjectBarItem {
    fn from(value: ObjectBarSlider) -> Self {
        ObjectBarItem::Slider(value)
    }
}

/// Compact dropdown item inside [`ObjectBar`](crate::object_bar::ObjectBar).
pub struct ObjectBarDropdown {
    id: SharedString,
    items: Vec<DropdownItem>,
    selected: Option<SharedString>,
    placeholder: Option<SharedString>,
    label: Option<SharedString>,
    icon: Option<SharedString>,
    width: Pixels,
    menu_width: Option<Pixels>,
    max_menu_height: Option<Pixels>,
    searchable: bool,
    clearable: bool,
    open: Option<bool>,
    disabled: bool,
    driven: bool,
    invalid: bool,
    focus_handle: Option<FocusHandle>,
    on_select: Option<SelectCallback>,
    on_clear: Option<ActionCallback>,
    on_open_change: Option<OpenChangeCallback>,
    visible: bool,
}

impl ObjectBarDropdown {
    pub fn new(
        id: impl Into<SharedString>,
        options: Vec<DropdownOption>,
        selected: Option<SharedString>,
    ) -> Self {
        Self::from_items(
            id,
            options.into_iter().map(DropdownItem::from).collect(),
            selected,
        )
    }

    pub fn from_items(
        id: impl Into<SharedString>,
        items: Vec<DropdownItem>,
        selected: Option<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            items,
            selected,
            placeholder: None,
            label: None,
            icon: None,
            width: px(120.0),
            menu_width: None,
            max_menu_height: None,
            searchable: false,
            clearable: false,
            open: None,
            disabled: false,
            driven: false,
            invalid: false,
            focus_handle: None,
            on_select: None,
            on_clear: None,
            on_open_change: None,
            visible: true,
        }
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn icon(mut self, name: impl Into<SharedString>) -> Self {
        self.icon = Some(name.into());
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    pub fn menu_width(mut self, width: Pixels) -> Self {
        self.menu_width = Some(width);
        self
    }

    pub fn max_menu_height(mut self, height: Pixels) -> Self {
        self.max_menu_height = Some(height);
        self
    }

    pub fn searchable(mut self, searchable: bool) -> Self {
        self.searchable = searchable;
        self
    }

    pub fn clearable(mut self, clearable: bool) -> Self {
        self.clearable = clearable;
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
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

    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus_handle = Some(handle);
        self
    }

    pub fn on_select(mut self, cb: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(cb));
        self
    }

    pub fn on_clear(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_clear = Some(Rc::new(cb));
        self
    }

    pub fn on_open_change(mut self, cb: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_open_change = Some(Rc::new(cb));
        self
    }

    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    fn render_into(self, theme: &Theme, density: Density) -> AnyElement {
        let mut dd = Dropdown::from_items(self.id, self.items, self.selected)
            .compact()
            .width(self.width)
            .searchable(self.searchable)
            .clearable(self.clearable)
            .disabled(self.disabled)
            .driven(self.driven)
            .invalid(self.invalid)
            .theme(theme.clone())
            .density(density);

        if let Some(placeholder) = self.placeholder {
            dd = dd.placeholder(placeholder);
        }
        if let Some(label) = self.label {
            dd = dd.label(label);
        }
        if let Some(icon) = self.icon {
            dd = dd.icon(icon);
        }
        if let Some(mw) = self.menu_width {
            dd = dd.menu_width(mw);
        }
        if let Some(mh) = self.max_menu_height {
            dd = dd.max_menu_height(mh);
        }
        if let Some(open) = self.open {
            dd = dd.open(open);
        }
        if let Some(handle) = self.focus_handle {
            dd = dd.focus_handle(handle);
        }
        if let Some(cb) = self.on_select {
            dd = dd.on_select(move |val, w, cx| cb(val, w, cx));
        }
        if let Some(cb) = self.on_clear {
            dd = dd.on_clear(move |w, cx| cb(w, cx));
        }
        if let Some(cb) = self.on_open_change {
            dd = dd.on_open_change(move |open, w, cx| cb(open, w, cx));
        }
        dd.into_any_element()
    }
}

impl From<ObjectBarDropdown> for ObjectBarItem {
    fn from(value: ObjectBarDropdown) -> Self {
        ObjectBarItem::Dropdown(value)
    }
}

/// Toolbar trigger button paired with an anchored floating
/// [`Popover`](gpui_duckx_primitives::Popover).
///
/// Automatically offsets the popover past `ObjectBar`'s `Medium` frame padding (`2 × medium.padding`)
/// and propagates `theme`/`density` to both trigger and popup.
pub struct ObjectBarPopover {
    id: SharedString,
    trigger_item: Option<Box<ObjectBarItem>>,
    label: Option<SharedString>,
    icon: Option<SharedString>,
    icon_variant: IconVariant,
    variant: Option<ButtonVariant>,
    selected: bool,
    disabled: bool,
    danger: bool,
    tooltip_title: Option<SharedString>,
    tooltip_shortcut: Option<SharedString>,
    tooltip_description: Option<SharedString>,
    on_click: Option<ActionCallback>,
    open: bool,
    placement: PopoverPlacement,
    gap: Option<Pixels>,
    offset: Point<Pixels>,
    viewport_margin: Option<Pixels>,
    auto_flip: bool,
    snap_to_window: bool,
    priority: usize,
    frame: Option<Box<Frame>>,
    frame_tier: Option<FrameTier>,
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
    content: Option<CustomBuilder>,
    on_close: Option<ActionCallback>,
    dismiss_on_outside_click: bool,
    consume_outside_press: bool,
    visible: bool,
}

impl ObjectBarPopover {
    /// Creates an `ObjectBarPopover` whose trigger is a `Small` labeled button.
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            trigger_item: None,
            label: Some(label.into()),
            icon: None,
            icon_variant: IconVariant::Outline,
            variant: None,
            selected: false,
            disabled: false,
            danger: false,
            tooltip_title: None,
            tooltip_shortcut: None,
            tooltip_description: None,
            on_click: None,
            open: false,
            placement: PopoverPlacement::BottomLeft,
            gap: None,
            offset: Point::default(),
            viewport_margin: None,
            auto_flip: true,
            snap_to_window: true,
            priority: 3,
            frame: None,
            frame_tier: None,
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
            content: None,
            on_close: None,
            dismiss_on_outside_click: true,
            consume_outside_press: true,
            visible: true,
        }
    }

    /// Creates an `ObjectBarPopover` whose trigger is a `Small` icon-square button.
    pub fn icon_square(id: impl Into<SharedString>, icon: impl Into<SharedString>) -> Self {
        let mut p = Self::new(id, "");
        p.label = None;
        p.icon = Some(icon.into());
        p
    }

    /// Creates an `ObjectBarPopover` anchored to any [`ObjectBarItem`] trigger (such as
    /// [`ObjectBarNumber`]).
    pub fn for_item(id: impl Into<SharedString>, trigger: impl Into<ObjectBarItem>) -> Self {
        let mut p = Self::new(id, "");
        p.label = None;
        p.trigger_item = Some(Box::new(trigger.into()));
        p
    }

    pub fn icon(mut self, name: impl Into<SharedString>) -> Self {
        self.icon = Some(name.into());
        self
    }

    pub fn icon_variant(mut self, variant: IconVariant) -> Self {
        self.icon_variant = variant;
        self
    }

    pub fn primary(mut self) -> Self {
        self.variant = Some(ButtonVariant::Primary);
        self
    }

    pub fn ghost(mut self) -> Self {
        self.variant = Some(ButtonVariant::Ghost);
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn danger(mut self, danger: bool) -> Self {
        self.danger = danger;
        self
    }

    pub fn tooltip(mut self, title: impl Into<SharedString>) -> Self {
        self.tooltip_title = Some(title.into());
        self
    }

    pub fn tooltip_shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.tooltip_shortcut = Some(shortcut.into());
        self
    }

    pub fn tooltip_description(mut self, description: impl Into<SharedString>) -> Self {
        self.tooltip_description = Some(description.into());
        self
    }

    pub fn on_click(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(cb));
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn placement(mut self, placement: PopoverPlacement) -> Self {
        self.placement = placement;
        self
    }

    pub fn gap(mut self, gap: Pixels) -> Self {
        self.gap = Some(gap);
        self
    }

    pub fn offset(mut self, offset: Point<Pixels>) -> Self {
        self.offset = offset;
        self
    }

    pub fn viewport_margin(mut self, margin: Pixels) -> Self {
        self.viewport_margin = Some(margin);
        self
    }

    pub fn auto_flip(mut self, flip: bool) -> Self {
        self.auto_flip = flip;
        self
    }

    pub fn snap_to_window(mut self, snap: bool) -> Self {
        self.snap_to_window = snap;
        self
    }

    pub fn priority(mut self, priority: usize) -> Self {
        self.priority = priority;
        self
    }

    pub fn frame(mut self, frame: Frame) -> Self {
        self.frame = Some(Box::new(frame));
        self
    }

    pub fn frame_tier(mut self, tier: FrameTier) -> Self {
        self.frame_tier = Some(tier);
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

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    pub fn height(mut self, height: Pixels) -> Self {
        self.height = Some(height);
        self
    }

    pub fn min_width(mut self, width: Pixels) -> Self {
        self.min_width = Some(width);
        self
    }

    pub fn max_width(mut self, width: Pixels) -> Self {
        self.max_width = Some(width);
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

    /// Lazy popup content builder invoked only when `.open(true)`.
    pub fn content(mut self, build: impl FnOnce(&Theme, Density) -> AnyElement + 'static) -> Self {
        self.content = Some(Box::new(build));
        self
    }

    pub fn on_close(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(cb));
        self
    }

    pub fn dismiss_on_outside_click(mut self, dismiss: bool) -> Self {
        self.dismiss_on_outside_click = dismiss;
        self
    }

    pub fn consume_outside_press(mut self, consume: bool) -> Self {
        self.consume_outside_press = consume;
        self
    }

    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    fn render_into(self, theme: &Theme, density: Density) -> AnyElement {
        let trigger: AnyElement = if let Some(item) = self.trigger_item {
            item.render_into(theme, density)
                .unwrap_or_else(|| div().into_any_element())
        } else {
            let mut btn = if let Some(label) = self.label {
                let mut b = Button::new(label);
                if let Some(ic) = self.icon {
                    b = b.icon(ic);
                }
                b
            } else {
                Button::icon_square(self.icon.unwrap_or_else(|| "circle".into()))
            }
            .id(ElementId::Name(self.id.clone()))
            .small()
            .icon_variant(self.icon_variant)
            .selected(self.selected)
            .disabled(self.disabled)
            .danger(self.danger)
            .theme(theme.clone())
            .density(density);

            if let Some(variant) = self.variant {
                btn = btn.variant(variant);
            }
            if !self.open {
                if let Some(tip) = self.tooltip_title {
                    btn = btn.tooltip(tip);
                }
                if let Some(sc) = self.tooltip_shortcut {
                    btn = btn.tooltip_shortcut(sc);
                }
                if let Some(desc) = self.tooltip_description {
                    btn = btn.tooltip_description(desc);
                }
            }
            if let Some(cb) = self.on_click {
                btn = btn.on_click(move |w, cx| cb(w, cx));
            }
            btn.into_any_element()
        };

        let gap = self
            .gap
            .unwrap_or_else(|| px(theme.frame.padding(FrameTier::Medium) * 2.0));
        let margin = self
            .viewport_margin
            .unwrap_or_else(|| px(theme.frame.padding(FrameTier::Large)));

        let mut popover = Popover::new(format!("{}-popover", self.id))
            .trigger(trigger)
            .open(self.open)
            .placement(self.placement)
            .gap(gap)
            .offset(self.offset)
            .viewport_margin(margin)
            .auto_flip(self.auto_flip)
            .snap_to_window(self.snap_to_window)
            .priority(self.priority)
            .dismiss_on_outside_click(self.dismiss_on_outside_click)
            .consume_outside_press(self.consume_outside_press)
            .theme(theme.clone())
            .density(density);

        if let Some(frame) = self.frame {
            popover = popover.frame(*frame);
        }
        if let Some(tier) = self.frame_tier {
            popover = popover.frame_tier(tier);
        }
        if let Some(surface) = self.surface {
            popover = popover.surface(surface);
        }
        if let Some(elevation) = self.elevation {
            popover = popover.elevation(elevation);
        }
        if let Some(bordered) = self.bordered {
            popover = popover.bordered(bordered);
        }
        if let Some(axis) = self.axis {
            popover = popover.axis(axis);
        }
        if self.align_center {
            popover = popover.align_center();
        }
        if self.justify_between {
            popover = popover.justify_between();
        }
        if let Some(w) = self.width {
            popover = popover.width(w);
        }
        if let Some(h) = self.height {
            popover = popover.height(h);
        }
        if let Some(mw) = self.min_width {
            popover = popover.min_width(mw);
        }
        if let Some(mw) = self.max_width {
            popover = popover.max_width(mw);
        }
        if let Some(cb) = self.on_close {
            popover = popover.on_close(move |w, cx| cb(w, cx));
        }

        if self.open {
            if let Some(content) = self.content {
                popover = popover.child(content(theme, density));
            }
            if !self.children.is_empty() {
                popover = popover.children(self.children);
            }
        }

        popover.into_any_element()
    }
}

impl From<ObjectBarPopover> for ObjectBarItem {
    fn from(value: ObjectBarPopover) -> Self {
        ObjectBarItem::Popover(value)
    }
}

/// Compact text readout item inside [`ObjectBar`](crate::object_bar::ObjectBar).
pub struct ObjectBarText {
    content: SharedString,
    mono: bool,
    tone: TextTone,
    color: Option<Color>,
    visible: bool,
}

impl ObjectBarText {
    pub fn new(content: impl Into<SharedString>) -> Self {
        Self {
            content: content.into(),
            mono: false,
            tone: TextTone::Secondary,
            color: None,
            visible: true,
        }
    }

    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    pub fn primary(mut self) -> Self {
        self.tone = TextTone::Primary;
        self.color = None;
        self
    }

    pub fn secondary(mut self) -> Self {
        self.tone = TextTone::Secondary;
        self.color = None;
        self
    }

    pub fn muted(mut self) -> Self {
        self.tone = TextTone::Muted;
        self.color = None;
        self
    }

    pub fn active(mut self) -> Self {
        self.tone = TextTone::Active;
        self.color = None;
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    fn render_into(self, theme: &Theme) -> AnyElement {
        let mut t = Text::new(self.content).xs().nowrap().theme(theme.clone());
        if self.mono {
            t = t.mono();
        }
        if let Some(color) = self.color {
            t = t.color(color);
        } else {
            t = t.tone(self.tone);
        }
        t.into_any_element()
    }
}

impl From<ObjectBarText> for ObjectBarItem {
    fn from(value: ObjectBarText) -> Self {
        ObjectBarItem::Text(value)
    }
}

enum CustomContent {
    Element(AnyElement),
    Builder(CustomBuilder),
}

/// Escape hatch for arbitrary elements inside [`ObjectBar`](crate::object_bar::ObjectBar).
pub struct ObjectBarCustom {
    content: CustomContent,
    visible: bool,
}

impl ObjectBarCustom {
    pub fn new(el: impl IntoElement) -> Self {
        Self {
            content: CustomContent::Element(el.into_any_element()),
            visible: true,
        }
    }

    pub fn with_theme(f: impl FnOnce(&Theme, Density) -> AnyElement + 'static) -> Self {
        Self {
            content: CustomContent::Builder(Box::new(f)),
            visible: true,
        }
    }

    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    fn render_into(self, theme: &Theme, density: Density) -> AnyElement {
        match self.content {
            CustomContent::Element(el) => el,
            CustomContent::Builder(build) => build(theme, density),
        }
    }
}

impl From<ObjectBarCustom> for ObjectBarItem {
    fn from(value: ObjectBarCustom) -> Self {
        ObjectBarItem::Custom(value)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{px, size};
    use gpui_duckx_primitives::{DropdownOption, NumberInput, PopoverPlacement};
    use gpui_duckx_theme::{Color, ColorFill, Density, Theme};

    use super::{
        ObjectBarBadge, ObjectBarButton, ObjectBarColor, ObjectBarDropdown, ObjectBarGroup,
        ObjectBarItem, ObjectBarNumber, ObjectBarPopover, ObjectBarSlider, ObjectBarText,
    };

    #[test]
    fn object_bar_item_factories_and_defaults() {
        let badge: ObjectBarItem = ObjectBarItem::badge("Text")
            .icon("typography")
            .filled(true)
            .into();
        assert!(badge.is_visible());

        let btn: ObjectBarItem = ObjectBarItem::icon_button("bold", "bold")
            .selected(true)
            .tooltip("Bold")
            .into();
        assert!(btn.is_visible());

        let pill: ObjectBarItem = ObjectBarItem::button("reset", "Reset").primary().into();
        assert!(pill.is_visible());

        let num = ObjectBarItem::number("stroke-w", 2.0, 0.0..=64.0)
            .integer()
            .driven_by(Some("Wire"));
        assert!(!num.show_steppers);
        assert_eq!(num.width, None);
        assert_eq!(num.driven_by.as_deref(), Some("Wire"));

        let col = ObjectBarItem::color("fill", Color::hex(0xf7995e))
            .label("Fill")
            .driven_by(Some("Mix"));
        assert_eq!(col.fill, ColorFill::Solid(Color::hex(0xf7995e)));
        assert_eq!(col.driven_by.as_deref(), Some("Mix"));

        let slider = ObjectBarItem::slider("opacity", 0.5, 0.0..=1.0);
        assert_eq!(slider.width, px(84.0));

        let dd = ObjectBarItem::dropdown(
            "blend",
            vec![DropdownOption::new("normal", "Normal")],
            Some("normal".into()),
        );
        assert_eq!(dd.width, px(120.0));

        let pop = ObjectBarItem::popover("round", "border-corner-rounded")
            .open(true)
            .tooltip("Round corner");
        assert_eq!(pop.placement, PopoverPlacement::BottomLeft);
        assert!(pop.open);

        let txt: ObjectBarItem = ObjectBarItem::text("120×80").mono().into();
        assert!(txt.is_visible());

        let hidden: ObjectBarItem = ObjectBarBadge::new("Hidden").visible(false).into();
        assert!(!hidden.is_visible());

        let _ = (
            ObjectBarButton::icon_square("x", "x"),
            ObjectBarNumber::new("n", 0.0, 0.0..=10.0),
            ObjectBarColor::new("c", Color::hex(0xffffff)),
            ObjectBarSlider::new("s", 1.0, 0.0..=1.0),
            ObjectBarDropdown::new("d", Vec::new(), None),
            ObjectBarPopover::new("p", "Open"),
            ObjectBarText::new("txt"),
            size(px(10.0), px(10.0)),
        );
    }

    #[test]
    fn object_bar_group_tracks_visibility_and_empty_state() {
        let empty = ObjectBarGroup::new();
        assert!(empty.is_empty());

        let all_hidden = ObjectBarGroup::new()
            .item(ObjectBarItem::badge("A").visible(false))
            .item(ObjectBarItem::text("B").visible(false));
        assert!(all_hidden.is_empty());

        let hidden_group = ObjectBarGroup::new()
            .item(ObjectBarItem::badge("Visible Item"))
            .visible(false);
        assert!(hidden_group.is_empty());

        let mixed = ObjectBarGroup::new()
            .item(ObjectBarItem::badge("Hidden").visible(false))
            .when(true, |g| g.item(ObjectBarItem::icon_button("ok", "check")))
            .optional_item(None::<ObjectBarButton>);
        assert!(!mixed.is_empty());
    }

    #[test]
    fn object_bar_number_resolved_width_adapts_to_chrome_and_density() {
        let theme = Theme::duckx_light();

        let bare = ObjectBarItem::number("bare", 12.0, 0.0..=256.0).integer();
        assert_eq!(
            bare.resolved_width(&theme, Density::Desktop),
            NumberInput::compact_digits_width(3, &theme, Density::Desktop)
        );
        assert_eq!(bare.resolved_width(&theme, Density::Desktop), px(44.0));
        assert_eq!(bare.resolved_width(&theme, Density::Touch), px(52.0));

        let hidden_label = ObjectBarItem::number("hidden-lbl", 12.0, 0.0..=256.0)
            .label("W")
            .show_label(false);
        assert_eq!(
            hidden_label.resolved_width(&theme, Density::Desktop),
            NumberInput::compact_digits_width(3, &theme, Density::Desktop)
        );

        let labeled = ObjectBarItem::number("labeled", 12.0, 0.0..=512.0)
            .integer()
            .label("Size");
        assert_eq!(labeled.resolved_width(&theme, Density::Desktop), px(72.0));
        assert_eq!(labeled.resolved_width(&theme, Density::Touch), px(80.0));

        let with_unit = ObjectBarItem::number("unit", 12.0, 0.0..=100.0).unit("px");
        assert_eq!(with_unit.resolved_width(&theme, Density::Desktop), px(72.0));
        assert_eq!(with_unit.resolved_width(&theme, Density::Touch), px(80.0));

        let with_steppers =
            ObjectBarItem::number("steppers", 12.0, 0.0..=100.0).show_steppers(true);
        assert_eq!(
            with_steppers.resolved_width(&theme, Density::Desktop),
            px(72.0)
        );
        assert_eq!(
            with_steppers.resolved_width(&theme, Density::Touch),
            px(80.0)
        );

        let explicit = ObjectBarItem::number("explicit", 12.0, 0.0..=100.0).width(px(96.0));
        assert_eq!(explicit.resolved_width(&theme, Density::Desktop), px(96.0));
        assert_eq!(explicit.resolved_width(&theme, Density::Touch), px(96.0));

        let with_icon = ObjectBarItem::number("icon", 12.0, 0.0..=512.0)
            .integer()
            .icon("border-radius");
        assert_eq!(
            with_icon.resolved_width(&theme, Density::Desktop),
            NumberInput::compact_digits_width(3, &theme, Density::Desktop)
        );
        assert_eq!(
            with_icon.resolved_width(&theme, Density::Touch),
            NumberInput::compact_digits_width(3, &theme, Density::Touch)
        );
    }

    #[test]
    fn object_bar_color_supports_outline_and_tooltip() {
        let default_col = ObjectBarItem::color("fill", Color::hex(0xf7995e));
        assert!(!default_col.outline);
        assert_eq!(default_col.label, None);
        assert_eq!(default_col.tooltip_title, None);

        let stroke_col = ObjectBarItem::color("stroke", Color::hex(0x40434c))
            .outline(true)
            .tooltip("Stroke")
            .tooltip_description("Border color");
        assert!(stroke_col.outline);
        assert_eq!(stroke_col.tooltip_title.as_deref(), Some("Stroke"));
        assert_eq!(
            stroke_col.tooltip_description.as_deref(),
            Some("Border color")
        );
    }

    #[test]
    fn object_bar_number_and_popover_for_support_trigger_callbacks_and_visibility() {
        let default_num = ObjectBarItem::number("w", 2.0, 0.0..=64.0);
        assert!(!default_num.active);
        assert!(default_num.on_click.is_none());
        assert!(default_num.on_icon_click.is_none());

        let active_num = ObjectBarItem::number("w", 2.0, 0.0..=64.0)
            .integer()
            .icon("border-outer")
            .active(true)
            .on_click(|_, _| {})
            .on_icon_click(|_, _| {});
        assert!(active_num.active);
        assert!(active_num.on_click.is_some());
        assert!(active_num.on_icon_click.is_some());

        let pop: ObjectBarItem = ObjectBarItem::popover_for("stroke-dash", active_num)
            .open(true)
            .into();
        assert!(pop.is_visible());
        if let ObjectBarItem::Popover(inner) = &pop {
            assert_eq!(inner.placement, PopoverPlacement::BottomLeft);
            assert!(inner.open);
            assert!(inner.trigger_item.is_some());
        } else {
            panic!("expected ObjectBarItem::Popover");
        }

        let hidden_trigger: ObjectBarItem = ObjectBarItem::popover_for(
            "stroke-dash-hidden",
            ObjectBarItem::number("w-hidden", 2.0, 0.0..=64.0).visible(false),
        )
        .into();
        assert!(!hidden_trigger.is_visible());
    }
}
