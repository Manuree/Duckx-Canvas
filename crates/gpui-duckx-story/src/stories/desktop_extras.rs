//! Dedicated stories for `gpui-duckx-desktop` components:
//! `UpdateModal`, `ProcessManager`, and `Canvas*` card view models on `CanvasStage`.

use std::sync::Arc;

use gpui::{AnyElement, Context, ParentElement, Styled, div, point, px, size};
use gpui_duckx::{
    Button, CanvasAsciiArtboard, CanvasColorPalette, CanvasComicGrid, CanvasComicPanel,
    CanvasCopyFiles, CanvasCopyFilesPreviewEntry, CanvasCopyFilesStatus,
    CanvasCopyFilesSummaryStatus, CanvasDocument, CanvasDocumentKind, CanvasGrid,
    CanvasPaletteSwatch, CanvasScheduledBar, CanvasScheduledContextGroup, CanvasScheduledTask,
    CanvasScheduledTasks, CanvasScheduledTickLabel, CanvasShape, CanvasStage, CanvasTodoList,
    CanvasTodoTask, Color, Column, Density, Frame, FrameTier, MONO_FONT_FAMILY, ProcessItem,
    ProcessManager, ProcessStatus, Row, SegmentedControl, SegmentedOption, SurfaceKind, Text,
    Theme, UpdateModal, UpdateModalPhase, to_hsla,
};

use crate::state::StoryId;
use crate::stories::{bind, bind0, component_header_card, section_card, section_card_controls};
use crate::story_shell::StoryApp;

pub fn render_update_modal(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();

    let phase_options = vec![
        SegmentedOption::new("Available"),
        SegmentedOption::new("Downloading"),
        SegmentedOption::new("Installing"),
        SegmentedOption::new("Restart"),
        SegmentedOption::new("Manual"),
        SegmentedOption::new("Error"),
    ];

    let phase_bar = SegmentedControl::new(
        "update-modal-phase-sel",
        phase_options,
        app.state.update_modal_phase_ix.min(5),
    )
    .on_select(bind(cx, |this, ix: usize, _, cx| {
        this.state.update_modal_phase_ix = ix;
        cx.notify();
    }))
    .theme(theme.clone())
    .density(density);

    let phase = match app.state.update_modal_phase_ix {
        1 => UpdateModalPhase::Downloading {
            progress: Some(0.62),
            detail: Some("18.4 MB / 29.7 MB".into()),
        },
        2 => UpdateModalPhase::Installing,
        3 => UpdateModalPhase::RestartRequired,
        4 => UpdateModalPhase::Manual {
            reason: "Auto-install is unavailable for portable builds.".into(),
        },
        5 => UpdateModalPhase::Error("Signature verification failed (SHA-256 mismatch).".into()),
        _ => UpdateModalPhase::Available,
    };

    let notes = "\
## What's New in 0.4.0\n\
- **Node System:** Frame-based width resizing and `Ctrl`-scaled content.\n\
- **Theme Contrast:** WCAG AA tuned text & status colors across all presets.\n\
- **Canvas Cards:** Dedicated Storybook showcase for Code, Markdown, Todo, Timeline, ASCII, and Comic grids.\n\n\
### Bug Fixes\n\
- Preserved nested corner radii in Compact & Touch densities.\n\
- Added indeterminate progress animation for un-sized downloads.\n\n\
## Download\n\
| Platform | File |\n\
| --- | --- |\n\
| Windows (x64) | `duckx-canvas-windows-x64.zip` |\n\
| macOS | Coming soon, awaiting development |\n\
| Linux | Coming soon, awaiting development |\n\n\
**Full changelog:** https://github.com/Manuree/Duckx-Canvas/compare/v0.3.2...v0.4.0\
";

    let modal = UpdateModal::new("0.3.2", "0.4.0", notes)
        .published("2026-12-01")
        .phase(phase)
        .anim(0.35)
        .backdrop(false)
        .notes_height(px(170.0))
        .on_update(bind0(cx, |this, _, cx| {
            this.state.update_modal_phase_ix = (this.state.update_modal_phase_ix + 1) % 6;
            cx.notify();
        }))
        .on_cancel(bind0(cx, |this, _, cx| {
            this.state.update_modal_phase_ix = 0;
            cx.notify();
        }))
        .theme(theme.clone())
        .density(density);

    let stage = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .align_center()
        .theme(theme.clone())
        .density(density)
        .child(modal);

    vec![
        component_header_card(StoryId::UpdateModal, app, cx),
        section_card_controls(
            "Lifecycle Phase",
            "Switch between all 6 UpdateModalPhase states",
            theme,
            density,
            phase_bar,
        ),
        section_card(
            "Inline Modal Preview (.backdrop(false))",
            "Large Floating Frame with markdown release notes, progress bar, and contextual primary action",
            theme,
            density,
            stage,
        ),
    ]
}

pub fn render_process_manager(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();

    let mut items = vec![
        ProcessItem::new("export-png", "Exporting Artboard PNG")
            .icon("photo")
            .detail("1920 × 1080 · 2× HiDPI")
            .progress(Some(0.68))
            .status(ProcessStatus::Running)
            .cancellable(true),
        ProcessItem::new("scan-sync", "Scanning Copy Files pairs")
            .icon("folder-sync")
            .detail("Comparing workspace snapshots…")
            .status(ProcessStatus::Running)
            .cancellable(true),
    ];

    if app.state.process_show_completed {
        items.push(
            ProcessItem::new("font-cache", "Indexed local fonts")
                .icon("typography")
                .detail("412 families cached")
                .status(ProcessStatus::Completed),
        );
        items.push(
            ProcessItem::new("node-eval", "Upscale Node #4")
                .icon("alert-triangle")
                .detail("Python plugin worker error: RuntimeError: operator torchvision::nms does not exist")
                .status(ProcessStatus::Failed),
        );
    }

    let controls = Row::new()
        .wrap()
        .gap_medium()
        .theme(theme.clone())
        .child(
            Button::new(if app.state.process_expanded {
                "Collapse Panel"
            } else {
                "Expand Panel"
            })
            .id("pm-story-toggle")
            .icon("layout-bottombar-collapse")
            .on_click(bind0(cx, |this, _, cx| {
                this.state.process_expanded = !this.state.process_expanded;
                cx.notify();
            }))
            .theme(theme.clone())
            .density(density),
        )
        .child(
            Button::new(if app.state.process_show_completed {
                "Hide Finished"
            } else {
                "Show Finished"
            })
            .id("pm-story-finished")
            .icon("list-check")
            .on_click(bind0(cx, |this, _, cx| {
                this.state.process_show_completed = !this.state.process_show_completed;
                cx.notify();
            }))
            .theme(theme.clone())
            .density(density),
        );

    let pm = ProcessManager::new(items)
        .expanded(app.state.process_expanded)
        .phase(0.38)
        .on_toggle(bind0(cx, |this, _, cx| {
            this.state.process_expanded = !this.state.process_expanded;
            cx.notify();
        }))
        .on_clear_finished(bind0(cx, |this, _, cx| {
            this.state.process_show_completed = false;
            cx.notify();
        }))
        .theme(theme.clone())
        .density(density);

    let stage = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(div().w_full().flex().justify_end().child(pm));

    vec![
        component_header_card(StoryId::ProcessManager, app, cx),
        section_card_controls(
            "Controls",
            "Toggle expanded panel vs bottom-right status pill, or finished history items",
            theme,
            density,
            controls,
        ),
        section_card(
            "Floating Panel & Status Pill",
            "ProcessManager shows indeterminate & determinate ProgressBars with per-task copy log, cancel, and dismiss actions",
            theme,
            density,
            stage,
        ),
    ]
}

fn blank_shape(id: &'static str, x: f32, y: f32, w: f32, h: f32) -> CanvasShape {
    CanvasShape {
        id: id.into(),
        origin: point(px(x), px(y)),
        size: size(px(w), px(h)),
        rotation_degrees: 0.0,
        corner_radius: px(10.0),
        fill: Color::TRANSPARENT,
        stroke: Color::TRANSPARENT,
        stroke_width: px(0.0),
        stroke_dashed: false,
        dash_length: px(0.0),
        dash_gap: px(0.0),
        image: None,
        image_frame_index: 0,
        image_edge_pad: 0,
        color_palette: None,
        opacity: 1.0,
        loading: None,
        label: None,
        outline: None,
        strokes: Vec::new(),
        line: None,
        hit_mask: None,
        document: None,
        todo: None,
        scheduled_tasks: None,
        copy_files: None,
        ascii_artboard: None,
        comic_grid: None,
        shadow: true,
        flow: None,
        clip_masks: Vec::new(),
    }
}

const CARD_STAGE_PAD: f32 = 16.0;

#[allow(clippy::too_many_arguments)]
fn canvas_card_tile(
    id: &'static str,
    title: &'static str,
    source_file: &'static str,
    card_w: f32,
    card_h: f32,
    shape: CanvasShape,
    scrollable_x: bool,
    theme: &Theme,
    density: Density,
) -> Frame {
    let stage_w = card_w + CARD_STAGE_PAD * 2.0;
    let stage_h = card_h + CARD_STAGE_PAD * 2.0;

    let stage_box = div()
        .w(px(stage_w))
        .h(px(stage_h))
        .flex_shrink_0()
        .rounded(px(theme.frame.radius(FrameTier::Small)))
        .border_1()
        .border_color(to_hsla(theme.border))
        .overflow_hidden()
        .child(
            CanvasStage::new(vec![shape])
                .grid(Some(CanvasGrid::new(px(20.0), point(px(0.0), px(0.0)))))
                .theme(theme.clone())
                .density(density),
        );

    let header = Row::new()
        .fill()
        .justify_between()
        .align_center(true)
        .gap_medium()
        .theme(theme.clone())
        .child(
            Text::new(title)
                .sm()
                .semibold()
                .primary()
                .theme(theme.clone()),
        )
        .child(Text::new(source_file).xs().mono().muted().theme(theme.clone()));

    let mut tile = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .theme(theme.clone())
        .density(density)
        .child(header);

    if scrollable_x {
        tile = tile.fill_width().child(
            Frame::small()
                .transparent()
                .fill_width()
                .scroll_x(id)
                .theme(theme.clone())
                .density(density)
                .child(stage_box),
        );
    } else {
        tile = tile.child(stage_box);
    }

    tile
}

fn contrasting_swatch_text(bg: Color) -> Color {
    let dark = Color::hex(0x111111);
    if Color::contrast_ratio(Color::WHITE, bg) >= Color::contrast_ratio(dark, bg) {
        Color::WHITE
    } else {
        dark
    }
}

pub fn render_canvas_cards(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let pad = CARD_STAGE_PAD;

    // ── Section 1: Documents ───────────────────────────────────────────────
    let code_doc = CanvasDocument {
        filename: "main.rs".into(),
        content: concat!(
            "fn main() {\n",
            "    let name = \"Duckx Canvas\";\n",
            "    let version = \"0.4.0\";\n",
            "    println!(\"{name} v{version}\");\n",
            "}"
        )
        .into(),
        font_family: MONO_FONT_FAMILY.into(),
        font_size: px(12.0),
        line_height: px(19.0),
        padding: px(12.0),
        header_bg: theme.field.bg,
        header_border: theme.border,
        text_color: theme.text.primary,
        icon_color: theme.text.secondary,
        hover_bg: theme.button.hover_bg,
        theme_toggle_icon: if theme.appearance.is_dark() {
            "sun"
        } else {
            "moon"
        }
        .into(),
        zoom: 1.0,
        editing_body: false,
        editing_filename: false,
        kind: CanvasDocumentKind::Code {
            language: "rust".into(),
            dark_highlight: theme.appearance.is_dark(),
            scroll_line: 0,
        },
    };
    let mut code_shape = blank_shape("card-code", pad, pad, 340.0, 180.0);
    code_shape.fill = theme.panel.bg;
    code_shape.stroke = theme.border;
    code_shape.stroke_width = px(1.0);
    code_shape.document = Some(code_doc);

    let md_doc = CanvasDocument {
        filename: "README.md".into(),
        content: "# Canvas Notes\n- Nested Curves\n- **Tabler Icons**\n- `gpui-duckx`".into(),
        font_family: MONO_FONT_FAMILY.into(),
        font_size: px(12.0),
        line_height: px(19.0),
        padding: px(12.0),
        header_bg: theme.field.bg,
        header_border: theme.border,
        text_color: theme.text.primary,
        icon_color: theme.text.secondary,
        hover_bg: theme.button.hover_bg,
        theme_toggle_icon: "eye".into(),
        zoom: 1.0,
        editing_body: false,
        editing_filename: false,
        kind: CanvasDocumentKind::Markdown {
            preview: true,
            scroll_line: 0,
            scroll_offset: 0.0,
            muted_color: theme.text.muted,
            accent_color: theme.accent,
            code_block_bg: theme.field.bg,
        },
    };
    let mut md_shape = blank_shape("card-md", pad, pad, 340.0, 180.0);
    md_shape.fill = theme.panel.bg;
    md_shape.stroke = theme.border;
    md_shape.stroke_width = px(1.0);
    md_shape.document = Some(md_doc);

    let documents_row = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(canvas_card_tile(
            "stage-code",
            "Code Block (main.rs)",
            "canvas_document.rs",
            340.0,
            180.0,
            code_shape,
            false,
            theme,
            density,
        ))
        .child(canvas_card_tile(
            "stage-md",
            "Markdown (README.md)",
            "canvas_document.rs",
            340.0,
            180.0,
            md_shape,
            false,
            theme,
            density,
        ));

    // ── Section 2: Planning & Sync ─────────────────────────────────────────
    let scheduled_card = CanvasScheduledTasks {
        title: "Sprint Timeline".into(),
        granularity_label: "Week".into(),
        view_menu_open: false,
        tasks: vec![
            CanvasScheduledTask {
                id: 1,
                name: "Theme Sync".into(),
                color: theme.accent,
                lane_count: 1,
                bars: vec![CanvasScheduledBar {
                    id: 10,
                    name: "Contrast Pass".into(),
                    lane: 0,
                    left_local: 20.0,
                    width_local: 150.0,
                }],
            },
            CanvasScheduledTask {
                id: 2,
                name: "Storybook".into(),
                color: theme.status.info,
                lane_count: 1,
                bars: vec![CanvasScheduledBar {
                    id: 20,
                    name: "Canvas Cards".into(),
                    lane: 0,
                    left_local: 140.0,
                    width_local: 168.0,
                }],
            },
            CanvasScheduledTask {
                id: 3,
                name: "Release QA".into(),
                color: theme.status.success,
                lane_count: 1,
                bars: vec![CanvasScheduledBar {
                    id: 30,
                    name: "Nested Curves".into(),
                    lane: 0,
                    left_local: 260.0,
                    width_local: 156.0,
                }],
            },
        ],
        zoom: 1.0,
        scroll_x: 0.0,
        col_width_local: 76.0,
        columns_len: 7,
        content_width_local: 532.0,
        first_col: 0,
        last_col: 7,
        has_context_tier: true,
        context_groups: vec![CanvasScheduledContextGroup {
            label: "Dec 2026".into(),
            left_local: 0.0,
            width_local: 532.0,
        }],
        tick_labels: ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
            .into_iter()
            .enumerate()
            .map(|(i, label)| CanvasScheduledTickLabel {
                label: label.into(),
                left_local: i as f32 * 76.0,
                width_local: 76.0,
            })
            .collect(),
        now_x_local: Some(114.0),
        now_label: "Now".into(),
        header_height: 40.0,
        axis_header_height: 44.0,
        footer_height: 24.0,
        row_height: 36.0,
        label_col_width: 140.0,
        scrollbar_height: 8.0,
        title_font_size: 14.0,
        small_font_size: 11.0,
        editing_title: false,
        editing_task_name: None,
        editing_bar_name: None,
    };
    let mut sched_shape = blank_shape("card-sched", pad, pad, 620.0, 220.0);
    sched_shape.fill = theme.panel.bg;
    sched_shape.stroke = theme.border;
    sched_shape.stroke_width = px(1.0);
    sched_shape.scheduled_tasks = Some(scheduled_card);

    let todo_card = CanvasTodoList {
        title: "Release Checklist".into(),
        tasks: vec![
            CanvasTodoTask {
                id: 1,
                label: "Verify WCAG AA contrast".into(),
                detail: "All 4 presets tested".into(),
                completed: true,
                expanded: false,
            },
            CanvasTodoTask {
                id: 2,
                label: "Audit ObjectBar compactness".into(),
                detail: "Icon + tooltip numbers across all bars".into(),
                completed: false,
                expanded: true,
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
        task_detail_height: 48.0,
        editing_title: false,
        editing_task_label: None,
        editing_task_detail: None,
        dragging_task_id: None,
    };
    let mut todo_shape = blank_shape("card-todo", pad, pad, 340.0, 226.0);
    todo_shape.fill = theme.panel.bg;
    todo_shape.stroke = theme.border;
    todo_shape.stroke_width = px(1.0);
    todo_shape.todo = Some(todo_card);

    let copy_files_card = CanvasCopyFiles {
        label: "Backup Sync".into(),
        from_summary_status: Some(CanvasCopyFilesSummaryStatus::New),
        status_filter: None,
        status_counts: (2, 2, 1),
        has_any_selected: true,
        scanning: false,
        editing_label: false,
        zoom: 1.0,
        scroll_y: 0.0,
        entries: Arc::new(vec![
            CanvasCopyFilesPreviewEntry {
                path: "crates".into(),
                name: "crates".into(),
                depth: 0,
                is_dir: true,
                expanded: true,
                status: CanvasCopyFilesStatus::Modified,
            },
            CanvasCopyFilesPreviewEntry {
                path: "crates/lib.rs".into(),
                name: "lib.rs".into(),
                depth: 1,
                is_dir: false,
                expanded: false,
                status: CanvasCopyFilesStatus::NewInFrom,
            },
            CanvasCopyFilesPreviewEntry {
                path: "crates/theme.rs".into(),
                name: "theme.rs".into(),
                depth: 1,
                is_dir: false,
                expanded: false,
                status: CanvasCopyFilesStatus::Modified,
            },
            CanvasCopyFilesPreviewEntry {
                path: "assets".into(),
                name: "assets".into(),
                depth: 0,
                is_dir: true,
                expanded: true,
                status: CanvasCopyFilesStatus::Older,
            },
            CanvasCopyFilesPreviewEntry {
                path: "assets/light.json".into(),
                name: "light.json".into(),
                depth: 1,
                is_dir: false,
                expanded: false,
                status: CanvasCopyFilesStatus::Older,
            },
        ]),
        header_height: 36.0,
        row_height: 22.0,
        row_gap: 4.0,
        body_padding: 8.0,
        filter_row_height: 24.0,
        filter_row_gap: 6.0,
        scrollbar_width: 6.0,
        scrollbar_gap: 4.0,
        open_button_size: 22.0,
        label_font_size: 13.0,
        section_font_size: 11.0,
        icon_size: 14.0,
        corner_radius: 10.0,
    };
    let mut copy_shape = blank_shape("card-copy", pad, pad, 280.0, 226.0);
    copy_shape.copy_files = Some(copy_files_card);

    let planning_body = Column::new()
        .fill()
        .gap_large()
        .theme(theme.clone())
        .child(canvas_card_tile(
            "stage-scheduled-tasks",
            "Scheduled Tasks (Sprint Timeline)",
            "canvas_scheduled_tasks.rs",
            620.0,
            220.0,
            sched_shape,
            true,
            theme,
            density,
        ))
        .child(
            Row::new()
                .wrap()
                .gap_large()
                .theme(theme.clone())
                .child(canvas_card_tile(
                    "stage-todo",
                    "Todo List (Release Checklist)",
                    "canvas_todo.rs",
                    340.0,
                    226.0,
                    todo_shape,
                    false,
                    theme,
                    density,
                ))
                .child(canvas_card_tile(
                    "stage-copy-files",
                    "Copy Files (Backup Sync)",
                    "canvas_copy_files.rs",
                    280.0,
                    226.0,
                    copy_shape,
                    false,
                    theme,
                    density,
                )),
        );

    // ── Section 3: Creative & Visual ───────────────────────────────────────
    let ascii_w = 18;
    let ascii_h = 7;
    let mut ascii_cells = vec![' '; ascii_w * ascii_h];
    for (r, line) in [
        "+----------------+",
        "|  DUCKX CANVAS  |",
        "|  [==]    (oo)  |",
        "|   /\\      --   |",
        "|   Grid Ready   |",
        "|                |",
        "+----------------+",
    ]
    .iter()
    .enumerate()
    {
        for (c, ch) in line.chars().enumerate() {
            ascii_cells[r * ascii_w + c] = ch;
        }
    }
    let ascii_card = CanvasAsciiArtboard {
        title: "Wireframe.asc".into(),
        grid_width: ascii_w,
        grid_height: ascii_h,
        cell_width: 11.0,
        cell_height: 18.0,
        cells: Arc::new(ascii_cells),
        font_size: 13.0,
        header_height: 28.0,
        border_width: 1.0,
        corner_radius: 10.0,
        bg: theme.panel.bg,
        border: theme.border,
        header_bg: theme.field.bg,
        text_color: theme.text.primary,
        muted_color: theme.text.muted,
        grid_color: theme.canvas.grid,
        show_grid: true,
        zoom: 1.0,
        is_selected: false,
        edit_mode: false,
        pan_cursor: false,
        hover_cell: Some((3, 1)),
        selection: None,
        text_cursor: None,
        editing_title: false,
        selected_layer_bounds: None,
        selected_layer_locked: false,
    };
    let mut ascii_shape = blank_shape("card-ascii", pad, pad, 210.0, 170.0);
    ascii_shape.ascii_artboard = Some(ascii_card);

    // Note: CanvasComicPanel::vertices are stage-local, so offset every vertex by +(pad, pad).
    let comic_pt = |x: f32, y: f32| point(px(pad + x), px(pad + y));
    let comic_card = CanvasComicGrid {
        panels: vec![
            CanvasComicPanel {
                vertices: vec![
                    comic_pt(0.0, 0.0),
                    comic_pt(126.0, 0.0),
                    comic_pt(110.0, 92.0),
                    comic_pt(0.0, 92.0),
                ],
                corner_radius: px(8.0),
                fill: Some(theme.panel.bg),
                image: None,
                broken: false,
            },
            CanvasComicPanel {
                vertices: vec![
                    comic_pt(134.0, 0.0),
                    comic_pt(240.0, 0.0),
                    comic_pt(240.0, 92.0),
                    comic_pt(118.0, 92.0),
                ],
                corner_radius: px(8.0),
                fill: Some(theme.panel.bg.mix(theme.accent, 0.10)),
                image: None,
                broken: false,
            },
            CanvasComicPanel {
                vertices: vec![
                    comic_pt(0.0, 100.0),
                    comic_pt(240.0, 100.0),
                    comic_pt(240.0, 170.0),
                    comic_pt(0.0, 170.0),
                ],
                corner_radius: px(8.0),
                fill: Some(theme.panel.bg.mix(theme.status.info, 0.10)),
                image: None,
                broken: false,
            },
        ],
        fill: theme.field.bg,
        stroke: theme.border,
        border_width: px(2.0),
    };
    let mut comic_shape = blank_shape("card-comic", pad, pad, 240.0, 170.0);
    comic_shape.comic_grid = Some(comic_card);
    comic_shape.shadow = false;

    let swatch_defs = [
        (1u64, "Accent", theme.accent),
        (2u64, "Info", theme.status.info),
        (3u64, "Success", theme.status.success),
        (4u64, "Warning", theme.status.warning),
    ];
    let palette_card = CanvasColorPalette {
        title: "Theme Swatches".into(),
        swatches: swatch_defs
            .into_iter()
            .map(|(id, name, color)| CanvasPaletteSwatch {
                id,
                name: name.into(),
                hex: color.to_hex().into(),
                color,
                text_color: contrasting_swatch_text(color),
            })
            .collect(),
        zoom: 1.0,
        padding: 10.0,
        swatch_gap: 6.0,
        swatch_width: 60.0,
        swatch_height: 114.0,
        header_height: 30.0,
        swatch_corner_radius: 6.0,
        title_font_size: 13.0,
        label_font_size: 10.0,
        hovered_swatch_id: None,
        hovered_swatch_label_id: None,
        copied_swatch_id: None,
        editing_title: false,
        editing_swatch_name: None,
        selected: false,
        hovered_add_button: false,
        reorder_mode: false,
        dragging_swatch_id: None,
    };
    let mut palette_shape = blank_shape("card-palette", pad, pad, 280.0, 170.0);
    palette_shape.color_palette = Some(palette_card);

    let creative_row = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(canvas_card_tile(
            "stage-ascii",
            "ASCII Artboard (Wireframe.asc)",
            "canvas_ascii.rs",
            210.0,
            170.0,
            ascii_shape,
            false,
            theme,
            density,
        ))
        .child(canvas_card_tile(
            "stage-comic",
            "Comic Grid (3-Panel Layout)",
            "canvas_comic.rs",
            240.0,
            170.0,
            comic_shape,
            false,
            theme,
            density,
        ))
        .child(canvas_card_tile(
            "stage-palette",
            "Color Palette (Theme Swatches)",
            "canvas_color_palette.rs",
            280.0,
            170.0,
            palette_shape,
            false,
            theme,
            density,
        ));

    vec![
        component_header_card(StoryId::CanvasCards, app, cx),
        section_card(
            "Documents",
            "CanvasDocument · CodeBlock & Markdown preview",
            theme,
            density,
            documents_row,
        ),
        section_card(
            "Planning & Sync",
            "Scheduled Tasks timeline, Todo List, and Copy Files tree",
            theme,
            density,
            planning_body,
        ),
        section_card(
            "Creative & Visual",
            "ASCII Artboard, Comic Grid polygons, and Color Palette swatches",
            theme,
            density,
            creative_row,
        ),
    ]
}
