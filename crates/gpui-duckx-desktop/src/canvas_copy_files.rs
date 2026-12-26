//! Canvas Copy Files card: theme-driven GPUI rendering and stage-local hit-testing
//! with virtualized preview tree, status filter chips, and zoom LOD folding.
//!
//! Core-agnostic view model for `CanvasShape.copy_files`.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    AnyElement, Bounds, FontWeight, Pixels, Point, SharedString, Styled, div, point, px, size,
};
use gpui_duckx_primitives::{Icon, elevation_shadows, to_hsla};
use gpui_duckx_theme::{Color, Elevation, FrameTier, Theme, UI_FONT_FAMILY};

use crate::canvas::CanvasShape;

pub const COPY_FILES_COLLAPSED_ZOOM_THRESHOLD: f32 = 0.3;
pub const COPY_FILES_WIDGET_LIST_OVERSCAN: usize = 4;
pub const COPY_FILES_OPEN_MODAL_ICON: &str = "arrows-maximize";

/// Diff status of a node in the Copy Files preview tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CanvasCopyFilesStatus {
    Modified,
    NewInFrom,
    Older,
    Unchanged,
}

impl CanvasCopyFilesStatus {
    pub fn dot_color(self) -> Option<Color> {
        match self {
            Self::Modified => Some(Color::hex(0x22c55e)),
            Self::NewInFrom => Some(Color::hex(0x06b6d4)),
            Self::Older => Some(Color::hex(0xf59e0b)),
            Self::Unchanged => None,
        }
    }
}

/// Dominant FROM-side diff status badge shown in the card header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasCopyFilesSummaryStatus {
    New,
    Modified,
    Older,
    Same,
}

impl CanvasCopyFilesSummaryStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::New => "New",
            Self::Modified => "Modified",
            Self::Older => "Older",
            Self::Same => "Same",
        }
    }

    pub fn dot_color(self) -> Color {
        match self {
            Self::New => Color::hex(0x06b6d4),
            Self::Modified => Color::hex(0x22c55e),
            Self::Older => Color::hex(0xf59e0b),
            Self::Same => Color::hex(0x9ca3af),
        }
    }
}

/// One row in the Copy Files card's FROM preview tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanvasCopyFilesPreviewEntry {
    pub path: SharedString,
    pub name: SharedString,
    pub depth: u32,
    pub is_dir: bool,
    pub expanded: bool,
    pub status: CanvasCopyFilesStatus,
}

/// Core-agnostic view model for a Copy Files card on [`CanvasStage`].
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasCopyFiles {
    pub label: SharedString,
    pub from_summary_status: Option<CanvasCopyFilesSummaryStatus>,
    pub status_filter: Option<CanvasCopyFilesStatus>,
    pub status_counts: (usize, usize, usize),
    pub has_any_selected: bool,
    pub scanning: bool,
    pub editing_label: bool,
    pub zoom: f32,
    pub scroll_y: f32,
    pub entries: Arc<Vec<CanvasCopyFilesPreviewEntry>>,
    pub header_height: f32,
    pub row_height: f32,
    pub row_gap: f32,
    pub body_padding: f32,
    pub filter_row_height: f32,
    pub filter_row_gap: f32,
    pub scrollbar_width: f32,
    pub scrollbar_gap: f32,
    pub open_button_size: f32,
    pub label_font_size: f32,
    pub section_font_size: f32,
    pub icon_size: f32,
    pub corner_radius: f32,
}

/// Semantic hit target inside a Copy Files card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CopyFilesHitZone {
    Header,
    OpenModalButton,
    FilterChip(CanvasCopyFilesStatus),
    RowExpand(SharedString),
    ScrollbarThumb,
    ScrollbarTrack,
    Body,
}

/// Stage-local hit-test rects for one visible row in [`CopyFilesLayout`].
#[derive(Clone, Debug, PartialEq)]
pub struct CopyFilesRowLayout {
    pub path: SharedString,
    pub is_dir: bool,
    pub row_bounds: Bounds<Pixels>,
    pub chevron_bounds: Option<Bounds<Pixels>>,
}

/// Stage-local geometry of a Copy Files card's header, filter chips, rows, and scrollbar.
#[derive(Clone, Debug, PartialEq)]
pub struct CopyFilesLayout {
    pub zoom_collapsed: bool,
    pub card_bounds: Bounds<Pixels>,
    pub header_bounds: Bounds<Pixels>,
    pub label_bounds: Bounds<Pixels>,
    pub open_modal_button_bounds: Bounds<Pixels>,
    pub filter_chips: Vec<(CanvasCopyFilesStatus, Bounds<Pixels>)>,
    pub list_viewport_bounds: Bounds<Pixels>,
    pub scrollbar_track_bounds: Option<Bounds<Pixels>>,
    pub scrollbar_thumb_bounds: Option<Bounds<Pixels>>,
    pub rows: Vec<CopyFilesRowLayout>,
    pub start_row: usize,
    pub end_row: usize,
    pub top_spacer_local: f32,
    pub content_height_local: f32,
    pub viewport_height_local: f32,
}

/// Maps a scroll offset to `[start_row, end_row)`, top spacer, and content height (local px).
pub fn copy_files_list_window(
    scroll_y: f32,
    total_rows: usize,
    viewport_height_local: f32,
    row_height: f32,
    row_gap: f32,
) -> (usize, usize, f32, f32) {
    if total_rows == 0 {
        return (0, 0, 0.0, 0.0);
    }
    let row_stride = row_height + row_gap;
    if row_stride <= 0.0 {
        return (0, 0, 0.0, 0.0);
    }
    let scroll_top = scroll_y.max(0.0);
    let first_visible = (scroll_top / row_stride).floor() as usize;
    let start_row = first_visible.saturating_sub(COPY_FILES_WIDGET_LIST_OVERSCAN);
    let rows_in_view =
        (viewport_height_local / row_stride).ceil() as usize + COPY_FILES_WIDGET_LIST_OVERSCAN * 2;
    let end_row = (start_row + rows_in_view).min(total_rows);
    let top_spacer = start_row as f32 * row_stride;
    let total_height = (total_rows as f32 * row_stride - row_gap).max(0.0);
    (start_row, end_row, top_spacer, total_height)
}

fn filter_chip_width_local(count: usize, section_font: f32, z: f32) -> Pixels {
    let dot_w = 8.0 * z;
    let pad_x = 12.0 * z;
    if count > 0 {
        let digits = count.to_string().chars().count() as f32;
        let gap = 4.0 * z;
        px(pad_x + dot_w + gap + digits * section_font * 0.62 * z)
    } else {
        px(pad_x + dot_w)
    }
}

impl CopyFilesLayout {
    /// Computes stage-local hit rects from a [`CanvasCopyFiles`] view model.
    pub fn from_view(card_bounds: Bounds<Pixels>, view: &CanvasCopyFiles) -> Self {
        let z = view.zoom.max(0.05);
        let border = px(1.0);
        let inner_x = card_bounds.origin.x + border;
        let inner_y = card_bounds.origin.y + border;
        let inner_w = (card_bounds.size.width - border * 2.0).max(px(0.0));
        let inner_h = (card_bounds.size.height - border * 2.0).max(px(0.0));

        let scale = (view.header_height / 36.0).clamp(0.25, 8.0);
        let shell_pad = px(4.0 * z * scale);
        let header_h = px(view.header_height * z).min(inner_h);
        let pill_h = (header_h - shell_pad * 2.0).max(px(16.0 * z));
        let pill_x = inner_x + shell_pad;
        let pill_y = inner_y + shell_pad;
        let pill_w = (inner_w - shell_pad * 2.0).max(px(0.0));
        let pl = px(8.0 * z * scale);
        let pr = px(4.0 * z * scale);
        let icon_w = px(12.0 * z * scale);
        let small_gap = px(4.0 * z * scale);
        let gap = px(6.0 * z);
        let btn_size = px(view.open_button_size * z).min(pill_h);

        let header_bounds = Bounds {
            origin: point(pill_x, pill_y),
            size: size(pill_w, pill_h),
        };
        let open_modal_button_bounds = Bounds {
            origin: point(
                (pill_x + pill_w - pr - btn_size).max(pill_x),
                pill_y + (pill_h - btn_size) * 0.5,
            ),
            size: size(btn_size, btn_size),
        };
        let label_left = pill_x + pl + icon_w + small_gap;
        let label_right = (open_modal_button_bounds.origin.x - gap).max(label_left);
        let label_bounds = Bounds {
            origin: point(label_left, pill_y),
            size: size((label_right - label_left).max(px(0.0)), pill_h),
        };

        if view.zoom < COPY_FILES_COLLAPSED_ZOOM_THRESHOLD && !view.editing_label {
            return Self {
                zoom_collapsed: true,
                card_bounds,
                header_bounds,
                label_bounds,
                open_modal_button_bounds,
                filter_chips: Vec::new(),
                list_viewport_bounds: Bounds::default(),
                scrollbar_track_bounds: None,
                scrollbar_thumb_bounds: None,
                rows: Vec::new(),
                start_row: 0,
                end_row: 0,
                top_spacer_local: 0.0,
                content_height_local: 0.0,
                viewport_height_local: 0.0,
            };
        }

        let raw_body_pad = px(view.body_padding * z);
        let side_pad = raw_body_pad.max(shell_pad);
        let extra_top = (raw_body_pad - shell_pad).max(px(0.0));
        let body_x = inner_x + side_pad;
        let body_y = inner_y + header_h + extra_top;
        let body_w = (inner_w - side_pad * 2.0).max(px(0.0));
        let body_h = (inner_h - header_h - extra_top - side_pad).max(px(0.0));

        let mut filter_chips = Vec::new();
        let filter_row_h = px(view.filter_row_height * z);
        let filter_row_gap = px(view.filter_row_gap * z);
        let mut panel_y = body_y;
        let mut panel_h = body_h;
        if view.has_any_selected {
            let (modified_count, new_count, older_count) = view.status_counts;
            let mut chip_x = body_x;
            let chip_gap = px(4.0 * z);
            for (status, count) in [
                (CanvasCopyFilesStatus::Modified, modified_count),
                (CanvasCopyFilesStatus::NewInFrom, new_count),
                (CanvasCopyFilesStatus::Older, older_count),
            ] {
                let chip_w = filter_chip_width_local(count, view.section_font_size, z);
                filter_chips.push((
                    status,
                    Bounds {
                        origin: point(chip_x, body_y),
                        size: size(chip_w, filter_row_h.min(body_h)),
                    },
                ));
                chip_x += chip_w + chip_gap;
            }
            let used = filter_row_h + filter_row_gap;
            panel_y += used;
            panel_h = (panel_h - used).max(px(0.0));
        }

        let inner_panel_h = (panel_h - border * 2.0).max(px(0.0));
        let inner_panel_x = body_x + border;
        let inner_panel_y = panel_y + border;
        let inner_panel_w = (body_w - border * 2.0).max(px(0.0));

        let viewport_height_local = (inner_panel_h.as_f32() / z).max(0.0);
        let (start_row, end_row, top_spacer_local, content_height_local) = copy_files_list_window(
            view.scroll_y,
            view.entries.len(),
            viewport_height_local,
            view.row_height,
            view.row_gap,
        );

        let show_scrollbar = content_height_local > viewport_height_local + 0.5
            && !view.entries.is_empty()
            && view.has_any_selected;
        let scrollbar_w = px(view.scrollbar_width * z);
        let scrollbar_gap = px(view.scrollbar_gap * z);
        let list_w = if show_scrollbar {
            (inner_panel_w - scrollbar_w - scrollbar_gap).max(px(0.0))
        } else {
            inner_panel_w
        };
        let list_viewport_bounds = Bounds {
            origin: point(inner_panel_x, inner_panel_y),
            size: size(list_w, inner_panel_h),
        };

        let (scrollbar_track_bounds, scrollbar_thumb_bounds) = if show_scrollbar {
            let track = Bounds {
                origin: point(inner_panel_x + list_w + scrollbar_gap, inner_panel_y),
                size: size(scrollbar_w, inner_panel_h),
            };
            let thumb_ratio =
                (viewport_height_local / content_height_local.max(1.0)).clamp(0.05, 1.0);
            let thumb_h = inner_panel_h * thumb_ratio;
            let pos_ratio = if content_height_local > 0.0 {
                (view.scroll_y / content_height_local).max(0.0)
            } else {
                0.0
            };
            let thumb_top = inner_panel_h * pos_ratio;
            let thumb = Bounds {
                origin: point(track.origin.x, track.origin.y + thumb_top),
                size: size(scrollbar_w, thumb_h),
            };
            (Some(track), Some(thumb))
        } else {
            (None, None)
        };

        let row_h = px(view.row_height * z);
        let row_gap = px(view.row_gap * z);
        let row_stride = row_h + row_gap;
        let list_top = inner_panel_y + px((top_spacer_local - view.scroll_y) * z);
        let chevron_size = px(12.0 * z);
        let chevron_pad = px(4.0 * z);

        let mut rows = Vec::new();
        if let Some(window) = view.entries.get(start_row..end_row) {
            for (offset, entry) in window.iter().enumerate() {
                let row_y = list_top + row_stride * offset as f32;
                let row_bounds = Bounds {
                    origin: point(inner_panel_x, row_y),
                    size: size(list_w, row_h),
                };
                if row_y + row_h <= inner_panel_y || row_y >= inner_panel_y + inner_panel_h {
                    continue;
                }
                let chevron_bounds = if entry.is_dir {
                    let indent = px((8.0 + entry.depth as f32 * 14.0) * z);
                    Some(Bounds {
                        origin: point(
                            inner_panel_x + indent - chevron_pad,
                            row_y + (row_h - chevron_size - chevron_pad * 2.0) * 0.5,
                        ),
                        size: size(
                            chevron_size + chevron_pad * 2.0,
                            chevron_size + chevron_pad * 2.0,
                        ),
                    })
                } else {
                    None
                };
                rows.push(CopyFilesRowLayout {
                    path: entry.path.clone(),
                    is_dir: entry.is_dir,
                    row_bounds,
                    chevron_bounds,
                });
            }
        }

        Self {
            zoom_collapsed: false,
            card_bounds,
            header_bounds,
            label_bounds,
            open_modal_button_bounds,
            filter_chips,
            list_viewport_bounds,
            scrollbar_track_bounds,
            scrollbar_thumb_bounds,
            rows,
            start_row,
            end_row,
            top_spacer_local,
            content_height_local,
            viewport_height_local,
        }
    }

    /// Hit-tests `pt` (stage-local coordinates) against interactive zones in priority order.
    pub fn hit_test(&self, pt: Point<Pixels>) -> Option<CopyFilesHitZone> {
        if !self.card_bounds.contains(&pt) {
            return None;
        }
        if self.open_modal_button_bounds.contains(&pt) {
            return Some(CopyFilesHitZone::OpenModalButton);
        }
        if self.header_bounds.contains(&pt) {
            return Some(CopyFilesHitZone::Header);
        }
        if self.zoom_collapsed {
            return Some(CopyFilesHitZone::Body);
        }
        for (status, bounds) in &self.filter_chips {
            if bounds.contains(&pt) {
                return Some(CopyFilesHitZone::FilterChip(*status));
            }
        }
        if let Some(thumb) = self.scrollbar_thumb_bounds
            && thumb.contains(&pt)
        {
            return Some(CopyFilesHitZone::ScrollbarThumb);
        }
        if let Some(track) = self.scrollbar_track_bounds
            && track.contains(&pt)
        {
            return Some(CopyFilesHitZone::ScrollbarTrack);
        }
        if self.list_viewport_bounds.contains(&pt) {
            for row in &self.rows {
                if let Some(chev) = row.chevron_bounds
                    && chev.contains(&pt)
                {
                    return Some(CopyFilesHitZone::RowExpand(row.path.clone()));
                }
            }
        }
        Some(CopyFilesHitZone::Body)
    }
}

/// Renders one Copy Files card from its view model and active theme.
pub fn render_canvas_copy_files(
    shape: &CanvasShape,
    view: &CanvasCopyFiles,
    theme: &Theme,
) -> AnyElement {
    let bounds = Bounds {
        origin: shape.origin,
        size: shape.size,
    };
    let layout = CopyFilesLayout::from_view(bounds, view);
    let z = view.zoom.max(0.05);
    let content_scale = (view.header_height / 36.0).clamp(0.25, 8.0);
    let scaled_theme = theme.scaled(z * content_scale);
    let med_radius = px(scaled_theme.frame.radius(FrameTier::Medium));
    let small_radius = px(scaled_theme.frame.radius(FrameTier::Small));
    let shell_pad = px(4.0 * z * content_scale);
    let pill_px = px(8.0 * z * content_scale);
    let pill_pr = px(4.0 * z * content_scale);
    let pill_icon = px(12.0 * z * content_scale);
    let small_gap = px(4.0 * z * content_scale);

    let bg = to_hsla(theme.panel.bg);
    let border = to_hsla(theme.border);
    let field_bg = to_hsla(theme.field.bg);
    let field_border = to_hsla(theme.field.border);
    let btn_hover = to_hsla(theme.button_hover_bg());
    let text_primary = to_hsla(theme.text.primary);
    let text_muted = to_hsla(theme.text.secondary);
    let scroll_track = to_hsla(theme.scrollbar.track);
    let scroll_thumb = to_hsla(theme.scrollbar.thumb);

    let header_h = px(view.header_height * z);
    let pill_h = layout.header_bounds.size.height;
    let gap = px(6.0 * z);
    let btn_size = layout.open_modal_button_bounds.size.width;
    let label_font = px(view.label_font_size * z);
    let section_font = px(view.section_font_size * z);
    let icon_size = px(view.icon_size * z);
    let raw_body_pad = px(view.body_padding * z);
    let side_pad = raw_body_pad.max(shell_pad);
    let extra_top = (raw_body_pad - shell_pad).max(px(0.0));
    let row_h = px(view.row_height * z);
    let row_gap = px(view.row_gap * z);
    let filter_h = px(view.filter_row_height * z);
    let filter_gap = px(view.filter_row_gap * z);

    let label_display = if view.label.trim().is_empty() {
        SharedString::from("Copy Files")
    } else {
        view.label.clone()
    };

    let open_button = div()
        .flex_none()
        .w(btn_size)
        .h(btn_size)
        .flex()
        .items_center()
        .justify_center()
        .rounded(small_radius)
        .cursor_pointer()
        .hover(move |s| s.bg(btn_hover))
        .when(icon_size >= px(4.0), |el| {
            el.child(
                Icon::new(COPY_FILES_OPEN_MODAL_ICON)
                    .size(crate::canvas::quantize_canvas_icon_px(icon_size))
                    .color(theme.text.secondary),
            )
        });

    let mut title_pill = div()
        .w_full()
        .h(pill_h)
        .flex()
        .items_center()
        .gap(gap)
        .pl(pill_px)
        .pr(pill_pr)
        .rounded(small_radius)
        .bg(field_bg)
        .overflow_hidden()
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .gap(small_gap)
                .when(pill_icon >= px(4.0), |el| {
                    el.child(
                        div().flex_shrink_0().child(
                            Icon::new("files")
                                .size(crate::canvas::quantize_canvas_icon_px(pill_icon))
                                .color(theme.accent),
                        ),
                    )
                })
                .child(if view.editing_label {
                    div().flex_1().min_w(px(0.0)).into_any_element()
                } else {
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(label_font)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(text_primary)
                        .overflow_x_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(label_display)
                        .into_any_element()
                }),
        );

    if !view.editing_label
        && let Some(summary) = view.from_summary_status
    {
        title_pill = title_pill.child(
            div().flex_none().flex().items_center().child(
                div()
                    .w(px(8.0 * z))
                    .h(px(8.0 * z))
                    .rounded_full()
                    .bg(to_hsla(summary.dot_color())),
            ),
        );
    }

    title_pill = title_pill.child(open_button);

    let header = div()
        .flex_none()
        .h(header_h)
        .w_full()
        .p(shell_pad)
        .flex()
        .items_center()
        .child(title_pill);

    let (modified_count, new_count, older_count) = view.status_counts;

    if layout.zoom_collapsed {
        let dot_size = px(14.0 * z * 2.0);
        let dot_gap = px(8.0 * z * 2.0);
        let row_pad = px(6.0 * z);
        let summary_font = px(view.section_font_size * z * 2.0);
        let summary_item = |color: Color, count: usize| -> AnyElement {
            let mut item = div().flex().items_center().gap(dot_gap * 0.5).child(
                div()
                    .flex_none()
                    .w(dot_size)
                    .h(dot_size)
                    .rounded_full()
                    .bg(to_hsla(color)),
            );
            if count > 0 {
                item = item.child(
                    div()
                        .text_size(summary_font)
                        .text_color(text_primary)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(SharedString::from(format!("{count}"))),
                );
            }
            item.into_any_element()
        };
        let has_summary = modified_count + new_count + older_count > 0;

        return div()
            .absolute()
            .left(shape.origin.x)
            .top(shape.origin.y)
            .w(shape.size.width)
            .h(shape.size.height)
            .font_family(UI_FONT_FAMILY)
            .bg(bg)
            .border_1()
            .border_color(border)
            .rounded(med_radius)
            .shadow(elevation_shadows(&scaled_theme, Elevation::Dock))
            .flex()
            .flex_col()
            .child(header)
            .when(has_summary, |card| {
                card.child(
                    div()
                        .flex_1()
                        .min_h(px(0.0))
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(dot_gap)
                        .px(row_pad)
                        .overflow_hidden()
                        .child(summary_item(Color::hex(0x22c55e), modified_count))
                        .child(summary_item(Color::hex(0x06b6d4), new_count))
                        .child(summary_item(Color::hex(0xf59e0b), older_count)),
                )
            })
            .into_any_element();
    }

    let status_filter_chip =
        |filter_status: CanvasCopyFilesStatus, color: Color, count: usize| -> AnyElement {
            let active = view.status_filter == Some(filter_status);
            let chip_border = to_hsla(if active { color } else { theme.field.border });
            let chip_bg = to_hsla(if active {
                color.opacity(0.18)
            } else {
                theme.field.bg
            });
            let count_color = to_hsla(if active { color } else { theme.text.secondary });
            let mut chip = div()
                .h(filter_h)
                .px(px(6.0 * z))
                .flex()
                .items_center()
                .gap(px(4.0 * z))
                .rounded(small_radius)
                .border_1()
                .border_color(chip_border)
                .bg(chip_bg)
                .cursor_pointer()
                .hover(move |s| s.bg(btn_hover))
                .child(
                    div()
                        .flex_none()
                        .w(px(8.0 * z))
                        .h(px(8.0 * z))
                        .rounded_full()
                        .bg(to_hsla(color)),
                );
            if count > 0 {
                chip = chip.child(
                    div()
                        .text_size(section_font)
                        .text_color(count_color)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(SharedString::from(format!("{count}"))),
                );
            }
            chip.into_any_element()
        };

    let filter_row = div()
        .flex_none()
        .h(filter_h)
        .w_full()
        .flex()
        .items_center()
        .gap(px(4.0 * z))
        .child(status_filter_chip(
            CanvasCopyFilesStatus::Modified,
            Color::hex(0x22c55e),
            modified_count,
        ))
        .child(status_filter_chip(
            CanvasCopyFilesStatus::NewInFrom,
            Color::hex(0x06b6d4),
            new_count,
        ))
        .child(status_filter_chip(
            CanvasCopyFilesStatus::Older,
            Color::hex(0xf59e0b),
            older_count,
        ));

    let chevron_size = px(12.0 * z);
    let type_icon_size = px(14.0 * z);
    let dot_size = px(8.0 * z);
    let scrollbar_w = px(view.scrollbar_width * z);
    let scrollbar_gap = px(view.scrollbar_gap * z);

    let body_content: AnyElement = if view.scanning && view.entries.is_empty() {
        div()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .text_size(section_font)
            .text_color(text_muted)
            .child("Scanning…")
            .into_any_element()
    } else if !view.has_any_selected {
        div()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .text_size(section_font)
            .text_color(text_muted)
            .child("No files selected")
            .into_any_element()
    } else if view.entries.is_empty() {
        div()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .text_size(section_font)
            .text_color(text_muted)
            .child("No files match this filter")
            .into_any_element()
    } else {
        let window_entries = view
            .entries
            .get(layout.start_row..layout.end_row)
            .unwrap_or(&[]);
        let list_top = px((layout.top_spacer_local - view.scroll_y) * z);
        let visible_rows = window_entries.iter().map(|entry| {
            let indent = px((8.0 + entry.depth as f32 * 14.0) * z);
            let row_icon = if entry.is_dir {
                if entry.expanded {
                    "folder-open"
                } else {
                    "folder"
                }
            } else {
                "file"
            };
            let dot_color = if entry.is_dir {
                None
            } else {
                entry.status.dot_color()
            };
            let mut row = div()
                .h(row_h)
                .flex()
                .items_center()
                .gap(px(6.0 * z))
                .pl(indent)
                .pr(px(4.0 * z));
            if entry.is_dir {
                row = row.child(
                    div()
                        .flex_none()
                        .w(chevron_size)
                        .h(chevron_size)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .when(chevron_size >= px(4.0), |el| {
                            el.child(
                                Icon::new(if entry.expanded {
                                    "chevron-down"
                                } else {
                                    "chevron-right"
                                })
                                .size(crate::canvas::quantize_canvas_icon_px(chevron_size))
                                .color(theme.text.secondary),
                            )
                        }),
                );
            } else {
                row = row.child(div().flex_none().w(chevron_size));
            }
            if type_icon_size >= px(4.0) {
                row = row.child(
                    Icon::new(row_icon)
                        .size(crate::canvas::quantize_canvas_icon_px(type_icon_size))
                        .color(theme.text.secondary),
                );
            }
            row = row.child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .overflow_x_hidden()
                    .text_size(section_font)
                    .text_color(if entry.is_dir {
                        text_muted
                    } else {
                        text_primary
                    })
                    .child(entry.name.clone()),
            );
            if let Some(color) = dot_color {
                row = row.child(
                    div()
                        .flex_none()
                        .w(dot_size)
                        .h(dot_size)
                        .rounded_full()
                        .bg(to_hsla(color)),
                );
            }
            row
        });

        let show_scrollbar = layout.scrollbar_thumb_bounds.is_some();
        let thumb_top = layout
            .scrollbar_thumb_bounds
            .zip(layout.scrollbar_track_bounds)
            .map(|(thumb, track)| (thumb.origin.y - track.origin.y).max(px(0.0)))
            .unwrap_or(px(0.0));
        let thumb_h = layout
            .scrollbar_thumb_bounds
            .map(|thumb| thumb.size.height)
            .unwrap_or(px(0.0));

        div()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .flex()
            .flex_row()
            .gap(scrollbar_gap)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .top(list_top)
                            .left_0()
                            .right_0()
                            .flex()
                            .flex_col()
                            .gap(row_gap)
                            .children(visible_rows),
                    ),
            )
            .when(show_scrollbar, |row| {
                row.child(
                    div()
                        .flex_none()
                        .w(scrollbar_w)
                        .h_full()
                        .relative()
                        .rounded(scrollbar_w * 0.5)
                        .bg(scroll_track)
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .top(thumb_top)
                                .w(scrollbar_w)
                                .h(thumb_h)
                                .rounded(scrollbar_w * 0.5)
                                .bg(scroll_thumb),
                        ),
                )
            })
            .into_any_element()
    };

    let mut body_col = div()
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .flex()
        .flex_col()
        .pt(extra_top)
        .px(side_pad)
        .pb(side_pad);
    if view.has_any_selected {
        body_col = body_col.gap(filter_gap).child(filter_row);
    }
    body_col = body_col.child(
        div()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(small_radius)
            .border_1()
            .border_color(field_border)
            .bg(field_bg)
            .child(body_content),
    );

    div()
        .absolute()
        .left(shape.origin.x)
        .top(shape.origin.y)
        .w(shape.size.width)
        .h(shape.size.height)
        .font_family(UI_FONT_FAMILY)
        .bg(bg)
        .border_1()
        .border_color(border)
        .rounded(med_radius)
        .shadow(elevation_shadows(&scaled_theme, Elevation::Dock))
        .flex()
        .flex_col()
        .child(header)
        .child(body_col)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_view() -> CanvasCopyFiles {
        let entries: Vec<CanvasCopyFilesPreviewEntry> = (0..12)
            .map(|i| {
                if i == 0 {
                    CanvasCopyFilesPreviewEntry {
                        path: "src".into(),
                        name: "src".into(),
                        depth: 0,
                        is_dir: true,
                        expanded: true,
                        status: CanvasCopyFilesStatus::Modified,
                    }
                } else {
                    CanvasCopyFilesPreviewEntry {
                        path: format!("src/file_{i}.rs").into(),
                        name: format!("file_{i}.rs").into(),
                        depth: 1,
                        is_dir: false,
                        expanded: false,
                        status: CanvasCopyFilesStatus::Modified,
                    }
                }
            })
            .collect();
        CanvasCopyFiles {
            label: "Sync Assets".into(),
            from_summary_status: Some(CanvasCopyFilesSummaryStatus::Modified),
            status_filter: None,
            status_counts: (11, 2, 1),
            has_any_selected: true,
            scanning: false,
            editing_label: false,
            zoom: 1.0,
            scroll_y: 0.0,
            entries: Arc::new(entries),
            header_height: 36.0,
            row_height: 22.0,
            row_gap: 4.0,
            body_padding: 8.0,
            filter_row_height: 24.0,
            filter_row_gap: 6.0,
            scrollbar_width: 6.0,
            scrollbar_gap: 4.0,
            open_button_size: 24.0,
            label_font_size: 13.0,
            section_font_size: 11.0,
            icon_size: 14.0,
            corner_radius: 10.0,
        }
    }

    #[test]
    fn layout_hit_tests_header_open_filter_chevron_and_scrollbar() {
        let view = sample_view();
        let bounds = Bounds {
            origin: point(px(100.0), px(200.0)),
            size: size(px(240.0), px(168.0)),
        };
        let layout = CopyFilesLayout::from_view(bounds, &view);
        assert!(!layout.zoom_collapsed);
        assert_eq!(layout.filter_chips.len(), 3);
        assert!(layout.scrollbar_thumb_bounds.is_some());

        let open_pt = layout.open_modal_button_bounds.center();
        assert_eq!(
            layout.hit_test(open_pt),
            Some(CopyFilesHitZone::OpenModalButton)
        );

        let header_pt = layout.label_bounds.center();
        assert_eq!(layout.hit_test(header_pt), Some(CopyFilesHitZone::Header));

        let (chip_status, chip_bounds) = layout.filter_chips[1];
        assert_eq!(chip_status, CanvasCopyFilesStatus::NewInFrom);
        assert_eq!(
            layout.hit_test(chip_bounds.center()),
            Some(CopyFilesHitZone::FilterChip(
                CanvasCopyFilesStatus::NewInFrom
            ))
        );

        let dir_chev = layout.rows[0].chevron_bounds.unwrap();
        assert_eq!(
            layout.hit_test(dir_chev.center()),
            Some(CopyFilesHitZone::RowExpand("src".into()))
        );

        let thumb = layout.scrollbar_thumb_bounds.unwrap();
        assert_eq!(
            layout.hit_test(thumb.center()),
            Some(CopyFilesHitZone::ScrollbarThumb)
        );
    }

    #[test]
    fn zoom_collapsed_layout_folds_body_and_keeps_header_open_button() {
        let mut view = sample_view();
        view.zoom = 0.2;
        let bounds = Bounds {
            origin: point(px(0.0), px(0.0)),
            size: size(px(48.0), px(33.6)),
        };
        let layout = CopyFilesLayout::from_view(bounds, &view);
        assert!(layout.zoom_collapsed);
        assert!(layout.filter_chips.is_empty());
        assert!(layout.scrollbar_thumb_bounds.is_none());
        assert_eq!(
            layout.hit_test(layout.open_modal_button_bounds.center()),
            Some(CopyFilesHitZone::OpenModalButton)
        );
    }
}
