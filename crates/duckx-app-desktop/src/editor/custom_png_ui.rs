//! Custom PNG Assets panel browser, Fluent Emoji 3D downloader, click-to-place ghost,
//! and drag-to-drop placement.

use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use duckx_core::{AddObject, NewObject, ToolKind, Transform2D, Vec2};
use gpui::prelude::*;
use gpui::{
    AnyElement, AppContext, Context, FocusHandle, InteractiveElement, IntoElement, MouseButton,
    ObjectFit, ParentElement, Render, RenderImage, ScrollHandle, StatefulInteractiveElement,
    Styled, Window, div, point, px,
};
use gpui_duckx::{
    Button, ClampedImage, Density, Elevation, Frame, FrameTier, Icon, ProgressBar,
    ScrollEdgeOpacity, SnackbarKind, SurfaceKind, Text as UiText, TextInput, Theme, Tooltip,
    chrome_layout, to_hsla,
};

use super::custom_svg_ui::{
    RecommendedLibrary, library_empty_state, library_grid_metrics, library_group_header,
    library_more_menu_popover, library_recent_section, library_scrollable_body,
    library_visible_row_range,
};
use super::{Editor, IMAGE_MAX, centered_placement_bounds, fit_edge, read_image};
use crate::custom_png::{
    CustomPngItem, CustomPngLibrary, FLUENT_EMOJI_3D_GROUP, FluentEmojiProgress,
    MAX_RECENT_CUSTOM_PNGS, PngThumbCache, PngThumbKey, decode_png_thumb_bgra,
    download_fluent_emoji_3d_blocking,
};
use crate::custom_svg::open_folder_in_file_manager;
use crate::images::{gpu_image_edge_pad, upload_bgra};
use crate::tasks::{TaskId, TaskKind};

const PNG_DRAG_PREVIEW_SIZE: f32 = 24.0;
const PNG_GRID_BUFFER_ROWS: usize = 4;

const PNG_RECOMMENDED_LIBRARIES: &[RecommendedLibrary] = &[
    RecommendedLibrary {
        id: "png-rec-openmoji",
        name: "OpenMoji",
        domain: "openmoji.org",
        description: "Open-source color emoji PNGs",
        url: "https://openmoji.org",
    },
    RecommendedLibrary {
        id: "png-rec-kenney",
        name: "Kenney Assets",
        domain: "kenney.nl",
        description: "CC0 game UI, icons & sticker PNGs",
        url: "https://kenney.nl/assets",
    },
    RecommendedLibrary {
        id: "png-rec-flaticon",
        name: "Flaticon",
        domain: "flaticon.com",
        description: "PNG icons and sticker packs",
        url: "https://www.flaticon.com",
    },
    RecommendedLibrary {
        id: "png-rec-opengameart",
        name: "OpenGameArt",
        domain: "opengameart.org",
        description: "Free CC0/open sprites & PNG assets",
        url: "https://opengameart.org",
    },
];

#[derive(Clone)]
pub(crate) struct DragPngAsset {
    pub(crate) rel_path: String,
    pub(crate) display_name: String,
    pub(crate) preview: Option<Arc<RenderImage>>,
}

impl Render for DragPngAsset {
    fn render(&mut self, _window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let (theme, density) = super::ui_theme(cx);
        let preview = self.preview.clone();
        let has_preview = preview.is_some();
        let name = self.display_name.clone();
        Frame::medium()
            .surface(SurfaceKind::Floating)
            .elevation(Elevation::Floating)
            .row()
            .theme(theme.clone())
            .density(density)
            .child(
                div()
                    .w(px(PNG_DRAG_PREVIEW_SIZE))
                    .h(px(PNG_DRAG_PREVIEW_SIZE))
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
                    .when(!has_preview, |el| {
                        el.child(
                            Icon::new("photo")
                                .size(px(16.0))
                                .color(theme.text.secondary)
                                .theme(theme.clone()),
                        )
                    }),
            )
            .child(UiText::new(name).xs().primary().nowrap().theme(theme))
    }
}

pub(crate) struct PendingPngPlace {
    pub(crate) rel_path: String,
    pub(crate) bytes: Vec<u8>,
    pub(crate) layout_w: f32,
    pub(crate) layout_h: f32,
    pub(crate) preview: Option<Arc<RenderImage>>,
}

pub(crate) struct FluentDownloadState {
    pub(crate) task_id: TaskId,
    pub(crate) status: String,
    pub(crate) fraction: f32,
}

pub(crate) struct CustomPngUiState {
    pub(crate) library: CustomPngLibrary,
    pub(crate) thumbs: PngThumbCache,
    pub(crate) search_query: String,
    pub(crate) search_focus: FocusHandle,
    pub(crate) grid_scroll: ScrollHandle,
    pub(crate) placing: Option<PendingPngPlace>,
    pub(crate) fluent_download: Option<FluentDownloadState>,
    pub(crate) menu_open: bool,
}

impl CustomPngUiState {
    pub(crate) fn new(focus_handle: FocusHandle) -> Self {
        Self {
            library: CustomPngLibrary::load(),
            thumbs: PngThumbCache::new(),
            search_query: String::new(),
            search_focus: focus_handle,
            grid_scroll: ScrollHandle::new(),
            placing: None,
            fluent_download: None,
            menu_open: false,
        }
    }

    pub(crate) fn close_popovers(&mut self) {
        self.menu_open = false;
    }

    pub(crate) fn reset_transient(&mut self) {
        self.placing = None;
        self.close_popovers();
    }

    pub(crate) fn is_placing(&self) -> bool {
        self.placing.is_some()
    }
}

impl Editor {
    pub(super) fn build_png_panel_parts(
        &mut self,
        window: &mut Window,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> (AnyElement, AnyElement) {
        if !self.is_zoom_settling() {
            self.custom_png.library.ensure_refreshed();
        }
        if self.custom_png.thumbs.poll_uploads(window) {
            self.request_task_pump(cx);
        }

        let sizes = theme.control_sizes(density);
        let gap = theme.frame.gap(FrameTier::Small);
        let small_r = px(theme.frame.radius(FrameTier::Small));
        let view = cx.entity();

        let search_input =
            TextInput::new("png-library-search", self.custom_png.search_query.clone())
                .icon("search")
                .placeholder("Search PNGs...")
                .clearable(true)
                .focus_handle(self.custom_png.search_focus.clone())
                .on_change({
                    let view = view.clone();
                    move |next, _, cx| {
                        view.update(cx, |this, cx| {
                            this.custom_png.search_query = next;
                            this.custom_png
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
                            if !this.custom_png.search_query.is_empty() {
                                this.custom_png.search_query.clear();
                                this.custom_png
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

        let query = self.custom_png.search_query.trim().to_ascii_lowercase();
        let search_active = !query.is_empty();
        let groups = self.custom_png.library.groups().to_vec();
        let fluent_installed = groups
            .iter()
            .any(|g| g.name == FLUENT_EMOJI_3D_GROUP && !g.items.is_empty());

        let fluent_downloading = self.custom_png.fluent_download.is_some();
        let fluent_trailing = if fluent_downloading {
            "Downloading…"
        } else if fluent_installed {
            "Update"
        } else {
            "Install"
        };
        let mut extra_library_items = Vec::new();
        extra_library_items.push(
            Button::list_row("Fluentui Emoji 3D", fluent_trailing)
                .id("png-menu-fluent-emoji-3d")
                .icon("download")
                .ghost()
                .medium()
                .disabled(fluent_downloading)
                .tooltip("Download Microsoft Fluent Emoji 3D PNG pack into your PNG folder")
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.custom_png.menu_open = false;
                            this.start_fluent_emoji_3d_download(cx);
                            cx.notify();
                        });
                    }
                })
                .theme(theme.clone())
                .density(density)
                .into_any_element(),
        );
        if let Some(dl) = &self.custom_png.fluent_download {
            extra_library_items.push(
                div()
                    .w_full()
                    .px(px(sizes.inset_x_compact))
                    .pb(px(2.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        UiText::new(dl.status.clone())
                            .xs()
                            .muted()
                            .truncate()
                            .theme(theme.clone()),
                    )
                    .child(
                        ProgressBar::new(dl.fraction)
                            .show_percent(false)
                            .theme(theme.clone())
                            .density(density),
                    )
                    .into_any_element(),
            );
        }

        let more_menu = library_more_menu_popover(
            "png-library",
            self.custom_png.menu_open,
            theme,
            density,
            |this, _| {
                this.custom_png.menu_open = !this.custom_png.menu_open;
                this.custom_svg.menu_open = false;
            },
            |this, _| {
                this.custom_png.menu_open = false;
            },
            |this, cx| {
                this.custom_png.library.invalidate();
                let dir = this.custom_png.library.root().to_path_buf();
                match open_folder_in_file_manager(&dir) {
                    Ok(()) => {
                        this.show_toast(SnackbarKind::Info, format!("Opened {}", dir.display()), cx)
                    }
                    Err(err) => this.show_toast(
                        SnackbarKind::Error,
                        format!("Could not open PNG folder: {err}"),
                        cx,
                    ),
                }
            },
            extra_library_items,
            PNG_RECOMMENDED_LIBRARIES,
            cx,
        );

        let top_row = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(gap))
            .child(div().flex_1().min_w_0().child(search_input))
            .child(more_menu);

        let fluent_progress_strip = self.custom_png.fluent_download.as_ref().map(|dl| {
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    UiText::new(dl.status.clone())
                        .xs()
                        .muted()
                        .truncate()
                        .theme(theme.clone()),
                )
                .child(
                    ProgressBar::new(dl.fraction)
                        .show_percent(false)
                        .theme(theme.clone())
                        .density(density),
                )
        });

        let recent_items = self.custom_png.library.recent_items();
        let (cell_size, cols) = library_grid_metrics(density);
        let armed_rel = self.custom_png.placing.as_ref().map(|p| p.rel_path.clone());

        let recent_cells: Vec<Option<AnyElement>> = (0..MAX_RECENT_CUSTOM_PNGS)
            .map(|slot_idx| {
                recent_items.get(slot_idx).map(|item| {
                    let key = PngThumbKey {
                        rel_path: item.rel_path.clone(),
                        mtime_secs: item.mtime_secs,
                    };
                    self.custom_png.thumbs.request(key.clone(), &item.abs_path);
                    let tex = self.custom_png.thumbs.get(&key);
                    let active = armed_rel.as_deref() == Some(item.rel_path.as_str());
                    self.png_tile(
                        ("png-recent-cell", slot_idx),
                        item,
                        tex,
                        cell_size,
                        active,
                        theme,
                        cx,
                    )
                })
            })
            .collect();

        let recent_section = library_recent_section(
            "png-recent",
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
            .when_some(fluent_progress_strip, |el, strip| el.child(strip))
            .child(recent_section)
            .into_any_element();

        let collapsed = self.custom_png.library.settings.collapsed_groups.clone();

        let header_h = sizes.button_sm;
        let row_stride = cell_size + gap;
        let scroll_top = (-self.custom_png.grid_scroll.offset().y.as_f32()).max(0.0);
        let viewport_h = window.viewport_size().height.as_f32().max(400.0);
        let view_start = scroll_top;
        let view_end = scroll_top + viewport_h;
        let mut cursor_y = 0.0_f32;
        let mut requested_thumbs = HashSet::new();

        let mut sections: Vec<AnyElement> = Vec::new();
        for (group_idx, group) in groups.iter().enumerate() {
            let group_matches = search_active && group.name.to_ascii_lowercase().contains(&query);
            let filtered: Vec<&CustomPngItem> = if search_active && !group_matches {
                group
                    .items
                    .iter()
                    .filter(|item| item.display_name.to_ascii_lowercase().contains(&query))
                    .collect()
            } else {
                group.items.iter().collect()
            };
            if filtered.is_empty() {
                continue;
            }

            let edge_opacity = ScrollEdgeOpacity::vertical(
                &self.custom_png.grid_scroll,
                theme,
                SurfaceKind::Floating,
            );
            let is_collapsed = !search_active && collapsed.contains(&group.name);
            let group_name_toggle = group.name.clone();
            let header_y = cursor_y;
            let header_op = edge_opacity.content_span_opacity(header_y, header_y + header_h);
            let raw_header = library_group_header(
                ("png-group-header", group_idx),
                &group.name,
                filtered.len(),
                is_collapsed,
                header_h,
                gap,
                small_r,
                sizes.icon_small,
                theme,
                move |this, _| {
                    this.custom_png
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
            } else {
                let total_rows = filtered.len().div_ceil(cols);
                let total_height = total_rows as f32 * row_stride;
                let (start_row, end_row) = library_visible_row_range(
                    view_start,
                    view_end,
                    cursor_y,
                    total_rows,
                    row_stride,
                    PNG_GRID_BUFFER_ROWS,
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
                            .id(("png-grid-row", group_idx * 100_000 + row_idx))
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
                            let key = PngThumbKey {
                                rel_path: item.rel_path.clone(),
                                mtime_secs: item.mtime_secs,
                            };
                            if requested_thumbs.insert(key.clone()) {
                                self.custom_png.thumbs.request(key.clone(), &item.abs_path);
                            }
                            let tex = self.custom_png.thumbs.get(&key);
                            let active = armed_rel.as_deref() == Some(item.rel_path.as_str());
                            let cell_id = group_idx * 1_000_000 + start_idx + col_idx;
                            row_el = row_el.child(self.png_tile(
                                ("png-grid-cell", cell_id),
                                item,
                                tex,
                                cell_size,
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
                    "No custom PNGs yet",
                    "Open ⋮ menu → Open Folder to add .png files",
                )
            } else {
                ("No matching PNGs", "Try a different search term")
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
            "png-custom-grid-scroll",
            "png-custom-grid-scrollbar",
            &self.custom_png.grid_scroll,
            scroll_content,
            theme,
            density,
        );

        (header_extension, body)
    }

    #[allow(clippy::too_many_arguments)]
    fn png_tile(
        &self,
        id: (&'static str, usize),
        item: &CustomPngItem,
        tex: Option<Arc<RenderImage>>,
        cell_size: f32,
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
        let preview_hint = tex.clone();
        let drag_payload = DragPngAsset {
            rel_path: item.rel_path.clone(),
            display_name: item.display_name.clone(),
            preview: tex.clone(),
        };
        let view = cx.entity();

        div()
            .id(id)
            .w(px(cell_size))
            .h(px(cell_size))
            .p(px(2.0))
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
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                let rel = rel_path.clone();
                let hint = preview_hint.clone();
                view.update(cx, |this, cx| {
                    this.arm_png_placement(&rel, hint, window, cx);
                });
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
                    Icon::new("photo")
                        .size(px(16.0))
                        .color(theme.text.muted)
                        .theme(theme.clone()),
                )
            })
            .into_any_element()
    }

    pub(super) fn arm_png_placement(
        &mut self,
        rel_path: &str,
        preview_hint: Option<Arc<RenderImage>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.custom_png.library.item(rel_path).cloned() else {
            self.show_toast(SnackbarKind::Warning, "PNG file not found", cx);
            return;
        };
        let Some((bytes, iw, ih)) = read_image(&item.abs_path) else {
            self.show_toast(SnackbarKind::Error, "Could not decode PNG file", cx);
            return;
        };
        let (layout_w, layout_h) = fit_edge(iw, ih, IMAGE_MAX);
        let preview = preview_hint.or_else(|| {
            decode_png_thumb_bgra(&item.abs_path, 128)
                .and_then(|(w, h, bgra)| upload_bgra(w, h, bgra))
        });

        self.cancel_asset_placements();
        self.nodes.close_popovers();
        self.drag = None;
        self.custom_png.placing = Some(PendingPngPlace {
            rel_path: item.rel_path,
            bytes,
            layout_w,
            layout_h,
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

    pub(super) fn complete_png_place(
        &mut self,
        screen: Vec2,
        keep_armed: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.custom_png.placing.take() else {
            return;
        };
        let world = self.session.context().viewport().screen_to_world(screen);
        let origin = Vec2::new(
            world.x - pending.layout_w * 0.5,
            world.y - pending.layout_h * 0.5,
        );
        let name = std::path::Path::new(&pending.rel_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Image")
            .to_string();
        let res = self.session.exec(AddObject {
            name,
            object: NewObject::Image {
                width: pending.layout_w,
                height: pending.layout_h,
                bytes: pending.bytes.clone(),
            },
            transform: Transform2D {
                translation: origin,
                ..Transform2D::IDENTITY
            },
            parent: None,
        });
        if res.is_done() {
            self.custom_png.library.note_used(&pending.rel_path);
            self.session.set_tool(ToolKind::Select);
        } else {
            self.show_toast(SnackbarKind::Error, "Couldn't place PNG", cx);
        }
        if keep_armed {
            self.custom_png.placing = Some(pending);
        }
        cx.notify();
    }

    pub(super) fn png_place_overlay(&self, theme: &Theme) -> Option<AnyElement> {
        let place = self.custom_png.placing.as_ref()?;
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

    pub(super) fn handle_png_drop(
        &mut self,
        drag: &DragPngAsset,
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
        let Some(item) = self.custom_png.library.item(&drag.rel_path).cloned() else {
            return;
        };
        let Some((bytes, iw, ih)) = read_image(&item.abs_path) else {
            self.show_toast(SnackbarKind::Error, "Could not decode PNG file", cx);
            return;
        };
        let (w, h) = fit_edge(iw, ih, IMAGE_MAX);
        let screen = Vec2::new(cursor.x.as_f32(), cursor.y.as_f32());
        let world_center = self.session.context().viewport().screen_to_world(screen);
        let origin = Vec2::new(world_center.x - w * 0.5, world_center.y - h * 0.5);
        if self
            .session
            .exec(AddObject {
                name: item.display_name,
                object: NewObject::Image {
                    width: w,
                    height: h,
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
            self.custom_png.library.note_used(&item.rel_path);
            self.custom_png.placing = None;
            self.set_tool("select", window, cx);
            self.focus.focus(window, cx);
            cx.notify();
        } else {
            self.show_toast(SnackbarKind::Error, "Couldn't place PNG", cx);
        }
    }

    pub(super) fn start_fluent_emoji_3d_download(&mut self, cx: &mut Context<Self>) {
        if self.custom_png.fluent_download.is_some() {
            return;
        }
        let (task_id, cancel_flag) = self.tasks.start(
            TaskKind::AssetDownload,
            "Fluent Emoji 3D",
            Some("Starting download…".to_string()),
            Some(0.0),
            true,
        );
        self.custom_png.fluent_download = Some(FluentDownloadState {
            task_id,
            status: "Starting download…".to_string(),
            fraction: 0.0,
        });
        self.request_task_pump(cx);
        cx.notify();

        enum DownloadMsg {
            Progress(FluentEmojiProgress),
            Finished(Result<usize, String>),
        }

        let png_root = self.custom_png.library.root().to_path_buf();
        let (tx, rx) = mpsc::channel::<DownloadMsg>();
        let worker_cancel = cancel_flag.clone();
        std::thread::Builder::new()
            .name("duckx-fluent-emoji-download".to_string())
            .spawn(move || {
                let result = download_fluent_emoji_3d_blocking(&png_root, &worker_cancel, |p| {
                    let _ = tx.send(DownloadMsg::Progress(p));
                });
                let _ = tx.send(DownloadMsg::Finished(result));
            })
            .ok();

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;

                let mut last_progress = None;
                let mut finished = None;
                loop {
                    match rx.try_recv() {
                        Ok(DownloadMsg::Progress(p)) => last_progress = Some(p),
                        Ok(DownloadMsg::Finished(res)) => {
                            finished = Some(res);
                            break;
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            finished = Some(Err("Download worker closed".to_string()));
                            break;
                        }
                    }
                }

                if let Some(progress) = last_progress {
                    let label = progress.label();
                    let fraction = progress.fraction();
                    let _ = this.update(cx, |this, cx| {
                        this.tasks
                            .update_progress(task_id, Some(fraction), Some(label.clone()));
                        if let Some(dl) = this.custom_png.fluent_download.as_mut()
                            && dl.task_id == task_id
                        {
                            dl.status = label;
                            dl.fraction = fraction;
                        }
                        cx.notify();
                    });
                }

                if let Some(result) = finished {
                    let was_cancelled = cancel_flag.load(Ordering::Relaxed);
                    let _ = this.update(cx, |this, cx| {
                        this.custom_png.fluent_download = None;
                        this.custom_png.library.invalidate();
                        this.custom_png.library.ensure_refreshed();
                        match result {
                            Ok(count) => {
                                this.tasks.complete(task_id, Some(format!("{count} icons")));
                                this.show_toast(
                                    SnackbarKind::Info,
                                    format!("Installed {count} Fluent Emoji 3D PNGs"),
                                    cx,
                                );
                            }
                            Err(_) if was_cancelled => {
                                this.tasks
                                    .mark_cancelled(task_id, Some("Cancelled".to_string()));
                                this.show_toast(
                                    SnackbarKind::Info,
                                    "Fluent Emoji 3D download cancelled",
                                    cx,
                                );
                            }
                            Err(err) => {
                                this.tasks.fail(task_id, err.clone());
                                this.show_toast(SnackbarKind::Error, err, cx);
                            }
                        }
                        this.request_task_pump(cx);
                        cx.notify();
                    });
                    break;
                }
            }
        })
        .detach();
    }
}
