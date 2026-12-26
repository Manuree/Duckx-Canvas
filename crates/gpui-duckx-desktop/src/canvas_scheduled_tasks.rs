//! Canvas Scheduled Tasks (Gantt timeline) card: theme-driven GPUI rendering
//! and stage-local hit-testing with viewport column culling and zoom folding.
//!
//! Core-agnostic view model for `CanvasShape.scheduled_tasks`.

use gpui::prelude::*;
use gpui::{
    AnyElement, Bounds, CursorStyle, FontWeight, Pixels, Point, SharedString, Styled, div, point,
    px, size,
};
use gpui_duckx_primitives::{Icon, elevation_shadows, to_hsla};
use gpui_duckx_theme::{Color, Elevation, FrameTier, Theme, UI_FONT_FAMILY};

use crate::canvas::CanvasShape;

pub const SCHEDULED_COLLAPSED_ZOOM_THRESHOLD: f32 = 0.3;

/// Merged context header cell in object-local timeline coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasScheduledContextGroup {
    pub label: SharedString,
    pub left_local: f32,
    pub width_local: f32,
}

/// Thinned tick header label in object-local timeline coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasScheduledTickLabel {
    pub label: SharedString,
    pub left_local: f32,
    pub width_local: f32,
}

/// Single Gantt bar view model inside [`CanvasScheduledTask`].
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasScheduledBar {
    pub id: u64,
    pub name: SharedString,
    pub lane: usize,
    pub left_local: f32,
    pub width_local: f32,
}

/// Single row view model inside [`CanvasScheduledTasks`].
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasScheduledTask {
    pub id: u64,
    pub name: SharedString,
    pub color: Color,
    pub lane_count: usize,
    pub bars: Vec<CanvasScheduledBar>,
}

/// Core-agnostic view model for a Scheduled Tasks card on [`CanvasStage`].
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasScheduledTasks {
    pub title: SharedString,
    pub granularity_label: SharedString,
    pub view_menu_open: bool,
    pub tasks: Vec<CanvasScheduledTask>,
    pub zoom: f32,
    pub scroll_x: f32,
    pub col_width_local: f32,
    pub columns_len: usize,
    pub content_width_local: f32,
    pub first_col: usize,
    pub last_col: usize,
    pub has_context_tier: bool,
    pub context_groups: Vec<CanvasScheduledContextGroup>,
    pub tick_labels: Vec<CanvasScheduledTickLabel>,
    pub now_x_local: Option<f32>,
    pub now_label: SharedString,
    pub header_height: f32,
    pub axis_header_height: f32,
    pub footer_height: f32,
    pub row_height: f32,
    pub label_col_width: f32,
    pub scrollbar_height: f32,
    pub title_font_size: f32,
    pub small_font_size: f32,
    pub editing_title: bool,
    pub editing_task_name: Option<u64>,
    pub editing_bar_name: Option<(u64, u64)>,
}

/// Stage-local hit-test rects for one visible Gantt bar inside [`ScheduledTaskRowLayout`].
#[derive(Clone, Debug, PartialEq)]
pub struct ScheduledBarLayout {
    pub bar_id: u64,
    pub bounds: Bounds<Pixels>,
    pub resize_start_bounds: Bounds<Pixels>,
    pub resize_end_bounds: Bounds<Pixels>,
    pub body_bounds: Bounds<Pixels>,
    pub delete_button_bounds: Option<Bounds<Pixels>>,
}

/// Stage-local hit-test rects for one task row inside [`ScheduledTasksLayout`].
#[derive(Clone, Debug, PartialEq)]
pub struct ScheduledTaskRowLayout {
    pub task_id: u64,
    pub row_bounds: Bounds<Pixels>,
    pub label_col_bounds: Bounds<Pixels>,
    pub color_chip_bounds: Bounds<Pixels>,
    pub name_bounds: Bounds<Pixels>,
    pub delete_button_bounds: Bounds<Pixels>,
    pub timeline_bounds: Bounds<Pixels>,
    pub bars: Vec<ScheduledBarLayout>,
}

/// Semantic hit target inside a Scheduled Tasks card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScheduledTasksHitZone {
    Header,
    GranularityButton,
    AddTaskButton,
    ScrollbarThumb,
    ScrollbarTrack,
    TaskColorChip(u64),
    TaskName(u64),
    TaskDelete(u64),
    BarDelete(u64, u64),
    BarResizeStart(u64, u64),
    BarResizeEnd(u64, u64),
    BarBody(u64, u64),
    EmptyTimelineCell { task_id: u64, col_index: usize },
}

/// Stage-local geometry of a Scheduled Tasks card's header, axis, task rows, bars, and footer.
#[derive(Clone, Debug, PartialEq)]
pub struct ScheduledTasksLayout {
    pub zoom_collapsed: bool,
    pub card_bounds: Bounds<Pixels>,
    pub header_bounds: Bounds<Pixels>,
    pub title_bounds: Bounds<Pixels>,
    pub granularity_button_bounds: Bounds<Pixels>,
    pub axis_bounds: Bounds<Pixels>,
    pub timeline_viewport_bounds: Bounds<Pixels>,
    pub footer_bounds: Bounds<Pixels>,
    pub add_task_button_bounds: Bounds<Pixels>,
    pub scrollbar_track_bounds: Bounds<Pixels>,
    pub scrollbar_thumb_bounds: Option<Bounds<Pixels>>,
    pub scroll_x: f32,
    pub zoom: f32,
    pub col_width_local: f32,
    pub columns_len: usize,
    pub content_width_local: f32,
    pub viewport_width_local: f32,
    pub rows: Vec<ScheduledTaskRowLayout>,
}

fn intersect_bounds(a: Bounds<Pixels>, b: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
    let left = a.origin.x.max(b.origin.x);
    let top = a.origin.y.max(b.origin.y);
    let right = (a.origin.x + a.size.width).min(b.origin.x + b.size.width);
    let bottom = (a.origin.y + a.size.height).min(b.origin.y + b.size.height);
    if right <= left || bottom <= top {
        None
    } else {
        Some(Bounds {
            origin: point(left, top),
            size: size(right - left, bottom - top),
        })
    }
}

fn granularity_button_width_local(label: &str, small_font_size: f32) -> f32 {
    let chars = label.chars().count().max(3) as f32;
    chars * small_font_size * 0.62 + 28.0
}

impl ScheduledTasksLayout {
    /// Computes stage-local hit rects from a [`CanvasScheduledTasks`] view model.
    pub fn from_view(card_bounds: Bounds<Pixels>, grid: &CanvasScheduledTasks) -> Self {
        let z = grid.zoom.max(0.05);
        if grid.zoom < SCHEDULED_COLLAPSED_ZOOM_THRESHOLD {
            let pad_x = px(16.0 * z);
            let title_bounds = Bounds {
                origin: point(card_bounds.origin.x + pad_x, card_bounds.origin.y),
                size: size(
                    (card_bounds.size.width - pad_x * 2.0).max(px(0.0)),
                    card_bounds.size.height.max(px(0.0)),
                ),
            };
            let zero = Bounds::default();
            return Self {
                zoom_collapsed: true,
                card_bounds,
                header_bounds: card_bounds,
                title_bounds,
                granularity_button_bounds: zero,
                axis_bounds: zero,
                timeline_viewport_bounds: zero,
                footer_bounds: zero,
                add_task_button_bounds: zero,
                scrollbar_track_bounds: zero,
                scrollbar_thumb_bounds: None,
                scroll_x: grid.scroll_x,
                zoom: z,
                col_width_local: grid.col_width_local,
                columns_len: grid.columns_len,
                content_width_local: grid.content_width_local,
                viewport_width_local: 0.0,
                rows: Vec::new(),
            };
        }

        let border = px(1.0);
        let inner_x = card_bounds.origin.x + border;
        let inner_y = card_bounds.origin.y + border;
        let inner_w = (card_bounds.size.width - border * 2.0).max(px(0.0));
        let inner_h = (card_bounds.size.height - border * 2.0).max(px(0.0));

        let scale = (grid.header_height / 40.0).clamp(0.25, 8.0);
        let shell_pad = px(4.0 * z * scale);
        let header_h = px(grid.header_height * z).min(inner_h);
        let pill_h = (header_h - shell_pad * 3.0).max(px(16.0 * z));
        let pill_x = inner_x + shell_pad;
        let pill_y = inner_y + shell_pad;
        let pill_w = (inner_w - shell_pad * 2.0).max(px(0.0));

        let table_x = inner_x + shell_pad;
        let table_y = pill_y + pill_h + shell_pad;
        let table_w = pill_w;
        let table_h = (inner_y + inner_h - shell_pad - table_y).max(px(0.0));
        let tx = table_x + border;
        let ty = table_y + border;
        let tw = (table_w - border * 2.0).max(px(0.0));
        let th = (table_h - border * 2.0).max(px(0.0));

        let axis_h = px(grid.axis_header_height * z).min(th);
        let footer_h = px(grid.footer_height * z).min((th - axis_h).max(px(0.0)));
        let footer_inner_h = footer_h;

        let pill_pl = px(8.0 * z * scale);
        let pill_pr = px(4.0 * z * scale);
        let icon_w = px(12.0 * z * scale);
        let small_gap = px(4.0 * z * scale);
        let header_bounds = Bounds {
            origin: point(pill_x, pill_y),
            size: size(pill_w, pill_h),
        };
        let gran_w = px(granularity_button_width_local(
            grid.granularity_label.as_ref(),
            grid.small_font_size,
        ) * z)
        .min((pill_w - pill_pl - pill_pr).max(px(0.0)));
        let gran_h = px(20.0 * z).min((pill_h - px(4.0 * z)).max(px(12.0 * z)));
        let granularity_button_bounds = Bounds {
            origin: point(
                pill_x + pill_w - pill_pr - gran_w,
                pill_y + (pill_h - gran_h) * 0.5,
            ),
            size: size(gran_w, gran_h),
        };
        let title_x = pill_x + pill_pl + icon_w + small_gap;
        let title_w =
            (granularity_button_bounds.origin.x - px(6.0 * z) - title_x).max(px(0.0));
        let title_bounds = Bounds {
            origin: point(title_x, pill_y),
            size: size(title_w, pill_h),
        };

        let label_w = px(grid.label_col_width * z).min(tw);
        let timeline_x = tx + label_w;
        let timeline_w = (tw - label_w).max(px(0.0));
        let axis_bounds = Bounds {
            origin: point(tx, ty),
            size: size(tw, axis_h),
        };
        let timeline_viewport_bounds = Bounds {
            origin: point(timeline_x, ty),
            size: size(timeline_w, (th - footer_inner_h).max(px(0.0))),
        };

        let footer_y = ty + th - footer_inner_h;
        let footer_bounds = Bounds {
            origin: point(tx, footer_y),
            size: size(tw, footer_inner_h),
        };
        let add_task_button_bounds = Bounds {
            origin: point(tx, footer_y),
            size: size(label_w, footer_inner_h),
        };
        let scrollbar_track_bounds = Bounds {
            origin: point(timeline_x, footer_y),
            size: size(timeline_w, footer_inner_h),
        };

        let viewport_local = timeline_w.as_f32() / z;
        let content_local = grid.content_width_local;
        let show_scrollbar = content_local > viewport_local + 0.5;
        let scrollbar_thumb_bounds = show_scrollbar.then(|| {
            let max_scroll = (content_local - viewport_local).max(0.0001);
            let thumb_ratio = (viewport_local / content_local.max(1.0)).clamp(0.05, 1.0);
            let thumb_w = timeline_w * thumb_ratio;
            let travel = (timeline_w - thumb_w).max(px(0.0));
            let scroll_ratio = (grid.scroll_x / max_scroll).clamp(0.0, 1.0);
            let thumb_left = travel * scroll_ratio;
            Bounds {
                origin: point(timeline_x + thumb_left, footer_y),
                size: size(thumb_w, footer_inner_h),
            }
        });

        let scroll_offset = px(grid.scroll_x * z);
        let visible_x_start = grid.scroll_x;
        let visible_x_end = grid.scroll_x + viewport_local;
        let row_unit_h = px(grid.row_height * z);
        let row_px = px(6.0 * z);
        let row_gap = px(4.0 * z);
        let chip_size = px(16.0 * z);
        let del_btn_size = px(16.0 * z);
        let edge_w_base = px(14.0 * z);
        let del_bar_size = px((grid.small_font_size + 7.0) * z);

        let mut y = ty + axis_h;
        let mut rows = Vec::with_capacity(grid.tasks.len());
        for task in &grid.tasks {
            let row_h = row_unit_h * task.lane_count.max(1) as f32;
            let row_bounds = Bounds {
                origin: point(tx, y),
                size: size(tw, row_h),
            };
            let label_col_bounds = Bounds {
                origin: point(tx, y),
                size: size(label_w, row_h),
            };
            let color_chip_bounds = Bounds {
                origin: point(tx + row_px, y + (row_h - chip_size) * 0.5),
                size: size(chip_size, chip_size),
            };
            let del_x = (tx + label_w - row_px - del_btn_size).max(tx + row_px);
            let delete_button_bounds = Bounds {
                origin: point(del_x, y + (row_h - del_btn_size) * 0.5),
                size: size(del_btn_size, del_btn_size),
            };
            let name_x = color_chip_bounds.origin.x + chip_size + row_gap;
            let name_w = (del_x - row_gap - name_x).max(px(0.0));
            let name_bounds = Bounds {
                origin: point(name_x, y),
                size: size(name_w, row_h),
            };
            let timeline_bounds = Bounds {
                origin: point(timeline_x, y),
                size: size(timeline_w, row_h),
            };

            let mut bars = Vec::new();
            for bar in &task.bars {
                if bar.left_local + bar.width_local <= visible_x_start
                    || bar.left_local >= visible_x_end
                {
                    continue;
                }
                let raw_w = px(bar.width_local * z).max(px(4.0));
                let raw_h = (row_unit_h - px(8.0 * z)).max(px(2.0));
                let raw_x = timeline_x + px(bar.left_local * z) - scroll_offset;
                let raw_y = y + row_unit_h * bar.lane as f32 + px(4.0 * z);
                let raw_bounds = Bounds {
                    origin: point(raw_x, raw_y),
                    size: size(raw_w, raw_h),
                };
                let Some(clipped_bounds) = intersect_bounds(raw_bounds, timeline_bounds) else {
                    continue;
                };
                let edge_w = edge_w_base.min(raw_w);
                let resize_start_bounds = intersect_bounds(
                    Bounds {
                        origin: raw_bounds.origin,
                        size: size(edge_w, raw_h),
                    },
                    timeline_bounds,
                )
                .unwrap_or_default();
                let resize_end_bounds = intersect_bounds(
                    Bounds {
                        origin: point(raw_x + raw_w - edge_w, raw_y),
                        size: size(edge_w, raw_h),
                    },
                    timeline_bounds,
                )
                .unwrap_or_default();
                let delete_button_bounds = if raw_w > px(38.0 * z) {
                    intersect_bounds(
                        Bounds {
                            origin: point(
                                raw_x + raw_w - px(1.0 * z) - del_bar_size,
                                raw_y + px(1.0 * z),
                            ),
                            size: size(del_bar_size, del_bar_size),
                        },
                        timeline_bounds,
                    )
                } else {
                    None
                };

                bars.push(ScheduledBarLayout {
                    bar_id: bar.id,
                    bounds: clipped_bounds,
                    resize_start_bounds,
                    resize_end_bounds,
                    body_bounds: clipped_bounds,
                    delete_button_bounds,
                });
            }

            rows.push(ScheduledTaskRowLayout {
                task_id: task.id,
                row_bounds,
                label_col_bounds,
                color_chip_bounds,
                name_bounds,
                delete_button_bounds,
                timeline_bounds,
                bars,
            });
            y += row_h;
        }

        Self {
            zoom_collapsed: false,
            card_bounds,
            header_bounds,
            title_bounds,
            granularity_button_bounds,
            axis_bounds,
            timeline_viewport_bounds,
            footer_bounds,
            add_task_button_bounds,
            scrollbar_track_bounds,
            scrollbar_thumb_bounds,
            scroll_x: grid.scroll_x,
            zoom: z,
            col_width_local: grid.col_width_local,
            columns_len: grid.columns_len,
            content_width_local: grid.content_width_local,
            viewport_width_local: viewport_local,
            rows,
        }
    }

    /// Returns `true` when `pt` sits inside the non-collapsed card to the right of the label column.
    pub fn contains_timeline(&self, pt: Point<Pixels>) -> bool {
        !self.zoom_collapsed
            && self.card_bounds.contains(&pt)
            && pt.x >= self.timeline_viewport_bounds.origin.x
    }

    /// Returns the semantic target at stage-local point `pt`, if any.
    pub fn hit_test(&self, pt: Point<Pixels>) -> Option<ScheduledTasksHitZone> {
        if self.zoom_collapsed {
            return self
                .header_bounds
                .contains(&pt)
                .then_some(ScheduledTasksHitZone::Header);
        }
        if self.granularity_button_bounds.contains(&pt) {
            return Some(ScheduledTasksHitZone::GranularityButton);
        }
        if self.header_bounds.contains(&pt) {
            return Some(ScheduledTasksHitZone::Header);
        }
        if self.add_task_button_bounds.contains(&pt) {
            return Some(ScheduledTasksHitZone::AddTaskButton);
        }
        if self
            .scrollbar_thumb_bounds
            .is_some_and(|thumb| thumb.contains(&pt))
        {
            return Some(ScheduledTasksHitZone::ScrollbarThumb);
        }
        if self.scrollbar_track_bounds.contains(&pt) && self.scrollbar_thumb_bounds.is_some() {
            return Some(ScheduledTasksHitZone::ScrollbarTrack);
        }

        for row in &self.rows {
            if !row.row_bounds.contains(&pt) {
                continue;
            }
            if row.label_col_bounds.contains(&pt) {
                if row.color_chip_bounds.contains(&pt) {
                    return Some(ScheduledTasksHitZone::TaskColorChip(row.task_id));
                }
                if row.delete_button_bounds.contains(&pt) {
                    return Some(ScheduledTasksHitZone::TaskDelete(row.task_id));
                }
                if row.name_bounds.contains(&pt) {
                    return Some(ScheduledTasksHitZone::TaskName(row.task_id));
                }
                return None;
            }
            if row.timeline_bounds.contains(&pt) {
                for bar in row.bars.iter().rev() {
                    if !bar.bounds.contains(&pt) {
                        continue;
                    }
                    if bar
                        .delete_button_bounds
                        .is_some_and(|del| del.contains(&pt))
                    {
                        return Some(ScheduledTasksHitZone::BarDelete(row.task_id, bar.bar_id));
                    }
                    if bar.resize_start_bounds.contains(&pt) {
                        return Some(ScheduledTasksHitZone::BarResizeStart(
                            row.task_id,
                            bar.bar_id,
                        ));
                    }
                    if bar.resize_end_bounds.contains(&pt) {
                        return Some(ScheduledTasksHitZone::BarResizeEnd(row.task_id, bar.bar_id));
                    }
                    return Some(ScheduledTasksHitZone::BarBody(row.task_id, bar.bar_id));
                }

                if self.col_width_local > 0.0 && self.columns_len > 0 {
                    let local_x =
                        (pt.x - row.timeline_bounds.origin.x).as_f32() / self.zoom + self.scroll_x;
                    if local_x >= 0.0 {
                        let col_index = (local_x / self.col_width_local).floor() as usize;
                        if col_index < self.columns_len {
                            return Some(ScheduledTasksHitZone::EmptyTimelineCell {
                                task_id: row.task_id,
                                col_index,
                            });
                        }
                    }
                }
            }
            return None;
        }
        None
    }
}

pub(crate) fn render_canvas_scheduled_tasks(
    shape: &CanvasShape,
    grid: &CanvasScheduledTasks,
    theme: &Theme,
) -> AnyElement {
    let card_bounds = Bounds {
        origin: shape.origin,
        size: shape.size,
    };
    let layout = ScheduledTasksLayout::from_view(card_bounds, grid);
    let z = grid.zoom.max(0.05);
    let content_scale = (grid.header_height / 40.0).clamp(0.25, 8.0);
    let scaled_theme = theme.scaled(z * content_scale);
    let med_radius = px(scaled_theme.frame.radius(FrameTier::Medium));
    let small_radius = px(scaled_theme.frame.radius(FrameTier::Small));
    let shell_pad = px(4.0 * z * content_scale);
    let pill_pl = px(8.0 * z * content_scale);
    let pill_pr = px(4.0 * z * content_scale);
    let pill_icon = px(12.0 * z * content_scale);
    let small_gap = px(4.0 * z * content_scale);

    let outer_bg = to_hsla(theme.panel.bg);
    let outer_border = to_hsla(theme.border);
    let field_bg = to_hsla(theme.field.bg);
    let field_border = to_hsla(theme.field.border);
    let panel_bg = to_hsla(theme.panel.bg);
    let text_primary = to_hsla(theme.text.primary);
    let text_secondary = to_hsla(theme.text.secondary);
    let accent = to_hsla(theme.accent);
    let hover_bg = to_hsla(
        theme
            .button
            .hover_bg
            .with_alpha(theme.button.hover_bg_opacity),
    );
    let danger_fg = to_hsla(theme.button.danger_fg);
    let scrollbar_track = to_hsla(theme.scrollbar.track);
    let scrollbar_thumb = to_hsla(theme.scrollbar.thumb);
    let on_accent_text = {
        let light_fg = theme.button.danger_hover_fg;
        let dark_fg = theme.text.primary;
        if Color::contrast_ratio(light_fg, theme.accent)
            >= Color::contrast_ratio(dark_fg, theme.accent)
        {
            to_hsla(light_fg)
        } else {
            to_hsla(dark_fg)
        }
    };

    let title_text = if grid.title.trim().is_empty() {
        SharedString::from("Scheduled Tasks")
    } else {
        grid.title.clone()
    };
    let title_font = px((grid.title_font_size * z).max(4.0));

    let shell = div()
        .id(SharedString::from(format!("canvas-scheduled-{}", shape.id)))
        .absolute()
        .left(shape.origin.x)
        .top(shape.origin.y)
        .w(shape.size.width)
        .h(shape.size.height)
        .bg(outer_bg)
        .border_1()
        .border_color(outer_border)
        .rounded(med_radius)
        .shadow(elevation_shadows(&scaled_theme, Elevation::Dock))
        .font_family(UI_FONT_FAMILY);

    if layout.zoom_collapsed {
        return shell
            .p(shell_pad)
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .size_full()
                    .rounded(small_radius)
                    .bg(field_bg)
                    .px(pill_pl)
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(small_gap)
                    .overflow_hidden()
                    .when(pill_icon >= px(4.0), |el| {
                        el.child(
                            div().flex_shrink_0().child(
                                Icon::new("calendar")
                                    .size(crate::canvas::quantize_canvas_icon_px(pill_icon))
                                    .color(theme.accent),
                            ),
                        )
                    })
                    .child(if grid.editing_title {
                        div().flex_1().min_w(px(0.0)).into_any_element()
                    } else {
                        div()
                            .max_w_full()
                            .text_size(title_font)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(text_primary)
                            .overflow_x_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(title_text)
                            .into_any_element()
                    }),
            )
            .into_any_element();
    }

    let pill_h = layout.header_bounds.size.height;
    let axis_h = layout.axis_bounds.size.height;
    let footer_h = layout.footer_bounds.size.height;
    let label_col_w = layout.add_task_button_bounds.size.width;
    let track_w = layout.scrollbar_track_bounds.size.width;
    let padding_x = px(8.0 * z);
    let small_font = px((grid.small_font_size * z).max(4.0));
    let icon_size = px(((grid.small_font_size + 1.0) * z).max(4.0));
    let col_width = px(grid.col_width_local * z);
    let scroll_offset = px(grid.scroll_x * z);
    let content_width = col_width * grid.columns_len.max(1) as f32;
    let row_unit_h = px(grid.row_height * z);
    let now_line_width = px(2.0 * z).max(px(1.0));
    let now_pill_font = px((9.0 * z).max(4.0));
    let now_pill_half_w = px(34.0 * z);
    let visible_x_start = grid.scroll_x;
    let visible_x_end = grid.scroll_x + layout.viewport_width_local;

    let title_cell = if grid.editing_title {
        div().flex_1().min_w(px(0.0)).into_any_element()
    } else {
        div()
            .flex_1()
            .min_w(px(0.0))
            .text_size(title_font)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(text_primary)
            .overflow_x_hidden()
            .text_ellipsis()
            .whitespace_nowrap()
            .child(title_text)
            .into_any_element()
    };

    let gran_w = layout.granularity_button_bounds.size.width;
    let gran_h = layout.granularity_button_bounds.size.height;
    let granularity_button = div()
        .w(gran_w)
        .h(gran_h)
        .px(px(6.0 * z))
        .rounded(small_radius)
        .bg(panel_bg)
        .border_1()
        .border_color(field_border)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(4.0 * z))
        .text_size(small_font)
        .text_color(text_primary)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .overflow_x_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(grid.granularity_label.clone()),
        )
        .when(icon_size >= px(4.0), |el| {
            el.child(
                Icon::new(if grid.view_menu_open {
                    "chevron-up"
                } else {
                    "chevron-down"
                })
                .size(crate::canvas::quantize_canvas_icon_px(icon_size))
                .color(theme.text.secondary),
            )
        });

    let header_row = div()
        .flex_shrink_0()
        .w_full()
        .h(pill_h)
        .pl(pill_pl)
        .pr(pill_pr)
        .rounded(small_radius)
        .bg(field_bg)
        .flex()
        .items_center()
        .gap(px(6.0 * z))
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
                            Icon::new("calendar")
                                .size(crate::canvas::quantize_canvas_icon_px(pill_icon))
                                .color(theme.accent),
                        ),
                    )
                })
                .child(title_cell),
        )
        .child(granularity_button);

    let context_tier_height = if grid.has_context_tier {
        px(18.0 * z).min(axis_h)
    } else {
        px(0.0)
    };
    let tick_tier_height = (axis_h - context_tier_height).max(px(0.0));

    let context_cells: Vec<AnyElement> = grid
        .context_groups
        .iter()
        .map(|group| {
            div()
                .absolute()
                .left(px(group.left_local * z))
                .top(px(0.0))
                .w(px(group.width_local * z))
                .h(context_tier_height)
                .flex()
                .items_center()
                .justify_center()
                .text_size(small_font)
                .font_weight(FontWeight::MEDIUM)
                .text_color(text_primary)
                .text_ellipsis()
                .whitespace_nowrap()
                .overflow_hidden()
                .child(group.label.clone())
                .into_any_element()
        })
        .collect();

    let tick_labels: Vec<AnyElement> = grid
        .tick_labels
        .iter()
        .map(|tick| {
            div()
                .absolute()
                .left(px(tick.left_local * z))
                .top(context_tier_height)
                .w(px(tick.width_local * z))
                .h(tick_tier_height)
                .flex()
                .items_end()
                .justify_center()
                .pb(px(2.0 * z))
                .text_size(small_font)
                .text_color(text_secondary)
                .child(tick.label.clone())
                .into_any_element()
        })
        .collect();

    let axis_tick_lines: Vec<AnyElement> = (grid.first_col..grid.last_col)
        .map(|index| {
            div()
                .absolute()
                .left(col_width * index as f32)
                .top(context_tier_height)
                .w(px(1.0 * z).max(px(0.5)))
                .h(tick_tier_height)
                .bg(outer_border)
                .opacity(0.65)
                .into_any_element()
        })
        .collect();

    let axis_now_elements: Vec<AnyElement> = if let Some(now_x_local) = grid.now_x_local {
        let now_x = px(now_x_local * z);
        vec![
            div()
                .absolute()
                .left(now_x)
                .top(px(0.0))
                .w(now_line_width)
                .h(axis_h)
                .bg(accent)
                .opacity(0.9)
                .into_any_element(),
            div()
                .absolute()
                .left(now_x - now_pill_half_w)
                .top(px(2.0 * z))
                .px(px(4.0 * z))
                .py(px(1.0 * z))
                .rounded(px(3.0 * z))
                .bg(accent)
                .flex()
                .items_center()
                .justify_center()
                .text_size(now_pill_font)
                .font_weight(FontWeight::MEDIUM)
                .text_color(on_accent_text)
                .whitespace_nowrap()
                .child(grid.now_label.clone())
                .into_any_element(),
        ]
    } else {
        Vec::new()
    };

    let axis_inner = div()
        .absolute()
        .left(-scroll_offset)
        .top(px(0.0))
        .h(axis_h)
        .w(content_width)
        .children(context_cells)
        .children(tick_labels)
        .children(axis_tick_lines)
        .children(axis_now_elements);

    let column_header = div()
        .flex_shrink_0()
        .w_full()
        .h(axis_h)
        .flex()
        .bg(field_bg)
        .border_b_1()
        .border_color(outer_border)
        .child(
            div()
                .flex_none()
                .w(label_col_w)
                .h_full()
                .px(padding_x)
                .flex()
                .items_center()
                .border_r_1()
                .border_color(outer_border)
                .text_size(small_font)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(text_secondary)
                .child("Task"),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .h_full()
                .relative()
                .overflow_hidden()
                .child(axis_inner),
        );

    let mut body = div().flex_1().min_h(px(0.0)).w_full().flex().flex_col();
    if grid.tasks.is_empty() {
        body = body.child(
            div()
                .h(row_unit_h)
                .flex()
                .items_center()
                .justify_center()
                .text_size(small_font)
                .text_color(text_secondary)
                .child("No tasks yet"),
        );
    } else {
        let chip_size = px(16.0 * z);
        let del_btn_size = px(16.0 * z);
        let del_bar_size = px((grid.small_font_size + 7.0) * z);
        let edge_w_base = px(14.0 * z);
        let row_px = px(6.0 * z);
        let row_gap = px(4.0 * z);

        for task in &grid.tasks {
            let row_h = row_unit_h * task.lane_count.max(1) as f32;
            let editing_task_name = grid.editing_task_name == Some(task.id);
            let task_name = if task.name.is_empty() {
                SharedString::from("New task")
            } else {
                task.name.clone()
            };
            let task_color = to_hsla(task.color);

            let name_cell: AnyElement = if editing_task_name {
                div().flex_1().min_w(px(0.0)).into_any_element()
            } else {
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(small_font)
                    .text_color(text_primary)
                    .overflow_x_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(task_name)
                    .into_any_element()
            };

            let color_chip = div()
                .flex_none()
                .w(chip_size)
                .h(chip_size)
                .rounded(px(3.0 * z))
                .bg(task_color)
                .border_1()
                .border_color(outer_border)
                .cursor_pointer();

            let delete_row_btn = div()
                .flex_none()
                .w(del_btn_size)
                .h(del_btn_size)
                .rounded(px(3.0 * z))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_color(text_secondary)
                .hover(move |s| s.bg(hover_bg).text_color(danger_fg))
                .when(icon_size >= px(4.0), |el| {
                    el.child(
                        Icon::new("trash")
                            .size(crate::canvas::quantize_canvas_icon_px(icon_size))
                            .color(theme.text.secondary),
                    )
                });

            let divider_lines: Vec<AnyElement> = (grid.first_col..grid.last_col)
                .map(|index| {
                    div()
                        .absolute()
                        .left(col_width * index as f32)
                        .top(px(0.0))
                        .w(px(1.0 * z).max(px(0.5)))
                        .h_full()
                        .bg(outer_border)
                        .opacity(0.5)
                        .into_any_element()
                })
                .collect();

            let bar_elements: Vec<AnyElement> = task
                .bars
                .iter()
                .filter_map(|bar| {
                    if bar.left_local + bar.width_local <= visible_x_start
                        || bar.left_local >= visible_x_end
                    {
                        return None;
                    }
                    let bar_left = px(bar.left_local * z);
                    let bar_width = px(bar.width_local * z).max(px(4.0));
                    let bar_top = row_unit_h * bar.lane as f32 + px(4.0 * z);
                    let bar_height = (row_unit_h - px(8.0 * z)).max(px(2.0));
                    let editing_bar = grid.editing_bar_name == Some((task.id, bar.id));
                    let edge_w = edge_w_base.min(bar_width);

                    let mut bar_el = div()
                        .absolute()
                        .left(bar_left)
                        .top(bar_top)
                        .w(bar_width)
                        .h(bar_height)
                        .overflow_hidden()
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .rounded(px(4.0 * z))
                                .bg(task_color)
                                .opacity(0.95),
                        );

                    if !editing_bar {
                        bar_el = bar_el
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .px(px(6.0 * z))
                                    .flex()
                                    .items_center()
                                    .overflow_hidden()
                                    .text_size(small_font)
                                    .text_color({
                                        let light_fg = theme.button.danger_hover_fg;
                                        let dark_fg = theme.text.primary;
                                        if Color::contrast_ratio(light_fg, task.color)
                                            >= Color::contrast_ratio(dark_fg, task.color)
                                        {
                                            to_hsla(light_fg)
                                        } else {
                                            to_hsla(dark_fg)
                                        }
                                    })
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(bar.name.clone()),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .left(px(0.0))
                                    .top(px(0.0))
                                    .w(edge_w)
                                    .h_full()
                                    .cursor(CursorStyle::ResizeLeftRight),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .right(px(0.0))
                                    .top(px(0.0))
                                    .w(edge_w)
                                    .h_full()
                                    .cursor(CursorStyle::ResizeLeftRight),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .left(edge_w.min(bar_width * 0.5))
                                    .right(edge_w.min(bar_width * 0.5))
                                    .top(px(0.0))
                                    .h_full()
                                    .cursor_pointer(),
                            )
                            .when(bar_width > px(38.0 * z) && icon_size >= px(4.0), |el| {
                                el.child(
                                    div()
                                        .absolute()
                                        .top(px(1.0 * z))
                                        .right(px(1.0 * z))
                                        .w(del_bar_size)
                                        .h(del_bar_size)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(3.0 * z))
                                        .cursor_pointer()
                                        .child(
                                            Icon::new("x")
                                                .size(crate::canvas::quantize_canvas_icon_px(
                                                    icon_size,
                                                ))
                                                .color(Color::WHITE),
                                        ),
                                )
                            });
                    }
                    Some(bar_el.into_any_element())
                })
                .collect();

            let timeline_inner = div()
                .absolute()
                .left(-scroll_offset)
                .top(px(0.0))
                .h_full()
                .w(content_width)
                .children(divider_lines)
                .when_some(grid.now_x_local, |el, now_x_local| {
                    // Drawn before the bars so the "now" line sits behind them
                    // and never obscures a task bar.
                    el.child(
                        div()
                            .absolute()
                            .left(px(now_x_local * z))
                            .top(px(0.0))
                            .w(now_line_width)
                            .h_full()
                            .bg(accent)
                            .opacity(0.9),
                    )
                })
                .children(bar_elements);

            let timeline = div()
                .flex_1()
                .min_w(px(0.0))
                .h(row_h)
                .relative()
                .overflow_hidden()
                .child(timeline_inner);

            body = body.child(
                div()
                    .flex_shrink_0()
                    .w_full()
                    .h(row_h)
                    .flex()
                    .border_b_1()
                    .border_color(outer_border)
                    .child(
                        div()
                            .flex_none()
                            .w(label_col_w)
                            .h_full()
                            .px(row_px)
                            .flex()
                            .items_center()
                            .gap(row_gap)
                            .border_r_1()
                            .border_color(outer_border)
                            .child(color_chip)
                            .child(name_cell)
                            .child(delete_row_btn),
                    )
                    .child(timeline),
            );
        }
    }

    let scrollbar_h = px(grid.scrollbar_height * z).max(px(2.0));
    let scrollbar_el = if let Some(thumb_bounds) = layout.scrollbar_thumb_bounds {
        let thumb_left = thumb_bounds.origin.x - layout.scrollbar_track_bounds.origin.x;
        let thumb_w = thumb_bounds.size.width;
        div()
            .w_full()
            .h(scrollbar_h)
            .relative()
            .rounded(scrollbar_h * 0.5)
            .bg(scrollbar_track)
            .child(
                div()
                    .absolute()
                    .left(thumb_left)
                    .top(px(0.0))
                    .w(thumb_w)
                    .h(scrollbar_h)
                    .rounded(scrollbar_h * 0.5)
                    .bg(scrollbar_thumb)
                    .cursor_pointer(),
            )
            .into_any_element()
    } else {
        div().w_full().h(scrollbar_h).into_any_element()
    };

    let footer = div()
        .flex_shrink_0()
        .w_full()
        .h(footer_h)
        .flex()
        .items_stretch()
        .bg(field_bg)
        .border_t_1()
        .border_color(outer_border)
        .child(
            div()
                .flex_none()
                .w(label_col_w)
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .border_r_1()
                .border_color(outer_border)
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .when(icon_size >= px(4.0), |el| {
                    el.child(
                        Icon::new("plus")
                            .size(crate::canvas::quantize_canvas_icon_px(icon_size))
                            .color(theme.accent),
                    )
                }),
        )
        .child(
            div()
                .flex_none()
                .w(track_w)
                .h_full()
                .px(px(2.0 * z))
                .flex()
                .items_center()
                .child(scrollbar_el),
        );

    let table_well = div()
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .rounded(small_radius)
        .border_1()
        .border_color(field_border)
        .bg(panel_bg)
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(column_header)
        .child(body)
        .child(footer);

    shell
        .p(shell_pad)
        .gap(shell_pad)
        .flex()
        .flex_col()
        .child(header_row)
        .child(table_well)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_view(zoom: f32, scroll_x: f32) -> CanvasScheduledTasks {
        CanvasScheduledTasks {
            title: "Roadmap".into(),
            granularity_label: "Day".into(),
            view_menu_open: false,
            tasks: vec![
                CanvasScheduledTask {
                    id: 1,
                    name: "Task 1".into(),
                    color: Color::hex(0xf7995e),
                    lane_count: 1,
                    bars: vec![CanvasScheduledBar {
                        id: 1,
                        name: "Wide Bar".into(),
                        lane: 0,
                        left_local: 48.0,
                        width_local: 96.0,
                    }],
                },
                CanvasScheduledTask {
                    id: 2,
                    name: "Task 2".into(),
                    color: Color::hex(0x39bdf3),
                    lane_count: 1,
                    bars: vec![CanvasScheduledBar {
                        id: 2,
                        name: "Tiny".into(),
                        lane: 0,
                        left_local: 10.0,
                        width_local: 20.0,
                    }],
                },
            ],
            zoom,
            scroll_x,
            col_width_local: 48.0,
            columns_len: 16,
            content_width_local: 48.0 * 16.0,
            first_col: 0,
            last_col: 12,
            has_context_tier: true,
            context_groups: Vec::new(),
            tick_labels: Vec::new(),
            now_x_local: None,
            now_label: "".into(),
            header_height: 40.0,
            axis_header_height: 44.0,
            footer_height: 22.0,
            row_height: 36.0,
            label_col_width: 140.0,
            scrollbar_height: 8.0,
            title_font_size: 14.0,
            small_font_size: 11.0,
            editing_title: false,
            editing_task_name: None,
            editing_bar_name: None,
        }
    }

    #[test]
    fn layout_hit_test_distinguishes_controls_bars_and_empty_cells() {
        let view = sample_view(1.0, 24.0);
        let bounds = Bounds::new(point(px(100.0), px(50.0)), size(px(640.0), px(178.0)));
        let layout = ScheduledTasksLayout::from_view(bounds, &view);
        assert!(!layout.zoom_collapsed);
        assert!(layout.scrollbar_thumb_bounds.is_some());

        assert_eq!(
            layout.hit_test(layout.granularity_button_bounds.center()),
            Some(ScheduledTasksHitZone::GranularityButton)
        );
        assert_eq!(
            layout.hit_test(layout.title_bounds.center()),
            Some(ScheduledTasksHitZone::Header)
        );
        assert_eq!(
            layout.hit_test(layout.add_task_button_bounds.center()),
            Some(ScheduledTasksHitZone::AddTaskButton)
        );
        let thumb = layout.scrollbar_thumb_bounds.unwrap();
        assert_eq!(
            layout.hit_test(thumb.center()),
            Some(ScheduledTasksHitZone::ScrollbarThumb)
        );
        let track_right = point(
            layout.scrollbar_track_bounds.origin.x + layout.scrollbar_track_bounds.size.width
                - px(4.0),
            layout.scrollbar_track_bounds.center().y,
        );
        assert_eq!(
            layout.hit_test(track_right),
            Some(ScheduledTasksHitZone::ScrollbarTrack)
        );

        let row0 = &layout.rows[0];
        assert_eq!(
            layout.hit_test(row0.color_chip_bounds.center()),
            Some(ScheduledTasksHitZone::TaskColorChip(1))
        );
        assert_eq!(
            layout.hit_test(row0.name_bounds.center()),
            Some(ScheduledTasksHitZone::TaskName(1))
        );
        assert_eq!(
            layout.hit_test(row0.delete_button_bounds.center()),
            Some(ScheduledTasksHitZone::TaskDelete(1))
        );

        let bar0 = &row0.bars[0];
        let del = bar0.delete_button_bounds.unwrap();
        // BarDelete must win over BarResizeEnd!
        assert_eq!(
            layout.hit_test(del.center()),
            Some(ScheduledTasksHitZone::BarDelete(1, 1))
        );
        assert_eq!(
            layout.hit_test(point(
                bar0.resize_start_bounds.origin.x + px(4.0),
                bar0.bounds.center().y
            )),
            Some(ScheduledTasksHitZone::BarResizeStart(1, 1))
        );
        assert_eq!(
            layout.hit_test(point(
                bar0.resize_end_bounds.origin.x + bar0.resize_end_bounds.size.width - px(4.0),
                bar0.bounds.origin.y + bar0.bounds.size.height - px(3.0)
            )),
            Some(ScheduledTasksHitZone::BarResizeEnd(1, 1))
        );
        assert_eq!(
            layout.hit_test(bar0.bounds.center()),
            Some(ScheduledTasksHitZone::BarBody(1, 1))
        );

        // Empty timeline cell with scroll_x=24: at timeline_x + 25px -> local_x = 49 -> col 1.
        let empty_pt = point(
            row0.timeline_bounds.origin.x + px(24.0 + 96.0 + 4.0),
            row0.timeline_bounds.center().y,
        );
        assert_eq!(
            layout.hit_test(empty_pt),
            Some(ScheduledTasksHitZone::EmptyTimelineCell {
                task_id: 1,
                col_index: 3
            })
        );
        assert!(layout.contains_timeline(empty_pt));
        assert!(!layout.contains_timeline(row0.name_bounds.center()));
    }

    #[test]
    fn zoom_collapsed_folds_into_header_and_disables_timeline_pan() {
        let view = sample_view(0.25, 0.0);
        let bounds = Bounds::new(point(px(10.0), px(20.0)), size(px(160.0), px(45.0)));
        let layout = ScheduledTasksLayout::from_view(bounds, &view);
        assert!(layout.zoom_collapsed);
        assert!(layout.rows.is_empty());
        assert_eq!(
            layout.hit_test(bounds.center()),
            Some(ScheduledTasksHitZone::Header)
        );
        assert!(!layout.contains_timeline(bounds.center()));
    }
}
