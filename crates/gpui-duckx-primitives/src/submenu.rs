//! Anchored floating [`Submenu`] primitive (`DESIGN.md` §3.3, §9.1).
//!
//! Renders a flyout list of selectable actions, sections, separators, and optional
//! header/footer slots inside a [`Popover`] anchored to a trigger element or bounds.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, IntoElement, MouseButton, ParentElement, Pixels, Point, RenderOnce,
    SharedString, Styled, Window, div, px,
};
use gpui_duckx_theme::{Density, FrameTier, Theme, layout};

use crate::icon::{Icon, IconVariant};
use crate::layout::{Divider, Row};
use crate::panel::Frame;
use crate::popover::{Popover, PopoverPlacement};
use crate::text::Text;
use crate::theme_ext::{resolve_theme, to_hsla};

pub type SubmenuSelectCallback = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;
pub type SubmenuCloseCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Selectable action row inside a [`Submenu`].
#[derive(Clone, Debug, PartialEq)]
pub struct SubmenuAction {
    pub id: SharedString,
    pub label: SharedString,
    pub icon: Option<SharedString>,
    pub icon_variant: IconVariant,
    pub shortcut: Option<SharedString>,
    pub description: Option<SharedString>,
    pub selected: bool,
    pub disabled: bool,
    pub danger: bool,
}

impl SubmenuAction {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            icon_variant: IconVariant::Outline,
            shortcut: None,
            description: None,
            selected: false,
            disabled: false,
            danger: false,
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

    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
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
}

/// Entry inside a [`Submenu`]: an action row, a hairline separator, or a section heading.
#[derive(Clone, Debug, PartialEq)]
pub enum SubmenuItem {
    Action(SubmenuAction),
    Separator,
    Section(SharedString),
}

impl SubmenuItem {
    pub fn action(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self::Action(SubmenuAction::new(id, label))
    }

    pub fn separator() -> Self {
        Self::Separator
    }

    pub fn section(title: impl Into<SharedString>) -> Self {
        Self::Section(title.into())
    }

    pub fn icon(mut self, name: impl Into<SharedString>) -> Self {
        if let Self::Action(action) = &mut self {
            action.icon = Some(name.into());
        }
        self
    }

    pub fn icon_variant(mut self, variant: IconVariant) -> Self {
        if let Self::Action(action) = &mut self {
            action.icon_variant = variant;
        }
        self
    }

    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        if let Self::Action(action) = &mut self {
            action.shortcut = Some(shortcut.into());
        }
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        if let Self::Action(action) = &mut self {
            action.description = Some(description.into());
        }
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        if let Self::Action(action) = &mut self {
            action.selected = selected;
        }
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        if let Self::Action(action) = &mut self {
            action.disabled = disabled;
        }
        self
    }

    pub fn danger(mut self, danger: bool) -> Self {
        if let Self::Action(action) = &mut self {
            action.danger = danger;
        }
        self
    }

    /// Returns the inner action if this item is [`SubmenuItem::Action`].
    pub fn as_action(&self) -> Option<&SubmenuAction> {
        match self {
            Self::Action(action) => Some(action),
            Self::Separator | Self::Section(_) => None,
        }
    }
}

impl From<SubmenuAction> for SubmenuItem {
    fn from(action: SubmenuAction) -> Self {
        Self::Action(action)
    }
}

/// Anchored floating flyout submenu built on [`Popover`] and Nested Curves [`Frame`].
#[derive(IntoElement)]
pub struct Submenu {
    id: SharedString,
    items: Vec<SubmenuItem>,
    trigger: Option<AnyElement>,
    anchor_bounds: Option<Bounds<Pixels>>,
    open: bool,
    active_id: Option<SharedString>,
    placement: PopoverPlacement,
    gap: Option<Pixels>,
    offset: Point<Pixels>,
    viewport_margin: Option<Pixels>,
    auto_flip: bool,
    snap_to_window: bool,
    priority: usize,
    width: Option<Pixels>,
    max_height: Option<Pixels>,
    compact: bool,
    frame_tier: FrameTier,
    empty_text: SharedString,
    header: Option<AnyElement>,
    footer: Option<AnyElement>,
    close_on_select: bool,
    dismiss_on_outside_click: bool,
    consume_outside_press: bool,
    on_select: Option<SubmenuSelectCallback>,
    on_close: Option<SubmenuCloseCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl Submenu {
    pub fn new(id: impl Into<SharedString>, items: Vec<SubmenuItem>) -> Self {
        Self {
            id: id.into(),
            items,
            trigger: None,
            anchor_bounds: None,
            open: false,
            active_id: None,
            placement: PopoverPlacement::RightTop,
            gap: None,
            offset: Point::default(),
            viewport_margin: None,
            auto_flip: true,
            snap_to_window: true,
            priority: 3,
            width: None,
            max_height: None,
            compact: false,
            frame_tier: FrameTier::Medium,
            empty_text: "No items".into(),
            header: None,
            footer: None,
            close_on_select: true,
            dismiss_on_outside_click: true,
            consume_outside_press: true,
            on_select: None,
            on_close: None,
            theme: None,
            density: None,
        }
    }

    pub fn trigger(mut self, trigger: impl IntoElement) -> Self {
        self.trigger = Some(trigger.into_any_element());
        self
    }

    pub fn anchor_bounds(mut self, bounds: Bounds<Pixels>) -> Self {
        self.anchor_bounds = Some(bounds);
        self
    }

    pub fn position(mut self, position: Point<Pixels>) -> Self {
        self.anchor_bounds = Some(Bounds::new(position, gpui::Size::default()));
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn active_id(mut self, active_id: Option<SharedString>) -> Self {
        self.active_id = active_id;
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

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    pub fn max_height(mut self, max_height: Pixels) -> Self {
        self.max_height = Some(max_height);
        self
    }

    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    pub fn compact_mode(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    pub fn frame_tier(mut self, tier: FrameTier) -> Self {
        self.frame_tier = tier;
        self
    }

    pub fn empty_text(mut self, text: impl Into<SharedString>) -> Self {
        self.empty_text = text.into();
        self
    }

    pub fn header(mut self, header: impl IntoElement) -> Self {
        self.header = Some(header.into_any_element());
        self
    }

    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }

    pub fn close_on_select(mut self, close: bool) -> Self {
        self.close_on_select = close;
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

    pub fn on_select(mut self, cb: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(cb));
        self
    }

    pub fn on_close(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(cb));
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

    fn is_action_selected(action: &SubmenuAction, active_id: Option<&SharedString>) -> bool {
        action.selected || active_id.is_some_and(|active| active == &action.id)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_action_row(
        id_prefix: &SharedString,
        index: usize,
        action: SubmenuAction,
        active_id: Option<&SharedString>,
        row_h: f32,
        close_on_select: bool,
        on_select: &Option<SubmenuSelectCallback>,
        on_close: &Option<SubmenuCloseCallback>,
        theme: &Theme,
        density: Density,
    ) -> AnyElement {
        let sizes = theme.control_sizes(density);
        let small_r = px(theme.frame.radius(FrameTier::Small));
        let is_selected = Self::is_action_selected(&action, active_id);
        let interactive = !action.disabled;

        let hover_bg = to_hsla(theme.button_hover_bg());
        let active_bg = to_hsla(theme.button_active_bg());
        let danger_hover = to_hsla(theme.button.danger_hover_bg);
        let danger_active = to_hsla(theme.button.danger_active_bg);

        let row_id: SharedString = format!("{id_prefix}-item-{index}-{}", action.id).into();
        let row_group: SharedString = format!("{row_id}-grp").into();

        let label_color = if action.danger {
            theme.button.danger_fg
        } else if is_selected {
            theme.button.active_fg
        } else {
            theme.text.primary
        };
        let icon_color = if action.danger {
            theme.button.danger_fg
        } else if is_selected {
            theme.accent
        } else {
            theme.text.secondary
        };

        let mut text_col = div().flex_1().min_w_0().flex().flex_col().child({
            let mut lbl = Text::new(action.label)
                .md()
                .color(label_color)
                .nowrap()
                .truncate()
                .theme(theme.clone());
            if action.danger && interactive {
                lbl = lbl
                    .group_hover_color(row_group.clone(), theme.button.danger_hover_fg)
                    .group_active_color(
                        SharedString::from(format!("{row_id}-lbl")),
                        row_group.clone(),
                        theme.button.danger_active_fg,
                    );
            }
            lbl
        });
        if let Some(desc) = action.description {
            text_col = text_col.child(
                Text::new(desc)
                    .xs()
                    .muted()
                    .nowrap()
                    .truncate()
                    .theme(theme.clone()),
            );
        }

        let mut left = Row::new()
            .gap_small()
            .fill()
            .theme(theme.clone())
            .density(density);
        if let Some(ic) = action.icon {
            let mut icon_el = Icon::new(ic)
                .variant(action.icon_variant)
                .size(px(sizes.icon_small))
                .color(icon_color)
                .theme(theme.clone());
            if action.danger && interactive {
                icon_el = icon_el
                    .group_hover_color(row_group.clone(), theme.button.danger_hover_fg)
                    .group_active_color(
                        SharedString::from(format!("{row_id}-ic")),
                        row_group.clone(),
                        theme.button.danger_active_fg,
                    );
            }
            left = left.child(div().flex_shrink_0().child(icon_el));
        }
        left = left.child(div().flex_1().min_w_0().overflow_hidden().child(text_col));

        let mut row = div()
            .id(row_id.clone())
            .w_full()
            .min_h(px(row_h))
            .px(px(sizes.inset_x_compact))
            .py(px(theme.frame.radius_min))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(theme.frame.gap(FrameTier::Small)))
            .rounded(small_r)
            .border_1()
            .border_color(if is_selected && !action.danger {
                to_hsla(theme.button.border_active)
            } else {
                gpui::transparent_black()
            })
            .when(is_selected && !action.danger, |d| d.bg(active_bg))
            .when(action.disabled, |d| d.opacity(0.42))
            .when(interactive, |d| {
                let mut d = d.cursor_pointer().group(row_group.clone());
                if action.danger {
                    d = d
                        .hover(move |s| s.bg(danger_hover))
                        .active(move |s| s.bg(danger_active));
                } else {
                    let bg = if is_selected { active_bg } else { hover_bg };
                    d = d.hover(move |s| s.bg(bg)).active(move |s| s.bg(active_bg));
                }

                let action_id = action.id.clone();
                let on_select = on_select.clone();
                let on_close = on_close.clone();
                d.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    if let Some(ref cb) = on_select {
                        cb(action_id.clone(), window, cx);
                    }
                    if close_on_select && let Some(ref close) = on_close {
                        close(window, cx);
                    }
                })
            })
            .child(left);

        if let Some(shortcut) = action.shortcut {
            let mut sc_text = Text::new(shortcut)
                .xs()
                .mono()
                .nowrap()
                .theme(theme.clone());
            if action.danger {
                sc_text = sc_text.color(theme.button.danger_fg.opacity(0.82));
                if interactive {
                    sc_text = sc_text
                        .group_hover_color(
                            row_group.clone(),
                            theme.button.danger_hover_fg.opacity(0.82),
                        )
                        .group_active_color(
                            SharedString::from(format!("{row_id}-sc")),
                            row_group,
                            theme.button.danger_active_fg.opacity(0.82),
                        );
                }
            } else if is_selected {
                sc_text = sc_text.color(theme.button.active_fg.opacity(0.82));
            } else {
                sc_text = sc_text.muted();
            }
            row = row.child(div().flex_shrink_0().child(sc_text));
        }

        row.into_any_element()
    }
}

impl RenderOnce for Submenu {
    fn render(mut self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme.take(), self.density.take());
        let sizes = theme.control_sizes(density);
        let row_h = if self.compact {
            sizes.button_md
        } else {
            sizes.list_row
        };
        let width = self.width.unwrap_or_else(|| px(layout::SUBMENU_WIDTH));
        let max_height = self
            .max_height
            .unwrap_or_else(|| px(layout::SUBMENU_MAX_HEIGHT));

        let mut popover = Popover::new(self.id.clone())
            .open(self.open)
            .placement(self.placement)
            .offset(self.offset)
            .auto_flip(self.auto_flip)
            .snap_to_window(self.snap_to_window)
            .priority(self.priority)
            .frame_tier(self.frame_tier)
            .width(width)
            .dismiss_on_outside_click(self.dismiss_on_outside_click)
            .consume_outside_press(self.consume_outside_press)
            .theme(theme.clone())
            .density(density);

        if let Some(trigger) = self.trigger.take() {
            popover = popover.trigger(trigger);
        }
        if let Some(bounds) = self.anchor_bounds {
            popover = popover.anchor_bounds(bounds);
        }
        if let Some(gap) = self.gap {
            popover = popover.gap(gap);
        }
        if let Some(margin) = self.viewport_margin {
            popover = popover.viewport_margin(margin);
        }
        if let Some(ref on_close) = self.on_close {
            let cb = on_close.clone();
            popover = popover.on_close(move |w, cx| cb(w, cx));
        }

        if !self.open {
            return popover;
        }

        let mut list = div()
            .id(SharedString::from(format!("{}-scroll", self.id)))
            .w_full()
            .max_h(max_height)
            .overflow_y_scroll()
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .flex()
            .flex_col()
            .gap(px(theme.frame.gap(FrameTier::Medium)));

        if self.items.is_empty() {
            list = list.child(
                div()
                    .w_full()
                    .h(px(row_h))
                    .px(px(sizes.inset_x_compact))
                    .flex()
                    .items_center()
                    .child(
                        Text::new(self.empty_text)
                            .md()
                            .muted()
                            .nowrap()
                            .truncate()
                            .theme(theme.clone()),
                    ),
            );
        } else {
            for (ix, item) in self.items.into_iter().enumerate() {
                match item {
                    SubmenuItem::Separator => {
                        list = list.child(Divider::horizontal().theme(theme.clone()));
                    }
                    SubmenuItem::Section(title) => {
                        list = list.child(
                            div()
                                .w_full()
                                .px(px(sizes.inset_x_compact))
                                .pt(px(theme.frame.radius_min))
                                .child(
                                    Text::new(title)
                                        .xs()
                                        .semibold()
                                        .muted()
                                        .nowrap()
                                        .truncate()
                                        .theme(theme.clone()),
                                ),
                        );
                    }
                    SubmenuItem::Action(action) => {
                        list = list.child(Self::render_action_row(
                            &self.id,
                            ix,
                            action,
                            self.active_id.as_ref(),
                            row_h,
                            self.close_on_select,
                            &self.on_select,
                            &self.on_close,
                            &theme,
                            density,
                        ));
                    }
                }
            }
        }

        let header = self.header.take();
        let footer = self.footer.take();

        if self.frame_tier == FrameTier::Large {
            // Preserve Nested Curves (Large -> Medium -> Small) without tier skipping.
            let mut inner = Frame::medium()
                .transparent()
                .fill_width()
                .theme(theme.clone())
                .density(density);
            if let Some(h) = header {
                inner = inner
                    .child(h)
                    .child(Divider::horizontal().theme(theme.clone()));
            }
            inner = inner.child(list);
            if let Some(f) = footer {
                inner = inner
                    .child(Divider::horizontal().theme(theme.clone()))
                    .child(f);
            }
            popover.child(inner)
        } else {
            if let Some(h) = header {
                popover = popover
                    .child(h)
                    .child(Divider::horizontal().theme(theme.clone()));
            }
            popover = popover.child(list);
            if let Some(f) = footer {
                popover = popover
                    .child(Divider::horizontal().theme(theme.clone()))
                    .child(f);
            }
            popover
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::SharedString;

    use super::{Submenu, SubmenuAction, SubmenuItem};
    use crate::icon::IconVariant;

    #[test]
    fn submenu_action_and_item_builders() {
        let item = SubmenuItem::action("rect", "Rectangle")
            .icon("square")
            .icon_variant(IconVariant::Filled)
            .shortcut("R")
            .description("Draw rectangle")
            .selected(true)
            .disabled(false)
            .danger(false);

        let action = item.as_action().expect("expected Action item");
        assert_eq!(action.id.as_ref(), "rect");
        assert_eq!(action.label.as_ref(), "Rectangle");
        assert_eq!(action.icon.as_deref(), Some("square"));
        assert_eq!(action.icon_variant, IconVariant::Filled);
        assert_eq!(action.shortcut.as_deref(), Some("R"));
        assert_eq!(action.description.as_deref(), Some("Draw rectangle"));
        assert!(action.selected);
        assert!(!action.disabled);
        assert!(!action.danger);

        assert!(SubmenuItem::separator().as_action().is_none());
        assert!(SubmenuItem::section("Shapes").as_action().is_none());
    }

    #[test]
    fn submenu_active_matching_respects_active_id_and_explicit_flag() {
        let rect = SubmenuAction::new("rect", "Rectangle");
        let ellipse = SubmenuAction::new("ellipse", "Ellipse").selected(true);
        let active: SharedString = "rect".into();

        assert!(Submenu::is_action_selected(&rect, Some(&active)));
        assert!(Submenu::is_action_selected(&ellipse, Some(&active)));
        assert!(!Submenu::is_action_selected(&rect, None));
    }
}
