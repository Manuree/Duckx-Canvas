//! Floating Copy Files modal UI built with `gpui-duckx` (`Modal`, Nested Curves,
//! theme tokens, `TextInput`, `NumberInput`, `Checkbox`, `Button`, `ContextMenu`).

use std::path::Path;

use duckx_core::{CopyFiles, CopyFilesMode, CopyFilesNodeStatus};
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, CursorStyle, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, SharedString, Styled, div, px, relative,
};
use gpui_duckx::{
    Button, Checkbox, Color, ContextMenu, ContextMenuItem, Density, Divider, Elevation, Frame,
    FrameTier, Icon, Modal, NumberInput, SurfaceKind, Text as UiText, TextInput, Theme, Tooltip,
    to_hsla,
};

use crate::copy_files::{
    COPY_FILES_MODAL_MIN_HEIGHT, COPY_FILES_MODAL_MIN_WIDTH, CopyFilesModalState, CopyFilesNode,
    CopyFilesSide, dominant_from_summary_status, summary_to_canvas,
};
use crate::editor::Editor;
use crate::tortoise_svn::TORTOISE_SVN_COMMANDS;

impl Editor {
    pub(crate) fn copy_files_modal_overlay(
        &self,
        viewport_size: gpui::Size<Pixels>,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.copy_files.modal.as_ref()?;
        if state.headless {
            return None;
        }

        let state = state.clone();
        let mut geom = state.geometry;
        geom.min_size = gpui::size(
            px(COPY_FILES_MODAL_MIN_WIDTH),
            px(COPY_FILES_MODAL_MIN_HEIGHT),
        );
        geom.clamp_to_viewport(viewport_size);

        let visible_nodes: Vec<(usize, CopyFilesNode)> = state
            .visible_nodes()
            .into_iter()
            .map(|(i, n)| (i, n.clone()))
            .collect();
        let visible_to_nodes: Vec<(usize, CopyFilesNode)> = state
            .visible_to_nodes()
            .into_iter()
            .map(|(i, n)| (i, n.clone()))
            .collect();

        let checked_count = state.from_nodes.iter().filter(|n| n.checked).count();
        let total_count = state.from_nodes.len();
        let summary_label =
            SharedString::from(format!("{checked_count} of {total_count} selected"));

        let is_column_resizing = state.from_name_column_drag.is_some();
        let name_column_width = state.from_name_column_width;
        let is_scanning = state.scanning;
        let is_copying = state.copying;
        let mode = state.mode;
        let from_summary_status = dominant_from_summary_status(&state.from_nodes);
        let from_modified_count = CopyFilesModalState::leaf_status_count(
            &state.from_nodes,
            CopyFilesNodeStatus::Modified,
        );
        let from_new_count = CopyFilesModalState::leaf_status_count(
            &state.from_nodes,
            CopyFilesNodeStatus::NewInFrom,
        );
        let from_older_count =
            CopyFilesModalState::leaf_status_count(&state.from_nodes, CopyFilesNodeStatus::Older);

        let row_height = px(28.0);
        let tree_row_stride = 28.0_f32;
        let tree_header_h = 26.0_f32;
        let tree_overscan = 6_usize;
        let tree_viewport_est = geom.size.height.as_f32();
        let tree_window = |scroll_offset_y: f32, total: usize| -> (usize, usize, f32, f32) {
            if total == 0 {
                return (0, 0, 0.0, 0.0);
            }
            let scroll_top = (-scroll_offset_y).max(0.0);
            let rows_scroll = (scroll_top - tree_header_h).max(0.0);
            let first_visible = (rows_scroll / tree_row_stride).floor() as usize;
            let start_row = first_visible.saturating_sub(tree_overscan);
            let rows_in_view =
                (tree_viewport_est / tree_row_stride).ceil() as usize + tree_overscan * 2;
            let end_row = (start_row + rows_in_view).min(total);
            let top_spacer = start_row as f32 * tree_row_stride;
            let total_height = total as f32 * tree_row_stride;
            (start_row, end_row, top_spacer, total_height)
        };

        let (from_start_row, from_end_row, from_top_spacer, from_total_height) = tree_window(
            self.copy_files.from_scroll_handle.offset().y.as_f32(),
            visible_nodes.len(),
        );
        let (to_start_row, to_end_row, to_top_spacer, to_total_height) = tree_window(
            self.copy_files.to_scroll_handle.offset().y.as_f32(),
            visible_to_nodes.len(),
        );

        let start_disabled =
            is_scanning || is_copying || state.from_path.is_empty() || state.to_path.is_empty();
        let modified_col_width = px(120.0);
        let status_col_width = px(40.0);
        let tree_list_pad_left = px(8.0);
        let name_divider_x = name_column_width;
        let modified_divider_x = name_divider_x + modified_col_width;

        let border_color = to_hsla(theme.border);
        let field_bg = to_hsla(theme.field.bg);
        let panel_bg = to_hsla(theme.panel.bg.with_alpha(theme.panel.opacity));
        let hover_bg = to_hsla(theme.button_hover_bg());
        let text_primary = to_hsla(theme.text.primary);
        let text_muted = to_hsla(theme.text.muted);
        let text_secondary = to_hsla(theme.text.secondary);
        let accent = to_hsla(theme.accent);
        let error_fg = to_hsla(theme.status.error);
        let scroll_track = to_hsla(theme.scrollbar.track);
        let scroll_thumb = to_hsla(theme.scrollbar.thumb);

        let status_dot_color = |status: CopyFilesNodeStatus| -> Option<Color> {
            match status {
                CopyFilesNodeStatus::Modified => Some(Color::hex(0x22c55e)),
                CopyFilesNodeStatus::NewInFrom => Some(Color::hex(0x06b6d4)),
                CopyFilesNodeStatus::Older => Some(Color::hex(0xf59e0b)),
                CopyFilesNodeStatus::Unchanged => None,
            }
        };

        let status_cell = move |status: CopyFilesNodeStatus| {
            let dot_color = status_dot_color(status);
            let mut cell = div()
                .w(status_col_width)
                .flex_shrink_0()
                .h_full()
                .flex()
                .items_center()
                .justify_center();
            if let Some(color) = dot_color {
                cell = cell.child(
                    div()
                        .w(px(8.0))
                        .h(px(8.0))
                        .rounded_full()
                        .bg(to_hsla(color)),
                );
            }
            cell
        };

        let status_header_cell = |side: CopyFilesSide, cx: &mut Context<Self>| {
            let id = match side {
                CopyFilesSide::From => "copy-files-status-hint-from",
                CopyFilesSide::To => "copy-files-status-hint-to",
            };
            let active = state.status_legend_side == Some(side);
            div()
                .w(status_col_width)
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Button::icon_square("info-circle")
                        .id(id)
                        .small()
                        .ghost()
                        .selected(active)
                        .tooltip("Status legend")
                        .on_click({
                            let view = cx.entity();
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    this.copy_files_modal_toggle_status_legend(side);
                                    cx.notify();
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density),
                )
        };

        let path_field = |side: CopyFilesSide,
                          value: SharedString,
                          scanning: bool,
                          cx: &mut Context<Self>| {
            let view = cx.entity();
            let prefix = match side {
                CopyFilesSide::From => "copy-files-from",
                CopyFilesSide::To => "copy-files-to",
            };
            let input = TextInput::new(format!("{prefix}-path-input"), value)
                .placeholder("Select directory")
                .compact()
                .on_change({
                    let view = view.clone();
                    move |next, _, cx| {
                        view.update(cx, |this, cx| {
                            let clean = SharedString::from(next.replace('\\', "/"));
                            match side {
                                CopyFilesSide::From => this.copy_files_modal_set_from_path(clean),
                                CopyFilesSide::To => this.copy_files_modal_set_to_path(clean),
                            }
                            cx.notify();
                        });
                    }
                })
                .on_submit({
                    let view = view.clone();
                    move |_, window, cx| {
                        view.update(cx, |this, cx| {
                            this.snapshot_copy_files_modal_to_widget(true);
                            this.refresh_copy_files_modal_scan(window, cx);
                        });
                    }
                })
                .theme(theme.clone())
                .density(density);

            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(theme.frame.gap(FrameTier::Small)))
                .child(
                    Button::icon_square("folder")
                        .id(format!("{prefix}-open"))
                        .compact()
                        .tooltip("Open folder")
                        .on_click({
                            let view = view.clone();
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    this.open_copy_files_modal_path(side, cx);
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                this.open_copy_files_path_context_menu(side, ev.position);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .child(input),
                )
                .child(
                    Button::icon_square("refresh")
                        .id(format!("{prefix}-refresh"))
                        .compact()
                        .disabled(scanning)
                        .tooltip("Rescan folders")
                        .on_click({
                            let view = view.clone();
                            move |window, cx| {
                                view.update(cx, |this, cx| {
                                    this.snapshot_copy_files_modal_to_widget(true);
                                    this.refresh_copy_files_modal_scan(window, cx);
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    Button::icon_square("dots")
                        .id(format!("{prefix}-browse"))
                        .compact()
                        .tooltip("Browse folder…")
                        .on_click({
                            let view = view.clone();
                            move |window, cx| {
                                view.update(cx, |this, cx| {
                                    this.pick_copy_files_modal_directory(side, window, cx);
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density),
                )
        };

        let status_filter_dot = |id: &'static str,
                                 color: Color,
                                 filter_status: CopyFilesNodeStatus,
                                 tooltip_title: &'static str,
                                 count: usize,
                                 cx: &mut Context<Self>| {
            let active = state.status_filter == Some(filter_status);
            let border = if active {
                to_hsla(color)
            } else {
                to_hsla(theme.button.border_idle)
            };
            let bg = if active {
                to_hsla(color.opacity(0.18))
            } else {
                to_hsla(theme.button.bg)
            };
            div()
                .id(id)
                .h(px(22.0))
                .px(px(6.0))
                .flex()
                .items_center()
                .gap(px(4.0))
                .rounded(px(theme.frame.radius(FrameTier::Small)))
                .border_1()
                .border_color(border)
                .bg(bg)
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .tooltip(move |_, cx| {
                    Tooltip::new(tooltip_title)
                        .description("Filter by status")
                        .theme(Theme::clone(&cx.global::<gpui_duckx::UiTheme>().theme))
                        .into_view(cx)
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.copy_files_modal_toggle_status_filter(filter_status);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .w(px(8.0))
                        .h(px(8.0))
                        .rounded_full()
                        .bg(to_hsla(color)),
                )
                .when(count > 0, |cell| {
                    cell.child(
                        div()
                            .text_xs()
                            .text_color(if active { to_hsla(color) } else { text_muted })
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(SharedString::from(format!("{count}"))),
                    )
                })
        };

        let from_header = {
            let mut header = div().h(px(20.0)).flex().items_center().gap(px(6.0)).child(
                UiText::new("FROM")
                    .xs()
                    .semibold()
                    .muted()
                    .theme(theme.clone()),
            );
            if let Some(summary) = from_summary_status {
                let canvas_summary = summary_to_canvas(summary);
                header = header.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            div()
                                .w(px(8.0))
                                .h(px(8.0))
                                .rounded_full()
                                .bg(to_hsla(canvas_summary.dot_color())),
                        )
                        .child(
                            UiText::new(canvas_summary.label())
                                .xs()
                                .muted()
                                .theme(theme.clone()),
                        ),
                );
            }
            header
        };

        let mode_pill = |label: &'static str, this_mode: CopyFilesMode, cx: &mut Context<Self>| {
            let selected = mode == this_mode;
            Button::new(label)
                .id(SharedString::from(format!("copy-files-mode-{label}")))
                .compact()
                .selected(selected)
                .on_click({
                    let view = cx.entity();
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.copy_files_modal_set_mode(this_mode);
                            cx.notify();
                        });
                    }
                })
                .theme(theme.clone())
                .density(density)
        };

        let from_rows_elements = visible_nodes
            .iter()
            .skip(from_start_row)
            .take(from_end_row.saturating_sub(from_start_row))
            .map(|(idx, node)| {
                let idx = *idx;
                let indent = px(8.0 + node.depth as f32 * 14.0);
                let is_dir = node.is_dir;
                let checked = node.checked;
                let expanded = node.expanded;
                let progress = node.progress;
                let row_icon = if is_dir {
                    if expanded { "folder-open" } else { "folder" }
                } else {
                    "file"
                };
                let check_border = if checked {
                    accent
                } else {
                    to_hsla(theme.text.muted)
                };
                let check_fill = if checked {
                    accent
                } else {
                    gpui::transparent_black()
                };
                let tooltip_name = node.name.clone();

                div()
                    .id(("copy-files-from-row", idx as u64))
                    .relative()
                    .h(row_height)
                    .flex()
                    .items_center()
                    .text_sm()
                    .text_color(text_primary)
                    .hover(move |s| s.bg(hover_bg))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            this.open_copy_files_from_context_menu(idx, ev.position);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .tooltip(move |_, cx| {
                        Tooltip::new(tooltip_name.clone())
                            .frame_tier(FrameTier::Small)
                            .into_view(cx)
                    })
                    .child(
                        div()
                            .w(name_column_width)
                            .flex_shrink_0()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .pl(indent)
                            .child(
                                div()
                                    .w(px(14.0))
                                    .h(px(14.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(is_dir, |d| {
                                        d.cursor_pointer()
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    this.copy_files_modal_toggle_expand(idx);
                                                    cx.stop_propagation();
                                                    cx.notify();
                                                }),
                                            )
                                            .child(
                                                Icon::new(if expanded {
                                                    "chevron-down"
                                                } else {
                                                    "chevron-right"
                                                })
                                                .size(px(12.0))
                                                .color(theme.text.muted)
                                                .theme(theme.clone()),
                                            )
                                    }),
                            )
                            .child(
                                div()
                                    .w(px(16.0))
                                    .h(px(16.0))
                                    .rounded(px(4.0))
                                    .border_1()
                                    .border_color(check_border)
                                    .bg(check_fill)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                            if ev.modifiers.shift {
                                                this.copy_files_modal_shift_toggle_check(idx);
                                            } else {
                                                this.copy_files_modal_toggle_check(idx);
                                            }
                                            cx.stop_propagation();
                                            cx.notify();
                                        }),
                                    )
                                    .when(checked, |cell| {
                                        cell.child(
                                            Icon::new("check")
                                                .size(px(12.0))
                                                .color(Color::hex(0xffffff))
                                                .theme(theme.clone()),
                                        )
                                    }),
                            )
                            .child(
                                Icon::new(row_icon)
                                    .size(px(14.0))
                                    .color(theme.text.secondary)
                                    .theme(theme.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_x_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(node.name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .w(modified_col_width)
                            .flex_shrink_0()
                            .px(px(8.0))
                            .min_w_0()
                            .overflow_x_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_xs()
                            .text_color(text_muted)
                            .child(node.modified_label.clone()),
                    )
                    .child(status_cell(node.status))
                    .child(div().flex_1())
                    .when_some(progress, |row, p| {
                        row.child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom_0()
                                .h(px(2.0))
                                .bg(border_color)
                                .child(div().h_full().w(relative(p)).bg(accent)),
                        )
                    })
            })
            .collect::<Vec<_>>();

        let to_rows_elements = visible_to_nodes
            .iter()
            .skip(to_start_row)
            .take(to_end_row.saturating_sub(to_start_row))
            .map(|(idx, node)| {
                let idx = *idx;
                let indent = px(8.0 + node.depth as f32 * 14.0);
                let is_dir = node.is_dir;
                let expanded = node.expanded;
                let row_icon = if is_dir {
                    if expanded { "folder-open" } else { "folder" }
                } else {
                    "file"
                };
                let tooltip_name = node.name.clone();

                div()
                    .id(("copy-files-to-row", idx as u64))
                    .h(row_height)
                    .flex()
                    .items_center()
                    .text_sm()
                    .text_color(text_primary)
                    .hover(move |s| s.bg(hover_bg))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            this.open_copy_files_to_context_menu(idx, ev.position);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .tooltip(move |_, cx| {
                        Tooltip::new(tooltip_name.clone())
                            .frame_tier(FrameTier::Small)
                            .into_view(cx)
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .pl(indent)
                            .child(
                                div()
                                    .w(px(14.0))
                                    .h(px(14.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(is_dir, |d| {
                                        d.cursor_pointer()
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    this.copy_files_modal_toggle_to_expand(idx);
                                                    cx.stop_propagation();
                                                    cx.notify();
                                                }),
                                            )
                                            .child(
                                                Icon::new(if expanded {
                                                    "chevron-down"
                                                } else {
                                                    "chevron-right"
                                                })
                                                .size(px(12.0))
                                                .color(theme.text.muted)
                                                .theme(theme.clone()),
                                            )
                                    }),
                            )
                            .child(
                                Icon::new(row_icon)
                                    .size(px(14.0))
                                    .color(theme.text.secondary)
                                    .theme(theme.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_x_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(node.name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .w(modified_col_width)
                            .flex_shrink_0()
                            .px(px(8.0))
                            .min_w_0()
                            .overflow_x_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_xs()
                            .text_color(text_muted)
                            .child(node.modified_label.clone()),
                    )
                    .child(status_cell(node.status))
            })
            .collect::<Vec<_>>();

        let from_tree_scrollbar = {
            let handle = self.copy_files.from_scroll_handle.clone();
            let max_off = handle.max_offset().y.as_f32();
            let cur_y = (-handle.offset().y.as_f32()).max(0.0);
            let show = max_off > 0.5;
            show.then(|| {
                let content_h = (from_total_height + tree_header_h).max(1.0);
                let ratio = ((content_h - max_off) / content_h).clamp(0.08, 1.0);
                let top_ratio = (cur_y / content_h).clamp(0.0, 1.0 - ratio);
                div()
                    .absolute()
                    .top(px(tree_header_h))
                    .bottom_0()
                    .right(px(2.0))
                    .w(px(6.0))
                    .rounded_full()
                    .bg(scroll_track)
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top(relative(top_ratio))
                            .h(relative(ratio))
                            .rounded_full()
                            .bg(scroll_thumb),
                    )
            })
        };

        let to_tree_scrollbar = {
            let handle = self.copy_files.to_scroll_handle.clone();
            let max_off = handle.max_offset().y.as_f32();
            let cur_y = (-handle.offset().y.as_f32()).max(0.0);
            let show = max_off > 0.5;
            show.then(|| {
                let content_h = (to_total_height + tree_header_h).max(1.0);
                let ratio = ((content_h - max_off) / content_h).clamp(0.08, 1.0);
                let top_ratio = (cur_y / content_h).clamp(0.0, 1.0 - ratio);
                div()
                    .absolute()
                    .top(px(tree_header_h))
                    .bottom_0()
                    .right(px(2.0))
                    .w(px(6.0))
                    .rounded_full()
                    .bg(scroll_track)
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top(relative(top_ratio))
                            .h(relative(ratio))
                            .rounded_full()
                            .bg(scroll_thumb),
                    )
            })
        };

        let from_column = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .pr(px(10.0))
            .child(from_header)
            .child(div().pr(px(14.0)).child(path_field(
                CopyFilesSide::From,
                state.from_path.clone(),
                is_scanning,
                cx,
            )))
            .child(
                div()
                    .h(px(24.0))
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        Button::icon_square("select-all")
                            .id("copy-files-select-all")
                            .compact()
                            .tooltip("Select all")
                            .tooltip_description("Check every file and folder in FROM")
                            .on_click({
                                let view = cx.entity();
                                move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        this.copy_files_modal_select_all();
                                        cx.notify();
                                    });
                                }
                            })
                            .theme(theme.clone())
                            .density(density),
                    )
                    .child(
                        Button::icon_square("deselect")
                            .id("copy-files-deselect-all")
                            .compact()
                            .tooltip("Deselect all")
                            .tooltip_description("Uncheck every file and folder in FROM")
                            .on_click({
                                let view = cx.entity();
                                move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        this.copy_files_modal_deselect_all();
                                        cx.notify();
                                    });
                                }
                            })
                            .theme(theme.clone())
                            .density(density),
                    )
                    .child(
                        Button::icon_square("list-check")
                            .id("copy-files-from-selected-only")
                            .compact()
                            .selected(state.from_selected_only)
                            .tooltip("Selected only")
                            .tooltip_description("Show only checked entries")
                            .on_click({
                                let view = cx.entity();
                                move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        this.copy_files_modal_toggle_from_selected_only();
                                        cx.notify();
                                    });
                                }
                            })
                            .theme(theme.clone())
                            .density(density),
                    )
                    .child(
                        Button::icon_square("file-spark")
                            .id("copy-files-auto-select-new")
                            .compact()
                            .selected(state.auto_select_new)
                            .tooltip("Auto-select new")
                            .tooltip_description("Automatically check new FROM files after rescan")
                            .on_click({
                                let view = cx.entity();
                                move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        this.copy_files_modal_toggle_auto_select_new();
                                        cx.notify();
                                    });
                                }
                            })
                            .theme(theme.clone())
                            .density(density),
                    )
                    .child(status_filter_dot(
                        "copy-files-filter-modified",
                        Color::hex(0x22c55e),
                        CopyFilesNodeStatus::Modified,
                        "Modified — newer in FROM",
                        from_modified_count,
                        cx,
                    ))
                    .child(status_filter_dot(
                        "copy-files-filter-new",
                        Color::hex(0x06b6d4),
                        CopyFilesNodeStatus::NewInFrom,
                        "New — only in FROM",
                        from_new_count,
                        cx,
                    ))
                    .child(status_filter_dot(
                        "copy-files-filter-older",
                        Color::hex(0xf59e0b),
                        CopyFilesNodeStatus::Older,
                        "Older — newer in TO",
                        from_older_count,
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .child(
                                Button::icon_square(if state.background_scan_enabled {
                                    "time-duration-5"
                                } else {
                                    "time-duration-off"
                                })
                                .id("copy-files-bg-scan-toggle")
                                .compact()
                                .selected(state.background_scan_enabled)
                                .tooltip("Background scan")
                                .tooltip_description("Rescan periodically while modal is closed")
                                .on_click({
                                    let view = cx.entity();
                                    move |window, cx| {
                                        view.update(cx, |this, cx| {
                                            this.copy_files_modal_toggle_background_scan(
                                                window, cx,
                                            );
                                        });
                                    }
                                })
                                .theme(theme.clone())
                                .density(density),
                            )
                            .child(
                                NumberInput::new(
                                    "copy-files-bg-scan-interval",
                                    state.background_scan_interval_secs as f32,
                                    CopyFiles::BG_SCAN_MIN_INTERVAL_SECS as f32
                                        ..=CopyFiles::BG_SCAN_MAX_INTERVAL_SECS as f32,
                                )
                                .integer()
                                .compact()
                                .show_steppers(false)
                                .width(NumberInput::compact_digits_width(4, theme, density))
                                .tooltip("Background scan interval (seconds)")
                                .on_change({
                                    let view = cx.entity();
                                    move |v, _, cx| {
                                        view.update(cx, |this, cx| {
                                            this.copy_files_modal_set_background_scan_interval_secs(
                                                v.round() as u32,
                                            );
                                            cx.notify();
                                        });
                                    }
                                })
                                .theme(theme.clone())
                                .density(density),
                            ),
                    )
                    .child(div().flex_1())
                    .child(
                        UiText::new(summary_label)
                            .xs()
                            .muted()
                            .nowrap()
                            .theme(theme.clone()),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .rounded(px(theme.frame.radius(FrameTier::Small)))
                    .border_1()
                    .border_color(border_color)
                    .bg(field_bg)
                    .overflow_hidden()
                    .child(
                        div()
                            .id("copy-files-from-tree")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.copy_files.from_scroll_handle)
                            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .h(px(26.0))
                                    .border_b_1()
                                    .border_color(border_color)
                                    .bg(panel_bg)
                                    .child(
                                        div()
                                            .w(name_column_width)
                                            .flex_shrink_0()
                                            .pl(tree_list_pad_left)
                                            .text_xs()
                                            .text_color(text_muted)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("Name"),
                                    )
                                    .child(
                                        div()
                                            .w(modified_col_width)
                                            .flex_shrink_0()
                                            .pl(px(8.0))
                                            .text_xs()
                                            .text_color(text_muted)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("Modified"),
                                    )
                                    .child(status_header_cell(CopyFilesSide::From, cx))
                                    .child(div().flex_1()),
                            )
                            .when(is_scanning, |tree| {
                                tree.child(
                                    div()
                                        .flex_1()
                                        .min_h(px(96.0))
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(8.0))
                                        .child(
                                            Icon::new("loader-2")
                                                .size(px(20.0))
                                                .color(theme.text.muted)
                                                .theme(theme.clone()),
                                        )
                                        .child(
                                            UiText::new("Scanning…")
                                                .sm()
                                                .secondary()
                                                .theme(theme.clone()),
                                        ),
                                )
                            })
                            .when(!is_scanning && state.scan_error.is_some(), |tree| {
                                let msg = state
                                    .scan_error
                                    .as_ref()
                                    .map(|e| format!("Cannot read folder: {e}"))
                                    .unwrap_or_else(|| "Cannot read folder".to_string());
                                tree.child(
                                    div()
                                        .flex_1()
                                        .min_h(px(96.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .px(px(12.0))
                                        .text_sm()
                                        .text_color(error_fg)
                                        .child(msg),
                                )
                            })
                            .when(
                                !is_scanning
                                    && state.scan_error.is_none()
                                    && visible_nodes.is_empty(),
                                |tree| {
                                    let msg = if state.from_nodes.is_empty() {
                                        "No files in this folder"
                                    } else if state.status_filter.is_some() {
                                        "No files match this filter"
                                    } else {
                                        "No selected files"
                                    };
                                    tree.child(
                                        div()
                                            .flex_1()
                                            .min_h(px(96.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                UiText::new(msg)
                                                    .sm()
                                                    .secondary()
                                                    .theme(theme.clone()),
                                            ),
                                    )
                                },
                            )
                            .when(
                                !is_scanning
                                    && state.scan_error.is_none()
                                    && !visible_nodes.is_empty(),
                                |tree| {
                                    tree.child(
                                        div().relative().w_full().h(px(from_total_height)).child(
                                            div()
                                                .absolute()
                                                .top(px(from_top_spacer))
                                                .left_0()
                                                .right_0()
                                                .flex()
                                                .flex_col()
                                                .children(from_rows_elements),
                                        ),
                                    )
                                },
                            ),
                    )
                    .when_some(from_tree_scrollbar, |el, sb| el.child(sb))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(name_divider_x)
                            .w(px(1.0))
                            .bg(if is_column_resizing {
                                accent
                            } else {
                                border_color
                            }),
                    )
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(name_divider_x - px(3.0))
                            .w(px(6.0))
                            .cursor(CursorStyle::ResizeLeftRight)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                    this.begin_copy_files_from_name_column_drag(ev.position.x);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(modified_divider_x)
                            .w(px(1.0))
                            .bg(border_color),
                    ),
            )
            .when(state.from_truncated, |col| {
                col.child(
                    UiText::new("Showing first 20,000 entries")
                        .xs()
                        .muted()
                        .theme(theme.clone()),
                )
            })
            .child(
                div()
                    .h(px(34.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(UiText::new("Copy").xs().muted().theme(theme.clone()))
                    .child(mode_pill("Modified", CopyFilesMode::Modified, cx))
                    .child(mode_pill("All", CopyFilesMode::All, cx))
                    .child(mode_pill("New Only", CopyFilesMode::NewOnly, cx)),
            );

        let to_column = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .pl(px(10.0))
            .child(
                div().h(px(20.0)).flex().items_center().child(
                    UiText::new("TO")
                        .xs()
                        .semibold()
                        .muted()
                        .theme(theme.clone()),
                ),
            )
            .child(div().pl(px(14.0)).child(path_field(
                CopyFilesSide::To,
                state.to_path.clone(),
                is_scanning,
                cx,
            )))
            .child(
                div().h(px(24.0)).flex().items_center().child(
                    Checkbox::new("copy-files-to-match-toggle", state.to_match_only)
                        .label("Match")
                        .on_toggle({
                            let view = cx.entity();
                            move |_, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.copy_files_modal_toggle_to_match_only();
                                    cx.notify();
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density),
                ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .rounded(px(theme.frame.radius(FrameTier::Small)))
                    .border_1()
                    .border_color(border_color)
                    .bg(field_bg)
                    .overflow_hidden()
                    .child(
                        div()
                            .id("copy-files-to-tree")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.copy_files.to_scroll_handle)
                            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .h(px(26.0))
                                    .border_b_1()
                                    .border_color(border_color)
                                    .bg(panel_bg)
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .pl(tree_list_pad_left)
                                            .text_xs()
                                            .text_color(text_muted)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("Name"),
                                    )
                                    .child(
                                        div()
                                            .w(modified_col_width)
                                            .flex_shrink_0()
                                            .pl(px(8.0))
                                            .text_xs()
                                            .text_color(text_muted)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("Modified"),
                                    )
                                    .child(status_header_cell(CopyFilesSide::To, cx)),
                            )
                            .when(is_scanning, |tree| {
                                tree.child(
                                    div()
                                        .flex_1()
                                        .min_h(px(96.0))
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(8.0))
                                        .child(
                                            Icon::new("loader-2")
                                                .size(px(20.0))
                                                .color(theme.text.muted)
                                                .theme(theme.clone()),
                                        )
                                        .child(
                                            UiText::new("Scanning…")
                                                .sm()
                                                .secondary()
                                                .theme(theme.clone()),
                                        ),
                                )
                            })
                            .when(!is_scanning && state.to_scan_error.is_some(), |tree| {
                                let msg = state
                                    .to_scan_error
                                    .as_ref()
                                    .map(|e| format!("Cannot read folder: {e}"))
                                    .unwrap_or_else(|| "Cannot read folder".to_string());
                                tree.child(
                                    div()
                                        .flex_1()
                                        .min_h(px(96.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .px(px(12.0))
                                        .text_sm()
                                        .text_color(error_fg)
                                        .child(msg),
                                )
                            })
                            .when(
                                !is_scanning
                                    && state.to_scan_error.is_none()
                                    && visible_to_nodes.is_empty(),
                                |tree| {
                                    let msg = if state.to_path.is_empty() {
                                        "Pick a destination folder above"
                                    } else if state.to_match_only && !state.to_nodes.is_empty() {
                                        "No matching files in destination"
                                    } else {
                                        "No files in this folder"
                                    };
                                    tree.child(
                                        div()
                                            .flex_1()
                                            .min_h(px(96.0))
                                            .flex()
                                            .flex_col()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(8.0))
                                            .child(
                                                Icon::new("folder-open")
                                                    .size(px(28.0))
                                                    .color(theme.text.muted)
                                                    .theme(theme.clone()),
                                            )
                                            .child(
                                                UiText::new(msg)
                                                    .sm()
                                                    .secondary()
                                                    .theme(theme.clone()),
                                            ),
                                    )
                                },
                            )
                            .when(
                                !is_scanning
                                    && state.to_scan_error.is_none()
                                    && !visible_to_nodes.is_empty(),
                                |tree| {
                                    tree.child(
                                        div().relative().w_full().h(px(to_total_height)).child(
                                            div()
                                                .absolute()
                                                .top(px(to_top_spacer))
                                                .left_0()
                                                .right_0()
                                                .flex()
                                                .flex_col()
                                                .children(to_rows_elements),
                                        ),
                                    )
                                },
                            ),
                    )
                    .when_some(to_tree_scrollbar, |el, sb| el.child(sb)),
            )
            .when(state.to_truncated, |col| {
                col.child(
                    UiText::new("Showing first 20,000 entries")
                        .xs()
                        .muted()
                        .theme(theme.clone()),
                )
            })
            .child(
                div()
                    .h(px(34.0))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(6.0))
                    .when_some(
                        state
                            .copy_error
                            .as_ref()
                            .or(state.copy_summary.as_ref())
                            .cloned(),
                        |row, msg| {
                            let is_err = state.copy_error.is_some();
                            row.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_x_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_xs()
                                    .text_color(if is_err { error_fg } else { text_secondary })
                                    .child(msg),
                            )
                        },
                    )
                    .child(
                        Button::new("Close")
                            .id("copy-files-close")
                            .medium()
                            .on_click({
                                let view = cx.entity();
                                move |window, cx| {
                                    view.update(cx, |this, cx| {
                                        this.close_copy_files_modal(window, cx);
                                    });
                                }
                            })
                            .theme(theme.clone())
                            .density(density),
                    )
                    .child(
                        Button::new(if is_copying { "Stop" } else { "Start Copy" })
                            .id("copy-files-start-stop")
                            .medium()
                            .primary()
                            .disabled(!is_copying && start_disabled)
                            .on_click({
                                let view = cx.entity();
                                move |window, cx| {
                                    view.update(cx, |this, cx| {
                                        if this.copy_files.modal.as_ref().is_some_and(|s| s.copying)
                                        {
                                            this.cancel_copy_files_modal_copy();
                                            cx.notify();
                                        } else {
                                            this.start_copy_files_modal_copy(window, cx);
                                        }
                                    });
                                }
                            })
                            .theme(theme.clone())
                            .density(density),
                    ),
            );

        let split_body = Frame::medium()
            .transparent()
            .fill_width()
            .theme(theme.clone())
            .density(density)
            .child(
                div()
                    .relative()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_row()
                    .child(from_column)
                    .child(Divider::vertical().theme(theme.clone()))
                    .child(to_column)
                    .child(
                        div()
                            .absolute()
                            .top(px(27.0))
                            .left(relative(0.5))
                            .ml(px(-14.0))
                            .child(
                                Button::icon_square("arrows-exchange")
                                    .id("copy-files-swap-paths")
                                    .medium()
                                    .tooltip("Swap FROM and TO")
                                    .on_click({
                                        let view = cx.entity();
                                        move |window, cx| {
                                            view.update(cx, |this, cx| {
                                                this.copy_files_modal_swap(window, cx);
                                            });
                                        }
                                    })
                                    .theme(theme.clone())
                                    .density(density),
                            ),
                    ),
            );

        let mut modal = Modal::new("Copy Files")
            .id("copy-files-modal")
            .icon("files")
            .floating(geom)
            .draggable(true)
            .resizable(true)
            .fill_body(true)
            .on_close({
                let view = cx.entity();
                move |window, cx| {
                    view.update(cx, |this, cx| {
                        this.close_copy_files_modal(window, cx);
                    });
                }
            })
            .on_geometry_change({
                let view = cx.entity();
                move |next_geom, _, cx| {
                    view.update(cx, |this, cx| {
                        this.copy_files.modal_session_size = Some(next_geom.size);
                        if let Some(modal) = this.copy_files.modal.as_mut() {
                            modal.geometry = next_geom;
                        }
                        cx.notify();
                    });
                }
            })
            .on_shell_mouse_down({
                let view = cx.entity();
                move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.copy_files_modal_close_overlays();
                        cx.notify();
                    });
                }
            })
            .child(div().flex_1().min_h_0().w_full().flex().child(split_body))
            .theme(theme.clone())
            .density(density);

        if is_column_resizing {
            modal = modal.overlay(
                div()
                    .absolute()
                    .inset_0()
                    .cursor(CursorStyle::ResizeLeftRight)
                    .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                        this.update_copy_files_from_name_column_drag(ev.position.x);
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseUpEvent, _, cx| {
                            this.end_copy_files_from_name_column_drag();
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            );
        }

        if let Some(legend_side) = state.status_legend_side {
            let legend_x = match legend_side {
                CopyFilesSide::From => {
                    geom.position.x + px(18.0) + name_divider_x + modified_col_width - px(220.0)
                }
                CopyFilesSide::To => geom.position.x + geom.size.width - px(280.0),
            }
            .max(px(8.0));
            let legend_y = geom.position.y + px(176.0);
            let legend_row = |color: Option<Color>, label: &'static str| {
                let dot = match color {
                    Some(c) => div().w(px(8.0)).h(px(8.0)).rounded_full().bg(to_hsla(c)),
                    None => div()
                        .w(px(8.0))
                        .h(px(8.0))
                        .rounded_full()
                        .border_1()
                        .border_color(text_muted),
                };
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(dot)
                    .child(UiText::new(label).xs().muted().theme(theme.clone()))
            };
            modal = modal.overlay(
                div()
                    .absolute()
                    .left(legend_x)
                    .top(legend_y)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        Frame::medium()
                            .surface(SurfaceKind::Floating)
                            .bordered(true)
                            .elevation(Elevation::Floating)
                            .col()
                            .theme(theme.clone())
                            .density(density)
                            .child(
                                UiText::new("Status")
                                    .xs()
                                    .semibold()
                                    .primary()
                                    .theme(theme.clone()),
                            )
                            .child(legend_row(
                                Some(Color::hex(0x22c55e)),
                                "Modified — newer here",
                            ))
                            .child(legend_row(
                                Some(Color::hex(0xf59e0b)),
                                "Older — newer at the other side",
                            ))
                            .child(legend_row(
                                Some(Color::hex(0x06b6d4)),
                                "New — only on this side",
                            ))
                            .child(legend_row(None, "Same")),
                    ),
            );
        }

        if let Some(menu) = state.row_context_menu.clone() {
            let copy_name_label = if menu.is_dir {
                "Copy Folder Name"
            } else {
                "Copy File Name"
            };
            let copy_path_label = if menu.is_dir {
                "Copy Folder Path"
            } else {
                "Copy File Path"
            };
            let mut items = vec![
                ContextMenuItem::action("copy_name", copy_name_label).with_icon("file"),
                ContextMenuItem::action("copy_path", copy_path_label).with_icon("folder"),
            ];
            #[cfg(target_os = "windows")]
            if menu.is_svn_working_copy {
                items.push(ContextMenuItem::Separator);
                items.push(
                    ContextMenuItem::action("tortoise_svn", "Tortoise SVN")
                        .with_icon("git-branch")
                        .with_submenu(
                            TORTOISE_SVN_COMMANDS
                                .iter()
                                .map(|cmd| ContextMenuItem::action(cmd.id(), cmd.label()))
                                .collect(),
                        ),
                );
            }
            let menu_w = px(200.0);
            let sub_w = px(180.0);
            let x = menu
                .position
                .x
                .min((viewport_size.width - menu_w).max(px(0.0)))
                .max(px(0.0));
            let y = menu
                .position
                .y
                .min((viewport_size.height - px(120.0)).max(px(0.0)))
                .max(px(0.0));
            let submenu_on_left = x + menu_w + sub_w > viewport_size.width;
            let view = cx.entity();
            modal = modal.overlay(
                div().absolute().left(x).top(y).child(
                    ContextMenu::new(items)
                        .width(menu_w)
                        .submenu_width(sub_w)
                        .submenu_on_left(submenu_on_left)
                        .open_submenu(menu.open_submenu)
                        .on_submenu_change({
                            let view = view.clone();
                            move |sub, _, cx| {
                                view.update(cx, |this, cx| {
                                    if let Some(m) = this
                                        .copy_files
                                        .modal
                                        .as_mut()
                                        .and_then(|s| s.row_context_menu.as_mut())
                                    {
                                        m.open_submenu = sub;
                                        cx.notify();
                                    }
                                });
                            }
                        })
                        .on_select({
                            let view = view.clone();
                            move |id, _, cx| {
                                view.update(cx, |this, cx| match id.as_ref() {
                                    "copy_name" => this.copy_files_context_menu_copy_name(cx),
                                    "copy_path" => this.copy_files_context_menu_copy_path(cx),
                                    other => {
                                        if let Some(cmd) =
                                            crate::tortoise_svn::TortoiseSvnCommand::from_id(other)
                                        {
                                            this.copy_files_context_menu_run_tortoise_svn(cmd, cx);
                                        }
                                    }
                                });
                            }
                        })
                        .on_dismiss(move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.copy_files_modal_close_overlays();
                                cx.notify();
                            });
                        })
                        .theme(theme.clone())
                        .density(density),
                ),
            );
        } else if let Some(menu) = state.path_context_menu.clone() {
            let path_empty = menu.root_path.is_empty();
            let has_paste = cx
                .read_from_clipboard()
                .and_then(|c| c.text())
                .is_some_and(|t| !t.trim().is_empty());
            let mut items = vec![
                ContextMenuItem::action("copy_name", "Copy Folder Name")
                    .with_icon("copy")
                    .disabled(path_empty),
                ContextMenuItem::action("copy_path", "Copy Folder Path")
                    .with_icon("folder")
                    .disabled(path_empty),
                ContextMenuItem::Separator,
                ContextMenuItem::action("paste_path", "Paste")
                    .with_icon("clipboard")
                    .disabled(!has_paste),
                ContextMenuItem::action("clear_path", "Clear")
                    .with_icon("x")
                    .disabled(path_empty),
            ];
            #[cfg(target_os = "windows")]
            if menu.is_svn_working_copy && !path_empty {
                items.push(ContextMenuItem::Separator);
                items.push(
                    ContextMenuItem::action("tortoise_svn", "Tortoise SVN")
                        .with_icon("git-branch")
                        .with_submenu(
                            TORTOISE_SVN_COMMANDS
                                .iter()
                                .map(|cmd| ContextMenuItem::action(cmd.id(), cmd.label()))
                                .collect(),
                        ),
                );
            }
            let menu_w = px(200.0);
            let sub_w = px(180.0);
            let x = menu
                .position
                .x
                .min((viewport_size.width - menu_w).max(px(0.0)))
                .max(px(0.0));
            let y = menu
                .position
                .y
                .min((viewport_size.height - px(160.0)).max(px(0.0)))
                .max(px(0.0));
            let submenu_on_left = x + menu_w + sub_w > viewport_size.width;
            let view = cx.entity();
            modal = modal.overlay(
                div().absolute().left(x).top(y).child(
                    ContextMenu::new(items)
                        .width(menu_w)
                        .submenu_width(sub_w)
                        .submenu_on_left(submenu_on_left)
                        .open_submenu(menu.open_submenu)
                        .on_submenu_change({
                            let view = view.clone();
                            move |sub, _, cx| {
                                view.update(cx, |this, cx| {
                                    if let Some(m) = this
                                        .copy_files
                                        .modal
                                        .as_mut()
                                        .and_then(|s| s.path_context_menu.as_mut())
                                    {
                                        m.open_submenu = sub;
                                        cx.notify();
                                    }
                                });
                            }
                        })
                        .on_select({
                            let view = view.clone();
                            move |id, window, cx| {
                                view.update(cx, |this, cx| {
                                    this.copy_files_path_menu_action(id.as_ref(), window, cx);
                                });
                            }
                        })
                        .on_dismiss(move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.copy_files_modal_close_overlays();
                                cx.notify();
                            });
                        })
                        .theme(theme.clone())
                        .density(density),
                ),
            );
        }

        let _ = Path::new(state.from_path.as_ref());
        Some(modal.into_any_element())
    }
}
