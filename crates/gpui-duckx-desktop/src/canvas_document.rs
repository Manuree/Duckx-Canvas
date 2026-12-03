//! Canvas document cards (CodeBlock & Markdown): syntax highlighting, header hit-testing, and rendering.
//!
//! Core-agnostic view models and GPUI rendering for `CanvasShape.document`.

use gpui::prelude::*;
use gpui::{
    AnyElement, Bounds, ContentMask, Font, FontFeatures, FontStyle, FontWeight, Pixels, Point,
    SharedString, StrikethroughStyle, Styled, StyledText, TextAlign, TextRun, UnderlineStyle,
    canvas, div, point, px, size,
};
use gpui_duckx_primitives::{Icon, to_hsla};
use gpui_duckx_theme::{Color, MONO_FONT_FAMILY, UI_FONT_FAMILY};

use crate::canvas::CanvasShape;

const HEADER_BASE_HEIGHT: f32 = 30.0;
const HEADER_PAD_X: f32 = 10.0;
const HEADER_BUTTON_SIZE: f32 = 22.0;
const HEADER_ICON_SIZE: f32 = 15.0;
const HEADER_BUTTON_GAP: f32 = 2.0;
const HEADER_TITLE_GAP: f32 = 8.0;
const DEFAULT_CODE_PREVIEW: &str = "fn main() {\n    println!(\"Hello, Duckx\");\n}";

/// Kind-specific document rendering parameters for [`CanvasDocument`].
#[derive(Clone, Debug, PartialEq)]
pub enum CanvasDocumentKind {
    Code {
        language: SharedString,
        dark_highlight: bool,
        scroll_line: usize,
    },
    Markdown {
        preview: bool,
        scroll_line: usize,
        scroll_offset: f32,
        muted_color: Color,
        accent_color: Color,
        code_block_bg: Color,
    },
}

/// Core-agnostic view model for a CodeBlock or Markdown card on [`CanvasStage`].
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasDocument {
    pub filename: SharedString,
    pub content: SharedString,
    pub font_family: SharedString,
    pub font_size: Pixels,
    pub line_height: Pixels,
    pub padding: Pixels,
    pub header_bg: Color,
    pub header_border: Color,
    pub text_color: Color,
    pub icon_color: Color,
    pub hover_bg: Color,
    pub theme_toggle_icon: SharedString,
    pub zoom: f32,
    pub editing_body: bool,
    pub editing_filename: bool,
    pub kind: CanvasDocumentKind,
}

/// Interactive button inside a document card's header bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentHeaderAction {
    TogglePreview,
    ToggleTheme,
    Copy,
}

/// Computed stage-local geometry of a document card's header, filename, buttons, and body.
#[derive(Clone, Debug, PartialEq)]
pub struct DocumentHeaderLayout {
    pub header_bounds: Bounds<Pixels>,
    pub body_bounds: Bounds<Pixels>,
    pub filename_bounds: Bounds<Pixels>,
    pub buttons: Vec<(DocumentHeaderAction, Bounds<Pixels>)>,
    pub icon_size: Pixels,
    pub pad_x: Pixels,
    pub button_gap: Pixels,
}

impl DocumentHeaderLayout {
    /// Computes header, button, filename, and body bounds in the same coordinate space as `card_bounds`.
    pub fn compute(card_bounds: Bounds<Pixels>, zoom: f32, has_preview_toggle: bool) -> Self {
        let zoom = zoom.max(0.05);
        let header_h = px(HEADER_BASE_HEIGHT * zoom).min(card_bounds.size.height.max(px(0.0)));
        let pad_x = px(HEADER_PAD_X * zoom);
        let btn_size = px(HEADER_BUTTON_SIZE * zoom).min(header_h);
        let btn_gap = px(HEADER_BUTTON_GAP * zoom);
        let icon_size = px(HEADER_ICON_SIZE * zoom);
        let title_gap = px(HEADER_TITLE_GAP * zoom);

        let header_bounds = Bounds {
            origin: card_bounds.origin,
            size: size(card_bounds.size.width, header_h),
        };
        let body_bounds = Bounds {
            origin: point(card_bounds.origin.x, card_bounds.origin.y + header_h),
            size: size(
                card_bounds.size.width,
                (card_bounds.size.height - header_h).max(px(0.0)),
            ),
        };

        let actions: &[DocumentHeaderAction] = if has_preview_toggle {
            &[
                DocumentHeaderAction::TogglePreview,
                DocumentHeaderAction::ToggleTheme,
                DocumentHeaderAction::Copy,
            ]
        } else {
            &[
                DocumentHeaderAction::ToggleTheme,
                DocumentHeaderAction::Copy,
            ]
        };

        let count = actions.len();
        let total_btns_w = btn_size * count as f32 + btn_gap * count.saturating_sub(1) as f32;
        let right_edge = card_bounds.origin.x + card_bounds.size.width - pad_x;
        let btns_left = (right_edge - total_btns_w).max(card_bounds.origin.x + pad_x);
        let btn_y = card_bounds.origin.y + (header_h - btn_size) * 0.5;

        let mut buttons = Vec::with_capacity(count);
        for (ix, action) in actions.iter().copied().enumerate() {
            let x = btns_left + (btn_size + btn_gap) * ix as f32;
            buttons.push((
                action,
                Bounds {
                    origin: point(x, btn_y),
                    size: size(btn_size, btn_size),
                },
            ));
        }

        let title_x = card_bounds.origin.x + pad_x;
        let title_w = (btns_left - title_gap - title_x).max(px(0.0));
        let filename_bounds = Bounds {
            origin: point(title_x, card_bounds.origin.y),
            size: size(title_w, header_h),
        };

        Self {
            header_bounds,
            body_bounds,
            filename_bounds,
            buttons,
            icon_size,
            pad_x,
            button_gap: btn_gap,
        }
    }

    pub fn hit_button(&self, pt: Point<Pixels>) -> Option<DocumentHeaderAction> {
        self.buttons
            .iter()
            .find(|(_, bounds)| bounds.contains(&pt))
            .map(|(action, _)| *action)
    }

    pub fn in_header(&self, pt: Point<Pixels>) -> bool {
        self.header_bounds.contains(&pt)
    }

    pub fn in_body(&self, pt: Point<Pixels>) -> bool {
        self.body_bounds.contains(&pt)
    }
}

pub(crate) fn render_canvas_document(shape: &CanvasShape, doc: &CanvasDocument) -> AnyElement {
    let card_bounds = Bounds {
        origin: shape.origin,
        size: shape.size,
    };
    let has_preview = matches!(doc.kind, CanvasDocumentKind::Markdown { .. });
    let layout = DocumentHeaderLayout::compute(card_bounds, doc.zoom, has_preview);
    let hover_bg = to_hsla(doc.hover_bg);
    let zoom = doc.zoom.max(0.05);
    let header_font_size = px(12.0 * zoom).max(px(4.0));
    let header_line_height = px(16.0 * zoom).max(px(5.0));

    let buttons = layout.buttons.iter().map(|(action, bounds)| {
        let icon_name: SharedString = match action {
            DocumentHeaderAction::TogglePreview => match &doc.kind {
                CanvasDocumentKind::Markdown { preview: true, .. } => "file-text".into(),
                _ => "markdown".into(),
            },
            DocumentHeaderAction::ToggleTheme => doc.theme_toggle_icon.clone(),
            DocumentHeaderAction::Copy => "copy".into(),
        };
        let mut btn = div()
            .size(bounds.size.width)
            .rounded(px(4.0 * zoom))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg));
        if layout.icon_size >= px(4.0) {
            btn = btn.child(
                Icon::new(icon_name)
                    .size(layout.icon_size)
                    .color(doc.icon_color),
            );
        }
        btn
    });

    let title_el: AnyElement = if doc.editing_filename {
        div().flex_1().min_w(px(0.0)).into_any_element()
    } else {
        div()
            .flex_1()
            .min_w(px(0.0))
            .text_size(header_font_size)
            .line_height(header_line_height)
            .text_color(to_hsla(doc.text_color))
            .font_family(doc.font_family.clone())
            .overflow_x_hidden()
            .text_ellipsis()
            .whitespace_nowrap()
            .child(doc.filename.clone())
            .into_any_element()
    };

    let header = div()
        .h(layout.header_bounds.size.height)
        .w_full()
        .px(layout.pad_x)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(HEADER_TITLE_GAP * zoom))
        .bg(to_hsla(doc.header_bg))
        .border_b_1()
        .border_color(to_hsla(doc.header_border))
        .child(title_el)
        .child(
            div()
                .flex()
                .items_center()
                .gap(layout.button_gap)
                .children(buttons),
        );

    let body: AnyElement = if doc.editing_body {
        div().flex_1().min_h(px(0.0)).w_full().into_any_element()
    } else {
        match &doc.kind {
            CanvasDocumentKind::Code {
                language,
                dark_highlight,
                scroll_line,
            } => render_code_body(
                &doc.content,
                language,
                *dark_highlight,
                *scroll_line,
                &doc.font_family,
                doc.font_size,
                doc.line_height,
                doc.padding,
            ),
            CanvasDocumentKind::Markdown {
                preview: true,
                scroll_offset,
                muted_color,
                accent_color,
                code_block_bg,
                ..
            } => render_markdown_preview_body(
                &doc.content,
                doc.font_family.clone(),
                doc.font_size,
                doc.line_height,
                doc.padding,
                *scroll_offset * zoom,
                doc.text_color,
                *muted_color,
                *accent_color,
                *code_block_bg,
                zoom,
            ),
            CanvasDocumentKind::Markdown {
                preview: false,
                scroll_line,
                ..
            } => render_raw_lines_body(
                &doc.content,
                *scroll_line,
                &doc.font_family,
                doc.font_size,
                doc.line_height,
                doc.padding,
                doc.text_color,
            ),
        }
    };

    div()
        .id(SharedString::from(format!("canvas-doc-{}", shape.id)))
        .absolute()
        .left(shape.origin.x)
        .top(shape.origin.y)
        .w(shape.size.width)
        .h(shape.size.height)
        .bg(to_hsla(shape.fill))
        .border_1()
        .border_color(to_hsla(shape.stroke))
        .rounded(shape.corner_radius)
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(header)
        .child(body)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_code_body(
    content: &SharedString,
    language: &SharedString,
    dark_highlight: bool,
    scroll_line: usize,
    font_family: &SharedString,
    font_size: Pixels,
    line_height: Pixels,
    padding: Pixels,
) -> AnyElement {
    let source: &str = if content.is_empty() {
        DEFAULT_CODE_PREVIEW
    } else {
        content.as_ref()
    };
    let all_lines: Vec<&str> = source.split('\n').collect();
    let start = scroll_line.min(all_lines.len().saturating_sub(1));
    let code_font = Font {
        family: font_family.clone(),
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
        features: FontFeatures::default(),
        fallbacks: None,
    };
    let lines: Vec<(SharedString, Vec<TextRun>)> = all_lines[start..]
        .iter()
        .take(200)
        .map(|line| {
            let runs =
                highlight_code_line(language.as_ref(), line, code_font.clone(), dark_highlight);
            (SharedString::from((*line).to_string()), runs)
        })
        .collect();

    div()
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .overflow_hidden()
        .child(
            canvas(
                |_bounds, _window, _cx| {},
                move |body_bounds, _prepaint, window, cx| {
                    if font_size <= px(0.5) || line_height <= px(0.5) {
                        return;
                    }
                    let text_origin = point(
                        body_bounds.origin.x + padding,
                        body_bounds.origin.y + padding,
                    );
                    let content_bounds = Bounds {
                        origin: text_origin,
                        size: size(
                            (body_bounds.size.width - padding * 2.0).max(px(0.0)),
                            (body_bounds.size.height - padding * 2.0).max(px(0.0)),
                        ),
                    };
                    window.with_content_mask(
                        Some(ContentMask {
                            bounds: content_bounds,
                        }),
                        |window| {
                            for (line_index, (text, runs)) in lines.iter().enumerate() {
                                let y = text_origin.y + line_height * line_index as f32;
                                if y > content_bounds.origin.y + content_bounds.size.height {
                                    break;
                                }
                                let shaped = window.text_system().shape_line(
                                    text.clone(),
                                    font_size,
                                    runs,
                                    None,
                                );
                                let _ = shaped.paint(
                                    point(text_origin.x, y),
                                    line_height,
                                    TextAlign::Left,
                                    None,
                                    window,
                                    cx,
                                );
                            }
                        },
                    );
                },
            )
            .size_full(),
        )
        .into_any_element()
}

fn render_raw_lines_body(
    content: &SharedString,
    scroll_line: usize,
    font_family: &SharedString,
    font_size: Pixels,
    line_height: Pixels,
    padding: Pixels,
    text_color: Color,
) -> AnyElement {
    let source: &str = if content.is_empty() {
        "# Untitled"
    } else {
        content.as_ref()
    };
    let all_lines: Vec<&str> = source.split('\n').collect();
    let start = scroll_line.min(all_lines.len().saturating_sub(1));
    let body_font = Font {
        family: font_family.clone(),
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
        features: FontFeatures::default(),
        fallbacks: None,
    };
    let color = to_hsla(text_color);
    let lines: Vec<(SharedString, Vec<TextRun>)> = all_lines[start..]
        .iter()
        .take(200)
        .map(|line| {
            let text: SharedString = (*line).to_string().into();
            let run = TextRun {
                len: text.len(),
                font: body_font.clone(),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            (text, vec![run])
        })
        .collect();

    div()
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .overflow_hidden()
        .child(
            canvas(
                |_bounds, _window, _cx| {},
                move |body_bounds, _prepaint, window, cx| {
                    if font_size <= px(0.5) || line_height <= px(0.5) {
                        return;
                    }
                    let text_origin = point(
                        body_bounds.origin.x + padding,
                        body_bounds.origin.y + padding,
                    );
                    let content_bounds = Bounds {
                        origin: text_origin,
                        size: size(
                            (body_bounds.size.width - padding * 2.0).max(px(0.0)),
                            (body_bounds.size.height - padding * 2.0).max(px(0.0)),
                        ),
                    };
                    window.with_content_mask(
                        Some(ContentMask {
                            bounds: content_bounds,
                        }),
                        |window| {
                            for (line_index, (text, runs)) in lines.iter().enumerate() {
                                let y = text_origin.y + line_height * line_index as f32;
                                if y > content_bounds.origin.y + content_bounds.size.height {
                                    break;
                                }
                                let shaped = window.text_system().shape_line(
                                    text.clone(),
                                    font_size,
                                    runs,
                                    None,
                                );
                                let _ = shaped.paint(
                                    point(text_origin.x, y),
                                    line_height,
                                    TextAlign::Left,
                                    None,
                                    window,
                                    cx,
                                );
                            }
                        },
                    );
                },
            )
            .size_full(),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_markdown_preview_body(
    markdown: &SharedString,
    font_family: SharedString,
    font_size: Pixels,
    line_height: Pixels,
    padding: Pixels,
    scroll_offset_px: f32,
    text_color: Color,
    muted_color: Color,
    accent_color: Color,
    code_block_bg: Color,
    zoom: f32,
) -> AnyElement {
    let blocks = markdown_preview_blocks(
        markdown.as_ref(),
        &font_family,
        font_size,
        line_height,
        text_color,
        muted_color,
        accent_color,
        code_block_bg,
        zoom,
    );

    div()
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .p(padding)
        .overflow_hidden()
        .child(
            div()
                .w_full()
                .relative()
                .top(px(-scroll_offset_px))
                .children(blocks),
        )
        .into_any_element()
}

/// Colors and metrics for [`markdown_blocks`], for Markdown shown outside a canvas card
/// (for example release notes in `UpdateModal`).
#[derive(Clone, Debug, PartialEq)]
pub struct MarkdownStyle {
    pub font_family: SharedString,
    pub font_size: Pixels,
    pub line_height: Pixels,
    pub text_color: Color,
    pub muted_color: Color,
    pub accent_color: Color,
    pub code_block_bg: Color,
}

/// Renders Markdown with the same block parser as the Markdown card preview (headings, lists,
/// quotes, rules, fenced code, and inline spans), at 1:1 scale.
pub fn markdown_blocks(markdown: &str, style: &MarkdownStyle) -> Vec<AnyElement> {
    markdown_preview_blocks(
        markdown,
        &style.font_family,
        style.font_size,
        style.line_height,
        style.text_color,
        style.muted_color,
        style.accent_color,
        style.code_block_bg,
        1.0,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TableAlign {
    Left,
    Center,
    Right,
}

fn split_unescaped_pipes(s: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek() == Some(&'|') {
            current.push('|');
            chars.next();
        } else if ch == '|' {
            cells.push(current);
            current = String::new();
        } else {
            current.push(ch);
        }
    }
    cells.push(current);
    cells
}

fn parse_table_row(line: &str) -> Option<Vec<String>> {
    let trimmed = line.trim();
    if !trimmed.contains('|') {
        return None;
    }
    let mut cells = split_unescaped_pipes(trimmed);
    if trimmed.starts_with('|') && !cells.is_empty() {
        cells.remove(0);
    }
    if cells.last().is_some_and(|c| c.is_empty()) && trimmed.ends_with('|') {
        cells.pop();
    }
    let trimmed_cells: Vec<String> = cells.into_iter().map(|c| c.trim().to_string()).collect();
    if trimmed_cells.is_empty() {
        None
    } else {
        Some(trimmed_cells)
    }
}

fn parse_table_separator(line: &str, expected_cols: usize) -> Option<Vec<TableAlign>> {
    let cells = parse_table_row(line)?;
    if cells.len() != expected_cols || expected_cols == 0 {
        return None;
    }
    let mut aligns = Vec::with_capacity(expected_cols);
    for cell in cells {
        if cell.is_empty() {
            return None;
        }
        let leading_colon = cell.starts_with(':');
        let trailing_colon = cell.ends_with(':');
        let core = cell.strip_prefix(':').unwrap_or(&cell);
        let core = core.strip_suffix(':').unwrap_or(core);
        if core.is_empty() || !core.chars().all(|ch| ch == '-') {
            return None;
        }
        let align = match (leading_colon, trailing_colon) {
            (true, true) => TableAlign::Center,
            (false, true) => TableAlign::Right,
            _ => TableAlign::Left,
        };
        aligns.push(align);
    }
    Some(aligns)
}

#[allow(clippy::too_many_arguments)]
fn markdown_preview_blocks(
    markdown: &str,
    font_family: &SharedString,
    font_size: Pixels,
    line_height: Pixels,
    text_color: Color,
    muted_color: Color,
    accent_color: Color,
    code_block_bg: Color,
    zoom: f32,
) -> Vec<AnyElement> {
    let mut blocks = Vec::new();
    let mut in_code = false;
    let mut code_lines: Vec<String> = Vec::new();

    let push_code = |blocks: &mut Vec<AnyElement>, code_lines: &mut Vec<String>| {
        if code_lines.is_empty() {
            return;
        }
        let code = code_lines.join("\n");
        blocks.push(
            div()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .overflow_hidden()
                .my(px(5.0 * zoom))
                .p(px(8.0 * zoom))
                .rounded(px(6.0 * zoom))
                .bg(to_hsla(code_block_bg))
                .text_color(to_hsla(text_color))
                .text_size((font_size * 0.88).max(px(6.0)))
                .line_height((line_height * 0.92).max(px(8.0)))
                .font_family(MONO_FONT_FAMILY)
                .child(code)
                .into_any_element(),
        );
        code_lines.clear();
    };

    let lines: Vec<&str> = markdown.lines().collect();
    let mut i = 0usize;
    while i < lines.len() {
        let line = lines[i].trim_end();
        if line.trim_start().starts_with("```") {
            if in_code {
                push_code(&mut blocks, &mut code_lines);
                in_code = false;
            } else {
                in_code = true;
            }
            i += 1;
            continue;
        }
        if in_code {
            code_lines.push(line.to_string());
            i += 1;
            continue;
        }

        let trimmed = line.trim();
        if trimmed.is_empty() {
            blocks.push(div().h(px(7.0 * zoom)).flex_shrink_0().into_any_element());
            i += 1;
            continue;
        }

        if trimmed == "---" || trimmed == "***" || trimmed == "___" {
            blocks.push(
                div()
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .h(px(1.0))
                    .my(px(6.0 * zoom))
                    .bg(to_hsla(muted_color).opacity(0.3))
                    .into_any_element(),
            );
            i += 1;
            continue;
        }

        if i + 1 < lines.len()
            && let Some(header_cells) = parse_table_row(line)
            && let Some(aligns) = parse_table_separator(lines[i + 1], header_cells.len())
        {
            i += 2;
            let col_count = header_cells.len();
            let mut body_rows: Vec<Vec<String>> = Vec::new();
            while i < lines.len() {
                let row_line = lines[i].trim_end();
                let row_trimmed = row_line.trim();
                if row_trimmed.is_empty()
                    || row_trimmed.starts_with("```")
                    || row_trimmed.starts_with('#')
                    || !row_trimmed.contains('|')
                {
                    break;
                }
                let Some(mut row_cells) = parse_table_row(row_line) else {
                    break;
                };
                row_cells.resize(col_count, String::new());
                body_rows.push(row_cells);
                i += 1;
            }

            let cell_size = (font_size * 0.94).max(px(6.0));
            let cell_line_height = (line_height * 0.94).max(px(8.0));
            let cell_px = px(8.0 * zoom);
            let cell_py = px(4.0 * zoom);
            let outer_border = to_hsla(muted_color).opacity(0.28);
            let inner_border = to_hsla(muted_color).opacity(0.18);

            let build_cell = |text: &str,
                              weight: FontWeight,
                              align: TableAlign,
                              col_ix: usize| {
                let (plain, runs) = parse_inline_markdown_runs(
                    text,
                    font_family,
                    cell_size,
                    weight,
                    text_color,
                    accent_color,
                    code_block_bg,
                );
                let mut cell = div()
                    .flex_1()
                    .min_w_0()
                    .px(cell_px)
                    .py(cell_py)
                    .text_color(to_hsla(text_color))
                    .text_size(cell_size)
                    .line_height(cell_line_height)
                    .font_family(font_family.clone())
                    .when(col_ix > 0, |el| el.border_l_1().border_color(inner_border));
                cell = match align {
                    TableAlign::Left => cell,
                    TableAlign::Center => cell.text_center(),
                    TableAlign::Right => cell.text_right(),
                };
                cell.child(StyledText::new(plain).with_runs(runs))
            };

            let header_row = div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_row()
                .bg(to_hsla(code_block_bg))
                .when(!body_rows.is_empty(), |el| {
                    el.border_b_1().border_color(outer_border)
                })
                .children(header_cells.iter().enumerate().map(|(col_ix, cell)| {
                    build_cell(cell, FontWeight::SEMIBOLD, aligns[col_ix], col_ix)
                }));

            let mut table = div()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .my(px(5.0 * zoom))
                .rounded(px(6.0 * zoom))
                .border_1()
                .border_color(outer_border)
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(header_row);

            for (row_ix, row) in body_rows.iter().enumerate() {
                let row_el = div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .when(row_ix > 0, |el| el.border_t_1().border_color(inner_border))
                    .children(row.iter().enumerate().map(|(col_ix, cell)| {
                        build_cell(cell, FontWeight::NORMAL, aligns[col_ix], col_ix)
                    }));
                table = table.child(row_el);
            }

            blocks.push(table.into_any_element());
            continue;
        }

        let hashes = trimmed.chars().take_while(|ch| *ch == '#').count().min(6);
        if hashes > 0 && trimmed.chars().nth(hashes) == Some(' ') {
            let heading_text = trimmed[hashes + 1..].trim();
            let factor = match hashes {
                1 => 1.55,
                2 => 1.34,
                3 => 1.18,
                _ => 1.05,
            };
            let h_size = (font_size * factor).max(px(6.0));
            let h_line = (line_height * factor).max(px(8.0));
            let top_mt = if blocks.is_empty() {
                0.0
            } else if hashes <= 2 {
                8.0
            } else {
                5.0
            };
            let (plain, runs) = parse_inline_markdown_runs(
                heading_text,
                font_family,
                h_size,
                FontWeight::SEMIBOLD,
                text_color,
                accent_color,
                code_block_bg,
            );
            blocks.push(
                div()
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .mt(px(top_mt * zoom))
                    .mb(px(3.0 * zoom))
                    .text_color(to_hsla(text_color))
                    .text_size(h_size)
                    .line_height(h_line)
                    .font_family(font_family.clone())
                    .child(StyledText::new(plain).with_runs(runs))
                    .into_any_element(),
            );
            i += 1;
            continue;
        }

        let is_quote = trimmed.starts_with("> ");
        let (prefix, body, color) = if let Some(rest) = trimmed.strip_prefix("- ") {
            ("• ", rest, text_color)
        } else if let Some(rest) = trimmed.strip_prefix("* ") {
            ("• ", rest, text_color)
        } else if let Some(rest) = trimmed.strip_prefix("> ") {
            ("", rest, muted_color)
        } else {
            ("", trimmed, text_color)
        };

        let (mut plain, mut runs) = parse_inline_markdown_runs(
            body,
            font_family,
            font_size,
            FontWeight::NORMAL,
            color,
            accent_color,
            code_block_bg,
        );
        if !prefix.is_empty() {
            plain = format!("{prefix}{plain}");
            runs.insert(
                0,
                TextRun {
                    len: prefix.len(),
                    font: Font {
                        family: font_family.clone(),
                        weight: FontWeight::NORMAL,
                        style: FontStyle::Normal,
                        features: FontFeatures::default(),
                        fallbacks: None,
                    },
                    color: to_hsla(color),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                },
            );
        }

        blocks.push(
            div()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .mb(px(2.0 * zoom))
                .text_color(to_hsla(color))
                .text_size(font_size.max(px(6.0)))
                .line_height(line_height.max(px(8.0)))
                .font_family(font_family.clone())
                .when(is_quote, |el| {
                    el.pl(px(9.0 * zoom))
                        .border_l_2()
                        .border_color(to_hsla(accent_color))
                })
                .child(StyledText::new(plain).with_runs(runs))
                .into_any_element(),
        );
        i += 1;
    }

    if in_code {
        push_code(&mut blocks, &mut code_lines);
    }

    if blocks.is_empty() {
        blocks.push(
            div()
                .text_color(to_hsla(muted_color))
                .text_size(font_size.max(px(6.0)))
                .font_family(font_family.clone())
                .child("Untitled markdown")
                .into_any_element(),
        );
    }
    blocks
}

#[derive(Clone, Copy)]
struct InlineStyle {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    link: bool,
}

/// Parses inline Markdown spans (`**bold**`, `__bold__`, `*italic*`, `~~strike~~`, `` `code` ``, `[label](url)`)
/// into plain text and GPUI [`TextRun`]s.
pub fn parse_inline_markdown_runs(
    input: &str,
    font_family: &SharedString,
    font_size: Pixels,
    base_weight: FontWeight,
    base_color: Color,
    accent_color: Color,
    code_bg: Color,
) -> (String, Vec<TextRun>) {
    let mut out = String::with_capacity(input.len());
    let mut spans: Vec<(usize, InlineStyle)> = Vec::new();
    let mut idx = 0usize;

    let push_styled = |out: &mut String,
                       spans: &mut Vec<(usize, InlineStyle)>,
                       text: &str,
                       style: InlineStyle| {
        if text.is_empty() {
            return;
        }
        out.push_str(text);
        spans.push((text.len(), style));
    };

    let base_style = InlineStyle {
        bold: false,
        italic: false,
        strike: false,
        code: false,
        link: false,
    };

    while idx < input.len() {
        let rest = &input[idx..];
        if let Some(after) = rest.strip_prefix('`')
            && let Some(end) = after.find('`')
        {
            push_styled(
                &mut out,
                &mut spans,
                &after[..end],
                InlineStyle {
                    code: true,
                    ..base_style
                },
            );
            idx += 1 + end + 1;
            continue;
        }
        if let Some(after) = rest.strip_prefix("**")
            && let Some(end) = after.find("**")
        {
            push_styled(
                &mut out,
                &mut spans,
                &after[..end],
                InlineStyle {
                    bold: true,
                    ..base_style
                },
            );
            idx += 2 + end + 2;
            continue;
        }
        if let Some(after) = rest.strip_prefix("__")
            && let Some(end) = after.find("__")
        {
            push_styled(
                &mut out,
                &mut spans,
                &after[..end],
                InlineStyle {
                    bold: true,
                    ..base_style
                },
            );
            idx += 2 + end + 2;
            continue;
        }
        if let Some(after) = rest.strip_prefix("~~")
            && let Some(end) = after.find("~~")
        {
            push_styled(
                &mut out,
                &mut spans,
                &after[..end],
                InlineStyle {
                    strike: true,
                    ..base_style
                },
            );
            idx += 2 + end + 2;
            continue;
        }
        if let Some(after) = rest.strip_prefix('*')
            && !after.starts_with('*')
            && let Some(end) = after.find('*')
            && end > 0
        {
            push_styled(
                &mut out,
                &mut spans,
                &after[..end],
                InlineStyle {
                    italic: true,
                    ..base_style
                },
            );
            idx += 1 + end + 1;
            continue;
        }
        if rest.starts_with('[')
            && let Some(mid) = rest.find("](")
            && let Some(end_rel) = rest[mid + 2..].find(')')
        {
            let label = &rest[1..mid];
            push_styled(
                &mut out,
                &mut spans,
                label,
                InlineStyle {
                    link: true,
                    ..base_style
                },
            );
            idx += mid + 2 + end_rel + 1;
            continue;
        }
        let ch = rest.chars().next().unwrap();
        let len = ch.len_utf8();
        push_styled(&mut out, &mut spans, &rest[..len], base_style);
        idx += len;
    }

    if out.is_empty() {
        out.push(' ');
        spans.push((1, base_style));
    }

    let mut runs: Vec<TextRun> = Vec::with_capacity(spans.len());
    for (len, style) in spans {
        let color = if style.link {
            to_hsla(accent_color)
        } else {
            to_hsla(base_color)
        };
        let font = Font {
            family: if style.code {
                MONO_FONT_FAMILY.into()
            } else {
                font_family.clone()
            },
            weight: if style.bold {
                FontWeight::BOLD
            } else {
                base_weight
            },
            style: if style.italic {
                FontStyle::Italic
            } else {
                FontStyle::Normal
            },
            features: FontFeatures::default(),
            fallbacks: None,
        };
        let run = TextRun {
            len,
            font,
            color,
            background_color: style.code.then_some(to_hsla(code_bg)),
            underline: style.link.then_some(UnderlineStyle {
                thickness: px(1.0),
                color: Some(color),
                wavy: false,
            }),
            strikethrough: style.strike.then_some(StrikethroughStyle {
                thickness: px(1.0).max(font_size * 0.06),
                color: Some(color),
            }),
        };
        if let Some(last) = runs.last_mut()
            && last.font == run.font
            && last.color == run.color
            && last.background_color == run.background_color
            && last.underline == run.underline
            && last.strikethrough == run.strikethrough
        {
            last.len += len;
        } else {
            runs.push(run);
        }
    }

    let _ = UI_FONT_FAMILY;
    (out, runs)
}

#[derive(Clone, Copy)]
enum TokenKind {
    Plain,
    Keyword,
    String,
    Comment,
    Number,
    Punctuation,
}

/// Tokenizes one line of source code into syntax-highlighted GPUI [`TextRun`]s.
pub fn highlight_code_line(language: &str, line: &str, font: Font, dark: bool) -> Vec<TextRun> {
    let language = normalize_language(language);
    let mut runs = Vec::new();
    let mut index = 0;
    let bytes = line.as_bytes();

    while index < bytes.len() {
        let rest = &line[index..];

        if starts_line_comment(language, rest) {
            push_run(&mut runs, rest.len(), TokenKind::Comment, &font, dark);
            break;
        }

        if let Some((len, kind)) = scan_string(language, rest) {
            push_run(&mut runs, len, kind, &font, dark);
            index += len;
            continue;
        }

        let ch = rest.chars().next().unwrap_or_default();
        if ch.is_ascii_digit() {
            let len = scan_number(rest);
            push_run(&mut runs, len, TokenKind::Number, &font, dark);
            index += len;
            continue;
        }

        if is_ident_start(ch) {
            let len = scan_ident(rest);
            let word = &rest[..len];
            let kind = if is_keyword(language, word) {
                TokenKind::Keyword
            } else {
                TokenKind::Plain
            };
            push_run(&mut runs, len, kind, &font, dark);
            index += len;
            continue;
        }

        let len = ch.len_utf8();
        let kind = if is_punctuation(ch) {
            TokenKind::Punctuation
        } else {
            TokenKind::Plain
        };
        push_run(&mut runs, len, kind, &font, dark);
        index += len;
    }

    if runs.is_empty() {
        runs.push(TextRun {
            len: 0,
            font,
            color: to_hsla(color_for(TokenKind::Plain, dark)),
            background_color: None,
            underline: None,
            strikethrough: None,
        });
    }

    runs
}

fn push_run(runs: &mut Vec<TextRun>, len: usize, kind: TokenKind, font: &Font, dark: bool) {
    if len == 0 {
        return;
    }
    let color = to_hsla(color_for(kind, dark));
    if let Some(last) = runs.last_mut()
        && last.color == color
        && last.font == *font
    {
        last.len += len;
        return;
    }
    runs.push(TextRun {
        len,
        font: font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    });
}

fn normalize_language(language: &str) -> &str {
    let language = language.trim();
    if language.eq_ignore_ascii_case("rs") || language.eq_ignore_ascii_case("rust") {
        "rust"
    } else if language.eq_ignore_ascii_case("js")
        || language.eq_ignore_ascii_case("javascript")
        || language.eq_ignore_ascii_case("jsx")
    {
        "javascript"
    } else if language.eq_ignore_ascii_case("ts")
        || language.eq_ignore_ascii_case("typescript")
        || language.eq_ignore_ascii_case("tsx")
    {
        "typescript"
    } else if language.eq_ignore_ascii_case("py") || language.eq_ignore_ascii_case("python") {
        "python"
    } else if language.eq_ignore_ascii_case("json") {
        "json"
    } else {
        "plain"
    }
}

fn starts_line_comment(language: &str, text: &str) -> bool {
    match language {
        "python" => text.starts_with('#'),
        "rust" | "javascript" | "typescript" | "json" => text.starts_with("//"),
        _ => false,
    }
}

fn scan_string(language: &str, text: &str) -> Option<(usize, TokenKind)> {
    let quote = text.chars().next()?;
    let is_string = match language {
        "python" => quote == '"' || quote == '\'',
        "rust" | "javascript" | "typescript" | "json" => {
            quote == '"' || quote == '\'' || quote == '`'
        }
        _ => quote == '"' || quote == '\'',
    };
    if !is_string {
        return None;
    }
    let mut escaped = false;
    for (offset, ch) in text.char_indices().skip(1) {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == quote {
            return Some((offset + ch.len_utf8(), TokenKind::String));
        }
    }
    Some((text.len(), TokenKind::String))
}

fn scan_number(text: &str) -> usize {
    let mut len = 0;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | 'x' | 'X') {
            len += ch.len_utf8();
        } else {
            break;
        }
    }
    len
}

fn scan_ident(text: &str) -> usize {
    let mut len = 0;
    for ch in text.chars() {
        if ch == '_' || ch.is_ascii_alphanumeric() {
            len += ch.len_utf8();
        } else {
            break;
        }
    }
    len
}

fn is_ident_start(ch: char) -> bool {
    ch == '_' || ch.is_ascii_alphabetic()
}

fn is_punctuation(ch: char) -> bool {
    matches!(
        ch,
        '{' | '}'
            | '['
            | ']'
            | '('
            | ')'
            | ';'
            | ':'
            | ','
            | '.'
            | '<'
            | '>'
            | '='
            | '+'
            | '-'
            | '*'
            | '/'
            | '%'
            | '!'
            | '&'
            | '|'
            | '?'
            | '@'
    )
}

fn is_keyword(language: &str, word: &str) -> bool {
    match language {
        "rust" => matches!(
            word,
            "as" | "async"
                | "await"
                | "break"
                | "const"
                | "continue"
                | "crate"
                | "else"
                | "enum"
                | "false"
                | "fn"
                | "for"
                | "if"
                | "impl"
                | "in"
                | "let"
                | "loop"
                | "match"
                | "mod"
                | "move"
                | "mut"
                | "pub"
                | "ref"
                | "return"
                | "self"
                | "Self"
                | "static"
                | "struct"
                | "super"
                | "trait"
                | "true"
                | "type"
                | "unsafe"
                | "use"
                | "where"
                | "while"
        ),
        "javascript" | "typescript" => matches!(
            word,
            "async"
                | "await"
                | "break"
                | "case"
                | "catch"
                | "class"
                | "const"
                | "continue"
                | "default"
                | "else"
                | "export"
                | "extends"
                | "false"
                | "finally"
                | "for"
                | "from"
                | "function"
                | "if"
                | "import"
                | "in"
                | "let"
                | "new"
                | "null"
                | "return"
                | "switch"
                | "this"
                | "throw"
                | "true"
                | "try"
                | "type"
                | "undefined"
                | "while"
        ),
        "python" => matches!(
            word,
            "and"
                | "as"
                | "async"
                | "await"
                | "break"
                | "class"
                | "continue"
                | "def"
                | "elif"
                | "else"
                | "False"
                | "for"
                | "from"
                | "if"
                | "import"
                | "in"
                | "is"
                | "lambda"
                | "None"
                | "not"
                | "or"
                | "pass"
                | "return"
                | "True"
                | "try"
                | "while"
                | "with"
        ),
        "json" => matches!(word, "true" | "false" | "null"),
        _ => false,
    }
}

fn color_for(kind: TokenKind, dark: bool) -> Color {
    if dark {
        match kind {
            TokenKind::Plain => Color::hex(0xd6deeb),
            TokenKind::Keyword => Color::hex(0xff7ab2),
            TokenKind::String => Color::hex(0xe6db74),
            TokenKind::Comment => Color::hex(0x7f8c8d),
            TokenKind::Number => Color::hex(0xf78c6c),
            TokenKind::Punctuation => Color::hex(0x89ddff),
        }
    } else {
        match kind {
            TokenKind::Plain => Color::hex(0x1f2937),
            TokenKind::Keyword => Color::hex(0xbe185d),
            TokenKind::String => Color::hex(0x047857),
            TokenKind::Comment => Color::hex(0x64748b),
            TokenKind::Number => Color::hex(0xc2410c),
            TokenKind::Punctuation => Color::hex(0x2563eb),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_layout_hit_tests_buttons_header_and_body() {
        let card = Bounds {
            origin: point(px(100.0), px(50.0)),
            size: size(px(360.0), px(240.0)),
        };
        let md = DocumentHeaderLayout::compute(card, 1.0, true);
        assert_eq!(md.buttons.len(), 3);
        assert_eq!(md.buttons[0].0, DocumentHeaderAction::TogglePreview);
        assert_eq!(md.buttons[1].0, DocumentHeaderAction::ToggleTheme);
        assert_eq!(md.buttons[2].0, DocumentHeaderAction::Copy);

        for (action, bounds) in &md.buttons {
            let center = point(
                bounds.origin.x + bounds.size.width * 0.5,
                bounds.origin.y + bounds.size.height * 0.5,
            );
            assert_eq!(md.hit_button(center), Some(*action));
            assert!(md.in_header(center));
            assert!(!md.in_body(center));
        }

        assert!(md.in_header(point(px(120.0), px(60.0))));
        assert!(md.in_body(point(px(120.0), px(120.0))));

        let code = DocumentHeaderLayout::compute(card, 1.0, false);
        assert_eq!(code.buttons.len(), 2);
        assert_eq!(code.buttons[0].0, DocumentHeaderAction::ToggleTheme);
        assert_eq!(code.buttons[1].0, DocumentHeaderAction::Copy);
    }

    #[test]
    fn code_highlighter_recognizes_keywords_strings_numbers_and_comments() {
        let font = Font {
            family: MONO_FONT_FAMILY.into(),
            weight: FontWeight::NORMAL,
            style: FontStyle::Normal,
            features: FontFeatures::default(),
            fallbacks: None,
        };
        let line = "let x = 42; // note";
        let runs = highlight_code_line("rust", line, font, true);
        let total: usize = runs.iter().map(|r| r.len).sum();
        assert_eq!(total, line.len());
        assert_eq!(runs[0].color, to_hsla(Color::hex(0xff7ab2)));
        assert_eq!(runs.last().unwrap().color, to_hsla(Color::hex(0x7f8c8d)));
    }

    #[test]
    fn inline_markdown_parser_strips_markers_and_preserves_utf8_byte_lengths() {
        let family: SharedString = UI_FONT_FAMILY.into();
        let (plain, runs) = parse_inline_markdown_runs(
            "Hello **world** `code` [link](https://example.com)",
            &family,
            px(14.0),
            FontWeight::NORMAL,
            Color::hex(0xffffff),
            Color::hex(0x60a5fa),
            Color::hex(0x222222),
        );
        assert_eq!(plain, "Hello world code link");
        let total: usize = runs.iter().map(|r| r.len).sum();
        assert_eq!(total, plain.len());
        assert!(runs.iter().any(|r| r.font.weight == FontWeight::BOLD));
        assert!(runs.iter().any(|r| r.background_color.is_some()));
        assert!(runs.iter().any(|r| r.underline.is_some()));
    }

    #[test]
    fn markdown_table_parsers_handle_headers_alignments_and_reject_non_tables() {
        assert_eq!(
            parse_table_row("| Platform | File |"),
            Some(vec!["Platform".to_string(), "File".to_string()])
        );
        assert_eq!(
            parse_table_row("  a | b \\| c | d  "),
            Some(vec!["a".to_string(), "b | c".to_string(), "d".to_string()])
        );
        assert_eq!(parse_table_row("plain paragraph without pipes"), None);
        assert_eq!(parse_table_row("|"), None);

        assert_eq!(
            parse_table_separator("| --- | :---: | ---: | :--- |", 4),
            Some(vec![
                TableAlign::Left,
                TableAlign::Center,
                TableAlign::Right,
                TableAlign::Left,
            ])
        );
        assert_eq!(
            parse_table_separator("| --- | --- |", 2),
            Some(vec![TableAlign::Left, TableAlign::Left])
        );
        assert_eq!(parse_table_separator("| --- | --- |", 3), None);
        assert_eq!(parse_table_separator("| --- | not-a-sep |", 2), None);
        assert_eq!(parse_table_separator("| : | --- |", 2), None);
    }
}
