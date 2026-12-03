//! Project a session into canvas view models. This is the only place that
//! knows both `duckx-core` types and `gpui-duckx` shape structs.

use std::collections::HashMap;
use std::sync::Arc;

use duckx_core::{
    AsciiArtboard, AssetId, ComicGrid, CopyFiles, DocumentTheme, EditorMode, ObjectId, Payload,
    Rgba, ScheduledTasks, Session, TextAlign, TodoList, Transform2D, Vec2, VectorPath, Viewport,
    assign_bar_lanes, column_tick_label, current_local_timestamp, format_now_indicator_label,
    group_time_columns, inset_poly, timestamp_to_timeline_x,
};
use gpui::{
    Bounds, Font, FontFeatures, FontStyle, FontWeight, Hsla, Pixels, Point, RenderImage,
    SharedString, Size, StrikethroughStyle, TextRun, Window, black, point, px, size, white,
};
use gpui_duckx::{
    AsciiArtboardLayout, CanvasAsciiArtboard, CanvasComicGrid, CanvasComicPanel,
    CanvasComicPanelImage, CanvasCopyFiles, CanvasDocument, CanvasDocumentKind, CanvasFillRule,
    CanvasGrid, CanvasHitMask, CanvasImageLoading, CanvasLabel, CanvasLine, CanvasOutline,
    CanvasOutlineContour, CanvasOutlinePoint, CanvasScheduledBar, CanvasScheduledContextGroup,
    CanvasScheduledTask, CanvasScheduledTasks, CanvasScheduledTickLabel, CanvasSelection,
    CanvasShape, CanvasStroke, CanvasStrokeCap, CanvasStrokeJoin, CanvasTextAlign,
    CanvasTextSpan, CanvasTodoList, CanvasTodoTask, Color, CopyFilesLayout, MONO_FONT_FAMILY,
    ScheduledTasksLayout, TodoListLayout, UI_FONT_FAMILY,
};

use crate::copy_files::{CopyFilesWidgetScanState, status_to_canvas, summary_to_canvas};

struct PlacedBox {
    origin: Point<Pixels>,
    size: Size<Pixels>,
    rotation_degrees: f32,
}

fn place_box(viewport: Viewport, transform: Transform2D, local: Vec2) -> PlacedBox {
    let zoom = viewport.zoom();
    let screen_w = (local.x * transform.scale.x).abs() * zoom;
    let screen_h = (local.y * transform.scale.y).abs() * zoom;
    let center = viewport.world_to_screen(Vec2::new(
        transform.translation.x + local.x * 0.5,
        transform.translation.y + local.y * 0.5,
    ));
    PlacedBox {
        origin: point(px(center.x - screen_w * 0.5), px(center.y - screen_h * 0.5)),
        size: size(px(screen_w), px(screen_h)),
        rotation_degrees: transform.rotation.to_degrees(),
    }
}

/// Base world spacing of the canvas lattice. Minor lines double when zoomed out.
pub(crate) const GRID_WORLD: f32 = 24.0;
const BOOKMARK_FONT_WEIGHT: f32 = 500.0;

pub fn object_key(index: u32, generation: u32) -> String {
    format!("{index}:{generation}")
}

pub type AsciiCellSelection = (ObjectId, (usize, usize), (usize, usize));

/// Visible shapes, selection boxes, and the grid, all in stage pixels.
/// Transient per-view state passed from the editor into [`project_with_documents`].
#[derive(Clone, Copy, Debug)]
pub struct DocumentViewState<'a> {
    pub editing_body: Option<ObjectId>,
    pub editing_filename: Option<ObjectId>,
    pub editing_todo_title: Option<ObjectId>,
    pub editing_todo_task_label: Option<(ObjectId, u64)>,
    pub editing_todo_task_detail: Option<(ObjectId, u64)>,
    pub dragging_todo_task: Option<(ObjectId, u64)>,
    pub editing_scheduled_title: Option<ObjectId>,
    pub editing_scheduled_task_name: Option<(ObjectId, u64)>,
    pub editing_scheduled_bar_name: Option<(ObjectId, u64, u64)>,
    pub scheduled_view_menu_open: Option<ObjectId>,
    pub editing_ascii_title: Option<ObjectId>,
    pub editing_copy_files_label: Option<ObjectId>,
    pub copy_files_scans: Option<&'a HashMap<ObjectId, CopyFilesWidgetScanState>>,
    pub ascii_edit_id: Option<ObjectId>,
    pub ascii_pan_cursor: bool,
    pub ascii_hover_cell: Option<(ObjectId, (usize, usize))>,
    pub ascii_selection: Option<AsciiCellSelection>,
    pub ascii_text_cursor: Option<(ObjectId, (usize, usize))>,
    pub code_scroll: Option<&'a HashMap<ObjectId, usize>>,
    pub markdown_scroll_line: Option<&'a HashMap<ObjectId, usize>>,
    pub markdown_scroll_offset: Option<&'a HashMap<ObjectId, f32>>,
    pub image_loading_phase: f32,
    pub image_loading_track: Color,
    pub image_loading_fill: Color,
    pub image_loading_border: Color,
}

impl Default for DocumentViewState<'_> {
    fn default() -> Self {
        Self {
            editing_body: None,
            editing_filename: None,
            editing_todo_title: None,
            editing_todo_task_label: None,
            editing_todo_task_detail: None,
            dragging_todo_task: None,
            editing_scheduled_title: None,
            editing_scheduled_task_name: None,
            editing_scheduled_bar_name: None,
            scheduled_view_menu_open: None,
            editing_ascii_title: None,
            editing_copy_files_label: None,
            copy_files_scans: None,
            ascii_edit_id: None,
            ascii_pan_cursor: false,
            ascii_hover_cell: None,
            ascii_selection: None,
            ascii_text_cursor: None,
            code_scroll: None,
            markdown_scroll_line: None,
            markdown_scroll_offset: None,
            image_loading_phase: 0.0,
            image_loading_track: Color::TRANSPARENT,
            image_loading_fill: Color::TRANSPARENT,
            image_loading_border: Color::TRANSPARENT,
        }
    }
}

#[cfg(test)]
pub fn project(
    session: &Session,
    rectangle_fill: Color,
    image_fill: Color,
    editing: Option<ObjectId>,
    image_frame: impl FnMut(AssetId, f32) -> Option<Arc<RenderImage>>,
) -> (Vec<CanvasShape>, Vec<CanvasSelection>, CanvasGrid) {
    project_with_documents(
        session,
        (rectangle_fill, image_fill),
        DocumentViewState {
            editing_body: editing,
            ..DocumentViewState::default()
        },
        image_frame,
        |_, _, _, _, _, _| None,
        |_| None,
        |_, _| None,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn project_with_documents(
    session: &Session,
    placeholder_fills: (Color, Color),
    docs: DocumentViewState<'_>,
    mut image_frame: impl FnMut(AssetId, f32) -> Option<Arc<RenderImage>>,
    mut svg_frame: impl FnMut(
        AssetId,
        f32,
        f32,
        f32,
        bool,
        Rgba,
    ) -> Option<(Arc<RenderImage>, Option<CanvasHitMask>)>,
    mut image_loading: impl FnMut(AssetId) -> Option<Option<f32>>,
    mut comic_panel: impl FnMut(ObjectId, u32) -> Option<crate::images::BakedPanelImage>,
    mut path_cache: Option<&mut duckx_render::PathGeometryCache>,
) -> (Vec<CanvasShape>, Vec<CanvasSelection>, CanvasGrid) {
    let (rectangle_fill, image_fill) = placeholder_fills;
    let editing = docs.editing_body;
    let viewport = session.context().viewport();
    let zoom = viewport.zoom();
    let mut shapes = Vec::new();
    let mut visible = session.document().query_viewport(viewport.world_bounds());
    visible.sort_by_key(|id| {
        let frame = matches!(
            session.document().object_payload(*id),
            Some(Payload::Frame(_))
        );
        u8::from(!frame)
    });
    for id in visible {
        let Some(object) = session.document().object(id) else {
            continue;
        };
        let Some(payload) = session.document().object_payload(id) else {
            continue;
        };
        let mut hit_mask: Option<CanvasHitMask> = None;
        let (
            fill,
            radius,
            stroke,
            stroke_width,
            stroke_dashed,
            dash_length,
            dash_gap,
            image,
            label,
            strokes,
            line,
            document,
            todo,
            scheduled_tasks,
            ascii_artboard,
            comic_grid,
            copy_files,
        ) = match &payload {
            Payload::Path(path) => (
                path.fill.map(core_color).unwrap_or(rectangle_fill),
                0.0,
                core_color(path.stroke),
                path.stroke_width * zoom,
                path.border_dashed,
                path.border_dash_length * zoom,
                path.border_dash_gap * zoom,
                None,
                None,
                Vec::new(),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            ),
            Payload::Image(image) => {
                let tex = image_frame(image.asset, object.transform().rotation.to_degrees());
                let (placeholder_stroke, placeholder_stroke_w) = if tex.is_none() {
                    (docs.image_loading_border, 1.0)
                } else {
                    (Color::TRANSPARENT, 0.0)
                };
                (
                    image_fill,
                    0.0,
                    placeholder_stroke,
                    placeholder_stroke_w,
                    false,
                    0.0,
                    0.0,
                    tex,
                    None,
                    Vec::new(),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                )
            }
            Payload::Svg(svg) => {
                let zoom = viewport.zoom();
                let screen_w = (svg.width * object.transform().scale.x).abs() * zoom;
                let screen_h = (svg.height * object.transform().scale.y).abs() * zoom;
                let (tex, mask) = svg_frame(
                    svg.asset,
                    screen_w,
                    screen_h,
                    object.transform().rotation.to_degrees(),
                    svg.preserve_colors,
                    svg.color,
                )
                .map_or((None, None), |(tex, mask)| (Some(tex), mask));
                hit_mask = mask;
                let (placeholder_fill, placeholder_stroke, placeholder_stroke_w) = if tex.is_none()
                {
                    (image_fill, docs.image_loading_border, 1.0)
                } else {
                    (Color::TRANSPARENT, Color::TRANSPARENT, 0.0)
                };
                (
                    placeholder_fill,
                    0.0,
                    placeholder_stroke,
                    placeholder_stroke_w,
                    false,
                    0.0,
                    0.0,
                    tex,
                    None,
                    Vec::new(),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                )
            }
            Payload::Text(text) => {
                let family = text
                    .font_family
                    .as_deref()
                    .filter(|family| !family.is_empty())
                    .unwrap_or(UI_FONT_FAMILY);
                let label = (editing != Some(id)).then(|| CanvasLabel {
                    content: text.content.to_string().into(),
                    font_family: SharedString::from(family),
                    font_size: px((text.font_size * zoom).max(1.0)),
                    line_height: px((text.line_height * zoom).max(1.0)),
                    color: core_color(text.color),
                    padding_x: px(text.padding * zoom),
                    padding_y: px(text.padding * zoom * 0.6),
                    weight: text.weight,
                    italic: text.italic,
                    strikethrough: text.strikethrough,
                    align: match text.align {
                        TextAlign::Left => CanvasTextAlign::Left,
                        TextAlign::Center => CanvasTextAlign::Center,
                        TextAlign::Right => CanvasTextAlign::Right,
                    },
                    spans: text
                        .spans
                        .iter()
                        .map(|span| CanvasTextSpan {
                            start: span.start,
                            end: span.end,
                            color: span.color.map(core_color),
                            weight: span.weight,
                            italic: span.italic,
                            strikethrough: span.strikethrough,
                        })
                        .collect(),
                });
                (
                    core_color(text.fill),
                    text.corner_radius * zoom,
                    core_color(text.stroke),
                    text.stroke_width * zoom,
                    text.border_dashed,
                    text.border_dash_length * zoom,
                    text.border_dash_gap * zoom,
                    None,
                    label,
                    Vec::new(),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                )
            }
            Payload::Draw(draw) => {
                let transform = object.transform();
                let strokes = draw
                    .strokes
                    .iter()
                    .map(|s| CanvasStroke {
                        points: s
                            .points
                            .iter()
                            .map(|&pt| screen_point(viewport, transform, pt, draw.size))
                            .collect(),
                        color: core_color(s.color),
                        width: px((s.width * zoom).max(0.0)),
                        dashed: s.dashed,
                        dash_length: px((s.dash_length * zoom).max(0.0)),
                        dash_gap: px((s.dash_gap * zoom).max(0.0)),
                    })
                    .collect();
                (
                    Color::TRANSPARENT,
                    0.0,
                    Color::TRANSPARENT,
                    0.0,
                    false,
                    0.0,
                    0.0,
                    None,
                    None,
                    strokes,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                )
            }
            Payload::Line(line) => {
                let (start, end) = line_screen_endpoints(viewport, object.transform(), line);
                (
                    Color::TRANSPARENT,
                    0.0,
                    core_color(line.stroke),
                    line.stroke_width * zoom,
                    line.stroke_dashed,
                    line.stroke_dash_length * zoom,
                    line.stroke_dash_gap * zoom,
                    None,
                    None,
                    Vec::new(),
                    Some(CanvasLine {
                        start,
                        end,
                        color: core_color(line.stroke),
                        width: px((line.stroke_width * zoom).max(0.0)),
                        dashed: line.stroke_dashed,
                        dash_length: px((line.stroke_dash_length * zoom).max(0.0)),
                        dash_gap: px((line.stroke_dash_gap * zoom).max(0.0)),
                        arrow_start: line.arrow_start,
                        arrow_end: line.arrow_end,
                        arrow_size_ratio: line.arrow_size_ratio,
                    }),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                )
            }
            Payload::CodeBlock(code) => {
                let family = code
                    .font_family
                    .as_deref()
                    .filter(|family| !family.is_empty())
                    .unwrap_or(MONO_FONT_FAMILY);
                let scroll_line = docs
                    .code_scroll
                    .and_then(|map| map.get(&id).copied())
                    .unwrap_or(0)
                    .min(code.max_scroll_line());
                let doc = CanvasDocument {
                    filename: SharedString::from(code.filename.as_ref()),
                    content: SharedString::from(code.code.as_ref()),
                    font_family: SharedString::from(family),
                    font_size: px((code.font_size * zoom).max(1.0)),
                    line_height: px((code.line_height * zoom).max(1.0)),
                    padding: px((code.padding * zoom).max(0.0)),
                    header_bg: core_color(code.theme.header_bg()),
                    header_border: core_color(code.theme.header_border()),
                    text_color: core_color(code.theme.text_color()),
                    icon_color: core_color(code.theme.muted_color()),
                    hover_bg: core_color(code.theme.hover_bg()),
                    theme_toggle_icon: SharedString::from(code.theme.toggle_icon()),
                    zoom,
                    editing_body: docs.editing_body == Some(id),
                    editing_filename: docs.editing_filename == Some(id),
                    kind: CanvasDocumentKind::Code {
                        language: SharedString::from(code.language.as_ref()),
                        dark_highlight: matches!(code.theme, duckx_core::DocumentTheme::Dark),
                        scroll_line,
                    },
                };
                (
                    core_color(code.fill),
                    code.corner_radius * zoom,
                    core_color(code.stroke),
                    1.0 * zoom,
                    false,
                    0.0,
                    0.0,
                    None,
                    None,
                    Vec::new(),
                    None,
                    Some(doc),
                    None,
                    None,
                    None,
                    None,
                    None,
                )
            }
            Payload::Markdown(md) => {
                let family = md
                    .font_family
                    .as_deref()
                    .filter(|family| !family.is_empty())
                    .unwrap_or(UI_FONT_FAMILY);
                let editing_body = docs.editing_body == Some(id);
                let preview = md.preview && !editing_body;
                let scroll_line = docs
                    .markdown_scroll_line
                    .and_then(|map| map.get(&id).copied())
                    .unwrap_or(0)
                    .min(md.max_scroll_line());
                let scroll_offset = docs
                    .markdown_scroll_offset
                    .and_then(|map| map.get(&id).copied())
                    .unwrap_or(0.0)
                    .clamp(0.0, md.max_preview_scroll_offset());
                let doc = CanvasDocument {
                    filename: SharedString::from(md.filename.as_ref()),
                    content: SharedString::from(md.markdown.as_ref()),
                    font_family: SharedString::from(family),
                    font_size: px((md.font_size * zoom).max(1.0)),
                    line_height: px((md.line_height * zoom).max(1.0)),
                    padding: px((md.padding * zoom).max(0.0)),
                    header_bg: core_color(md.theme.header_bg()),
                    header_border: core_color(md.theme.header_border()),
                    text_color: core_color(md.text_color),
                    icon_color: core_color(md.muted_color),
                    hover_bg: core_color(md.theme.hover_bg()),
                    theme_toggle_icon: SharedString::from(md.theme.toggle_icon()),
                    zoom,
                    editing_body,
                    editing_filename: docs.editing_filename == Some(id),
                    kind: CanvasDocumentKind::Markdown {
                        preview,
                        scroll_line,
                        scroll_offset,
                        muted_color: core_color(md.muted_color),
                        accent_color: core_color(md.accent_color),
                        code_block_bg: core_color(md.theme.code_block_bg()),
                    },
                };
                (
                    core_color(md.fill),
                    md.corner_radius * zoom,
                    core_color(md.stroke),
                    1.0 * zoom,
                    false,
                    0.0,
                    0.0,
                    None,
                    None,
                    Vec::new(),
                    None,
                    Some(doc),
                    None,
                    None,
                    None,
                    None,
                    None,
                )
            }
            Payload::Frame(frame) => (
                core_color(frame.fill),
                frame.corner_radius * zoom,
                core_color(frame.stroke),
                frame.stroke_width * zoom,
                frame.border_dashed,
                frame.border_dash_length * zoom,
                frame.border_dash_gap * zoom,
                None,
                None,
                Vec::new(),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            ),
            Payload::Bookmark(bm) => {
                let label = (editing != Some(id)).then(|| CanvasLabel {
                    content: bm.label.to_string().into(),
                    font_family: SharedString::from(UI_FONT_FAMILY),
                    font_size: px((bm.font_size * zoom).max(1.0)),
                    line_height: px((bm.line_height * zoom).max(1.0)),
                    color: core_color(bm.text_color),
                    padding_x: px(bm.padding * zoom),
                    padding_y: px(bm.padding * zoom * 0.6),
                    weight: BOOKMARK_FONT_WEIGHT,
                    italic: false,
                    strikethrough: false,
                    align: CanvasTextAlign::Left,
                    spans: Vec::new(),
                });
                let stroke_width = if bm.stroke.a > 0.001 { 1.0 * zoom } else { 0.0 };
                (
                    core_color(bm.fill),
                    bm.corner_radius * zoom,
                    core_color(bm.stroke),
                    stroke_width,
                    false,
                    0.0,
                    0.0,
                    None,
                    label,
                    Vec::new(),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                )
            }
            Payload::TodoList(todo) => {
                let tasks = todo
                    .tasks
                    .iter()
                    .map(|task| CanvasTodoTask {
                        id: task.id,
                        label: SharedString::from(task.label.as_ref()),
                        detail: SharedString::from(task.detail.as_ref()),
                        completed: task.completed,
                        expanded: task.expanded,
                    })
                    .collect();
                let editing_task_label = docs
                    .editing_todo_task_label
                    .and_then(|(oid, tid)| (oid == id).then_some(tid));
                let editing_task_detail = docs
                    .editing_todo_task_detail
                    .and_then(|(oid, tid)| (oid == id).then_some(tid));
                let dragging_task_id = docs
                    .dragging_todo_task
                    .and_then(|(oid, tid)| (oid == id).then_some(tid));
                let card = CanvasTodoList {
                    title: SharedString::from(todo.title.as_ref()),
                    tasks,
                    zoom,
                    padding: todo.padding,
                    row_gap: todo.row_gap,
                    header_height: todo.header_height,
                    footer_height: todo.footer_height,
                    task_corner_radius: todo.task_corner_radius,
                    font_size: todo.font_size,
                    line_height: todo.line_height,
                    task_collapsed_height: todo.task_collapsed_height,
                    task_detail_height: todo.task_detail_height,
                    editing_title: docs.editing_todo_title == Some(id),
                    editing_task_label,
                    editing_task_detail,
                    dragging_task_id,
                };
                (
                    Color::TRANSPARENT,
                    todo.corner_radius * zoom,
                    Color::TRANSPARENT,
                    0.0,
                    false,
                    0.0,
                    0.0,
                    None,
                    None,
                    Vec::new(),
                    None,
                    None,
                    Some(card),
                    None,
                    None,
                    None,
                    None,
                )
            }
            Payload::ScheduledTasks(grid) => {
                let editing_title = docs.editing_scheduled_title == Some(id);
                let editing_task_name = docs
                    .editing_scheduled_task_name
                    .and_then(|(oid, tid)| (oid == id).then_some(tid));
                let editing_bar_name = docs
                    .editing_scheduled_bar_name
                    .and_then(|(oid, tid, bid)| (oid == id).then_some((tid, bid)));
                let view_menu_open = docs.scheduled_view_menu_open == Some(id);
                let card = build_canvas_scheduled_tasks(
                    grid,
                    zoom,
                    editing_title,
                    editing_task_name,
                    editing_bar_name,
                    view_menu_open,
                );
                (
                    Color::TRANSPARENT,
                    grid.corner_radius * zoom,
                    Color::TRANSPARENT,
                    0.0,
                    false,
                    0.0,
                    0.0,
                    None,
                    None,
                    Vec::new(),
                    None,
                    None,
                    None,
                    Some(card),
                    None,
                    None,
                    None,
                )
            }
            Payload::AsciiArtboard(ascii) => {
                let edit_mode = session.context().mode() == EditorMode::EditAscii
                    && docs.ascii_edit_id == Some(id);
                let is_selected = session.selection().contains(id);
                let hover_cell = if edit_mode {
                    docs.ascii_hover_cell
                        .and_then(|(oid, cell)| (oid == id).then_some(cell))
                } else {
                    None
                };
                let selection = if edit_mode {
                    docs.ascii_selection
                        .and_then(|(oid, a, b)| (oid == id).then_some((a, b)))
                } else {
                    None
                };
                let text_cursor = if edit_mode {
                    docs.ascii_text_cursor
                        .and_then(|(oid, cell)| (oid == id).then_some(cell))
                } else {
                    None
                };
                let card = build_canvas_ascii_artboard(
                    ascii,
                    zoom,
                    is_selected,
                    edit_mode,
                    edit_mode && docs.ascii_pan_cursor,
                    hover_cell,
                    selection,
                    text_cursor,
                    docs.editing_ascii_title == Some(id),
                );
                (
                    Color::TRANSPARENT,
                    ascii.corner_radius * zoom,
                    Color::TRANSPARENT,
                    0.0,
                    false,
                    0.0,
                    0.0,
                    None,
                    None,
                    Vec::new(),
                    None,
                    None,
                    None,
                    None,
                    Some(card),
                    None,
                    None,
                )
            }
            Payload::ComicGrid(grid) => {
                let card = build_canvas_comic_grid(
                    id,
                    grid,
                    object.transform(),
                    viewport,
                    &mut comic_panel,
                );
                (
                    Color::TRANSPARENT,
                    0.0,
                    Color::TRANSPARENT,
                    0.0,
                    false,
                    0.0,
                    0.0,
                    None,
                    None,
                    Vec::new(),
                    None,
                    None,
                    None,
                    None,
                    None,
                    Some(card),
                    None,
                )
            }
            Payload::CopyFiles(cf) => {
                let editing_label = docs.editing_copy_files_label == Some(id);
                let scan_state = docs.copy_files_scans.and_then(|map| map.get(&id));
                let card = build_canvas_copy_files(cf, zoom, editing_label, scan_state);
                (
                    Color::TRANSPARENT,
                    cf.corner_radius * zoom,
                    Color::TRANSPARENT,
                    0.0,
                    false,
                    0.0,
                    0.0,
                    None,
                    None,
                    Vec::new(),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    Some(card),
                )
            }
            Payload::Node(_) | Payload::Group(_) => (
                Color::TRANSPARENT,
                0.0,
                Color::TRANSPARENT,
                0.0,
                false,
                0.0,
                0.0,
                None,
                None,
                Vec::new(),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            ),
        };
        let placed = place_box(viewport, object.transform(), payload.size());
        let radius: f32 = if placed.rotation_degrees.abs() < 0.05 {
            radius
        } else {
            0.0
        };
        let outline = match &payload {
            Payload::Path(path) => {
                let resolved = path_cache
                    .as_deref_mut()
                    .and_then(|cache| cache.resolved_geometry(session.document(), id));
                Some(match resolved {
                    Some(geom) => geometry_outline(
                        viewport,
                        object.transform(),
                        &geom,
                        path.stroke_cap,
                        path.stroke_join,
                        path.stroke_miter_limit,
                        path.size(),
                    ),
                    None => resolved_path_outline(viewport, object.transform(), path, path.size()),
                })
            }
            Payload::Text(text)
                if text.border_dashed && text.stroke_width > 0.001 && text.stroke.a > 0.001 =>
            {
                let rect = VectorPath::rectangle(text.width, text.height, text.corner_radius);
                Some(resolved_path_outline(
                    viewport,
                    object.transform(),
                    &rect,
                    Vec2::new(text.width, text.height),
                ))
            }
            Payload::Image(_)
            | Payload::Svg(_)
            | Payload::Text(_)
            | Payload::Draw(_)
            | Payload::Line(_)
            | Payload::CodeBlock(_)
            | Payload::Markdown(_)
            | Payload::Bookmark(_)
            | Payload::TodoList(_)
            | Payload::ScheduledTasks(_)
            | Payload::AsciiArtboard(_)
            | Payload::ComicGrid(_)
            | Payload::CopyFiles(_)
            | Payload::Frame(_)
            | Payload::Group(_)
            | Payload::Node(_) => None,
        };
        let loading = if image.is_none()
            && let Payload::Image(img) = &payload
            && let Some(progress) = image_loading(img.asset)
        {
            Some(CanvasImageLoading {
                progress,
                phase: docs.image_loading_phase,
                track_color: docs.image_loading_track,
                fill_color: docs.image_loading_fill,
            })
        } else {
            None
        };
        shapes.push(CanvasShape {
            id: object_key(id.index(), id.generation()).into(),
            origin: placed.origin,
            size: placed.size,
            rotation_degrees: placed.rotation_degrees,
            corner_radius: px(radius.max(0.0)),
            fill,
            stroke,
            stroke_width: px(stroke_width.max(0.0)),
            stroke_dashed,
            dash_length: px(dash_length.max(0.0)),
            dash_gap: px(dash_gap.max(0.0)),
            image,
            loading,
            label,
            outline,
            strokes,
            line,
            hit_mask,
            document,
            todo,
            scheduled_tasks,
            ascii_artboard,
            comic_grid,
            copy_files,
            shadow: matches!(payload, Payload::Bookmark(_)),
        });
    }

    let mut selections = Vec::new();
    for id in session.selection().iter() {
        let Some(object) = session.document().object(id) else {
            continue;
        };
        let Some(payload) = session.document().object_payload(id) else {
            continue;
        };
        let placed = place_box(viewport, object.transform(), payload.size());
        let line_endpoints = match &payload {
            Payload::Line(line) => Some(line_screen_endpoints(viewport, object.transform(), line)),
            _ => None,
        };
        let is_node = matches!(payload, Payload::Node(_));
        selections.push(CanvasSelection {
            id: object_key(id.index(), id.generation()).into(),
            origin: placed.origin,
            size: placed.size,
            rotation_degrees: placed.rotation_degrees,
            resizable: if is_node {
                false
            } else {
                payload.supports_resize()
            },
            rotatable: payload.supports_rotation(),
            show_outline: !is_node,
            line_endpoints,
        });
    }

    let zero = viewport.world_to_screen(Vec2::ZERO);
    let grid = CanvasGrid {
        step: px(GRID_WORLD * zoom),
        origin: point(px(zero.x), px(zero.y)),
    };
    (shapes, selections, grid)
}

fn line_screen_endpoints(
    viewport: Viewport,
    transform: Transform2D,
    line: &duckx_core::Line,
) -> (Point<Pixels>, Point<Pixels>) {
    let (w_start, w_end) = line.world_endpoints(transform);
    let s_start = viewport.world_to_screen(w_start);
    let s_end = viewport.world_to_screen(w_end);
    (
        point(px(s_start.x), px(s_start.y)),
        point(px(s_end.x), px(s_end.y)),
    )
}

pub fn project_bounds(session: &Session, id: ObjectId) -> Option<gpui::Bounds<Pixels>> {
    let object = session.document().object(id)?;
    let payload = session.document().object_payload(id)?;
    let placed = place_box(
        session.context().viewport(),
        object.transform(),
        payload.size(),
    );
    Some(gpui::Bounds {
        origin: placed.origin,
        size: placed.size,
    })
}

/// Screen-space axis-aligned bounding box covering rotated object corners, used to anchor
/// follow-object chrome cleanly around rotated shapes.
pub fn project_visual_bounds(session: &Session, id: ObjectId) -> Option<gpui::Bounds<Pixels>> {
    let object = session.document().object(id)?;
    let payload = session.document().object_payload(id)?;
    let viewport = session.context().viewport();
    if let Payload::Line(line) = &payload {
        let (start, end) = line_screen_endpoints(viewport, object.transform(), line);
        let min_x = start.x.as_f32().min(end.x.as_f32());
        let min_y = start.y.as_f32().min(end.y.as_f32());
        let max_x = start.x.as_f32().max(end.x.as_f32());
        let max_y = start.y.as_f32().max(end.y.as_f32());
        return Some(gpui::Bounds {
            origin: point(px(min_x), px(min_y)),
            size: size(px((max_x - min_x).max(1.0)), px((max_y - min_y).max(1.0))),
        });
    }
    let placed = place_box(viewport, object.transform(), payload.size());
    if placed.rotation_degrees.abs() < 0.05 {
        return Some(gpui::Bounds {
            origin: placed.origin,
            size: placed.size,
        });
    }
    let corners = gpui_duckx::desktop::selection::box_corners(
        placed.size.width,
        placed.size.height,
        placed.rotation_degrees,
    );
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for corner in corners {
        let x = (placed.origin.x + corner.x).as_f32();
        let y = (placed.origin.y + corner.y).as_f32();
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    Some(gpui::Bounds {
        origin: point(px(min_x), px(min_y)),
        size: size(px(max_x - min_x), px(max_y - min_y)),
    })
}

/// Screen-space axis-aligned union bounding box covering all currently selected objects.
pub fn project_selection_bounds(session: &Session) -> Option<gpui::Bounds<Pixels>> {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut any = false;
    for id in session.selection().iter() {
        let Some(bounds) = project_visual_bounds(session, id) else {
            continue;
        };
        let left = bounds.origin.x.as_f32();
        let top = bounds.origin.y.as_f32();
        let right = left + bounds.size.width.as_f32();
        let bottom = top + bounds.size.height.as_f32();
        min_x = min_x.min(left);
        min_y = min_y.min(top);
        max_x = max_x.max(right);
        max_y = max_y.max(bottom);
        any = true;
    }
    any.then(|| gpui::Bounds {
        origin: point(px(min_x), px(min_y)),
        size: size(px((max_x - min_x).max(1.0)), px((max_y - min_y).max(1.0))),
    })
}

/// Inline style override for [`TextPaint`] in screen/GPUI units.
#[derive(Clone, Debug)]
pub struct TextPaintSpan {
    pub start: usize,
    pub end: usize,
    pub color: Option<Hsla>,
    pub weight: Option<f32>,
    pub italic: Option<bool>,
    pub strikethrough: Option<bool>,
}

/// Screen-space typography for the in-place text editor.
#[derive(Clone, Debug)]
pub struct TextPaint {
    pub font_family: SharedString,
    pub font_size: Pixels,
    pub line_height: Pixels,
    pub color: Hsla,
    pub weight: f32,
    pub italic: bool,
    pub strikethrough: bool,
    pub align: gpui::TextAlign,
    pub padding_x: Pixels,
    pub padding_y: Pixels,
    pub spans: Vec<TextPaintSpan>,
}

impl Default for TextPaint {
    fn default() -> Self {
        Self {
            font_family: UI_FONT_FAMILY.into(),
            font_size: px(24.0),
            line_height: px(30.0),
            color: black(),
            weight: 500.0,
            italic: false,
            strikethrough: false,
            align: gpui::TextAlign::Left,
            padding_x: px(2.0),
            padding_y: px(1.2),
            spans: Vec::new(),
        }
    }
}

impl TextPaint {
    pub fn run(&self, len: usize) -> TextRun {
        self.run_with(
            len,
            self.color,
            self.weight,
            self.italic,
            self.strikethrough,
        )
    }

    pub fn run_with(
        &self,
        len: usize,
        color: Hsla,
        weight: f32,
        italic: bool,
        strikethrough: bool,
    ) -> TextRun {
        TextRun {
            len,
            font: Font {
                family: self.font_family.clone(),
                weight: FontWeight(weight),
                style: if italic {
                    FontStyle::Italic
                } else {
                    FontStyle::Normal
                },
                features: FontFeatures::default(),
                fallbacks: None,
            },
            color,
            background_color: None,
            underline: None,
            strikethrough: strikethrough.then_some(StrikethroughStyle {
                thickness: px(1.0).max(self.font_size * 0.06),
                color: Some(color),
            }),
        }
    }
}

pub fn text_paint(text: &duckx_core::Text, zoom: f32) -> TextPaint {
    let family = text
        .font_family
        .as_deref()
        .filter(|family| !family.is_empty())
        .unwrap_or(UI_FONT_FAMILY);
    TextPaint {
        font_family: SharedString::from(family),
        font_size: px((text.font_size * zoom).max(1.0)),
        line_height: px((text.line_height * zoom).max(1.0)),
        color: gpui_duckx::to_hsla(core_color(text.color)),
        weight: text.weight,
        italic: text.italic,
        strikethrough: text.strikethrough,
        align: match text.align {
            TextAlign::Left => gpui::TextAlign::Left,
            TextAlign::Center => gpui::TextAlign::Center,
            TextAlign::Right => gpui::TextAlign::Right,
        },
        padding_x: px(text.padding * zoom),
        padding_y: px(text.padding * zoom * 0.6),
        spans: text
            .spans
            .iter()
            .map(|span| TextPaintSpan {
                start: span.start,
                end: span.end,
                color: span.color.map(|c| gpui_duckx::to_hsla(core_color(c))),
                weight: span.weight,
                italic: span.italic,
                strikethrough: span.strikethrough,
            })
            .collect(),
    }
}

/// Screen-space outline of raw `path.points`. `pivot` is the local box the transform scales around.
///
/// Points may sit outside `0..pivot` while a drag is unnormalized. Pass the
/// size from gesture start in that case. A committed path uses `path.size()`.
pub fn path_outline(
    viewport: Viewport,
    transform: Transform2D,
    path: &duckx_core::VectorPath,
    pivot: Vec2,
) -> CanvasOutline {
    geometry_outline(
        viewport,
        transform,
        &path.geometry,
        path.stroke_cap,
        path.stroke_join,
        path.stroke_miter_limit,
        pivot,
    )
}

/// Screen-space outline with [`duckx_core::VectorPath::corner_radius`] applied in scaled space.
pub fn resolved_path_outline(
    viewport: Viewport,
    transform: Transform2D,
    path: &duckx_core::VectorPath,
    pivot: Vec2,
) -> CanvasOutline {
    let geom = path.resolved_geometry(transform.scale);
    geometry_outline(
        viewport,
        transform,
        &geom,
        path.stroke_cap,
        path.stroke_join,
        path.stroke_miter_limit,
        pivot,
    )
}

pub fn geometry_outline(
    viewport: Viewport,
    transform: Transform2D,
    geom: &duckx_core::PathData,
    stroke_cap: duckx_core::StrokeCap,
    stroke_join: duckx_core::StrokeJoin,
    stroke_miter_limit: f32,
    pivot: Vec2,
) -> CanvasOutline {
    let contours = geom
        .subpaths
        .iter()
        .map(|sp| CanvasOutlineContour {
            closed: sp.closed,
            points: sp
                .points
                .iter()
                .map(|pt| {
                    let anchor = Vec2::new(pt.anchor.x as f32, pt.anchor.y as f32);
                    CanvasOutlinePoint {
                        anchor: screen_point(viewport, transform, anchor, pivot),
                        handle_in: pt.handle_in.map(|offset| {
                            screen_point(
                                viewport,
                                transform,
                                Vec2::new(anchor.x + offset.x as f32, anchor.y + offset.y as f32),
                                pivot,
                            )
                        }),
                        handle_out: pt.handle_out.map(|offset| {
                            screen_point(
                                viewport,
                                transform,
                                Vec2::new(anchor.x + offset.x as f32, anchor.y + offset.y as f32),
                                pivot,
                            )
                        }),
                    }
                })
                .collect(),
        })
        .collect();
    CanvasOutline {
        contours,
        fill_rule: match geom.fill_rule {
            duckx_core::FillRule::EvenOdd => CanvasFillRule::EvenOdd,
            duckx_core::FillRule::NonZero => CanvasFillRule::NonZero,
        },
        stroke_cap: match stroke_cap {
            duckx_core::StrokeCap::Butt => CanvasStrokeCap::Butt,
            duckx_core::StrokeCap::Round => CanvasStrokeCap::Round,
            duckx_core::StrokeCap::Square => CanvasStrokeCap::Square,
        },
        stroke_join: match stroke_join {
            duckx_core::StrokeJoin::Miter => CanvasStrokeJoin::Miter,
            duckx_core::StrokeJoin::Round => CanvasStrokeJoin::Round,
            duckx_core::StrokeJoin::Bevel => CanvasStrokeJoin::Bevel,
        },
        stroke_miter_limit,
    }
}

fn screen_point(
    viewport: Viewport,
    transform: Transform2D,
    local: Vec2,
    pivot: Vec2,
) -> gpui::Point<Pixels> {
    let screen = viewport.world_to_screen(transform.map_point(local, pivot));
    point(px(screen.x), px(screen.y))
}

/// Maps a local coordinate `(0..grid.width, 0..grid.height)` inside a Comic Grid
/// object to screen pixels, matching [`place_box`] and [`build_canvas_comic_grid`].
pub fn comic_local_to_screen(
    grid: &ComicGrid,
    transform: Transform2D,
    viewport: Viewport,
    local: Vec2,
) -> Point<Pixels> {
    screen_point(
        viewport,
        transform,
        local,
        Vec2::new(grid.width * 0.5, grid.height * 0.5),
    )
}

/// Maps a screen pixel coordinate back into a Comic Grid object's unscaled local space.
pub fn screen_to_comic_local(
    grid: &ComicGrid,
    transform: Transform2D,
    viewport: Viewport,
    screen: Point<Pixels>,
) -> Vec2 {
    let world = viewport.screen_to_world(Vec2::new(screen.x.as_f32(), screen.y.as_f32()));
    transform.unmap_point(world, Vec2::new(grid.width * 0.5, grid.height * 0.5))
}

fn build_canvas_comic_grid(
    id: ObjectId,
    grid: &ComicGrid,
    transform: Transform2D,
    viewport: Viewport,
    comic_panel: &mut impl FnMut(ObjectId, u32) -> Option<(Arc<RenderImage>, (f32, f32, f32, f32))>,
) -> CanvasComicGrid {
    let eval = grid.evaluate();
    let zoom = viewport.zoom();
    let pivot = Vec2::new(grid.width * 0.5, grid.height * 0.5);
    let map_poly = |poly: &[(f32, f32)]| -> Vec<Point<Pixels>> {
        poly.iter()
            .map(|&(lx, ly)| screen_point(viewport, transform, Vec2::new(lx, ly), pivot))
            .collect()
    };

    let panels = eval
        .leaves
        .iter()
        .filter_map(|leaf| {
            let half_stroke = (grid.border_width * 0.5).max(0.0);
            let poly = inset_poly(&leaf.polygon, half_stroke);
            let poly_slice: &[(f32, f32)] = if poly.len() >= 3 {
                &poly
            } else {
                &leaf.polygon
            };
            let vertices = map_poly(poly_slice);
            if vertices.len() < 3 {
                return None;
            }
            let image =
                comic_panel(id, leaf.node_id).map(|(texture, (rxmin, rymin, rxmax, rymax))| {
                    // `rasterize_comic_panel_image` bakes clockwise `transform.rotation` around `pivot`
                    // and returns `(rxmin, rymin, rxmax, rymax)` already in rotated grid-local coords.
                    let map_baked = |rx: f32, ry: f32| {
                        let wx =
                            (rx - pivot.x) * transform.scale.x + pivot.x + transform.translation.x;
                        let wy =
                            (ry - pivot.y) * transform.scale.y + pivot.y + transform.translation.y;
                        viewport.world_to_screen(Vec2::new(wx, wy))
                    };
                    let p0 = map_baked(rxmin, rymin);
                    let p1 = map_baked(rxmax, rymax);
                    let min_x = p0.x.min(p1.x);
                    let min_y = p0.y.min(p1.y);
                    let max_x = p0.x.max(p1.x);
                    let max_y = p0.y.max(p1.y);
                    CanvasComicPanelImage {
                        texture,
                        bounds: Bounds::new(
                            point(px(min_x), px(min_y)),
                            size(px((max_x - min_x).max(1.0)), px((max_y - min_y).max(1.0))),
                        ),
                    }
                });
            Some(CanvasComicPanel {
                vertices,
                corner_radius: px((grid.corner_radius * zoom).max(0.0)),
                image,
            })
        })
        .collect();

    CanvasComicGrid {
        panels,
        fill: core_color(grid.fill),
        stroke: core_color(grid.stroke),
        border_width: px((grid.border_width * zoom).max(0.0)),
    }
}

/// Screen-space typography for editing the label of a [`duckx_core::Bookmark`].
pub fn bookmark_paint(bm: &duckx_core::Bookmark, zoom: f32) -> TextPaint {
    TextPaint {
        font_family: SharedString::from(UI_FONT_FAMILY),
        font_size: px((bm.font_size * zoom).max(1.0)),
        line_height: px((bm.line_height * zoom).max(1.0)),
        color: gpui_duckx::to_hsla(core_color(bm.text_color)),
        weight: BOOKMARK_FONT_WEIGHT,
        italic: false,
        strikethrough: false,
        align: gpui::TextAlign::Left,
        padding_x: px(bm.padding * zoom),
        padding_y: px(bm.padding * zoom * 0.6),
        spans: Vec::new(),
    }
}

/// Measures the longest line width of `text` at unzoomed (`1x`) `font_size` in world pixels.
pub fn measure_bookmark_max_line_width(window: &mut Window, font_size: f32, text: &str) -> f32 {
    let font_px = px(font_size.max(1.0));
    let font = Font {
        family: SharedString::from(UI_FONT_FAMILY),
        weight: FontWeight(BOOKMARK_FONT_WEIGHT),
        style: FontStyle::Normal,
        features: FontFeatures::default(),
        fallbacks: None,
    };
    let mut max_w = 0.0_f32;
    for line in text.split('\n') {
        if line.is_empty() {
            continue;
        }
        let run = TextRun {
            len: line.len(),
            font: font.clone(),
            color: white(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window.text_system().shape_line(
            SharedString::from(line.to_owned()),
            font_px,
            &[run],
            None,
        );
        max_w = max_w.max(shaped.width.as_f32());
    }
    max_w
}

/// Longest hard-line width of canvas text at unzoomed `font_size`, in world pixels.
pub fn measure_text_max_line_width(
    window: &mut Window,
    font_size: f32,
    font_family: Option<&str>,
    weight: f32,
    italic: bool,
    text: &str,
    runs: &[duckx_core::TextRunStyle],
) -> f32 {
    let family = font_family
        .filter(|family| !family.is_empty())
        .unwrap_or(UI_FONT_FAMILY);
    let font_px = px(font_size.max(1.0));
    let mut max_w = 0.0_f32;
    let mut offset = 0usize;
    for line in text.split('\n') {
        let line_start = offset;
        offset += line.len() + 1;
        if line.is_empty() {
            continue;
        }
        let shaped = window.text_system().shape_line(
            SharedString::from(line.to_owned()),
            font_px,
            &text_line_runs(line, line_start, family, weight, italic, runs),
            None,
        );
        max_w = max_w.max(shaped.width.as_f32());
    }
    max_w
}

fn text_measure_font(family: &str, weight: f32, italic: bool) -> Font {
    Font {
        family: SharedString::from(family),
        weight: FontWeight(weight),
        style: if italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        },
        features: FontFeatures::default(),
        fallbacks: None,
    }
}

fn text_measure_run(len: usize, family: &str, weight: f32, italic: bool) -> TextRun {
    TextRun {
        len,
        font: text_measure_font(family, weight, italic),
        color: white(),
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

fn text_line_runs(
    line: &str,
    line_start: usize,
    family: &str,
    weight: f32,
    italic: bool,
    runs: &[duckx_core::TextRunStyle],
) -> Vec<TextRun> {
    let line_end = line_start + line.len();
    if runs.is_empty() {
        return vec![text_measure_run(line.len(), family, weight, italic)];
    }
    let mut out = Vec::new();
    let mut cursor = line_start;
    for run in runs {
        if run.end <= line_start || run.start >= line_end {
            continue;
        }
        let start = run.start.max(line_start);
        let end = run.end.min(line_end);
        if start > cursor {
            out.push(text_measure_run(start - cursor, family, weight, italic));
        }
        if end > start {
            out.push(text_measure_run(
                end - start,
                family,
                run.weight,
                run.italic,
            ));
        }
        cursor = end;
    }
    if cursor < line_end {
        out.push(text_measure_run(line_end - cursor, family, weight, italic));
    }
    let covered: usize = out.iter().map(|run| run.len).sum();
    if covered != line.len() {
        return vec![text_measure_run(line.len(), family, weight, italic)];
    }
    out
}

/// Measures cell `(width, height)` in world units for `MONO_FONT_FAMILY` at `font_size`.
pub fn measure_ascii_cell_size(window: &mut Window, font_size: f32) -> (f32, f32) {
    let font_px = px(font_size.max(1.0));
    let font = Font {
        family: SharedString::from(MONO_FONT_FAMILY),
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
        features: FontFeatures::default(),
        fallbacks: None,
    };
    let run = TextRun {
        len: 1,
        font,
        color: white(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window
        .text_system()
        .shape_line(SharedString::from("M"), font_px, &[run], None);
    let cell_w = shaped.width.as_f32().max(4.0);
    let cell_h = (font_size * 1.25).max(cell_w);
    (cell_w, cell_h)
}

/// Screen-space typography for editing the source body of a [`duckx_core::CodeBlock`].
pub fn code_body_paint(code: &duckx_core::CodeBlock, zoom: f32) -> TextPaint {
    let family = code
        .font_family
        .as_deref()
        .filter(|family| !family.is_empty())
        .unwrap_or(MONO_FONT_FAMILY);
    TextPaint {
        font_family: SharedString::from(family),
        font_size: px((code.font_size * zoom).max(1.0)),
        line_height: px((code.line_height * zoom).max(1.0)),
        color: gpui_duckx::to_hsla(core_color(code.theme.text_color())),
        weight: 400.0,
        italic: false,
        strikethrough: false,
        align: gpui::TextAlign::Left,
        padding_x: px((code.padding * zoom).max(0.0)),
        padding_y: px((code.padding * zoom).max(0.0)),
        spans: Vec::new(),
    }
}

/// Screen-space typography for editing the raw source of a [`duckx_core::Markdown`].
pub fn markdown_body_paint(md: &duckx_core::Markdown, zoom: f32) -> TextPaint {
    let family = md
        .font_family
        .as_deref()
        .filter(|family| !family.is_empty())
        .unwrap_or(UI_FONT_FAMILY);
    TextPaint {
        font_family: SharedString::from(family),
        font_size: px((md.font_size * zoom).max(1.0)),
        line_height: px((md.line_height * zoom).max(1.0)),
        color: gpui_duckx::to_hsla(core_color(md.text_color)),
        weight: 400.0,
        italic: false,
        strikethrough: false,
        align: gpui::TextAlign::Left,
        padding_x: px((md.padding * zoom).max(0.0)),
        padding_y: px((md.padding * zoom).max(0.0)),
        spans: Vec::new(),
    }
}

/// Screen-space typography for inline filename editing inside a document card header.
pub fn document_filename_paint(theme: duckx_core::DocumentTheme, zoom: f32) -> TextPaint {
    let zoom = zoom.max(0.05);
    TextPaint {
        font_family: SharedString::from(UI_FONT_FAMILY),
        font_size: px((12.0 * zoom).max(1.0)),
        line_height: px((16.0 * zoom).max(1.0)),
        color: gpui_duckx::to_hsla(core_color(theme.text_color())),
        weight: 500.0,
        italic: false,
        strikethrough: false,
        align: gpui::TextAlign::Left,
        padding_x: px(0.0),
        padding_y: px(0.0),
        spans: Vec::new(),
    }
}

/// Computes stage-local [`TodoListLayout`] for `id` from `session`.
pub fn todo_list_layout_for(
    session: &Session,
    id: ObjectId,
    todo: &TodoList,
) -> Option<TodoListLayout> {
    let bounds = project_bounds(session, id)?;
    let zoom = session.context().viewport().zoom();
    let tasks: Vec<(u64, bool)> = todo.tasks.iter().map(|t| (t.id, t.expanded)).collect();
    Some(TodoListLayout::compute(
        bounds,
        zoom,
        todo.padding,
        todo.row_gap,
        todo.header_height,
        todo.footer_height,
        todo.task_collapsed_height,
        todo.task_detail_height,
        &tasks,
    ))
}

/// Screen-space typography for inline editing a [`TodoList`] header title.
pub fn todo_title_paint(zoom: f32, color: Color) -> TextPaint {
    let zoom = zoom.max(0.05);
    TextPaint {
        font_family: SharedString::from(UI_FONT_FAMILY),
        font_size: px((14.0 * zoom).max(1.0)),
        line_height: px((18.0 * zoom).max(1.0)),
        color: gpui_duckx::to_hsla(color),
        weight: 600.0,
        italic: false,
        strikethrough: false,
        align: gpui::TextAlign::Left,
        padding_x: px(0.0),
        padding_y: px(0.0),
        spans: Vec::new(),
    }
}

/// Screen-space typography for inline editing a [`TodoList`] task label.
pub fn todo_task_label_paint(todo: &TodoList, zoom: f32, color: Color) -> TextPaint {
    let zoom = zoom.max(0.05);
    TextPaint {
        font_family: SharedString::from(UI_FONT_FAMILY),
        font_size: px((todo.font_size * zoom).max(1.0)),
        line_height: px((todo.line_height * zoom).max(1.0)),
        color: gpui_duckx::to_hsla(color),
        weight: 400.0,
        italic: false,
        strikethrough: false,
        align: gpui::TextAlign::Left,
        padding_x: px(0.0),
        padding_y: px(0.0),
        spans: Vec::new(),
    }
}

/// Screen-space typography for inline editing a [`TodoList`] expanded task detail.
pub fn todo_task_detail_paint(todo: &TodoList, zoom: f32, color: Color) -> TextPaint {
    let zoom = zoom.max(0.05);
    TextPaint {
        font_family: SharedString::from(UI_FONT_FAMILY),
        font_size: px(((todo.font_size * 0.92).max(10.0) * zoom).max(1.0)),
        line_height: px(((todo.line_height * 0.95).max(12.0) * zoom).max(1.0)),
        color: gpui_duckx::to_hsla(color),
        weight: 400.0,
        italic: false,
        strikethrough: false,
        align: gpui::TextAlign::Left,
        padding_x: px(10.0 * zoom),
        padding_y: px(4.0 * zoom),
        spans: Vec::new(),
    }
}

fn build_canvas_scheduled_tasks(
    grid: &ScheduledTasks,
    zoom: f32,
    editing_title: bool,
    editing_task_name: Option<u64>,
    editing_bar_name: Option<(u64, u64)>,
    view_menu_open: bool,
) -> CanvasScheduledTasks {
    let col_w = grid.effective_col_width();
    if ScheduledTasks::is_zoom_collapsed(zoom) {
        return CanvasScheduledTasks {
            title: SharedString::from(grid.title.as_ref()),
            granularity_label: SharedString::from(grid.granularity.label()),
            view_menu_open,
            tasks: Vec::new(),
            zoom,
            scroll_x: grid.scroll_x,
            col_width_local: col_w,
            columns_len: 0,
            content_width_local: 0.0,
            first_col: 0,
            last_col: 0,
            has_context_tier: false,
            context_groups: Vec::new(),
            tick_labels: Vec::new(),
            now_x_local: None,
            now_label: SharedString::default(),
            header_height: grid.header_height,
            axis_header_height: grid.axis_header_height,
            footer_height: grid.footer_height,
            row_height: grid.row_height,
            label_col_width: grid.label_col_width,
            scrollbar_height: grid.scrollbar_height,
            title_font_size: grid.title_font_size,
            small_font_size: grid.small_font_size,
            editing_title,
            editing_task_name,
            editing_bar_name,
        };
    }

    let columns = grid.columns();
    let (first_col, last_col) = grid.visible_column_range(columns.len());
    let content_width_local = col_w * columns.len().max(1) as f32;
    let has_context_tier = columns.iter().any(|column| column.group_id != 0);
    let visible_x_start = grid.scroll_x;
    let visible_x_end = grid.scroll_x + grid.timeline_viewport_width();

    let context_groups = group_time_columns(grid.granularity, &columns)
        .into_iter()
        .filter(|group| {
            let group_end = group.start_index + group.count;
            group.start_index < last_col && group_end > first_col
        })
        .map(|group| CanvasScheduledContextGroup {
            label: SharedString::from(group.group_label),
            left_local: col_w * group.start_index as f32,
            width_local: col_w * group.count as f32,
        })
        .collect();

    let tick_labels = if first_col < last_col {
        let max_label_chars = columns[first_col..last_col]
            .iter()
            .map(|column| {
                column_tick_label(grid.granularity, column.start)
                    .chars()
                    .count()
            })
            .max()
            .unwrap_or(1) as f32;
        let approx_char_px = grid.small_font_size * 0.62;
        let label_px = max_label_chars * approx_char_px + 8.0;
        let label_stride = (label_px / col_w.max(1.0)).ceil().max(1.0) as usize;
        let label_start = (first_col / label_stride) * label_stride;
        (label_start..last_col)
            .step_by(label_stride)
            .map(|index| CanvasScheduledTickLabel {
                label: SharedString::from(column_tick_label(
                    grid.granularity,
                    columns[index].start,
                )),
                left_local: col_w * index as f32,
                width_local: col_w * label_stride as f32,
            })
            .collect()
    } else {
        Vec::new()
    };

    let (view_start, view_end) = grid.expand_view_for_tasks();
    let now_ts = current_local_timestamp();
    let now_in_range = now_ts >= view_start && now_ts <= view_end && !columns.is_empty();
    let now_x_local = now_in_range.then(|| timestamp_to_timeline_x(&columns, col_w, now_ts));
    let now_label = if now_in_range {
        SharedString::from(format_now_indicator_label())
    } else {
        SharedString::default()
    };

    let tasks = grid
        .tasks
        .iter()
        .map(|task| {
            let lanes = assign_bar_lanes(task);
            let lane_count = lanes
                .iter()
                .copied()
                .max()
                .map(|m| m + 1)
                .unwrap_or(1)
                .max(1);
            let bars = task
                .bars
                .iter()
                .enumerate()
                .filter_map(|(bar_index, bar)| {
                    let x = timestamp_to_timeline_x(&columns, col_w, bar.start);
                    let end_x = timestamp_to_timeline_x(&columns, col_w, bar.end);
                    let width_local = (end_x - x).max(4.0);
                    if x + width_local <= visible_x_start || x >= visible_x_end {
                        return None;
                    }
                    Some(CanvasScheduledBar {
                        id: bar.id,
                        name: SharedString::from(bar.name.as_ref()),
                        lane: lanes[bar_index],
                        left_local: x,
                        width_local,
                    })
                })
                .collect();
            CanvasScheduledTask {
                id: task.id,
                name: SharedString::from(task.name.as_ref()),
                color: core_color(task.color),
                lane_count,
                bars,
            }
        })
        .collect();

    CanvasScheduledTasks {
        title: SharedString::from(grid.title.as_ref()),
        granularity_label: SharedString::from(grid.granularity.label()),
        view_menu_open,
        tasks,
        zoom,
        scroll_x: grid.scroll_x,
        col_width_local: col_w,
        columns_len: columns.len(),
        content_width_local,
        first_col,
        last_col,
        has_context_tier,
        context_groups,
        tick_labels,
        now_x_local,
        now_label,
        header_height: grid.header_height,
        axis_header_height: grid.axis_header_height,
        footer_height: grid.footer_height,
        row_height: grid.row_height,
        label_col_width: grid.label_col_width,
        scrollbar_height: grid.scrollbar_height,
        title_font_size: grid.title_font_size,
        small_font_size: grid.small_font_size,
        editing_title,
        editing_task_name,
        editing_bar_name,
    }
}

/// Computes stage-local [`ScheduledTasksLayout`] for `id` from `session`.
pub fn scheduled_tasks_layout_for(
    session: &Session,
    id: ObjectId,
    grid: &ScheduledTasks,
) -> Option<ScheduledTasksLayout> {
    let bounds = project_bounds(session, id)?;
    let zoom = session.context().viewport().zoom();
    let view = build_canvas_scheduled_tasks(grid, zoom, false, None, None, false);
    Some(ScheduledTasksLayout::from_view(bounds, &view))
}

/// Screen-space typography for inline editing a [`ScheduledTasks`] header title.
pub fn scheduled_tasks_title_paint(grid: &ScheduledTasks, zoom: f32, color: Color) -> TextPaint {
    let zoom = zoom.max(0.05);
    let font_size = (grid.title_font_size * zoom).max(1.0);
    TextPaint {
        font_family: SharedString::from(UI_FONT_FAMILY),
        font_size: px(font_size),
        line_height: px((font_size * 1.28).max(1.0)),
        color: gpui_duckx::to_hsla(color),
        weight: 600.0,
        italic: false,
        strikethrough: false,
        align: gpui::TextAlign::Left,
        padding_x: px(0.0),
        padding_y: px(0.0),
        spans: Vec::new(),
    }
}

pub(crate) fn build_canvas_copy_files(
    cf: &CopyFiles,
    zoom: f32,
    editing_label: bool,
    scan_state: Option<&CopyFilesWidgetScanState>,
) -> CanvasCopyFiles {
    let entries = scan_state
        .map(|s| Arc::clone(&s.cached_filtered_entries))
        .unwrap_or_else(|| Arc::new(Vec::new()));
    let status_counts = scan_state
        .map(|s| s.cached_status_counts)
        .unwrap_or((0, 0, 0));
    let has_any_selected = scan_state
        .map(|s| s.cached_has_any_selected)
        .unwrap_or(false);
    let scanning = scan_state.is_some_and(|s| s.scanning);
    let from_summary_status = cf.from_summary_status.map(summary_to_canvas);
    let status_filter = cf.status_filter.map(status_to_canvas);
    CanvasCopyFiles {
        label: SharedString::from(cf.label.as_ref()),
        from_summary_status,
        status_filter,
        status_counts,
        has_any_selected,
        scanning,
        editing_label,
        zoom,
        scroll_y: cf.scroll_y,
        entries,
        header_height: cf.header_height,
        row_height: cf.row_height,
        row_gap: cf.row_gap,
        body_padding: cf.body_padding,
        filter_row_height: cf.filter_row_height,
        filter_row_gap: cf.filter_row_gap,
        scrollbar_width: cf.scrollbar_width,
        scrollbar_gap: cf.scrollbar_gap,
        open_button_size: cf.open_button_size,
        label_font_size: cf.label_font_size,
        section_font_size: cf.section_font_size,
        icon_size: cf.icon_size,
        corner_radius: cf.corner_radius,
    }
}

/// Computes stage-local [`CopyFilesLayout`] for `id` from `session`.
pub(crate) fn copy_files_layout_for(
    session: &Session,
    id: ObjectId,
    cf: &CopyFiles,
    scan_state: Option<&CopyFilesWidgetScanState>,
) -> Option<CopyFilesLayout> {
    let bounds = project_bounds(session, id)?;
    let zoom = session.context().viewport().zoom();
    let view = build_canvas_copy_files(cf, zoom, false, scan_state);
    Some(CopyFilesLayout::from_view(bounds, &view))
}

/// Screen-space typography for inline editing a [`CopyFiles`] card header label.
pub(crate) fn copy_files_label_paint(cf: &CopyFiles, zoom: f32, color: Color) -> TextPaint {
    let zoom = zoom.max(0.05);
    let font_size = (cf.label_font_size * zoom).max(1.0);
    TextPaint {
        font_family: SharedString::from(UI_FONT_FAMILY),
        font_size: px(font_size),
        line_height: px((font_size * 1.28).max(1.0)),
        color: gpui_duckx::to_hsla(color),
        weight: 500.0,
        italic: false,
        strikethrough: false,
        align: gpui::TextAlign::Left,
        padding_x: px(0.0),
        padding_y: px(0.0),
        spans: Vec::new(),
    }
}

fn ascii_palette(theme: DocumentTheme) -> (Color, Color, Color, Color, Color, Color) {
    match theme {
        DocumentTheme::Dark => (
            Color::hex(0x18181b),
            Color::hex(0x27272a),
            Color::hex(0x3f3f46),
            Color::hex(0xe4e4e7),
            Color::hex(0xa1a1aa),
            Color::rgba8(161, 161, 170, 0.14),
        ),
        DocumentTheme::Light => (
            Color::hex(0xffffff),
            Color::hex(0xf4f4f5),
            Color::hex(0xd4d4d8),
            Color::hex(0x18181b),
            Color::hex(0x71717a),
            Color::rgba8(38, 38, 46, 0.12),
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_canvas_ascii_artboard(
    ascii: &AsciiArtboard,
    zoom: f32,
    is_selected: bool,
    edit_mode: bool,
    pan_cursor: bool,
    hover_cell: Option<(usize, usize)>,
    selection: Option<((usize, usize), (usize, usize))>,
    text_cursor: Option<(usize, usize)>,
    editing_title: bool,
) -> CanvasAsciiArtboard {
    let (bg, header_bg, border, text_color, muted_color, grid_color) = ascii_palette(ascii.theme);
    CanvasAsciiArtboard {
        title: SharedString::from(ascii.title.as_ref()),
        grid_width: ascii.grid_width,
        grid_height: ascii.grid_height,
        cell_width: ascii.cell_width,
        cell_height: ascii.cell_height,
        cells: Arc::clone(&ascii.cells),
        font_size: ascii.font_size,
        header_height: ascii.header_height,
        border_width: ascii.border_width,
        corner_radius: ascii.corner_radius,
        bg,
        border,
        header_bg,
        text_color,
        muted_color,
        grid_color,
        show_grid: ascii.show_grid,
        zoom,
        is_selected,
        edit_mode,
        pan_cursor,
        hover_cell,
        selection,
        text_cursor,
        editing_title,
    }
}

/// Computes stage-local [`AsciiArtboardLayout`] for `id` from `session`.
pub fn ascii_artboard_layout_for(
    session: &Session,
    id: ObjectId,
    ascii: &AsciiArtboard,
) -> Option<AsciiArtboardLayout> {
    let bounds = project_bounds(session, id)?;
    let zoom = session.context().viewport().zoom();
    let view =
        build_canvas_ascii_artboard(ascii, zoom, false, false, false, None, None, None, false);
    Some(AsciiArtboardLayout::from_view(bounds, &view))
}

/// Screen-space typography for inline editing an [`AsciiArtboard`] header title.
pub fn ascii_title_paint(ascii: &AsciiArtboard, zoom: f32) -> TextPaint {
    let zoom = zoom.max(0.05);
    let (_, _, _, text_color, _, _) = ascii_palette(ascii.theme);
    let font_size = ((ascii.header_height * 0.42).clamp(9.0, 14.0) * zoom).max(1.0);
    TextPaint {
        font_family: SharedString::from(UI_FONT_FAMILY),
        font_size: px(font_size),
        line_height: px((font_size * 1.25).max(1.0)),
        color: gpui_duckx::to_hsla(text_color),
        weight: 500.0,
        italic: false,
        strikethrough: false,
        align: gpui::TextAlign::Left,
        padding_x: px(0.0),
        padding_y: px(0.0),
        spans: Vec::new(),
    }
}

/// Screen-space typography for inline editing a [`ScheduledTasks`] row name or bar name.
pub fn scheduled_tasks_small_paint(
    grid: &ScheduledTasks,
    zoom: f32,
    color: Color,
    padding_x: Pixels,
) -> TextPaint {
    let zoom = zoom.max(0.05);
    let font_size = (grid.small_font_size * zoom).max(1.0);
    TextPaint {
        font_family: SharedString::from(UI_FONT_FAMILY),
        font_size: px(font_size),
        line_height: px((font_size * 1.3).max(1.0)),
        color: gpui_duckx::to_hsla(color),
        weight: 400.0,
        italic: false,
        strikethrough: false,
        align: gpui::TextAlign::Left,
        padding_x,
        padding_y: px(0.0),
        spans: Vec::new(),
    }
}

fn core_color(color: duckx_core::Rgba) -> Color {
    Color {
        r: color.r,
        g: color.g,
        b: color.b,
        a: color.a,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::{AddObject, NewObject, OpResult, Session, Transform2D};

    #[test]
    fn identity_rectangle_projects_from_the_camera_center() {
        let mut session = Session::new(Vec2::new(200.0, 200.0));
        let added = session.exec(AddObject {
            name: "box".into(),
            object: NewObject::Path(VectorPath::rectangle(10.0, 10.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        });
        let OpResult::Done(_) = added else {
            panic!("add failed");
        };
        let (shapes, selections, _) = project(
            &session,
            Color::hex(0xff0000),
            Color::hex(0x00ff00),
            None,
            |_, _| None,
        );
        assert_eq!(shapes.len(), 1);
        assert!((shapes[0].origin.x.as_f32() - 100.0).abs() < 0.01);
        assert!((shapes[0].origin.y.as_f32() - 100.0).abs() < 0.01);
        assert!((shapes[0].size.width.as_f32() - 10.0).abs() < 0.01);
        let outline = shapes[0].outline.as_ref().unwrap();
        assert!(outline.contours[0].closed);
        assert_eq!(outline.contours[0].points.len(), 4);
        assert!(
            outline.contours[0]
                .points
                .iter()
                .all(|point| point.handle_in.is_none())
        );
        assert!((outline.contours[0].points[0].anchor.x.as_f32() - 100.0).abs() < 0.01);
        assert_eq!(selections.len(), 1);
    }

    #[test]
    fn an_unnormalized_point_keeps_its_offset_from_the_pivot() {
        let session = Session::new(Vec2::new(200.0, 200.0));
        let path = VectorPath::try_new(
            vec![
                duckx_core::PathPoint::corner(Vec2::new(-4.0, 0.0)),
                duckx_core::PathPoint::corner(Vec2::new(10.0, 10.0)),
            ],
            false,
        )
        .unwrap();
        let outline = path_outline(
            session.context().viewport(),
            Transform2D::IDENTITY,
            &path,
            Vec2::new(10.0, 10.0),
        );
        assert!((outline.contours[0].points[0].anchor.x.as_f32() - 96.0).abs() < 0.01);
        assert!((outline.contours[0].points[1].anchor.x.as_f32() - 110.0).abs() < 0.01);
    }

    #[test]
    fn project_visual_bounds_expands_for_rotated_shapes() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let OpResult::Done(unrotated_id) = session.exec(AddObject {
            name: "rect".into(),
            object: NewObject::Path(VectorPath::rectangle(100.0, 100.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add failed");
        };
        let OpResult::Done(rotated_id) = session.exec(AddObject {
            name: "rotated".into(),
            object: NewObject::Path(VectorPath::rectangle(100.0, 100.0, 0.0)),
            transform: Transform2D {
                translation: Vec2::ZERO,
                rotation: std::f32::consts::FRAC_PI_4,
                scale: Vec2::new(1.0, 1.0),
            },
            parent: None,
        }) else {
            panic!("add rotated failed");
        };

        let unrotated = project_visual_bounds(&session, unrotated_id).unwrap();
        assert!((unrotated.size.width.as_f32() - 100.0).abs() < 0.01);
        assert!((unrotated.size.height.as_f32() - 100.0).abs() < 0.01);

        let rotated = project_visual_bounds(&session, rotated_id).unwrap();
        let expected = 100.0 * std::f32::consts::SQRT_2;
        assert!((rotated.size.width.as_f32() - expected).abs() < 0.5);
        assert!((rotated.size.height.as_f32() - expected).abs() < 0.5);
    }

    #[test]
    fn rounded_rectangle_projects_curved_outline_with_circular_scaled_corners() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let added = session.exec(AddObject {
            name: "rounded".into(),
            object: NewObject::Path(VectorPath::rectangle(100.0, 100.0, 20.0)),
            transform: Transform2D {
                translation: Vec2::ZERO,
                rotation: 0.0,
                scale: Vec2::new(2.0, 1.0),
            },
            parent: None,
        });
        assert!(added.is_done());

        let (shapes, _, _) = project(
            &session,
            Color::hex(0xff0000),
            Color::hex(0x00ff00),
            None,
            |_, _| None,
        );
        assert_eq!(shapes.len(), 1);
        let shape = &shapes[0];
        let outline = shape.outline.as_ref().unwrap();
        let pts = &outline.contours[0].points;
        assert_eq!(pts.len(), 8);
        assert!(
            pts.iter()
                .any(|pt| pt.handle_in.is_some() || pt.handle_out.is_some())
        );

        let left = shape.origin.x.as_f32();
        let top = shape.origin.y.as_f32();
        assert!((pts[0].anchor.x.as_f32() - left).abs() < 0.05);
        assert!((pts[0].anchor.y.as_f32() - (top + 20.0)).abs() < 0.05);
        assert!((pts[1].anchor.x.as_f32() - (left + 20.0)).abs() < 0.05);
        assert!((pts[1].anchor.y.as_f32() - top).abs() < 0.05);
    }

    #[test]
    fn text_projection_keeps_typography_unchanged_without_ctrl_and_scales_with_ctrl() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let mut text = duckx_core::Text::new("Hello");
        text.width = 100.0;
        text.height = 40.0;
        text.corner_radius = 6.0;
        text.stroke_width = 2.0;
        let orig_font = text.font_size;
        let orig_line = text.line_height;
        let orig_pad = text.padding;
        let OpResult::Done(id) = session.exec(AddObject {
            name: "text".into(),
            object: NewObject::Text(text),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add text failed");
        };

        // Frame-only resize (no Ctrl) changes projected shape.size but leaves label metrics unchanged.
        assert!(
            session
                .invoke_scale(duckx_core::ResizeHandle::SouthEast, id)
                .is_done()
        );
        let double = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(200.0, 80.0));
        assert!(session.modal_update(double).is_done());
        let (shapes, _, _) = project(
            &session,
            Color::hex(0xff0000),
            Color::hex(0x00ff00),
            None,
            |_, _| None,
        );
        let label = shapes[0].label.as_ref().unwrap();
        assert!((shapes[0].size.width.as_f32() - 200.0).abs() < 0.1);
        assert!((shapes[0].size.height.as_f32() - 80.0).abs() < 0.1);
        assert!((label.font_size.as_f32() - orig_font).abs() < 0.01);
        assert!((label.line_height.as_f32() - orig_line).abs() < 0.01);
        assert!((label.padding_x.as_f32() - orig_pad).abs() < 0.01);
        assert!((label.padding_y.as_f32() - orig_pad * 0.6).abs() < 0.01);
        assert!((shapes[0].corner_radius.as_f32() - 6.0).abs() < 0.01);
        assert!((shapes[0].stroke_width.as_f32() - 2.0).abs() < 0.01);

        // With Ctrl held, typography, padding, corner radius, and stroke width scale proportionally.
        assert!(
            session
                .modal_update_keys(
                    double,
                    duckx_core::HandleKeys {
                        shift: false,
                        control: true,
                        alt: false,
                    },
                )
                .is_done()
        );
        let (shapes_ctrl, _, _) = project(
            &session,
            Color::hex(0xff0000),
            Color::hex(0x00ff00),
            None,
            |_, _| None,
        );
        let label_ctrl = shapes_ctrl[0].label.as_ref().unwrap();
        assert!((label_ctrl.font_size.as_f32() - orig_font * 2.0).abs() < 0.05);
        assert!((label_ctrl.line_height.as_f32() - orig_line * 2.0).abs() < 0.05);
        assert!((label_ctrl.padding_x.as_f32() - orig_pad * 2.0).abs() < 0.05);
        assert!((label_ctrl.padding_y.as_f32() - orig_pad * 2.0 * 0.6).abs() < 0.05);
        assert!((shapes_ctrl[0].corner_radius.as_f32() - 12.0).abs() < 0.05);
        assert!((shapes_ctrl[0].stroke_width.as_f32() - 4.0).abs() < 0.05);
    }

    #[test]
    fn text_selection_hides_rotation_handle_while_path_keeps_it() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let OpResult::Done(rect_id) = session.exec(AddObject {
            name: "rect".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add rect failed");
        };
        let OpResult::Done(text_id) = session.exec(AddObject {
            name: "text".into(),
            object: NewObject::Text(duckx_core::Text::new("note")),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add text failed");
        };
        session.select_set([rect_id, text_id]);

        let (_, selections, _) = project(
            &session,
            Color::hex(0xff0000),
            Color::hex(0x00ff00),
            None,
            |_, _| None,
        );
        assert_eq!(selections.len(), 2);
        assert!(selections[0].rotatable);
        assert!(!selections[1].rotatable);
    }

    #[test]
    fn dashed_text_border_projects_outline_with_custom_dash_while_solid_uses_quad() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let mut solid = duckx_core::Text::new("solid");
        solid.stroke = duckx_core::Rgba::BLACK;
        solid.stroke_width = 2.0;
        solid.border_dashed = false;
        let OpResult::Done(_) = session.exec(AddObject {
            name: "solid".into(),
            object: NewObject::Text(solid),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add solid text failed");
        };

        let mut dashed = duckx_core::Text::new("dashed");
        dashed.stroke = duckx_core::Rgba::BLACK;
        dashed.stroke_width = 2.0;
        dashed.corner_radius = 8.0;
        dashed.border_dashed = true;
        dashed.border_dash_length = 12.0;
        dashed.border_dash_gap = 5.0;
        let OpResult::Done(_) = session.exec(AddObject {
            name: "dashed".into(),
            object: NewObject::Text(dashed),
            transform: Transform2D {
                translation: Vec2::new(200.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add dashed text failed");
        };

        let (shapes, _, _) = project(
            &session,
            Color::hex(0xff0000),
            Color::hex(0x00ff00),
            None,
            |_, _| None,
        );
        assert_eq!(shapes.len(), 2);
        assert!(shapes[0].outline.is_none());
        assert!(!shapes[0].stroke_dashed);

        assert!(shapes[1].outline.is_some());
        assert!(shapes[1].stroke_dashed);
        assert!((shapes[1].dash_length.as_f32() - 12.0).abs() < 0.01);
        assert!((shapes[1].dash_gap.as_f32() - 5.0).abs() < 0.01);
    }

    #[test]
    fn draw_projection_keeps_stroke_metrics_fixed_without_ctrl_and_scales_with_ctrl() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let (draw, translation) = duckx_core::Draw::from_stroke(duckx_core::DrawStroke {
            points: vec![Vec2::new(0.0, 0.0), Vec2::new(100.0, 50.0)],
            color: duckx_core::Rgba::BLACK,
            width: 4.0,
            dashed: true,
            dash_length: 10.0,
            dash_gap: 6.0,
        })
        .unwrap();
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Draw 1".into(),
            object: NewObject::Draw(draw),
            transform: Transform2D {
                translation,
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add draw failed");
        };

        assert!(
            session
                .invoke_scale(duckx_core::ResizeHandle::SouthEast, id)
                .is_done()
        );
        let double = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(208.0, 108.0));
        assert!(session.modal_update(double).is_done());
        let (shapes, selections, _) = project(
            &session,
            Color::hex(0xff0000),
            Color::hex(0x00ff00),
            None,
            |_, _| None,
        );
        assert_eq!(shapes.len(), 1);
        assert!(selections[0].rotatable);
        assert_eq!(shapes[0].strokes.len(), 1);
        assert!((shapes[0].strokes[0].width.as_f32() - 4.0).abs() < 0.01);
        assert!((shapes[0].strokes[0].dash_length.as_f32() - 10.0).abs() < 0.01);

        assert!(
            session
                .modal_update_keys(
                    double,
                    duckx_core::HandleKeys {
                        shift: false,
                        control: true,
                        alt: false,
                    },
                )
                .is_done()
        );
        let (shapes_ctrl, _, _) = project(
            &session,
            Color::hex(0xff0000),
            Color::hex(0x00ff00),
            None,
            |_, _| None,
        );
        assert!(shapes_ctrl[0].strokes[0].width.as_f32() > 7.5);
        assert!(shapes_ctrl[0].strokes[0].dash_length.as_f32() > 18.0);

        // Releasing Ctrl mid-drag restores baseline stroke metrics cleanly.
        assert!(
            session
                .modal_update_keys(double, duckx_core::HandleKeys::default())
                .is_done()
        );
        let (shapes_released, _, _) = project(
            &session,
            Color::hex(0xff0000),
            Color::hex(0x00ff00),
            None,
            |_, _| None,
        );
        assert!((shapes_released[0].strokes[0].width.as_f32() - 4.0).abs() < 0.01);
        assert!((shapes_released[0].strokes[0].dash_length.as_f32() - 10.0).abs() < 0.01);
    }

    #[test]
    fn line_and_arrow_projection_visual_bounds_and_ctrl_scaling() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let (mut arrow, translation) = duckx_core::Line::from_endpoints(
            Vec2::new(10.0, 20.0),
            Vec2::new(110.0, 120.0),
            duckx_core::Rgba::BLACK,
            4.0,
        );
        arrow.arrow_end = true;
        arrow.stroke_dashed = true;
        arrow.stroke_dash_length = 10.0;
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Arrow 1".into(),
            object: NewObject::Line(arrow),
            transform: Transform2D {
                translation,
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add line failed");
        };

        let (shapes, selections, _) = project(
            &session,
            Color::hex(0xff0000),
            Color::hex(0x00ff00),
            None,
            |_, _| None,
        );
        assert_eq!(shapes.len(), 1);
        let projected = shapes[0].line.as_ref().expect("projected CanvasLine");
        assert!(projected.arrow_end);
        assert!(!projected.arrow_start);
        assert!((projected.width.as_f32() - 4.0).abs() < 0.01);
        assert_eq!(selections.len(), 1);
        assert!(selections[0].rotatable);
        let (s_start, s_end) = selections[0]
            .line_endpoints
            .expect("line selection endpoints");
        let w_start = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(10.0, 20.0));
        let w_end = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(110.0, 120.0));
        assert!((s_start.x.as_f32() - w_start.x).abs() < 0.01);
        assert!((s_start.y.as_f32() - w_start.y).abs() < 0.01);
        assert!((s_end.x.as_f32() - w_end.x).abs() < 0.01);
        assert!((s_end.y.as_f32() - w_end.y).abs() < 0.01);

        let bounds = project_visual_bounds(&session, id).expect("visual bounds");
        assert!((bounds.size.width.as_f32() - (w_end.x - w_start.x).abs()).abs() < 0.01);
        assert!((bounds.size.height.as_f32() - (w_end.y - w_start.y).abs()).abs() < 0.01);

        // Scaling without Ctrl preserves stroke metrics; Ctrl scales them proportionally.
        assert!(
            session
                .invoke_scale(duckx_core::ResizeHandle::SouthEast, id)
                .is_done()
        );
        let double = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(210.0, 220.0));
        assert!(session.modal_update(double).is_done());
        let (shapes_plain, _, _) = project(
            &session,
            Color::hex(0xff0000),
            Color::hex(0x00ff00),
            None,
            |_, _| None,
        );
        assert!((shapes_plain[0].stroke_width.as_f32() - 4.0).abs() < 0.01);

        assert!(
            session
                .modal_update_keys(
                    double,
                    duckx_core::HandleKeys {
                        shift: false,
                        control: true,
                        alt: false,
                    },
                )
                .is_done()
        );
        let (shapes_ctrl, _, _) = project(
            &session,
            Color::hex(0xff0000),
            Color::hex(0x00ff00),
            None,
            |_, _| None,
        );
        assert!(shapes_ctrl[0].stroke_width.as_f32() > 7.5);
        assert!(shapes_ctrl[0].dash_length.as_f32() > 18.0);

        assert!(
            session
                .modal_update_keys(double, duckx_core::HandleKeys::default())
                .is_done()
        );
        let (shapes_released, _, _) = project(
            &session,
            Color::hex(0xff0000),
            Color::hex(0x00ff00),
            None,
            |_, _| None,
        );
        assert!((shapes_released[0].stroke_width.as_f32() - 4.0).abs() < 0.01);
        assert!((shapes_released[0].dash_length.as_f32() - 10.0).abs() < 0.01);
    }

    #[test]
    fn project_selection_bounds_unions_all_selected_objects() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        assert!(project_selection_bounds(&session).is_none());

        let OpResult::Done(rect_id) = session.exec(AddObject {
            name: "rect".into(),
            object: NewObject::Path(VectorPath::rectangle(100.0, 100.0, 0.0)),
            transform: Transform2D {
                translation: Vec2::ZERO,
                rotation: std::f32::consts::FRAC_PI_4,
                scale: Vec2::new(1.0, 1.0),
            },
            parent: None,
        }) else {
            panic!("add rect");
        };
        let single = project_selection_bounds(&session).unwrap();
        let visual = project_visual_bounds(&session, rect_id).unwrap();
        assert_eq!(single, visual);

        let (line, line_t) = duckx_core::Line::from_endpoints(
            Vec2::new(200.0, -40.0),
            Vec2::new(260.0, 140.0),
            duckx_core::Rgba::BLACK,
            2.0,
        );
        let OpResult::Done(line_id) = session.exec(AddObject {
            name: "line".into(),
            object: NewObject::Line(line),
            transform: Transform2D {
                translation: line_t,
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add line");
        };

        session.select_set([rect_id, line_id]);
        let union = project_selection_bounds(&session).unwrap();
        let line_bounds = project_visual_bounds(&session, line_id).unwrap();
        assert!(union.origin.x <= visual.origin.x);
        assert!(union.origin.y <= line_bounds.origin.y);
        assert!(union.origin.x + union.size.width >= line_bounds.origin.x + line_bounds.size.width);
        assert!(
            union.origin.y + union.size.height >= line_bounds.origin.y + line_bounds.size.height
        );
    }

    #[test]
    fn code_and_markdown_project_documents_without_rotation_and_scale_only_on_ctrl() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let mut code = duckx_core::CodeBlock::new("fn main() {}", "rust", "main.rs");
        let orig_font = code.font_size;
        let orig_radius = code.corner_radius;
        code.width = 360.0;
        code.height = 220.0;
        let OpResult::Done(code_id) = session.exec(AddObject {
            name: "main.rs".into(),
            object: NewObject::CodeBlock(code),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add code failed");
        };

        let md = duckx_core::Markdown::new("# Hi\n\n**Bold**", "notes.md");
        let OpResult::Done(md_id) = session.exec(AddObject {
            name: "notes.md".into(),
            object: NewObject::Markdown(md),
            transform: Transform2D {
                translation: Vec2::new(400.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add markdown failed");
        };

        let mut code_scroll = HashMap::new();
        code_scroll.insert(code_id, 0);
        let mut md_scroll_offset = HashMap::new();
        md_scroll_offset.insert(md_id, 12.0);
        let docs = DocumentViewState {
            editing_body: Some(code_id),
            editing_filename: None,
            code_scroll: Some(&code_scroll),
            markdown_scroll_line: None,
            markdown_scroll_offset: Some(&md_scroll_offset),
            ..DocumentViewState::default()
        };
        session.select_set([code_id, md_id]);
        let (shapes, selections, _) = project_with_documents(
            &session,
            (Color::hex(0xff0000), Color::hex(0x00ff00)),
            docs,
            |_, _| None,
            |_, _, _, _, _, _| None,
            |_| None,
            |_, _| None,
            None,
        );
        assert_eq!(shapes.len(), 2);
        assert_eq!(selections.len(), 2);
        assert!(!selections[0].rotatable);
        assert!(!selections[1].rotatable);
        let code_doc = shapes[0].document.as_ref().expect("code document");
        assert!(code_doc.editing_body);
        assert!(matches!(
            code_doc.kind,
            CanvasDocumentKind::Code {
                dark_highlight: true,
                scroll_line: 0,
                ..
            }
        ));
        let md_doc = shapes[1].document.as_ref().expect("markdown document");
        assert!(matches!(
            md_doc.kind,
            CanvasDocumentKind::Markdown { preview: true, .. }
        ));

        // Frame-only resize without Ctrl preserves authored font_size & corner_radius.
        session.select_only(code_id);
        assert!(
            session
                .invoke_scale(duckx_core::ResizeHandle::SouthEast, code_id)
                .is_done()
        );
        let double = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(720.0, 440.0));
        assert!(session.modal_update(double).is_done());
        let (plain_shapes, _, _) = project(
            &session,
            Color::hex(0xff0000),
            Color::hex(0x00ff00),
            None,
            |_, _| None,
        );
        let plain_doc = plain_shapes[0].document.as_ref().expect("code document");
        assert!((plain_doc.font_size.as_f32() - orig_font).abs() < 0.01);
        assert!((plain_shapes[0].corner_radius.as_f32() - orig_radius).abs() < 0.01);

        // With Ctrl held, font_size & corner_radius scale proportionally.
        assert!(
            session
                .modal_update_keys(
                    double,
                    duckx_core::HandleKeys {
                        shift: false,
                        control: true,
                        alt: false,
                    },
                )
                .is_done()
        );
        let (ctrl_shapes, _, _) = project(
            &session,
            Color::hex(0xff0000),
            Color::hex(0x00ff00),
            None,
            |_, _| None,
        );
        let ctrl_doc = ctrl_shapes[0].document.as_ref().expect("code document");
        assert!(ctrl_doc.font_size.as_f32() > orig_font * 1.5);
        assert!(ctrl_shapes[0].corner_radius.as_f32() > orig_radius * 1.5);
    }

    #[test]
    fn bookmark_projects_shadow_label_and_non_resizable_selection() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let mut bm = duckx_core::Bookmark::new(
            "Section A",
            duckx_core::Bookmark::DEFAULT_FILL,
            duckx_core::Bookmark::DEFAULT_TEXT_COLOR,
        );
        bm.stroke = duckx_core::Rgba::new(1.0, 1.0, 1.0, 0.5);
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Bookmark 1".into(),
            object: NewObject::Bookmark(bm),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add bookmark failed");
        };
        session.select_only(id);
        let (shapes, selections, _) = project(
            &session,
            Color::hex(0xff0000),
            Color::hex(0x00ff00),
            None,
            |_, _| None,
        );
        assert_eq!(shapes.len(), 1);
        assert!(shapes[0].shadow);
        assert!(shapes[0].stroke_width > px(0.0));
        let label = shapes[0].label.as_ref().expect("bookmark label");
        assert_eq!(label.content.as_ref(), "Section A");
        assert_eq!(selections.len(), 1);
        assert!(!selections[0].resizable);
        assert!(!selections[0].rotatable);
        assert!(selections[0].show_outline);
    }

    #[test]
    fn node_projects_resizable_not_rotatable() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Invert".into(),
            object: NewObject::Node(duckx_core::NodePayload::new(duckx_core::NodeKind::Invert)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add node failed");
        };
        session.select_only(id);
        let (_, selections, _) = project(
            &session,
            Color::hex(0xff0000),
            Color::hex(0x00ff00),
            None,
            |_, _| None,
        );
        assert_eq!(selections.len(), 1);
        assert!(!selections[0].resizable);
        assert!(!selections[0].rotatable);
        assert!(!selections[0].show_outline);
    }

    #[test]
    fn todo_list_projects_with_tasks_resizable_and_not_rotatable() {
        let mut session = Session::new(Vec2::new(1000.0, 800.0));
        let mut todo = TodoList::new();
        todo.set_title("My Tasks");
        let first_id = todo.tasks[0].id;
        todo.toggle_task_completed(first_id);
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Todo List".into(),
            object: NewObject::TodoList(todo.clone()),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add todo failed");
        };
        session.select_only(id);
        let docs = DocumentViewState {
            editing_todo_task_label: Some((id, first_id)),
            ..DocumentViewState::default()
        };
        let (shapes, selections, _) = project_with_documents(
            &session,
            (Color::hex(0xff0000), Color::hex(0x00ff00)),
            docs,
            |_, _| None,
            |_, _, _, _, _, _| None,
            |_| None,
            |_, _| None,
            None,
        );
        assert_eq!(shapes.len(), 1);
        let card = shapes[0].todo.as_ref().expect("todo card");
        assert_eq!(card.title.as_ref(), "My Tasks");
        assert_eq!(card.tasks.len(), 2);
        assert!(card.tasks[0].completed);
        assert_eq!(card.editing_task_label, Some(first_id));
        assert_eq!(selections.len(), 1);
        assert!(selections[0].resizable);
        assert!(!selections[0].rotatable);
        assert!(todo_list_layout_for(&session, id, &todo).is_some());
    }

    #[test]
    fn scheduled_tasks_projects_resizable_not_rotatable_and_culled() {
        let mut session = Session::new(Vec2::new(1000.0, 800.0));
        let mut grid = ScheduledTasks::new();
        grid.set_title("Launch Plan");
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Scheduled Tasks".into(),
            object: NewObject::ScheduledTasks(grid.clone()),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add scheduled tasks failed");
        };
        session.select_only(id);
        let t1 = grid.tasks[0].id;
        let docs = DocumentViewState {
            editing_scheduled_task_name: Some((id, t1)),
            scheduled_view_menu_open: Some(id),
            ..DocumentViewState::default()
        };
        let (shapes, selections, _) = project_with_documents(
            &session,
            (Color::hex(0xff0000), Color::hex(0x00ff00)),
            docs,
            |_, _| None,
            |_, _, _, _, _, _| None,
            |_| None,
            |_, _| None,
            None,
        );
        assert_eq!(shapes.len(), 1);
        let card = shapes[0]
            .scheduled_tasks
            .as_ref()
            .expect("scheduled tasks card");
        assert_eq!(card.title.as_ref(), "Launch Plan");
        assert_eq!(card.tasks.len(), 2);
        assert_eq!(card.editing_task_name, Some(t1));
        assert!(card.view_menu_open);
        assert!(card.last_col <= card.columns_len);
        assert_eq!(selections.len(), 1);
        assert!(selections[0].resizable);
        assert!(!selections[0].rotatable);
        assert!(scheduled_tasks_layout_for(&session, id, &grid).is_some());
    }

    #[test]
    fn scheduled_tasks_zoom_collapse_and_offscreen_bar_culling() {
        let mut session = Session::new(Vec2::new(1200.0, 800.0));
        let mut grid = ScheduledTasks::new();
        grid.set_title("Optimized Roadmap");
        let task_id = grid.tasks[0].id;
        // Put two overlapping bars far right beyond the initial visible timeline width
        // and keep the default bar on screen so lane_count must reflect all bars while
        // off-screen bars are culled from the projected bar list.
        let step = grid.granularity.step_secs();
        let cols = grid.columns();
        let far_start = cols.last().expect("columns non-empty").start - step;
        let far_end = far_start + step;
        assert!(grid.add_bar(task_id, far_start, far_end).is_some());
        assert!(grid.add_bar(task_id, far_start, far_end).is_some());
        grid.scroll_x = 0.0;

        let OpResult::Done(_id) = session.exec(AddObject {
            name: "Scheduled Tasks".into(),
            object: NewObject::ScheduledTasks(grid.clone()),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add scheduled tasks failed");
        };

        let (shapes_normal, _, _) = project(
            &session,
            Color::hex(0xff0000),
            Color::hex(0x00ff00),
            None,
            |_, _| None,
        );
        let card_normal = shapes_normal[0]
            .scheduled_tasks
            .as_ref()
            .expect("scheduled tasks card");
        assert!(card_normal.tasks[0].lane_count >= 2);
        assert!(card_normal.tasks[0].bars.len() < grid.tasks[0].bars.len());

        // Zoom out below 0.3: card folds to a header chip and skips timeline work.
        session
            .context_mut()
            .viewport_mut()
            .zoom_at(Vec2::ZERO, 0.2);
        let (shapes_collapsed, _, _) = project(
            &session,
            Color::hex(0xff0000),
            Color::hex(0x00ff00),
            None,
            |_, _| None,
        );
        let card_collapsed = shapes_collapsed[0]
            .scheduled_tasks
            .as_ref()
            .expect("collapsed card");
        assert_eq!(card_collapsed.columns_len, 0);
        assert!(card_collapsed.tasks.is_empty());
        assert!(card_collapsed.tick_labels.is_empty());
        assert!(card_collapsed.context_groups.is_empty());
    }

    #[test]
    fn ascii_artboard_projection_and_layout() {
        let mut session = Session::new(Vec2::new(1280.0, 800.0));
        let mut board = AsciiArtboard::new();
        board.set_char(2, 3, '#');
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Ascii".into(),
            object: NewObject::AsciiArtboard(board.clone()),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add ascii artboard failed");
        };
        let (shapes, _, _) = project(
            &session,
            Color::hex(0xff0000),
            Color::hex(0x00ff00),
            None,
            |_, _| None,
        );
        assert_eq!(shapes.len(), 1);
        let card = shapes[0].ascii_artboard.as_ref().expect("ascii card");
        assert_eq!(card.grid_width, board.grid_width);
        assert_eq!(card.grid_height, board.grid_height);
        assert_eq!(card.cells[3 * board.grid_width + 2], '#');

        let layout = ascii_artboard_layout_for(&session, id, &board).expect("ascii layout");
        let cell_pt = point(
            layout.body_bounds.origin.x + layout.cell_width * 2.5,
            layout.body_bounds.origin.y + layout.cell_height * 3.5,
        );
        assert_eq!(layout.cell_at(cell_pt), Some((2, 3)));
    }

    #[test]
    fn comic_grid_projection_and_coordinate_round_trip() {
        let mut session = Session::new(Vec2::new(1280.0, 800.0));
        let mut grid = ComicGrid::with_size(400.0, 600.0);
        grid.apply_layout_preset(duckx_core::ComicLayoutPreset::Grid2x2);
        let transform = Transform2D {
            translation: Vec2::new(120.0, 80.0),
            rotation: 0.35,
            scale: Vec2::new(1.0, 1.0),
        };
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Comic Grid".into(),
            object: NewObject::ComicGrid(grid.clone()),
            transform,
            parent: None,
        }) else {
            panic!("add comic grid failed");
        };
        session.select_only(id);

        let first_leaf = grid.evaluate().leaves[0].node_id;
        let dummy_frame = Arc::new(gpui::RenderImage::new(vec![image::Frame::new(
            image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255])),
        )]));
        let (shapes, selections, _) = project_with_documents(
            &session,
            (Color::hex(0xff0000), Color::hex(0x00ff00)),
            DocumentViewState::default(),
            |_, _| None,
            |_, _, _, _, _, _| None,
            |_| None,
            |_obj_id, leaf_id| {
                (leaf_id == first_leaf).then(|| (dummy_frame.clone(), (10.0, 20.0, 190.0, 280.0)))
            },
            None,
        );
        assert_eq!(shapes.len(), 1);
        assert_eq!(selections.len(), 1);
        assert!(selections[0].resizable);
        assert!(!selections[0].rotatable);
        let projected = shapes[0].comic_grid.as_ref().expect("projected comic grid");
        assert_eq!(projected.panels.len(), 4);
        let first_img = projected.panels[0]
            .image
            .as_ref()
            .expect("first panel image");
        assert_eq!(first_img.bounds.size.width, px(180.0));
        assert_eq!(first_img.bounds.size.height, px(260.0));

        let viewport = session.context().viewport();
        let sample = Vec2::new(137.5, 245.0);
        let screen = comic_local_to_screen(&grid, transform, viewport, sample);
        let round_tripped = screen_to_comic_local(&grid, transform, viewport, screen);
        assert!((round_tripped.x - sample.x).abs() < 0.01);
        assert!((round_tripped.y - sample.y).abs() < 0.01);
    }

    #[test]
    fn path_geometry_cache_reuses_resolved_points_across_pan_and_translate() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(id) = session.exec(AddObject {
            name: "rounded".into(),
            object: NewObject::Path(VectorPath::rectangle(80.0, 40.0, 8.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add rect");
        };
        let mut cache = duckx_render::PathGeometryCache::new();
        let (shapes1, _, _) = project_with_documents(
            &session,
            (Color::hex(0xff0000), Color::hex(0x00ff00)),
            DocumentViewState::default(),
            |_, _| None,
            |_, _, _, _, _, _| None,
            |_| None,
            |_, _| None,
            Some(&mut cache),
        );
        assert_eq!(shapes1.len(), 1);
        assert_eq!(cache.build_count(), 1);

        session
            .context_mut()
            .viewport_mut()
            .pan_by_screen(Vec2::new(30.0, -20.0));
        assert!(session.invoke_translate(Vec2::new(400.0, 300.0)).is_done());
        session.select_only(id);
        assert!(session.modal_cancel().is_done());
        session.select_only(id);
        assert!(session.invoke_translate(Vec2::new(400.0, 300.0)).is_done());
        assert!(session.modal_update(Vec2::new(420.0, 310.0)).is_done());
        assert!(session.modal_confirm().is_done());

        let (shapes2, _, _) = project_with_documents(
            &session,
            (Color::hex(0xff0000), Color::hex(0x00ff00)),
            DocumentViewState::default(),
            |_, _| None,
            |_, _, _, _, _, _| None,
            |_| None,
            |_, _| None,
            Some(&mut cache),
        );
        assert_eq!(shapes2.len(), 1);
        assert_eq!(cache.build_count(), 1);
    }

    #[test]
    fn projected_concave_path_and_svg_click_through_empty_areas() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(back_id) = session.exec(AddObject {
            name: "back".into(),
            object: NewObject::Path(VectorPath::rectangle(200.0, 200.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add back");
        };

        // Concave C-polygon in front of back_id
        let concave = VectorPath::try_new(
            vec![
                duckx_core::PathPoint::corner(Vec2::new(10.0, 10.0)),
                duckx_core::PathPoint::corner(Vec2::new(190.0, 10.0)),
                duckx_core::PathPoint::corner(Vec2::new(80.0, 100.0)),
                duckx_core::PathPoint::corner(Vec2::new(190.0, 190.0)),
                duckx_core::PathPoint::corner(Vec2::new(10.0, 190.0)),
            ],
            true,
        )
        .unwrap();
        let OpResult::Done(concave_id) = session.exec(AddObject {
            name: "concave".into(),
            object: NewObject::Path(concave),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add concave");
        };

        // SVG covering [250..350, 0..100] with solid left half [0..50] and transparent right half.
        let OpResult::Done(svg_back_id) = session.exec(AddObject {
            name: "svg-back".into(),
            object: NewObject::Path(VectorPath::rectangle(120.0, 120.0, 0.0)),
            transform: Transform2D {
                translation: Vec2::new(240.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add svg back");
        };
        let svg_bytes = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><rect x="0" y="0" width="40" height="100" fill="#ff0000"/></svg>"##;
        let OpResult::Done(svg_id) = session.exec(AddObject {
            name: "half-svg".into(),
            object: NewObject::Svg {
                width: 100.0,
                height: 100.0,
                bytes: svg_bytes.to_vec(),
                color: Rgba::BLACK,
                preserve_colors: true,
            },
            transform: Transform2D {
                translation: Vec2::new(250.0, 10.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add svg");
        };

        let dummy_tex = Arc::new(gpui::RenderImage::new(vec![image::Frame::new(
            image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255])),
        )]));
        let (shapes, _, _) = project_with_documents(
            &session,
            (Color::hex(0xff0000), Color::hex(0x00ff00)),
            DocumentViewState::default(),
            |_, _| None,
            |asset, w, h, rot, preserve, color| {
                let bytes = session.document().asset_bytes(asset)?;
                let tree = duckx_render::parse_svg_tree(&bytes).ok()?;
                let tint = (!preserve).then(|| crate::custom_svg::rgba_to_u8(color));
                let (rw, rh, bgra) =
                    duckx_render::rasterize_svg_bgra(&tree, w, h, rot, tint, 256)?;
                let mask = CanvasHitMask::from_bgra_alpha(rw, rh, &bgra, 256, 8);
                Some((Arc::clone(&dummy_tex), mask))
            },
            |_| None,
            |_, _| None,
            None,
        );

        let viewport = session.context().viewport();
        let to_screen = |x: f32, y: f32| viewport.world_to_screen(Vec2::new(x, y));

        let p_solid_poly = to_screen(40.0, 100.0);
        assert_eq!(
            gpui_duckx::hit_test_shapes(p_solid_poly.x, p_solid_poly.y, &shapes).as_deref(),
            Some(object_key(concave_id.index(), concave_id.generation()).as_str())
        );

        let p_cutout_poly = to_screen(150.0, 100.0);
        assert_eq!(
            gpui_duckx::hit_test_shapes(p_cutout_poly.x, p_cutout_poly.y, &shapes).as_deref(),
            Some(object_key(back_id.index(), back_id.generation()).as_str())
        );

        let p_solid_svg = to_screen(270.0, 60.0);
        assert_eq!(
            gpui_duckx::hit_test_shapes(p_solid_svg.x, p_solid_svg.y, &shapes).as_deref(),
            Some(object_key(svg_id.index(), svg_id.generation()).as_str())
        );

        let p_empty_svg = to_screen(330.0, 60.0);
        assert_eq!(
            gpui_duckx::hit_test_shapes(p_empty_svg.x, p_empty_svg.y, &shapes).as_deref(),
            Some(object_key(svg_back_id.index(), svg_back_id.generation()).as_str())
        );
    }
}
