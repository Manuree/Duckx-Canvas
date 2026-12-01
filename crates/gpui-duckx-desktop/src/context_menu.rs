//! Floating ContextMenu (`180px` wide Medium Frame by default, DESIGN.md §2, §9.2)
//! with interactive flyout submenus.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, IntoElement, MouseButton, ParentElement, Pixels, RenderOnce,
    SharedString, Styled, Window, canvas, deferred, div, px,
};
use gpui_duckx_primitives::{
    Divider, Frame, Icon, Row, SurfaceKind, Text, outside_press_hits_activatable, resolve_theme,
    should_consume_outside_press, to_hsla,
};
use gpui_duckx_theme::{Color, Density, Elevation, FrameTier, Theme, layout};

pub type MenuSelectCallback = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;
pub type SubmenuChangeCallback = Rc<dyn Fn(Option<SharedString>, &mut Window, &mut App)>;
pub type MenuDismissCallback = Rc<dyn Fn(&mut Window, &mut App)>;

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

    pub fn with_icon(mut self, name: impl Into<SharedString>) -> Self {
        if let Self::Action { icon, .. } = &mut self {
            *icon = Some(name.into());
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

    /// Standard object right-click menu including the redesigned `Connect Output…` flow and submenus.
    pub fn sample_object_menu() -> Self {
        Self::new(vec![
            ContextMenuItem::action("connect_output", "Connect Output…")
                .with_icon("plug-connected")
                .with_shortcut("K"),
            ContextMenuItem::action("duplicate", "Duplicate")
                .with_icon("copy")
                .with_shortcut("Ctrl+D"),
            ContextMenuItem::action("copy_style", "Copy Style")
                .with_icon("palette")
                .with_shortcut("Ctrl+Alt+C"),
            ContextMenuItem::action("paste_style", "Paste Style")
                .with_icon("clipboard")
                .with_shortcut("Ctrl+Alt+V")
                .disabled(true),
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
            ContextMenuItem::action("lock", "Lock Position")
                .with_icon("lock")
                .disabled(true),
            ContextMenuItem::Separator,
            ContextMenuItem::action("delete", "Delete")
                .with_icon("trash")
                .with_shortcut("Del")
                .danger(true),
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
    fn render_panel(
        id_prefix: &str,
        items: Vec<ContextMenuItem>,
        width: gpui::Pixels,
        submenu_width: gpui::Pixels,
        submenu_on_left: bool,
        frame_tier: FrameTier,
        open_submenu: Option<&SharedString>,
        on_select: &Option<MenuSelectCallback>,
        on_submenu_change: &Option<SubmenuChangeCallback>,
        sub_bounds_cell: &Rc<Cell<Option<Bounds<Pixels>>>>,
        theme: &Theme,
        density: Density,
    ) -> AnyElement {
        let sizes = density.sizes();
        let small_r = px(theme.frame.radius(FrameTier::Small));
        let hover_bg = to_hsla(theme.button_hover_bg());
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
                let ContextMenuItem::Action {
                    id,
                    label,
                    icon,
                    color_swatch,
                    shortcut,
                    submenu,
                    disabled,
                    danger,
                } = item
                else {
                    continue;
                };

                let has_submenu = !submenu.is_empty();
                let is_sub_open = has_submenu && open_submenu.is_some_and(|open| open == &id);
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
                                } else if is_sub_open {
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
                    .when(is_sub_open, |d| d.bg(hover_bg))
                    .when(disabled, |d| d.opacity(0.42))
                    .when(!disabled, |d| {
                        let bg = if danger { danger_hover } else { hover_bg };
                        let mut d = d.cursor_pointer().hover(move |s| s.bg(bg));
                        if danger {
                            d = d
                                .group(row_group.clone())
                                .active(move |s| s.bg(danger_active));
                        }

                        if let Some(sub_f) = sub_cb.clone() {
                            let id_hover = id.clone();
                            let was_open = open_submenu.is_some();
                            let already_this = is_sub_open;
                            d = d.on_mouse_move(move |_, w, cx| {
                                if has_submenu {
                                    if !already_this {
                                        sub_f(Some(id_hover.clone()), w, cx);
                                    }
                                } else if was_open {
                                    sub_f(None, w, cx);
                                }
                            });
                        }

                        if has_submenu {
                            if let Some(sub_f) = sub_cb {
                                let id_click = id.clone();
                                d = d.on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                    cx.stop_propagation();
                                    let next = if is_sub_open {
                                        None
                                    } else {
                                        Some(id_click.clone())
                                    };
                                    sub_f(next, w, cx);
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
                            .color(if is_sub_open {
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

                if is_sub_open {
                    let flyout_prefix = format!("{id_prefix}-sub-{id}");
                    let flyout_panel = Self::render_panel(
                        &flyout_prefix,
                        submenu,
                        submenu_width,
                        submenu_width,
                        submenu_on_left,
                        frame_tier,
                        None,
                        on_select,
                        on_submenu_change,
                        sub_bounds_cell,
                        theme,
                        density,
                    );
                    let writer = sub_bounds_cell.clone();
                    let tracker = canvas(
                        |bounds, _, _| bounds,
                        move |bounds, _, _, _| writer.set(Some(bounds)),
                    )
                    .size_full();

                    let (flyout_left, flyout_top) = Self::flyout_offsets(
                        width,
                        submenu_width,
                        submenu_on_left,
                        frame_tier,
                        theme,
                    );

                    let wrapper = div().relative().w_full().child(row).child(
                        deferred(
                            div()
                                .absolute()
                                .left(flyout_left)
                                .top(flyout_top)
                                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                                .child(
                                    div()
                                        .relative()
                                        .child(div().absolute().inset_0().child(tracker))
                                        .child(flyout_panel),
                                ),
                        )
                        .with_priority(4),
                    );
                    group = group.child(wrapper);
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
        let sub_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
        let panel = Self::render_panel(
            "ctx",
            self.items,
            self.width,
            self.submenu_width.unwrap_or(self.width),
            self.submenu_on_left,
            self.frame_tier,
            self.open_submenu.as_ref(),
            &self.on_select,
            &self.on_submenu_change,
            &sub_bounds,
            &theme,
            density,
        );

        let had_sub = self.open_submenu.is_some();
        let on_sub = self.on_submenu_change;
        let on_dismiss = self.on_dismiss;
        let sub_bounds_check = sub_bounds;

        div()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(move |ev, window, cx| {
                if ev.button != MouseButton::Left {
                    return;
                }
                // Flyout lives in a deferred layer outside the main panel's hitbox;
                // ignore clicks that land inside the open flyout so its rows still fire.
                if sub_bounds_check
                    .get()
                    .is_some_and(|b| b.contains(&ev.position))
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
            .child(panel)
    }
}

#[cfg(test)]
mod tests {
    use gpui::px;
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
}
