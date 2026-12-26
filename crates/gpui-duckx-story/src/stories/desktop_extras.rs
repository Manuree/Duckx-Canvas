//! Dedicated stories for `gpui-duckx-desktop` components:
//! `UpdateModal`, `ProcessManager`, and `Canvas*` card view models on `CanvasStage`.

use std::sync::Arc;

use gpui::{AnyElement, Context, ParentElement, Styled, div, point, px, size};
use gpui_duckx::{
    Button, CanvasAsciiArtboard, CanvasComicGrid, CanvasComicPanel, CanvasCopyFiles,
    CanvasCopyFilesPreviewEntry, CanvasCopyFilesStatus, CanvasCopyFilesSummaryStatus,
    CanvasDocument, CanvasDocumentKind, CanvasScheduledBar, CanvasScheduledContextGroup,
    CanvasScheduledTask, CanvasScheduledTasks, CanvasScheduledTickLabel, CanvasShape, CanvasStage,
    CanvasTodoList, CanvasTodoTask, Color, Column, Frame, MONO_FONT_FAMILY, ProcessItem,
    ProcessManager, ProcessStatus, Row, SegmentedControl, SegmentedOption, SurfaceKind, Text,
    UpdateModal, UpdateModalPhase,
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

pub fn render_canvas_cards(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();

    let code_doc = CanvasDocument {
        filename: "main.rs".into(),
        content: "fn main() {\n    let msg = \"Duckx Canvas\";\n    println!(\"{msg}\");\n}".into(),
        font_family: MONO_FONT_FAMILY.into(),
        font_size: px(12.0),
        line_height: px(18.0),
        padding: px(10.0),
        header_bg: theme.field.bg,
        header_border: theme.border,
        text_color: theme.text.primary,
        icon_color: theme.text.secondary,
        hover_bg: theme.button.hover_bg,
        theme_toggle_icon: "sun".into(),
        zoom: 1.0,
        editing_body: false,
        editing_filename: false,
        kind: CanvasDocumentKind::Code {
            language: "rust".into(),
            dark_highlight: theme.appearance.is_dark(),
            scroll_line: 0,
        },
    };

    let md_doc = CanvasDocument {
        filename: "README.md".into(),
        content: "# Canvas Notes\n- Nested Curves\n- **Tabler Icons**\n- `gpui-duckx`".into(),
        font_family: MONO_FONT_FAMILY.into(),
        font_size: px(12.0),
        line_height: px(18.0),
        padding: px(10.0),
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
                detail: "Icon + tooltip numbers".into(),
                completed: false,
                expanded: true,
            },
        ],
        zoom: 1.0,
        padding: 10.0,
        row_gap: 6.0,
        header_height: 32.0,
        footer_height: 28.0,
        task_corner_radius: 6.0,
        font_size: 12.0,
        line_height: 16.0,
        task_collapsed_height: 28.0,
        task_detail_height: 32.0,
        editing_title: false,
        editing_task_label: None,
        editing_task_detail: None,
        dragging_task_id: None,
    };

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
                    left_local: 12.0,
                    width_local: 96.0,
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
                    left_local: 84.0,
                    width_local: 112.0,
                }],
            },
        ],
        zoom: 1.0,
        scroll_x: 0.0,
        col_width_local: 44.0,
        columns_len: 5,
        content_width_local: 220.0,
        first_col: 0,
        last_col: 4,
        has_context_tier: true,
        context_groups: vec![CanvasScheduledContextGroup {
            label: "Dec 2026".into(),
            left_local: 0.0,
            width_local: 220.0,
        }],
        tick_labels: vec![
            CanvasScheduledTickLabel {
                label: "Mon".into(),
                left_local: 0.0,
                width_local: 44.0,
            },
            CanvasScheduledTickLabel {
                label: "Tue".into(),
                left_local: 44.0,
                width_local: 44.0,
            },
            CanvasScheduledTickLabel {
                label: "Wed".into(),
                left_local: 88.0,
                width_local: 44.0,
            },
            CanvasScheduledTickLabel {
                label: "Thu".into(),
                left_local: 132.0,
                width_local: 44.0,
            },
        ],
        now_x_local: Some(74.0),
        now_label: "Now".into(),
        header_height: 32.0,
        axis_header_height: 28.0,
        footer_height: 24.0,
        row_height: 34.0,
        label_col_width: 96.0,
        scrollbar_height: 6.0,
        title_font_size: 12.0,
        small_font_size: 10.0,
        editing_title: false,
        editing_task_name: None,
        editing_bar_name: None,
    };

    let copy_files_card = CanvasCopyFiles {
        label: "Backup Sync".into(),
        from_summary_status: Some(CanvasCopyFilesSummaryStatus::New),
        status_filter: None,
        status_counts: (2, 1, 0),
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
        ]),
        header_height: 32.0,
        row_height: 22.0,
        row_gap: 4.0,
        body_padding: 8.0,
        filter_row_height: 24.0,
        filter_row_gap: 6.0,
        scrollbar_width: 6.0,
        scrollbar_gap: 4.0,
        open_button_size: 22.0,
        label_font_size: 12.0,
        section_font_size: 10.0,
        icon_size: 14.0,
        corner_radius: 10.0,
    };

    let ascii_w = 16;
    let ascii_h = 6;
    let mut ascii_cells = vec![' '; ascii_w * ascii_h];
    for (r, line) in [
        "+--------------+",
        "| DUCKX CANVAS |",
        "|  [==]  (oo)  |",
        "|   /\\    --   |",
        "|              |",
        "+--------------+",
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
        corner_radius: 8.0,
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
    };

    let comic_card = CanvasComicGrid {
        panels: vec![
            CanvasComicPanel {
                vertices: vec![
                    point(px(0.0), px(0.0)),
                    point(px(110.0), px(0.0)),
                    point(px(96.0), px(140.0)),
                    point(px(0.0), px(140.0)),
                ],
                corner_radius: px(8.0),
                fill: None,
                image: None,
                broken: false,
            },
            CanvasComicPanel {
                vertices: vec![
                    point(px(120.0), px(0.0)),
                    point(px(230.0), px(0.0)),
                    point(px(230.0), px(140.0)),
                    point(px(106.0), px(140.0)),
                ],
                corner_radius: px(8.0),
                fill: None,
                image: None,
                broken: false,
            },
        ],
        fill: theme.field.bg,
        stroke: theme.border,
        border_width: px(2.0),
    };

    let mut code_shape = blank_shape("card-code", 16.0, 16.0, 240.0, 150.0);
    code_shape.fill = theme.panel.bg;
    code_shape.stroke = theme.border;
    code_shape.stroke_width = px(1.0);
    code_shape.document = Some(code_doc);

    let mut md_shape = blank_shape("card-md", 272.0, 16.0, 240.0, 150.0);
    md_shape.fill = theme.panel.bg;
    md_shape.stroke = theme.border;
    md_shape.stroke_width = px(1.0);
    md_shape.document = Some(md_doc);

    let mut todo_shape = blank_shape("card-todo", 528.0, 16.0, 240.0, 150.0);
    todo_shape.fill = theme.panel.bg;
    todo_shape.stroke = theme.border;
    todo_shape.stroke_width = px(1.0);
    todo_shape.todo = Some(todo_card);

    let mut sched_shape = blank_shape("card-sched", 16.0, 184.0, 280.0, 156.0);
    sched_shape.fill = theme.panel.bg;
    sched_shape.stroke = theme.border;
    sched_shape.stroke_width = px(1.0);
    sched_shape.scheduled_tasks = Some(scheduled_card);

    let mut copy_shape = blank_shape("card-copy", 312.0, 184.0, 230.0, 156.0);
    copy_shape.copy_files = Some(copy_files_card);

    let mut ascii_shape = blank_shape("card-ascii", 558.0, 184.0, 210.0, 156.0);
    ascii_shape.ascii_artboard = Some(ascii_card);

    let mut comic_shape = blank_shape("card-comic", 16.0, 358.0, 230.0, 140.0);
    comic_shape.comic_grid = Some(comic_card);
    comic_shape.shadow = false;

    let stage = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .overflow_hidden()
        .theme(theme.clone())
        .density(density)
        .child(
            div().w_full().h(px(520.0)).child(
                CanvasStage::new(vec![
                    code_shape,
                    md_shape,
                    todo_shape,
                    sched_shape,
                    copy_shape,
                    ascii_shape,
                    comic_shape,
                ])
                .theme(theme.clone())
                .density(density),
            ),
        );

    vec![
        component_header_card(StoryId::CanvasCards, app, cx),
        section_card(
            "Core-Agnostic Card Gallery on CanvasStage",
            "Row 1: CanvasDocument (Code & Markdown), CanvasTodoList · Row 2: CanvasScheduledTasks, CanvasCopyFiles, CanvasAsciiArtboard · Row 3: CanvasComicGrid",
            theme,
            density,
            Column::new().fill().gap_small().theme(theme.clone()).child(
                Text::new("All 6 canvas object view models render purely from theme tokens without depending on duckx-core.")
                    .xs()
                    .muted()
                    .theme(theme.clone()),
            ).child(stage),
        ),
    ]
}
