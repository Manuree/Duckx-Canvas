//! Left vertical Floating Island tool dock (DESIGN.md §2, §9.2).
//!
//! Structure: Large Frame (`58px` wide on Desktop = `2 × (8 + 4) + 34`)
//! → Medium tool groups → Small `34px` (`Large`) toolbar buttons.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, IntoElement, MouseButton, ParentElement, RenderOnce, SharedString, Styled, Window, div,
    img, px,
};
use gpui_duckx_primitives::{Button, Divider, Frame, resolve_theme};
use gpui_duckx_theme::{Density, FrameTier, Theme, layout};

#[derive(Clone, Debug)]
pub struct ToolItem {
    pub id: SharedString,
    pub label: SharedString,
    pub icon: SharedString,
    pub shortcut: Option<SharedString>,
    pub disabled: bool,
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

/// Vertical floating tool dock with header, scrollable tool groups, and footer.
#[derive(IntoElement)]
pub struct ToolDock {
    header: Vec<ToolItem>,
    groups: Vec<ToolGroup>,
    footer: Vec<ToolItem>,
    active_tool: SharedString,
    also_active: Vec<SharedString>,
    brand_mark: bool,
    fill_height: bool,
    max_height: Option<gpui::Pixels>,
    on_select: Option<ToolSelectCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl ToolDock {
    pub fn new(active_tool: impl Into<SharedString>) -> Self {
        Self {
            header: Vec::new(),
            groups: Vec::new(),
            footer: Vec::new(),
            active_tool: active_tool.into(),
            also_active: Vec::new(),
            brand_mark: false,
            fill_height: false,
            max_height: None,
            on_select: None,
            theme: None,
            density: None,
        }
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

    pub fn max_height(mut self, h: gpui::Pixels) -> Self {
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

    /// Full-height tool column matching the legacy sidebar: mark, tools, settings.
    pub fn sidebar(active_tool: impl Into<SharedString>) -> Self {
        Self::new(active_tool)
            .brand_mark()
            .groups(vec![ToolGroup::new(
                "tools",
                vec![
                    ToolItem::new("select", "Select", "pointer").shortcut("V"),
                    ToolItem::new("image", "Image", "photo").shortcut("I"),
                    ToolItem::new("text", "Text", "letter-t").shortcut("T"),
                    ToolItem::new("rect", "Rectangle", "square").shortcut("R"),
                    ToolItem::new("ellipse", "Ellipse", "circle").shortcut("E"),
                    ToolItem::new("polygon", "Polygon", "hexagon").shortcut("H"),
                    ToolItem::new("path", "Path", "vector-bezier").shortcut("P"),
                    ToolItem::new("draw", "Draw", "pencil").shortcut("N"),
                    ToolItem::new("line", "Line", "minus").shortcut("L"),
                    ToolItem::new("arrow", "Arrow", "arrow-right").shortcut("A"),
                    ToolItem::new("document", "Document", "file-text"),
                    ToolItem::new("node", "Node", "hierarchy").shortcut("O"),
                    ToolItem::new("link", "Link", "link"),
                    ToolItem::new("bookmark", "Bookmark", "bookmark").shortcut("B"),
                    ToolItem::new("utility", "Utility", "tools"),
                ],
            )])
            .footer_items(vec![ToolItem::new("settings", "Settings", "settings")])
    }

    /// Tools the desktop canvas vertical slice can dispatch (select, rectangle, image).
    pub fn canvas_editor(active_tool: impl Into<SharedString>) -> Self {
        Self::new(active_tool)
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
                        ToolItem::new("rect", "Rectangle", "square").shortcut("R"),
                        ToolItem::new("ellipse", "Ellipse", "circle").shortcut("E"),
                        ToolItem::new("polygon", "Polygon", "polygon").shortcut("H"),
                        ToolItem::new("line", "Line / Arrow", "arrow-up-right").shortcut("L"),
                        ToolItem::new("path", "Bezier Path", "vector").shortcut("P"),
                        ToolItem::new("draw", "Draw / Ink", "pencil").shortcut("N"),
                    ],
                ),
                ToolGroup::new(
                    "utilities",
                    vec![
                        ToolItem::new("frame", "Frame", "frame"),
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

    fn render_group(
        group_id: &str,
        items: Vec<ToolItem>,
        active: &SharedString,
        also_active: &[SharedString],
        on_select: &Option<ToolSelectCallback>,
        theme: &Theme,
        density: Density,
    ) -> Frame {
        let mut frame = Frame::medium()
            .transparent()
            .theme(theme.clone())
            .density(density);

        for item in items {
            let selected = &item.id == active || also_active.iter().any(|id| id == &item.id);
            let id_for_cb = item.id.clone();
            let cb = on_select.clone();
            let mut btn = Button::toolbar_icon(item.icon)
                .id(SharedString::from(format!("dock-{group_id}-{}", item.id)))
                .selected(selected)
                .disabled(item.disabled)
                .tooltip(item.label)
                .theme(theme.clone())
                .density(density);
            if let Some(sc) = item.shortcut {
                btn = btn.tooltip_shortcut(sc);
            }
            if let Some(f) = cb {
                btn = btn.on_click(move |w, cx| f(id_for_cb.clone(), w, cx));
            }
            frame = frame.child(btn);
        }
        frame
    }
}

impl RenderOnce for ToolDock {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = density.sizes();
        let width = layout::tool_dock_width(
            theme.frame.large.padding,
            theme.frame.medium.padding,
            sizes.icon_button,
        );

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
                Frame::medium()
                    .transparent()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        img(logo)
                            .w(mark)
                            .h(mark)
                            .rounded(px(theme.frame.radius(FrameTier::Small))),
                    ),
            );
            if !self.header.is_empty() || !self.groups.is_empty() || !self.footer.is_empty() {
                dock = dock.child(Divider::horizontal().theme(theme.clone()));
            }
        }

        if !self.header.is_empty() {
            dock = dock.child(Self::render_group(
                "hdr",
                self.header,
                &self.active_tool,
                &self.also_active,
                &self.on_select,
                &theme,
                density,
            ));
            if !self.groups.is_empty() || !self.footer.is_empty() {
                dock = dock.child(Divider::horizontal().theme(theme.clone()));
            }
        }

        if !self.groups.is_empty() {
            let mut tools_col = div()
                .id("tool-dock-scroll")
                .flex()
                .flex_col()
                .items_center()
                .w_full()
                .gap(px(theme.frame.gap(gpui_duckx_theme::FrameTier::Large)))
                .when(self.fill_height, |d| {
                    d.flex_1()
                        .min_h(px(0.0))
                        .overflow_y_scroll()
                        .on_scroll_wheel(|_, _, cx| {
                            cx.stop_propagation();
                        })
                })
                .when_some(self.max_height, |d, mh| d.max_h(mh).overflow_y_scroll());

            let last_ix = self.groups.len().saturating_sub(1);
            for (ix, grp) in self.groups.into_iter().enumerate() {
                let grp_id = grp.id.clone();
                tools_col = tools_col.child(Self::render_group(
                    grp_id.as_ref(),
                    grp.items,
                    &self.active_tool,
                    &self.also_active,
                    &self.on_select,
                    &theme,
                    density,
                ));
                if ix < last_ix {
                    tools_col = tools_col.child(Divider::horizontal().theme(theme.clone()));
                }
            }
            dock = dock.child(tools_col);
        }

        if !self.footer.is_empty() {
            dock = dock.child(Divider::horizontal().theme(theme.clone()));
            dock = dock.child(Self::render_group(
                "ftr",
                self.footer,
                &self.active_tool,
                &self.also_active,
                &self.on_select,
                &theme,
                density,
            ));
        }

        let mut shell = div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if self.fill_height {
            shell = shell.h_full();
        }
        shell.child(dock)
    }
}
