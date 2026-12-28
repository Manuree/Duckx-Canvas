//! Floating ContextMenu (`180px` wide Medium Frame by default, DESIGN.md §2, §9.2)
//! with interactive flyout submenus.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Element, GlobalElementId, InspectorElementId,
    IntoElement, MouseButton, ParentElement, Pixels, Point, RenderOnce, SharedString, Size, Styled,
    Window, div, point, px, size,
};
use gpui_duckx_primitives::{
    Divider, Frame, Icon, Row, SlideDirection, SurfaceKind, Text, Tooltip,
    outside_press_hits_activatable, resolve_theme, should_consume_outside_press, to_hsla,
    with_enter_motion,
};
use gpui_duckx_theme::{Color, Density, Elevation, FrameTier, MotionDuration, Theme, layout};

pub type MenuSelectCallback = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;
pub type SubmenuChangeCallback = Rc<dyn Fn(Option<SharedString>, &mut Window, &mut App)>;
pub type MenuDismissCallback = Rc<dyn Fn(&mut Window, &mut App)>;

const MAX_SUBMENU_DEPTH: usize = 8;

/// Compact icon-only action rendered inside a [`ContextMenuItem::IconRow`] quick-action strip.
#[derive(Clone, Debug)]
pub struct ContextMenuIconAction {
    pub id: SharedString,
    pub label: SharedString,
    pub icon: SharedString,
    pub shortcut: Option<SharedString>,
    pub disabled: bool,
    pub danger: bool,
}

impl ContextMenuIconAction {
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        icon: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: icon.into(),
            shortcut: None,
            disabled: false,
            danger: false,
        }
    }

    pub fn with_shortcut(mut self, sc: impl Into<SharedString>) -> Self {
        self.shortcut = Some(sc.into());
        self
    }

    pub fn disabled(mut self, is_disabled: bool) -> Self {
        self.disabled = is_disabled;
        self
    }

    pub fn danger(mut self, is_danger: bool) -> Self {
        self.danger = is_danger;
        self
    }
}

#[derive(Clone, Debug)]
pub enum ContextMenuItem {
    Action {
        id: SharedString,
        label: SharedString,
        icon: Option<SharedString>,
        color_swatch: Option<Color>,
        shortcut: Option<SharedString>,
        submenu: Vec<ContextMenuItem>,
        disabled: bool,
        danger: bool,
    },
    /// Horizontal strip of compact icon-only quick actions (each with tooltip + optional shortcut).
    IconRow(Vec<ContextMenuIconAction>),
    /// Non-interactive muted helper row (e.g. a modifier hint at the bottom of a submenu).
    Hint {
        text: SharedString,
        icon: Option<SharedString>,
    },
    Separator,
}

impl ContextMenuItem {
    pub fn action(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self::Action {
            id: id.into(),
            label: label.into(),
            icon: None,
            color_swatch: None,
            shortcut: None,
            submenu: Vec::new(),
            disabled: false,
            danger: false,
        }
    }

    pub fn icon_row(actions: impl IntoIterator<Item = ContextMenuIconAction>) -> Self {
        Self::IconRow(actions.into_iter().collect())
    }

    pub fn hint(text: impl Into<SharedString>) -> Self {
        Self::Hint {
            text: text.into(),
            icon: None,
        }
    }

    pub fn with_icon(mut self, name: impl Into<SharedString>) -> Self {
        match &mut self {
            Self::Action { icon, .. } | Self::Hint { icon, .. } => {
                *icon = Some(name.into());
            }
            Self::IconRow(_) | Self::Separator => {}
        }
        self
    }

    pub fn with_color_swatch(mut self, color: Color) -> Self {
        if let Self::Action { color_swatch, .. } = &mut self {
            *color_swatch = Some(color);
        }
        self
    }

    pub fn with_shortcut(mut self, sc: impl Into<SharedString>) -> Self {
        if let Self::Action { shortcut, .. } = &mut self {
            *shortcut = Some(sc.into());
        }
        self
    }

    pub fn with_submenu(mut self, items: Vec<ContextMenuItem>) -> Self {
        if let Self::Action { submenu, .. } = &mut self {
            *submenu = items;
        }
        self
    }

    pub fn disabled(mut self, is_disabled: bool) -> Self {
        if let Self::Action { disabled, .. } = &mut self {
            *disabled = is_disabled;
        }
        self
    }

    pub fn danger(mut self, is_danger: bool) -> Self {
        if let Self::Action { danger, .. } = &mut self {
            *danger = is_danger;
        }
        self
    }
}

/// Floating context menu island (`180px` wide, Medium floating Frame → transparent Small sections → Small rows).
#[derive(IntoElement)]
pub struct ContextMenu {
    items: Vec<ContextMenuItem>,
    width: gpui::Pixels,
    submenu_width: Option<gpui::Pixels>,
    submenu_on_left: bool,
    frame_tier: FrameTier,
    open_submenu: Option<SharedString>,
    on_select: Option<MenuSelectCallback>,
    on_submenu_change: Option<SubmenuChangeCallback>,
    on_dismiss: Option<MenuDismissCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl ContextMenu {
    pub fn new(items: Vec<ContextMenuItem>) -> Self {
        Self {
            items,
            width: px(layout::CONTEXT_MENU_WIDTH),
            submenu_width: None,
            submenu_on_left: false,
            frame_tier: FrameTier::Medium,
            open_submenu: None,
            on_select: None,
            on_submenu_change: None,
            on_dismiss: None,
            theme: None,
            density: None,
        }
    }

    pub fn width(mut self, w: gpui::Pixels) -> Self {
        self.width = w;
        self
    }

    pub fn submenu_width(mut self, w: gpui::Pixels) -> Self {
        self.submenu_width = Some(w);
        self
    }

    pub fn submenu_on_left(mut self, on_left: bool) -> Self {
        self.submenu_on_left = on_left;
        self
    }

    pub fn frame_tier(mut self, tier: FrameTier) -> Self {
        self.frame_tier = tier;
        self
    }

    pub fn open_submenu(mut self, id: Option<SharedString>) -> Self {
        self.open_submenu = id;
        self
    }

    pub fn on_select(mut self, cb: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(cb));
        self
    }

    pub fn on_submenu_change(
        mut self,
        cb: impl Fn(Option<SharedString>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_submenu_change = Some(Rc::new(cb));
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

    /// Standard object right-click menu including a quick-action icon strip and submenus.
    pub fn sample_object_menu() -> Self {
        Self::new(vec![
            ContextMenuItem::icon_row([
                ContextMenuIconAction::new("copy", "Copy", "copy").with_shortcut("Ctrl+C"),
                ContextMenuIconAction::new("cut", "Cut", "scissors").with_shortcut("Ctrl+X"),
                ContextMenuIconAction::new("paste", "Paste", "clipboard")
                    .with_shortcut("Ctrl+V")
                    .disabled(true),
                ContextMenuIconAction::new("duplicate", "Duplicate", "copy-plus")
                    .with_shortcut("Ctrl+D"),
                ContextMenuIconAction::new("delete", "Delete", "trash")
                    .with_shortcut("Del")
                    .danger(true),
            ]),
            ContextMenuItem::Separator,
            ContextMenuItem::action("connect_output", "Connect Output…")
                .with_icon("plug-connected")
                .with_shortcut("K"),
            ContextMenuItem::action("copy_style", "Copy Style")
                .with_icon("palette")
                .with_shortcut("Ctrl+Alt+C"),
            ContextMenuItem::action("same_style", "Select Same Style")
                .with_icon("color-swatch")
                .with_submenu(vec![
                    ContextMenuItem::action("same_style_all", "Select all (2)")
                        .with_icon("select-all"),
                    ContextMenuItem::Separator,
                    ContextMenuItem::action("same_style_1", "Rectangle 1")
                        .with_color_swatch(Color::hex(0x6366f1)),
                    ContextMenuItem::action("same_style_2", "Rectangle 2")
                        .with_color_swatch(Color::hex(0x6366f1)),
                ]),
            ContextMenuItem::Separator,
            ContextMenuItem::action("z_order", "Z-Order")
                .with_icon("layers-subtract")
                .with_submenu(vec![
                    ContextMenuItem::action("bring_to_front", "Bring to Front")
                        .with_icon("arrow-up-right")
                        .with_shortcut("Ctrl+]"),
                    ContextMenuItem::action("bring_forward", "Bring Forward")
                        .with_icon("chevron-up")
                        .with_shortcut("]"),
                    ContextMenuItem::action("send_backward", "Send Backward")
                        .with_icon("chevron-down")
                        .with_shortcut("["),
                    ContextMenuItem::action("send_to_back", "Send to Back")
                        .with_icon("arrow-back-up")
                        .with_shortcut("Ctrl+["),
                ]),
            ContextMenuItem::action("ai_translate", "AI Translate")
                .with_icon("sparkles")
                .with_submenu(vec![
                    ContextMenuItem::action("translate_th", "Translate to Thai")
                        .with_icon("sparkles"),
                    ContextMenuItem::action("translate_en", "Translate to English")
                        .with_icon("sparkles"),
                    ContextMenuItem::Separator,
                    ContextMenuItem::action("ai_settings", "AI Providers…").with_icon("settings"),
                ]),
            ContextMenuItem::action("rasterize", "Rasterize")
                .with_icon("texture")
                .with_submenu(vec![
                    ContextMenuItem::action("rasterize_png", "PNG").with_icon("file-type-png"),
                    ContextMenuItem::action("rasterize_jpeg", "JPEG").with_icon("file-type-jpg"),
                    ContextMenuItem::action("rasterize_webp", "WebP").with_icon("photo"),
                    ContextMenuItem::action("rasterize_bmp", "BMP").with_icon("file-type-bmp"),
                    ContextMenuItem::Separator,
                    ContextMenuItem::hint("Hold Shift to replace").with_icon("info-circle"),
                ]),
        ])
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
    fn flyout_origin(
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

    /// Returns `true` if `target_id` matches the `id` of any submenu-bearing item
    /// anywhere inside `items` (at any nesting depth).
    pub(crate) fn contains_submenu_id(items: &[ContextMenuItem], target_id: &str) -> bool {
        items.iter().any(|item| match item {
            ContextMenuItem::Action { id, submenu, .. } if !submenu.is_empty() => {
                id.as_ref() == target_id || Self::contains_submenu_id(submenu, target_id)
            }
            _ => false,
        })
    }

    fn next_submenu_on_hover(
        has_submenu: bool,
        id: &SharedString,
        is_direct_open: bool,
        open_submenu: Option<&SharedString>,
        parent_submenu_id: Option<&SharedString>,
    ) -> Option<Option<SharedString>> {
        if has_submenu {
            (!is_direct_open).then(|| Some(id.clone()))
        } else {
            (open_submenu != parent_submenu_id).then(|| parent_submenu_id.cloned())
        }
    }

    fn next_submenu_on_click(
        id: &SharedString,
        is_branch_open: bool,
        parent_submenu_id: Option<&SharedString>,
    ) -> Option<SharedString> {
        if is_branch_open {
            parent_submenu_id.cloned()
        } else {
            Some(id.clone())
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_panel(
        id_prefix: &str,
        items: Vec<ContextMenuItem>,
        width: gpui::Pixels,
        submenu_width: gpui::Pixels,
        submenu_on_left: bool,
        frame_tier: FrameTier,
        open_submenu: Option<&SharedString>,
        parent_submenu_id: Option<&SharedString>,
        depth: usize,
        on_select: &Option<MenuSelectCallback>,
        on_submenu_change: &Option<SubmenuChangeCallback>,
        sub_bounds_list: &Rc<RefCell<Vec<Bounds<Pixels>>>>,
        theme: &Theme,
        density: Density,
    ) -> AnyElement {
        let sizes = density.sizes();
        let small_r = px(theme.frame.radius(FrameTier::Small));
        let hover_bg = to_hsla(theme.button_hover_bg());
        let hover_border = to_hsla(theme.button.border_hover);
        let danger_hover = to_hsla(theme.button.danger_hover_bg);
        let danger_active = to_hsla(theme.button.danger_active_bg);

        let mut sections: Vec<Vec<ContextMenuItem>> = vec![Vec::new()];
        for item in items {
            match item {
                ContextMenuItem::Separator => {
                    if !sections.last().is_some_and(Vec::is_empty) {
                        sections.push(Vec::new());
                    }
                }
                other => {
                    if let Some(last) = sections.last_mut() {
                        last.push(other);
                    }
                }
            }
        }

        let mut menu = Frame::new(frame_tier)
            .surface(SurfaceKind::Floating)
            .elevation(Elevation::Floating)
            .bordered(true)
            .width(width)
            .theme(theme.clone())
            .density(density);

        let last_sec = sections.len().saturating_sub(1);
        for (sec_ix, sec) in sections.into_iter().enumerate() {
            if sec.is_empty() {
                continue;
            }
            // Preserve Nested Curves without double padding.
            let mut group = if frame_tier == FrameTier::Large {
                Frame::medium()
            } else {
                Frame::small()
            }
            .transparent()
            .fill_width()
            .theme(theme.clone())
            .density(density);

            for item in sec {
                let (id, label, icon, color_swatch, shortcut, submenu, disabled, danger) =
                    match item {
                        ContextMenuItem::Separator => continue,
                        ContextMenuItem::IconRow(actions) => {
                            if actions.is_empty() {
                                continue;
                            }
                            let mut strip = div()
                                .w_full()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(theme.frame.gap(FrameTier::Small)));
                            for action in actions {
                                let act_id = format!("{id_prefix}-ic-{}", action.id);
                                let act_group: SharedString = format!("{act_id}-grp").into();
                                let icon_color = if action.danger {
                                    theme.button.danger_fg
                                } else {
                                    theme.text.secondary
                                };
                                let mut icon_el = Icon::new(action.icon)
                                    .fill_height()
                                    .color(icon_color)
                                    .theme(theme.clone());
                                if !action.disabled {
                                    if action.danger {
                                        icon_el = icon_el
                                            .group_hover_color(
                                                act_group.clone(),
                                                theme.button.danger_hover_fg,
                                            )
                                            .group_active_color(
                                                SharedString::from(format!("{act_id}-ic")),
                                                act_group.clone(),
                                                theme.button.danger_active_fg,
                                            );
                                    } else {
                                        icon_el = icon_el.group_hover_color(
                                            act_group.clone(),
                                            theme.text.primary,
                                        );
                                    }
                                }

                                let cb = on_select.clone();
                                let sub_cb = on_submenu_change.clone();
                                let id_cb = action.id.clone();
                                let has_child_open = open_submenu != parent_submenu_id;
                                let parent_id_hover = parent_submenu_id.cloned();
                                let tip_title = action.label;
                                let tip_sc = action.shortcut;
                                let tip_theme = theme.clone();

                                let btn = div()
                                    .id(SharedString::from(act_id))
                                    .flex_1()
                                    .min_w_0()
                                    .h(px(sizes.list_row))
                                    .py(px(sizes.inset_icon))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(small_r)
                                    .border_1()
                                    .border_color(gpui::transparent_black())
                                    .when(action.disabled, |d| d.opacity(0.42))
                                    .when(!action.disabled, |d| {
                                        let bg = if action.danger {
                                            danger_hover
                                        } else {
                                            hover_bg
                                        };
                                        let mut d = d
                                            .group(act_group)
                                            .cursor_pointer()
                                            .hover(move |s| {
                                                if action.danger {
                                                    s.bg(bg)
                                                } else {
                                                    s.bg(bg).border_color(hover_border)
                                                }
                                            });
                                        if action.danger {
                                            d = d.active(move |s| s.bg(danger_active));
                                        }
                                        if let Some(sub_f) = sub_cb.clone() {
                                            let parent_id_move = parent_id_hover.clone();
                                            d = d.on_mouse_move(move |_, w, cx| {
                                                if has_child_open {
                                                    sub_f(parent_id_move.clone(), w, cx);
                                                }
                                            });
                                        }
                                        if let Some(f) = cb {
                                            let close_sub = sub_cb;
                                            d = d.on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                                cx.stop_propagation();
                                                if let Some(ref sub_f) = close_sub {
                                                    sub_f(None, w, cx);
                                                }
                                                f(id_cb.clone(), w, cx);
                                            });
                                        }
                                        d
                                    })
                                    .tooltip(move |_, cx| {
                                        let mut t = Tooltip::new(tip_title.clone())
                                            .theme(tip_theme.clone())
                                            .density(density);
                                        if let Some(ref sc) = tip_sc {
                                            t = t.description(sc.clone());
                                        }
                                        t.into_view(cx)
                                    })
                                    .child(icon_el);
                                strip = strip.child(btn);
                            }
                            group = group.child(strip);
                            continue;
                        }
                        ContextMenuItem::Hint { text, icon } => {
                            let hint_row = div()
                                .w_full()
                                .px(px(sizes.inset_x_compact))
                                .py(px(theme.frame.gap(FrameTier::Small)))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(theme.frame.gap(FrameTier::Small)))
                                .when_some(icon, |row, ic| {
                                    row.child(
                                        div().flex_shrink_0().child(
                                            Icon::new(ic)
                                                .size(px(sizes.icon_xs))
                                                .color(theme.text.muted)
                                                .theme(theme.clone()),
                                        ),
                                    )
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(Text::new(text).xs().muted().theme(theme.clone())),
                                );
                            group = group.child(hint_row);
                            continue;
                        }
                        ContextMenuItem::Action {
                            id,
                            label,
                            icon,
                            color_swatch,
                            shortcut,
                            submenu,
                            disabled,
                            danger,
                        } => (
                            id,
                            label,
                            icon,
                            color_swatch,
                            shortcut,
                            submenu,
                            disabled,
                            danger,
                        ),
                    };

                let has_submenu = !submenu.is_empty() && depth < MAX_SUBMENU_DEPTH;
                let is_direct_open =
                    has_submenu && open_submenu.is_some_and(|open| open == &id);
                let is_branch_open = has_submenu
                    && (is_direct_open
                        || open_submenu
                            .is_some_and(|open| Self::contains_submenu_id(&submenu, open.as_ref())));
                let fg = if danger {
                    theme.button.danger_fg
                } else {
                    theme.text.primary
                };

                let cb = on_select.clone();
                let sub_cb = on_submenu_change.clone();
                let id_cb = id.clone();
                let row_id = format!("{id_prefix}-{id}");
                let row_group: SharedString = format!("{row_id}-grp").into();

                let left = div().flex_1().min_w_0().overflow_hidden().child(
                    Row::new()
                        .gap_small()
                        .fill()
                        .theme(theme.clone())
                        .when_some(color_swatch, |r, swatch| {
                            r.child(
                                div()
                                    .w(px(sizes.icon_small))
                                    .h(px(sizes.icon_small))
                                    .flex_shrink_0()
                                    .rounded(px(theme.frame.radius_min))
                                    .border_1()
                                    .border_color(to_hsla(theme.border))
                                    .bg(to_hsla(swatch)),
                            )
                        })
                        .when_some(icon, |r, ic| {
                            let mut icon_el = Icon::new(ic)
                                .size(px(sizes.icon_small))
                                .color(if danger {
                                    fg
                                } else if is_branch_open {
                                    theme.text.primary
                                } else {
                                    theme.text.secondary
                                })
                                .theme(theme.clone());
                            if danger && !disabled {
                                icon_el = icon_el
                                    .group_hover_color(
                                        row_group.clone(),
                                        theme.button.danger_hover_fg,
                                    )
                                    .group_active_color(
                                        SharedString::from(format!("{row_id}-ic")),
                                        row_group.clone(),
                                        theme.button.danger_active_fg,
                                    );
                            }
                            r.child(div().flex_shrink_0().child(icon_el))
                        })
                        .child({
                            let mut lbl = Text::new(label)
                                .md()
                                .color(fg)
                                .nowrap()
                                .truncate()
                                .theme(theme.clone());
                            if danger && !disabled {
                                lbl = lbl
                                    .group_hover_color(
                                        row_group.clone(),
                                        theme.button.danger_hover_fg,
                                    )
                                    .group_active_color(
                                        SharedString::from(format!("{row_id}-lbl")),
                                        row_group.clone(),
                                        theme.button.danger_active_fg,
                                    );
                            }
                            div().flex_1().min_w_0().overflow_hidden().child(lbl)
                        }),
                );

                let mut row = div()
                    .id(SharedString::from(row_id.clone()))
                    .w_full()
                    .h(px(sizes.list_row))
                    .px(px(sizes.inset_x_compact))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .rounded(small_r)
                    .border_1()
                    .border_color(if is_branch_open {
                        hover_border
                    } else {
                        gpui::transparent_black()
                    })
                    .when(is_branch_open, |d| d.bg(hover_bg))
                    .when(disabled, |d| d.opacity(0.42))
                    .when(!disabled, |d| {
                        let bg = if danger { danger_hover } else { hover_bg };
                        let mut d = d.cursor_pointer().hover(move |s| {
                            if danger {
                                s.bg(bg)
                            } else {
                                s.bg(bg).border_color(hover_border)
                            }
                        });
                        if danger {
                            d = d
                                .group(row_group.clone())
                                .active(move |s| s.bg(danger_active));
                        }

                        if let Some(sub_f) = sub_cb.clone()
                            && let Some(hover_next) = Self::next_submenu_on_hover(
                                has_submenu,
                                &id,
                                is_direct_open,
                                open_submenu,
                                parent_submenu_id,
                            )
                        {
                            d = d.on_mouse_move(move |_, w, cx| {
                                sub_f(hover_next.clone(), w, cx);
                            });
                        }

                        if has_submenu {
                            if let Some(sub_f) = sub_cb {
                                let next = Self::next_submenu_on_click(
                                    &id,
                                    is_branch_open,
                                    parent_submenu_id,
                                );
                                d = d.on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                    cx.stop_propagation();
                                    sub_f(next.clone(), w, cx);
                                });
                            }
                        } else if let Some(f) = cb {
                            let close_sub = sub_cb;
                            d = d.on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                cx.stop_propagation();
                                if let Some(ref sub_f) = close_sub {
                                    sub_f(None, w, cx);
                                }
                                f(id_cb.clone(), w, cx);
                            });
                        }
                        d
                    })
                    .child(left);

                if has_submenu {
                    row = row.child(
                        Icon::new("chevron-right")
                            .size(px(sizes.icon_xs))
                            .color(if is_branch_open {
                                theme.text.primary
                            } else {
                                theme.text.muted
                            })
                            .theme(theme.clone()),
                    );
                } else if let Some(sc) = shortcut {
                    let mut sc_text = Text::new(sc)
                        .xs()
                        .mono()
                        .muted()
                        .nowrap()
                        .theme(theme.clone());
                    if danger && !disabled {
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
                    row = row.child(sc_text);
                }

                if is_branch_open && !disabled {
                    let flyout_prefix = format!("{id_prefix}-sub-{id}");
                    let flyout_panel = Self::render_panel(
                        &flyout_prefix,
                        submenu,
                        submenu_width,
                        submenu_width,
                        submenu_on_left,
                        frame_tier,
                        open_submenu,
                        Some(&id),
                        depth + 1,
                        on_select,
                        on_submenu_change,
                        sub_bounds_list,
                        theme,
                        density,
                    );
                    let flyout_slide = if submenu_on_left {
                        SlideDirection::Left
                    } else {
                        SlideDirection::Right
                    };
                    let flyout_panel = with_enter_motion(
                        flyout_panel,
                        SharedString::from(format!("{flyout_prefix}-enter")),
                        theme,
                        MotionDuration::Fast,
                        flyout_slide,
                    );
                    let flyout = div()
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .child(flyout_panel)
                        .into_any_element();
                    group = group.child(ContextMenuFlyoutAnchor {
                        row: row.into_any_element(),
                        flyout: Some(flyout),
                        menu_width: width,
                        submenu_on_left,
                        frame_tier,
                        margin: px(layout::CHROME_GAP),
                        depth,
                        theme: theme.clone(),
                        sub_bounds_list: sub_bounds_list.clone(),
                    });
                } else {
                    group = group.child(row);
                }
            }

            menu = menu.child(group);
            if sec_ix < last_sec {
                menu = menu.child(Divider::horizontal().theme(theme.clone()));
            }
        }

        menu.into_any_element()
    }
}

impl RenderOnce for ContextMenu {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sub_bounds_list: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
        let panel = Self::render_panel(
            "ctx",
            self.items,
            self.width,
            self.submenu_width.unwrap_or(self.width),
            self.submenu_on_left,
            self.frame_tier,
            self.open_submenu.as_ref(),
            None,
            0,
            &self.on_select,
            &self.on_submenu_change,
            &sub_bounds_list,
            &theme,
            density,
        );

        let had_sub = self.open_submenu.is_some();
        let on_sub = self.on_submenu_change;
        let on_dismiss = self.on_dismiss;
        let sub_bounds_check = sub_bounds_list;

        div()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(move |ev, window, cx| {
                if ev.button != MouseButton::Left {
                    return;
                }
                // Flyouts live in deferred layers outside the main panel's hitbox;
                // ignore clicks that land inside any open flyout so its rows still fire.
                if sub_bounds_check
                    .borrow()
                    .iter()
                    .any(|b| b.contains(&ev.position))
                {
                    return;
                }
                if had_sub && let Some(ref sub_f) = on_sub {
                    sub_f(None, window, cx);
                }
                if let Some(ref dismiss_f) = on_dismiss {
                    // A left press on another activatable control dismisses and is
                    // delivered to that control. A press on empty canvas is consumed
                    // so it does not also change the selection.
                    if should_consume_outside_press(
                        true,
                        true,
                        outside_press_hits_activatable(window, cx),
                    ) {
                        cx.stop_propagation();
                    }
                    dismiss_f(window, cx);
                }
            })
            .child(with_enter_motion(
                panel,
                SharedString::from("ctx-enter"),
                &theme,
                MotionDuration::Base,
                SlideDirection::Down,
            ))
    }
}

struct ContextMenuFlyoutAnchor {
    row: AnyElement,
    flyout: Option<AnyElement>,
    menu_width: Pixels,
    submenu_on_left: bool,
    frame_tier: FrameTier,
    margin: Pixels,
    depth: usize,
    theme: Theme,
    sub_bounds_list: Rc<RefCell<Vec<Bounds<Pixels>>>>,
}

impl Element for ContextMenuFlyoutAnchor {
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
            let origin = ContextMenu::flyout_origin(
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
            window.defer_draw(flyout, origin, 4 + self.depth, None);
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
    use gpui::{Bounds, point, px, size};
    use gpui_duckx_theme::{FrameTier, Theme};

    use super::ContextMenu;

    #[test]
    fn context_menu_defaults_to_medium_frame_and_allows_override() {
        let default_menu = ContextMenu::new(vec![]);
        assert_eq!(default_menu.frame_tier, FrameTier::Medium);

        let large_menu = ContextMenu::new(vec![]).frame_tier(FrameTier::Large);
        assert_eq!(large_menu.frame_tier, FrameTier::Large);

        let small_menu = ContextMenu::new(vec![]).frame_tier(FrameTier::Small);
        assert_eq!(small_menu.frame_tier, FrameTier::Small);
    }

    #[test]
    fn flyout_offsets_align_with_frame_tier_insets() {
        let theme = Theme::duckx_light();
        let width = px(180.0);
        let sub_width = px(220.0);

        assert_eq!(
            ContextMenu::flyout_offsets(width, sub_width, false, FrameTier::Medium, &theme),
            (px(179.0), px(-5.0))
        );
        assert_eq!(
            ContextMenu::flyout_offsets(width, sub_width, true, FrameTier::Medium, &theme),
            (px(-229.0), px(-5.0))
        );

        assert_eq!(
            ContextMenu::flyout_offsets(width, sub_width, false, FrameTier::Large, &theme),
            (px(171.0), px(-13.0))
        );
        assert_eq!(
            ContextMenu::flyout_offsets(width, sub_width, true, FrameTier::Large, &theme),
            (px(-237.0), px(-13.0))
        );
    }

    #[test]
    fn context_menu_hint_supports_optional_icon() {
        let bare = super::ContextMenuItem::hint("Hold Shift to replace");
        match bare {
            super::ContextMenuItem::Hint { text, icon } => {
                assert_eq!(text.as_ref(), "Hold Shift to replace");
                assert!(icon.is_none());
            }
            _ => panic!("expected ContextMenuItem::Hint"),
        }

        let with_icon =
            super::ContextMenuItem::hint("Hold Shift to replace").with_icon("info-circle");
        match with_icon {
            super::ContextMenuItem::Hint { text, icon } => {
                assert_eq!(text.as_ref(), "Hold Shift to replace");
                assert_eq!(icon.as_deref(), Some("info-circle"));
            }
            _ => panic!("expected ContextMenuItem::Hint"),
        }
    }

    #[test]
    fn context_menu_icon_row_builds_actions_with_flags() {
        let row = super::ContextMenuItem::icon_row([
            super::ContextMenuIconAction::new("copy", "Copy", "copy").with_shortcut("Ctrl+C"),
            super::ContextMenuIconAction::new("paste", "Paste", "clipboard")
                .with_shortcut("Ctrl+V")
                .disabled(true),
            super::ContextMenuIconAction::new("delete", "Delete", "trash")
                .with_shortcut("Del")
                .danger(true),
        ]);
        match row {
            super::ContextMenuItem::IconRow(actions) => {
                assert_eq!(actions.len(), 3);
                assert_eq!(actions[0].id.as_ref(), "copy");
                assert_eq!(actions[0].shortcut.as_deref(), Some("Ctrl+C"));
                assert!(!actions[0].disabled);
                assert!(actions[1].disabled);
                assert!(actions[2].danger);
            }
            _ => panic!("expected ContextMenuItem::IconRow"),
        }
    }

    #[test]
    fn flyout_origin_keeps_preferred_position_when_inside_viewport() {
        let theme = Theme::duckx_light();
        let row = Bounds::new(point(px(200.0), px(300.0)), size(px(170.0), px(34.0)));
        let flyout = size(px(220.0), px(180.0));
        let viewport = size(px(1200.0), px(800.0));

        let origin = ContextMenu::flyout_origin(
            row,
            flyout,
            px(180.0),
            false,
            FrameTier::Medium,
            viewport,
            px(10.0),
            &theme,
        );
        assert_eq!(origin, point(px(379.0), px(295.0)));
    }

    #[test]
    fn flyout_origin_clamps_bottom_overflow_to_viewport_margin() {
        let theme = Theme::duckx_light();
        let row = Bounds::new(point(px(200.0), px(700.0)), size(px(170.0), px(34.0)));
        let flyout = size(px(220.0), px(200.0));
        let viewport = size(px(1200.0), px(800.0));
        let margin = px(10.0);

        let origin = ContextMenu::flyout_origin(
            row,
            flyout,
            px(180.0),
            false,
            FrameTier::Medium,
            viewport,
            margin,
            &theme,
        );
        assert_eq!(origin, point(px(379.0), px(590.0)));
    }

    #[test]
    fn flyout_origin_clamps_tall_flyout_to_top_margin() {
        let theme = Theme::duckx_light();
        let row = Bounds::new(point(px(200.0), px(300.0)), size(px(170.0), px(34.0)));
        let flyout = size(px(220.0), px(900.0));
        let viewport = size(px(1200.0), px(600.0));
        let margin = px(10.0);

        let origin = ContextMenu::flyout_origin(
            row,
            flyout,
            px(180.0),
            false,
            FrameTier::Medium,
            viewport,
            margin,
            &theme,
        );
        assert_eq!(origin, point(px(379.0), px(10.0)));
    }

    #[test]
    fn flyout_origin_flips_horizontally_when_overflowing_edges() {
        let theme = Theme::duckx_light();
        let flyout = size(px(220.0), px(180.0));
        let viewport = size(px(1000.0), px(800.0));
        let margin = px(10.0);

        // Near right edge: prefers right, flips left cleanly.
        let right_edge_row = Bounds::new(point(px(780.0), px(200.0)), size(px(170.0), px(34.0)));
        let flipped_left = ContextMenu::flyout_origin(
            right_edge_row,
            flyout,
            px(180.0),
            false,
            FrameTier::Medium,
            viewport,
            margin,
            &theme,
        );
        assert_eq!(flipped_left, point(px(551.0), px(195.0)));

        // Near left edge: prefers left, flips right cleanly.
        let left_edge_row = Bounds::new(point(px(40.0), px(200.0)), size(px(170.0), px(34.0)));
        let flipped_right = ContextMenu::flyout_origin(
            left_edge_row,
            flyout,
            px(180.0),
            true,
            FrameTier::Medium,
            viewport,
            margin,
            &theme,
        );
        assert_eq!(flipped_right, point(px(219.0), px(195.0)));
    }

    #[test]
    fn contains_submenu_id_tracks_nested_depths() {
        let items = vec![
            super::ContextMenuItem::icon_row([super::ContextMenuIconAction::new(
                "copy", "Copy", "copy",
            )]),
            super::ContextMenuItem::Separator,
            super::ContextMenuItem::hint("Hint"),
            super::ContextMenuItem::action("image_menu", "Image").with_submenu(vec![
                super::ContextMenuItem::action("crop_image", "Crop Image"),
                super::ContextMenuItem::action("plugin_tools", "Add-on Tools").with_submenu(vec![
                    super::ContextMenuItem::action("plugin_tool:foo", "Foo Tool"),
                    super::ContextMenuItem::action("deep_sub", "Deep Sub").with_submenu(vec![
                        super::ContextMenuItem::action("deep_leaf", "Deep Leaf"),
                    ]),
                ]),
            ]),
        ];

        assert!(ContextMenu::contains_submenu_id(&items, "image_menu"));
        assert!(ContextMenu::contains_submenu_id(&items, "plugin_tools"));
        assert!(ContextMenu::contains_submenu_id(&items, "deep_sub"));
        assert!(!ContextMenu::contains_submenu_id(&items, "crop_image"));
        assert!(!ContextMenu::contains_submenu_id(&items, "plugin_tool:foo"));
        assert!(!ContextMenu::contains_submenu_id(&items, "deep_leaf"));
        assert!(!ContextMenu::contains_submenu_id(&items, "copy"));
        assert!(!ContextMenu::contains_submenu_id(&items, "missing"));
    }

    #[test]
    fn nested_submenu_hover_and_click_transitions() {
        let image_menu = gpui::SharedString::from("image_menu");
        let plugin_tools = gpui::SharedString::from("plugin_tools");
        let extract_text = gpui::SharedString::from("extract_text");
        let rect_from_bounds = gpui::SharedString::from("rectangle_from_bounds");
        let root_leaf = gpui::SharedString::from("rename");

        // Hovering "plugin_tools" inside "image_menu" opens it.
        assert_eq!(
            ContextMenu::next_submenu_on_hover(
                true,
                &plugin_tools,
                false,
                Some(&image_menu),
                Some(&image_menu),
            ),
            Some(Some(plugin_tools.clone()))
        );
        // Hovering "plugin_tools" when already directly open is a no-op.
        assert_eq!(
            ContextMenu::next_submenu_on_hover(
                true,
                &plugin_tools,
                true,
                Some(&plugin_tools),
                Some(&image_menu),
            ),
            None
        );
        // Hovering a leaf sibling inside "image_menu" keeps "image_menu" open and closes "plugin_tools".
        assert_eq!(
            ContextMenu::next_submenu_on_hover(
                false,
                &extract_text,
                false,
                Some(&plugin_tools),
                Some(&image_menu),
            ),
            Some(Some(image_menu.clone()))
        );
        // Hovering a leaf sibling when "image_menu" is already the open submenu is a no-op.
        assert_eq!(
            ContextMenu::next_submenu_on_hover(
                false,
                &rect_from_bounds,
                false,
                Some(&image_menu),
                Some(&image_menu),
            ),
            None
        );
        // Hovering "image_menu" at root while descendant "plugin_tools" is open collapses back to "image_menu".
        assert_eq!(
            ContextMenu::next_submenu_on_hover(
                true,
                &image_menu,
                false,
                Some(&plugin_tools),
                None,
            ),
            Some(Some(image_menu.clone()))
        );
        // Hovering a root leaf while descendant "plugin_tools" is open closes the entire chain.
        assert_eq!(
            ContextMenu::next_submenu_on_hover(
                false,
                &root_leaf,
                false,
                Some(&plugin_tools),
                None,
            ),
            Some(None)
        );
        // Clicking "plugin_tools" when open toggles back to its parent "image_menu".
        assert_eq!(
            ContextMenu::next_submenu_on_click(&plugin_tools, true, Some(&image_menu)),
            Some(image_menu.clone())
        );
        // Clicking "image_menu" when its branch is open closes the chain.
        assert_eq!(
            ContextMenu::next_submenu_on_click(&image_menu, true, None),
            None
        );
        // Clicking a closed submenu opens it.
        assert_eq!(
            ContextMenu::next_submenu_on_click(&plugin_tools, false, Some(&image_menu)),
            Some(plugin_tools)
        );
    }
}
