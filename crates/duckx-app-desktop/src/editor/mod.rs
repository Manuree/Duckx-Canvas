//! Desktop editor view. It owns a [`Session`] and renders only [`CanvasWorkspace`].

mod ai_nodes;
mod ai_providers;
mod align;
mod animated_image;
mod ascii;
mod ascii_modals;
pub(crate) use ascii_modals::build_ascii_fill_picker_content;
mod bento_clipboard;
mod camera_motion;
mod crop;
mod custom_png_ui;
mod custom_svg_actions;
mod custom_svg_ui;
mod dialogs;
mod dimensions;
mod draw_drafts;
mod embed_link;
mod emoji_ui;
mod flip;
mod flow;
mod focus;
pub(crate) mod gradient_edit;
mod frame;
mod frame_sync;
pub(crate) mod group_layers;
mod helpers;
mod image_save;
mod inline_edit;
mod interaction;
mod live_bridge;
mod media_import;
mod menu_styles;
mod models_plugins;
mod node_group_ui;
mod nodes;
mod nodes_ui;
mod ocr_nodes;
mod runtime_setup;
mod nudge;
mod output_place;
mod path_edit;
mod path_points;
mod path_transform;
mod package_recovery;
mod pip;
mod place_search;
mod prompt_palette;
mod prompt_palette_files;
mod plugin_hooks;
mod plugin_io;
mod plugin_objects;
mod plugin_scripts;
mod plugin_tools;
mod plugin_ui;
mod python_executor;
pub(crate) mod rasterize;
mod rect_from_bounds;
mod render;
mod color_palette;
mod palette_library_ui;
mod scheduled_todo;
mod snap;
mod text_extract;
mod text_outline;
mod text_translate;
mod update;
mod wire_move;
mod wire_place;

pub(crate) use bento_clipboard::COPY_IMAGE_ICON;
pub(crate) use dialogs::DialogSpec;
use focus::{asset_entries, selected_asset_entry_id};
use helpers::*;
pub(crate) use helpers::{core_rgba, read_image, reveal_stroke, ui_color};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, TryRecvError};
use std::time::{Duration, Instant};

use duckx_core::{
    ALL_ASCII_UI_STAMPS, ALL_TIME_GRANULARITIES, Aabb, AddObject, AddObjectsBatch, ApplyPayloads,
    ApplyTransforms, AsciiArtboard, AsciiBannerFont, AsciiBoxStyle, AsciiCharsetKind, AsciiDither,
    AsciiExportFormat, AsciiFill, AsciiImageOptions, AsciiLayer, AsciiLayerKind, AsciiStroke,
    AsciiTextAlign, AssetId, BentoItem, BentoPattern, BlankBackground, Bookmark,
    Cardinal, CodeBlock, ColorPalette, ComicGrid, CommittedEdit, CopyFiles, CopyFilesNodeStatus,
    DeleteObjectIds, DeleteObjects, Draw, DrawStroke, DuplicateNodesWithWires, DuplicateObjects,
    EditorMode, FLOW_HIT_TOLERANCE, Frame as CanvasFrame, GroupNodes, GroupObjects, HandleKeys,
    Line, LineEndpoint, MakeClippingMask, Markdown, MarkdownFormat, ModalKind, NewObject,
    NodeParams, NudgeSelection, ObjectId, OneShot, OpReject, OpResult, Paint, PasteObjects,
    PathPoint, Payload, RecentDrawLineStyle, RecentFlowStyle, RecentStyles,
    ReleaseClippingMask,
    RenameObject, ReorderSelection, ReplaceImageBytes, ReplaceImageItem, ReplaceObjectsWithImage,
    ResizeHandle, Rgba, ScheduledTasks, Session, SetAsciiArtboard, SetBookmark, SetCodeBlock,
    SetCopyFiles, SetColorPalette, SetDraw, SetLine, SetMarkdown, SetObjectUrl, SetParents, SetPath,
    SetPathFromBase, SetScheduledTasks, SetText, SetTodoList, StackMove, StyleClipboard,
    StylePresetPayload, StylePresets, Text, TodoList, TodoTaskSeed, ToolKind, Transform2D,
    UngroupObjects, Vec2, VectorPath, apply_preset_to_payload, apply_style_from_payload,
    bento_transform_for_box, capture_preset_from_payload, clip_mask_id,
    compute_bento_layout_with, copy_style_from,
    apply_ascii_grid_to_board, default_code_filename, default_markdown_filename,
    draw_ink::{
        INK_DECIMATE_MIN_DIST_CANVAS, dist_sq_segment_point, finalize_ink_stroke, point_dist_sq,
    },
    expand_frame_members, find_ascii_ui_stamp, frames_fully_containing, is_clip_group, is_group,
    is_node_group, objects_sharing_style, primary_style_fill, render_ascii_banner,
    resolve_in_scope, snap_to_nearest_boundary, stamp_ascii_ui,
    style_signature,
};
use gpui::{
    AnyElement, AppContext, Bounds, ClipboardItem, Context, FocusHandle, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, PathBuilder,
    PathPromptOptions, Pixels, Point, Render, ScrollHandle, SharedString, Size,
    StatefulInteractiveElement, Styled, Window, canvas, deferred, div, point, px, size,
};
use gpui_duckx::{
    ActiveColorDrop, AsciiHitZone, AsciiLayerHandle, AssetsPanel, AssetsTab, BookmarkEntry, Button, CanvasGesture,
    CanvasHandle,
    CanvasLabel, CanvasLine, CanvasLineEndpoint, CanvasOutline, CanvasPointer, CanvasShape,
    CanvasStroke, CanvasTextAlign, CanvasWorkspace, Color, ColorPicker, ContextMenu,
    ContextMenuIconAction, ContextMenuItem, CopyFilesHitZone, Density, DialogButton, DialogLevel, DocumentHeaderAction,
    DocumentHeaderLayout, Elevation, Frame, FrameTier, GestureKeys, Icon, MONO_FONT_FAMILY, Modal,
    ModalGeometry, NewDocumentModal, NumberInput, OpenDocumentModal, PointerButton, ProcessManager,
    RecentDocumentEntry, ScaleHandle, ScheduledTasksHitZone, SettingsModal, Snackbar, SnackbarKind,
    SurfaceKind, Text as UiText, Theme, ThemeEditorEvent, TodoHitZone, UI_FONT_FAMILY,
    chrome_layout, elevation_shadows, set_ui_theme, to_hsla, ui_theme,
};

use crate::clipboard::{self, ClipboardPasteAction};
use crate::comic::{ComicContentDrag, ComicEditState, ComicKnifeDrag, ComicSeamDrag};
use crate::copy_files::{CopyFilesRuntime, CopyFilesScrollDrag, canvas_status_to_core};
use crate::file_ops::{DocumentIoState, PendingDocumentAction};
use crate::picker::{PickerOutcome, picker_outcome};
use crate::tasks::{TaskId, TaskKind, TaskManager};
use duckx_render::{PathGeometryCache, TextOutlineCache};

use crate::images::{ImageGallery, image_label, is_image_path};
use crate::platform_host::{GpuiClipboardHost, GpuiTextMeasurer};
use crate::project::{
    DocumentViewState, ascii_artboard_layout_for, ascii_title_paint, attach_path_stroke_outline,
    bookmark_paint, code_body_paint, color_palette_layout_for,
    color_palette_title_paint, copy_files_label_paint, copy_files_layout_for,
    document_filename_paint, markdown_body_paint, path_outline, project_bounds,
    project_with_documents, resolved_path_outline, scheduled_tasks_layout_for,
    scheduled_tasks_small_paint, scheduled_tasks_title_paint, text_paint, todo_list_layout_for,
    todo_task_detail_paint, todo_task_label_paint, todo_title_paint,
};
use crate::recent_docs;
use crate::style_store;
use crate::text_edit::TextSession;
use crate::theme_host::{ThemeEffect, ThemeHost};

const RECT_W: f32 = 160.0;
const RECT_H: f32 = 100.0;
const DEFAULT_LINE_LENGTH: f32 = 120.0;
const IMAGE_MAX: f32 = 320.0;
const IMAGE_CELL: f32 = 240.0;

/// A click that has not yet moved far enough to translate.
pub(crate) struct MoveDrag {
    origin: Vec2,
    active: bool,
    duplicate: bool,
    /// Multi-selected object clicked without drag to toggle as the Key Object.
    key_candidate: Option<ObjectId>,
}

/// Rubber-band select. `previous` is restored when Escape cancels the drag.
pub(crate) struct MarqueeDrag {
    anchor: Vec2,
    current: Vec2,
    extend: bool,
    previous: Vec<ObjectId>,
}

pub(crate) enum Drag {
    Move(MoveDrag),
    Marquee(MarqueeDrag),
    BoxDraft(BoxDraft),
    Point(PointDrag),
    /// Scaling or rotating selected anchors via the Edit Path transform handles.
    PointTransform(path_transform::PointTransformDrag),
    /// Rubber-band that selects anchors of the path open in edit mode.
    PointMarquee {
        anchor: Vec2,
        current: Vec2,
        mode: PointMarqueeMode,
        previous: Vec<PathPointRef>,
    },
    /// Drag away from a corner to set its fillet radius. The popup opens on release.
    Round {
        id: ObjectId,
        indexes: Vec<usize>,
        primary: usize,
        start_local: Vec2,
    },
    /// Active freehand pen stroke in world coordinates.
    Ink(InkDraft),
    /// Active freehand eraser drag.
    InkErase,
    /// Click-and-drag line or arrow creation.
    LineDraft(LineDraft),
    /// Reordering a task row inside a Todo List card.
    TodoTaskReorder(TodoTaskReorderDrag),
    /// Dragging a color swatch from a Color Palette card onto canvas objects or color inputs.
    PaletteSwatchColor(PaletteSwatchColorDrag),
    /// Reordering a color swatch within a Color Palette card while reorder mode is enabled.
    PaletteSwatchReorder(PaletteSwatchReorderDrag),
    /// Moving or resizing a Gantt bar inside a Scheduled Tasks card.
    ScheduledBar(ScheduledBarDrag),
    /// Dragging the horizontal scrollbar thumb inside a Scheduled Tasks card.
    ScheduledScrollbar(ScheduledScrollbarDrag),
    /// Dragging the vertical scrollbar thumb inside a Copy Files card.
    CopyFilesScroll(CopyFilesScrollDrag),
    /// Active tool drag inside an Ascii Artboard in [`EditorMode::EditAscii`].
    AsciiEdit(AsciiEditDrag),
    /// Dragging a knife cut across a Comic Grid panel.
    ComicKnife(ComicKnifeDrag),
    /// Dragging a Comic Grid seam body or endpoint.
    ComicSeam(ComicSeamDrag),
    /// Panning the image inside a Comic Grid panel.
    ComicContent(ComicContentDrag),
    /// Active wire-slash drag (cut wires on right-drag, or bundle into Reroutes on Shift+right-drag / Place Reroute).
    WireCut {
        button: PointerButton,
        mode: nodes::WireSlashMode,
        start_pointer: CanvasPointer,
    },
    /// Press-drag from a connected socket to land that wire on another socket.
    WireSocket(wire_move::WireSocketDrag),
}

/// Interactive tool active inside [`EditorMode::EditAscii`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AsciiEditTool {
    #[default]
    Select,
    Rect,
    Ellipse,
    Diamond,
    Line,
    Arrow,
    Text,
    Table,
}

enum AsciiEditDragKind {
    CreateLayer {
        template: AsciiLayer,
        tool: AsciiEditTool,
        start: (usize, usize),
        dragged: bool,
    },
    MoveLayers {
        layer_ids: Vec<u32>,
        start_cell: (usize, usize),
    },
    MarqueeSelect {
        start_cell: (usize, usize),
        current_cell: (usize, usize),
        extend: bool,
        previous: Vec<u32>,
    },
    ResizeLayer {
        layer_id: u32,
        handle: AsciiLayerHandle,
        orig_bounds: (i32, i32, usize, usize),
    },
}

pub(crate) struct AsciiEditDrag {
    id: ObjectId,
    kind: AsciiEditDragKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScheduledBarDragKind {
    Move,
    ResizeStart,
    ResizeEnd,
}

pub(crate) struct ScheduledBarDrag {
    grid_id: ObjectId,
    task_id: u64,
    bar_id: u64,
    kind: ScheduledBarDragKind,
    initial_start: i64,
    initial_end: i64,
    drag_start_x: f32,
}

pub(crate) struct ScheduledScrollbarDrag {
    grid_id: ObjectId,
    initial_scroll: f32,
    drag_start_x: f32,
}

pub(crate) struct TodoTaskReorderDrag {
    list_id: ObjectId,
    task_id: u64,
    origin_screen: Vec2,
    active: bool,
}

pub(crate) struct PaletteSwatchColorDrag {
    pub(crate) palette_id: ObjectId,
    pub(crate) swatch_id: u64,
    pub(crate) color: Rgba,
    pub(crate) name: std::sync::Arc<str>,
    pub(crate) origin_screen: Vec2,
    pub(crate) current_screen: Vec2,
    pub(crate) last_sample_screen: Vec2,
    pub(crate) angle_rad: f32,
    pub(crate) angular_vel: f32,
    pub(crate) last_step: Instant,
    pub(crate) active: bool,
    pub(crate) from_label: bool,
}

pub(crate) struct PaletteSwatchReorderDrag {
    pub(crate) palette_id: ObjectId,
    pub(crate) swatch_id: u64,
    pub(crate) origin_screen: Vec2,
    pub(crate) active: bool,
}

pub(crate) struct LineDraft {
    anchor_world: Vec2,
    current_world: Vec2,
    start_screen: Vec2,
    current_screen: Vec2,
    constrain: bool,
    is_arrow: bool,
}

pub(crate) struct InkDraft {
    target: Option<ObjectId>,
    points_world: Vec<Vec2>,
    color: Rgba,
    width: f32,
    dashed: bool,
    dash_length: f32,
    dash_gap: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum DrawToolMode {
    #[default]
    Pen,
    Eraser,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StrokeDashTarget {
    Object(ObjectId),
    DrawTool,
    FlowTool,
}

const MARQUEE_MIN: f32 = 3.0;
const CLICK_PX: f32 = 4.0;
const MIN_BOX_EXTENT: f32 = 8.0;
/// Screen-pixel slop for grabbing a draft anchor or the first point to close.
const ANCHOR_HIT: f32 = 12.0;
/// The stroke a new border uses when the path still has none. Matches the old shape stroke.
pub(crate) const DEFAULT_STROKE: Rgba = Rgba {
    r: 64.0 / 255.0,
    g: 67.0 / 255.0,
    b: 76.0 / 255.0,
    a: 1.0,
};
/// Screen-pixel slop for grabbing a draft handle.
const HANDLE_HIT: f32 = 10.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum DraftKind {
    Rectangle,
    Ellipse,
    Polygon,
    Text,
    Code,
    Markdown,
    TodoList,
    ScheduledTasks,
    AsciiArtboard,
    ComicGrid,
    CopyFiles,
    Frame,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditTarget {
    Text(ObjectId),
    CodeBody(ObjectId),
    CodeFilename(ObjectId),
    MarkdownBody(ObjectId),
    MarkdownFilename(ObjectId),
    Bookmark(ObjectId),
    TodoTitle(ObjectId),
    TodoTaskLabel(ObjectId, u64),
    TodoTaskDetail(ObjectId, u64),
    ColorPaletteTitle(ObjectId),
    ColorPaletteSwatchName(ObjectId, u64),
    ScheduledTasksTitle(ObjectId),
    ScheduledTaskName(ObjectId, u64),
    ScheduledBarName(ObjectId, u64, u64),
    AsciiTitle(ObjectId),
    CopyFilesLabel(ObjectId),
    FrameName(ObjectId),
    NodeName(ObjectId),
}

impl EditTarget {
    fn object_id(self) -> ObjectId {
        match self {
            Self::Text(id)
            | Self::CodeBody(id)
            | Self::CodeFilename(id)
            | Self::MarkdownBody(id)
            | Self::MarkdownFilename(id)
            | Self::Bookmark(id)
            | Self::TodoTitle(id)
            | Self::TodoTaskLabel(id, _)
            | Self::TodoTaskDetail(id, _)
            | Self::ColorPaletteTitle(id)
            | Self::ColorPaletteSwatchName(id, _)
            | Self::ScheduledTasksTitle(id)
            | Self::ScheduledTaskName(id, _)
            | Self::ScheduledBarName(id, _, _)
            | Self::AsciiTitle(id)
            | Self::CopyFilesLabel(id)
            | Self::FrameName(id)
            | Self::NodeName(id) => id,
        }
    }

    fn body_object_id(self) -> Option<ObjectId> {
        match self {
            Self::Text(id) | Self::CodeBody(id) | Self::MarkdownBody(id) | Self::Bookmark(id) => {
                Some(id)
            }
            Self::CodeFilename(_)
            | Self::MarkdownFilename(_)
            | Self::TodoTitle(_)
            | Self::TodoTaskLabel(_, _)
            | Self::TodoTaskDetail(_, _)
            | Self::ColorPaletteTitle(_)
            | Self::ColorPaletteSwatchName(_, _)
            | Self::ScheduledTasksTitle(_)
            | Self::ScheduledTaskName(_, _)
            | Self::ScheduledBarName(_, _, _)
            | Self::AsciiTitle(_)
            | Self::CopyFilesLabel(_)
            | Self::FrameName(_)
            | Self::NodeName(_) => None,
        }
    }

    fn filename_object_id(self) -> Option<ObjectId> {
        match self {
            Self::CodeFilename(id) | Self::MarkdownFilename(id) => Some(id),
            Self::Text(_)
            | Self::CodeBody(_)
            | Self::MarkdownBody(_)
            | Self::Bookmark(_)
            | Self::TodoTitle(_)
            | Self::TodoTaskLabel(_, _)
            | Self::TodoTaskDetail(_, _)
            | Self::ColorPaletteTitle(_)
            | Self::ColorPaletteSwatchName(_, _)
            | Self::ScheduledTasksTitle(_)
            | Self::ScheduledTaskName(_, _)
            | Self::ScheduledBarName(_, _, _)
            | Self::AsciiTitle(_)
            | Self::CopyFilesLabel(_)
            | Self::FrameName(_)
            | Self::NodeName(_) => None,
        }
    }

    fn todo_title_id(self) -> Option<ObjectId> {
        match self {
            Self::TodoTitle(id) => Some(id),
            _ => None,
        }
    }

    fn color_palette_title_id(self) -> Option<ObjectId> {
        match self {
            Self::ColorPaletteTitle(id) => Some(id),
            _ => None,
        }
    }

    fn color_palette_swatch_name_id(self) -> Option<(ObjectId, u64)> {
        match self {
            Self::ColorPaletteSwatchName(id, swatch_id) => Some((id, swatch_id)),
            _ => None,
        }
    }

    fn todo_task_label_id(self) -> Option<(ObjectId, u64)> {
        match self {
            Self::TodoTaskLabel(id, task_id) => Some((id, task_id)),
            _ => None,
        }
    }

    fn todo_task_detail_id(self) -> Option<(ObjectId, u64)> {
        match self {
            Self::TodoTaskDetail(id, task_id) => Some((id, task_id)),
            _ => None,
        }
    }

    fn scheduled_title_id(self) -> Option<ObjectId> {
        match self {
            Self::ScheduledTasksTitle(id) => Some(id),
            _ => None,
        }
    }

    fn scheduled_task_name_id(self) -> Option<(ObjectId, u64)> {
        match self {
            Self::ScheduledTaskName(id, task_id) => Some((id, task_id)),
            _ => None,
        }
    }

    fn scheduled_bar_name_id(self) -> Option<(ObjectId, u64, u64)> {
        match self {
            Self::ScheduledBarName(id, task_id, bar_id) => Some((id, task_id, bar_id)),
            _ => None,
        }
    }

    fn ascii_title_id(self) -> Option<ObjectId> {
        match self {
            Self::AsciiTitle(id) => Some(id),
            _ => None,
        }
    }

    fn copy_files_label_id(self) -> Option<ObjectId> {
        match self {
            Self::CopyFilesLabel(id) => Some(id),
            _ => None,
        }
    }
}

pub(crate) struct BoxDraft {
    kind: DraftKind,
    origin_screen: Vec2,
    current_screen: Vec2,
    /// Shift keeps the drag box square, matching the old creation drag.
    constrain: bool,
    /// Alt expands shape drafts from the click as center (Rectangle/Ellipse/Polygon).
    from_center: bool,
}

/// Bounds of a polygon drag, waiting for the side-count popup to close.
struct PolygonPending {
    translation: Vec2,
    width: f32,
    height: f32,
    sides: u32,
    /// Ctrl was held when the box draft finished — keep Polygon after commit.
    keep_tool: bool,
}

#[cfg(test)]
const POLYGON_SIDES: u32 = 6;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum PathEditTool {
    #[default]
    Select,
    AddPoint,
    DeletePoint,
    MergePoint,
    CornerPoint,
    CurvePoint,
    RoundCorner,
}

#[allow(clippy::enum_variant_names)]
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum PathPointTool {
    #[default]
    AddPoint,
    DeletePoint,
    MergePoint,
}

impl PathPointTool {
    pub(crate) const fn to_edit_tool(self) -> PathEditTool {
        match self {
            Self::AddPoint => PathEditTool::AddPoint,
            Self::DeletePoint => PathEditTool::DeletePoint,
            Self::MergePoint => PathEditTool::MergePoint,
        }
    }

    pub(crate) const fn icon(self) -> &'static str {
        match self {
            Self::AddPoint => "pointer-plus",
            Self::DeletePoint => "pointer-minus",
            Self::MergePoint => "arrows-join-2",
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::AddPoint => "Add point",
            Self::DeletePoint => "Delete point",
            Self::MergePoint => "Merge points",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum PathReshapeTool {
    Corner,
    Curve,
    #[default]
    RoundCorner,
}

impl PathReshapeTool {
    pub(crate) const fn to_edit_tool(self) -> PathEditTool {
        match self {
            Self::Corner => PathEditTool::CornerPoint,
            Self::Curve => PathEditTool::CurvePoint,
            Self::RoundCorner => PathEditTool::RoundCorner,
        }
    }

    pub(crate) const fn icon(self) -> &'static str {
        match self {
            Self::Corner => "stroke-dynamic",
            Self::Curve => "stroke-curved",
            Self::RoundCorner => "border-corner-rounded",
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Corner => "Corner point",
            Self::Curve => "Curved point",
            Self::RoundCorner => "Round corner",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PenAttachEnd {
    Start,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PenAttach {
    pub(crate) id: ObjectId,
    pub(crate) contour: usize,
    pub(crate) end: PenAttachEnd,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HoverPathInsert {
    pub(crate) contour: usize,
    pub(crate) segment: usize,
    pub(crate) t: f32,
    pub(crate) screen: Vec2,
    pub(crate) snapped_center: bool,
}

/// Path captured before a radius scrub, so each tick rounds the same corners.
#[derive(Clone)]
pub(crate) struct RoundBase {
    pub(crate) id: ObjectId,
    pub(crate) contour: usize,
    pub(crate) transform: Transform2D,
    pub(crate) path: VectorPath,
    pub(crate) indexes: Vec<usize>,
}

/// What the pointer is doing to an in-progress path. Matches the old draft drag.
#[derive(Clone, Copy)]
enum PenDrag {
    /// Pull the handle of the point just placed. `closing` writes the first/opposite point's inbound handle.
    Place {
        index: usize,
        start_screen: Vec2,
        pulled: bool,
        closing: bool,
    },
    /// Pull the outgoing handle from the attached open endpoint before placing the next point.
    AttachHandle { start_screen: Vec2, pulled: bool },
    /// Drag a handle that already belongs to a placed point.
    Handle { index: usize, inbound: bool },
    /// Control-drag a placed anchor. Handle offsets stay attached to it.
    Move {
        index: usize,
        start_world: Vec2,
        anchor: Vec2,
    },
}

pub(crate) struct PenDraft {
    points: Vec<PathPoint>,
    cursor: Option<Vec2>,
    drag: Option<PenDrag>,
    /// Selected open path contour endpoint that new points continue from.
    attach: Option<PenAttach>,
    /// World-space outgoing handle offset pulled on the attached endpoint.
    attach_handle_out: Option<Vec2>,
    /// World-space incoming handle offset pulled when closing onto the opposite endpoint.
    close_handle_in: Option<Vec2>,
    /// Snapshots taken by undoing a placed point, newest last.
    redo: Vec<Vec<PathPoint>>,
    /// The cursor is sitting on the closing anchor, so the preview closes.
    close_hover: bool,
}

#[derive(Clone, Copy)]
enum Grab {
    Anchor,
    HandleIn,
    HandleOut,
    /// Newly inserted point from `AddPoint`: `None` until drag crosses `CLICK_PX`,
    /// then `Some(inbound)` locking which handle follows the cursor so dragging along
    /// either direction of a segment never twists the curve.
    InsertedHandle {
        pulled: Option<bool>,
    },
}

pub(crate) struct PointDrag {
    id: ObjectId,
    contour: usize,
    index: usize,
    grab: Grab,
    pivot: Vec2,
    path: VectorPath,
    start_screen: Vec2,
    start_local: Vec2,
    /// Anchors captured when a selection starts to move (any contour).
    originals: Vec<(PathPointRef, Vec2)>,
    /// Clicking an already-selected anchor without dragging toggles it as Key Point.
    key_candidate: Option<PathPointRef>,
    /// Point selection captured before an `AddPoint` insertion so `Esc` restores it.
    cancel_selection: Option<Vec<PathPointRef>>,
}

/// The canvas or object context menu. `at` is stage-local.
pub(crate) struct OpenMenu {
    target: Option<ObjectId>,
    at: Point<Pixels>,
    submenu: Option<SharedString>,
}

struct BentoArrangeSession {
    origin: Vec2,
    items: Vec<BentoItem>,
}

/// Right-click delete menu anchored to a Style Preset swatch inside the open popover.
#[derive(Clone)]
pub(crate) struct StylePresetContextMenu {
    pub(crate) preset_id: String,
    pub(crate) position: Point<Pixels>,
}

struct EditorToast {
    id: u64,
    kind: SnackbarKind,
    message: String,
    exiting: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextChrome {
    Ink,
    Fill,
    Stroke,
    FlowStroke,
    PathFill,
    PathStroke,
    DrawStroke,
    DrawToolStroke,
    FlowToolStroke,
    LineStroke,
    BookmarkInk,
    BookmarkFill,
    BookmarkStroke,
    PaletteSwatch,
    ComicFill,
    ComicStroke,
    FrameFill,
    FrameStroke,
    SvgColor,
}

#[derive(Default)]
pub(crate) struct InlineEditState {
    pub(crate) target: Option<EditTarget>,
    session: Option<gpui::Entity<TextSession>>,
    subscription: Option<gpui::Subscription>,
    code_scroll: HashMap<ObjectId, usize>,
    markdown_scroll_line: HashMap<ObjectId, usize>,
    markdown_scroll_offset: HashMap<ObjectId, f32>,
}

impl InlineEditState {
    fn clear_scrolls(&mut self) {
        self.code_scroll.clear();
        self.markdown_scroll_line.clear();
        self.markdown_scroll_offset.clear();
    }
}

pub(crate) struct StyleState {
    pub(crate) recent: RecentStyles,
    pub(crate) presets: StylePresets,
    pub(crate) presets_open: bool,
    pub(crate) presets_scroll: ScrollHandle,
    pub(crate) preset_context_menu: Option<StylePresetContextMenu>,
    pub(crate) clipboard: Option<StyleClipboard>,
}

impl StyleState {
    fn load() -> Self {
        Self {
            recent: style_store::load_recent_styles(),
            presets: style_store::load_style_presets(),
            presets_open: false,
            presets_scroll: ScrollHandle::new(),
            preset_context_menu: None,
            clipboard: None,
        }
    }

    pub(crate) fn close_popovers(&mut self) {
        self.presets_open = false;
        self.preset_context_menu = None;
    }
}

pub(crate) struct BentoUiState {
    pub(crate) popover_open: bool,
    pub(crate) pattern: BentoPattern,
    session: Option<BentoArrangeSession>,
}

impl BentoUiState {
    fn new() -> Self {
        Self {
            popover_open: false,
            pattern: BentoPattern::Justified,
            session: None,
        }
    }

    pub(crate) fn close(&mut self) {
        self.popover_open = false;
        self.session = None;
    }
}

pub(crate) struct ChromeModalsState {
    pub(crate) settings_open: bool,
    settings_geometry: Option<ModalGeometry>,
    pub(crate) new_doc_modal_open: bool,
    new_doc_recent_scroll: ScrollHandle,
    pub(crate) open_doc_modal_open: bool,
    open_doc_recent_scroll: ScrollHandle,
    pub(crate) recent_documents: Vec<PathBuf>,
    recent_exists: Vec<bool>,
    pub(crate) recovery_entries: Vec<RecentDocumentEntry>,
    pub(crate) recovery_modal_open: bool,
    pub(crate) recovery_modal_scroll: ScrollHandle,
    assets_open: bool,
    assets_tab: AssetsTab,
    toast: Option<EditorToast>,
    toast_seq: u64,
}

impl ChromeModalsState {
    fn load() -> Self {
        let recent_documents = recent_docs::load_recent_documents();
        let recent_exists = recent_documents.iter().map(|p| p.exists()).collect();
        Self {
            settings_open: false,
            settings_geometry: None,
            new_doc_modal_open: false,
            new_doc_recent_scroll: ScrollHandle::new(),
            open_doc_modal_open: false,
            open_doc_recent_scroll: ScrollHandle::new(),
            recent_documents,
            recent_exists,
            recovery_entries: Vec::new(),
            recovery_modal_open: false,
            recovery_modal_scroll: ScrollHandle::new(),
            assets_open: false,
            assets_tab: AssetsTab::Assets,
            toast: None,
            toast_seq: 0,
        }
    }

    pub(crate) fn toggle_settings(&mut self) {
        if self.settings_open {
            self.settings_open = false;
            return;
        }
        self.new_doc_modal_open = false;
        self.open_doc_modal_open = false;
        self.recovery_modal_open = false;
        self.settings_open = true;
    }

    pub(crate) fn refresh_recent_existence(&mut self) {
        self.recent_exists = self.recent_documents.iter().map(|p| p.exists()).collect();
    }

    pub(crate) fn reload_recent_documents(&mut self) -> bool {
        let next = recent_docs::load_recent_documents();
        let next_exists: Vec<bool> = next.iter().map(|p| p.exists()).collect();
        let changed = self.recent_documents != next || self.recent_exists != next_exists;
        self.recent_documents = next;
        self.recent_exists = next_exists;
        changed
    }

    pub(crate) fn new_document_entries(&self) -> Vec<RecentDocumentEntry> {
        let mut entries = self.recent_modal_entries();
        for recovery in self.recovery_entries.iter().rev() {
            entries.insert(0, recovery.clone());
        }
        entries
    }

    pub(crate) fn recent_modal_entries(&self) -> Vec<RecentDocumentEntry> {
        self.recent_documents
            .iter()
            .enumerate()
            .map(|(ix, path)| {
                let name = recent_docs::recent_file_name(path);
                let detail = recent_docs::display_path(path);
                let id = path.to_string_lossy().into_owned();
                let missing = !self.recent_exists.get(ix).copied().unwrap_or(false);
                RecentDocumentEntry::new(id, name, detail).missing(missing)
            })
            .collect()
    }

    pub(crate) fn topbar_recent_entries(&self) -> Vec<RecentDocumentEntry> {
        self.recent_documents
            .iter()
            .enumerate()
            .filter(|(ix, _)| self.recent_exists.get(*ix).copied().unwrap_or(false))
            .take(recent_docs::TOPBAR_RECENT_FILE_COUNT)
            .map(|(_, path)| {
                let label = recent_docs::recent_file_stem(path);
                let detail = recent_docs::display_path(path);
                let id = path.to_string_lossy().into_owned();
                RecentDocumentEntry::new(id, label, detail)
            })
            .collect()
    }
}

#[derive(Default)]
struct TaskUiState {
    process_manager_expanded: bool,
    anim_phase: f32,
    pump: bool,
    decode_task_id: Option<TaskId>,
    decode_task_total: usize,
    pending_import_objects: HashMap<ObjectId, AssetId>,
}

impl TaskUiState {
    fn reset_document_state(&mut self) {
        self.decode_task_id = None;
        self.decode_task_total = 0;
        self.pending_import_objects.clear();
    }
}

/// Selected path edit anchor, addressed by contour then point index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct PathPointRef {
    pub(crate) contour: usize,
    pub(crate) index: usize,
}

/// How a point rubber-band combines with the selection that existed at drag start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PointMarqueeMode {
    /// Replace the selection with hits inside the rect.
    Replace,
    /// Shift: union hits with the previous selection.
    Add,
    /// Ctrl: remove hits from the previous selection.
    Subtract,
}

pub(crate) struct PathEditState {
    pub(crate) pen: Option<PenDraft>,
    /// Selected anchors across every contour of the edited compound path.
    pub(crate) points: Vec<PathPointRef>,
    /// Active/Key anchor pinned during multi-point alignment.
    pub(crate) key_point: Option<PathPointRef>,
    pub(crate) active_contour: usize,
    pub(crate) tool: PathEditTool,
    /// When `true` in `EditPath` + `Select`, shows bounding-box scale/rotate handles around selected points.
    pub(crate) show_transform_handles: bool,
    /// Last-used point tool (Add point / Delete point / Merge points), remembered across switches.
    pub(crate) last_point_tool: PathPointTool,
    /// Last-used reshape tool (Corner / Curve / Round corner), remembered across switches.
    pub(crate) last_reshape_tool: PathReshapeTool,
    pub(crate) round_radius: f32,
    pub(crate) round: Option<RoundBase>,
    /// Radius popup, open after a corner click or drag is released.
    pub(crate) round_open: bool,
    /// Point-edit tools popover (Add point / Delete point / Merge points).
    pub(crate) point_tools_open: bool,
    /// Reshape tools popover (Corner / Curve / Round).
    pub(crate) reshape_tools_open: bool,
    /// Align points popover in Edit Path ObjectBar.
    pub(crate) align_open: bool,
    /// Pathfinder extras popover (Trim, Merge, Crop, Outline Stroke).
    pub(crate) pathfinder_more_open: bool,
    /// Live hover preview for inserting a point onto a segment with `AddPoint`.
    pub(crate) hover_insert: Option<HoverPathInsert>,
    /// Live snapped cursor preview when continuing from a selected open endpoint with `AddPoint`.
    pub(crate) hover_continue_cursor: Option<Vec2>,
    /// Floating Path Layers modal (compound contour list).
    pub(crate) layer_open: bool,
    /// Floating geometry remembered for the Path Layers modal.
    layer_geometry: Option<ModalGeometry>,
    /// Scroll handle for the Path Layers body.
    layer_scroll: ScrollHandle,
    nudge_burst: Option<nudge::PointNudgeBurst>,
}

impl Default for PathEditState {
    fn default() -> Self {
        Self {
            pen: None,
            points: Vec::new(),
            key_point: None,
            active_contour: 0,
            tool: PathEditTool::Select,
            show_transform_handles: false,
            last_point_tool: PathPointTool::default(),
            last_reshape_tool: PathReshapeTool::default(),
            round_radius: 0.0,
            round: None,
            round_open: false,
            point_tools_open: false,
            reshape_tools_open: false,
            align_open: false,
            pathfinder_more_open: false,
            hover_insert: None,
            hover_continue_cursor: None,
            layer_open: false,
            layer_geometry: None,
            layer_scroll: ScrollHandle::new(),
            nudge_burst: None,
        }
    }
}

impl PathEditState {
    fn close_popovers(&mut self) {
        self.round_open = false;
        self.point_tools_open = false;
        self.reshape_tools_open = false;
        self.align_open = false;
        self.pathfinder_more_open = false;
        self.layer_open = false;
    }

    pub(crate) fn sync_key_point(&mut self) {
        if self.points.len() < 2 || self.key_point.is_some_and(|kp| !self.points.contains(&kp)) {
            self.key_point = None;
        }
    }

    pub(crate) fn toggle_key_point(&mut self, point: PathPointRef) -> bool {
        if self.points.len() < 2 || !self.points.contains(&point) {
            return false;
        }
        self.key_point = if self.key_point == Some(point) {
            None
        } else {
            Some(point)
        };
        true
    }

    fn reset(&mut self) {
        self.pen = None;
        self.points.clear();
        self.key_point = None;
        self.active_contour = 0;
        self.tool = PathEditTool::Select;
        self.show_transform_handles = false;
        self.round = None;
        self.round_radius = 0.0;
        self.hover_insert = None;
        self.hover_continue_cursor = None;
        self.nudge_burst = None;
        self.close_popovers();
    }
}

#[derive(Default)]
struct ScheduledUiState {
    /// Open granularity dropdown menu on a Scheduled Tasks card.
    view_menu: Option<ObjectId>,
    /// Open task row color picker on a Scheduled Tasks card.
    color_picker: Option<(ObjectId, u64)>,
    /// Scheduled Tasks card currently being middle-mouse panned along its timeline.
    middle_timeline_pan: Option<ObjectId>,
}

impl ScheduledUiState {
    fn close_popovers(&mut self) {
        self.view_menu = None;
        self.color_picker = None;
    }

    fn reset(&mut self) {
        self.close_popovers();
        self.middle_timeline_pan = None;
    }
}

/// Active tab in the floating ASCII Stamps & Banner modal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AsciiStampsTab {
    #[default]
    Stamps,
    Banner,
}

/// Target of the Image-to-ASCII Converter modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AsciiImageTarget {
    ExistingBoard(ObjectId),
    NewFromImageObject(ObjectId),
}

/// Cached state for the Image-to-ASCII Converter modal.
pub(crate) struct AsciiImageModalState {
    pub(crate) target: AsciiImageTarget,
    pub(crate) source_label: String,
    pub(crate) decoded: Option<std::sync::Arc<image::RgbaImage>>,
    pub(crate) resized_cache: Option<(u32, u32, image::RgbaImage)>,
    pub(crate) options: AsciiImageOptions,
    pub(crate) preview_grid: Option<(usize, usize, std::sync::Arc<Vec<char>>)>,
    pub(crate) error: Option<String>,
    pub(crate) geometry: Option<ModalGeometry>,
    pub(crate) preview_scroll: ScrollHandle,
    pub(crate) controls_scroll: ScrollHandle,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AsciiFillPickerMode {
    #[default]
    Solid,
    Gradient,
}

pub(crate) struct AsciiEditState {
    /// Active drawing tool in [`EditorMode::EditAscii`].
    pub(crate) tool: AsciiEditTool,
    /// Active box-drawing style for newly created shapes/stamps.
    pub(crate) box_style: AsciiBoxStyle,
    /// Whether the Ascii transform flyout popover is open in the ObjectBar.
    pub(crate) transform_popover_open: bool,
    /// Whether the Ascii export/copy flyout popover is open in the ObjectBar.
    pub(crate) export_popover_open: bool,
    /// Whether the selected-layer Fill popover is open in the ObjectBar.
    pub(crate) fill_popover_open: bool,
    /// Active tab (`Solid` vs `Gradient`) inside the ASCII Fill picker popover.
    pub(crate) fill_picker_mode: AsciiFillPickerMode,
    /// Selected stop index inside the Gradient tab of the ASCII Fill picker.
    pub(crate) fill_gradient_stop: usize,
    /// Last non-gradient fill applied from the Solid tab (restored when toggling back from Gradient).
    pub(crate) last_solid_fill: AsciiFill,
    /// Last gradient fill applied from the Gradient tab (restored when toggling from Solid).
    pub(crate) last_gradient_fill: AsciiFill,
    /// Whether the selected-layer Stroke popover is open in the ObjectBar.
    pub(crate) stroke_popover_open: bool,
    /// Whether the selected-layer Text/Banner popover is open in the ObjectBar.
    pub(crate) text_popover_open: bool,
    /// Currently selected scene layers `(object_id, layer_ids)` inside EditAscii.
    pub(crate) selected_layers: Option<(ObjectId, Vec<u32>)>,
    /// Whether the floating ASCII Layers modal is open.
    pub(crate) layers_modal_open: bool,
    /// Floating geometry remembered for the ASCII Layers modal.
    pub(crate) layers_modal_geometry: Option<ModalGeometry>,
    /// Scroll handle for the ASCII Layers modal list.
    pub(crate) layers_modal_scroll: ScrollHandle,
    /// Hovered cell `(object, (col, row))` while inside [`EditorMode::EditAscii`].
    hover_cell: Option<(ObjectId, (usize, usize))>,
    /// Cell-grid marquee/clipboard selection `(object, min, max)`.
    pub(crate) selection: Option<crate::project::AsciiCellSelection>,
    /// Text-entry cursor `(object, col, row, anchor_col)` in [`AsciiEditTool::Text`].
    pub(crate) text_cursor: Option<(ObjectId, usize, usize, usize)>,
    /// Whether the floating ASCII Stamps & Banner modal is open.
    pub(crate) stamps_modal_open: bool,
    /// Active tab in the Stamps & Banner modal.
    pub(crate) stamps_modal_tab: AsciiStampsTab,
    /// Floating geometry remembered for the Stamps & Banner modal.
    pub(crate) stamps_modal_geometry: Option<ModalGeometry>,
    /// Scroll handle for the Stamps & Banner body.
    pub(crate) stamps_modal_scroll: ScrollHandle,
    /// Current draft text for the BIG Banner generator.
    pub(crate) banner_text: String,
    /// Selected font for the BIG Banner generator.
    pub(crate) banner_font: AsciiBannerFont,
    /// Active Image-to-ASCII Converter modal state, when open.
    pub(crate) image_modal: Option<AsciiImageModalState>,
}

impl AsciiEditState {
    fn new() -> Self {
        Self {
            tool: AsciiEditTool::Select,
            box_style: AsciiBoxStyle::Light,
            transform_popover_open: false,
            export_popover_open: false,
            fill_popover_open: false,
            fill_picker_mode: AsciiFillPickerMode::Solid,
            fill_gradient_stop: 0,
            last_solid_fill: AsciiFill::Char { ch: '░' },
            last_gradient_fill: AsciiFill::default_gradient(),
            stroke_popover_open: false,
            text_popover_open: false,
            selected_layers: None,
            layers_modal_open: false,
            layers_modal_geometry: None,
            layers_modal_scroll: ScrollHandle::new(),
            hover_cell: None,
            selection: None,
            text_cursor: None,
            stamps_modal_open: false,
            stamps_modal_tab: AsciiStampsTab::Stamps,
            stamps_modal_geometry: None,
            stamps_modal_scroll: ScrollHandle::new(),
            banner_text: "DUCKX".to_string(),
            banner_font: AsciiBannerFont::Block,
            image_modal: None,
        }
    }

    pub(crate) fn close_popovers(&mut self) {
        self.transform_popover_open = false;
        self.export_popover_open = false;
        self.fill_popover_open = false;
        self.stroke_popover_open = false;
        self.text_popover_open = false;
        self.stamps_modal_open = false;
    }

    pub(crate) fn select_single_layer(&mut self, oid: ObjectId, lid: u32) {
        self.selected_layers = Some((oid, vec![lid]));
    }

    pub(crate) fn select_layers(&mut self, oid: ObjectId, lids: Vec<u32>) {
        let mut dedup = Vec::with_capacity(lids.len());
        for lid in lids {
            if !dedup.contains(&lid) {
                dedup.push(lid);
            }
        }
        if dedup.is_empty() {
            self.selected_layers = None;
        } else {
            self.selected_layers = Some((oid, dedup));
        }
    }

    pub(crate) fn toggle_layer(&mut self, oid: ObjectId, lid: u32) {
        match &mut self.selected_layers {
            Some((cur_oid, ids)) if *cur_oid == oid => {
                if let Some(pos) = ids.iter().position(|&id| id == lid) {
                    ids.remove(pos);
                    if ids.is_empty() {
                        self.selected_layers = None;
                    }
                } else {
                    ids.push(lid);
                }
            }
            _ => {
                self.selected_layers = Some((oid, vec![lid]));
            }
        }
    }

    pub(crate) fn clear_selected_layers(&mut self) -> bool {
        self.selected_layers.take().is_some()
    }

    #[allow(dead_code)]
    pub(crate) fn primary_selected_layer(&self) -> Option<(ObjectId, u32)> {
        let (oid, ids) = self.selected_layers.as_ref()?;
        ids.last().copied().map(|lid| (*oid, lid))
    }

    pub(crate) fn is_layer_selected(&self, oid: ObjectId, lid: u32) -> bool {
        self.selected_layers
            .as_ref()
            .is_some_and(|(cur_oid, ids)| *cur_oid == oid && ids.contains(&lid))
    }

    pub(crate) fn selected_layer_ids_for(&self, oid: ObjectId) -> &[u32] {
        self.selected_layers
            .as_ref()
            .filter(|(cur_oid, _)| *cur_oid == oid)
            .map(|(_, ids)| ids.as_slice())
            .unwrap_or(&[])
    }

    fn reset(&mut self) {
        self.tool = AsciiEditTool::Select;
        self.transform_popover_open = false;
        self.export_popover_open = false;
        self.fill_popover_open = false;
        self.fill_picker_mode = AsciiFillPickerMode::Solid;
        self.fill_gradient_stop = 0;
        self.last_solid_fill = AsciiFill::Char { ch: '░' };
        self.last_gradient_fill = AsciiFill::default_gradient();
        self.stroke_popover_open = false;
        self.text_popover_open = false;
        self.selected_layers = None;
        self.layers_modal_open = false;
        self.hover_cell = None;
        self.selection = None;
        self.text_cursor = None;
        self.stamps_modal_open = false;
        self.image_modal = None;
    }
}

const ZOOM_SETTLE_DELAY: Duration = Duration::from_millis(150);
const COMIC_SETTLE_DELAY: Duration = Duration::from_millis(150);

#[derive(Default)]
pub(crate) struct RenderSyncCache {
    pub(crate) last_epoch: Option<u64>,
    pub(crate) copy_files_filters: Vec<(ObjectId, Option<CopyFilesNodeStatus>)>,
    pub(crate) bookmark_entries: Vec<gpui_duckx::BookmarkEntry>,
    pub(crate) last_zoom_at: Option<Instant>,
    pub(crate) zoom_settle_scheduled: bool,
    pub(crate) last_comic_interact_at: Option<Instant>,
    pub(crate) comic_settle_scheduled: bool,
    pub(crate) bake_pump: bool,
}

impl RenderSyncCache {
    pub(crate) fn reset(&mut self) {
        self.last_epoch = None;
        self.copy_files_filters.clear();
        self.bookmark_entries.clear();
        self.last_zoom_at = None;
        self.zoom_settle_scheduled = false;
        self.last_comic_interact_at = None;
        self.comic_settle_scheduled = false;
        self.bake_pump = false;
    }
}

pub struct Editor {
    pub(crate) session: Session,
    pub(crate) drag: Option<Drag>,
    snap: snap::SnapState,
    pub(crate) menu: Option<OpenMenu>,
    pub(crate) inline_edit: InlineEditState,
    pub(crate) picker: Option<TextChrome>,
    pub(crate) stroke_dash_open: Option<StrokeDashTarget>,
    /// Paragraph/Character ObjectBar popover state and font catalog/favorites.
    pub(crate) text_bar: crate::toolbar::TextBarState,
    pub(crate) draw_tool_mode: DrawToolMode,
    pub(crate) styles: StyleState,
    data_clipboard: Option<Vec<TodoTaskSeed>>,
    last_cursor_screen: Option<Vec2>,
    last_paste: Option<(String, Vec2, u32)>,
    pub(crate) bento: BentoUiState,
    rect_bounds: Option<rect_from_bounds::RectFromBoundsPreview>,
    crop: crop::CropUiState,
    flips: flip::FlipRuntime,
    rasterize: rasterize::RasterizeRuntime,
    text_extract: text_extract::TextExtractRuntime,
    plugin_tools: plugin_tools::PluginToolRuntime,
    plugin_objects: plugin_objects::PluginObjectsRuntime,
    plugin_scripts: plugin_scripts::PluginScriptRuntime,
    plugin_hooks: plugin_hooks::PluginHooksRuntime,
    plugin_io: plugin_io::PluginIoRuntime,
    plugin_ui: plugin_ui::PluginUiRuntime,
    image_saves: image_save::ImageSaveRuntime,
    pub(crate) focus: FocusHandle,
    pub(crate) doc_io: DocumentIoState,
    pub(crate) themes: ThemeHost,
    pub(crate) chrome: ChromeModalsState,
    pub(crate) images: ImageGallery,
    pub(crate) animated: animated_image::AnimationUiState,
    pub(crate) tasks: TaskManager,
    task_ui: TaskUiState,
    polygon_pending: Option<PolygonPending>,
    pub(crate) path_edit: PathEditState,
    /// Last stage-local cursor position for placement preview (Bookmark, Code, Markdown, TodoList, etc.).
    placement_cursor: Option<Vec2>,
    /// Ctrl-held create/place for Image/Text/Shape: stay on the tool until Ctrl
    /// is released (shape/text) or Escape / tool switch (image after file dialog).
    continuous_place_armed: bool,
    scheduled: ScheduledUiState,
    pub(crate) color_palette_ui: color_palette::ColorPaletteUiState,
    pub(crate) ascii: AsciiEditState,
    pub(crate) comic: ComicEditState,
    pub(crate) copy_files: CopyFilesRuntime,
    pub(crate) nodes: nodes::NodeRuntimeState,
    pub(crate) flow: flow::FlowEditState,
    pub(crate) gradient_edit: gradient_edit::GradientEditState,
    pub(crate) place_search: place_search::PlaceSearchUi,
    pub(crate) prompt_palette: prompt_palette::PromptPaletteState,
    /// Drag-in confirmation. Overlap alone never parents an object.
    /// Bumped when a frame-join question is superseded, so a late OS answer is ignored.
    frame_join_epoch: u64,
    /// Set after `F` or an asset-row focus so a later `F` with an empty selection zooms back out.
    viewport_focus_restore: bool,
    quick_look: Option<ObjectId>,
    asset_focus: Option<focus::AssetPanelFocus>,
    path_cache: PathGeometryCache,
    gradient_path_cache: crate::gradient_path_cache::GradientPathCanvasCache,
    text_outline_cache: TextOutlineCache,
    /// A Windows cursor poll is already running for the current left-button drag.
    drag_poll: bool,
    /// Last pointer position + modifier snapshot processed by `on_drag_move`, used to skip redundant 125 Hz ticks.
    last_drag_sample: Option<(Point<Pixels>, GestureKeys)>,
    pub(crate) update: update::UpdateUiState,
    pub(crate) ai: ai_providers::AiProvidersUiState,
    pub(crate) ai_nodes: ai_nodes::AiNodesRuntimeState,
    pub(crate) ocr_nodes: ocr_nodes::OcrNodesRuntimeState,
    pub(crate) text_translate: text_translate::TextTranslateState,
    /// In-app message dialogs (replace OS prompts).
    pub(crate) dialogs: dialogs::DialogQueue,
    /// Append / Update From / Update To runs.
    pub(crate) frame_sync: frame_sync::FrameSyncState,
    pub(crate) custom_svg: custom_svg_ui::CustomSvgUiState,
    pub(crate) custom_png: custom_png_ui::CustomPngUiState,
    pub(crate) palette_library: palette_library_ui::PaletteLibraryUiState,
    pub(crate) emoji: emoji_ui::EmojiUiState,
    pub(crate) pip: pip::PipRuntimeState,
    pub(crate) embed_link: embed_link::EmbedLinkUiState,
    /// Ratio lock for the bottom-left dimension field. Stays across selection changes.
    dimension_linked: bool,
    pub(crate) align: align::AlignUiState,
    pub(crate) group_layers: group_layers::GroupLayersState,
    pub(crate) package_recovery: package_recovery::PackageRecoveryState,
    pub(crate) node_group_ui: node_group_ui::NodeGroupUiState,
    pub(crate) camera_motion: camera_motion::CameraMotionState,
    pub(crate) live_bridge: live_bridge::LiveBridgeState,
    pub(crate) render_sync: RenderSyncCache,
}

impl Editor {
    pub fn new(
        initial_path: Option<PathBuf>,
        is_new_window: bool,
        recover_slot: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let themes = ThemeHost::load();
        gpui_duckx::init_with(cx, themes.theme.clone(), Density::Desktop);
        gpui_duckx::apply_motion_preference(cx, themes.motion_preference);
        let ai = ai_providers::AiProvidersUiState::load();
        let mut nodes = nodes::NodeRuntimeState::new();
        nodes
            .engine
            .set_custom_executor(Some(std::sync::Arc::new(
                python_executor::PythonNodeExecutor::new(std::sync::Arc::clone(&ai.python_worker)),
            )));
        let mut editor = Self {
            session: Session::new(Vec2::new(1.0, 1.0)),
            drag: None,
            snap: snap::SnapState::default(),
            menu: None,
            inline_edit: InlineEditState::default(),
            picker: None,
            stroke_dash_open: None,
            text_bar: crate::toolbar::TextBarState::load(),
            draw_tool_mode: DrawToolMode::Pen,
            styles: StyleState::load(),
            data_clipboard: None,
            last_cursor_screen: None,
            last_paste: None,
            bento: BentoUiState::new(),
            rect_bounds: None,
            crop: crop::CropUiState::default(),
            flips: flip::FlipRuntime::default(),
            rasterize: rasterize::RasterizeRuntime::default(),
            text_extract: text_extract::TextExtractRuntime::default(),
            plugin_tools: plugin_tools::PluginToolRuntime::default(),
            plugin_objects: plugin_objects::PluginObjectsRuntime::default(),
            plugin_scripts: plugin_scripts::PluginScriptRuntime::default(),
            plugin_hooks: plugin_hooks::PluginHooksRuntime::default(),
            plugin_io: plugin_io::PluginIoRuntime::default(),
            plugin_ui: plugin_ui::PluginUiRuntime::default(),
            image_saves: image_save::ImageSaveRuntime::default(),
            focus: cx.focus_handle(),
            doc_io: DocumentIoState::new(initial_path, is_new_window, recover_slot),
            themes,
            chrome: ChromeModalsState::load(),
            images: ImageGallery::new(),
            animated: animated_image::AnimationUiState::new(),
            tasks: TaskManager::new(),
            task_ui: TaskUiState::default(),
            polygon_pending: None,
            path_edit: PathEditState::default(),
            placement_cursor: None,
            continuous_place_armed: false,
            scheduled: ScheduledUiState::default(),
            color_palette_ui: color_palette::ColorPaletteUiState::default(),
            ascii: AsciiEditState::new(),
            comic: ComicEditState::default(),
            copy_files: CopyFilesRuntime::new(),
            nodes,
            flow: flow::FlowEditState::new(cx.focus_handle(), cx.focus_handle()),
            gradient_edit: gradient_edit::GradientEditState::default(),
            place_search: place_search::PlaceSearchUi::default(),
            prompt_palette: prompt_palette::PromptPaletteState::default(),
            frame_join_epoch: 0,
            viewport_focus_restore: false,
            quick_look: None,
            asset_focus: None,
            path_cache: PathGeometryCache::new(),
            gradient_path_cache: crate::gradient_path_cache::GradientPathCanvasCache::new(),
            text_outline_cache: TextOutlineCache::new(),
            drag_poll: false,
            last_drag_sample: None,
            update: update::UpdateUiState::load(),
            ai,
            ai_nodes: ai_nodes::AiNodesRuntimeState::default(),
            ocr_nodes: ocr_nodes::OcrNodesRuntimeState::default(),
            text_translate: text_translate::TextTranslateState::default(),
            dialogs: dialogs::DialogQueue::default(),
            frame_sync: frame_sync::FrameSyncState::default(),
            custom_svg: custom_svg_ui::CustomSvgUiState::new(cx.focus_handle()),
            custom_png: custom_png_ui::CustomPngUiState::new(cx.focus_handle()),
            palette_library: palette_library_ui::PaletteLibraryUiState::new(cx.focus_handle()),
            emoji: emoji_ui::EmojiUiState::new(cx.focus_handle()),
            pip: pip::PipRuntimeState::default(),
            embed_link: embed_link::EmbedLinkUiState::new(cx.focus_handle()),
            dimension_linked: false,
            align: align::AlignUiState::default(),
            group_layers: group_layers::GroupLayersState::new(cx.focus_handle()),
            package_recovery: package_recovery::PackageRecoveryState::default(),
            node_group_ui: node_group_ui::NodeGroupUiState::default(),
            camera_motion: camera_motion::CameraMotionState::new(),
            live_bridge: live_bridge::LiveBridgeState::new(),
            render_sync: RenderSyncCache::default(),
        };
        editor.register_close_handler(window, cx);
        editor.register_window_activation_handler(window, cx);
        editor.start_live_bridge(cx);
        if !is_new_window {
            editor.start_startup_update_check(cx);
        }
        if editor.ai.plugin_schemas_stale() {
            editor.spawn_plugin_schema_sync(None, cx);
        }
        editor.sync_window_title(window);
        let bundled_fonts = rasterize::collect_bundled_fonts(cx);
        std::thread::spawn(move || {
            duckx_render::warm_up_text_engine(bundled_fonts);
        });
        editor
    }

    pub(crate) fn is_zoom_settling(&self) -> bool {
        self.render_sync
            .last_zoom_at
            .is_some_and(|t| t.elapsed() < ZOOM_SETTLE_DELAY)
    }

    pub(crate) fn note_zoom_interaction(&mut self, cx: &mut Context<Self>) {
        self.render_sync.last_zoom_at = Some(Instant::now());
        if self.render_sync.zoom_settle_scheduled {
            return;
        }
        self.render_sync.zoom_settle_scheduled = true;
        cx.spawn(async move |this, cx| {
            loop {
                let wait = this
                    .update(cx, |this, _| {
                        this.render_sync.last_zoom_at.and_then(|t| {
                            let elapsed = t.elapsed();
                            (elapsed < ZOOM_SETTLE_DELAY).then(|| ZOOM_SETTLE_DELAY - elapsed)
                        })
                    })
                    .ok()
                    .flatten();
                match wait {
                    Some(delay) => cx.background_executor().timer(delay).await,
                    None => {
                        let _ = this.update(cx, |this, cx| {
                            this.render_sync.zoom_settle_scheduled = false;
                            cx.notify();
                        });
                        break;
                    }
                }
            }
        })
        .detach();
    }

    pub(crate) fn is_comic_settling(&self) -> bool {
        self.render_sync
            .last_comic_interact_at
            .is_some_and(|t| t.elapsed() < COMIC_SETTLE_DELAY)
    }

    pub(crate) fn note_comic_interaction(&mut self, cx: &mut Context<Self>) {
        self.render_sync.last_comic_interact_at = Some(Instant::now());
        if self.render_sync.comic_settle_scheduled {
            return;
        }
        self.render_sync.comic_settle_scheduled = true;
        cx.spawn(async move |this, cx| {
            loop {
                let wait = this
                    .update(cx, |this, _| {
                        this.render_sync.last_comic_interact_at.and_then(|t| {
                            let elapsed = t.elapsed();
                            (elapsed < COMIC_SETTLE_DELAY).then(|| COMIC_SETTLE_DELAY - elapsed)
                        })
                    })
                    .ok()
                    .flatten();
                match wait {
                    Some(delay) => cx.background_executor().timer(delay).await,
                    None => {
                        let _ = this.update(cx, |this, cx| {
                            this.render_sync.comic_settle_scheduled = false;
                            cx.notify();
                        });
                        break;
                    }
                }
            }
        })
        .detach();
    }

    fn schedule_theme_override_flush(&mut self, cx: &mut Context<Self>) {
        if !self.themes.begin_override_flush_schedule() {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                let wait = this
                    .update(cx, |this, _| this.themes.next_override_flush_delay())
                    .ok()
                    .flatten();
                match wait {
                    Some(delay) => cx.background_executor().timer(delay).await,
                    None => {
                        let _ = this.update(cx, |this, _| {
                            this.themes.finish_override_flush_schedule();
                        });
                        break;
                    }
                }
            }
        })
        .detach();
    }

    fn publish_theme(&mut self, cx: &mut Context<Self>) {
        set_ui_theme(cx, self.themes.theme.clone(), Density::Desktop);
        self.notify_pip_windows_theme(cx);
        cx.notify();
    }

    fn on_theme_event(&mut self, event: ThemeEditorEvent, cx: &mut Context<Self>) {
        match self.themes.handle(event) {
            ThemeEffect::Refresh => {
                self.schedule_theme_override_flush(cx);
                self.publish_theme(cx);
            }
            ThemeEffect::Import => self.prompt_theme_import(cx),
            ThemeEffect::Export => self.prompt_theme_export(cx),
            ThemeEffect::OpenFolder => {
                if let Some(dir) = self.themes.user_dir() {
                    let _ = std::fs::create_dir_all(&dir);
                    cx.reveal_path(&dir);
                }
                cx.notify();
            }
        }
    }

    fn prompt_theme_import(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let rx = cx.update(|cx| {
                cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some("Import theme JSON".into()),
                })
            });
            let path = match picker_outcome(rx.await).map_picked(|paths| paths.into_iter().next()) {
                PickerOutcome::Picked(path) => path,
                PickerOutcome::Cancelled => return,
                PickerOutcome::Failed(message) => {
                    let _ = this.update(cx, |this, cx| this.report_picker_error(message, cx));
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| {
                if let Err(err) = this.themes.import_file(&path) {
                    this.doc_io.status = Some(err);
                }
                this.publish_theme(cx);
            });
        })
        .detach();
    }

    fn prompt_theme_export(&mut self, cx: &mut Context<Self>) {
        let (directory, suggested, theme) = self.themes.export_target();
        let _ = std::fs::create_dir_all(&directory);
        cx.spawn(async move |this, cx| {
            let rx = cx.update(|cx| cx.prompt_for_new_path(&directory, Some(&suggested)));
            let mut path = match picker_outcome(rx.await) {
                PickerOutcome::Picked(path) => path,
                PickerOutcome::Cancelled => return,
                PickerOutcome::Failed(message) => {
                    let _ = this.update(cx, |this, cx| this.report_picker_error(message, cx));
                    return;
                }
            };
            if path.extension().is_none() {
                path.set_extension("json");
            }
            let _ = this.update(cx, |this, cx| {
                if let Err(err) = this.themes.export_to(&path, theme) {
                    this.doc_io.status = Some(err);
                }
                this.publish_theme(cx);
            });
        })
        .detach();
    }

    pub(crate) fn commit_gesture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.polygon_pending.is_some() {
            self.apply_polygon_pending();
        }
        self.confirm_modal(window, cx);
        if let Some(Drag::Marquee(marquee)) = self.drag.take() {
            self.apply_marquee(marquee);
        }
        self.drag = None;
        self.last_drag_sample = None;
    }

    pub(crate) fn has_active_gesture(&self) -> bool {
        has_pending_gesture(&self.polygon_pending, &self.drag, &self.session)
    }

    pub(crate) fn close_transient_popovers(&mut self) {
        self.plugin_ui.close_popovers();
        self.picker = None;
        self.stroke_dash_open = None;
        self.text_bar.close_popovers();
        self.path_edit.close_popovers();
        self.snap.close_popovers();
        self.styles.close_popovers();
        self.bento.close();
        self.frame_sync.close_popovers();
        self.cancel_rectangle_from_bounds();
        self.scheduled.close_popovers();
        self.color_palette_ui.close_popovers();
        self.ascii.close_popovers();
        self.comic.close_popovers();
        self.nodes.close_popovers();
        self.ai_nodes.close_popovers();
        self.flow.close_popovers();
        self.gradient_edit.close_popovers();
        self.place_search.close();
        self.prompt_palette.close();
        self.custom_svg.close_popovers();
        self.custom_png.close_popovers();
        self.palette_library.close_popovers();
        self.embed_link.close_popovers();
        self.align.close_popovers();
        self.group_layers.close_popovers();
        self.package_recovery.close_popovers();
        self.node_group_ui.close_popovers();
    }

    pub(crate) fn clear_document_transient_state(&mut self) {
        if self.session.active_modal().is_some() {
            let _ = self.session.modal_cancel();
        }
        self.close_transient_popovers();
        self.drag = None;
        self.last_drag_sample = None;
        self.menu = None;
        self.polygon_pending = None;
        self.path_edit.reset();
        self.flow.reset();
        self.gradient_edit.reset();
        self.text_bar.reset();
        self.chrome.new_doc_modal_open = false;
        self.chrome.open_doc_modal_open = false;
        self.inline_edit.clear_scrolls();
        self.scheduled.reset();
        self.color_palette_ui.reset();
        self.ascii.reset();
        self.comic.clear();
        self.cancel_copy_files_modal_copy();
        self.copy_files.reset_document_state();
        self.cancel_output_image_place();
        self.nodes.reset();
        self.node_group_ui.reset();
        self.place_search.close();
        self.prompt_palette.close();
        self.frame_join_epoch = self.frame_join_epoch.wrapping_add(1);
        self.viewport_focus_restore = false;
        self.quick_look = None;
        self.asset_focus = None;
        self.placement_cursor = None;
        self.continuous_place_armed = false;
        self.last_paste = None;
        self.bento.close();
        self.cancel_rectangle_from_bounds();
        self.cancel_crop();
        self.cancel_flips();
        self.rasterize.cancel();
        self.cancel_text_extractions();
        self.cancel_plugin_tools();
        self.plugin_objects.reset();
        self.plugin_scripts.reset();
        self.plugin_hooks.reset();
        self.plugin_io.reset();
        self.plugin_ui.reset();
        self.text_translate.reset();
        self.prompt_palette.reset();
        self.ai_nodes.reset();
        self.ocr_nodes.reset();
        self.snap.reset();
        self.group_layers.reset();
        self.package_recovery.reset();
        self.task_ui.reset_document_state();
        self.path_cache.clear();
        self.gradient_path_cache.clear();
        self.text_outline_cache.clear();
        self.drop_text_edit();
        self.frame_sync.reset();
        self.render_sync.reset();
        self.images.invalidate_sync_cache();
        self.animated.reset();
        self.camera_motion.reset();
        self.live_bridge.clear_document_state();
        self.custom_svg.reset_transient();
        self.custom_png.reset_transient();
        self.palette_library.reset_transient();
        self.emoji.reset_transient();
        self.embed_link.reset();
    }

    pub(super) fn cancel_asset_placements(&mut self) {
        self.cancel_output_image_place();
        self.cancel_wire_duplicate();
        self.custom_svg.placing = None;
        self.custom_png.placing = None;
        self.palette_library.placing = None;
        self.emoji.placing = None;
    }

    pub(super) fn is_placing_asset(&self) -> bool {
        self.custom_svg.is_placing()
            || self.custom_png.is_placing()
            || self.emoji.is_placing()
            || self.palette_library.is_placing()
    }

    pub(crate) fn note_recent_document(&mut self, path: &Path) {
        self.chrome.recent_documents = recent_docs::record_and_save_recent_path(path);
        self.chrome.refresh_recent_existence();
    }

    pub(crate) fn open_new_window(
        &mut self,
        path: Option<PathBuf>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.flush_autosave_now(window, cx);
        if let Err(err) = crate::spawn_new_window(path.as_deref(), Some(window.bounds())) {
            self.show_toast(SnackbarKind::Error, err, cx);
        }
    }

    fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.frame_join_epoch = self.frame_join_epoch.wrapping_add(1);
        self.live_bridge.flush_playback();
        self.cancel_flips();
        self.cancel_crop();
        self.scheduled.close_popovers();
        self.color_palette_ui.close_popovers();
        self.bento.close();
        self.cancel_rectangle_from_bounds();
        if self.cancel_gradient_gesture() {
            cx.notify();
            return;
        }
        if self.cancel_flow_gesture() {
            cx.notify();
            return;
        }
        if self.inline_edit.target.is_some() {
            self.finish_text_edit(window, cx);
        }
        if cancel_pending_draft(&mut self.polygon_pending, &mut self.drag, &mut self.session) {
            self.focus.focus(window, cx);
            cx.notify();
            return;
        }
        if self.undo_pen_point() || self.session.undo() {
            if self.session.context().mode() == EditorMode::EditPath {
                self.sync_path_edit_after_history();
            }
            if self.session.context().mode() == EditorMode::EditAscii
                && self.active_ascii_id().is_none()
            {
                self.exit_ascii_edit_mode();
            }
            if self.session.context().mode() == EditorMode::EditComicGrid
                && self.active_comic_grid_id().is_none()
            {
                self.exit_comic_edit_mode();
            }
            self.sync_copy_files_after_document_mutation();
            self.reconcile_pip_windows(cx);
            cx.notify();
        }
    }

    fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.frame_join_epoch = self.frame_join_epoch.wrapping_add(1);
        self.live_bridge.flush_playback();
        self.cancel_flips();
        self.cancel_crop();
        self.scheduled.close_popovers();
        self.color_palette_ui.close_popovers();
        self.bento.close();
        self.cancel_rectangle_from_bounds();
        if self.inline_edit.target.is_some() {
            self.finish_text_edit(window, cx);
        }
        if self.gradient_edit.is_dragging()
            || self.flow.busy()
            || has_pending_gesture(&self.polygon_pending, &self.drag, &self.session)
        {
            return;
        }
        if self.redo_pen_point() || self.session.redo() {
            if self.session.context().mode() == EditorMode::EditPath {
                self.sync_path_edit_after_history();
            }
            if self.session.context().mode() == EditorMode::EditAscii
                && self.active_ascii_id().is_none()
            {
                self.exit_ascii_edit_mode();
            }
            if self.session.context().mode() == EditorMode::EditComicGrid
                && self.active_comic_grid_id().is_none()
            {
                self.exit_comic_edit_mode();
            }
            self.sync_copy_files_after_document_mutation();
            self.reconcile_pip_windows(cx);
            cx.notify();
        }
    }

    fn tool_id(&self) -> &'static str {
        self.session.context().tool().as_id()
    }

    pub(crate) fn set_tool(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.crop.is_open() {
            return;
        }
        if self.polygon_pending.is_some() {
            self.apply_polygon_pending();
        }
        if self.inline_edit.target.is_some() {
            self.finish_text_edit(window, cx);
        }
        self.cancel_gradient_gesture();
        self.cancel_flow_gesture();
        if self.session.active_modal().is_some() {
            let _ = self.session.modal_cancel();
        }
        self.drag = None;
        self.last_drag_sample = None;
        self.snap.reset();
        self.cancel_output_image_place();
        self.cancel_wire_duplicate();
        if id != "path" {
            self.path_edit.pen = None;
        }
        let next_tool = ToolKind::from_id(id).unwrap_or(ToolKind::Select);
        if !has_placement_preview(next_tool) {
            self.placement_cursor = None;
        }
        self.continuous_place_armed = false;
        if id == "draw" {
            self.draw_tool_mode = DrawToolMode::Pen;
        }
        self.close_transient_popovers();
        self.session.break_text_burst();
        if let Some(coming_soon) = match id {
            "table" => Some("Table"),
            _ => None,
        } {
            self.session.set_tool(ToolKind::Select);
            self.exit_path_edit();
            self.exit_ascii_edit_mode();
            self.exit_comic_edit_mode();
            self.show_toast(SnackbarKind::Info, format!("{coming_soon} coming soon"), cx);
            return;
        }
        let tool = ToolKind::from_id(id).unwrap_or(ToolKind::Select);
        self.session.set_tool(tool);
        if tool == ToolKind::Node {
            self.nodes.tool_mode = nodes::NodeToolMode::Idle;
            self.nodes.open_category = None;
            self.nodes.open_subcategory = None;
            self.nodes.addons_menu_open = false;
            self.nodes.pending_custom_node = None;
        }
        if tool == ToolKind::Path && self.selected_path().is_some() {
            self.exit_ascii_edit_mode();
            self.exit_comic_edit_mode();
            if self.session.context().mode() == EditorMode::EditPath {
                if !self.begin_continue_from_selected_endpoint(window, cx) {
                    self.path_edit.tool = PathEditTool::AddPoint;
                    self.path_edit.last_point_tool = PathPointTool::AddPoint;
                    self.path_edit.hover_insert = None;
                    self.path_edit.hover_continue_cursor = None;
                }
            } else {
                self.enter_path_edit(None);
            }
        } else {
            self.exit_path_edit();
            if tool != ToolKind::Select {
                self.exit_ascii_edit_mode();
                self.exit_comic_edit_mode();
                self.color_palette_ui.reorder_mode = None;
            }
        }
        cx.notify();
    }

    pub(crate) fn request_task_pump(&mut self, cx: &mut Context<Self>) {
        if self.task_ui.pump {
            return;
        }
        self.task_ui.pump = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(32))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.task_ui.pump = false;
                this.task_ui.anim_phase = (this.task_ui.anim_phase + 0.04).rem_euclid(1.0);
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn request_bake_pump(&mut self, cx: &mut Context<Self>) {
        if self.render_sync.bake_pump {
            return;
        }
        self.render_sync.bake_pump = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.render_sync.bake_pump = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn sync_image_decode_task(&mut self) {
        let doc = self.session.document();
        let images = &self.images;
        self.task_ui
            .pending_import_objects
            .retain(|id, asset| doc.object(*id).is_some() && !images.is_uploaded(*asset));

        let mut remaining_assets: HashSet<AssetId> = HashSet::new();
        for (_, object) in doc.iter_objects() {
            if let Some(Payload::Image(img)) = doc.payload(object.payload())
                && self.images.asset_loading_progress(img.asset).is_some()
            {
                remaining_assets.insert(img.asset);
            } else if let Some(Payload::AnimatedImage(anim)) = doc.payload(object.payload())
                && self
                    .animated
                    .gallery
                    .asset_loading_progress(anim.asset)
                    .is_some()
            {
                remaining_assets.insert(anim.asset);
            }
        }
        let remaining = remaining_assets.len();

        if remaining > 0 {
            if let Some(id) = self.task_ui.decode_task_id {
                self.task_ui.decode_task_total = self.task_ui.decode_task_total.max(remaining);
                let total = self.task_ui.decode_task_total.max(1);
                let done = total.saturating_sub(remaining);
                let progress = done as f32 / total as f32;
                self.tasks
                    .set_title(id, format!("Loading {total} image(s)"));
                self.tasks
                    .update_progress(id, Some(progress), Some(format!("{done} / {total}")));
            } else {
                let total = remaining;
                let (id, _) = self.tasks.start(
                    TaskKind::ImageDecode,
                    format!("Loading {total} image(s)"),
                    Some(format!("0 / {total}")),
                    Some(0.0),
                    true,
                );
                self.task_ui.decode_task_id = Some(id);
                self.task_ui.decode_task_total = total;
            }
        } else if let Some(id) = self.task_ui.decode_task_id.take() {
            let total = self.task_ui.decode_task_total;
            self.task_ui.decode_task_total = 0;
            self.tasks
                .complete(id, (total > 0).then(|| format!("{total} / {total}")));
        }
    }

    pub(crate) fn cancel_task(&mut self, task_id: TaskId, cx: &mut Context<Self>) {
        let Some(kind) = self.tasks.cancel(task_id) else {
            return;
        };
        match kind {
            TaskKind::ImageDecode => {
                self.images.cancel_pending_decodes();
                let mut remove_ids: Vec<ObjectId> = self
                    .task_ui
                    .pending_import_objects
                    .iter()
                    .filter(|(id, asset)| {
                        self.session.document().object(**id).is_some()
                            && !self.images.is_uploaded(**asset)
                    })
                    .map(|(id, _)| *id)
                    .collect();
                if remove_ids.is_empty() {
                    remove_ids = self
                        .session
                        .document()
                        .iter_objects()
                        .filter_map(|(id, _)| {
                            let Payload::Image(img) = self.session.document().object_payload(id)?
                            else {
                                return None;
                            };
                            (!self.images.is_uploaded(img.asset)).then_some(id)
                        })
                        .collect();
                }
                let removed = if remove_ids.is_empty() {
                    0
                } else if let OpResult::Done(n) =
                    self.session.exec(DeleteObjectIds { ids: remove_ids })
                {
                    n
                } else {
                    0
                };
                self.task_ui.pending_import_objects.clear();
                self.task_ui.decode_task_id = None;
                self.task_ui.decode_task_total = 0;
                self.tasks
                    .mark_cancelled(task_id, Some(format!("Removed {removed} pending image(s)")));
            }
            TaskKind::CopyFiles => {
                self.cancel_copy_files_modal_copy();
            }
            TaskKind::NodeCompute => {
                let _ = self.cancel_node_task(task_id, cx);
            }
            TaskKind::AssetDownload => {
                if self
                    .custom_png
                    .fluent_download
                    .as_ref()
                    .is_some_and(|dl| dl.task_id == task_id)
                {
                    self.custom_png.fluent_download = None;
                }
            }
            TaskKind::AiRequest => {
                self.cancel_text_translation_task(task_id);
                self.cancel_text_extraction_task(task_id);
                self.cancel_plugin_tool_task(task_id);
                self.plugin_scripts.cancel_task(task_id);
            }
            TaskKind::ImageImport | TaskKind::DocumentIo => {
                self.plugin_io.cancel_task(task_id);
            }
        }
        self.request_task_pump(cx);
        cx.notify();
    }

    pub(crate) fn cancel_all_tasks(&mut self, cx: &mut Context<Self>) {
        for id in self.tasks.cancellable_running_ids() {
            self.cancel_task(id, cx);
        }
    }

    fn resize_stage(&mut self, size: gpui::Size<gpui::Pixels>, cx: &mut Context<Self>) {
        let next = Vec2::new(size.width.as_f32().max(1.0), size.height.as_f32().max(1.0));
        let current = self.session.context().viewport().screen_size();
        if (next.x - current.x).abs() < 0.5 && (next.y - current.y).abs() < 0.5 {
            return;
        }
        self.session
            .context_mut()
            .viewport_mut()
            .set_screen_size(next);
        cx.notify();
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod win_pointer {
    use gpui::{Pixels, Point, Window, point, px};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    pub const VK_SHIFT: i32 = 0x10;
    pub const VK_CONTROL: i32 = 0x11;
    pub const VK_MENU: i32 = 0x12;
    const VK_LBUTTON: i32 = 0x01;
    const VK_RBUTTON: i32 = 0x02;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetAsyncKeyState(key: i32) -> i16;
        fn GetCursorPos(point: *mut WinPoint) -> i32;
        fn ScreenToClient(hwnd: *mut core::ffi::c_void, point: *mut WinPoint) -> i32;
    }

    #[repr(C)]
    struct WinPoint {
        x: i32,
        y: i32,
    }

    pub fn key_down(key: i32) -> bool {
        unsafe { GetAsyncKeyState(key) as u16 & 0x8000 != 0 }
    }

    pub fn left_down() -> bool {
        key_down(VK_LBUTTON)
    }

    pub fn right_down() -> bool {
        key_down(VK_RBUTTON)
    }

    /// Cursor in the same logical pixels as a GPUI mouse event.
    pub fn client_cursor(window: &Window) -> Option<Point<Pixels>> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return None;
        };
        let mut cursor = WinPoint { x: 0, y: 0 };
        unsafe {
            if GetCursorPos(&mut cursor) == 0 {
                return None;
            }
            if ScreenToClient(handle.hwnd.get() as *mut core::ffi::c_void, &mut cursor) == 0 {
                return None;
            }
        }
        let scale = window.scale_factor().max(0.01);
        Some(point(
            px(cursor.x as f32 / scale),
            px(cursor.y as f32 / scale),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_constrains_a_shape_drag_to_a_square() {
        let corner = drag_corner(Vec2::new(10.0, 20.0), Vec2::new(40.0, 30.0), true);
        assert_eq!(corner, Vec2::new(40.0, 50.0));
        let free = drag_corner(Vec2::new(10.0, 20.0), Vec2::new(40.0, 30.0), false);
        assert_eq!(free, Vec2::new(40.0, 30.0));
    }

    #[test]
    fn placed_box_supports_text_click_fallback_drag_box_and_min_extent() {
        // Plain click falls back to centered default size (150 x 50 for Text).
        let (pos, w, h) = placed_box(
            Vec2::new(100.0, 80.0),
            Vec2::new(101.0, 81.0),
            1.4,
            Text::DEFAULT_WIDTH,
            Text::DEFAULT_HEIGHT,
            false,
        );
        assert_eq!(w, 150.0);
        assert_eq!(h, 50.0);
        assert_eq!(pos, Vec2::new(26.0, 56.0));

        // Dragging a box uses the drawn top-left and dragged extents.
        let (pos, w, h) = placed_box(
            Vec2::new(200.0, 150.0),
            Vec2::new(80.0, 90.0),
            134.0,
            Text::DEFAULT_WIDTH,
            Text::DEFAULT_HEIGHT,
            false,
        );
        assert_eq!(pos, Vec2::new(80.0, 90.0));
        assert_eq!(w, 120.0);
        assert_eq!(h, 60.0);

        // Near-flat drag clamps to MIN_BOX_EXTENT (8.0) instead of collapsing to 0.
        let (_, w, h) = placed_box(
            Vec2::new(10.0, 20.0),
            Vec2::new(100.0, 22.0),
            90.0,
            Text::DEFAULT_WIDTH,
            Text::DEFAULT_HEIGHT,
            false,
        );
        assert_eq!(w, 90.0);
        assert_eq!(h, MIN_BOX_EXTENT);

        // Text preview draft builds a closed rectangular outline.
        let preview = draft_path(DraftKind::Text, POLYGON_SIDES, 120.0, 60.0);
        assert!(preview.primary_closed());
        assert_eq!(preview.primary_points().len(), 4);
        assert_eq!(preview.size(), Vec2::new(120.0, 60.0));
    }

    #[test]
    fn placed_box_from_center_mirrors_about_origin() {
        let (pos, w, h) = placed_box(
            Vec2::new(100.0, 80.0),
            Vec2::new(140.0, 100.0),
            44.7,
            RECT_W,
            RECT_H,
            true,
        );
        assert_eq!(w, 80.0);
        assert_eq!(h, 40.0);
        assert_eq!(pos, Vec2::new(60.0, 60.0));
    }

    #[test]
    fn placed_box_from_center_with_square_constraint_keeps_equal_sides() {
        let corner = drag_corner(Vec2::new(50.0, 50.0), Vec2::new(80.0, 60.0), true);
        assert_eq!(corner, Vec2::new(80.0, 80.0));
        let (pos, w, h) = placed_box(Vec2::new(50.0, 50.0), corner, 42.4, RECT_W, RECT_W, true);
        assert_eq!(w, 60.0);
        assert_eq!(h, 60.0);
        assert_eq!(pos, Vec2::new(20.0, 20.0));
    }

    #[test]
    fn shape_draft_from_center_gates_non_shape_kinds() {
        assert!(shape_draft_from_center(DraftKind::Rectangle, true));
        assert!(shape_draft_from_center(DraftKind::Ellipse, true));
        assert!(shape_draft_from_center(DraftKind::Polygon, true));
        assert!(!shape_draft_from_center(DraftKind::Text, true));
        assert!(!shape_draft_from_center(DraftKind::Rectangle, false));
    }

    #[test]
    fn dragging_a_draft_handle_mirrors_until_control() {
        let mut point = PathPoint::corner(Vec2::new(1.0, 2.0));
        let handle = Vec2::new(4.0, 0.0);
        set_draft_handle(&mut point, handle, false, true);
        assert_eq!(point.handle_out, Some(handle));
        assert_eq!(point.handle_in, Some(Vec2::new(-4.0, 0.0)));
        set_draft_handle(&mut point, Vec2::new(0.0, 3.0), true, false);
        assert_eq!(point.handle_in, Some(Vec2::new(0.0, 3.0)));
        assert_eq!(point.handle_out, Some(handle));
    }

    #[test]
    fn shift_or_control_toggles_a_point_in_the_edit_selection() {
        let p = |contour, index| PathPointRef { contour, index };
        let mut selected = vec![p(0, 1)];
        edit_point_selection(&mut selected, p(0, 1), true);
        assert!(selected.is_empty());
        edit_point_selection(&mut selected, p(0, 0), false);
        edit_point_selection(&mut selected, p(1, 2), true);
        assert_eq!(selected, vec![p(0, 0), p(1, 2)]);
        edit_point_selection(&mut selected, p(1, 2), false);
        assert_eq!(selected, vec![p(0, 0), p(1, 2)]);
    }

    #[test]
    fn shift_locks_an_anchor_move_to_one_axis() {
        let delta = anchor_delta(Vec2::new(0.0, 0.0), Vec2::new(4.0, 1.0), true);
        assert_eq!(delta, Vec2::new(4.0, 0.0));
    }

    #[test]
    fn a_draft_handle_is_hit_before_its_anchor() {
        let point = PathPoint {
            anchor: Vec2::new(0.0, 0.0),
            handle_in: None,
            handle_out: Some(Vec2::new(30.0, 0.0)),
        };
        let identity = |at: Vec2| at;
        assert_eq!(
            hit_draft_handle(&[point], Vec2::new(30.0, 0.0), identity),
            Some((0, false))
        );
        assert_eq!(
            hit_draft_anchor(&[point], Vec2::new(0.0, 0.0), identity),
            Some(0)
        );
    }

    #[test]
    fn a_long_straight_edge_is_hit_between_its_samples() {
        let outline = CanvasOutline::single(
            vec![
                gpui_duckx::CanvasOutlinePoint {
                    anchor: point(px(0.0), px(0.0)),
                    handle_in: None,
                    handle_out: None,
                },
                gpui_duckx::CanvasOutlinePoint {
                    anchor: point(px(400.0), px(0.0)),
                    handle_in: None,
                    handle_out: None,
                },
            ],
            false,
        );
        let hit = hit_outline_segment(&outline, 0, Vec2::new(200.0, 4.0));
        assert_eq!(hit.map(|(index, _)| index), Some(0));
    }

    #[test]
    fn undo_discards_pending_polygon_without_undoing_previous_delete() {
        let mut session = Session::new(Vec2::new(1.0, 1.0));
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Rect 1".to_string(),
            object: NewObject::Path(VectorPath::rectangle(100.0, 80.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("expected AddObject to succeed");
        };
        assert_eq!(session.document().object_count(), 1);

        session.select_only(id);
        assert!(session.exec(DeleteObjects).is_done());
        assert_eq!(session.document().object_count(), 0);
        assert!(session.history().can_undo());

        let mut polygon_pending = Some(PolygonPending {
            translation: Vec2::new(10.0, 20.0),
            width: 120.0,
            height: 120.0,
            sides: POLYGON_SIDES,
            keep_tool: false,
        });
        let mut drag = None;

        assert!(has_pending_gesture(&polygon_pending, &drag, &session));
        assert!(cancel_pending_draft(
            &mut polygon_pending,
            &mut drag,
            &mut session
        ));
        assert!(polygon_pending.is_none());
        assert!(!has_pending_gesture(&polygon_pending, &drag, &session));
        assert_eq!(session.document().object_count(), 0);
        assert!(session.history().can_undo());

        // Second undo falls through to session history and restores the deleted object.
        assert!(!cancel_pending_draft(
            &mut polygon_pending,
            &mut drag,
            &mut session
        ));
        assert!(session.undo());
        assert_eq!(session.document().object_count(), 1);
    }

    #[test]
    fn undo_cancels_pending_polygon_even_when_history_is_empty() {
        let mut session = Session::new(Vec2::new(1.0, 1.0));
        assert!(!session.history().can_undo());
        assert!(!session.is_dirty());

        let mut polygon_pending = Some(PolygonPending {
            translation: Vec2::new(10.0, 20.0),
            width: 120.0,
            height: 120.0,
            sides: POLYGON_SIDES,
            keep_tool: false,
        });
        let mut drag = None;

        assert!(has_pending_gesture(&polygon_pending, &drag, &session));
        assert!(cancel_pending_draft(
            &mut polygon_pending,
            &mut drag,
            &mut session
        ));
        assert!(polygon_pending.is_none());
        assert!(!has_pending_gesture(&polygon_pending, &drag, &session));
        assert!(!session.is_dirty());
    }

    #[test]
    fn pending_polygon_preview_applies_recent_style_and_radius() {
        let mut recent = RecentStyles::default();
        recent.shapes.fill = duckx_core::Paint::Solid(Rgba::new(0.8, 0.2, 0.6, 0.5));
        recent.shapes.stroke = duckx_core::Paint::Solid(Rgba::new(0.1, 0.2, 0.3, 1.0));
        recent.shapes.border_width = 3.5;
        recent.shapes.border_dashed = true;
        recent.shapes.border_dash_length = 9.0;
        recent.shapes.border_dash_gap = 5.0;
        recent.shapes.radius = 8.0;

        let mut path = VectorPath::polygon(6, 120.0, 120.0);
        recent.apply_to_path(&mut path);

        let mut viewport = duckx_core::Viewport::new(Vec2::new(800.0, 600.0));
        viewport.zoom_at(Vec2::new(400.0, 300.0), 2.0);
        let shape = styled_path_shape(
            "polygon-pending",
            Transform2D {
                translation: Vec2::new(10.0, 20.0),
                ..Transform2D::IDENTITY
            },
            &path,
            path.size(),
            viewport,
            Color::TRANSPARENT,
        );

        assert_eq!(shape.fill, ui_color(recent.shapes.fill.representative_rgba()));
        assert_eq!(shape.stroke, ui_color(recent.shapes.stroke.representative_rgba()));
        assert_eq!(shape.stroke_width, px(7.0));
        assert!(shape.stroke_dashed);
        assert_eq!(shape.dash_length, px(18.0));
        assert_eq!(shape.dash_gap, px(10.0));
        let outline = shape.outline.expect("polygon preview should have outline");
        assert!(outline.contours[0].closed);
        assert!(outline.contours[0].points.len() > 6);
    }

    #[test]
    fn todo_placement_bounds_match_plain_click_placed_box() {
        let mut viewport = duckx_core::Viewport::new(Vec2::new(1200.0, 800.0));
        viewport.pan_by_screen(Vec2::new(40.0, -25.0));
        viewport.zoom_at(Vec2::new(300.0, 200.0), 1.5);

        let cursor = Vec2::new(640.0, 420.0);
        let world_cursor = viewport.screen_to_world(cursor);
        let (box_pos, box_w, box_h) = placed_box(
            world_cursor,
            world_cursor,
            0.0,
            TodoList::DEFAULT_WIDTH,
            TodoList::default_height(),
            false,
        );
        let projected_origin = viewport.world_to_screen(box_pos);
        let zoom = viewport.zoom();
        let preview = centered_placement_bounds(
            cursor,
            Vec2::new(TodoList::DEFAULT_WIDTH, TodoList::default_height()),
            zoom,
        );

        assert!((preview.origin.x.as_f32() - projected_origin.x).abs() < 1e-3);
        assert!((preview.origin.y.as_f32() - projected_origin.y).abs() < 1e-3);
        assert!((preview.size.width.as_f32() - box_w * zoom).abs() < 1e-3);
        assert!((preview.size.height.as_f32() - box_h * zoom).abs() < 1e-3);
    }

    #[test]
    fn document_tools_have_placement_preview_and_matching_centered_bounds() {
        assert!(has_placement_preview(ToolKind::Code));
        assert!(has_placement_preview(ToolKind::Markdown));
        assert!(has_placement_preview(ToolKind::TodoList));
        assert!(!has_placement_preview(ToolKind::Select));
        assert!(!has_placement_preview(ToolKind::Rectangle));

        let mut viewport = duckx_core::Viewport::new(Vec2::new(1200.0, 800.0));
        viewport.pan_by_screen(Vec2::new(40.0, -25.0));
        viewport.zoom_at(Vec2::new(300.0, 200.0), 1.5);

        let cursor = Vec2::new(640.0, 420.0);
        let world_cursor = viewport.screen_to_world(cursor);
        let zoom = viewport.zoom();

        for (default_w, default_h) in [
            (CodeBlock::DEFAULT_WIDTH, CodeBlock::DEFAULT_HEIGHT),
            (Markdown::DEFAULT_WIDTH, Markdown::DEFAULT_HEIGHT),
        ] {
            let (box_pos, box_w, box_h) =
                placed_box(world_cursor, world_cursor, 0.0, default_w, default_h, false);
            let projected_origin = viewport.world_to_screen(box_pos);
            let preview = centered_placement_bounds(cursor, Vec2::new(default_w, default_h), zoom);

            assert!((preview.origin.x.as_f32() - projected_origin.x).abs() < 1e-3);
            assert!((preview.origin.y.as_f32() - projected_origin.y).abs() < 1e-3);
            assert!((preview.size.width.as_f32() - box_w * zoom).abs() < 1e-3);
            assert!((preview.size.height.as_f32() - box_h * zoom).abs() < 1e-3);
        }
    }

    #[test]
    fn settings_button_toggles_the_settings_window() {
        let geometry = ModalGeometry::new(point(px(12.0), px(24.0)), size(px(480.0), px(360.0)));
        let mut chrome = ChromeModalsState {
            settings_open: false,
            settings_geometry: Some(geometry),
            new_doc_modal_open: true,
            new_doc_recent_scroll: ScrollHandle::new(),
            open_doc_modal_open: true,
            open_doc_recent_scroll: ScrollHandle::new(),
            recent_documents: Vec::new(),
            recent_exists: Vec::new(),
            recovery_entries: Vec::new(),
            recovery_modal_open: false,
            recovery_modal_scroll: ScrollHandle::new(),
            assets_open: false,
            assets_tab: AssetsTab::Assets,
            toast: None,
            toast_seq: 0,
        };

        chrome.toggle_settings();
        assert!(chrome.settings_open);
        assert!(!chrome.new_doc_modal_open);
        assert!(!chrome.open_doc_modal_open);
        assert_eq!(chrome.settings_geometry, Some(geometry));

        chrome.toggle_settings();
        assert!(!chrome.settings_open);
        assert_eq!(chrome.settings_geometry, Some(geometry));

        chrome.toggle_settings();
        assert!(chrome.settings_open);
        assert!(!chrome.new_doc_modal_open);
        assert!(!chrome.open_doc_modal_open);
        assert_eq!(chrome.settings_geometry, Some(geometry));
    }
}
