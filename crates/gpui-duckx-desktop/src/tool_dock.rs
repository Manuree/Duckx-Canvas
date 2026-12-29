//! Left vertical Floating Island tool dock (DESIGN.md §2, §9.2).
//!
//! Structure: Large Frame (`52px` wide on Desktop = `2 × (8 + 1) + 34`)
//! → zero-padding group columns (`Medium` gap) → `Medium`-radius `34px` (`Large` button size) toolbar buttons.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, IntoElement, MouseButton, ParentElement, Pixels, RenderOnce, ScrollHandle, SharedString,
    Styled, Window, div, img, point, px,
};
use gpui_duckx_primitives::{
    Button, Column, Divider, Frame, PopoverPlacement, ScrollEdgeFade, ScrollEdgeOpacity, Submenu,
    SubmenuAction, SubmenuItem, SurfaceKind, resolve_theme,
};
use gpui_duckx_theme::{Density, FrameTier, Theme, layout};

#[derive(Clone, Debug)]
pub struct ToolItem {
    pub id: SharedString,
    pub label: SharedString,
    pub icon: SharedString,
    pub shortcut: Option<SharedString>,
    pub disabled: bool,
    pub submenu: Vec<SubmenuItem>,
    pub submenu_width: Option<Pixels>,
    pub submenu_max_height: Option<Pixels>,
    pub submenu_empty_text: Option<SharedString>,
    pub reflect_active_child_icon: bool,
    pub select_on_submenu_open: bool,
    pub submenu_dismiss_on_outside_click: bool,
    pub submenu_consume_outside_press: bool,
}

impl ToolItem {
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
            submenu: Vec::new(),
            submenu_width: None,
            submenu_max_height: None,
            submenu_empty_text: None,
            reflect_active_child_icon: true,
            select_on_submenu_open: false,
            submenu_dismiss_on_outside_click: true,
            submenu_consume_outside_press: true,
        }
    }

    pub fn shortcut(mut self, key: impl Into<SharedString>) -> Self {
        self.shortcut = Some(key.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Attaches flyout submenu items to this tool dock button.
    pub fn submenu(mut self, items: Vec<SubmenuItem>) -> Self {
        self.submenu = items;
        self
    }

    pub fn submenu_width(mut self, width: Pixels) -> Self {
        self.submenu_width = Some(width);
        self
    }

    pub fn submenu_max_height(mut self, height: Pixels) -> Self {
        self.submenu_max_height = Some(height);
        self
    }

    pub fn submenu_empty_text(mut self, text: impl Into<SharedString>) -> Self {
        self.submenu_empty_text = Some(text.into());
        self
    }

    /// Controls whether activating a submenu child replaces this trigger button's icon (`true` by default).
    pub fn reflect_active_child_icon(mut self, reflect: bool) -> Self {
        self.reflect_active_child_icon = reflect;
        self
    }

    /// Controls whether opening the submenu also triggers `on_select` with this item's own id
    /// (and switches back to `"select"` when toggled closed by re-clicking the trigger).
    pub fn select_on_submenu_open(mut self, select: bool) -> Self {
        self.select_on_submenu_open = select;
        self
    }

    /// Controls whether clicking outside closes the attached submenu popover (`true` by default).
    pub fn submenu_dismiss_on_outside_click(mut self, dismiss: bool) -> Self {
        self.submenu_dismiss_on_outside_click = dismiss;
        self
    }

    /// Controls whether an outside mouse-down is consumed when dismissing the attached submenu (`true` by default).
    pub fn submenu_consume_outside_press(mut self, consume: bool) -> Self {
        self.submenu_consume_outside_press = consume;
        self
    }

    pub fn has_submenu(&self) -> bool {
        !self.submenu.is_empty() || self.submenu_empty_text.is_some()
    }

    pub fn active_submenu_action(&self, active_tool: &str) -> Option<&SubmenuAction> {
        self.submenu
            .iter()
            .filter_map(SubmenuItem::as_action)
            .find(|action| action.id.as_ref() == active_tool)
    }

    pub fn resolved_icon(&self, active_tool: &str) -> SharedString {
        if self.reflect_active_child_icon
            && let Some(icon) = self
                .active_submenu_action(active_tool)
                .and_then(|action| action.icon.clone())
        {
            return icon;
        }
        self.icon.clone()
    }

    pub fn is_selected(
        &self,
        active_tool: &str,
        also_active: &[SharedString],
        open_submenu: Option<&str>,
    ) -> bool {
        self.id.as_ref() == active_tool
            || also_active.iter().any(|id| id.as_ref() == self.id.as_ref())
            || open_submenu == Some(self.id.as_ref())
            || self.active_submenu_action(active_tool).is_some()
    }
}

#[derive(Clone, Debug)]
pub struct ToolGroup {
    pub id: SharedString,
    pub items: Vec<ToolItem>,
}

impl ToolGroup {
    pub fn new(id: impl Into<SharedString>, items: Vec<ToolItem>) -> Self {
        Self {
            id: id.into(),
            items,
        }
    }
}

type ToolSelectCallback = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;
type ToolSubmenuCallback = Rc<dyn Fn(Option<SharedString>, &mut Window, &mut App)>;

/// Vertical floating tool dock with header, scrollable tool groups, and footer.
#[derive(IntoElement)]
pub struct ToolDock {
    id: SharedString,
    header: Vec<ToolItem>,
    groups: Vec<ToolGroup>,
    footer: Vec<ToolItem>,
    active_tool: SharedString,
    also_active: Vec<SharedString>,
    controlled_open_submenu: Option<Option<SharedString>>,
    brand_mark: bool,
    fill_height: bool,
    max_height: Option<Pixels>,
    on_select: Option<ToolSelectCallback>,
    on_open_submenu_change: Option<ToolSubmenuCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl ToolDock {
    pub fn new(active_tool: impl Into<SharedString>) -> Self {
        Self {
            id: "tool-dock".into(),
            header: Vec::new(),
            groups: Vec::new(),
            footer: Vec::new(),
            active_tool: active_tool.into(),
            also_active: Vec::new(),
            controlled_open_submenu: None,
            brand_mark: false,
            fill_height: false,
            max_height: None,
            on_select: None,
            on_open_submenu_change: None,
            theme: None,
            density: None,
        }
    }

    pub fn id(mut self, id: impl Into<SharedString>) -> Self {
        self.id = id.into();
        self
    }

    pub fn header_items(mut self, items: Vec<ToolItem>) -> Self {
        self.header = items;
        self
    }

    pub fn groups(mut self, groups: Vec<ToolGroup>) -> Self {
        self.groups = groups;
        self
    }

    pub fn footer_items(mut self, items: Vec<ToolItem>) -> Self {
        self.footer = items;
        self
    }

    pub fn max_height(mut self, h: Pixels) -> Self {
        self.max_height = Some(h);
        self
    }

    /// Stretch the dock to its parent's height. Header and footer stay put; tools scroll.
    pub fn fill_height(mut self) -> Self {
        self.fill_height = true;
        self
    }

    /// Extra selected ids, such as the settings footer while its panel is open.
    pub fn also_active(mut self, id: impl Into<SharedString>) -> Self {
        self.also_active.push(id.into());
        self
    }

    /// Controls which tool item's flyout submenu is open. When omitted, `ToolDock` manages submenu state internally.
    pub fn open_submenu(mut self, id: Option<SharedString>) -> Self {
        self.controlled_open_submenu = Some(id);
        self
    }

    pub fn on_open_submenu_change(
        mut self,
        cb: impl Fn(Option<SharedString>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_submenu_change = Some(Rc::new(cb));
        self
    }

    fn brand_mark(mut self) -> Self {
        self.brand_mark = true;
        self
    }

    pub fn on_select(mut self, cb: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> Self {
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

    /// Attaches bookmark jump-list items to the `"bookmark"` tool dock button.
    pub fn bookmark_items(mut self, items: Vec<SubmenuItem>) -> Self {
        let mut items_opt = Some(items);
        let all_items = self
            .header
            .iter_mut()
            .chain(self.groups.iter_mut().flat_map(|g| g.items.iter_mut()))
            .chain(self.footer.iter_mut());
        for item in all_items {
            if item.id.as_ref() == "bookmark"
                && let Some(bm_items) = items_opt.take()
            {
                *item = std::mem::replace(item, ToolItem::new("", "", ""))
                    .submenu(bm_items)
                    .submenu_width(px(280.0))
                    .submenu_max_height(px(280.0))
                    .submenu_empty_text("No bookmarks")
                    .reflect_active_child_icon(false)
                    .select_on_submenu_open(true)
                    .submenu_dismiss_on_outside_click(false)
                    .submenu_consume_outside_press(false);
                break;
            }
        }
        self
    }

    fn shapes_tool_item() -> ToolItem {
        ToolItem::new("shapes", "Shapes", "circle-square").submenu(vec![
            SubmenuItem::action("rect", "Rectangle")
                .icon("square")
                .shortcut("R"),
            SubmenuItem::action("ellipse", "Ellipse")
                .icon("circle")
                .shortcut("E"),
            SubmenuItem::action("polygon", "Polygon")
                .icon("hexagon")
                .shortcut("H"),
        ])
    }

    fn lines_tool_item() -> ToolItem {
        ToolItem::new("lines", "Line", "minus").submenu(vec![
            SubmenuItem::action("line", "Line")
                .icon("minus")
                .shortcut("L"),
            SubmenuItem::action("arrow", "Arrow").icon("arrow-right"),
        ])
    }

    fn document_tool_item() -> ToolItem {
        ToolItem::new("document", "Document", "file-text").submenu(vec![
            SubmenuItem::action("code", "Code")
                .icon("code")
                .shortcut("C"),
            SubmenuItem::action("markdown", "Markdown")
                .icon("markdown")
                .shortcut("M"),
        ])
    }

    fn utility_tool_item() -> ToolItem {
        ToolItem::new("utility", "Utility", "tools").submenu(vec![
            SubmenuItem::action("frame", "Container").icon("package"),
            SubmenuItem::action("todo", "Todo List").icon("list-check"),
            SubmenuItem::action("color_palette", "Color Palette").icon("palette"),
            SubmenuItem::action("scheduled_tasks", "Scheduled Tasks").icon("calendar"),
            SubmenuItem::action("ascii", "Ascii Artboard").icon("grid-dots"),
            SubmenuItem::action("comic_grid", "Comic Grid").icon("layout-collage"),
            SubmenuItem::action("copy_files", "Copy Files").icon("files"),
            SubmenuItem::action("table", "Table").icon("table"),
        ])
    }

    /// Full-height tool column matching the legacy sidebar: mark, tools, settings.
    pub fn sidebar(active_tool: impl Into<SharedString>) -> Self {
        Self::new(active_tool)
            .id("tool-dock-sidebar")
            .brand_mark()
            .groups(vec![ToolGroup::new(
                "tools",
                vec![
                    ToolItem::new("select", "Select", "pointer").shortcut("V"),
                    ToolItem::new("image", "Image", "photo").shortcut("I"),
                    ToolItem::new("text", "Text", "letter-t").shortcut("T"),
                    Self::shapes_tool_item(),
                    ToolItem::new("path", "Path", "vector-bezier").shortcut("P"),
                    ToolItem::new("draw", "Draw", "pencil").shortcut("N"),
                    Self::lines_tool_item(),
                    Self::document_tool_item(),
                    ToolItem::new("node", "Node", "hierarchy").shortcut("O"),
                    ToolItem::new("flow", "Flow", "sitemap"),
                    ToolItem::new("bookmark", "Bookmark", "bookmark").shortcut("B"),
                    Self::utility_tool_item(),
                    ToolItem::new("search", "Search Objects", "search").shortcut("Shift+A"),
                ],
            )])
            .footer_items(vec![ToolItem::new("settings", "Settings", "settings")])
    }

    /// Tools the desktop canvas vertical slice can dispatch (select, rectangle, image).
    pub fn canvas_editor(active_tool: impl Into<SharedString>) -> Self {
        Self::new(active_tool)
            .id("tool-dock-canvas")
            .header_items(vec![
                ToolItem::new("select", "Select", "pointer").shortcut("V"),
            ])
            .groups(vec![ToolGroup::new(
                "create",
                vec![
                    ToolItem::new("rect", "Rectangle", "square").shortcut("R"),
                    ToolItem::new("image", "Image", "photo").shortcut("I"),
                ],
            )])
    }

    /// Standard Duckx Canvas desktop tool dock preset (README.md §10 shortcuts).
    pub fn standard(active_tool: impl Into<SharedString>) -> Self {
        Self::new(active_tool)
            .id("tool-dock-standard")
            .header_items(vec![
                ToolItem::new("select", "Select", "pointer").shortcut("V"),
            ])
            .groups(vec![
                ToolGroup::new(
                    "content",
                    vec![
                        ToolItem::new("image", "Image", "photo").shortcut("I"),
                        ToolItem::new("text", "Text", "typography").shortcut("T"),
                        ToolItem::new("code", "Code Block", "code").shortcut("C"),
                        ToolItem::new("markdown", "Markdown", "markdown").shortcut("M"),
                        ToolItem::new("bookmark", "Bookmark", "bookmark").shortcut("B"),
                    ],
                ),
                ToolGroup::new(
                    "shapes",
                    vec![
                        Self::shapes_tool_item(),
                        Self::lines_tool_item(),
                        ToolItem::new("path", "Bezier Path", "vector").shortcut("P"),
                        ToolItem::new("draw", "Draw / Ink", "pencil").shortcut("N"),
                    ],
                ),
                ToolGroup::new(
                    "utilities",
                    vec![
                        ToolItem::new("frame", "Container", "package"),
                        ToolItem::new("todo", "Todo List", "list-check"),
                        ToolItem::new("ascii", "ASCII Artboard", "terminal-2"),
                    ],
                ),
            ])
            .footer_items(vec![
                ToolItem::new("assets", "Assets Panel", "apps"),
                ToolItem::new("settings", "Settings", "settings"),
            ])
    }

    #[allow(clippy::too_many_arguments)]
    fn render_group(
        dock_id: &SharedString,
        group_id: &str,
        items: Vec<ToolItem>,
        active: &SharedString,
        also_active: &[SharedString],
        open_submenu: &Option<SharedString>,
        on_select: &Option<ToolSelectCallback>,
        set_open_submenu: &ToolSubmenuCallback,
        theme: &Theme,
        density: Density,
        edge_opacity: Option<(ScrollEdgeOpacity, &mut f32)>,
    ) -> Column {
        let mut col = Column::new()
            .gap_medium()
            .align_center()
            .theme(theme.clone())
            .density(density);

        let item_h = density.sizes().icon_button;
        let item_gap = theme.frame.gap(FrameTier::Medium);
        let item_count = items.len();
        let mut edge_opacity = edge_opacity;

        for (item_ix, item) in items.into_iter().enumerate() {
            let item_op = if let Some((eo, y)) = edge_opacity.as_mut() {
                let op = eo.content_span_opacity(**y, **y + item_h);
                **y += item_h + if item_ix + 1 < item_count { item_gap } else { 0.0 };
                op
            } else {
                1.0
            };
            let has_submenu = item.has_submenu();
            let is_sub_open = has_submenu && open_submenu.as_deref() == Some(item.id.as_ref());
            let selected = item.is_selected(active.as_ref(), also_active, open_submenu.as_deref());
            let icon = item.resolved_icon(active.as_ref());
            let btn_id = SharedString::from(format!("{dock_id}-{group_id}-{}", item.id));

            let mut btn = Button::toolbar_icon(icon)
                .id(btn_id)
                .frame_tier(FrameTier::Medium)
                .selected(selected)
                .disabled(item.disabled)
                .theme(theme.clone())
                .density(density);
            if !is_sub_open {
                btn = btn.tooltip(item.label.clone());
                if let Some(ref sc) = item.shortcut {
                    btn = btn.tooltip_shortcut(sc.clone());
                }
            }

            if has_submenu {
                let item_id = item.id.clone();
                let set_sub = set_open_submenu.clone();
                let select_cb = on_select.clone();
                let select_on_open = item.select_on_submenu_open;
                btn = btn.on_click(move |w, cx| {
                    let next = if is_sub_open {
                        None
                    } else {
                        Some(item_id.clone())
                    };
                    set_sub(next.clone(), w, cx);
                    if select_on_open && let Some(ref f) = select_cb {
                        let target = if next.is_some() {
                            item_id.clone()
                        } else {
                            SharedString::from("select")
                        };
                        f(target, w, cx);
                    }
                });

                let trigger: gpui::AnyElement = if item_op < 0.999 {
                    div().opacity(item_op).child(btn).into_any_element()
                } else {
                    btn.into_any_element()
                };

                let mut submenu = Submenu::new(
                    SharedString::from(format!("{dock_id}-{group_id}-{}-submenu", item.id)),
                    item.submenu,
                )
                .trigger(trigger)
                .open(is_sub_open)
                .active_id(Some(active.clone()))
                .placement(PopoverPlacement::RightTop)
                .gap(px(theme.frame.large.padding + 1.0 + layout::CHROME_GAP))
                .offset(point(px(0.0), px(-(theme.frame.medium.padding + 1.0))))
                .dismiss_on_outside_click(item.submenu_dismiss_on_outside_click)
                .consume_outside_press(item.submenu_consume_outside_press)
                .theme(theme.clone())
                .density(density);

                if let Some(w) = item.submenu_width {
                    submenu = submenu.width(w);
                }
                if let Some(mh) = item.submenu_max_height {
                    submenu = submenu.max_height(mh);
                }
                if let Some(empty) = item.submenu_empty_text {
                    submenu = submenu.empty_text(empty);
                }
                if let Some(f) = on_select {
                    let cb = f.clone();
                    submenu = submenu.on_select(move |id, w, cx| cb(id, w, cx));
                }
                let set_sub = set_open_submenu.clone();
                submenu = submenu.on_close(move |w, cx| set_sub(None, w, cx));

                col = col.child(submenu);
            } else {
                let id_for_cb = item.id.clone();
                let cb = on_select.clone();
                let set_sub = set_open_submenu.clone();
                btn = btn.on_click(move |w, cx| {
                    set_sub(None, w, cx);
                    if let Some(ref f) = cb {
                        f(id_for_cb.clone(), w, cx);
                    }
                });
                if item_op < 0.999 {
                    col = col.child(div().opacity(item_op).child(btn));
                } else {
                    col = col.child(btn);
                }
            }
        }
        col
    }
}

impl RenderOnce for ToolDock {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = density.sizes();
        let width = layout::tool_dock_width(theme.frame.large.padding, sizes.icon_button);

        let state_key: SharedString = format!("{}-submenu-state", self.id).into();
        let internal_state = window.use_keyed_state(state_key, cx, |_, _| None::<SharedString>);
        let is_controlled = self.controlled_open_submenu.is_some();
        let open_submenu = self
            .controlled_open_submenu
            .clone()
            .unwrap_or_else(|| internal_state.read(cx).clone());

        let internal_for_cb = internal_state.clone();
        let user_sub_cb = self.on_open_submenu_change.clone();
        let set_open_submenu: ToolSubmenuCallback = Rc::new(move |next, window, cx| {
            if !is_controlled {
                internal_for_cb.update(cx, |state, cx| {
                    *state = next.clone();
                    cx.notify();
                });
            }
            if let Some(ref cb) = user_sub_cb {
                cb(next, window, cx);
            }
        });

        let mut dock = Frame::dock()
            .width(px(width))
            .align_center()
            .theme(theme.clone())
            .density(density);
        if self.fill_height {
            dock = dock.fill_height();
        }

        if self.brand_mark {
            let mark = px(sizes.icon_button);
            let logo = if theme.appearance.is_dark() {
                "assets/icons/duckx/duckx_icon_64_w.png"
            } else {
                "assets/icons/duckx/duckx_icon_64_b.png"
            };
            dock = dock.child(
                img(logo)
                    .w(mark)
                    .h(mark)
                    .flex_shrink_0()
                    .rounded(px(theme.frame.radius(FrameTier::Medium))),
            );
            if !self.header.is_empty() || !self.groups.is_empty() || !self.footer.is_empty() {
                dock = dock.child(Divider::horizontal().theme(theme.clone()));
            }
        }

        if !self.header.is_empty() {
            dock = dock.child(Self::render_group(
                &self.id,
                "hdr",
                self.header,
                &self.active_tool,
                &self.also_active,
                &open_submenu,
                &self.on_select,
                &set_open_submenu,
                &theme,
                density,
                None,
            ));
            if !self.groups.is_empty() || !self.footer.is_empty() {
                dock = dock.child(Divider::horizontal().theme(theme.clone()));
            }
        }

        if !self.groups.is_empty() {
            let scrollable = self.fill_height || self.max_height.is_some();
            let scroll_handle = if scrollable {
                let scroll_key: SharedString = format!("{}-scroll-handle", self.id).into();
                let scroll_state =
                    window.use_keyed_state(scroll_key, cx, |_, _| ScrollHandle::new());
                Some(scroll_state.read(cx).clone())
            } else {
                None
            };

            let mut tools_col = div()
                .id(SharedString::from(format!("{}-scroll", self.id)))
                .flex()
                .flex_col()
                .items_center()
                .w_full()
                .gap(px(theme.frame.gap(FrameTier::Large)))
                .when(self.fill_height, |d| {
                    d.flex_1().min_h(px(0.0)).overflow_y_scroll()
                })
                .when_some(self.max_height, |d, mh| d.max_h(mh).overflow_y_scroll())
                .when_some(scroll_handle.as_ref(), |d, handle| {
                    d.track_scroll(handle).on_scroll(|_, window, cx| {
                        cx.stop_propagation();
                        window.refresh();
                    })
                });

            let last_ix = self.groups.len().saturating_sub(1);
            let edge_opacity = scroll_handle
                .as_ref()
                .map(|h| ScrollEdgeOpacity::vertical(h, &theme, SurfaceKind::Panel));
            let mut cursor_y = 0.0f32;
            let group_gap = theme.frame.gap(FrameTier::Large);
            for (ix, grp) in self.groups.into_iter().enumerate() {
                let grp_id = grp.id.clone();
                let group_edge = edge_opacity.map(|eo| (eo, &mut cursor_y));
                tools_col = tools_col.child(Self::render_group(
                    &self.id,
                    grp_id.as_ref(),
                    grp.items,
                    &self.active_tool,
                    &self.also_active,
                    &open_submenu,
                    &self.on_select,
                    &set_open_submenu,
                    &theme,
                    density,
                    group_edge,
                ));
                if ix < last_ix {
                    cursor_y += group_gap;
                    let div_op = edge_opacity
                        .map(|eo| eo.content_span_opacity(cursor_y, cursor_y + 1.0))
                        .unwrap_or(1.0);
                    let sep = Divider::horizontal().theme(theme.clone());
                    if div_op < 0.999 {
                        tools_col = tools_col.child(div().w_full().opacity(div_op).child(sep));
                    } else {
                        tools_col = tools_col.child(sep);
                    }
                    cursor_y += 1.0 + group_gap;
                }
            }

            if let Some(handle) = scroll_handle {
                let mut scroll_wrap = div()
                    .relative()
                    .w_full()
                    .when(self.fill_height, |d| {
                        d.flex().flex_col().flex_1().min_h(px(0.0))
                    })
                    .child(tools_col)
                    .child(
                        ScrollEdgeFade::vertical(&handle)
                            .surface(SurfaceKind::Panel)
                            .frame_tier(FrameTier::Medium)
                            .theme(theme.clone())
                            .density(density),
                    );
                if self.fill_height {
                    scroll_wrap = scroll_wrap.flex_1().min_h(px(0.0));
                }
                dock = dock.child(scroll_wrap);
            } else {
                dock = dock.child(tools_col);
            }
        }

        if !self.footer.is_empty() {
            dock = dock.child(Divider::horizontal().theme(theme.clone()));
            dock = dock.child(Self::render_group(
                &self.id,
                "ftr",
                self.footer,
                &self.active_tool,
                &self.also_active,
                &open_submenu,
                &self.on_select,
                &set_open_submenu,
                &theme,
                density,
                None,
            ));
        }

        let mut shell = div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if self.fill_height {
            shell = shell.h_full();
        }
        shell.child(dock)
    }
}

#[cfg(test)]
mod tests {
    use gpui_duckx_primitives::SubmenuItem;

    use super::{ToolDock, ToolItem};

    #[test]
    fn sidebar_and_standard_combine_shapes_and_lines_into_submenus() {
        for dock in [ToolDock::sidebar("select"), ToolDock::standard("select")] {
            let all_items: Vec<&ToolItem> = dock.groups.iter().flat_map(|g| &g.items).collect();
            assert!(
                all_items.iter().all(|item| {
                    !matches!(
                        item.id.as_ref(),
                        "rect" | "ellipse" | "polygon" | "line" | "arrow"
                    )
                }),
                "shapes and lines should be tucked inside submenus, not separate top-level dock items"
            );

            let shapes = all_items
                .iter()
                .copied()
                .find(|item| item.id.as_ref() == "shapes")
                .expect("shapes dock item missing");
            assert_eq!(shapes.icon.as_ref(), "circle-square");
            assert!(shapes.has_submenu());

            let shape_ids: Vec<&str> = shapes
                .submenu
                .iter()
                .filter_map(SubmenuItem::as_action)
                .map(|a| a.id.as_ref())
                .collect();
            assert_eq!(shape_ids, vec!["rect", "ellipse", "polygon"]);

            let lines = all_items
                .iter()
                .copied()
                .find(|item| item.id.as_ref() == "lines")
                .expect("lines dock item missing");
            assert_eq!(lines.icon.as_ref(), "minus");
            assert!(lines.has_submenu());

            let line_ids: Vec<&str> = lines
                .submenu
                .iter()
                .filter_map(SubmenuItem::as_action)
                .map(|a| a.id.as_ref())
                .collect();
            assert_eq!(line_ids, vec!["line", "arrow"]);
        }
    }

    #[test]
    fn shapes_and_lines_items_reflect_active_child_icon_and_selection_state() {
        let shapes = ToolDock::shapes_tool_item();
        assert_eq!(shapes.resolved_icon("select").as_ref(), "circle-square");
        assert_eq!(shapes.resolved_icon("rect").as_ref(), "square");
        assert_eq!(shapes.resolved_icon("ellipse").as_ref(), "circle");
        assert_eq!(shapes.resolved_icon("polygon").as_ref(), "hexagon");

        assert!(!shapes.is_selected("select", &[], None));
        assert!(shapes.is_selected("select", &[], Some("shapes")));
        assert!(shapes.is_selected("rect", &[], None));
        assert!(shapes.is_selected("ellipse", &[], None));
        assert!(shapes.is_selected("polygon", &[], None));

        let static_icon_shapes = ToolDock::shapes_tool_item().reflect_active_child_icon(false);
        assert_eq!(
            static_icon_shapes.resolved_icon("rect").as_ref(),
            "circle-square"
        );

        let lines = ToolDock::lines_tool_item();
        assert_eq!(lines.resolved_icon("select").as_ref(), "minus");
        assert_eq!(lines.resolved_icon("line").as_ref(), "minus");
        assert_eq!(lines.resolved_icon("arrow").as_ref(), "arrow-right");

        assert!(!lines.is_selected("select", &[], None));
        assert!(lines.is_selected("select", &[], Some("lines")));
        assert!(lines.is_selected("line", &[], None));
        assert!(lines.is_selected("arrow", &[], None));

        let docs = ToolDock::document_tool_item();
        assert_eq!(docs.resolved_icon("select").as_ref(), "file-text");
        assert_eq!(docs.resolved_icon("code").as_ref(), "code");
        assert_eq!(docs.resolved_icon("markdown").as_ref(), "markdown");
        assert!(!docs.is_selected("select", &[], None));
        assert!(docs.is_selected("select", &[], Some("document")));
        assert!(docs.is_selected("code", &[], None));
        assert!(docs.is_selected("markdown", &[], None));

        let utility = ToolDock::utility_tool_item();
        let utility_ids: Vec<&str> = utility
            .submenu
            .iter()
            .filter_map(SubmenuItem::as_action)
            .map(|a| a.id.as_ref())
            .collect();
        assert_eq!(
            utility_ids,
            vec![
                "frame",
                "todo",
                "scheduled_tasks",
                "ascii",
                "comic_grid",
                "copy_files",
                "table",
            ]
        );
        assert_eq!(utility.resolved_icon("select").as_ref(), "tools");
        assert_eq!(utility.resolved_icon("todo").as_ref(), "list-check");
        assert!(!utility.is_selected("select", &[], None));
        assert!(utility.is_selected("select", &[], Some("utility")));
        assert!(utility.is_selected("todo", &[], None));

        let sidebar = ToolDock::sidebar("select");
        let items: Vec<&ToolItem> = sidebar.groups.iter().flat_map(|g| &g.items).collect();
        let flow = items
            .iter()
            .copied()
            .find(|item| item.id.as_ref() == "flow")
            .expect("flow item missing");
        assert_eq!(flow.icon.as_ref(), "sitemap");
        let utility_idx = items
            .iter()
            .position(|item| item.id.as_ref() == "utility")
            .expect("utility item missing");
        let search = items.get(utility_idx + 1).expect("search item missing");
        assert_eq!(search.id.as_ref(), "search");
        assert_eq!(search.icon.as_ref(), "search");
        assert_eq!(search.shortcut.as_deref(), Some("Shift+A"));
    }
}
