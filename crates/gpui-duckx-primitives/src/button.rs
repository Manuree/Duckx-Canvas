//! Single multi-layout `Button` primitive (DESIGN.md §8, §9.1).
//!
//! Layouts (`Pill`, `IconSquare`, `Toolbar`, `ListRow`, `TabStrip`) alter geometry
//! only — colors and state transitions come uniformly from `Theme::button`.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, BoxShadow, ElementId, IntoElement, MouseButton, ParentElement, Pixels, RenderOnce,
    SharedString, Styled, Window, canvas, div, point, px,
};
use gpui_duckx_theme::{Color, ControlSizes, Density, FrameTier, TextSize, Theme};

use crate::activatable_press::remember_activatable_hitbox;
use crate::feedback::Tooltip;
use crate::icon::{Icon, IconSize, IconVariant};
use crate::text::Text;
use crate::theme_ext::{InteractionState, resolve_theme, to_hsla};

pub type ButtonCallback = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ButtonLayout {
    #[default]
    Pill,
    IconSquare,
    Toolbar,
    ListRow,
    TabStrip,
}

impl ButtonLayout {
    pub const ALL: [ButtonLayout; 5] = [
        ButtonLayout::Pill,
        ButtonLayout::IconSquare,
        ButtonLayout::Toolbar,
        ButtonLayout::ListRow,
        ButtonLayout::TabStrip,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ButtonLayout::Pill => "Pill",
            ButtonLayout::IconSquare => "IconSquare",
            ButtonLayout::Toolbar => "Toolbar",
            ButtonLayout::ListRow => "ListRow",
            ButtonLayout::TabStrip => "TabStrip",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonVariant {
    Primary,
    #[default]
    Secondary,
    Ghost,
}

/// 3-tier height scale for [`Button`] (`22 / 28 / 34px` Desktop, `32 / 38 / 44px` Touch).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ButtonSize {
    Small,
    Medium,
    #[default]
    Large,
}

impl ButtonSize {
    pub const ALL: [ButtonSize; 3] = [ButtonSize::Small, ButtonSize::Medium, ButtonSize::Large];

    pub fn label(self) -> &'static str {
        match self {
            ButtonSize::Small => "Small",
            ButtonSize::Medium => "Medium",
            ButtonSize::Large => "Large",
        }
    }

    pub fn height(self, sizes: &ControlSizes) -> f32 {
        match self {
            ButtonSize::Small => sizes.button_sm,
            ButtonSize::Medium => sizes.button_md,
            ButtonSize::Large => sizes.button_lg,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ResolvedColors {
    bg: Color,
    hover_bg: Color,
    active_bg: Color,
    border: Color,
    border_hover: Color,
    border_active: Color,
    fg: Color,
    hover_fg: Color,
    active_fg: Color,
    opacity: f32,
}

/// Reusable button supporting Pill, IconSquare, Toolbar, ListRow, and TabStrip layouts.
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    layout: ButtonLayout,
    variant: ButtonVariant,
    label: Option<SharedString>,
    trailing: Option<SharedString>,
    icon: Option<SharedString>,
    icon_variant: IconVariant,
    icon_sizing: Option<IconSize>,
    width: Option<Pixels>,
    height: Option<Pixels>,
    padding: Option<Pixels>,
    frame_tier: FrameTier,
    size: ButtonSize,
    fill_horizontal: bool,
    selected: bool,
    disabled: bool,
    danger: bool,
    driven: bool,
    focused: bool,
    force_state: Option<InteractionState>,
    tooltip_title: Option<SharedString>,
    tooltip_shortcut: Option<SharedString>,
    tooltip_description: Option<SharedString>,
    on_click: Option<ButtonCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl Button {
    pub fn new(label: impl Into<SharedString>) -> Self {
        let label: SharedString = label.into();
        let id = SharedString::from(format!("btn-pill-{}", label));
        Self {
            id: ElementId::Name(id),
            layout: ButtonLayout::Pill,
            variant: ButtonVariant::Secondary,
            label: Some(label),
            trailing: None,
            icon: None,
            icon_variant: IconVariant::Outline,
            icon_sizing: None,
            width: None,
            height: None,
            padding: None,
            frame_tier: FrameTier::Small,
            size: ButtonSize::Large,
            fill_horizontal: false,
            selected: false,
            disabled: false,
            danger: false,
            driven: false,
            focused: false,
            force_state: None,
            tooltip_title: None,
            tooltip_shortcut: None,
            tooltip_description: None,
            on_click: None,
            theme: None,
            density: None,
        }
    }

    pub fn icon_square(icon: impl Into<SharedString>) -> Self {
        let icon: SharedString = icon.into();
        Self {
            id: ElementId::Name(SharedString::from(format!("btn-sq-{}", icon))),
            layout: ButtonLayout::IconSquare,
            icon: Some(icon),
            ..Self::empty_base()
        }
    }

    pub fn close() -> Self {
        Self::icon_square("x")
    }

    pub fn toolbar_icon(icon: impl Into<SharedString>) -> Self {
        let icon: SharedString = icon.into();
        Self {
            id: ElementId::Name(SharedString::from(format!("btn-tb-{}", icon))),
            layout: ButtonLayout::Toolbar,
            icon: Some(icon),
            ..Self::empty_base()
        }
    }

    pub fn list_row(label: impl Into<SharedString>, trailing: impl Into<SharedString>) -> Self {
        let label: SharedString = label.into();
        let trailing: SharedString = trailing.into();
        Self {
            id: ElementId::Name(SharedString::from(format!("btn-row-{}", label))),
            layout: ButtonLayout::ListRow,
            label: Some(label),
            trailing: Some(trailing),
            fill_horizontal: true,
            ..Self::empty_base()
        }
    }

    pub fn tab_strip(label: impl Into<SharedString>) -> Self {
        let label: SharedString = label.into();
        Self {
            id: ElementId::Name(SharedString::from(format!("btn-tab-{}", label))),
            layout: ButtonLayout::TabStrip,
            label: Some(label),
            ..Self::empty_base()
        }
    }

    fn empty_base() -> Self {
        Self {
            id: ElementId::Name("btn".into()),
            layout: ButtonLayout::Pill,
            variant: ButtonVariant::Secondary,
            label: None,
            trailing: None,
            icon: None,
            icon_variant: IconVariant::Outline,
            icon_sizing: None,
            width: None,
            height: None,
            padding: None,
            frame_tier: FrameTier::Small,
            size: ButtonSize::Large,
            fill_horizontal: false,
            selected: false,
            disabled: false,
            danger: false,
            driven: false,
            focused: false,
            force_state: None,
            tooltip_title: None,
            tooltip_shortcut: None,
            tooltip_description: None,
            on_click: None,
            theme: None,
            density: None,
        }
    }

    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = id.into();
        self
    }

    pub fn layout(mut self, layout: ButtonLayout) -> Self {
        self.layout = layout;
        self
    }

    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn primary(self) -> Self {
        self.variant(ButtonVariant::Primary)
    }

    pub fn ghost(self) -> Self {
        self.variant(ButtonVariant::Ghost)
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn trailing(mut self, trailing: impl Into<SharedString>) -> Self {
        self.trailing = Some(trailing.into());
        self
    }

    pub fn icon(mut self, name: impl Into<SharedString>) -> Self {
        self.icon = Some(name.into());
        self
    }

    pub fn icon_variant(mut self, variant: IconVariant) -> Self {
        self.icon_variant = variant;
        self
    }

    /// Sets an explicit fixed square size for the button's icon.
    pub fn icon_size(mut self, size: Pixels) -> Self {
        self.icon_sizing = Some(IconSize::Fixed(size));
        self
    }

    /// Sets the [`IconSize`] mode for the button's icon.
    pub fn icon_sizing(mut self, sizing: IconSize) -> Self {
        self.icon_sizing = Some(sizing);
        self
    }

    /// Makes the button's icon fill the inner content area on both axes.
    pub fn icon_fill(self) -> Self {
        self.icon_sizing(IconSize::Fill)
    }

    /// Makes the button's icon fill the inner height with a 1:1 aspect ratio.
    pub fn icon_fill_height(self) -> Self {
        self.icon_sizing(IconSize::FillHeight)
    }

    /// Makes the button's icon fill the inner width with a 1:1 aspect ratio.
    pub fn icon_fill_width(self) -> Self {
        self.icon_sizing(IconSize::FillWidth)
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    pub fn height(mut self, height: Pixels) -> Self {
        self.height = Some(height);
        self
    }

    /// Sets uniform inner padding around the button's content.
    pub fn padding(mut self, padding: Pixels) -> Self {
        self.padding = Some(padding);
        self
    }

    /// Sets the 3-tier [`ButtonSize`] (`Small` / `Medium` / `Large`).
    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    /// Uses the `Small` height tier (`22px` Desktop / `32px` Touch).
    pub fn small(self) -> Self {
        self.size(ButtonSize::Small)
    }

    /// Uses the `Medium` height tier (`28px` Desktop / `38px` Touch).
    pub fn medium(self) -> Self {
        self.size(ButtonSize::Medium)
    }

    /// Uses the `Large` height tier (`34px` Desktop / `44px` Touch, default).
    pub fn large(self) -> Self {
        self.size(ButtonSize::Large)
    }

    /// Alias for [`Button::small`] (compact chip height).
    pub fn compact(self) -> Self {
        self.small()
    }

    pub fn fill(mut self) -> Self {
        self.fill_horizontal = true;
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

    /// Forces a visual state (used by Storybook state matrices).
    /// Keyboard focus ring (focus-visible). The parent decides which button is
    /// focused, such as the active button of a `Dialog`.
    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    /// Accent ring painted outside the button border for keyboard focus.
    pub fn focus_ring(theme: &Theme) -> BoxShadow {
        BoxShadow {
            color: to_hsla(theme.accent.opacity(0.6)),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(2.0),
            inset: false,
        }
    }

    pub fn force_state(mut self, state: Option<InteractionState>) -> Self {
        self.force_state = state;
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

    pub fn theme(mut self, theme: Theme) -> Self {
        self.theme = Some(theme);
        self
    }

    pub fn density(mut self, density: Density) -> Self {
        self.density = Some(density);
        self
    }

    /// Sets the [`FrameTier`] used for the button's corner radius (defaults to [`FrameTier::Small`]).
    ///
    /// Use [`FrameTier::Medium`] when a button sits directly inside a [`FrameTier::Large`] frame
    /// without an intermediate padded Medium wrapper (such as `ToolDock`), preserving Nested Curves.
    pub fn frame_tier(mut self, tier: FrameTier) -> Self {
        self.frame_tier = tier;
        self
    }

    fn resolve_colors(&self, theme: &Theme) -> ResolvedColors {
        let btn = &theme.button;
        let idle_bg = match self.variant {
            ButtonVariant::Primary => theme.button_active_bg(),
            ButtonVariant::Secondary => theme.button_bg(),
            ButtonVariant::Ghost => Color::TRANSPARENT,
        };
        let idle_border = match self.variant {
            ButtonVariant::Primary => btn.border_active,
            ButtonVariant::Secondary => btn.border_idle,
            ButtonVariant::Ghost => Color::TRANSPARENT,
        };
        let idle_fg = match self.variant {
            ButtonVariant::Primary => btn.active_fg,
            ButtonVariant::Secondary | ButtonVariant::Ghost => btn.idle_fg,
        };

        let is_disabled = self.disabled || self.force_state == Some(InteractionState::Disabled);
        let is_driven = self.driven || self.force_state == Some(InteractionState::Driven);
        let is_danger = self.danger || self.force_state == Some(InteractionState::Danger);
        let is_active = self.selected || self.force_state == Some(InteractionState::Active);
        let is_hover = self.force_state == Some(InteractionState::Hover);
        let danger_idle_border = if self.variant == ButtonVariant::Ghost {
            Color::TRANSPARENT
        } else {
            btn.danger_border_idle
        };

        if is_disabled {
            let border = if is_danger {
                danger_idle_border
            } else {
                idle_border
            };
            let fg = if is_danger { btn.danger_fg } else { idle_fg };
            return ResolvedColors {
                bg: idle_bg,
                hover_bg: idle_bg,
                active_bg: idle_bg,
                border,
                border_hover: border,
                border_active: border,
                fg,
                hover_fg: fg,
                active_fg: fg,
                opacity: 0.42,
            };
        }

        if is_driven {
            let driven_border = theme.node.driven_fg.opacity(0.45);
            return ResolvedColors {
                bg: idle_bg,
                hover_bg: idle_bg,
                active_bg: idle_bg,
                border: driven_border,
                border_hover: driven_border,
                border_active: driven_border,
                fg: theme.node.driven_fg,
                hover_fg: theme.node.driven_fg,
                active_fg: theme.node.driven_fg,
                opacity: 0.9,
            };
        }

        if is_danger {
            let bg = if is_active {
                btn.danger_active_bg
            } else if is_hover {
                btn.danger_hover_bg
            } else {
                idle_bg
            };
            let border = if is_active {
                btn.danger_active_bg
            } else if is_hover {
                btn.danger_border_hover
            } else {
                danger_idle_border
            };
            let fg = if is_active {
                btn.danger_active_fg
            } else if is_hover {
                btn.danger_hover_fg
            } else {
                btn.danger_fg
            };
            return ResolvedColors {
                bg,
                hover_bg: btn.danger_hover_bg,
                active_bg: btn.danger_active_bg,
                border,
                border_hover: btn.danger_border_hover,
                border_active: btn.danger_active_bg,
                fg,
                hover_fg: btn.danger_hover_fg,
                active_fg: btn.danger_active_fg,
                opacity: 1.0,
            };
        }

        if is_active {
            let active_bg = theme.button_active_bg();
            return ResolvedColors {
                bg: active_bg,
                hover_bg: active_bg,
                active_bg,
                border: btn.border_active,
                border_hover: btn.border_active,
                border_active: btn.border_active,
                fg: btn.active_fg,
                hover_fg: btn.active_fg,
                active_fg: btn.active_fg,
                opacity: 1.0,
            };
        }

        if is_hover {
            let hover_bg = theme.button_hover_bg();
            return ResolvedColors {
                bg: hover_bg,
                hover_bg,
                active_bg: theme.button_active_bg(),
                border: btn.border_hover,
                border_hover: btn.border_hover,
                border_active: btn.border_active,
                fg: theme.text.primary,
                hover_fg: theme.text.primary,
                active_fg: btn.active_fg,
                opacity: 1.0,
            };
        }

        let hover_fg = if self.variant == ButtonVariant::Primary {
            btn.active_fg
        } else {
            theme.text.primary
        };
        ResolvedColors {
            bg: idle_bg,
            hover_bg: theme.button_hover_bg(),
            active_bg: theme.button_active_bg(),
            border: idle_border,
            border_hover: btn.border_hover,
            border_active: btn.border_active,
            fg: idle_fg,
            hover_fg,
            active_fg: btn.active_fg,
            opacity: 1.0,
        }
    }

    fn is_icon_only(&self) -> bool {
        let has_label = self.label.as_ref().is_some_and(|l| !l.is_empty());
        let has_trailing = self.trailing.as_ref().is_some_and(|t| !t.is_empty());
        self.icon.is_some() && !has_label && !has_trailing
    }

    fn resolved_text_size(&self) -> TextSize {
        match self.size {
            ButtonSize::Small => TextSize::Xs,
            ButtonSize::Medium => TextSize::Md,
            ButtonSize::Large => {
                if matches!(self.layout, ButtonLayout::ListRow | ButtonLayout::TabStrip) {
                    TextSize::Base
                } else {
                    TextSize::Lg
                }
            }
        }
    }

    fn resolved_icon_sizing(&self, sizes: &ControlSizes) -> IconSize {
        if let Some(sizing) = self.icon_sizing {
            sizing
        } else if self.is_icon_only() {
            IconSize::FillHeight
        } else if self.size == ButtonSize::Small {
            IconSize::Fixed(px(sizes.icon_xs))
        } else {
            IconSize::Fixed(px(sizes.icon_small))
        }
    }

    fn resolved_icon_padding(&self, height: Pixels, sizes: &ControlSizes) -> Pixels {
        if let Some(p) = self.padding {
            p
        } else if height < px(sizes.button_md) {
            px(sizes.inset_icon_compact)
        } else if height < px(sizes.button_lg) {
            px(sizes.inset_icon_medium)
        } else {
            px(sizes.inset_icon)
        }
    }

    fn resolved_inset_x(&self, sizes: &ControlSizes) -> Pixels {
        match self.size {
            ButtonSize::Small => px(sizes.inset_x_compact),
            ButtonSize::Medium => px(sizes.inset_x_medium),
            ButtonSize::Large => px(sizes.inset_x),
        }
    }

    fn resolved_radius(&self, theme: &Theme) -> Pixels {
        px(theme.frame.radius(self.frame_tier))
    }

    pub fn chrome_shadow(theme: &Theme) -> Option<Vec<BoxShadow>> {
        if theme.button.shadow_opacity <= 0.0 {
            None
        } else {
            Some(vec![BoxShadow {
                color: to_hsla(Color::BLACK.with_alpha(theme.button.shadow_opacity)),
                offset: point(px(0.0), px(2.0)),
                blur_radius: px(6.0),
                spread_radius: px(0.0),
                inset: false,
            }])
        }
    }
}

impl RenderOnce for Button {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme.clone(), self.density);
        let sizes = theme.control_sizes(density);
        let colors = self.resolve_colors(&theme);
        let radius = self.resolved_radius(&theme);
        let inner_gap = px(theme.frame.gap(FrameTier::Small));
        let is_disabled = self.disabled || self.force_state == Some(InteractionState::Disabled);
        let is_driven = self.driven || self.force_state == Some(InteractionState::Driven);
        let is_danger = self.danger || self.force_state == Some(InteractionState::Danger);
        let is_active = self.selected || self.force_state == Some(InteractionState::Active);
        let interactive = !is_disabled && !is_driven && self.force_state.is_none();
        let activatable = interactive && self.on_click.is_some();
        let id_prefix = format!("{}", self.id);
        let group_name: SharedString = format!("btn-grp-{id_prefix}").into();

        let default_h = px(self.size.height(&sizes));
        let height = self.height.unwrap_or(default_h);
        let text_size = self.resolved_text_size();
        let is_icon_only = self.is_icon_only();
        let icon_sizing = self.resolved_icon_sizing(&sizes);
        let icon_pad = self.resolved_icon_padding(height, &sizes);
        let inset_x = self.resolved_inset_x(&sizes);

        let mut base = div()
            .id(self.id)
            .h(height)
            .flex()
            .flex_row()
            .items_center()
            .gap(inner_gap)
            .rounded(radius)
            .bg(to_hsla(colors.bg))
            .opacity(colors.opacity);

        match self.layout {
            ButtonLayout::IconSquare | ButtonLayout::Toolbar => {
                let side = self.width.unwrap_or(height);
                base = base
                    .w(side)
                    .justify_center()
                    .border_1()
                    .border_color(to_hsla(colors.border));
                if let Some(p) = self.padding {
                    base = base.p(p);
                } else if is_icon_only {
                    base = base.p(icon_pad);
                }
            }
            ButtonLayout::Pill => {
                if let Some(p) = self.padding {
                    base = base.p(p);
                } else if is_icon_only {
                    base = base.p(icon_pad);
                } else {
                    base = base.px(inset_x);
                }
                base = base
                    .justify_center()
                    .border_1()
                    .border_color(to_hsla(colors.border));
                if let Some(w) = self.width {
                    base = base.w(w);
                } else if self.fill_horizontal {
                    base = base.w_full();
                }
            }
            ButtonLayout::ListRow => {
                if let Some(p) = self.padding {
                    base = base.p(p);
                } else if is_icon_only {
                    base = base.p(icon_pad);
                } else {
                    base = base.px(px(sizes.inset_x_compact));
                }
                base = base
                    .justify_between()
                    .border_1()
                    .border_color(to_hsla(colors.border));
                if let Some(w) = self.width {
                    base = base.w(w);
                } else if self.fill_horizontal {
                    base = base.w_full();
                }
            }
            ButtonLayout::TabStrip => {
                base = base.relative().justify_center().bg(to_hsla(if is_danger {
                    colors.bg
                } else if is_active {
                    theme.button_active_bg()
                } else if self.force_state == Some(InteractionState::Hover) {
                    theme.button_hover_bg()
                } else {
                    Color::TRANSPARENT
                }));
                if let Some(p) = self.padding {
                    base = base.p(p);
                } else if is_icon_only {
                    base = base.py(icon_pad).px(inset_x);
                } else {
                    base = base.px(inset_x);
                }
                if let Some(w) = self.width {
                    base = base.w(w);
                }
            }
        }

        // Icon-only buttons have a definite box. Letting that box flex-shrink to 0
        // gives the FillHeight icon a 0×0 paint size (`can't render at a zero size`).
        if is_icon_only {
            base = base.flex_shrink_0().min_h(height);
            if matches!(
                self.layout,
                ButtonLayout::IconSquare | ButtonLayout::Toolbar
            ) {
                base = base.min_w(self.width.unwrap_or(height));
            }
        }

        if interactive {
            let hover_bg = to_hsla(colors.hover_bg);
            let hover_border = to_hsla(colors.border_hover);
            let active_bg = to_hsla(colors.active_bg);
            let active_border = to_hsla(colors.border_active);
            let is_tab_strip = self.layout == ButtonLayout::TabStrip;
            base = base
                .cursor_pointer()
                .group(group_name.clone())
                .hover(move |s| {
                    if is_tab_strip {
                        s.bg(hover_bg)
                    } else {
                        s.bg(hover_bg).border_color(hover_border)
                    }
                });
            base = base.active(move |s| {
                if is_tab_strip {
                    s.bg(active_bg)
                } else {
                    s.bg(active_bg).border_color(active_border)
                }
            });
            if let Some(cb) = self.on_click {
                base = base.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    cb(window, cx);
                });
            }
        }

        let mut shadows = Vec::new();
        if matches!(self.layout, ButtonLayout::Pill | ButtonLayout::IconSquare)
            && self.variant != ButtonVariant::Ghost
            && !is_disabled
            && let Some(chrome) = Self::chrome_shadow(&theme)
        {
            shadows.extend(chrome);
        }
        if self.focused && !is_disabled {
            shadows.push(Self::focus_ring(&theme));
        }
        if !shadows.is_empty() {
            base = base.shadow(shadows);
        }

        // Content
        let label = self.label.filter(|l| !l.is_empty());
        let trailing = self.trailing.filter(|t| !t.is_empty());
        if matches!(self.layout, ButtonLayout::ListRow) {
            let mut left = div()
                .h_full()
                .flex()
                .flex_row()
                .items_center()
                .gap(inner_gap);
            if let Some(ic) = self.icon {
                let mut icon_el = Icon::new(ic)
                    .variant(self.icon_variant)
                    .sizing(icon_sizing)
                    .color(colors.fg)
                    .theme(theme.clone());
                if interactive {
                    icon_el = icon_el
                        .group_hover_color(group_name.clone(), colors.hover_fg)
                        .group_active_color(
                            SharedString::from(format!("{id_prefix}-ic")),
                            group_name.clone(),
                            colors.active_fg,
                        );
                }
                left = left.child(icon_el);
            }
            if let Some(lbl) = label {
                let mut lbl_el = Text::new(lbl)
                    .size(text_size)
                    .color(colors.fg)
                    .nowrap()
                    .theme(theme.clone());
                if interactive {
                    lbl_el = lbl_el
                        .group_hover_color(group_name.clone(), colors.hover_fg)
                        .group_active_color(
                            SharedString::from(format!("{id_prefix}-lbl")),
                            group_name.clone(),
                            colors.active_fg,
                        );
                }
                left = left.child(lbl_el);
            }
            base = base.child(left);
            if is_driven {
                base = base.child(
                    Icon::new("link")
                        .size(px(sizes.icon_xs))
                        .color(theme.node.driven_fg)
                        .theme(theme.clone()),
                );
            } else if let Some(trailing) = trailing {
                let mut trailing_text = Text::new(trailing)
                    .sm()
                    .mono()
                    .nowrap()
                    .theme(theme.clone());
                if is_active {
                    trailing_text = trailing_text.color(colors.fg.opacity(0.82));
                } else {
                    trailing_text = trailing_text.muted();
                }
                if interactive && is_danger {
                    trailing_text = trailing_text
                        .group_hover_color(group_name.clone(), colors.hover_fg.opacity(0.82))
                        .group_active_color(
                            SharedString::from(format!("{id_prefix}-trl")),
                            group_name,
                            colors.active_fg.opacity(0.82),
                        );
                }
                base = base.child(trailing_text);
            }
        } else {
            if let Some(ic) = self.icon {
                let mut icon_el = Icon::new(ic)
                    .variant(self.icon_variant)
                    .sizing(icon_sizing)
                    .color(colors.fg)
                    .theme(theme.clone());
                if interactive {
                    icon_el = icon_el
                        .group_hover_color(group_name.clone(), colors.hover_fg)
                        .group_active_color(
                            SharedString::from(format!("{id_prefix}-ic")),
                            group_name.clone(),
                            colors.active_fg,
                        );
                }
                base = base.child(icon_el);
            }
            if let Some(lbl) = label {
                let mut lbl_el = Text::new(lbl)
                    .size(text_size)
                    .medium()
                    .color(colors.fg)
                    .nowrap()
                    .theme(theme.clone());
                if interactive {
                    lbl_el = lbl_el
                        .group_hover_color(group_name.clone(), colors.hover_fg)
                        .group_active_color(
                            SharedString::from(format!("{id_prefix}-lbl")),
                            group_name,
                            colors.active_fg,
                        );
                }
                base = base.child(lbl_el);
            }
            if is_driven
                && !matches!(
                    self.layout,
                    ButtonLayout::IconSquare | ButtonLayout::Toolbar
                )
            {
                base = base.child(
                    Icon::new("link")
                        .size(px(sizes.icon_xs))
                        .color(theme.node.driven_fg)
                        .theme(theme.clone()),
                );
            }
        }

        // TabStrip bottom indicator uses `frame.radius_min` (DESIGN.md §3.3).
        if self.layout == ButtonLayout::TabStrip && is_active {
            let ind_h = px(sizes.tab_indicator);
            base = base.child(
                div()
                    .absolute()
                    .left(px(sizes.inset_x_compact))
                    .right(px(sizes.inset_x_compact))
                    .bottom(px(0.0))
                    .h(ind_h)
                    .rounded(px(theme.frame.radius_min))
                    .bg(to_hsla(if is_danger {
                        theme.button.danger_active_bg
                    } else {
                        theme.accent
                    })),
            );
        }

        if activatable {
            // Registers this button so an open popup can hand the same left press here.
            base = base.relative().child(
                canvas(
                    |bounds, window, cx| {
                        remember_activatable_hitbox(bounds, window, cx);
                        bounds
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            );
        }

        if let Some(tip_title) = self.tooltip_title {
            let tip_desc = self.tooltip_shortcut.or(self.tooltip_description);
            let tip_theme = theme;
            base = base.tooltip(move |_, cx| {
                let mut t = Tooltip::new(tip_title.clone())
                    .theme(tip_theme.clone())
                    .density(density);
                if let Some(ref d) = tip_desc {
                    t = t.description(d.clone());
                }
                t.into_view(cx)
            });
        }

        base
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_only_buttons_default_to_fill_height() {
        let sizes = ControlSizes::DESKTOP;
        assert_eq!(
            Button::icon_square("copy").resolved_icon_sizing(&sizes),
            IconSize::FillHeight
        );
        assert_eq!(
            Button::toolbar_icon("pointer").resolved_icon_sizing(&sizes),
            IconSize::FillHeight
        );
        assert_eq!(
            Button::close().resolved_icon_sizing(&sizes),
            IconSize::FillHeight
        );
        assert_eq!(
            Button::new("").icon("star").resolved_icon_sizing(&sizes),
            IconSize::FillHeight
        );
    }

    #[test]
    fn buttons_with_text_keep_fixed_density_icon_size() {
        let sizes = ControlSizes::DESKTOP;
        assert_eq!(
            Button::new("Save")
                .icon("check")
                .resolved_icon_sizing(&sizes),
            IconSize::Fixed(px(sizes.icon_small))
        );
        assert_eq!(
            Button::new("Chip")
                .compact()
                .icon("bolt")
                .resolved_icon_sizing(&sizes),
            IconSize::Fixed(px(sizes.icon_xs))
        );
    }

    #[test]
    fn explicit_icon_sizing_overrides_default() {
        let sizes = ControlSizes::DESKTOP;
        assert_eq!(
            Button::toolbar_icon("pointer")
                .icon_size(px(14.0))
                .resolved_icon_sizing(&sizes),
            IconSize::Fixed(px(14.0))
        );
        assert_eq!(
            Button::icon_square("copy")
                .icon_fill()
                .resolved_icon_sizing(&sizes),
            IconSize::Fill
        );
        assert_eq!(
            Button::icon_square("copy")
                .icon_fill_width()
                .resolved_icon_sizing(&sizes),
            IconSize::FillWidth
        );
        assert_eq!(
            Button::new("Save")
                .icon("check")
                .icon_fill_height()
                .resolved_icon_sizing(&sizes),
            IconSize::FillHeight
        );
    }

    #[test]
    fn all_layouts_share_three_tier_heights_and_default_to_large() {
        for sizes in [ControlSizes::DESKTOP, ControlSizes::TOUCH] {
            let constructors = [
                Button::new("Save"),
                Button::icon_square("copy"),
                Button::toolbar_icon("pointer"),
                Button::list_row("Item", "8"),
                Button::tab_strip("Tab"),
            ];
            for btn in constructors {
                assert_eq!(btn.size, ButtonSize::Large);
                assert_eq!(btn.size.height(&sizes), sizes.button_lg);
            }

            assert_eq!(
                Button::new("S").small().size.height(&sizes),
                sizes.button_sm
            );
            assert_eq!(
                Button::new("C").compact().size.height(&sizes),
                sizes.button_sm
            );
            assert_eq!(
                Button::new("M").medium().size.height(&sizes),
                sizes.button_md
            );
            assert_eq!(
                Button::new("L").large().size.height(&sizes),
                sizes.button_lg
            );
            assert_eq!(
                Button::tab_strip("T").medium().size.height(&sizes),
                sizes.button_md
            );
            assert_eq!(
                Button::list_row("R", "1").small().size.height(&sizes),
                sizes.button_sm
            );
        }
    }

    #[test]
    fn resolved_text_size_scales_with_button_size_and_layout() {
        assert_eq!(
            Button::new("Pill").small().resolved_text_size(),
            TextSize::Xs
        );
        assert_eq!(
            Button::new("Pill").medium().resolved_text_size(),
            TextSize::Md
        );
        assert_eq!(
            Button::new("Pill").large().resolved_text_size(),
            TextSize::Lg
        );

        assert_eq!(
            Button::list_row("Row", "1").small().resolved_text_size(),
            TextSize::Xs
        );
        assert_eq!(
            Button::list_row("Row", "1").medium().resolved_text_size(),
            TextSize::Md
        );
        assert_eq!(
            Button::list_row("Row", "1").large().resolved_text_size(),
            TextSize::Base
        );

        assert_eq!(
            Button::tab_strip("Tab").small().resolved_text_size(),
            TextSize::Xs
        );
        assert_eq!(
            Button::tab_strip("Tab").medium().resolved_text_size(),
            TextSize::Md
        );
        assert_eq!(
            Button::tab_strip("Tab").large().resolved_text_size(),
            TextSize::Base
        );
    }

    #[test]
    fn icon_only_padding_scales_with_size_and_compact() {
        let sizes = ControlSizes::DESKTOP;
        let large_btn = Button::icon_square("copy");
        assert_eq!(
            large_btn.resolved_icon_padding(px(sizes.button_lg), &sizes),
            px(sizes.inset_icon)
        );

        let medium_btn = Button::icon_square("copy").medium();
        assert_eq!(
            medium_btn.resolved_icon_padding(px(sizes.button_md), &sizes),
            px(sizes.inset_icon_medium)
        );

        let small_btn = Button::icon_square("copy").small();
        assert_eq!(
            small_btn.resolved_icon_padding(px(sizes.button_sm), &sizes),
            px(sizes.inset_icon_compact)
        );

        let compact_btn = Button::icon_square("copy").compact();
        assert_eq!(
            compact_btn.resolved_icon_padding(px(sizes.button_sm), &sizes),
            px(sizes.inset_icon_compact)
        );

        let small_custom_btn = Button::icon_square("copy").height(px(24.0));
        assert_eq!(
            small_custom_btn.resolved_icon_padding(px(24.0), &sizes),
            px(sizes.inset_icon_compact)
        );

        let medium_custom_btn = Button::icon_square("copy").height(px(30.0));
        assert_eq!(
            medium_custom_btn.resolved_icon_padding(px(30.0), &sizes),
            px(sizes.inset_icon_medium)
        );

        let padded_btn = Button::icon_square("copy").padding(px(4.0));
        assert_eq!(
            padded_btn.resolved_icon_padding(px(sizes.button_lg), &sizes),
            px(4.0)
        );
    }

    #[test]
    fn danger_button_resolves_all_seven_tokens() {
        let mut theme = Theme::duckx_light();
        theme.button.danger_fg = Color::hex(0x111111);
        theme.button.danger_border_idle = Color::hex(0x222222);
        theme.button.danger_hover_bg = Color::hex(0x333333);
        theme.button.danger_border_hover = Color::hex(0x444444);
        theme.button.danger_active_bg = Color::hex(0x555555);
        theme.button.danger_hover_fg = Color::hex(0x666666);
        theme.button.danger_active_fg = Color::hex(0x777777);

        let idle = Button::new("Delete").danger(true).resolve_colors(&theme);
        assert_eq!(idle.bg, theme.button_bg());
        assert_eq!(idle.border, theme.button.danger_border_idle);
        assert_eq!(idle.fg, theme.button.danger_fg);
        assert_eq!(idle.hover_bg, theme.button.danger_hover_bg);
        assert_eq!(idle.border_hover, theme.button.danger_border_hover);
        assert_eq!(idle.hover_fg, theme.button.danger_hover_fg);
        assert_eq!(idle.active_bg, theme.button.danger_active_bg);
        assert_eq!(idle.border_active, theme.button.danger_active_bg);
        assert_eq!(idle.active_fg, theme.button.danger_active_fg);
        assert_eq!(idle.opacity, 1.0);

        let hovered = Button::new("Delete")
            .danger(true)
            .force_state(Some(InteractionState::Hover))
            .resolve_colors(&theme);
        assert_eq!(hovered.bg, theme.button.danger_hover_bg);
        assert_eq!(hovered.border, theme.button.danger_border_hover);
        assert_eq!(hovered.fg, theme.button.danger_hover_fg);

        let active = Button::new("Delete")
            .danger(true)
            .selected(true)
            .resolve_colors(&theme);
        assert_eq!(active.bg, theme.button.danger_active_bg);
        assert_eq!(active.border, theme.button.danger_active_bg);
        assert_eq!(active.fg, theme.button.danger_active_fg);

        let disabled = Button::new("Delete")
            .danger(true)
            .disabled(true)
            .resolve_colors(&theme);
        assert_eq!(disabled.bg, theme.button_bg());
        assert_eq!(disabled.border, theme.button.danger_border_idle);
        assert_eq!(disabled.fg, theme.button.danger_fg);
        assert_eq!(disabled.hover_bg, theme.button_bg());
        assert_eq!(disabled.active_bg, theme.button_bg());
        assert_eq!(disabled.opacity, 0.42);
    }

    #[test]
    fn danger_ghost_has_transparent_idle_border() {
        let theme = Theme::duckx_dark();
        let ghost_danger = Button::new("Remove")
            .ghost()
            .danger(true)
            .resolve_colors(&theme);
        assert_eq!(ghost_danger.bg, Color::TRANSPARENT);
        assert_eq!(ghost_danger.border, Color::TRANSPARENT);
        assert_eq!(ghost_danger.border_hover, theme.button.danger_border_hover);
        assert_eq!(ghost_danger.fg, theme.button.danger_fg);
    }

    #[test]
    fn frame_tier_defaults_to_small_and_resolves_theme_radii() {
        let mut theme = Theme::duckx_light();
        let constructors = [
            Button::new("Save"),
            Button::icon_square("copy"),
            Button::toolbar_icon("pointer"),
            Button::list_row("Item", "8"),
            Button::tab_strip("Tab"),
        ];
        for btn in constructors {
            assert_eq!(btn.frame_tier, FrameTier::Small);
            assert_eq!(
                btn.resolved_radius(&theme),
                px(theme.frame.radius(FrameTier::Small))
            );
        }

        let med = Button::toolbar_icon("pointer").frame_tier(FrameTier::Medium);
        assert_eq!(
            med.resolved_radius(&theme),
            px(theme.frame.radius(FrameTier::Medium))
        );
        let large = Button::new("Action").frame_tier(FrameTier::Large);
        assert_eq!(
            large.resolved_radius(&theme),
            px(theme.frame.radius(FrameTier::Large))
        );

        theme.set_frame_rules(gpui_duckx_theme::FrameRuleInputs {
            small_radius: 4.0,
            medium_padding: 5.0,
            large_padding: 9.0,
            radius_min: 2.0,
        });
        assert_eq!(med.resolved_radius(&theme), px(9.0));
        assert_eq!(large.resolved_radius(&theme), px(18.0));
    }
}
