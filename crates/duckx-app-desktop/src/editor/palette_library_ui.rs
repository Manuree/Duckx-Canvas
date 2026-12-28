//! Palette Assets panel browser: collections, per-palette `.json` save/import,
//! color-stripe thumbnails, drag-to-drop placement, click-to-place ghost, and
//! context menus / name modal. No Recent Usage section.

use duckx_core::{AddObject, ColorPalette, NewObject, ObjectId, OpResult, Payload, Rgba, ToolKind, Transform2D, Vec2};
use gpui::prelude::*;
use gpui::{
    AnyElement, AppContext, Context, FocusHandle, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, Point, Render, ScrollHandle, SharedString, StatefulInteractiveElement,
    Styled, Window, deferred, div, point, px,
};
use gpui_duckx::{
    AssetsTab, Button, ContextMenu, ContextMenuItem, Density, Elevation, Frame, FrameTier, Icon,
    Modal, ModalBackdrop, ScrollEdgeOpacity, SnackbarKind, SurfaceKind, Text as UiText, TextInput,
    Theme, Tooltip, chrome_layout, to_hsla,
};

use super::{Editor, centered_placement_bounds, ui_color};
use crate::custom_palette::{PaletteLibrary, PaletteLibraryItem};
use crate::custom_svg::{CUSTOM_SVG_UNCATEGORIZED, open_folder_in_file_manager};

const PALETTE_STRIPE_HEIGHT: f32 = 30.0;
const PALETTE_DRAG_PREVIEW_W: f32 = 52.0;
const PALETTE_DRAG_PREVIEW_H: f32 = 18.0;

#[derive(Clone)]
pub(crate) struct DragPaletteAsset {
    pub(crate) rel_path: String,
    pub(crate) display_name: String,
    pub(crate) swatches: Vec<Rgba>,
}

impl Render for DragPaletteAsset {
    fn render(&mut self, _window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let (theme, density) = super::ui_theme(cx);
        let name = self.display_name.clone();
        Frame::medium()
            .surface(SurfaceKind::Floating)
            .elevation(Elevation::Floating)
            .row()
            .theme(theme.clone())
            .density(density)
            .child(color_stripe_thumbnail(
                &self.swatches,
                Some(PALETTE_DRAG_PREVIEW_W),
                PALETTE_DRAG_PREVIEW_H,
                4.0,
                &theme,
            ))
            .child(UiText::new(name).xs().primary().nowrap().theme(theme))
    }
}

pub(crate) struct PendingPalettePlace {
    pub(crate) rel_path: String,
    pub(crate) palette: ColorPalette,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PaletteNameModalKind {
    CreateCollection,
    SaveSelectionToCollection { group_name: String },
    RenameCollection { group_name: String },
    RenameItem { rel_path: String },
}

#[derive(Clone)]
pub(crate) struct PaletteNameModalState {
    pub(crate) kind: PaletteNameModalKind,
    pub(crate) value: String,
    pub(crate) focus: FocusHandle,
    pub(crate) needs_focus: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PaletteLibraryMenuTarget {
    Collection {
        group_name: String,
    },
    Item {
        rel_path: String,
        display_name: String,
        group_name: String,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct PaletteLibraryContextMenu {
    pub(crate) position: Point<Pixels>,
    pub(crate) target: PaletteLibraryMenuTarget,
}

pub(crate) struct PaletteLibraryUiState {
    pub(crate) library: PaletteLibrary,
    pub(crate) search_query: String,
    pub(crate) search_focus: FocusHandle,
    pub(crate) grid_scroll: ScrollHandle,
    pub(crate) placing: Option<PendingPalettePlace>,
    pub(crate) menu_open: bool,
    pub(crate) name_modal: Option<PaletteNameModalState>,
    pub(crate) context_menu: Option<PaletteLibraryContextMenu>,
}

impl PaletteLibraryUiState {
    pub(crate) fn new(focus_handle: FocusHandle) -> Self {
        Self {
            library: PaletteLibrary::load(),
            search_query: String::new(),
            search_focus: focus_handle,
            grid_scroll: ScrollHandle::new(),
            placing: None,
            menu_open: false,
            name_modal: None,
            context_menu: None,
        }
    }

    pub(crate) fn close_popovers(&mut self) {
        self.menu_open = false;
        self.context_menu = None;
    }

    pub(crate) fn reset_transient(&mut self) {
        self.placing = None;
        self.name_modal = None;
        self.close_popovers();
    }

    pub(crate) fn is_placing(&self) -> bool {
        self.placing.is_some()
    }

    pub(crate) fn is_modal_open(&self) -> bool {
        self.name_modal.is_some()
    }
}

fn color_stripe_thumbnail(
    swatches: &[Rgba],
    width: Option<f32>,
    height: f32,
    radius: f32,
    theme: &Theme,
) -> AnyElement {
    let mut strip = div()
        .h(px(height))
        .rounded(px(radius))
        .overflow_hidden()
        .flex()
        .flex_row()
        .border_1()
        .border_color(to_hsla(theme.border));
    strip = match width {
        Some(w) => strip.w(px(w)).flex_shrink_0(),
        None => strip.w_full(),
    };
    if swatches.is_empty() {
        return strip
            .bg(to_hsla(theme.field.bg))
            .items_center()
            .justify_center()
            .child(
                Icon::new("palette")
                    .size(px(14.0))
                    .color(theme.text.muted)
                    .theme(theme.clone()),
            )
            .into_any_element();
    }
    for &c in swatches {
        strip = strip.child(div().flex_1().h_full().bg(to_hsla(ui_color(c))));
    }
    strip.into_any_element()
}

impl Editor {
    pub(super) fn selected_color_palette(&self) -> Option<(ObjectId, ColorPalette)> {
        if self.session.selection().len() != 1 {
            return None;
        }
        let id = self.session.selection().iter().next()?;
        match self.session.document().object_payload(id)? {
            Payload::ColorPalette(pal) => Some((id, pal)),
            _ => None,
        }
    }

    pub(super) fn open_palette_name_modal(
        &mut self,
        kind: PaletteNameModalKind,
        initial_value: String,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        self.nodes.param_context_menu = None;
        self.styles.preset_context_menu = None;
        self.custom_svg.close_popovers();
        self.custom_png.close_popovers();
        self.palette_library.close_popovers();
        self.palette_library.name_modal = Some(PaletteNameModalState {
            kind,
            value: initial_value,
            focus: cx.focus_handle(),
            needs_focus: true,
        });
        cx.notify();
    }

    pub(super) fn close_palette_name_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.palette_library.name_modal.take().is_some() {
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn open_palette_save_modal_for_selection(
        &mut self,
        group_name: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some((_, pal)) = self.selected_color_palette() else {
            self.show_toast(
                SnackbarKind::Warning,
                "Select a Color Palette card on the canvas first",
                cx,
            );
            return;
        };
        self.chrome.assets_open = true;
        self.chrome.assets_tab = AssetsTab::Palette;
        let target_group = group_name.unwrap_or_else(|| {
            self.palette_library
                .library
                .collection_names()
                .into_iter()
                .find(|g| g != CUSTOM_SVG_UNCATEGORIZED)
                .unwrap_or_else(|| CUSTOM_SVG_UNCATEGORIZED.to_string())
        });
        let suggested = pal.title.to_string();
        self.open_palette_name_modal(
            PaletteNameModalKind::SaveSelectionToCollection {
                group_name: target_group,
            },
            suggested,
            cx,
        );
    }

    pub(super) fn build_palette_panel_parts(
        &mut self,
        _window: &mut Window,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> (AnyElement, AnyElement) {
        if !self.is_zoom_settling() {
            self.palette_library.library.ensure_refreshed();
        }
        let sizes = theme.control_sizes(density);
        let gap = theme.frame.gap(FrameTier::Small);
        let small_r = px(theme.frame.radius(FrameTier::Small));
        let view = cx.entity();

        let search_input = TextInput::new(
            "palette-library-search",
            self.palette_library.search_query.clone(),
        )
        .icon("search")
        .placeholder("Search palettes...")
        .clearable(true)
        .focus_handle(self.palette_library.search_focus.clone())
        .on_change({
            let view = view.clone();
            move |next, _, cx| {
                view.update(cx, |this, cx| {
                    this.palette_library.search_query = next;
                    this.palette_library
                        .grid_scroll
                        .set_offset(point(px(0.0), px(0.0)));
                    cx.notify();
                });
            }
        })
        .on_escape({
            let view = view.clone();
            move |window, cx| {
                view.update(cx, |this, cx| {
                    if !this.palette_library.search_query.is_empty() {
                        this.palette_library.search_query.clear();
                        this.palette_library
                            .grid_scroll
                            .set_offset(point(px(0.0), px(0.0)));
                    } else {
                        this.focus.focus(window, cx);
                    }
                    cx.notify();
                });
            }
        })
        .theme(theme.clone())
        .density(density);

        let has_selected_palette = self.selected_color_palette().is_some();

        let new_collection_btn = Button::icon_square("folder-plus")
            .id("palette-library-new-collection-btn")
            .medium()
            .tooltip("New Collection")
            .theme(theme.clone())
            .density(density)
            .on_click({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.open_palette_name_modal(
                            PaletteNameModalKind::CreateCollection,
                            String::new(),
                            cx,
                        );
                    });
                }
            });

        let menu_open = self.palette_library.menu_open;
        let more_btn = Button::icon_square("dots-vertical")
            .id("palette-library-more-btn")
            .medium()
            .selected(menu_open)
            .tooltip("Palette Library Actions")
            .theme(theme.clone())
            .density(density)
            .on_click({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.palette_library.menu_open = !this.palette_library.menu_open;
                        cx.notify();
                    });
                }
            });

        let more_anchor = div().relative().flex_shrink_0().child(more_btn).when(
            menu_open,
            |el| {
                let items = vec![
                    ContextMenuItem::action("open-folder", "Open Folder").with_icon("folder-open"),
                    ContextMenuItem::action("import-json", "Import JSON…").with_icon("file-import"),
                    ContextMenuItem::action("refresh", "Refresh").with_icon("refresh"),
                ];
                let view_sel = view.clone();
                let view_dis = view.clone();
                let ctx_menu = ContextMenu::new(items)
                    .width(px(176.0))
                    .theme(theme.clone())
                    .density(density)
                    .on_select(move |action, window, cx| {
                        view_sel.update(cx, |this, cx| {
                            this.palette_library.menu_open = false;
                            match action.as_ref() {
                                "open-folder" => {
                                    let dir = this.palette_library.library.root().to_path_buf();
                                    let _ = std::fs::create_dir_all(&dir);
                                    let _ = open_folder_in_file_manager(&dir);
                                }
                                "import-json" => {
                                    this.prompt_import_palette_to_collection(
                                        CUSTOM_SVG_UNCATEGORIZED.to_string(),
                                        window,
                                        cx,
                                    );
                                }
                                "refresh" => {
                                    this.palette_library.library.invalidate();
                                    this.palette_library.library.ensure_refreshed();
                                }
                                _ => {}
                            }
                            cx.notify();
                        });
                    })
                    .on_dismiss(move |_, cx| {
                        view_dis.update(cx, |this, cx| {
                            this.palette_library.menu_open = false;
                            cx.notify();
                        });
                    });
                el.child(
                    deferred(
                        div()
                            .absolute()
                            .top_full()
                            .right_0()
                            .mt(px(4.0))
                            .child(ctx_menu),
                    )
                    .with_priority(6),
                )
            },
        );

        let header = Frame::medium()
            .transparent()
            .col()
            .fill_width()
            .theme(theme.clone())
            .density(density)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(gap))
                    .child(div().flex_1().min_w_0().child(search_input))
                    .child(new_collection_btn)
                    .child(more_anchor),
            )
            .into_any_element();

        let query = self.palette_library.search_query.trim().to_ascii_lowercase();
        let search_active = !query.is_empty();
        let collapsed = self.palette_library.library.settings.collapsed_groups.clone();
        let armed_rel = self
            .palette_library
            .placing
            .as_ref()
            .map(|p| p.rel_path.clone());
        let groups: Vec<_> = self.palette_library.library.groups().to_vec();

        let edge_opacity =
            ScrollEdgeOpacity::vertical(&self.palette_library.grid_scroll, theme, SurfaceKind::Panel);
        let mut cursor_y = 0.0_f32;
        let header_h = sizes.button_sm.max(24.0);
        let card_h = PALETTE_STRIPE_HEIGHT + 30.0;
        let mut sections: Vec<AnyElement> = Vec::new();

        for (group_idx, group) in groups.iter().enumerate() {
            let group_matches =
                !search_active || group.name.to_ascii_lowercase().contains(&query);
            let filtered: Vec<&PaletteLibraryItem> = if search_active && !group_matches {
                group
                    .items
                    .iter()
                    .filter(|item| {
                        item.display_name.to_ascii_lowercase().contains(&query)
                            || item
                                .swatches
                                .iter()
                                .any(|(name, _)| name.to_ascii_lowercase().contains(&query))
                    })
                    .collect()
            } else {
                group.items.iter().collect()
            };
            if search_active && !group_matches && filtered.is_empty() {
                continue;
            }

            let is_collapsed = !search_active && collapsed.contains(&group.name);
            let header_op = edge_opacity.content_span_opacity(cursor_y, cursor_y + header_h);
            let group_toggle = group.name.clone();
            let group_add = group.name.clone();
            let group_menu = group.name.clone();
            let view_toggle = view.clone();
            let view_add = view.clone();
            let view_menu = view.clone();

            let header_row = div()
                .id(("palette-group-header", group_idx))
                .w_full()
                .h(px(header_h))
                .px(px(gap))
                .rounded(small_r)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(gap))
                .cursor_pointer()
                .hover({
                    let hover_bg = to_hsla(theme.button_hover_bg());
                    move |s| s.bg(hover_bg)
                })
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    view_toggle.update(cx, |this, cx| {
                        this.palette_library
                            .library
                            .toggle_group_collapsed(&group_toggle);
                        cx.notify();
                    });
                })
                .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                    cx.stop_propagation();
                    view_menu.update(cx, |this, cx| {
                        this.menu = None;
                        this.custom_svg.close_popovers();
                        this.custom_png.close_popovers();
                        this.palette_library.menu_open = false;
                        this.palette_library.context_menu = Some(PaletteLibraryContextMenu {
                            position: ev.position,
                            target: PaletteLibraryMenuTarget::Collection {
                                group_name: group_menu.clone(),
                            },
                        });
                        cx.notify();
                    });
                })
                .child(
                    Icon::new(if is_collapsed {
                        "chevron-right"
                    } else {
                        "chevron-down"
                    })
                    .size(px(sizes.icon_small))
                    .color(theme.text.secondary)
                    .theme(theme.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            UiText::new(group.name.clone())
                                .xs()
                                .medium()
                                .primary()
                                .truncate()
                                .theme(theme.clone()),
                        ),
                )
                .child(
                    UiText::new(filtered.len().to_string())
                        .xs()
                        .muted()
                        .nowrap()
                        .theme(theme.clone()),
                )
                .child(
                    Button::icon_square("plus")
                        .id(("palette-group-add", group_idx))
                        .small()
                        .tooltip(if has_selected_palette {
                            "Save selected Palette here"
                        } else {
                            "Import Palette JSON here"
                        })
                        .theme(theme.clone())
                        .density(density)
                        .on_click(move |window, cx| {
                            view_add.update(cx, |this, cx| {
                                this.on_palette_collection_add_click(&group_add, window, cx);
                            });
                        }),
                );

            let header_el: AnyElement = if header_op < 0.999 {
                div()
                    .w_full()
                    .opacity(header_op)
                    .child(header_row)
                    .into_any_element()
            } else {
                header_row.into_any_element()
            };
            cursor_y += header_h + gap;

            let body_el: AnyElement = if is_collapsed {
                div().w_full().h(px(0.0)).into_any_element()
            } else if filtered.is_empty() {
                cursor_y += header_h + gap;
                div()
                    .w_full()
                    .h(px(header_h))
                    .px(px(gap))
                    .flex()
                    .items_center()
                    .child(
                        UiText::new("Empty — select a palette & click +")
                            .xs()
                            .muted()
                            .truncate()
                            .theme(theme.clone()),
                    )
                    .into_any_element()
            } else {
                let mut rows_col = div().w_full().flex().flex_col().gap(px(gap));
                for (row_idx, chunk) in filtered.chunks(2).enumerate() {
                    let row_op = edge_opacity.content_span_opacity(cursor_y, cursor_y + card_h);
                    let mut row = div()
                        .id(("palette-grid-row", group_idx * 100_000 + row_idx))
                        .w_full()
                        .flex()
                        .flex_row()
                        .gap(px(gap));
                    if row_op < 0.999 {
                        row = row.opacity(row_op);
                    }
                    for (col_idx, item) in chunk.iter().enumerate() {
                        let is_armed = armed_rel.as_deref() == Some(item.rel_path.as_str());
                        let swatch_colors: Vec<Rgba> =
                            item.swatches.iter().map(|(_, c)| *c).collect();
                        let drag_payload = DragPaletteAsset {
                            rel_path: item.rel_path.clone(),
                            display_name: item.display_name.clone(),
                            swatches: swatch_colors.clone(),
                        };
                        let rel_click = item.rel_path.clone();
                        let rel_menu = item.rel_path.clone();
                        let name_menu = item.display_name.clone();
                        let group_menu = group.name.clone();
                        let tip_title = SharedString::from(item.display_name.clone());
                        let tip_desc = SharedString::from(format!(
                            "{} colors • Click or drag to canvas",
                            swatch_colors.len()
                        ));
                        let tip_theme = theme.clone();
                        let hover_border = to_hsla(theme.button.border_hover);
                        let view_click = view.clone();
                        let view_menu = view.clone();

                        let tile = div()
                            .id((
                                "palette-tile",
                                group_idx * 100_000 + row_idx * 10 + col_idx,
                            ))
                            .flex_1()
                            .min_w_0()
                            .p(px(6.0))
                            .rounded(small_r)
                            .bg(to_hsla(theme.field.bg))
                            .border_1()
                            .border_color(to_hsla(if is_armed {
                                theme.accent
                            } else {
                                theme.border
                            }))
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .cursor_pointer()
                            .hover(move |s| s.border_color(hover_border))
                            .tooltip(move |_, cx| {
                                Tooltip::new(tip_title.clone())
                                    .description(tip_desc.clone())
                                    .theme(tip_theme.clone())
                                    .density(density)
                                    .into_view(cx)
                            })
                            .on_drag(drag_payload, |drag, _, _, cx| cx.new(|_| drag.clone()))
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                cx.stop_propagation();
                                view_click.update(cx, |this, cx| {
                                    this.arm_palette_place(&rel_click, cx);
                                });
                            })
                            .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                                cx.stop_propagation();
                                view_menu.update(cx, |this, cx| {
                                    this.menu = None;
                                    this.custom_svg.close_popovers();
                                    this.custom_png.close_popovers();
                                    this.palette_library.menu_open = false;
                                    this.palette_library.context_menu =
                                        Some(PaletteLibraryContextMenu {
                                            position: ev.position,
                                            target: PaletteLibraryMenuTarget::Item {
                                                rel_path: rel_menu.clone(),
                                                display_name: name_menu.clone(),
                                                group_name: group_menu.clone(),
                                            },
                                        });
                                    cx.notify();
                                });
                            })
                            .child(color_stripe_thumbnail(
                                &swatch_colors,
                                None,
                                PALETTE_STRIPE_HEIGHT,
                                4.0,
                                theme,
                            ))
                            .child(
                                UiText::new(item.display_name.clone())
                                    .xs()
                                    .primary()
                                    .truncate()
                                    .theme(theme.clone()),
                            );
                        row = row.child(tile);
                    }
                    if chunk.len() == 1 {
                        row = row.child(div().flex_1().min_w_0());
                    }
                    cursor_y += card_h + gap;
                    rows_col = rows_col.child(row);
                }
                rows_col.into_any_element()
            };

            sections.push(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(gap))
                    .child(header_el)
                    .child(body_el)
                    .into_any_element(),
            );
        }

        let body: AnyElement = if sections.is_empty() {
            div()
                .w_full()
                .py(px(16.0))
                .px(px(8.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.0))
                .child(
                    Icon::new("palette")
                        .size(px(22.0))
                        .color(theme.text.muted)
                        .theme(theme.clone()),
                )
                .child(
                    UiText::new(if search_active {
                        "No palettes match your search"
                    } else {
                        "No palettes yet"
                    })
                    .xs()
                    .medium()
                    .secondary()
                    .theme(theme.clone()),
                )
                .when(!search_active, |el| {
                    el.child(
                        UiText::new("Click folder-plus to create a collection, or select a Color Palette and click Save")
                            .xs()
                            .muted()
                            .theme(theme.clone()),
                    )
                })
                .into_any_element()
        } else {
            let list = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(gap))
                .children(sections);
            super::custom_svg_ui::library_scrollable_body(
                "palette-library-scroll",
                "palette-library-scrollbar",
                &self.palette_library.grid_scroll,
                list,
                theme,
                density,
            )
        };

        (header, body)
    }

    pub(super) fn on_palette_collection_add_click(
        &mut self,
        group_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, pal)) = self.selected_color_palette() {
            self.open_palette_name_modal(
                PaletteNameModalKind::SaveSelectionToCollection {
                    group_name: group_name.to_string(),
                },
                pal.title.to_string(),
                cx,
            );
        } else {
            self.prompt_import_palette_to_collection(group_name.to_string(), window, cx);
        }
    }

    pub(super) fn prompt_import_palette_to_collection(
        &mut self,
        group_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.palette_library.close_popovers();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(rx) = cx.update(|_, cx| {
                cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: true,
                    prompt: Some(SharedString::from("Import Palette JSON")),
                })
            }) else {
                return;
            };
            let paths = match rx.await {
                Ok(Ok(Some(paths))) => paths,
                _ => return,
            };
            let _ = this.update(cx, |this, cx| {
                let mut imported = 0usize;
                let mut first_err: Option<String> = None;
                for path in paths {
                    match this
                        .palette_library
                        .library
                        .import_json_file_to_collection(&group_name, &path)
                    {
                        Ok(_) => imported += 1,
                        Err(err) => {
                            if first_err.is_none() {
                                first_err = Some(err);
                            }
                        }
                    }
                }
                if imported > 0 {
                    this.show_toast(
                        SnackbarKind::Success,
                        format!("Imported {imported} palette(s) into {group_name}"),
                        cx,
                    );
                } else if let Some(err) = first_err {
                    this.show_toast(SnackbarKind::Error, err, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn submit_palette_name_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(modal) = self.palette_library.name_modal.clone() else {
            return;
        };
        let raw_value = modal.value;
        match modal.kind {
            PaletteNameModalKind::CreateCollection => {
                match self.palette_library.library.create_collection(&raw_value) {
                    Ok(name) => {
                        self.palette_library.name_modal = None;
                        self.focus.focus(window, cx);
                        self.show_toast(
                            SnackbarKind::Success,
                            format!("Created collection \"{name}\""),
                            cx,
                        );
                    }
                    Err(err) => {
                        self.show_toast(SnackbarKind::Warning, err, cx);
                    }
                }
            }
            PaletteNameModalKind::SaveSelectionToCollection { group_name } => {
                let Some((_, pal)) = self.selected_color_palette() else {
                    self.show_toast(
                        SnackbarKind::Warning,
                        "Select a Color Palette card on the canvas first",
                        cx,
                    );
                    return;
                };
                match self
                    .palette_library
                    .library
                    .save_palette_to_collection(&group_name, &raw_value, &pal)
                {
                    Ok(item) => {
                        self.palette_library.name_modal = None;
                        self.focus.focus(window, cx);
                        self.show_toast(
                            SnackbarKind::Success,
                            format!("Saved \"{}\" to {group_name}", item.display_name),
                            cx,
                        );
                    }
                    Err(err) => {
                        self.show_toast(SnackbarKind::Error, err, cx);
                    }
                }
            }
            PaletteNameModalKind::RenameCollection { group_name } => {
                match self
                    .palette_library
                    .library
                    .rename_collection(&group_name, &raw_value)
                {
                    Ok(name) => {
                        self.palette_library.name_modal = None;
                        self.focus.focus(window, cx);
                        self.show_toast(
                            SnackbarKind::Success,
                            format!("Renamed collection to \"{name}\""),
                            cx,
                        );
                    }
                    Err(err) => {
                        self.show_toast(SnackbarKind::Warning, err, cx);
                    }
                }
            }
            PaletteNameModalKind::RenameItem { rel_path } => {
                match self
                    .palette_library
                    .library
                    .rename_item(&rel_path, &raw_value)
                {
                    Ok(item) => {
                        self.palette_library.name_modal = None;
                        self.focus.focus(window, cx);
                        self.show_toast(
                            SnackbarKind::Success,
                            format!("Renamed to \"{}\"", item.display_name),
                            cx,
                        );
                    }
                    Err(err) => {
                        self.show_toast(SnackbarKind::Warning, err, cx);
                    }
                }
            }
        }
        cx.notify();
    }

    pub(super) fn palette_name_modal_overlay(
        &mut self,
        window: &mut Window,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (kind, value, focus, needs_focus) = {
            let state = self.palette_library.name_modal.as_mut()?;
            let nf = state.needs_focus;
            state.needs_focus = false;
            (
                state.kind.clone(),
                state.value.clone(),
                state.focus.clone(),
                nf,
            )
        };
        if needs_focus {
            focus.focus(window, cx);
        }
        let (title, subtitle, confirm_label, placeholder) = match &kind {
            PaletteNameModalKind::CreateCollection => (
                "New Palette Collection",
                "Creates a folder in your palette library",
                "Create",
                "e.g. Brand Colors",
            ),
            PaletteNameModalKind::SaveSelectionToCollection { group_name } => (
                "Save Color Palette",
                if group_name == CUSTOM_SVG_UNCATEGORIZED {
                    "Saves as a .json file in Uncategorized"
                } else {
                    "Saves as a .json file in this collection"
                },
                "Save",
                "Palette name",
            ),
            PaletteNameModalKind::RenameCollection { .. } => (
                "Rename Collection",
                "Renames the collection folder",
                "Rename",
                "Collection name",
            ),
            PaletteNameModalKind::RenameItem { .. } => (
                "Rename Palette",
                "Updates the palette title and .json filename",
                "Rename",
                "Palette name",
            ),
        };
        let view = cx.entity();
        let input = TextInput::new("palette-name-modal-input", value)
            .placeholder(placeholder)
            .focus_handle(focus)
            .on_change({
                let view = view.clone();
                move |next, _, cx| {
                    view.update(cx, |this, cx| {
                        if let Some(m) = this.palette_library.name_modal.as_mut() {
                            m.value = next;
                            cx.notify();
                        }
                    });
                }
            })
            .on_submit({
                let view = view.clone();
                move |_, window, cx| {
                    view.update(cx, |this, cx| {
                        this.submit_palette_name_modal(window, cx);
                    });
                }
            })
            .on_escape({
                let view = view.clone();
                move |window, cx| {
                    view.update(cx, |this, cx| {
                        this.close_palette_name_modal(window, cx);
                    });
                }
            })
            .theme(theme.clone())
            .density(density);

        let body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(UiText::new(subtitle).xs().muted().theme(theme.clone()))
            .child(input);

        let cancel_btn = Button::new("Cancel")
            .id("palette-name-modal-cancel")
            .theme(theme.clone())
            .density(density)
            .on_click({
                let view = view.clone();
                move |window, cx| {
                    view.update(cx, |this, cx| {
                        this.close_palette_name_modal(window, cx);
                    });
                }
            });

        let confirm_btn = Button::new(confirm_label)
            .id("palette-name-modal-confirm")
            .primary()
            .theme(theme.clone())
            .density(density)
            .on_click({
                let view = view.clone();
                move |window, cx| {
                    view.update(cx, |this, cx| {
                        this.submit_palette_name_modal(window, cx);
                    });
                }
            });

        let modal = Modal::new(title)
            .id("palette-name-modal")
            .icon("palette")
            .width(px(360.0))
            .theme(theme.clone())
            .density(density)
            .on_close({
                let view = view.clone();
                move |window, cx| {
                    view.update(cx, |this, cx| {
                        this.close_palette_name_modal(window, cx);
                    });
                }
            })
            .child(body)
            .action(cancel_btn)
            .action(confirm_btn);

        Some(
            ModalBackdrop::new("palette-name-modal-backdrop")
                .on_dismiss(move |window, cx| {
                    view.update(cx, |this, cx| {
                        this.close_palette_name_modal(window, cx);
                    });
                })
                .theme(theme.clone())
                .child(modal)
                .into_any_element(),
        )
    }

    pub(super) fn palette_library_context_menu(
        &mut self,
        menu: &PaletteLibraryContextMenu,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let target = menu.target.clone();
        let items: Vec<ContextMenuItem> = match &target {
            PaletteLibraryMenuTarget::Collection { group_name } => {
                let mut list = vec![
                    ContextMenuItem::action("import", "Import JSON…").with_icon("file-import"),
                    ContextMenuItem::action("open-folder", "Open Folder").with_icon("folder-open"),
                ];
                if group_name != CUSTOM_SVG_UNCATEGORIZED {
                    list.push(ContextMenuItem::action("rename", "Rename…").with_icon("edit"));
                    list.push(
                        ContextMenuItem::action("delete", "Delete Collection")
                            .with_icon("trash")
                            .danger(true),
                    );
                }
                list
            }
            PaletteLibraryMenuTarget::Item { group_name, .. } => {
                let mut list = vec![
                    ContextMenuItem::action("place", "Place on Canvas").with_icon("palette"),
                    ContextMenuItem::action("rename", "Rename…").with_icon("edit"),
                ];
                let others: Vec<String> = self
                    .palette_library
                    .library
                    .collection_names()
                    .into_iter()
                    .filter(|g| g != group_name)
                    .collect();
                if !others.is_empty() {
                    let sub: Vec<ContextMenuItem> = others
                        .into_iter()
                        .map(|g| {
                            ContextMenuItem::action(
                                SharedString::from(format!("move:{g}")),
                                SharedString::from(g),
                            )
                        })
                        .collect();
                    list.push(
                        ContextMenuItem::action("move-root", "Move to Collection")
                            .with_icon("folder-share")
                            .with_submenu(sub),
                    );
                }
                list.push(
                    ContextMenuItem::action("delete", "Delete")
                        .with_icon("trash")
                        .danger(true),
                );
                list
            }
        };

        let ctx_menu = ContextMenu::new(items)
            .theme(theme.clone())
            .density(density)
            .on_select({
                let view = view.clone();
                let target = target.clone();
                move |action, window, cx| {
                    view.update(cx, |this, cx| {
                        this.palette_library.context_menu = None;
                        match &target {
                            PaletteLibraryMenuTarget::Collection { group_name } => {
                                match action.as_ref() {
                                    "import" => this.prompt_import_palette_to_collection(
                                        group_name.clone(),
                                        window,
                                        cx,
                                    ),
                                    "open-folder" => {
                                        let dir = if group_name == CUSTOM_SVG_UNCATEGORIZED {
                                            this.palette_library.library.root().to_path_buf()
                                        } else {
                                            this.palette_library
                                                .library
                                                .root()
                                                .join(group_name.as_str())
                                        };
                                        let _ = std::fs::create_dir_all(&dir);
                                        let _ = open_folder_in_file_manager(&dir);
                                    }
                                    "rename" => this.open_palette_name_modal(
                                        PaletteNameModalKind::RenameCollection {
                                            group_name: group_name.clone(),
                                        },
                                        group_name.clone(),
                                        cx,
                                    ),
                                    "delete" => {
                                        match this
                                            .palette_library
                                            .library
                                            .delete_collection(group_name)
                                        {
                                            Ok(n) => this.show_toast(
                                                SnackbarKind::Success,
                                                format!("Deleted \"{group_name}\" ({n} palette(s))"),
                                                cx,
                                            ),
                                            Err(err) => {
                                                this.show_toast(SnackbarKind::Error, err, cx)
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            PaletteLibraryMenuTarget::Item {
                                rel_path,
                                display_name,
                                ..
                            } => {
                                if action.as_ref() == "place" {
                                    this.arm_palette_place(rel_path, cx);
                                } else if action.as_ref() == "rename" {
                                    this.open_palette_name_modal(
                                        PaletteNameModalKind::RenameItem {
                                            rel_path: rel_path.clone(),
                                        },
                                        display_name.clone(),
                                        cx,
                                    );
                                } else if let Some(dest) = action.as_ref().strip_prefix("move:") {
                                    match this
                                        .palette_library
                                        .library
                                        .move_item_to_collection(rel_path, dest)
                                    {
                                        Ok(_) => this.show_toast(
                                            SnackbarKind::Success,
                                            format!("Moved \"{display_name}\" to {dest}"),
                                            cx,
                                        ),
                                        Err(err) => this.show_toast(SnackbarKind::Error, err, cx),
                                    }
                                } else if action.as_ref() == "delete" {
                                    match this.palette_library.library.delete_item(rel_path) {
                                        Ok(()) => {
                                            if this
                                                .palette_library
                                                .placing
                                                .as_ref()
                                                .is_some_and(|p| p.rel_path == *rel_path)
                                            {
                                                this.palette_library.placing = None;
                                            }
                                            this.show_toast(
                                                SnackbarKind::Success,
                                                format!("Deleted \"{display_name}\""),
                                                cx,
                                            );
                                        }
                                        Err(err) => this.show_toast(SnackbarKind::Error, err, cx),
                                    }
                                }
                            }
                        }
                        cx.notify();
                    });
                }
            })
            .on_dismiss({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.palette_library.context_menu = None;
                        cx.notify();
                    });
                }
            });

        deferred(
            div()
                .absolute()
                .left(menu.position.x)
                .top(menu.position.y)
                .child(ctx_menu),
        )
        .with_priority(6)
        .into_any_element()
    }

    pub(super) fn arm_palette_place(&mut self, rel_path: &str, cx: &mut Context<Self>) {
        if self
            .palette_library
            .placing
            .as_ref()
            .is_some_and(|p| p.rel_path == rel_path)
        {
            self.palette_library.placing = None;
            cx.notify();
            return;
        }
        let Ok(palette) = self.palette_library.library.load_palette_object(rel_path) else {
            self.show_toast(SnackbarKind::Error, "Failed to load palette JSON", cx);
            return;
        };
        self.custom_svg.placing = None;
        self.custom_png.placing = None;
        self.emoji.placing = None;
        self.palette_library.placing = Some(PendingPalettePlace {
            rel_path: rel_path.to_string(),
            palette,
        });
        let _ = self.session.context_mut().set_tool(ToolKind::Select);
        cx.notify();
    }

    pub(super) fn complete_palette_place(
        &mut self,
        screen: Vec2,
        keep_armed: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.palette_library.placing.take() else {
            return;
        };
        let world = self.session.context().viewport().screen_to_world(screen);
        let mut pal = pending.palette.clone();
        pal.recompute_size();
        let pos = Vec2::new(world.x - pal.width * 0.5, world.y - pal.height * 0.5);
        if let OpResult::Done(id) = self.session.exec(AddObject {
            name: pal.title.to_string(),
            object: NewObject::ColorPalette(pal),
            transform: Transform2D {
                translation: pos,
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) {
            self.session.select_only(id);
        }
        if keep_armed {
            self.palette_library.placing = Some(pending);
        }
        cx.notify();
    }

    pub(super) fn handle_palette_drop(
        &mut self,
        drag: &DragPaletteAsset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cursor = window.mouse_position();
        let viewport_w = window.viewport_size().width.as_f32();
        if self.chrome.assets_open
            && cursor.x.as_f32() >= viewport_w - chrome_layout::ASSETS_PANEL_WIDTH
        {
            return;
        }
        let Ok(mut pal) = self
            .palette_library
            .library
            .load_palette_object(&drag.rel_path)
        else {
            return;
        };
        pal.recompute_size();
        let screen = Vec2::new(cursor.x.as_f32(), cursor.y.as_f32());
        let world = self.session.context().viewport().screen_to_world(screen);
        let pos = Vec2::new(world.x - pal.width * 0.5, world.y - pal.height * 0.5);
        if let OpResult::Done(id) = self.session.exec(AddObject {
            name: pal.title.to_string(),
            object: NewObject::ColorPalette(pal),
            transform: Transform2D {
                translation: pos,
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) {
            self.session.select_only(id);
            self.palette_library.placing = None;
            cx.notify();
        }
    }

    pub(super) fn palette_place_overlay(&self, theme: &Theme) -> Option<AnyElement> {
        let place = self.palette_library.placing.as_ref()?;
        let cursor = self.placement_cursor?;
        let zoom = self.session.context().viewport().zoom();
        let bounds = centered_placement_bounds(
            cursor,
            Vec2::new(place.palette.width, place.palette.height),
            zoom,
        );
        let accent = to_hsla(theme.accent);
        let swatches: Vec<Rgba> = place.palette.swatches.iter().map(|s| s.color).collect();
        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    div()
                        .absolute()
                        .left(bounds.origin.x)
                        .top(bounds.origin.y)
                        .w(bounds.size.width)
                        .h(bounds.size.height)
                        .p(px(6.0 * zoom))
                        .rounded(px(place.palette.corner_radius * zoom))
                        .bg(to_hsla(theme.panel.bg.with_alpha(0.72)))
                        .border_1()
                        .border_dashed()
                        .border_color(accent)
                        .flex()
                        .flex_row()
                        .gap(px(4.0 * zoom))
                        .children(swatches.into_iter().map(|c| {
                            div()
                                .flex_1()
                                .h_full()
                                .rounded(px(place.palette.swatch_corner_radius * zoom))
                                .bg(to_hsla(ui_color(c)))
                        })),
                )
                .into_any_element(),
        )
    }
}
