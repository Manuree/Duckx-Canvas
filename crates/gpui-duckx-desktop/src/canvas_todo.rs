//! Canvas Todo List card: theme-driven GPUI rendering and stage-local hit-testing.
//!
//! Core-agnostic view model for `CanvasShape.todo`.

use gpui::prelude::*;
use gpui::{
    AnyElement, Bounds, FontWeight, Pixels, Point, SharedString, Styled, div, point, px, size,
};
use gpui_duckx_primitives::{Icon, elevation_shadows, to_hsla};
use gpui_duckx_theme::{Color, Elevation, FrameTier, Theme, UI_FONT_FAMILY};

use crate::canvas::CanvasShape;

pub const TODO_COLLAPSED_ZOOM_THRESHOLD: f32 = 0.3;
pub const TODO_DETAIL_PLACEHOLDER: &str = "Add details…";
const TODO_PROGRESS_FONT_SIZE: f32 = 12.0;

fn progress_label_width_local(total_tasks: usize) -> f32 {
    let digits = total_tasks.to_string().len() as f32;
    // Upper bound for "{completed} of {total}" where completed <= total.
    let chars = digits * 2.0 + 4.0;
    chars * TODO_PROGRESS_FONT_SIZE * 0.62 + 4.0
}

/// One task row view model inside [`CanvasTodoList`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanvasTodoTask {
    pub id: u64,
    pub label: SharedString,
    pub detail: SharedString,
    pub completed: bool,
    pub expanded: bool,
}

/// Core-agnostic view model for a Todo List card on [`CanvasStage`].
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasTodoList {
    pub title: SharedString,
    pub tasks: Vec<CanvasTodoTask>,
    pub zoom: f32,
    pub padding: f32,
    pub row_gap: f32,
    pub header_height: f32,
    pub footer_height: f32,
    pub task_corner_radius: f32,
    pub font_size: f32,
    pub line_height: f32,
    pub task_collapsed_height: f32,
    pub task_detail_height: f32,
    pub editing_title: bool,
    pub editing_task_label: Option<u64>,
    pub editing_task_detail: Option<u64>,
    pub dragging_task_id: Option<u64>,
}

impl CanvasTodoList {
    pub fn completed_count(&self) -> usize {
        self.tasks.iter().filter(|task| task.completed).count()
    }

    pub fn progress_label(&self) -> String {
        format!("{} of {}", self.completed_count(), self.tasks.len())
    }
}

/// Stage-local hit-test rects for one task row inside [`TodoListLayout`].
#[derive(Clone, Debug, PartialEq)]
pub struct TodoTaskRowLayout {
    pub task_id: u64,
    pub index: usize,
    pub row_bounds: Bounds<Pixels>,
    pub header_bounds: Bounds<Pixels>,
    pub checkbox_bounds: Bounds<Pixels>,
    pub label_bounds: Bounds<Pixels>,
    pub expand_bounds: Bounds<Pixels>,
    pub delete_bounds: Bounds<Pixels>,
    pub detail_bounds: Option<Bounds<Pixels>>,
}

/// Semantic hit target inside a Todo List card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TodoHitZone {
    Header,
    FooterAdd,
    TaskCheckbox(u64),
    TaskExpand(u64),
    TaskDelete(u64),
    TaskLabel(u64),
    TaskDetail(u64),
    TaskRow(u64),
}

/// Stage-local geometry of a Todo List card's header, task rows, and footer.
#[derive(Clone, Debug, PartialEq)]
pub struct TodoListLayout {
    pub zoom_collapsed: bool,
    pub header_bounds: Bounds<Pixels>,
    pub title_bounds: Bounds<Pixels>,
    pub footer_bounds: Bounds<Pixels>,
    pub add_button_bounds: Bounds<Pixels>,
    pub tasks: Vec<TodoTaskRowLayout>,
}

impl TodoListLayout {
    /// Computes stage-local hit rects from a [`CanvasTodoList`] view model.
    pub fn from_view(card_bounds: Bounds<Pixels>, todo: &CanvasTodoList) -> Self {
        let task_pairs: Vec<(u64, bool)> = todo.tasks.iter().map(|t| (t.id, t.expanded)).collect();
        Self::compute(
            card_bounds,
            todo.zoom,
            todo.padding,
            todo.row_gap,
            todo.header_height,
            todo.footer_height,
            todo.task_collapsed_height,
            todo.task_detail_height,
            &task_pairs,
        )
    }

    /// Computes header, task row, control, and footer bounds in the same coordinate space as `card_bounds`.
    #[allow(clippy::too_many_arguments)]
    pub fn compute(
        card_bounds: Bounds<Pixels>,
        zoom: f32,
        padding: f32,
        row_gap: f32,
        header_height: f32,
        footer_height: f32,
        task_collapsed_height: f32,
        task_detail_height: f32,
        tasks: &[(u64, bool)],
    ) -> Self {
        let z = zoom.max(0.05);
        if zoom < TODO_COLLAPSED_ZOOM_THRESHOLD {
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
                header_bounds: card_bounds,
                title_bounds,
                footer_bounds: zero,
                add_button_bounds: zero,
                tasks: Vec::new(),
            };
        }

        let border = px(1.0);
        let inner_x = card_bounds.origin.x + border;
        let inner_y = card_bounds.origin.y + border;
        let inner_w = (card_bounds.size.width - border * 2.0).max(px(0.0));
        let inner_h = (card_bounds.size.height - border * 2.0).max(px(0.0));

        let scale = (header_height / 40.0).clamp(0.25, 8.0);
        let shell_pad = px(4.0 * z * scale);
        let header_h = px(header_height * z).min(inner_h);
        let header_pill_h = (header_h - shell_pad * 2.0).max(px(16.0 * z));
        let header_pill_x = inner_x + shell_pad;
        let header_pill_y = inner_y + shell_pad;
        let header_pill_w = (inner_w - shell_pad * 2.0).max(px(0.0));
        let footer_h = px(footer_height * z).min((inner_h - header_h).max(px(0.0)));
        let pad_x = px(padding * z);
        let pad_y = px(padding * z);
        let gap_y = px(row_gap * z);

        let header_bounds = Bounds {
            origin: point(header_pill_x, header_pill_y),
            size: size(header_pill_w, header_pill_h),
        };
        let pill_px = px(8.0 * z * scale);
        let icon_w = px(12.0 * z * scale);
        let small_gap = px(4.0 * z * scale);
        let header_gap = px(8.0 * z);
        let available_header_w = (header_pill_w - pill_px * 2.0).max(px(0.0));
        let progress_w = px(progress_label_width_local(tasks.len()) * z).min(available_header_w);
        let title_x = header_pill_x + pill_px + icon_w + small_gap;
        let title_right = (header_pill_x + header_pill_w - pill_px - progress_w - header_gap)
            .max(title_x);
        let title_bounds = Bounds {
            origin: point(title_x, header_pill_y),
            size: size((title_right - title_x).max(px(0.0)), header_pill_h),
        };

        let footer_y = inner_y + inner_h - footer_h;
        let footer_bounds = Bounds {
            origin: point(inner_x, footer_y),
            size: size(inner_w, footer_h),
        };
        let add_w = (inner_w - shell_pad * 2.0).max(px(0.0));
        let add_h = (footer_h - shell_pad * 2.0).max(px(16.0 * z));
        let add_button_bounds = Bounds {
            origin: point(inner_x + shell_pad, footer_y + shell_pad),
            size: size(add_w, add_h),
        };

        let content_x = inner_x + pad_x;
        let content_w = (inner_w - pad_x * 2.0).max(px(0.0));
        let mut y = inner_y + header_h + pad_y;
        let collapsed_h = px(task_collapsed_height * z);
        let detail_h = px(task_detail_height * z);
        let row_px = px(8.0 * z);
        let row_gap_x = px(8.0 * z);
        let check_size = px(18.0 * z);
        let icon_btn = px(20.0 * z);

        let mut row_layouts = Vec::with_capacity(tasks.len());
        for (index, &(task_id, expanded)) in tasks.iter().enumerate() {
            if index > 0 {
                y += gap_y;
            }
            let row_h = if expanded {
                collapsed_h + detail_h
            } else {
                collapsed_h
            };
            let row_bounds = Bounds {
                origin: point(content_x, y),
                size: size(content_w, row_h),
            };
            let header_row_h = if expanded {
                (collapsed_h - border).max(px(0.0))
            } else {
                (collapsed_h - border * 2.0).max(px(0.0))
            };
            let row_header_bounds = Bounds {
                origin: point(content_x + border, y + border),
                size: size((content_w - border * 2.0).max(px(0.0)), header_row_h),
            };

            let row_inner_left = row_header_bounds.origin.x + row_px;
            let row_inner_right =
                row_header_bounds.origin.x + row_header_bounds.size.width - row_px;

            let checkbox_bounds = Bounds {
                origin: point(
                    row_inner_left,
                    row_header_bounds.origin.y + (header_row_h - check_size) * 0.5,
                ),
                size: size(check_size, check_size),
            };
            let delete_x = (row_inner_right - icon_btn).max(row_inner_left);
            let delete_bounds = Bounds {
                origin: point(
                    delete_x,
                    row_header_bounds.origin.y + (header_row_h - icon_btn) * 0.5,
                ),
                size: size(icon_btn, icon_btn),
            };
            let expand_x = (delete_x - row_gap_x - icon_btn).max(row_inner_left);
            let expand_bounds = Bounds {
                origin: point(
                    expand_x,
                    row_header_bounds.origin.y + (header_row_h - icon_btn) * 0.5,
                ),
                size: size(icon_btn, icon_btn),
            };
            let label_x = checkbox_bounds.origin.x + check_size + row_gap_x;
            let label_w = (expand_x - row_gap_x - label_x).max(px(0.0));
            let label_bounds = Bounds {
                origin: point(label_x, row_header_bounds.origin.y),
                size: size(label_w, header_row_h),
            };

            let detail_bounds = expanded.then(|| Bounds {
                origin: point(
                    row_header_bounds.origin.x,
                    row_header_bounds.origin.y + header_row_h,
                ),
                size: size(
                    row_header_bounds.size.width,
                    (row_h - border * 2.0 - header_row_h).max(px(0.0)),
                ),
            });

            row_layouts.push(TodoTaskRowLayout {
                task_id,
                index,
                row_bounds,
                header_bounds: row_header_bounds,
                checkbox_bounds,
                label_bounds,
                expand_bounds,
                delete_bounds,
                detail_bounds,
            });
            y += row_h;
        }

        Self {
            zoom_collapsed: false,
            header_bounds,
            title_bounds,
            footer_bounds,
            add_button_bounds,
            tasks: row_layouts,
        }
    }

    /// Returns the semantic target at stage-local point `pt`, if any.
    pub fn hit_test(&self, pt: Point<Pixels>) -> Option<TodoHitZone> {
        if self.zoom_collapsed {
            return self
                .header_bounds
                .contains(&pt)
                .then_some(TodoHitZone::Header);
        }
        if self.add_button_bounds.contains(&pt) {
            return Some(TodoHitZone::FooterAdd);
        }
        if self.header_bounds.contains(&pt) {
            return Some(TodoHitZone::Header);
        }
        for row in &self.tasks {
            if !row.row_bounds.contains(&pt) {
                continue;
            }
            if row.checkbox_bounds.contains(&pt) {
                return Some(TodoHitZone::TaskCheckbox(row.task_id));
            }
            if row.expand_bounds.contains(&pt) {
                return Some(TodoHitZone::TaskExpand(row.task_id));
            }
            if row.delete_bounds.contains(&pt) {
                return Some(TodoHitZone::TaskDelete(row.task_id));
            }
            if row.detail_bounds.is_some_and(|detail| detail.contains(&pt)) {
                return Some(TodoHitZone::TaskDetail(row.task_id));
            }
            if row.label_bounds.contains(&pt) {
                return Some(TodoHitZone::TaskLabel(row.task_id));
            }
            return Some(TodoHitZone::TaskRow(row.task_id));
        }
        None
    }

    /// Returns the task insertion index `[0..=tasks.len()]` corresponding to `screen_y`.
    pub fn drop_index(&self, screen_y: Pixels) -> usize {
        for row in &self.tasks {
            let mid_y = row.row_bounds.origin.y + row.row_bounds.size.height * 0.5;
            if screen_y < mid_y {
                return row.index;
            }
        }
        self.tasks.len()
    }
}

pub(crate) fn render_canvas_todo_list(
    shape: &CanvasShape,
    todo: &CanvasTodoList,
    theme: &Theme,
) -> AnyElement {
    let card_bounds = Bounds {
        origin: shape.origin,
        size: shape.size,
    };
    let layout = TodoListLayout::from_view(card_bounds, todo);
    let z = todo.zoom.max(0.05);
    let content_scale = (todo.header_height / 40.0).clamp(0.25, 8.0);
    let scaled_theme = theme.scaled(z * content_scale);
    let med_radius = px(scaled_theme.frame.radius(FrameTier::Medium));
    let small_radius = px(scaled_theme.frame.radius(FrameTier::Small));
    let radius_min = px(scaled_theme.frame.radius_min.max(3.0 * z));
    let shell_pad = px(4.0 * z * content_scale);
    let pill_px = px(8.0 * z * content_scale);
    let pill_icon = px(12.0 * z * content_scale);
    let small_gap = px(4.0 * z * content_scale);

    let outer_bg = to_hsla(theme.panel.bg);
    let outer_border = to_hsla(theme.border);
    let field_bg = to_hsla(theme.field.bg);
    let field_border = to_hsla(theme.field.border);
    let text_primary = to_hsla(theme.text.primary);
    let text_secondary = to_hsla(theme.text.secondary);
    let accent = to_hsla(theme.accent);
    let on_accent_fg = {
        let light_fg = theme.button.danger_hover_fg;
        let dark_fg = theme.text.primary;
        if Color::contrast_ratio(light_fg, theme.accent)
            >= Color::contrast_ratio(dark_fg, theme.accent)
        {
            light_fg
        } else {
            dark_fg
        }
    };
    let hover_bg = to_hsla(
        theme
            .button
            .hover_bg
            .with_alpha(theme.button.hover_bg_opacity),
    );
    let danger_fg = to_hsla(theme.button.danger_fg);

    let title_text = if todo.title.trim().is_empty() {
        SharedString::from("Todo List")
    } else {
        todo.title.clone()
    };
    let title_font = px(14.0 * z).max(px(4.0));

    let shell = div()
        .id(SharedString::from(format!("canvas-todo-{}", shape.id)))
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
                    .px(pill_px)
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(small_gap)
                    .overflow_hidden()
                    .when(pill_icon >= px(4.0), |el| {
                        el.child(
                            div().flex_shrink_0().child(
                                Icon::new("list-check")
                                    .size(crate::canvas::quantize_canvas_icon_px(pill_icon))
                                    .color(theme.accent),
                            ),
                        )
                    })
                    .child(if todo.editing_title {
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

    let pad_x = px(todo.padding * z);
    let pad_y = px(todo.padding * z);
    let header_h = px(todo.header_height * z);
    let header_pill_h = layout.header_bounds.size.height;
    let footer_h = layout.footer_bounds.size.height;
    let row_gap = px(todo.row_gap * z);
    let row_px = px(8.0 * z);
    let row_gap_x = px(8.0 * z);
    let check_size = px(18.0 * z);
    let check_icon = px(14.0 * z);
    let icon_btn = px(20.0 * z);
    let icon_size = px(14.0 * z);
    let font_size = px(todo.font_size * z).max(px(4.0));
    let line_height = px(todo.line_height * z).max(px(5.0));
    let detail_font = px((todo.font_size * 0.92).max(10.0) * z).max(px(4.0));
    let detail_line = px((todo.line_height * 0.95).max(12.0) * z).max(px(5.0));
    let detail_px = px(10.0 * z);
    let detail_py = px(4.0 * z);
    let footer_font = px(13.0 * z).max(px(4.0));
    let footer_icon = px(14.0 * z);
    let footer_gap = px(6.0 * z);
    let collapsed_h = px(todo.task_collapsed_height * z);
    let detail_h = px(todo.task_detail_height * z);
    let header_gap = px(8.0 * z);
    let progress_font = px(TODO_PROGRESS_FONT_SIZE * z).max(px(4.0));
    let progress_text = SharedString::from(todo.progress_label());

    let header = div()
        .flex_shrink_0()
        .w_full()
        .h(header_h)
        .p(shell_pad)
        .flex()
        .items_center()
        .child(
            div()
                .w_full()
                .h(header_pill_h)
                .px(pill_px)
                .rounded(small_radius)
                .bg(field_bg)
                .flex()
                .items_center()
                .gap(header_gap)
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
                                    Icon::new("list-check")
                                        .size(crate::canvas::quantize_canvas_icon_px(pill_icon))
                                        .color(theme.accent),
                                ),
                            )
                        })
                        .child(if todo.editing_title {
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
                        }),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(progress_font)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(text_secondary)
                        .whitespace_nowrap()
                        .child(progress_text),
                ),
        );

    let task_rows = todo.tasks.iter().map(|task| {
        let is_dragging = todo.dragging_task_id == Some(task.id);
        let row_h = if task.expanded {
            collapsed_h + detail_h
        } else {
            collapsed_h
        };
        let header_row_h = if task.expanded {
            (collapsed_h - px(1.0)).max(px(0.0))
        } else {
            (collapsed_h - px(2.0)).max(px(0.0))
        };
        let label_color = if task.completed { accent } else { text_primary };
        let label_text = if task.label.is_empty() {
            SharedString::from("New task")
        } else {
            task.label.clone()
        };
        let editing_label = todo.editing_task_label == Some(task.id);
        let editing_detail = todo.editing_task_detail == Some(task.id);
        let detail_is_placeholder =
            task.detail.is_empty() || task.detail.as_ref() == TODO_DETAIL_PLACEHOLDER;
        let detail_text = if detail_is_placeholder {
            SharedString::from(TODO_DETAIL_PLACEHOLDER)
        } else {
            task.detail.clone()
        };
        let chevron = if task.expanded {
            "chevron-up"
        } else {
            "chevron-down"
        };

        let checkbox = div()
            .flex_none()
            .w(check_size)
            .h(check_size)
            .rounded(radius_min)
            .border_1()
            .bg(if task.completed { accent } else { outer_bg })
            .border_color(if task.completed { accent } else { field_border })
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .when(task.completed && check_icon >= px(4.0), |el| {
                el.child(
                    Icon::new("check")
                        .size(crate::canvas::quantize_canvas_icon_px(check_icon))
                        .color(on_accent_fg),
                )
            });

        let label_cell: AnyElement = if editing_label {
            div().flex_1().min_w(px(0.0)).into_any_element()
        } else {
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(font_size)
                .line_height(line_height)
                .text_color(label_color)
                .overflow_x_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(label_text)
                .into_any_element()
        };

        let expand_btn = div()
            .flex_none()
            .w(icon_btn)
            .h(icon_btn)
            .rounded(px(4.0 * z))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .when(icon_size >= px(4.0), |el| {
                el.child(
                    Icon::new(chevron)
                        .size(crate::canvas::quantize_canvas_icon_px(icon_size))
                        .color(theme.text.secondary),
                )
            });

        let delete_btn = div()
            .flex_none()
            .w(icon_btn)
            .h(icon_btn)
            .rounded(px(4.0 * z))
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

        div()
            .w_full()
            .h(row_h)
            .flex_shrink_0()
            .bg(field_bg)
            .border_1()
            .border_color(if is_dragging { accent } else { field_border })
            .rounded(small_radius)
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .flex_shrink_0()
                    .w_full()
                    .h(header_row_h)
                    .px(row_px)
                    .flex()
                    .items_center()
                    .gap(row_gap_x)
                    .child(checkbox)
                    .child(label_cell)
                    .child(expand_btn)
                    .child(delete_btn),
            )
            .when(task.expanded, |row| {
                row.child(if editing_detail {
                    div()
                        .flex_1()
                        .min_h(px(0.0))
                        .w_full()
                        .border_t_1()
                        .border_color(outer_border)
                        .into_any_element()
                } else {
                    div()
                        .flex_1()
                        .min_h(px(0.0))
                        .w_full()
                        .px(detail_px)
                        .py(detail_py)
                        .border_t_1()
                        .border_color(outer_border)
                        .text_size(detail_font)
                        .line_height(detail_line)
                        .text_color(text_secondary)
                        .overflow_hidden()
                        .when(detail_is_placeholder, |cell| cell.opacity(0.72))
                        .child(detail_text)
                        .into_any_element()
                })
            })
    });

    let body = div()
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .px(pad_x)
        .py(pad_y)
        .flex()
        .flex_col()
        .gap(row_gap)
        .overflow_hidden()
        .children(task_rows);

    let add_btn = div()
        .w_full()
        .h(layout.add_button_bounds.size.height)
        .rounded(small_radius)
        .flex()
        .items_center()
        .justify_center()
        .gap(footer_gap)
        .text_size(footer_font)
        .font_weight(FontWeight::MEDIUM)
        .text_color(accent)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .when(footer_icon >= px(4.0), |el| {
            el.child(
                Icon::new("plus")
                    .size(crate::canvas::quantize_canvas_icon_px(footer_icon))
                    .color(theme.accent),
            )
        })
        .child("Add task");

    let footer = div()
        .flex_shrink_0()
        .w_full()
        .h(footer_h)
        .p(shell_pad)
        .flex()
        .items_center()
        .justify_center()
        .child(add_btn);

    shell
        .flex()
        .flex_col()
        .child(header)
        .child(body)
        .child(footer)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_bounds() -> Bounds<Pixels> {
        Bounds::new(point(px(100.0), px(50.0)), size(px(320.0), px(232.0)))
    }

    #[test]
    fn layout_hit_test_distinguishes_header_controls_detail_and_footer() {
        let layout = TodoListLayout::compute(
            sample_bounds(),
            1.0,
            8.0,
            8.0,
            40.0,
            40.0,
            36.0,
            56.0,
            &[(1, false), (2, true)],
        );
        assert!(!layout.zoom_collapsed);
        assert_eq!(layout.tasks.len(), 2);

        let header_mid = point(px(180.0), px(70.0));
        assert_eq!(layout.hit_test(header_mid), Some(TodoHitZone::Header));

        let add_mid = layout.add_button_bounds.center();
        assert_eq!(layout.hit_test(add_mid), Some(TodoHitZone::FooterAdd));

        let row0 = &layout.tasks[0];
        assert_eq!(
            layout.hit_test(row0.checkbox_bounds.center()),
            Some(TodoHitZone::TaskCheckbox(1))
        );
        assert_eq!(
            layout.hit_test(row0.label_bounds.center()),
            Some(TodoHitZone::TaskLabel(1))
        );
        assert_eq!(
            layout.hit_test(row0.expand_bounds.center()),
            Some(TodoHitZone::TaskExpand(1))
        );
        assert_eq!(
            layout.hit_test(row0.delete_bounds.center()),
            Some(TodoHitZone::TaskDelete(1))
        );
        assert!(row0.detail_bounds.is_none());

        let row1 = &layout.tasks[1];
        let detail_mid = row1.detail_bounds.unwrap().center();
        assert_eq!(
            layout.hit_test(detail_mid),
            Some(TodoHitZone::TaskDetail(2))
        );

        assert_eq!(layout.drop_index(row0.row_bounds.origin.y + px(4.0)), 0);
        assert_eq!(layout.drop_index(row1.row_bounds.origin.y + px(10.0)), 1);
        assert_eq!(
            layout.drop_index(row1.row_bounds.origin.y + row1.row_bounds.size.height + px(2.0)),
            2
        );
    }

    #[test]
    fn zoom_collapsed_only_hits_header() {
        let layout = TodoListLayout::compute(
            sample_bounds(),
            0.25,
            8.0,
            8.0,
            40.0,
            40.0,
            36.0,
            56.0,
            &[(1, false)],
        );
        assert!(layout.zoom_collapsed);
        assert!(layout.tasks.is_empty());
        assert_eq!(
            layout.hit_test(point(px(200.0), px(120.0))),
            Some(TodoHitZone::Header)
        );
    }

    #[test]
    fn progress_label_formats_checked_of_total_and_title_bounds_reserves_space() {
        let todo = CanvasTodoList {
            title: "Todo List".into(),
            tasks: vec![
                CanvasTodoTask {
                    id: 1,
                    label: "Task 1".into(),
                    detail: "".into(),
                    completed: true,
                    expanded: false,
                },
                CanvasTodoTask {
                    id: 2,
                    label: "Task 2".into(),
                    detail: "".into(),
                    completed: false,
                    expanded: false,
                },
            ],
            zoom: 1.0,
            padding: 8.0,
            row_gap: 8.0,
            header_height: 40.0,
            footer_height: 40.0,
            task_corner_radius: 6.0,
            font_size: 14.0,
            line_height: 18.0,
            task_collapsed_height: 36.0,
            task_detail_height: 56.0,
            editing_title: false,
            editing_task_label: None,
            editing_task_detail: None,
            dragging_task_id: None,
        };
        assert_eq!(todo.completed_count(), 1);
        assert_eq!(todo.progress_label(), "1 of 2");

        let layout = TodoListLayout::from_view(sample_bounds(), &todo);
        let title_right = layout.title_bounds.origin.x + layout.title_bounds.size.width;
        let header_inner_right =
            layout.header_bounds.origin.x + layout.header_bounds.size.width - px(8.0);
        assert!(title_right < header_inner_right);
        assert!(layout.title_bounds.size.width > px(180.0));
    }
}
