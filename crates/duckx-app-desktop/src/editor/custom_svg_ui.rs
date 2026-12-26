//! Custom SVG Assets panel browser, click-to-place ghost, drag-to-drop, and SVG edit helpers.

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use duckx_core::{
    AddObject, ConvertSvgToPaths, NewObject, ObjectId, OpResult, Payload, Rgba, ToolKind,
    Transform2D, Vec2,
};
use duckx_render::{
    MAX_SVG_BYTES, parse_svg_tree, rasterize_svg_thumbnail_bgra, svg_intrinsic_size,
    svg_to_vector_in_world,
};
use gpui::prelude::*;
use gpui::{
    AnyElement, AppContext, Context, FocusHandle, InteractiveElement, IntoElement, MouseButton,
    ObjectFit, ParentElement, Render, RenderImage, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Window, div, point, px,
};
use gpui_duckx::{
    Button, Checkbox, ClampedImage, Density, Divider, Elevation, Frame, FrameTier, Icon, Popover,
    PopoverPlacement, ScrollEdgeOpacity, Scrollbar, SnackbarKind, SurfaceKind, Text as UiText,
    TextInput, Theme, Tooltip, chrome_layout, to_hsla,
};

use super::{DEFAULT_STROKE, Editor, centered_placement_bounds};
use crate::custom_svg::{
    CustomSvgItem, CustomSvgLibrary, MAX_RECENT_CUSTOM_SVGS, SvgCanvasCache, SvgThumbCache,
    SvgThumbKey, group_name_from_rel_path, open_folder_in_file_manager, rgba_to_u8,
};
use crate::images::{gpu_image_edge_pad, upload_bgra};

const SVG_DEFAULT_LONG_EDGE: f32 = 80.0;
const SVG_DRAG_PREVIEW_SIZE: f32 = 24.0;
const SVG_GRID_BUFFER_ROWS: usize = 4;

#[derive(Clone)]
pub(crate) struct DragSvgAsset {
    pub(crate) rel_path: String,
    pub(crate) display_name: String,
    pub(crate) preserve_colors: bool,
    pub(crate) preview: Option<Arc<RenderImage>>,
}

impl Render for DragSvgAsset {
    fn render(&mut self, _window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let (theme, density) = super::ui_theme(cx);
        let preview = self.preview.clone();
        let name = self.display_name.clone();
        Frame::medium()
            .surface(SurfaceKind::Floating)
            .elevation(Elevation::Floating)
            .row()
            .theme(theme.clone())
            .density(density)
            .child(
                div()
                    .w(px(SVG_DRAG_PREVIEW_SIZE))
                    .h(px(SVG_DRAG_PREVIEW_SIZE))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when_some(preview, |el, tex| {
                        let edge_pad = gpu_image_edge_pad(&tex);
                        el.child(
                            ClampedImage::new(tex)
                                .edge_pad(edge_pad)
                                .object_fit(ObjectFit::Contain),
                        )
                    })
                    .when(self.preview.is_none(), |el| {
                        el.child(
                            Icon::new("vector")
                                .size(px(16.0))
                                .color(theme.text.secondary)
                                .theme(theme.clone()),
                        )
                    }),
            )
            .child(UiText::new(name).xs().primary().nowrap().theme(theme))
    }
}

pub(crate) struct PendingSvgPlace {
    pub(crate) rel_path: String,
    pub(crate) display_name: String,
    pub(crate) bytes: Vec<u8>,
    pub(crate) layout_w: f32,
    pub(crate) layout_h: f32,
    pub(crate) preserve_colors: bool,
    pub(crate) color: Rgba,
    pub(crate) preview: Option<Arc<RenderImage>>,
}

#[derive(Clone, Debug)]
pub(crate) enum SvgLibraryMenuTarget {
    Item {
        rel_path: String,
        group_name: String,
        display_name: String,
    },
    Collection {
        group_name: String,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct SvgLibraryContextMenu {
    pub(crate) position: gpui::Point<gpui::Pixels>,
    pub(crate) target: SvgLibraryMenuTarget,
    pub(crate) submenu: Option<SharedString>,
}

#[derive(Clone, Debug)]
pub(crate) enum SvgNameModalKind {
    CreateCollection,
    SaveSelectionToCollection { group_name: String },
    RenameItem { rel_path: String },
    RenameCollection { group_name: String },
}

#[derive(Clone)]
pub(crate) struct SvgNameModalState {
    pub(crate) kind: SvgNameModalKind,
    pub(crate) value: String,
    pub(crate) focus: FocusHandle,
    pub(crate) needs_focus: bool,
}

pub(crate) struct CustomSvgUiState {
    pub(crate) library: CustomSvgLibrary,
    pub(crate) thumbs: SvgThumbCache,
    pub(crate) canvas_cache: SvgCanvasCache,
    pub(crate) search_query: String,
    pub(crate) search_focus: FocusHandle,
    pub(crate) grid_scroll: ScrollHandle,
    pub(crate) placing: Option<PendingSvgPlace>,
    pub(crate) menu_open: bool,
    pub(crate) context_menu: Option<SvgLibraryContextMenu>,
    pub(crate) name_modal: Option<SvgNameModalState>,
}

impl CustomSvgUiState {
    pub(crate) fn new(focus_handle: FocusHandle) -> Self {
        Self {
            library: CustomSvgLibrary::load(),
            thumbs: SvgThumbCache::new(),
            canvas_cache: SvgCanvasCache::new(),
            search_query: String::new(),
            search_focus: focus_handle,
            grid_scroll: ScrollHandle::new(),
            placing: None,
            menu_open: false,
            context_menu: None,
            name_modal: None,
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

    pub(crate) fn is_name_input_focused(&self, window: &Window) -> bool {
        self.name_modal
            .as_ref()
            .is_some_and(|m| m.focus.is_focused(window))
    }
}

impl Editor {
    pub(super) fn build_svg_panel_parts(
        &mut self,
        window: &mut Window,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> (AnyElement, AnyElement) {
        if !self.is_zoom_settling() {
            self.custom_svg.library.ensure_refreshed();
        }
        let has_thumb_work = self.custom_svg.thumbs.poll_uploads(window);
        if has_thumb_work {
            self.request_task_pump(cx);
        }

        let sizes = theme.control_sizes(density);
        let gap = theme.frame.gap(FrameTier::Small);
        let small_r = px(theme.frame.radius(FrameTier::Small));
        let preserve_colors = self.custom_svg.library.settings.preserve_colors;
        let thumb_tint =
            (!preserve_colors).then(|| rgba_to_u8(core_rgba_from_theme(theme.text.primary)));

        let view = cx.entity();
        let search_input =
            TextInput::new("svg-library-search", self.custom_svg.search_query.clone())
                .icon("search")
                .placeholder("Search SVGs...")
                .clearable(true)
                .focus_handle(self.custom_svg.search_focus.clone())
                .on_change({
                    let view = view.clone();
                    move |next, _, cx| {
                        view.update(cx, |this, cx| {
                            this.custom_svg.search_query = next;
                            this.custom_svg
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
                            if !this.custom_svg.search_query.is_empty() {
                                this.custom_svg.search_query.clear();
                                this.custom_svg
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

        let more_menu = library_more_menu_popover(
            "svg-library",
            self.custom_svg.menu_open,
            theme,
            density,
            |this, _| {
                this.custom_svg.menu_open = !this.custom_svg.menu_open;
                this.custom_png.menu_open = false;
            },
            |this, _| {
                this.custom_svg.menu_open = false;
            },
            |this, cx| {
                this.custom_svg.library.invalidate();
                let dir = this.custom_svg.library.root().to_path_buf();
                match open_folder_in_file_manager(&dir) {
                    Ok(()) => {
                        this.show_toast(SnackbarKind::Info, format!("Opened {}", dir.display()), cx)
                    }
                    Err(err) => this.show_toast(
                        SnackbarKind::Error,
                        format!("Could not open SVG folder: {err}"),
                        cx,
                    ),
                }
            },
            Vec::new(),
            SVG_RECOMMENDED_LIBRARIES,
            cx,
        );

        let new_collection_btn = Button::icon_square("folder-plus")
            .id("svg-library-new-collection-btn")
            .medium()
            .tooltip("New Collection")
            .on_click({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.open_svg_collection_modal(cx);
                    });
                }
            })
            .theme(theme.clone())
            .density(density);

        let top_row = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(gap))
            .child(div().flex_1().min_w_0().child(search_input))
            .child(new_collection_btn)
            .child(more_menu);

        let preserve_row = div()
            .id("svg-preserve-colors-row")
            .w_full()
            .h(px(sizes.input))
            .px(px(sizes.inset_x_compact))
            .flex()
            .flex_row()
            .items_center()
            .rounded(small_r)
            .border_1()
            .border_color(to_hsla(if preserve_colors {
                theme.accent
            } else {
                theme.field.border
            }))
            .bg(to_hsla(theme.field.bg))
            .cursor_pointer()
            .hover({
                let hover_bg = to_hsla(theme.button_hover_bg());
                move |s| s.bg(hover_bg)
            })
            .on_mouse_down(MouseButton::Left, {
                let view = view.clone();
                move |_, _, cx| {
                    cx.stop_propagation();
                    view.update(cx, |this, cx| {
                        this.custom_svg.library.toggle_preserve_colors();
                        cx.notify();
                    });
                }
            })
            .child(
                Checkbox::new("svg-preserve-colors", preserve_colors)
                    .label("Use original colors")
                    .on_toggle({
                        let view = view.clone();
                        move |_, _, cx| {
                            view.update(cx, |this, cx| {
                                this.custom_svg.library.toggle_preserve_colors();
                                cx.notify();
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            );

        let recent_items = self.custom_svg.library.recent_items();
        let (cell_size, cols) = library_grid_metrics(density);
        let armed_rel = self.custom_svg.placing.as_ref().map(|p| p.rel_path.clone());

        let recent_cells: Vec<Option<AnyElement>> = (0..MAX_RECENT_CUSTOM_SVGS)
            .map(|slot_idx| {
                recent_items.get(slot_idx).map(|item| {
                    let key = SvgThumbKey {
                        rel_path: item.rel_path.clone(),
                        mtime_secs: item.mtime_secs,
                        tint: thumb_tint,
                    };
                    self.custom_svg.thumbs.request(key.clone(), &item.abs_path);
                    let tex = self.custom_svg.thumbs.get(&key);
                    let active = armed_rel.as_deref() == Some(item.rel_path.as_str());
                    self.svg_tile(
                        ("svg-recent-cell", slot_idx),
                        item,
                        tex,
                        cell_size,
                        preserve_colors,
                        active,
                        theme,
                        cx,
                    )
                })
            })
            .collect();

        let recent_section = library_recent_section(
            "svg-recent",
            recent_cells,
            cell_size,
            cols,
            gap,
            small_r,
            theme,
        );

        let header_extension = Frame::medium()
            .transparent()
            .col()
            .fill_width()
            .theme(theme.clone())
            .density(density)
            .child(top_row)
            .child(preserve_row)
            .child(recent_section)
            .into_any_element();

        let query = self.custom_svg.search_query.trim().to_ascii_lowercase();
        let search_active = !query.is_empty();
        let groups = self.custom_svg.library.groups().to_vec();
        let collapsed = self.custom_svg.library.settings.collapsed_groups.clone();

        let header_h = sizes.button_sm;
        let row_stride = cell_size + gap;
        let scroll_top = (-self.custom_svg.grid_scroll.offset().y.as_f32()).max(0.0);
        let viewport_h = window.viewport_size().height.as_f32().max(400.0);
        let view_start = scroll_top;
        let view_end = scroll_top + viewport_h;
        let mut cursor_y = 0.0_f32;
        let mut requested_thumbs = HashSet::new();

        let has_exportable_selection = !self.svg_exportable_selection_ids().is_empty();
        let mut sections: Vec<AnyElement> = Vec::new();
        for (group_idx, group) in groups.iter().enumerate() {
            let group_matches = search_active && group.name.to_ascii_lowercase().contains(&query);
            let filtered: Vec<&CustomSvgItem> = if search_active && !group_matches {
                group
                    .items
                    .iter()
                    .filter(|item| item.display_name.to_ascii_lowercase().contains(&query))
                    .collect()
            } else {
                group.items.iter().collect()
            };
            if search_active && !group_matches && filtered.is_empty() {
                continue;
            }

            let edge_opacity = ScrollEdgeOpacity::vertical(
                &self.custom_svg.grid_scroll,
                theme,
                SurfaceKind::Panel,
            );
            let is_collapsed = !search_active && collapsed.contains(&group.name);
            let group_name_toggle = group.name.clone();
            let header_y = cursor_y;
            let header_op = edge_opacity.content_span_opacity(header_y, header_y + header_h);
            let raw_header = svg_collection_header(
                ("svg-group-header", group_idx),
                &group.name,
                filtered.len(),
                is_collapsed,
                has_exportable_selection,
                header_h,
                gap,
                small_r,
                sizes.icon_small,
                theme,
                density,
                move |this, _| {
                    this.custom_svg
                        .library
                        .toggle_group_collapsed(&group_name_toggle);
                },
                cx,
            );
            let header: AnyElement = if header_op < 0.999 {
                div().w_full().opacity(header_op).child(raw_header).into_any_element()
            } else {
                raw_header
            };

            cursor_y += header_h + gap;

            let body: AnyElement = if is_collapsed {
                div().w_full().h(px(0.0)).into_any_element()
            } else if filtered.is_empty() {
                let empty_h = header_h;
                cursor_y += empty_h + gap;
                div()
                    .w_full()
                    .h(px(empty_h))
                    .px(px(gap))
                    .flex()
                    .items_center()
                    .child(
                        UiText::new("Empty — select shapes & click +")
                            .xs()
                            .muted()
                            .truncate()
                            .theme(theme.clone()),
                    )
                    .into_any_element()
            } else {
                let total_rows = filtered.len().div_ceil(cols);
                let total_height = total_rows as f32 * row_stride;
                let (start_row, end_row) = library_visible_row_range(
                    view_start,
                    view_end,
                    cursor_y,
                    total_rows,
                    row_stride,
                    SVG_GRID_BUFFER_ROWS,
                );

                let top_spacer = start_row as f32 * row_stride;
                let bottom_spacer = (total_rows.saturating_sub(end_row)) as f32 * row_stride;
                let section_rows_y = cursor_y;
                let spacer_gap = if top_spacer > 0.0 { gap } else { 0.0 };
                let rows_col = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(gap))
                    .when(top_spacer > 0.0, |el| el.child(div().h(px(top_spacer))))
                    .children((start_row..end_row).map(|row_idx| {
                        let start_idx = row_idx * cols;
                        let end_idx = (start_idx + cols).min(filtered.len());
                        let row_top = section_rows_y + row_idx as f32 * row_stride + spacer_gap;
                        let row_op = edge_opacity.content_span_opacity(row_top, row_top + cell_size);
                        let mut row_el = div()
                            .id(("svg-grid-row", group_idx * 100_000 + row_idx))
                            .w_full()
                            .h(px(cell_size))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(gap));
                        if row_op < 0.999 {
                            row_el = row_el.opacity(row_op);
                        }
                        for (col_idx, item) in filtered[start_idx..end_idx].iter().enumerate() {
                            let key = SvgThumbKey {
                                rel_path: item.rel_path.clone(),
                                mtime_secs: item.mtime_secs,
                                tint: thumb_tint,
                            };
                            if requested_thumbs.insert(key.clone()) {
                                self.custom_svg.thumbs.request(key.clone(), &item.abs_path);
                            }
                            let tex = self.custom_svg.thumbs.get(&key);
                            let active = armed_rel.as_deref() == Some(item.rel_path.as_str());
                            let cell_id = group_idx * 1_000_000 + start_idx + col_idx;
                            row_el = row_el.child(self.svg_tile(
                                ("svg-grid-cell", cell_id),
                                item,
                                tex,
                                cell_size,
                                preserve_colors,
                                active,
                                theme,
                                cx,
                            ));
                        }
                        row_el
                    }))
                    .when(bottom_spacer > 0.0, |el| {
                        el.child(div().h(px(bottom_spacer)))
                    });

                cursor_y += total_height + gap;
                rows_col.into_any_element()
            };

            sections.push(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(gap))
                    .child(header)
                    .child(body)
                    .into_any_element(),
            );
        }

        let scroll_content = if sections.is_empty() {
            let (title, subtitle) = if groups.is_empty() {
                (
                    "No custom SVGs yet",
                    "Click + to create a collection or open ⋮ → Open Folder",
                )
            } else {
                ("No matching SVGs", "Try a different search term")
            };
            library_empty_state(title, subtitle, gap, sizes.bar, theme)
        } else {
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(gap))
                .children(sections)
                .into_any_element()
        };

        let body = library_scrollable_body(
            "svg-custom-grid-scroll",
            "svg-custom-grid-scrollbar",
            &self.custom_svg.grid_scroll,
            scroll_content,
            theme,
            density,
        );

        (header_extension, body)
    }

    #[allow(clippy::too_many_arguments)]
    fn svg_tile(
        &self,
        id: (&'static str, usize),
        item: &CustomSvgItem,
        tex: Option<Arc<RenderImage>>,
        cell_size: f32,
        preserve_colors: bool,
        active: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let small_r = px(theme.frame.radius(FrameTier::Small));
        let hover_bg = to_hsla(theme.button_hover_bg());
        let active_bg = to_hsla(theme.button_active_bg());
        let border_col = to_hsla(if active {
            theme.accent
        } else {
            theme.border.opacity(0.6)
        });
        let rel_path = item.rel_path.clone();
        let display_name = item.display_name.clone();
        let has_tex = tex.is_some();
        let drag_payload = DragSvgAsset {
            rel_path: item.rel_path.clone(),
            display_name: item.display_name.clone(),
            preserve_colors,
            preview: tex.clone(),
        };
        let view = cx.entity();

        div()
            .id(id)
            .w(px(cell_size))
            .h(px(cell_size))
            .p(px(4.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(small_r)
            .border_1()
            .border_color(border_col)
            .bg(if active {
                active_bg
            } else {
                to_hsla(gpui_duckx::Color::TRANSPARENT)
            })
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .tooltip({
                let tip = display_name.clone();
                let tip_theme = theme.clone();
                move |_, cx| {
                    Tooltip::new(tip.clone())
                        .theme(tip_theme.clone())
                        .into_view(cx)
                }
            })
            .on_drag(drag_payload, |drag, _, _, cx| cx.new(|_| drag.clone()))
            .on_mouse_down(MouseButton::Left, {
                let view = view.clone();
                let rel = rel_path.clone();
                move |_, window, cx| {
                    cx.stop_propagation();
                    let rel = rel.clone();
                    view.update(cx, |this, cx| {
                        this.arm_svg_placement(&rel, preserve_colors, window, cx);
                    });
                }
            })
            .on_mouse_down(MouseButton::Right, {
                let rel = rel_path.clone();
                let display = display_name.clone();
                let group = group_name_from_rel_path(&rel_path);
                move |ev, _, cx| {
                    cx.stop_propagation();
                    let pos = ev.position;
                    let target = SvgLibraryMenuTarget::Item {
                        rel_path: rel.clone(),
                        group_name: group.clone(),
                        display_name: display.clone(),
                    };
                    view.update(cx, |this, cx| {
                        this.open_svg_library_context_menu(pos, target, cx);
                    });
                }
            })
            .when_some(tex, |el, texture| {
                let edge_pad = gpu_image_edge_pad(&texture);
                el.child(
                    ClampedImage::new(texture)
                        .edge_pad(edge_pad)
                        .object_fit(ObjectFit::Contain),
                )
            })
            .when(!has_tex, |el| {
                el.child(
                    Icon::new("vector")
                        .size(px(16.0))
                        .color(theme.text.muted)
                        .theme(theme.clone()),
                )
            })
            .into_any_element()
    }

    pub(super) fn arm_svg_placement(
        &mut self,
        rel_path: &str,
        preserve_colors: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.custom_svg.library.item(rel_path).cloned() else {
            self.show_toast(SnackbarKind::Warning, "SVG file not found", cx);
            return;
        };
        let Ok(bytes) = fs::read(&item.abs_path) else {
            self.show_toast(SnackbarKind::Error, "Could not read SVG file", cx);
            return;
        };
        if bytes.is_empty() || bytes.len() > MAX_SVG_BYTES {
            self.show_toast(SnackbarKind::Warning, "SVG file is empty or too large", cx);
            return;
        }
        let Some((iw, ih)) = svg_intrinsic_size(&bytes) else {
            self.show_toast(SnackbarKind::Warning, "Invalid SVG file", cx);
            return;
        };
        let (layout_w, layout_h) = fit_svg_edge(iw, ih, SVG_DEFAULT_LONG_EDGE);
        let color = DEFAULT_STROKE;
        let tint = (!preserve_colors).then(|| rgba_to_u8(color));
        let preview = rasterize_svg_thumbnail_bgra(&bytes, 128, tint)
            .and_then(|(w, h, bgra)| upload_bgra(w, h, bgra));

        self.cancel_asset_placements();
        self.nodes.close_popovers();
        self.drag = None;
        self.custom_svg.placing = Some(PendingSvgPlace {
            rel_path: item.rel_path,
            display_name: item.display_name.clone(),
            bytes,
            layout_w,
            layout_h,
            preserve_colors,
            color,
            preview,
        });
        let cursor = window.mouse_position();
        self.placement_cursor = Some(Vec2::new(cursor.x.as_f32(), cursor.y.as_f32()));
        self.set_tool("select", window, cx);
        self.show_toast(
            SnackbarKind::Info,
            format!("Selected \"{}\". Click canvas to place.", item.display_name),
            cx,
        );
        cx.notify();
    }

    pub(super) fn complete_svg_place(
        &mut self,
        screen: Vec2,
        keep_armed: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.custom_svg.placing.take() else {
            return;
        };
        let world = self.session.context().viewport().screen_to_world(screen);
        let origin = Vec2::new(
            world.x - pending.layout_w * 0.5,
            world.y - pending.layout_h * 0.5,
        );
        let res = self.session.exec(AddObject {
            name: pending.display_name.clone(),
            object: NewObject::Svg {
                width: pending.layout_w,
                height: pending.layout_h,
                color: pending.color,
                preserve_colors: pending.preserve_colors,
                bytes: pending.bytes.clone(),
            },
            transform: Transform2D {
                translation: origin,
                ..Transform2D::IDENTITY
            },
            parent: None,
        });
        if res.is_done() {
            self.custom_svg.library.note_used(&pending.rel_path);
            self.session.set_tool(ToolKind::Select);
        } else {
            self.show_toast(SnackbarKind::Error, "Couldn't place SVG", cx);
        }
        if keep_armed {
            self.custom_svg.placing = Some(pending);
        }
        cx.notify();
    }

    pub(super) fn svg_place_overlay(&self, theme: &Theme) -> Option<AnyElement> {
        let place = self.custom_svg.placing.as_ref()?;
        let cursor = self.placement_cursor?;
        let zoom = self.session.context().viewport().zoom();
        let bounds =
            centered_placement_bounds(cursor, Vec2::new(place.layout_w, place.layout_h), zoom);
        let accent = to_hsla(theme.accent);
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
                        .border_1()
                        .border_dashed()
                        .border_color(accent)
                        .overflow_hidden()
                        .when_some(place.preview.clone(), |el, image| {
                            let edge_pad = gpu_image_edge_pad(&image);
                            el.child(
                                ClampedImage::new(image)
                                    .edge_pad(edge_pad)
                                    .object_fit(ObjectFit::Contain)
                                    .opacity(0.92),
                            )
                        }),
                )
                .into_any_element(),
        )
    }

    pub(super) fn handle_svg_drop(
        &mut self,
        drag: &DragSvgAsset,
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
        let Some(item) = self.custom_svg.library.item(&drag.rel_path).cloned() else {
            return;
        };
        let screen = Vec2::new(cursor.x.as_f32(), cursor.y.as_f32());
        let world = self.session.context().viewport().screen_to_world(screen);
        if self.place_svg_from_file(
            &item.abs_path,
            Some(&item.rel_path),
            world,
            drag.preserve_colors,
            cx,
        ) {
            self.custom_svg.placing = None;
            self.set_tool("select", window, cx);
            self.focus.focus(window, cx);
        }
    }

    pub(super) fn place_svg_from_file(
        &mut self,
        abs_path: &Path,
        rel_path: Option<&str>,
        world_center: Vec2,
        preserve_colors: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Ok(bytes) = fs::read(abs_path) else {
            self.show_toast(SnackbarKind::Error, "Could not read SVG file", cx);
            return false;
        };
        let Some((w, h)) = validated_svg_layout_size(&bytes, SVG_DEFAULT_LONG_EDGE) else {
            self.show_toast(SnackbarKind::Warning, "Invalid or empty SVG file", cx);
            return false;
        };
        let name = abs_path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("SVG")
            .to_string();
        let origin = Vec2::new(world_center.x - w * 0.5, world_center.y - h * 0.5);
        if self
            .session
            .exec(AddObject {
                name,
                object: NewObject::Svg {
                    width: w,
                    height: h,
                    color: DEFAULT_STROKE,
                    preserve_colors,
                    bytes,
                },
                transform: Transform2D {
                    translation: origin,
                    ..Transform2D::IDENTITY
                },
                parent: None,
            })
            .is_done()
        {
            if let Some(rel) = rel_path {
                self.custom_svg.library.note_used(rel);
            }
            cx.notify();
            true
        } else {
            self.show_toast(SnackbarKind::Error, "Couldn't place SVG", cx);
            false
        }
    }

    pub(crate) fn edit_active_svg(
        &mut self,
        coalesce: bool,
        cx: &mut Context<Self>,
        mut mutate: impl FnMut(&mut duckx_core::Svg),
    ) {
        let Some(active) = self.session.context().selection().active() else {
            return;
        };
        let ids = self
            .uniform_selected_ids(|payload| matches!(payload, Payload::Svg(_)))
            .unwrap_or_else(|| vec![active]);
        let mut updates = Vec::new();
        for id in ids {
            let Some(Payload::Svg(mut svg)) = self.session.document().object_payload(id) else {
                continue;
            };
            let before = svg.clone();
            mutate(&mut svg);
            if svg != before {
                updates.push((id, Payload::Svg(svg)));
            }
        }
        self.commit_style_updates(updates, coalesce, cx);
    }

    pub(crate) fn edit_active_image(
        &mut self,
        coalesce: bool,
        cx: &mut Context<Self>,
        mut mutate: impl FnMut(&mut duckx_core::Image),
    ) {
        let Some(active) = self.session.context().selection().active() else {
            return;
        };
        let ids = self
            .uniform_selected_ids(|payload| matches!(payload, Payload::Image(_)))
            .unwrap_or_else(|| vec![active]);
        let mut updates = Vec::new();
        for id in ids {
            let Some(Payload::Image(mut image)) = self.session.document().object_payload(id) else {
                continue;
            };
            let before = image.clone();
            mutate(&mut image);
            image.opacity = duckx_core::Image::clamp_opacity(image.opacity);
            if image != before {
                updates.push((id, Payload::Image(image)));
            }
        }
        self.commit_style_updates(updates, coalesce, cx);
    }

    pub(crate) fn convert_active_svg_to_paths(&mut self, svg_id: ObjectId, cx: &mut Context<Self>) {
        let Some(obj) = self.session.document().object(svg_id) else {
            return;
        };
        let transform = obj.transform();
        let Some(Payload::Svg(svg)) = self.session.document().object_payload(svg_id) else {
            return;
        };
        let Some(bytes) = self.session.document().asset_bytes(svg.asset) else {
            self.show_toast(SnackbarKind::Error, "SVG asset data missing", cx);
            return;
        };
        let tint = (!svg.preserve_colors).then_some(svg.color);
        match svg_to_vector_in_world(&bytes, svg.width, svg.height, transform, tint) {
            Ok(imported) => {
                let skipped_count = imported.skipped.len();
                let count = imported.items.len();
                let res = self.session.exec(ConvertSvgToPaths {
                    svg_id,
                    items: imported.items,
                });
                match res {
                    OpResult::Done(_) => {
                        if skipped_count > 0 {
                            self.show_toast(
                                SnackbarKind::Warning,
                                format!(
                                    "Converted {count} path(s); unsupported features skipped ({skipped_count})"
                                ),
                                cx,
                            );
                        } else {
                            self.show_toast(
                                SnackbarKind::Info,
                                format!("Converted SVG to {count} editable path(s)"),
                                cx,
                            );
                        }
                        cx.notify();
                    }
                    OpResult::Rejected(_) => {
                        self.show_toast(SnackbarKind::Error, "Failed to convert SVG", cx);
                    }
                }
            }
            Err(err) => {
                self.show_toast(SnackbarKind::Error, err, cx);
            }
        }
    }
}

pub(super) fn validated_svg_layout_size(
    bytes: &[u8],
    default_long_edge: f32,
) -> Option<(f32, f32)> {
    if bytes.is_empty() || bytes.len() > MAX_SVG_BYTES {
        return None;
    }
    let tree = parse_svg_tree(bytes).ok()?;
    let size = tree.size();
    let iw = size.width();
    let ih = size.height();
    if !iw.is_finite() || !ih.is_finite() || iw <= 0.0 || ih <= 0.0 {
        return None;
    }
    Some(fit_svg_edge(iw, ih, default_long_edge))
}

pub(super) fn fit_svg_edge(width: f32, height: f32, target_long_edge: f32) -> (f32, f32) {
    let w = width.max(1.0);
    let h = height.max(1.0);
    let long = w.max(h);
    let scale = target_long_edge / long;
    ((w * scale).max(8.0), (h * scale).max(8.0))
}

fn core_rgba_from_theme(color: gpui_duckx::Color) -> Rgba {
    Rgba {
        r: color.r,
        g: color.g,
        b: color.b,
        a: color.a,
    }
}

pub(super) fn library_grid_metrics(density: Density) -> (f32, usize) {
    match density {
        Density::Desktop => (32.0, 5),
        Density::Touch => (38.0, 4),
    }
}

pub(super) fn library_visible_row_range(
    view_start: f32,
    view_end: f32,
    body_y: f32,
    total_rows: usize,
    row_stride: f32,
    buffer_rows: usize,
) -> (usize, usize) {
    let total_height = total_rows as f32 * row_stride;
    let body_end = body_y + total_height;
    if total_rows == 0 || body_end < view_start || body_y > view_end {
        return (0, 0);
    }
    let viewport_h = (view_end - view_start).max(row_stride);
    let rel_scroll = (view_start - body_y).max(0.0);
    let first_row = (rel_scroll / row_stride).floor().max(0.0) as usize;
    let start = first_row.saturating_sub(buffer_rows);
    let vis_rows = (viewport_h / row_stride).ceil() as usize + buffer_rows * 2;
    let end = (start + vis_rows).min(total_rows);
    (start, end)
}

pub(super) fn library_recent_section(
    id_prefix: &'static str,
    cells: Vec<Option<AnyElement>>,
    cell_size: f32,
    cols: usize,
    gap: f32,
    small_r: gpui::Pixels,
    theme: &Theme,
) -> AnyElement {
    let mut rows = Vec::new();
    let mut iter = cells.into_iter().enumerate();
    let mut row_idx = 0usize;
    loop {
        let chunk: Vec<(usize, Option<AnyElement>)> = iter.by_ref().take(cols.max(1)).collect();
        if chunk.is_empty() {
            break;
        }
        let mut row_el = div()
            .id((id_prefix, row_idx))
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(gap));
        for (slot_idx, cell) in chunk {
            match cell {
                Some(el) => row_el = row_el.child(el),
                None => {
                    row_el = row_el.child(
                        div()
                            .id((id_prefix, 10_000 + slot_idx))
                            .w(px(cell_size))
                            .h(px(cell_size))
                            .flex_shrink_0()
                            .rounded(small_r)
                            .border_1()
                            .border_dashed()
                            .border_color(to_hsla(theme.border)),
                    );
                }
            }
        }
        rows.push(row_el);
        row_idx += 1;
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(gap))
        .child(
            UiText::new("Recent Usage")
                .xs()
                .muted()
                .theme(theme.clone()),
        )
        .children(rows)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn svg_collection_header(
    id: (&'static str, usize),
    title: &str,
    count: usize,
    is_collapsed: bool,
    has_exportable_selection: bool,
    header_h: f32,
    gap: f32,
    small_r: gpui::Pixels,
    icon_size: f32,
    theme: &Theme,
    density: Density,
    on_toggle: impl Fn(&mut Editor, &mut Context<Editor>) + 'static,
    cx: &mut Context<Editor>,
) -> AnyElement {
    let chevron = if is_collapsed {
        "chevron-right"
    } else {
        "chevron-down"
    };
    let hover_bg = to_hsla(theme.button_hover_bg());
    let view = cx.entity();
    let group_name_add = title.to_string();
    let group_name_menu = title.to_string();
    let add_tip = if has_exportable_selection {
        format!("Save selected shapes as SVG into {title}")
    } else {
        format!("Import .svg into {title}")
    };
    let add_btn = div()
        .flex_shrink_0()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            Button::icon_square("plus")
                .id(SharedString::from(format!("svg-col-add-{}", id.1)))
                .ghost()
                .small()
                .tooltip(add_tip)
                .on_click({
                    let view = view.clone();
                    move |window, cx| {
                        let group = group_name_add.clone();
                        view.update(cx, |this, cx| {
                            this.on_svg_collection_add_click(&group, window, cx);
                        });
                    }
                })
                .theme(theme.clone())
                .density(density),
        );

    div()
        .id(id)
        .w_full()
        .h(px(header_h))
        .pl(px(gap))
        .pr(px(2.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(gap))
        .rounded(small_r)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .on_mouse_down(MouseButton::Left, {
            let view = view.clone();
            move |_, _, cx| {
                cx.stop_propagation();
                view.update(cx, |this, cx| {
                    on_toggle(this, cx);
                    cx.notify();
                });
            }
        })
        .on_mouse_down(MouseButton::Right, {
            let view = view.clone();
            move |ev, _, cx| {
                cx.stop_propagation();
                let pos = ev.position;
                let group = group_name_menu.clone();
                view.update(cx, |this, cx| {
                    this.open_svg_library_context_menu(
                        pos,
                        SvgLibraryMenuTarget::Collection { group_name: group },
                        cx,
                    );
                });
            }
        })
        .child(
            Icon::new(chevron)
                .size(px(icon_size))
                .color(theme.text.muted)
                .theme(theme.clone()),
        )
        .child(
            div().flex_1().min_w_0().child(
                UiText::new(title.to_string())
                    .xs()
                    .primary()
                    .truncate()
                    .theme(theme.clone()),
            ),
        )
        .child(
            UiText::new(count.to_string())
                .xs()
                .muted()
                .theme(theme.clone()),
        )
        .child(add_btn)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn library_group_header(
    id: (&'static str, usize),
    title: &str,
    count: usize,
    is_collapsed: bool,
    header_h: f32,
    gap: f32,
    small_r: gpui::Pixels,
    icon_size: f32,
    theme: &Theme,
    on_toggle: impl Fn(&mut Editor, &mut Context<Editor>) + 'static,
    cx: &mut Context<Editor>,
) -> AnyElement {
    let chevron = if is_collapsed {
        "chevron-right"
    } else {
        "chevron-down"
    };
    let hover_bg = to_hsla(theme.button_hover_bg());
    let view = cx.entity();
    div()
        .id(id)
        .w_full()
        .h(px(header_h))
        .px(px(gap))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(gap))
        .rounded(small_r)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
            view.update(cx, |this, cx| {
                on_toggle(this, cx);
                cx.notify();
            });
        })
        .child(
            Icon::new(chevron)
                .size(px(icon_size))
                .color(theme.text.muted)
                .theme(theme.clone()),
        )
        .child(
            div().flex_1().min_w_0().child(
                UiText::new(title.to_string())
                    .xs()
                    .primary()
                    .truncate()
                    .theme(theme.clone()),
            ),
        )
        .child(
            UiText::new(count.to_string())
                .xs()
                .muted()
                .theme(theme.clone()),
        )
        .into_any_element()
}

pub(super) fn library_empty_state(
    title: &str,
    subtitle: &str,
    gap: f32,
    pad_y: f32,
    theme: &Theme,
) -> AnyElement {
    div()
        .w_full()
        .py(px(pad_y))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(gap))
        .child(
            UiText::new(title.to_string())
                .xs()
                .muted()
                .theme(theme.clone()),
        )
        .child(
            UiText::new(subtitle.to_string())
                .xs()
                .muted()
                .theme(theme.clone()),
        )
        .into_any_element()
}

pub(super) struct RecommendedLibrary {
    pub(super) id: &'static str,
    pub(super) name: &'static str,
    pub(super) domain: &'static str,
    pub(super) description: &'static str,
    pub(super) url: &'static str,
}

const SVG_RECOMMENDED_LIBRARIES: &[RecommendedLibrary] = &[
    RecommendedLibrary {
        id: "svg-rec-tabler",
        name: "Tabler Icons",
        domain: "tabler.io",
        description: "5,900+ free MIT SVG icons",
        url: "https://tabler.io/icons",
    },
    RecommendedLibrary {
        id: "svg-rec-lucide",
        name: "Lucide Icons",
        domain: "lucide.dev",
        description: "Crisp open-source ISC SVG icons",
        url: "https://lucide.dev/icons",
    },
    RecommendedLibrary {
        id: "svg-rec-simple",
        name: "Simple Icons",
        domain: "simpleicons.org",
        description: "Free brand & product SVG logos",
        url: "https://simpleicons.org",
    },
    RecommendedLibrary {
        id: "svg-rec-svgrepo",
        name: "SVG Repo",
        domain: "svgrepo.com",
        description: "Open-licensed SVG vectors & icons",
        url: "https://www.svgrepo.com",
    },
    RecommendedLibrary {
        id: "svg-rec-heroicons",
        name: "Heroicons",
        domain: "heroicons.com",
        description: "Hand-crafted MIT UI SVG icons",
        url: "https://heroicons.com",
    },
];

#[allow(clippy::too_many_arguments)]
pub(super) fn library_more_menu_popover(
    id_prefix: &'static str,
    open: bool,
    theme: &Theme,
    density: Density,
    on_toggle: impl Fn(&mut Editor, &mut Context<Editor>) + 'static,
    on_close: impl Fn(&mut Editor, &mut Context<Editor>) + 'static,
    on_open_folder: impl Fn(&mut Editor, &mut Context<Editor>) + 'static,
    extra_library_items: Vec<AnyElement>,
    libraries: &'static [RecommendedLibrary],
    cx: &mut Context<Editor>,
) -> AnyElement {
    let view = cx.entity();
    let sizes = theme.control_sizes(density);
    type EditorCallback = std::rc::Rc<dyn Fn(&mut Editor, &mut Context<Editor>)>;
    let close_cb: EditorCallback = std::rc::Rc::new(on_close);

    let trigger = Button::icon_square("dots-vertical")
        .id(SharedString::from(format!("{id_prefix}-more-btn")))
        .medium()
        .selected(open)
        .tooltip("Folder & Libraries")
        .on_click({
            let view = view.clone();
            move |_, cx| {
                view.update(cx, |this, cx| {
                    on_toggle(this, cx);
                    cx.notify();
                });
            }
        })
        .theme(theme.clone())
        .density(density);

    let open_folder_item = Button::list_row("Open Folder", "")
        .id(SharedString::from(format!("{id_prefix}-menu-open-folder")))
        .icon("folder-open")
        .ghost()
        .medium()
        .on_click({
            let view = view.clone();
            let close_cb = std::rc::Rc::clone(&close_cb);
            move |_, cx| {
                view.update(cx, |this, cx| {
                    close_cb(this, cx);
                    on_open_folder(this, cx);
                    cx.notify();
                });
            }
        })
        .theme(theme.clone())
        .density(density);

    let recommended_items = libraries.iter().map(|lib| {
        let url = lib.url;
        let view = view.clone();
        let close_cb = std::rc::Rc::clone(&close_cb);
        Button::list_row(lib.name, lib.domain)
            .id(lib.id)
            .icon("external-link")
            .ghost()
            .medium()
            .tooltip(lib.description)
            .on_click(move |_, cx| {
                cx.open_url(url);
                view.update(cx, |this, cx| {
                    close_cb(this, cx);
                    cx.notify();
                });
            })
            .theme(theme.clone())
            .density(density)
    });

    Popover::new(SharedString::from(format!("{id_prefix}-more-popover")))
        .trigger(trigger)
        .open(open)
        .placement(PopoverPlacement::BottomRight)
        .width(px(232.0))
        .col()
        .on_close({
            let view = view.clone();
            let close_cb = std::rc::Rc::clone(&close_cb);
            move |_, cx| {
                view.update(cx, |this, cx| {
                    close_cb(this, cx);
                    cx.notify();
                });
            }
        })
        .theme(theme.clone())
        .density(density)
        .child(open_folder_item)
        .child(Divider::horizontal().theme(theme.clone()))
        .child(
            div().px(px(sizes.inset_x_compact)).pt(px(2.0)).child(
                UiText::new("Recommended Libraries")
                    .xs()
                    .muted()
                    .theme(theme.clone()),
            ),
        )
        .children(extra_library_items)
        .children(recommended_items)
        .into_any_element()
}

pub(super) fn library_scrollable_body(
    scroll_id: &'static str,
    scrollbar_id: &'static str,
    handle: &ScrollHandle,
    content: impl IntoElement,
    theme: &Theme,
    density: Density,
) -> AnyElement {
    let rail_pad = theme.control_sizes(density).scrollbar + 4.0;
    Frame::medium()
        .transparent()
        .fill_width()
        .fill_height()
        .min_h_0()
        .theme(theme.clone())
        .density(density)
        .child(
            div()
                .relative()
                .w_full()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .rounded(px(theme.frame.radius(FrameTier::Small)))
                .child(
                    div()
                        .id(scroll_id)
                        .size_full()
                        .pr(px(rail_pad))
                        .overflow_y_scroll()
                        .track_scroll(handle)
                        .on_scroll(|_, window, cx| {
                            cx.stop_propagation();
                            window.refresh();
                        })
                        .child(content),
                )
                .child(
                    gpui_duckx::ScrollEdgeFade::vertical(handle)
                        .surface(SurfaceKind::Panel)
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    Scrollbar::vertical(scrollbar_id, handle)
                        .theme(theme.clone())
                        .density(density),
                ),
        )
        .into_any_element()
}
