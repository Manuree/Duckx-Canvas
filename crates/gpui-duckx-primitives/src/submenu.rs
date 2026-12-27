//! Anchored floating [`Submenu`] primitive (`DESIGN.md` §3.3, §9.1).
//!
//! Renders a flyout list of selectable actions, sections, separators, and optional
//! header/footer slots inside a [`Popover`] anchored to a trigger element or bounds.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Element, GlobalElementId, InspectorElementId,
    IntoElement, MouseButton, ParentElement, Pixels, Point, RenderOnce, ScrollHandle, SharedString,
    Size, Styled, Window, div, point, px, size,
};
use gpui_duckx_theme::{Density, Elevation, FrameTier, Theme, layout};

use crate::feedback::Tooltip;
use crate::icon::{Icon, IconVariant};
use crate::layout::{Divider, Row};
use crate::panel::{Frame, SurfaceKind};
use crate::popover::{Popover, PopoverPlacement};
use crate::scroll_edge_fade::{ScrollEdgeFade, ScrollEdgeOpacity};
use crate::text::Text;
use crate::theme_ext::{resolve_theme, to_hsla};

pub type SubmenuSelectCallback = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;
pub type SubmenuChangeCallback = Rc<dyn Fn(Option<SharedString>, &mut Window, &mut App)>;
pub type SubmenuCloseCallback = Rc<dyn Fn(&mut Window, &mut App)>;

const MAX_SUBMENU_DEPTH: usize = 8;

struct SubmenuRenderContext<'a> {
    open_submenu: Option<&'a SharedString>,
    active_id: Option<&'a SharedString>,
    row_h: f32,
    submenu_width: Pixels,
    max_height: Pixels,
    submenu_on_left: bool,
    frame_tier: FrameTier,
    effective_margin: Pixels,
    base_priority: usize,
    close_on_select: bool,
    on_select: &'a Option<SubmenuSelectCallback>,
    on_submenu_change: &'a Option<SubmenuChangeCallback>,
    on_close: &'a Option<SubmenuCloseCallback>,
    sub_bounds_list: &'a Rc<RefCell<Vec<Bounds<Pixels>>>>,
    theme: &'a Theme,
    density: Density,
}

/// Selectable action row inside a [`Submenu`].
#[derive(Clone, Debug, PartialEq)]
pub struct SubmenuAction {
    pub id: SharedString,
    pub label: SharedString,
    pub icon: Option<SharedString>,
    pub icon_variant: IconVariant,
    pub shortcut: Option<SharedString>,
    pub description: Option<SharedString>,
    pub tooltip: Option<SharedString>,
    pub submenu: Vec<SubmenuItem>,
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
            tooltip: None,
            submenu: Vec::new(),
            selected: false,
            disabled: false,
            danger: false,
        }
    }

    pub fn submenu(mut self, items: Vec<SubmenuItem>) -> Self {
        self.submenu = items;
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

    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tooltip.into());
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

    pub fn submenu(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        items: Vec<SubmenuItem>,
    ) -> Self {
        Self::Action(SubmenuAction::new(id, label).submenu(items))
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

    pub fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        if let Self::Action(action) = &mut self {
            action.tooltip = Some(tooltip.into());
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

    pub fn with_submenu(mut self, items: Vec<SubmenuItem>) -> Self {
        if let Self::Action(action) = &mut self {
            action.submenu = items;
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
    open_submenu: Option<SharedString>,
    active_id: Option<SharedString>,
    placement: PopoverPlacement,
    gap: Option<Pixels>,
    offset: Point<Pixels>,
    viewport_margin: Option<Pixels>,
    auto_flip: bool,
    snap_to_window: bool,
    priority: usize,
    width: Option<Pixels>,
    submenu_width: Option<Pixels>,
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
    on_submenu_change: Option<SubmenuChangeCallback>,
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
            open_submenu: None,
            active_id: None,
            placement: PopoverPlacement::RightTop,
            gap: None,
            offset: Point::default(),
            viewport_margin: None,
            auto_flip: true,
            snap_to_window: true,
            priority: 3,
            width: None,
            submenu_width: None,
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
            on_submenu_change: None,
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

    pub fn open_submenu(mut self, id: Option<SharedString>) -> Self {
        self.open_submenu = id;
        self
    }

    pub fn submenu_width(mut self, width: Pixels) -> Self {
        self.submenu_width = Some(width);
        self
    }

    pub fn on_submenu_change(
        mut self,
        cb: impl Fn(Option<SharedString>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_submenu_change = Some(Rc::new(cb));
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

    /// Returns `true` if `target_id` matches the `id` of any submenu-bearing item
    /// anywhere inside `items` (at any nesting depth).
    pub(crate) fn contains_submenu_id(items: &[SubmenuItem], target_id: &str) -> bool {
        items.iter().any(|item| match item {
            SubmenuItem::Action(action) if !action.submenu.is_empty() => {
                action.id.as_ref() == target_id
                    || Self::contains_submenu_id(&action.submenu, target_id)
            }
            _ => false,
        })
    }

    fn flyout_offsets(
        menu_width: Pixels,
        submenu_width: Pixels,
        submenu_on_left: bool,
        frame_tier: FrameTier,
        theme: &Theme,
    ) -> (Pixels, Pixels) {
        let group_padding = if frame_tier == FrameTier::Large {
            theme.frame.padding(FrameTier::Medium)
        } else {
            0.0
        };
        let inset = 1.0 + theme.frame.padding(frame_tier) + group_padding;
        let gap = theme.frame.gap(FrameTier::Medium);
        let left = if submenu_on_left {
            -(submenu_width + px(inset) + px(gap))
        } else {
            menu_width - px(inset) + px(gap)
        };
        (left, px(-inset))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn flyout_origin(
        row_bounds: Bounds<Pixels>,
        flyout_size: Size<Pixels>,
        menu_width: Pixels,
        submenu_on_left: bool,
        frame_tier: FrameTier,
        viewport: Size<Pixels>,
        margin: Pixels,
        theme: &Theme,
    ) -> Point<Pixels> {
        let (rel_left, rel_top) = Self::flyout_offsets(
            menu_width,
            flyout_size.width,
            submenu_on_left,
            frame_tier,
            theme,
        );
        let mut x = row_bounds.origin.x + rel_left;
        if viewport.width > px(0.0) {
            if !submenu_on_left && x + flyout_size.width > viewport.width - margin {
                let (left_rel, _) =
                    Self::flyout_offsets(menu_width, flyout_size.width, true, frame_tier, theme);
                let left_x = row_bounds.origin.x + left_rel;
                if left_x >= margin {
                    x = left_x;
                }
            } else if submenu_on_left && x < margin {
                let (right_rel, _) =
                    Self::flyout_offsets(menu_width, flyout_size.width, false, frame_tier, theme);
                let right_x = row_bounds.origin.x + right_rel;
                if right_x + flyout_size.width <= viewport.width - margin {
                    x = right_x;
                }
            }
            let max_x = (viewport.width - flyout_size.width - margin).max(margin);
            x = x.clamp(margin, max_x);
        }

        let mut y = row_bounds.origin.y + rel_top;
        if viewport.height > px(0.0) {
            let max_y = (viewport.height - flyout_size.height - margin).max(margin);
            y = y.clamp(margin, max_y);
        }
        point(x, y)
    }

    #[allow(clippy::too_many_arguments)]
    fn append_menu_items(
        mut list: gpui::Stateful<gpui::Div>,
        id_prefix: &SharedString,
        items: Vec<SubmenuItem>,
        parent_submenu_id: Option<&SharedString>,
        panel_width: Pixels,
        depth: usize,
        scroll_handle: &ScrollHandle,
        render_ctx: &SubmenuRenderContext<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = render_ctx.theme;
        let density = render_ctx.density;
        let sizes = theme.control_sizes(density);
        let edge_opacity =
            ScrollEdgeOpacity::vertical(scroll_handle, theme, SurfaceKind::Floating);

        for (ix, item) in items.into_iter().enumerate() {
            let item_op = edge_opacity.item_opacity(scroll_handle, ix);
            match item {
                SubmenuItem::Separator => {
                    let sep = Divider::horizontal().theme(theme.clone());
                    if item_op < 0.999 {
                        list = list.child(div().w_full().opacity(item_op).child(sep));
                    } else {
                        list = list.child(sep);
                    }
                }
                SubmenuItem::Section(title) => {
                    let mut sec = div()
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
                        );
                    if item_op < 0.999 {
                        sec = sec.opacity(item_op);
                    }
                    list = list.child(sec);
                }
                SubmenuItem::Action(action) => {
                    if !action.submenu.is_empty() && depth < MAX_SUBMENU_DEPTH {
                        let is_direct_open = render_ctx
                            .open_submenu
                            .is_some_and(|id| id == &action.id);
                        let is_branch_open = is_direct_open
                            || render_ctx
                                .open_submenu
                                .is_some_and(|id| {
                                    Self::contains_submenu_id(&action.submenu, id.as_ref())
                                });
                        let small_r = px(theme.frame.radius(FrameTier::Small));
                        let hover_bg = to_hsla(theme.button_hover_bg());
                        let hover_border = to_hsla(theme.button.border_hover);
                        let active_bg = to_hsla(theme.button_active_bg());
                        let is_selected =
                            Self::is_action_selected(&action, render_ctx.active_id);
                        let row_id: SharedString =
                            format!("{id_prefix}-sub-{ix}-{}", action.id).into();
                        let interactive = !action.disabled;
                        let action_id = action.id.clone();

                        let label_color = if is_selected || is_branch_open {
                            theme.button.active_fg
                        } else {
                            theme.text.primary
                        };
                        let icon_color = if is_selected || is_branch_open {
                            theme.accent
                        } else {
                            theme.text.secondary
                        };

                        let mut left = Row::new()
                            .gap_small()
                            .fill()
                            .theme(theme.clone())
                            .density(density);
                        if let Some(ic) = action.icon {
                            left = left.child(
                                div().flex_shrink_0().child(
                                    Icon::new(ic)
                                        .variant(action.icon_variant)
                                        .size(px(sizes.icon_small))
                                        .color(icon_color)
                                        .theme(theme.clone()),
                                ),
                            );
                        }
                        let mut text_col = div().flex_1().min_w_0().flex().flex_col().child(
                            Text::new(action.label)
                                .md()
                                .color(label_color)
                                .nowrap()
                                .truncate()
                                .theme(theme.clone()),
                        );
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
                        left = left
                            .child(div().flex_1().min_w_0().overflow_hidden().child(text_col));

                        let mut row = div()
                            .id(row_id)
                            .w_full()
                            .min_h(px(render_ctx.row_h))
                            .px(px(sizes.inset_x_compact))
                            .py(px(theme.frame.radius_min))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(theme.frame.gap(FrameTier::Small)))
                            .rounded(small_r)
                            .border_1()
                            .border_color(if is_selected || is_branch_open {
                                to_hsla(theme.button.border_active)
                            } else {
                                gpui::transparent_black()
                            })
                            .when(is_selected || is_branch_open, |d| d.bg(active_bg))
                            .when_some(
                                {
                                    let op = if action.disabled {
                                        0.42 * item_op
                                    } else {
                                        item_op
                                    };
                                    (op < 0.999).then_some(op)
                                },
                                |d, op| d.opacity(op),
                            )
                            .when(interactive, |d| {
                                let bg = if is_selected || is_branch_open {
                                    active_bg
                                } else {
                                    hover_bg
                                };
                                let border = if is_selected || is_branch_open {
                                    to_hsla(theme.button.border_active)
                                } else {
                                    hover_border
                                };
                                let mut d = d
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(bg).border_color(border));
                                if let Some(on_sub) = render_ctx.on_submenu_change {
                                    let cb_hover = on_sub.clone();
                                    let id_hover = action_id.clone();
                                    let cb_click = on_sub.clone();
                                    let id_click = action_id.clone();
                                    let parent_id_click = parent_submenu_id.cloned();
                                    d = d
                                        .on_hover(move |hovered, window, cx| {
                                            if *hovered && !is_direct_open {
                                                cb_hover(Some(id_hover.clone()), window, cx);
                                            }
                                        })
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            move |_, window, cx| {
                                                cx.stop_propagation();
                                                cb_click(
                                                    if is_branch_open {
                                                        parent_id_click.clone()
                                                    } else {
                                                        Some(id_click.clone())
                                                    },
                                                    window,
                                                    cx,
                                                );
                                            },
                                        );
                                }
                                d
                            })
                            .child(left)
                            .child(
                                div().flex_shrink_0().child(
                                    Icon::new("chevron-right")
                                        .size(px(sizes.icon_xs))
                                        .color(if is_branch_open {
                                            theme.accent
                                        } else {
                                            theme.text.muted
                                        })
                                        .theme(theme.clone()),
                                ),
                            );

                        if let Some(tip) = action.tooltip {
                            let tip_theme = theme.clone();
                            row = row.tooltip(move |_, cx| {
                                Tooltip::new(tip.clone())
                                    .theme(tip_theme.clone())
                                    .density(density)
                                    .into_view(cx)
                            });
                        }

                        let flyout = if is_branch_open && interactive {
                            let flyout_id =
                                SharedString::from(format!("{id_prefix}-{}", action.id));
                            let flyout_scroll = window
                                .use_keyed_state(
                                    SharedString::from(format!(
                                        "{flyout_id}-flyout-scroll-handle"
                                    )),
                                    cx,
                                    |_, _| ScrollHandle::new(),
                                )
                                .read(cx)
                                .clone();
                            Some(Self::render_flyout_panel(
                                &flyout_id,
                                action.submenu,
                                &action.id,
                                depth + 1,
                                &flyout_scroll,
                                render_ctx,
                                window,
                                cx,
                            ))
                        } else {
                            let _ = &mut row;
                            None
                        };

                        list = list.child(SubmenuFlyoutRowElement {
                            row: row.into_any_element(),
                            flyout,
                            menu_width: panel_width,
                            submenu_on_left: render_ctx.submenu_on_left,
                            frame_tier: render_ctx.frame_tier,
                            margin: render_ctx.effective_margin,
                            priority: render_ctx.base_priority + 1 + depth,
                            depth,
                            sub_bounds_list: render_ctx.sub_bounds_list.clone(),
                            theme: theme.clone(),
                        });
                    } else {
                        let row = Self::render_action_row(
                            id_prefix,
                            ix,
                            action,
                            render_ctx.active_id,
                            render_ctx.row_h,
                            item_op,
                            render_ctx.close_on_select,
                            render_ctx.on_select,
                            render_ctx.on_close,
                            theme,
                            density,
                        );
                        if render_ctx.open_submenu != parent_submenu_id
                            && let Some(on_sub) = render_ctx.on_submenu_change
                        {
                            let cb = on_sub.clone();
                            let parent_id = parent_submenu_id.cloned();
                            let wrap_id: SharedString =
                                format!("{id_prefix}-item-hover-{ix}").into();
                            list = list.child(
                                div()
                                    .id(wrap_id)
                                    .w_full()
                                    .on_hover(move |hovered, window, cx| {
                                        if *hovered {
                                            cb(parent_id.clone(), window, cx);
                                        }
                                    })
                                    .child(row),
                            );
                        } else {
                            list = list.child(row);
                        }
                    }
                }
            }
        }

        list
    }

    #[allow(clippy::too_many_arguments)]
    fn render_flyout_panel(
        id_prefix: &SharedString,
        items: Vec<SubmenuItem>,
        parent_submenu_id: &SharedString,
        depth: usize,
        scroll_handle: &ScrollHandle,
        render_ctx: &SubmenuRenderContext<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let theme = render_ctx.theme;
        let density = render_ctx.density;
        let width = render_ctx.submenu_width;
        let mut list = div()
            .id(SharedString::from(format!("{id_prefix}-flyout-scroll")))
            .w_full()
            .max_h(render_ctx.max_height)
            .overflow_y_scroll()
            .track_scroll(scroll_handle)
            .on_scroll(|_, window, cx| {
                cx.stop_propagation();
                window.refresh();
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .flex()
            .flex_col()
            .gap(px(theme.frame.gap(FrameTier::Medium)));

        list = Self::append_menu_items(
            list,
            id_prefix,
            items,
            Some(parent_submenu_id),
            width,
            depth,
            scroll_handle,
            render_ctx,
            window,
            cx,
        );

        let mut panel = Frame::new(render_ctx.frame_tier)
            .surface(SurfaceKind::Floating)
            .elevation(Elevation::Floating)
            .bordered(true)
            .width(width)
            .theme(theme.clone())
            .density(density);

        let scroll_wrap = div()
            .relative()
            .w_full()
            .overflow_hidden()
            .rounded(px(theme.frame.radius(FrameTier::Small)))
            .child(list)
            .child(
                ScrollEdgeFade::vertical(scroll_handle)
                    .surface(SurfaceKind::Floating)
                    .theme(theme.clone())
                    .density(density),
            );

        if render_ctx.frame_tier == FrameTier::Large {
            let inner = Frame::medium()
                .transparent()
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .child(scroll_wrap);
            panel = panel.child(inner);
        } else {
            panel = panel.child(scroll_wrap);
        }

        div().occlude().w(width).child(panel).into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_action_row(
        id_prefix: &SharedString,
        index: usize,
        action: SubmenuAction,
        active_id: Option<&SharedString>,
        row_h: f32,
        edge_opacity: f32,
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
        let hover_border = to_hsla(theme.button.border_hover);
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
            .when_some(
                {
                    let op = if action.disabled {
                        0.42 * edge_opacity
                    } else {
                        edge_opacity
                    };
                    (op < 0.999).then_some(op)
                },
                |d, op| d.opacity(op),
            )
            .when(interactive, |d| {
                let mut d = d.cursor_pointer().group(row_group.clone());
                if action.danger {
                    d = d
                        .hover(move |s| s.bg(danger_hover))
                        .active(move |s| s.bg(danger_active));
                } else {
                    let bg = if is_selected { active_bg } else { hover_bg };
                    let border = if is_selected {
                        to_hsla(theme.button.border_active)
                    } else {
                        hover_border
                    };
                    d = d
                        .hover(move |s| s.bg(bg).border_color(border))
                        .active(move |s| s.bg(active_bg));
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

        if let Some(tip) = action.tooltip {
            let tip_theme = theme.clone();
            row = row.tooltip(move |_, cx| {
                Tooltip::new(tip.clone())
                    .theme(tip_theme.clone())
                    .density(density)
                    .into_view(cx)
            });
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

        let sub_bounds_list: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
        popover = popover.extra_inside_bounds_list(sub_bounds_list.clone());
        let submenu_width = self.submenu_width.unwrap_or(width);
        let client_inset = _window.client_inset().unwrap_or(px(0.0));
        let effective_margin = self
            .viewport_margin
            .unwrap_or_else(|| px(layout::CHROME_GAP))
            + client_inset;
        let submenu_on_left = matches!(
            self.placement,
            PopoverPlacement::LeftTop
                | PopoverPlacement::LeftCenter
                | PopoverPlacement::LeftBottom
        );

        let root_scroll_handle = _window
            .use_keyed_state(
                SharedString::from(format!("{}-scroll-handle", self.id)),
                cx,
                |_, _| ScrollHandle::new(),
            )
            .read(cx)
            .clone();

        let mut list = div()
            .id(SharedString::from(format!("{}-scroll", self.id)))
            .w_full()
            .max_h(max_height)
            .overflow_y_scroll()
            .track_scroll(&root_scroll_handle)
            .on_scroll(|_, window, cx| {
                cx.stop_propagation();
                window.refresh();
            })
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
            let render_ctx = SubmenuRenderContext {
                open_submenu: self.open_submenu.as_ref(),
                active_id: self.active_id.as_ref(),
                row_h,
                submenu_width,
                max_height,
                submenu_on_left,
                frame_tier: self.frame_tier,
                effective_margin,
                base_priority: self.priority,
                close_on_select: self.close_on_select,
                on_select: &self.on_select,
                on_submenu_change: &self.on_submenu_change,
                on_close: &self.on_close,
                sub_bounds_list: &sub_bounds_list,
                theme: &theme,
                density,
            };
            list = Self::append_menu_items(
                list,
                &self.id,
                self.items,
                None,
                width,
                0,
                &root_scroll_handle,
                &render_ctx,
                _window,
                cx,
            );
        }

        let header = self.header.take();
        let footer = self.footer.take();

        let scroll_wrap = div()
            .relative()
            .w_full()
            .overflow_hidden()
            .rounded(px(theme.frame.radius(FrameTier::Small)))
            .child(list)
            .child(
                ScrollEdgeFade::vertical(&root_scroll_handle)
                    .surface(SurfaceKind::Floating)
                    .theme(theme.clone())
                    .density(density),
            );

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
            inner = inner.child(scroll_wrap);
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
            popover = popover.child(scroll_wrap);
            if let Some(f) = footer {
                popover = popover
                    .child(Divider::horizontal().theme(theme.clone()))
                    .child(f);
            }
            popover
        }
    }
}

struct SubmenuFlyoutRowElement {
    row: AnyElement,
    flyout: Option<AnyElement>,
    menu_width: Pixels,
    submenu_on_left: bool,
    frame_tier: FrameTier,
    margin: Pixels,
    priority: usize,
    depth: usize,
    sub_bounds_list: Rc<RefCell<Vec<Bounds<Pixels>>>>,
    theme: Theme,
}

impl Element for SubmenuFlyoutRowElement {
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
        (self.row.request_layout(window, cx), ())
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
        self.row.prepaint(window, cx);
        if let Some(mut flyout) = self.flyout.take() {
            let flyout_size = flyout.layout_as_root(
                size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                window,
                cx,
            );
            let origin = Submenu::flyout_origin(
                bounds,
                flyout_size,
                self.menu_width,
                self.submenu_on_left,
                self.frame_tier,
                window.viewport_size(),
                self.margin,
                &self.theme,
            );
            let mut list = self.sub_bounds_list.borrow_mut();
            list.truncate(self.depth);
            list.push(Bounds::new(origin, flyout_size));
            drop(list);
            window.defer_draw(flyout, origin, self.priority, None);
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
        self.row.paint(window, cx);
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
            .tooltip("Draws a rectangular shape")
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
        assert_eq!(action.tooltip.as_deref(), Some("Draws a rectangular shape"));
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

    #[test]
    fn submenu_nested_flyout_builder_and_origin() {
        use gpui::{Bounds, point, px, size};
        use gpui_duckx_theme::{FrameTier, Theme};

        let nested = SubmenuItem::submenu(
            "math_bool",
            "Boolean & Logic",
            vec![SubmenuItem::action("boolean", "Boolean")],
        );
        let action = nested.as_action().expect("expected Action");
        assert_eq!(action.submenu.len(), 1);
        assert_eq!(action.submenu[0].as_action().unwrap().id.as_ref(), "boolean");

        let theme = Theme::duckx_light();
        let row = Bounds::new(point(px(200.0), px(100.0)), size(px(200.0), px(32.0)));
        let flyout = size(px(210.0), px(160.0));
        let origin = Submenu::flyout_origin(
            row,
            flyout,
            px(210.0),
            false,
            FrameTier::Medium,
            size(px(1200.0), px(800.0)),
            px(10.0),
            &theme,
        );
        assert!(origin.x > row.origin.x);
        assert!(origin.y <= row.origin.y);
    }

    #[test]
    fn submenu_contains_submenu_id_tracks_nested_depths() {
        let tree = vec![
            SubmenuItem::action("leaf_root", "Root Leaf"),
            SubmenuItem::submenu(
                "cat_examples",
                "Examples",
                vec![
                    SubmenuItem::submenu(
                        "cat_examples/ai",
                        "AI",
                        vec![
                            SubmenuItem::submenu(
                                "cat_examples/ai/upscale",
                                "Upscale",
                                vec![SubmenuItem::action("node_anime", "Anime Upscale")],
                            ),
                            SubmenuItem::action("node_ocr", "OCR"),
                        ],
                    ),
                    SubmenuItem::action("node_color", "Color"),
                ],
            ),
        ];

        assert!(Submenu::contains_submenu_id(&tree, "cat_examples"));
        assert!(Submenu::contains_submenu_id(&tree, "cat_examples/ai"));
        assert!(Submenu::contains_submenu_id(
            &tree,
            "cat_examples/ai/upscale"
        ));
        assert!(!Submenu::contains_submenu_id(&tree, "leaf_root"));
        assert!(!Submenu::contains_submenu_id(&tree, "node_anime"));
        assert!(!Submenu::contains_submenu_id(&tree, "node_ocr"));
        assert!(!Submenu::contains_submenu_id(&tree, "missing"));
    }
}
