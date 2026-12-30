//! Desktop canvas page: transparent title strip with file actions and the document name, full-height tool sidebar, canvas stage, bottom zoom button, optional right-edge Assets column, and an object-bar slot.
//!
//! Layout lives here so an application does not assemble the work surface itself.
//! The workspace still holds no document. The parent supplies shapes, the active
//! tool id, and callbacks.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnimationExt as _, AnyElement, App, Bounds, Edges, Entity, FocusHandle, Font, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, Pixels, Point, RenderOnce, SharedString, Size,
    StatefulInteractiveElement, Styled, TextRun, Window, canvas, div, point, px, relative, size,
};
use gpui_duckx_primitives::{
    Button, DEFAULT_SLIDE_DISTANCE_PX, Frame, IconVariant, PopoverPlacement, SlideDirection,
    Submenu, SubmenuAction, SubmenuItem, Text, Tooltip, enter_animation, enter_slide_offset,
    motion_duration, resolve_theme, to_hsla, use_presence, with_enter_motion,
    with_presence_motion,
};
use gpui_duckx_theme::{
    Density, FrameTier, MotionDuration, TextSize, Theme, UI_FONT_FAMILY, layout,
};

use crate::canvas::{
    CanvasGrid, CanvasPointer, CanvasShape, CanvasStage, PointerButton, pointer_at,
};
use crate::modals::{AssetsReopenButton, RecentDocumentEntry};
use crate::object_bar::ObjectBar;
use crate::selection::{ScaleHandle, SelectionMarquee, SelectionOverlay, box_corners};
use crate::title_bar::WindowTitleBar;
use crate::tool_dock::ToolDock;

/// Which endpoint of a selected line was grabbed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CanvasLineEndpoint {
    Start,
    End,
}

/// One bookmark row displayed inside the sidebar Bookmark popup list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookmarkEntry {
    pub id: SharedString,
    pub label: SharedString,
}

impl BookmarkEntry {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
        }
    }
}

/// One selection box (or line segment) in stage-local pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasSelection {
    pub id: SharedString,
    pub origin: Point<Pixels>,
    pub size: Size<Pixels>,
    pub rotation_degrees: f32,
    /// When `false`, hides the resize/scale handles on the selection overlay.
    pub resizable: bool,
    /// When `false`, hides the rotation handle and stem on the selection overlay.
    pub rotatable: bool,
    /// When `false`, hides the single-selection bounding-box outline (e.g., for
    /// objects that already render their own active/selected border).
    pub show_outline: bool,
    /// Stage-local endpoints `(start, end)` when this selection is a line/arrow.
    pub line_endpoints: Option<(Point<Pixels>, Point<Pixels>)>,
}

/// Shift, Control, and Alt held during a handle or move drag. Control is VK_CONTROL, not Command.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GestureKeys {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
}

/// A pointer-down on the canvas page. Move and up follow as stage-local points.
#[derive(Clone, Debug, PartialEq)]
pub enum CanvasGesture {
    /// Click on the stage, including a shape hit when the selection chrome is not covering it.
    Pointer(CanvasPointer),
    /// Press on a selected shape's body. A later move starts a translate.
    Move {
        id: SharedString,
        at: Point<Pixels>,
        shift: bool,
        alt: bool,
        /// `2` or more is a double-click on the shape body.
        click_count: usize,
    },
    Scale {
        id: SharedString,
        handle: ScaleHandle,
        at: Point<Pixels>,
    },
    Rotate {
        id: SharedString,
        at: Point<Pixels>,
    },
    LineEndpoint {
        id: SharedString,
        endpoint: CanvasLineEndpoint,
        at: Point<Pixels>,
    },
    /// Scale handle drag on the unified multi-selection bounding box (`selections.len() > 1`).
    GroupScale {
        handle: ScaleHandle,
        at: Point<Pixels>,
    },
    /// Rotation handle drag on the unified multi-selection bounding box (`selections.len() > 1`).
    GroupRotate {
        at: Point<Pixels>,
    },
}

/// The desktop editor page.
#[derive(IntoElement)]
pub struct CanvasWorkspace {
    title: SharedString,
    #[allow(dead_code)]
    subtitle: Option<SharedString>,
    dirty: bool,
    interactive_window_controls: bool,
    settings_open: bool,
    search_open: bool,
    active_tool: SharedString,
    shapes: Vec<CanvasShape>,
    backdrop_split: Option<usize>,
    selections: Vec<CanvasSelection>,
    bookmarks: Vec<BookmarkEntry>,
    recent_files: Vec<RecentDocumentEntry>,
    /// Rubber-band rectangle in stage pixels, painted while the select tool is dragging empty space.
    marquee: Option<Bounds<Pixels>>,
    grid: Option<CanvasGrid>,
    zoom: Option<f32>,
    on_zoom_reset: Option<RcAction>,
    /// Optional control rendered immediately left of the bottom zoom pill (e.g. Snap).
    zoom_leading: Option<AnyElement>,
    /// Optional control rendered immediately right of the bottom zoom pill (e.g. Node wires toggle).
    zoom_trailing: Option<AnyElement>,
    /// Optional control on the bottom-left of the canvas, just right of the tool dock (e.g. dimensions).
    bottom_left: Option<AnyElement>,
    stage_size: Size<Pixels>,
    object_bar: Option<AnyElement>,
    follow_object_bar: Option<ObjectBar>,
    on_tool: Option<RcTool>,
    on_bookmark_select: Option<RcTool>,
    on_open_recent: Option<RcTool>,
    on_open_recent_in_new_window: Option<RcTool>,
    on_pointer_down: Option<RcPointer>,
    on_pointer_move: Option<RcPointer>,
    on_pointer_up: Option<RcPointer>,
    on_scroll: Option<RcScroll>,
    on_pan_start: Option<RcPointOnly>,
    on_pan: Option<RcPan>,
    on_pan_end: Option<RcAction>,
    on_gesture_down: Option<RcGesture>,
    on_gesture_move: Option<RcPoint>,
    on_gesture_up: Option<RcPoint>,
    on_stage_resize: Option<RcResize>,
    on_files_dropped: Option<RcFiles>,
    on_delete: Option<RcAction>,
    on_escape: Option<RcAction>,
    on_confirm: Option<RcAction>,
    on_toggle_edit: Option<RcAction>,
    on_copy_style: Option<RcAction>,
    on_paste_style: Option<RcAction>,
    on_copy: Option<RcAction>,
    on_cut: Option<RcAction>,
    on_paste: Option<RcAction>,
    on_paste_in_place: Option<RcAction>,
    on_duplicate: Option<RcAction>,
    on_duplicate_with_wires: Option<RcAction>,
    on_key_down: Option<RcKeyDown>,
    #[allow(dead_code)]
    can_undo: bool,
    #[allow(dead_code)]
    can_redo: bool,
    on_undo: Option<RcAction>,
    on_redo: Option<RcAction>,
    on_new: Option<RcAction>,
    on_new_window: Option<RcAction>,
    on_open: Option<RcAction>,
    on_open_recovery: Option<RcAction>,
    recovery_count: usize,
    on_save: Option<RcAction>,
    on_save_as: Option<RcAction>,
    on_settings: Option<RcAction>,
    on_search: Option<RcAction>,
    on_prompt_palette: Option<RcAction>,
    window_controls_leading: Option<AnyElement>,
    assets: Option<AnyElement>,
    on_open_assets: Option<RcAction>,
    snackbar: Option<AnyElement>,
    bottom_right: Option<AnyElement>,
    overlay: Option<AnyElement>,
    dialog: Option<AnyElement>,
    /// Stage-local layer painted above shapes and selection chrome.
    stage_overlay: Option<AnyElement>,
    focus: Option<FocusHandle>,
    theme: Option<Theme>,
    density: Option<Density>,
}

type RcTool = std::rc::Rc<dyn Fn(SharedString, &mut Window, &mut App)>;
type RcPointer = std::rc::Rc<dyn Fn(CanvasPointer, &mut Window, &mut App)>;
type RcScroll = std::rc::Rc<dyn Fn(Point<Pixels>, f32, &mut Window, &mut App)>;
type RcPointOnly = std::rc::Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;
type RcPan = std::rc::Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;
type RcGesture = std::rc::Rc<dyn Fn(CanvasGesture, &mut Window, &mut App)>;
type RcPoint = std::rc::Rc<dyn Fn(Point<Pixels>, GestureKeys, &mut Window, &mut App)>;
type RcResize = std::rc::Rc<dyn Fn(Size<Pixels>, &mut Window, &mut App)>;
type RcFiles = std::rc::Rc<dyn Fn(Point<Pixels>, Vec<std::path::PathBuf>, &mut Window, &mut App)>;
type RcAction = std::rc::Rc<dyn Fn(&mut Window, &mut App)>;
type RcKeyDown = std::rc::Rc<dyn Fn(&KeyDownEvent, &mut Window, &mut App) -> bool>;

#[derive(Debug, PartialEq, Eq)]
enum PageCommand {
    Undo,
    Redo,
    New,
    NewWindow,
    Open,
    Save,
    SaveAs,
    PromptPalette,
    ResetZoom,
    SelectTool,
    ImageTool,
    TextTool,
    RectTool,
    EllipseTool,
    PolygonTool,
    PathTool,
    DrawTool,
    LineTool,
    CodeTool,
    MarkdownTool,
    BookmarkTool,
    NodeTool,
    Confirm,
    Delete,
    Escape,
    ToggleEdit,
    CopyStyle,
    PasteStyle,
    Copy,
    Cut,
    Paste,
    PasteInPlace,
    Duplicate,
    DuplicateWithWires,
}

/// Computes the safe viewport insets inside `CanvasWorkspace` clearing `WindowTitleBar`,
/// `ToolDock`, optional top-docked `ObjectBar`, right-edge `AssetsPanel` / `AssetsReopenButton`,
/// and the bottom zoom control.
pub fn canvas_safe_insets(
    theme: &Theme,
    density: Density,
    has_docked_object_bar: bool,
    has_assets_panel: bool,
    has_assets_reopen: bool,
    has_zoom: bool,
) -> Edges<Pixels> {
    let gap = layout::CHROME_GAP;
    let sizes = density.sizes();
    let dock_w = layout::tool_dock_width(theme.frame.large.padding, sizes.icon_button);
    let title_h = match density {
        Density::Desktop => layout::title_bar_height(),
        Density::Touch => sizes.bar + gap * 2.0,
    };
    let top = if has_docked_object_bar {
        let docked_h = (sizes.button_sm + 2.0 * (theme.frame.medium.padding + 1.0)).max(sizes.bar);
        px(title_h + docked_h + gap)
    } else {
        px(title_h)
    };
    let left = px(dock_w + gap * 2.0);
    let right = if has_assets_panel {
        px(layout::ASSETS_PANEL_WIDTH)
    } else if has_assets_reopen {
        px(gap + sizes.button_sm + gap)
    } else {
        px(gap)
    };
    let bottom = if has_zoom {
        px(gap + sizes.button_sm + gap)
    } else {
        px(gap)
    };
    Edges {
        top,
        right,
        bottom,
        left,
    }
}

fn selection_union_bounds(selections: &[CanvasSelection]) -> Option<Bounds<Pixels>> {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut any = false;
    for sel in selections {
        if let Some((a, b)) = sel.line_endpoints {
            for pt in [a, b] {
                let x = pt.x.as_f32();
                let y = pt.y.as_f32();
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
                any = true;
            }
            continue;
        }
        for corner in box_corners(sel.size.width, sel.size.height, sel.rotation_degrees) {
            let x = (sel.origin.x + corner.x).as_f32();
            let y = (sel.origin.y + corner.y).as_f32();
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
            any = true;
        }
    }
    any.then(|| {
        Bounds::new(
            point(px(min_x), px(min_y)),
            size(px(max_x - min_x), px(max_y - min_y)),
        )
    })
}

fn zoom_control(
    zoom: f32,
    on_reset: Option<RcAction>,
    leading: Option<AnyElement>,
    trailing: Option<AnyElement>,
    theme: Theme,
    density: Density,
) -> impl IntoElement {
    let label = format!("{:.0}%", zoom.max(0.0) * 100.0);
    let mut button = Button::new(label)
        .id("canvas-zoom")
        .small()
        .icon("zoom-reset")
        .tooltip("Reset Zoom")
        .tooltip_shortcut("Ctrl+0")
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_reset {
        button = button.on_click(move |window, cx| cb(window, cx));
    }
    let gap = px(theme.frame.gap(FrameTier::Small));
    let mut row = div().flex().flex_row().items_center().gap(gap);
    if let Some(leading) = leading {
        row = row.child(leading);
    }
    row = row.child(button);
    if let Some(trailing) = trailing {
        row = row.child(trailing);
    }
    div()
        .absolute()
        .bottom(px(layout::CHROME_GAP))
        .left(relative(0.5))
        .w(px(0.0))
        .flex()
        .justify_center()
        .child(row)
}

impl CanvasWorkspace {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            subtitle: None,
            dirty: false,
            interactive_window_controls: true,
            settings_open: false,
            search_open: false,
            active_tool: "select".into(),
            shapes: Vec::new(),
            backdrop_split: None,
            selections: Vec::new(),
            bookmarks: Vec::new(),
            recent_files: Vec::new(),
            marquee: None,
            grid: None,
            zoom: None,
            on_zoom_reset: None,
            zoom_leading: None,
            zoom_trailing: None,
            bottom_left: None,
            stage_size: Size {
                width: px(0.0),
                height: px(0.0),
            },
            object_bar: None,
            follow_object_bar: None,
            on_tool: None,
            on_bookmark_select: None,
            on_open_recent: None,
            on_open_recent_in_new_window: None,
            on_pointer_down: None,
            on_pointer_move: None,
            on_pointer_up: None,
            on_scroll: None,
            on_pan_start: None,
            on_pan: None,
            on_pan_end: None,
            on_gesture_down: None,
            on_gesture_move: None,
            on_gesture_up: None,
            on_stage_resize: None,
            on_files_dropped: None,
            on_delete: None,
            on_escape: None,
            on_confirm: None,
            on_toggle_edit: None,
            on_copy_style: None,
            on_paste_style: None,
            on_copy: None,
            on_cut: None,
            on_paste: None,
            on_paste_in_place: None,
            on_duplicate: None,
            on_duplicate_with_wires: None,
            on_key_down: None,
            can_undo: false,
            can_redo: false,
            on_undo: None,
            on_redo: None,
            on_new: None,
            on_new_window: None,
            on_open: None,
            on_open_recovery: None,
            recovery_count: 0,
            on_save: None,
            on_save_as: None,
            on_settings: None,
            on_search: None,
            on_prompt_palette: None,
            window_controls_leading: None,
            assets: None,
            on_open_assets: None,
            snackbar: None,
            bottom_right: None,
            overlay: None,
            dialog: None,
            stage_overlay: None,
            focus: None,
            theme: None,
            density: None,
        }
    }

    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn dirty(mut self, dirty: bool) -> Self {
        self.dirty = dirty;
        self
    }

    pub fn interactive_window_controls(mut self, enabled: bool) -> Self {
        self.interactive_window_controls = enabled;
        self
    }

    pub fn active_tool(mut self, tool: impl Into<SharedString>) -> Self {
        self.active_tool = tool.into();
        self
    }

    pub fn shapes(mut self, shapes: Vec<CanvasShape>) -> Self {
        self.shapes = shapes;
        self
    }

    pub fn backdrop_split(mut self, split: Option<usize>) -> Self {
        self.backdrop_split = split;
        self
    }

    pub fn selections(mut self, selections: Vec<CanvasSelection>) -> Self {
        self.selections = selections;
        self
    }

    /// Stage-local rubber band for the select tool. `None` hides it.
    pub fn marquee(mut self, bounds: Option<Bounds<Pixels>>) -> Self {
        self.marquee = bounds;
        self
    }

    pub fn grid(mut self, grid: Option<CanvasGrid>) -> Self {
        self.grid = grid;
        self
    }

    /// Current camera zoom. `1.0` reads as 100%. Shown as a Small button at the bottom of the page.
    pub fn zoom(mut self, zoom: f32) -> Self {
        self.zoom = Some(zoom);
        self
    }

    /// Click or Ctrl/Cmd+0. The parent resets the camera; this control does not own a viewport.
    pub fn on_zoom_reset(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_zoom_reset = Some(std::rc::Rc::new(cb));
        self
    }

    /// Places a control immediately left of the bottom-center zoom pill.
    pub fn zoom_leading(mut self, el: impl IntoElement) -> Self {
        self.zoom_leading = Some(el.into_any_element());
        self
    }

    /// Places a control immediately right of the bottom-center zoom pill.
    pub fn zoom_trailing(mut self, el: impl IntoElement) -> Self {
        self.zoom_trailing = Some(el.into_any_element());
        self
    }

    /// Places a control at the bottom-left of the page, inset past the tool dock.
    ///
    /// Sits on the same row as the zoom pill. The parent owns what it shows.
    pub fn bottom_left(mut self, el: impl IntoElement) -> Self {
        self.bottom_left = Some(el.into_any_element());
        self
    }

    /// Size the parent already applied to its camera. Skips the resize callback when it matches.
    pub fn stage_size(mut self, size: Size<Pixels>) -> Self {
        self.stage_size = size;
        self
    }

    pub fn object_bar(mut self, bar: impl IntoElement) -> Self {
        self.object_bar = Some(bar.into_any_element());
        self
    }

    /// Floating `ObjectBar` anchored near the active object inside the unobstructed canvas safe area.
    /// Can be used alongside `.object_bar(...)` when an object needs both docked and follow bars.
    pub fn follow_object_bar(mut self, bar: ObjectBar) -> Self {
        self.follow_object_bar = Some(bar);
        self
    }

    pub fn on_tool(mut self, cb: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_tool = Some(std::rc::Rc::new(cb));
        self
    }

    /// Bookmark entries displayed inside the sidebar Bookmark popup list.
    pub fn bookmarks(mut self, bookmarks: impl IntoIterator<Item = BookmarkEntry>) -> Self {
        self.bookmarks = bookmarks.into_iter().collect();
        self
    }

    /// Fires with the bookmark id when a row is clicked in the sidebar Bookmark popup list.
    pub fn on_bookmark_select(
        mut self,
        cb: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_bookmark_select = Some(std::rc::Rc::new(cb));
        self
    }

    /// Recent documents rendered as quick-open pills beside the top-bar file actions.
    pub fn recent_files(mut self, entries: impl IntoIterator<Item = RecentDocumentEntry>) -> Self {
        self.recent_files = entries.into_iter().collect();
        self
    }

    /// Fires with the entry `id` when a pill in the top-bar recent files strip is clicked.
    pub fn on_open_recent(
        mut self,
        cb: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_recent = Some(std::rc::Rc::new(cb));
        self
    }

    pub fn on_open_recent_in_new_window(
        mut self,
        cb: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_recent_in_new_window = Some(std::rc::Rc::new(cb));
        self
    }

    pub fn on_pointer_down(
        mut self,
        cb: impl Fn(CanvasPointer, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_pointer_down = Some(std::rc::Rc::new(cb));
        self
    }

    pub fn on_pointer_move(
        mut self,
        cb: impl Fn(CanvasPointer, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_pointer_move = Some(std::rc::Rc::new(cb));
        self
    }

    pub fn on_pointer_up(
        mut self,
        cb: impl Fn(CanvasPointer, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_pointer_up = Some(std::rc::Rc::new(cb));
        self
    }

    /// Wheel over the canvas. `cursor` is stage-local. Positive `delta` zooms in.
    pub fn on_scroll(
        mut self,
        cb: impl Fn(Point<Pixels>, f32, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_scroll = Some(std::rc::Rc::new(cb));
        self
    }

    /// Middle-button press on the stage. `cursor` is stage-local.
    pub fn on_pan_start(
        mut self,
        cb: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_pan_start = Some(std::rc::Rc::new(cb));
        self
    }

    /// Middle-button drag, in screen pixels.
    pub fn on_pan(mut self, cb: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static) -> Self {
        self.on_pan = Some(std::rc::Rc::new(cb));
        self
    }

    /// Middle-button release on or outside the stage.
    pub fn on_pan_end(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_pan_end = Some(std::rc::Rc::new(cb));
        self
    }

    pub fn on_gesture_down(
        mut self,
        cb: impl Fn(CanvasGesture, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_gesture_down = Some(std::rc::Rc::new(cb));
        self
    }

    pub fn on_gesture_move(
        mut self,
        cb: impl Fn(Point<Pixels>, GestureKeys, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_gesture_move = Some(std::rc::Rc::new(cb));
        self
    }

    pub fn on_gesture_up(
        mut self,
        cb: impl Fn(Point<Pixels>, GestureKeys, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_gesture_up = Some(std::rc::Rc::new(cb));
        self
    }

    /// OS file drop on the stage. The point is stage-local.
    pub fn on_files_dropped(
        mut self,
        cb: impl Fn(Point<Pixels>, Vec<std::path::PathBuf>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_files_dropped = Some(std::rc::Rc::new(cb));
        self
    }

    pub fn on_stage_resize(
        mut self,
        cb: impl Fn(Size<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_stage_resize = Some(std::rc::Rc::new(cb));
        self
    }

    /// Delete, Backspace, and X while the page focus handle is focused.
    ///
    /// The same keys still delete when a focused child such as a Dropdown leaves
    /// the keystroke unconsumed. Focused text fields keep the keys for editing.
    /// An open overlay or dialog keeps this child-focus path from firing.
    pub fn on_delete(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_delete = Some(std::rc::Rc::new(cb));
        self
    }

    /// Escape while the page focus handle is focused.
    pub fn on_escape(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_escape = Some(std::rc::Rc::new(cb));
        self
    }

    /// Enter while the page focus handle is focused. The pen uses this to finish an open path.
    pub fn on_confirm(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_confirm = Some(std::rc::Rc::new(cb));
        self
    }

    /// Tab while the page focus handle is focused. A selected path uses this to enter or leave edit mode.
    pub fn on_toggle_edit(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle_edit = Some(std::rc::Rc::new(cb));
        self
    }

    /// Ctrl/Cmd+Alt+C while the page focus handle is focused.
    pub fn on_copy_style(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_copy_style = Some(std::rc::Rc::new(cb));
        self
    }

    /// Ctrl/Cmd+Alt+V while the page focus handle is focused.
    pub fn on_paste_style(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_paste_style = Some(std::rc::Rc::new(cb));
        self
    }

    /// Ctrl/Cmd+C while the page focus handle is focused.
    pub fn on_copy(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_copy = Some(std::rc::Rc::new(cb));
        self
    }

    /// Ctrl/Cmd+X while the page focus handle is focused.
    pub fn on_cut(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_cut = Some(std::rc::Rc::new(cb));
        self
    }

    /// Ctrl/Cmd+V while the page focus handle is focused.
    pub fn on_paste(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_paste = Some(std::rc::Rc::new(cb));
        self
    }

    /// Ctrl/Cmd+Shift+V while the page focus handle is focused.
    /// Pastes clipboard objects at their original world positions.
    pub fn on_paste_in_place(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_paste_in_place = Some(std::rc::Rc::new(cb));
        self
    }

    /// Ctrl/Cmd+D while the page focus handle is focused.
    pub fn on_duplicate(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_duplicate = Some(std::rc::Rc::new(cb));
        self
    }

    /// Ctrl/Cmd+Shift+D while the page focus handle is focused.
    /// Duplicates selected nodes together with the input nodes wired into them.
    pub fn on_duplicate_with_wires(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_duplicate_with_wires = Some(std::rc::Rc::new(cb));
        self
    }

    /// Key-down interceptor evaluated before default workspace shortcuts when focused.
    /// Returning `true` consumes the keystroke and stops propagation.
    pub fn on_key_down(
        mut self,
        cb: impl Fn(&KeyDownEvent, &mut Window, &mut App) -> bool + 'static,
    ) -> Self {
        self.on_key_down = Some(std::rc::Rc::new(cb));
        self
    }

    /// Enables the title-bar undo button. The page does not keep a history of its own.
    pub fn can_undo(mut self, enabled: bool) -> Self {
        self.can_undo = enabled;
        self
    }

    /// Enables the title-bar redo button.
    pub fn can_redo(mut self, enabled: bool) -> Self {
        self.can_redo = enabled;
        self
    }

    pub fn on_undo(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_undo = Some(std::rc::Rc::new(cb));
        self
    }

    pub fn on_redo(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_redo = Some(std::rc::Rc::new(cb));
        self
    }

    pub fn on_new(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_new = Some(std::rc::Rc::new(cb));
        self
    }

    pub fn on_new_window(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_new_window = Some(std::rc::Rc::new(cb));
        self
    }

    pub fn on_open(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(std::rc::Rc::new(cb));
        self
    }

    pub fn on_open_recovery(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_open_recovery = Some(std::rc::Rc::new(cb));
        self
    }

    pub fn recovery_count(mut self, count: usize) -> Self {
        self.recovery_count = count;
        self
    }

    pub fn on_save(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_save = Some(std::rc::Rc::new(cb));
        self
    }

    pub fn on_save_as(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_save_as = Some(std::rc::Rc::new(cb));
        self
    }

    /// Highlights the sidebar settings button while the settings layer is open.
    pub fn settings_open(mut self, open: bool) -> Self {
        self.settings_open = open;
        self
    }

    /// Settings button at the bottom of the sidebar. The page does not own theme state.
    pub fn on_settings(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_settings = Some(std::rc::Rc::new(cb));
        self
    }

    /// Highlights the sidebar search button while the Shift+A search panel is open.
    pub fn search_open(mut self, open: bool) -> Self {
        self.search_open = open;
        self
    }

    /// Search button in the sidebar tool dock (`Shift+A` object/share-code search).
    pub fn on_search(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_search = Some(std::rc::Rc::new(cb));
        self
    }

    pub fn on_prompt_palette(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_prompt_palette = Some(std::rc::Rc::new(cb));
        self
    }

    /// Title strip slot just left of the minimize button (for example the app's Update button).
    pub fn window_controls_leading(mut self, el: impl IntoElement) -> Self {
        self.window_controls_leading = Some(el.into_any_element());
        self
    }

    /// Object Info and Assets column, pinned to the right edge under the title strip.
    pub fn assets_panel(mut self, panel: impl IntoElement) -> Self {
        self.assets = Some(panel.into_any_element());
        self
    }

    /// Shown in place of the Assets column. The parent opens the panel.
    pub fn on_open_assets(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_open_assets = Some(std::rc::Rc::new(cb));
        self
    }

    /// Floating toast/snackbar painted bottom-center above the zoom pill.
    pub fn snackbar(mut self, el: impl IntoElement) -> Self {
        self.snackbar = Some(el.into_any_element());
        self
    }

    /// Floating slot anchored at bottom-right (clears `AssetsPanel` when open).
    pub fn bottom_right(mut self, el: impl IntoElement) -> Self {
        self.bottom_right = Some(el.into_any_element());
        self
    }

    /// Floating layer painted over the page, such as the settings modal.
    pub fn overlay(mut self, el: impl IntoElement) -> Self {
        self.overlay = Some(el.into_any_element());
        self
    }

    /// Topmost layer for an in-app `Dialog` (painted above `.overlay`, so a
    /// confirmation can sit on top of an open modal).
    pub fn dialog(mut self, el: impl IntoElement) -> Self {
        self.dialog = Some(el.into_any_element());
        self
    }

    /// Places `el` in stage space, above shapes and the selection chrome.
    pub fn stage_overlay(mut self, el: impl IntoElement) -> Self {
        self.stage_overlay = Some(el.into_any_element());
        self
    }

    /// Focus target for the page shortcuts (undo, redo, open, save).
    pub fn focus(mut self, focus: FocusHandle) -> Self {
        self.focus = Some(focus);
        self
    }

    pub fn theme(mut self, theme: Theme) -> Self {
        self.theme = Some(theme);
        self
    }

    pub fn density(mut self, density: Density) -> Self {
        self.density = Some(density);
        self
    }
}

impl RenderOnce for CanvasWorkspace {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme.clone(), self.density);
        let gap = px(layout::CHROME_GAP);
        let title_h = match density {
            Density::Desktop => layout::title_bar_height(),
            Density::Touch => density.sizes().bar + layout::CHROME_GAP * 2.0,
        };
        let placing = matches!(
            self.active_tool.as_ref(),
            "rect"
                | "ellipse"
                | "polygon"
                | "path"
                | "image"
                | "text"
                | "code"
                | "markdown"
                | "bookmark"
                | "todo"
                | "scheduled_tasks"
                | "copy_files"
                | "ascii"
                | "frame"
                | "draw"
                | "line"
                | "arrow"
        );
        let file_drawer = window.use_state(cx, |_, _| true);
        let file_drawer_open = *file_drawer.read(cx);
        let dock_submenu = window.use_state::<Option<SharedString>>(cx, |_, _| None);
        let open_dock_submenu = dock_submenu.read(cx).clone();
        let title_pill_left = window.use_state::<Option<f32>>(cx, |_, _| None);
        let actions_right = window.use_state::<Option<f32>>(cx, |_, _| None);
        let recent_overflow_open = window.use_state(cx, |_, _| false);
        let new_menu_open = window.use_state(cx, |_, _| false);
        let open_menu_open = window.use_state(cx, |_, _| false);
        let save_menu_open = window.use_state(cx, |_, _| false);
        let title_pill_left_val = *title_pill_left.read(cx);
        let actions_right_val = *actions_right.read(cx);
        let dock_w =
            layout::tool_dock_width(theme.frame.large.padding, density.sizes().icon_button);
        let strip_gap = theme.frame.gap(FrameTier::Medium);

        let visible_recent: Vec<RecentDocumentEntry> = self
            .recent_files
            .into_iter()
            .filter(|entry| !entry.missing)
            .take(layout::TOPBAR_RECENT_FILE_COUNT)
            .collect();
        let recent_strip_max_width = compute_topbar_recent_max_width(
            title_pill_left_val,
            actions_right_val,
            strip_gap,
            window.viewport_size().width.as_f32(),
            self.title.chars().count(),
            self.dirty,
            file_drawer_open,
            dock_w,
            &theme,
            density,
        );
        let overflow_probe_label: SharedString = format!("+{}", visible_recent.len()).into();
        let (pill_widths, overflow_pill_width) = {
            let width_cache = window
                .use_state::<HashMap<(SharedString, u32, u8), f32>>(cx, |_, _| HashMap::new());
            let font_size_bits = theme.typography.size(TextSize::Xs).to_bits();
            let density_tag = match density {
                Density::Desktop => 0u8,
                Density::Touch => 1u8,
            };
            let mut misses: Vec<((SharedString, u32, u8), f32)> = Vec::new();
            let (widths, overflow_w) = {
                let guard = width_cache.read(cx);
                let mut measure_cached = |label: &SharedString| {
                    let key = (label.clone(), font_size_bits, density_tag);
                    if let Some(&w) = guard.get(&key) {
                        w
                    } else {
                        let w = measure_topbar_recent_pill_width(
                            window,
                            label.as_ref(),
                            &theme,
                            density,
                            layout::TOPBAR_RECENT_FILE_MAX_WIDTH,
                        );
                        misses.push((key, w));
                        w
                    }
                };
                let widths: Vec<f32> = visible_recent
                    .iter()
                    .map(|entry| measure_cached(&entry.name))
                    .collect();
                let overflow_w = measure_cached(&overflow_probe_label);
                (widths, overflow_w)
            };
            if !misses.is_empty() {
                width_cache.update(cx, |map, _| {
                    if map.len() > 64 {
                        map.clear();
                    }
                    for (k, v) in misses {
                        map.insert(k, v);
                    }
                });
            }
            (widths, overflow_w)
        };
        let shown_recent_count = partition_topbar_recent_pills(
            &pill_widths,
            recent_strip_max_width,
            strip_gap,
            overflow_pill_width,
        );

        let title_pill_state = title_pill_left.downgrade();
        let mut title = WindowTitleBar::drag_zone()
            .title(self.title.clone())
            .dirty(self.dirty)
            .on_title_pill_left(move |left, _, cx| {
                if title_pill_state
                    .upgrade()
                    .is_some_and(|e| e.read(cx).is_none_or(|v| (v - left).abs() > 0.5))
                {
                    let state = title_pill_state.clone();
                    cx.defer(move |cx| {
                        let _ = state.update(cx, |prev, cx| {
                            if prev.is_none_or(|v| (v - left).abs() > 0.5) {
                                *prev = Some(left);
                                cx.notify();
                            }
                        });
                    });
                }
            })
            .left_slot(title_bar_leading(
                file_drawer_open,
                file_drawer,
                actions_right,
                self.on_new.clone(),
                self.on_new_window.clone(),
                new_menu_open,
                self.on_open.clone(),
                self.on_open_recovery.clone(),
                self.recovery_count,
                open_menu_open,
                self.on_save.clone(),
                self.on_save_as.clone(),
                save_menu_open,
                visible_recent,
                shown_recent_count,
                overflow_pill_width,
                recent_strip_max_width,
                strip_gap,
                recent_overflow_open,
                self.on_open_recent.clone(),
                self.on_open_recent_in_new_window.clone(),
                px(dock_w + layout::CHROME_GAP),
                theme.clone(),
                density,
                window,
                cx,
            ))
            .interactive_window_controls(self.interactive_window_controls)
            .theme(theme.clone())
            .density(density);
        if let Some(el) = self.window_controls_leading {
            title = title.controls_leading(el);
        }

        let stage_bounds = Rc::new(Cell::new(None));
        let shared_shapes: Rc<[CanvasShape]> = Rc::from(self.shapes);
        let backdrop_split = self.backdrop_split;
        let hit_start = backdrop_split.map_or(0, |s| s.min(shared_shapes.len()));
        let secondary = self
            .on_pointer_down
            .clone()
            .map(|cb| (cb, Rc::clone(&shared_shapes)));
        let mut stage = CanvasStage::from_shared(shared_shapes)
            .backdrop_split(backdrop_split)
            .grid(self.grid)
            .crosshair(placing)
            .reported_size(self.stage_size)
            .track_bounds(stage_bounds.clone())
            .theme(theme.clone())
            .density(density);
        if let Some(cb) = self.on_pointer_down {
            stage = stage.on_pointer_down(move |pointer, window, cx| cb(pointer, window, cx));
        }
        if let Some(cb) = self.on_pointer_move {
            stage = stage.on_pointer_move(move |pointer, window, cx| cb(pointer, window, cx));
        }
        if let Some(cb) = self.on_pointer_up {
            stage = stage.on_pointer_up(move |pointer, window, cx| cb(pointer, window, cx));
        }
        if let Some(cb) = self.on_scroll {
            stage = stage.on_scroll(move |cursor, delta, window, cx| cb(cursor, delta, window, cx));
        }
        if let Some(cb) = self.on_pan_start {
            stage = stage.on_pan_start(move |cursor, window, cx| cb(cursor, window, cx));
        }
        if let Some(cb) = self.on_pan {
            stage = stage.on_pan(move |delta, window, cx| cb(delta, window, cx));
        }
        if let Some(cb) = self.on_pan_end {
            stage = stage.on_pan_end(move |window, cx| cb(window, cx));
        }
        if let Some(cb) = self.on_stage_resize {
            stage = stage.on_resize(move |size, window, cx| cb(size, window, cx));
        }
        if let Some(cb) = self.on_files_dropped {
            stage = stage.on_files_dropped(move |at, paths, window, cx| cb(at, paths, window, cx));
        }

        let tool_id = self.active_tool.as_ref();
        // Node tool keeps the same outline and handles so a selected image or
        // shape stays visible. Selection overlays keep handle clicks while
        // letting body clicks pass through to CanvasStage hit-testing.
        let show_selection = tool_id == "select" || tool_id == "node";
        let effective_open_submenu = if self.active_tool.as_ref() == "bookmark" {
            Some(SharedString::from("bookmark"))
        } else {
            open_dock_submenu
        };
        let bookmark_items: Vec<SubmenuItem> = self
            .bookmarks
            .iter()
            .map(|bm| {
                SubmenuItem::action(
                    SharedString::from(format!("__bookmark_jump__:{}", bm.id)),
                    bm.label.clone(),
                )
                .icon("bookmark")
            })
            .collect();
        let dock_submenu_cb = dock_submenu.clone();
        let mut dock = ToolDock::sidebar(self.active_tool.clone())
            .fill_height()
            .bookmark_items(bookmark_items)
            .open_submenu(effective_open_submenu)
            .on_open_submenu_change(move |next, _, cx| {
                let next_non_bookmark = next.filter(|id| id.as_ref() != "bookmark");
                dock_submenu_cb.update(cx, |state, cx| {
                    *state = next_non_bookmark;
                    cx.notify();
                });
            })
            .theme(theme.clone())
            .density(density);
        if self.settings_open {
            dock = dock.also_active("settings");
        }
        if self.search_open {
            dock = dock.also_active("search");
        }
        let on_tool = self.on_tool.clone();
        let on_bookmark_select = self.on_bookmark_select.clone();
        let on_settings = self.on_settings.clone();
        let on_search = self.on_search.clone();
        if on_tool.is_some()
            || on_bookmark_select.is_some()
            || on_settings.is_some()
            || on_search.is_some()
        {
            dock = dock.on_select(move |id, window, cx| {
                if let Some(bookmark_id) = id.as_ref().strip_prefix("__bookmark_jump__:") {
                    if let Some(cb) = &on_bookmark_select {
                        cb(SharedString::from(bookmark_id.to_owned()), window, cx);
                    }
                } else if id.as_ref() == "settings" {
                    if let Some(cb) = &on_settings {
                        cb(window, cx);
                    }
                } else if id.as_ref() == "search" {
                    if let Some(cb) = &on_search {
                        cb(window, cx);
                    } else if let Some(cb) = &on_tool {
                        cb(id, window, cx);
                    }
                } else if let Some(cb) = &on_tool {
                    cb(id, window, cx);
                }
            });
        }

        let mut surface = div().absolute().inset_0().child(stage);
        if let Some((cb, shapes)) = secondary {
            let bounds = stage_bounds.clone();
            surface = surface.on_mouse_down(
                MouseButton::Right,
                move |ev: &MouseDownEvent, window, cx| {
                    let Some(stage) = bounds.get() else {
                        return;
                    };
                    cx.stop_propagation();
                    cb(
                        pointer_at(
                            stage,
                            ev.position,
                            ev.modifiers,
                            ev.click_count,
                            PointerButton::Secondary,
                            &shapes[hit_start..],
                        ),
                        window,
                        cx,
                    );
                },
            );
        }
        let selection_bounds = selection_union_bounds(&self.selections);
        if show_selection {
            if self.selections.len() > 1 {
                if let Some((corners, rotatable, resizable)) =
                    multi_selection_group_corners(&self.selections)
                {
                    surface = surface.child(multi_selection_layer(
                        corners,
                        rotatable,
                        resizable,
                        stage_bounds.clone(),
                        self.on_gesture_down.clone(),
                        theme.clone(),
                        density,
                    ));
                }
            } else {
                for selection in self.selections {
                    if should_render_single_selection(&selection) {
                        surface = surface.child(selection_layer(
                            selection,
                            stage_bounds.clone(),
                            self.on_gesture_down.clone(),
                            theme.clone(),
                            density,
                        ));
                    }
                }
            }
        }
        if let Some(bounds) = self.marquee {
            surface = surface.child(
                SelectionMarquee::from_bounds(bounds)
                    .theme(theme.clone())
                    .density(density),
            );
        }
        if let Some(editor) = self.stage_overlay {
            surface = surface.child(editor);
        }
        let mut canvas_layer = div().absolute().inset_0().child(surface);
        let has_docked_object_bar = self.object_bar.is_some();
        let has_assets_panel = self.assets.is_some();
        let has_assets_reopen = self.on_open_assets.is_some();
        let has_zoom = self.zoom.is_some();
        if let Some(bar) = self.object_bar {
            let left_clear = px(dock_w + layout::CHROME_GAP * 2.0);
            let right_clear = if has_assets_panel {
                px(layout::ASSETS_PANEL_WIDTH + layout::CHROME_GAP)
            } else {
                px(layout::CHROME_GAP)
            };
            canvas_layer = canvas_layer.child(
                div()
                    .absolute()
                    .top(px(title_h))
                    .left(left_clear)
                    .right(right_clear)
                    .flex()
                    .justify_center()
                    .child(bar),
            );
        }
        if let Some(mut bar) = self.follow_object_bar {
            let safe_insets = canvas_safe_insets(
                &theme,
                density,
                has_docked_object_bar,
                has_assets_panel,
                has_assets_reopen,
                has_zoom,
            );
            bar = bar.with_default_theme_density(theme.clone(), density);
            if !bar.is_following()
                && let Some(bounds) = selection_bounds
            {
                bar = bar.follow(bounds);
            }
            bar = bar.with_default_safe_insets(safe_insets);
            canvas_layer = canvas_layer.child(bar);
        }

        let mut page = div().id("canvas-workspace");
        if let Some(focus) = self.focus.clone() {
            let on_undo = self.on_undo.clone();
            let on_redo = self.on_redo.clone();
            let on_new = self.on_new.clone();
            let on_new_window = self.on_new_window.clone();
            let on_open = self.on_open.clone();
            let on_save = self.on_save.clone();
            let on_save_as = self.on_save_as.clone();
            let on_zoom_reset = self.on_zoom_reset.clone();
            let on_tool = self.on_tool.clone();
            let on_delete = self.on_delete.clone();
            let on_escape = self.on_escape.clone();
            let on_confirm = self.on_confirm.clone();
            let on_toggle_edit = self.on_toggle_edit.clone();
            let on_copy_style = self.on_copy_style.clone();
            let on_paste_style = self.on_paste_style.clone();
            let on_copy = self.on_copy.clone();
            let on_cut = self.on_cut.clone();
            let on_paste = self.on_paste.clone();
            let on_paste_in_place = self.on_paste_in_place.clone();
            let on_duplicate = self.on_duplicate.clone();
            let on_duplicate_with_wires = self.on_duplicate_with_wires.clone();
            let on_prompt_palette = self.on_prompt_palette.clone();
            let on_key_down = self.on_key_down.clone();
            let dock_submenu_key = dock_submenu.clone();
            let workspace_focus = focus.clone();
            let block_child_delete = self.overlay.is_some() || self.dialog.is_some();
            page = page
                .track_focus(&focus)
                .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                    if workspace_focus.is_focused(window)
                        && let Some(cb) = &on_key_down
                        && cb(ev, window, cx)
                    {
                        cx.stop_propagation();
                        return;
                    }
                    let Some(command) = page_command(ev) else {
                        return;
                    };
                    let child_holds_focus = !workspace_focus.is_focused(window)
                        && workspace_focus.contains_focused(window, cx);
                    if !workspace_focus.is_focused(window) && !command.is_global_chord() {
                        // Dropdown triggers take focus for arrow-key navigation, and they
                        // leave Delete / Backspace / X unconsumed. Let those keys delete
                        // the canvas selection unless a text field already handled them.
                        let delete_from_unconsumed_child = matches!(command, PageCommand::Delete)
                            && child_holds_focus
                            && !block_child_delete;
                        if !delete_from_unconsumed_child {
                            return;
                        }
                    }
                    let close_dock_submenu = |cx: &mut App| {
                        if dock_submenu_key.read(cx).is_some() {
                            dock_submenu_key.update(cx, |state, cx| {
                                *state = None;
                                cx.notify();
                            });
                            true
                        } else {
                            false
                        }
                    };
                    let fire = |callback: &Option<RcAction>, window: &mut Window, cx: &mut App| {
                        if let Some(cb) = callback {
                            cx.stop_propagation();
                            cb(window, cx);
                        }
                    };
                    match command {
                        PageCommand::SelectTool => {
                            close_dock_submenu(cx);
                            if let Some(cb) = &on_tool {
                                cx.stop_propagation();
                                cb("select".into(), window, cx);
                            }
                        }
                        PageCommand::ImageTool => {
                            close_dock_submenu(cx);
                            if let Some(cb) = &on_tool {
                                cx.stop_propagation();
                                cb("image".into(), window, cx);
                            }
                        }
                        PageCommand::TextTool => {
                            close_dock_submenu(cx);
                            if let Some(cb) = &on_tool {
                                cx.stop_propagation();
                                cb("text".into(), window, cx);
                            }
                        }
                        PageCommand::RectTool => {
                            close_dock_submenu(cx);
                            if let Some(cb) = &on_tool {
                                cx.stop_propagation();
                                cb("rect".into(), window, cx);
                            }
                        }
                        PageCommand::EllipseTool => {
                            close_dock_submenu(cx);
                            if let Some(cb) = &on_tool {
                                cx.stop_propagation();
                                cb("ellipse".into(), window, cx);
                            }
                        }
                        PageCommand::PolygonTool => {
                            close_dock_submenu(cx);
                            if let Some(cb) = &on_tool {
                                cx.stop_propagation();
                                cb("polygon".into(), window, cx);
                            }
                        }
                        PageCommand::PathTool => {
                            close_dock_submenu(cx);
                            if let Some(cb) = &on_tool {
                                cx.stop_propagation();
                                cb("path".into(), window, cx);
                            }
                        }
                        PageCommand::DrawTool => {
                            close_dock_submenu(cx);
                            if let Some(cb) = &on_tool {
                                cx.stop_propagation();
                                cb("draw".into(), window, cx);
                            }
                        }
                        PageCommand::LineTool => {
                            close_dock_submenu(cx);
                            if let Some(cb) = &on_tool {
                                cx.stop_propagation();
                                cb("line".into(), window, cx);
                            }
                        }
                        PageCommand::CodeTool => {
                            close_dock_submenu(cx);
                            if let Some(cb) = &on_tool {
                                cx.stop_propagation();
                                cb("code".into(), window, cx);
                            }
                        }
                        PageCommand::MarkdownTool => {
                            close_dock_submenu(cx);
                            if let Some(cb) = &on_tool {
                                cx.stop_propagation();
                                cb("markdown".into(), window, cx);
                            }
                        }
                        PageCommand::BookmarkTool => {
                            close_dock_submenu(cx);
                            if let Some(cb) = &on_tool {
                                cx.stop_propagation();
                                cb("bookmark".into(), window, cx);
                            }
                        }
                        PageCommand::NodeTool => {
                            close_dock_submenu(cx);
                            if let Some(cb) = &on_tool {
                                cx.stop_propagation();
                                cb("node".into(), window, cx);
                            }
                        }
                        PageCommand::Confirm => fire(&on_confirm, window, cx),
                        PageCommand::ToggleEdit => fire(&on_toggle_edit, window, cx),
                        PageCommand::CopyStyle => fire(&on_copy_style, window, cx),
                        PageCommand::PasteStyle => fire(&on_paste_style, window, cx),
                        PageCommand::Copy => fire(&on_copy, window, cx),
                        PageCommand::Cut => fire(&on_cut, window, cx),
                        PageCommand::Paste => fire(&on_paste, window, cx),
                        PageCommand::PasteInPlace => fire(&on_paste_in_place, window, cx),
                        PageCommand::Duplicate => fire(&on_duplicate, window, cx),
                        PageCommand::DuplicateWithWires => {
                            fire(&on_duplicate_with_wires, window, cx)
                        }
                        PageCommand::Delete => {
                            fire(&on_delete, window, cx);
                            if child_holds_focus {
                                workspace_focus.focus(window, cx);
                            }
                        }
                        PageCommand::Escape => {
                            if close_dock_submenu(cx) {
                                cx.stop_propagation();
                            } else {
                                fire(&on_escape, window, cx);
                            }
                        }
                        PageCommand::Undo => fire(&on_undo, window, cx),
                        PageCommand::Redo => fire(&on_redo, window, cx),
                        PageCommand::New => fire(&on_new, window, cx),
                        PageCommand::NewWindow => fire(&on_new_window, window, cx),
                        PageCommand::Open => fire(&on_open, window, cx),
                        PageCommand::Save => fire(&on_save, window, cx),
                        PageCommand::SaveAs => fire(&on_save_as, window, cx),
                        PageCommand::PromptPalette => fire(&on_prompt_palette, window, cx),
                        PageCommand::ResetZoom => fire(&on_zoom_reset, window, cx),
                    }
                });
        }
        let mut page = page
            .relative()
            .size_full()
            .bg(to_hsla(theme.canvas.bg))
            .child(canvas_layer)
            .child(div().absolute().top_0().left_0().right_0().child(title))
            .child(
                div()
                    .absolute()
                    .top(gap)
                    .left(gap)
                    .bottom(gap)
                    .w(px(dock_w))
                    .flex()
                    .flex_col()
                    .child(dock),
            );
        if let Some(zoom) = self.zoom {
            page = page.child(zoom_control(
                zoom,
                self.on_zoom_reset.clone(),
                self.zoom_leading,
                self.zoom_trailing,
                theme.clone(),
                density,
            ));
        }
        if let Some(bottom_left) = self.bottom_left {
            let dock_w =
                layout::tool_dock_width(theme.frame.large.padding, density.sizes().icon_button);
            page = page.child(
                div()
                    .absolute()
                    .bottom(px(layout::CHROME_GAP))
                    .left(px(dock_w + layout::CHROME_GAP * 2.0))
                    .child(bottom_left),
            );
        }
        let assets_bottom = if self.zoom.is_some() {
            layout::CHROME_GAP + density.sizes().button_sm + layout::CHROME_GAP
        } else {
            layout::CHROME_GAP
        };
        if let Some(panel) = self.assets {
            let animated_assets = div()
                .relative()
                .size_full()
                .child(panel)
                .with_animation(
                    "ws-assets-enter",
                    enter_animation(&theme, MotionDuration::Base),
                    |el, t| {
                        let (dx, _) =
                            enter_slide_offset(SlideDirection::Left, DEFAULT_SLIDE_DISTANCE_PX, t);
                        let mut el = el.opacity(t.clamp(0.0, 1.0));
                        if dx != 0.0 {
                            el = el.left(px(dx));
                        }
                        el
                    },
                );
            page = page.child(
                div()
                    .absolute()
                    .right(px(0.0))
                    .top(px(title_h))
                    .bottom(px(assets_bottom))
                    .w(px(layout::ASSETS_PANEL_WIDTH))
                    .child(animated_assets),
            );
        } else if let Some(on_open) = self.on_open_assets {
            page = page.child(assets_reopen(on_open, title_h, theme.clone(), density));
        }
        if let Some(bottom_right) = self.bottom_right {
            let right_inset = if has_assets_panel {
                px(layout::ASSETS_PANEL_WIDTH + layout::CHROME_GAP)
            } else {
                px(layout::CHROME_GAP)
            };
            page = page.child(
                div()
                    .absolute()
                    .bottom(px(layout::CHROME_GAP))
                    .right(right_inset)
                    .child(bottom_right),
            );
        }
        if let Some(overlay) = self.overlay {
            page = page.child(overlay);
        }
        if let Some(dialog) = self.dialog {
            page = page.child(dialog);
        }
        if let Some(snackbar) = self.snackbar {
            page = page.child(
                div()
                    .absolute()
                    .bottom(px(assets_bottom))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(snackbar),
            );
        }
        if let Some(cb) = self.on_gesture_move {
            let bounds = stage_bounds.clone();
            page = page.on_mouse_move(move |ev: &MouseMoveEvent, window, cx| {
                let Some(stage) = bounds.get() else {
                    return;
                };
                cb(
                    stage_point(stage, ev.position),
                    gesture_keys(ev.modifiers),
                    window,
                    cx,
                );
            });
        }
        if let Some(cb) = self.on_gesture_up {
            let bounds = stage_bounds.clone();
            let bounds_out = stage_bounds;
            let cb_out = cb.clone();
            page = page
                .on_mouse_up(MouseButton::Left, move |ev: &MouseUpEvent, window, cx| {
                    let Some(stage) = bounds.get() else {
                        return;
                    };
                    cb(
                        stage_point(stage, ev.position),
                        gesture_keys(ev.modifiers),
                        window,
                        cx,
                    );
                })
                .on_mouse_up_out(MouseButton::Left, move |ev: &MouseUpEvent, window, cx| {
                    let Some(stage) = bounds_out.get() else {
                        return;
                    };
                    cb_out(
                        stage_point(stage, ev.position),
                        gesture_keys(ev.modifiers),
                        window,
                        cx,
                    );
                });
        }
        page
    }
}

fn assets_reopen(
    on_open: RcAction,
    title_h: f32,
    theme: Theme,
    density: Density,
) -> impl IntoElement {
    div()
        .absolute()
        .right(px(layout::CHROME_GAP))
        .top(px(title_h + layout::CHROME_GAP))
        .bottom(px(layout::CHROME_GAP))
        .flex()
        .items_center()
        .child(with_enter_motion(
            AssetsReopenButton::new()
                .on_click(move |window, cx| on_open(window, cx))
                .theme(theme.clone())
                .density(density),
            "ws-assets-reopen-enter",
            &theme,
            MotionDuration::Fast,
            SlideDirection::Left,
        ))
}

#[allow(clippy::too_many_arguments)]
fn compute_topbar_recent_max_width(
    title_pill_left: Option<f32>,
    actions_right: Option<f32>,
    strip_gap: f32,
    fallback_window_width: f32,
    title_chars: usize,
    dirty: bool,
    file_drawer_open: bool,
    dock_w: f32,
    theme: &Theme,
    density: Density,
) -> f32 {
    if let (Some(pill_left), Some(act_right)) = (title_pill_left, actions_right) {
        return (pill_left - strip_gap - act_right - strip_gap).max(0.0);
    }

    let sizes = density.sizes();
    let gap = layout::CHROME_GAP;
    let small_gap = theme.frame.gap(FrameTier::Small);
    let btn_count = if file_drawer_open { 4.0 } else { 1.0 };
    let actions_width =
        btn_count * sizes.button_sm + (btn_count - 1.0) * theme.frame.gap(FrameTier::Medium);
    let fallback_actions_right = gap + dock_w + gap + actions_width;

    let text_w = title_chars as f32 * 6.5;
    let dirty_w = if dirty { 16.0 } else { 0.0 };
    let est_title_w = (sizes.inset_x_compact * 2.0 + text_w + dirty_w + small_gap)
        .clamp(40.0, layout::TITLE_PILL_MAX_WIDTH);
    let fallback_title_left = fallback_window_width * 0.5 - est_title_w * 0.5;

    (fallback_title_left - strip_gap - fallback_actions_right - strip_gap).max(0.0)
}

/// Returns how many leading pills fit completely within `max_width`.
/// When any trailing pills do not fit, reserves room for `gap + overflow_pill_width` (`+N`).
fn partition_topbar_recent_pills(
    pill_widths: &[f32],
    max_width: f32,
    gap: f32,
    overflow_pill_width: f32,
) -> usize {
    if pill_widths.is_empty() || !max_width.is_finite() || max_width < 1.0 {
        return 0;
    }
    let total_all =
        pill_widths.iter().sum::<f32>() + gap * (pill_widths.len().saturating_sub(1) as f32);
    if total_all <= max_width {
        return pill_widths.len();
    }
    let mut used = 0.0_f32;
    let mut count = 0usize;
    for &w in pill_widths {
        let next_used = if count == 0 { w } else { used + gap + w };
        if next_used + gap + overflow_pill_width <= max_width {
            used = next_used;
            count += 1;
        } else {
            break;
        }
    }
    count
}

fn measure_topbar_recent_pill_width(
    window: &Window,
    label: &str,
    theme: &Theme,
    density: Density,
    max_pill_width: f32,
) -> f32 {
    let text: SharedString = label.to_owned().into();
    let font_size = px(theme.typography.size(TextSize::Xs));
    let run = TextRun {
        len: text.len(),
        font: Font {
            family: UI_FONT_FAMILY.into(),
            weight: FontWeight::MEDIUM,
            ..Default::default()
        },
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window
        .text_system()
        .shape_line(text, font_size, &[run], None);
    let text_w = shaped.width.as_f32().ceil();
    let padding = density.sizes().inset_x_compact * 2.0 + 4.0;
    (text_w + padding).min(max_pill_width)
}

#[allow(clippy::too_many_arguments)]
fn title_bar_leading(
    expanded: bool,
    drawer: Entity<bool>,
    actions_right: Entity<Option<f32>>,
    on_new: Option<RcAction>,
    on_new_window: Option<RcAction>,
    new_menu_open: Entity<bool>,
    on_open: Option<RcAction>,
    on_open_recovery: Option<RcAction>,
    recovery_count: usize,
    open_menu_open: Entity<bool>,
    on_save: Option<RcAction>,
    on_save_as: Option<RcAction>,
    save_menu_open: Entity<bool>,
    recent_files: Vec<RecentDocumentEntry>,
    shown_recent_count: usize,
    overflow_pill_width: f32,
    recent_strip_max_width: f32,
    strip_gap: f32,
    recent_overflow_open: Entity<bool>,
    on_open_recent: Option<RcTool>,
    on_open_recent_in_new_window: Option<RcTool>,
    dock_offset: Pixels,
    theme: Theme,
    density: Density,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let mut cluster = Frame::medium()
        .transparent()
        .row()
        .align_center()
        .theme(theme.clone())
        .density(density);

    let drawer_presence = use_presence(
        "ws-file-drawer-presence",
        expanded,
        motion_duration(&theme, MotionDuration::Fast),
        window,
        cx,
    );
    if drawer_presence.is_visible() {
        let new_control: AnyElement = if on_new_window.is_some() {
            let new_is_open = *new_menu_open.read(cx);
            let mut new_btn = Button::icon_square("file")
                .id("canvas-new")
                .small()
                .icon_variant(IconVariant::Filled)
                .theme(theme.clone())
                .density(density);
            if !new_is_open {
                new_btn = new_btn.tooltip("New").tooltip_shortcut("Ctrl+N");
            }
            {
                let toggle = new_menu_open.clone();
                let other_open = open_menu_open.clone();
                let other = save_menu_open.clone();
                new_btn = new_btn.on_click(move |_, cx| {
                    other_open.update(cx, |open, _| *open = false);
                    other.update(cx, |open, _| *open = false);
                    toggle.update(cx, |open, cx| {
                        *open = !*open;
                        cx.notify();
                    });
                });
            }
            let new_items = vec![
                SubmenuItem::Action(
                    SubmenuAction::new("new-file", "New File")
                        .icon("file")
                        .shortcut("Ctrl+N"),
                ),
                SubmenuItem::Action(
                    SubmenuAction::new("new-window", "New Window")
                        .icon("app-window")
                        .shortcut("Ctrl+Shift+N"),
                ),
            ];
            let close_on_select = new_menu_open.clone();
            let close_on_dismiss = new_menu_open.clone();
            Submenu::new("canvas-new-menu", new_items)
                .trigger(new_btn)
                .placement(PopoverPlacement::BottomLeft)
                .open(new_is_open)
                .on_select(move |id, window, cx| {
                    close_on_select.update(cx, |open, cx| {
                        *open = false;
                        cx.notify();
                    });
                    let target = if id.as_ref() == "new-window" {
                        &on_new_window
                    } else {
                        &on_new
                    };
                    if let Some(cb) = target {
                        cb(window, cx);
                    }
                })
                .on_close(move |_, cx| {
                    close_on_dismiss.update(cx, |open, cx| {
                        if *open {
                            *open = false;
                            cx.notify();
                        }
                    });
                })
                .theme(theme.clone())
                .density(density)
                .into_any_element()
        } else {
            let mut new_btn = Button::icon_square("file")
                .id("canvas-new")
                .small()
                .icon_variant(IconVariant::Filled)
                .tooltip("New File")
                .tooltip_shortcut("Ctrl+N")
                .theme(theme.clone())
                .density(density);
            if let Some(cb) = on_new {
                new_btn = new_btn.on_click(move |w, cx| cb(w, cx));
            }
            new_btn.into_any_element()
        };
        let open_control: AnyElement = if on_open_recovery.is_some() {
            let open_is_open = *open_menu_open.read(cx);
            let mut open_btn = Button::icon_square("folder")
                .id("canvas-open")
                .small()
                .icon_variant(IconVariant::Filled)
                .theme(theme.clone())
                .density(density);
            if !open_is_open {
                open_btn = open_btn.tooltip("Open").tooltip_shortcut("Ctrl+O");
            }
            {
                let toggle = open_menu_open.clone();
                let other_new = new_menu_open.clone();
                let other_save = save_menu_open.clone();
                open_btn = open_btn.on_click(move |_, cx| {
                    other_new.update(cx, |open, _| *open = false);
                    other_save.update(cx, |open, _| *open = false);
                    toggle.update(cx, |open, cx| {
                        *open = !*open;
                        cx.notify();
                    });
                });
            }
            let recovery_label = if recovery_count > 0 {
                format!("Open Recovery ({recovery_count})")
            } else {
                "Open Recovery".to_string()
            };
            let open_items = vec![
                SubmenuItem::Action(
                    SubmenuAction::new("open-file", "Open File")
                        .icon("folder")
                        .shortcut("Ctrl+O"),
                ),
                SubmenuItem::Action(
                    SubmenuAction::new("open-recovery", recovery_label).icon("history"),
                ),
            ];
            let close_on_select = open_menu_open.clone();
            let close_on_dismiss = open_menu_open.clone();
            Submenu::new("canvas-open-menu", open_items)
                .trigger(open_btn)
                .placement(PopoverPlacement::BottomLeft)
                .open(open_is_open)
                .on_select(move |id, window, cx| {
                    close_on_select.update(cx, |open, cx| {
                        *open = false;
                        cx.notify();
                    });
                    let target = if id.as_ref() == "open-recovery" {
                        &on_open_recovery
                    } else {
                        &on_open
                    };
                    if let Some(cb) = target {
                        cb(window, cx);
                    }
                })
                .on_close(move |_, cx| {
                    close_on_dismiss.update(cx, |open, cx| {
                        if *open {
                            *open = false;
                            cx.notify();
                        }
                    });
                })
                .theme(theme.clone())
                .density(density)
                .into_any_element()
        } else {
            let mut open_btn = Button::icon_square("folder")
                .id("canvas-open")
                .small()
                .icon_variant(IconVariant::Filled)
                .tooltip("Open")
                .tooltip_shortcut("Ctrl+O")
                .theme(theme.clone())
                .density(density);
            if let Some(cb) = on_open {
                open_btn = open_btn.on_click(move |w, cx| cb(w, cx));
            }
            open_btn.into_any_element()
        };
        let save_is_open = *save_menu_open.read(cx);
        let mut save_btn = Button::icon_square("device-floppy")
            .id("canvas-save")
            .small()
            .icon_variant(IconVariant::Filled)
            .theme(theme.clone())
            .density(density);
        if !save_is_open {
            save_btn = save_btn.tooltip("Save").tooltip_shortcut("Ctrl+S");
        }
        {
            let toggle = save_menu_open.clone();
            let other = new_menu_open.clone();
            let other_open = open_menu_open.clone();
            save_btn = save_btn.on_click(move |_, cx| {
                other.update(cx, |open, _| *open = false);
                other_open.update(cx, |open, _| *open = false);
                toggle.update(cx, |open, cx| {
                    *open = !*open;
                    cx.notify();
                });
            });
        }
        let save_items = vec![
            SubmenuItem::Action(
                SubmenuAction::new("save", "Save")
                    .icon("device-floppy")
                    .shortcut("Ctrl+S"),
            ),
            SubmenuItem::Action(
                SubmenuAction::new("save-as", "Save As…")
                    .icon("device-floppy")
                    .shortcut("Ctrl+Shift+S"),
            ),
        ];
        let close_on_select = save_menu_open.clone();
        let close_on_dismiss = save_menu_open.clone();
        let save_menu = Submenu::new("canvas-save-menu", save_items)
            .trigger(save_btn)
            .placement(PopoverPlacement::BottomLeft)
            .open(save_is_open)
            .on_select(move |id, window, cx| {
                close_on_select.update(cx, |open, cx| {
                    *open = false;
                    cx.notify();
                });
                let target = if id.as_ref() == "save-as" {
                    &on_save_as
                } else {
                    &on_save
                };
                if let Some(cb) = target {
                    cb(window, cx);
                }
            })
            .on_close(move |_, cx| {
                close_on_dismiss.update(cx, |open, cx| {
                    if *open {
                        *open = false;
                        cx.notify();
                    }
                });
            })
            .theme(theme.clone())
            .density(density);
        let buttons = Frame::small()
            .transparent()
            .row()
            .align_center()
            .theme(theme.clone())
            .density(density)
            .child(new_control)
            .child(open_control)
            .child(save_menu);
        cluster = cluster.child(with_presence_motion(
            buttons,
            "ws-file-drawer-motion",
            drawer_presence,
            &theme,
            MotionDuration::Fast,
            MotionDuration::Fast,
            SlideDirection::Right,
        ));
    }

    let toggle = drawer.clone();
    let chevron = Button::icon_square(if expanded {
        "chevron-left"
    } else {
        "chevron-right"
    })
    .id("canvas-file-drawer")
    .small()
    .tooltip(if expanded {
        "Hide file actions"
    } else {
        "File actions"
    })
    .on_click(move |_, cx| {
        toggle.update(cx, |open, cx| {
            *open = !*open;
            cx.notify();
        });
    })
    .theme(theme.clone())
    .density(density);

    let actions_state = actions_right.downgrade();
    let measured_actions = div()
        .relative()
        .flex_shrink_0()
        .child(cluster.child(chevron))
        .child(
            canvas(
                move |bounds, _, cx| {
                    let right = bounds.right().as_f32();
                    if actions_state
                        .upgrade()
                        .is_some_and(|e| e.read(cx).is_none_or(|v| (v - right).abs() > 0.5))
                    {
                        let state = actions_state.clone();
                        cx.defer(move |cx| {
                            let _ = state.update(cx, |prev, cx| {
                                if prev.is_none_or(|v| (v - right).abs() > 0.5) {
                                    *prev = Some(right);
                                    cx.notify();
                                }
                            });
                        });
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        );

    let mut shown_recent = recent_files;
    let hidden_recent = if shown_recent_count < shown_recent.len() {
        shown_recent.split_off(shown_recent_count)
    } else {
        Vec::new()
    };
    let show_overflow_pill =
        !hidden_recent.is_empty() && overflow_pill_width <= recent_strip_max_width;
    let recent_strip = (!shown_recent.is_empty() || show_overflow_pill).then(|| {
        let sizes = density.sizes();
        let small_r = px(theme.frame.radius(FrameTier::Small));
        let hover_bg = to_hsla(theme.button_hover_bg());
        let hover_border = to_hsla(theme.button.border_hover);
        let active_bg = to_hsla(theme.button_active_bg());
        let active_border = to_hsla(theme.button.border_active);
        let idle_bg = to_hsla(theme.button_bg());
        let idle_border = to_hsla(theme.button.border_idle);
        let shadows = Button::chrome_shadow(&theme);

        let mut strip = div()
            .id("topbar-recent-strip")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(strip_gap))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(shown_recent.into_iter().enumerate().map(|(idx, entry)| {
                let id = entry.id;
                let name = entry.name;
                let detail = entry.detail;
                let cb = on_open_recent.clone();
                let cb_new_win = on_open_recent_in_new_window.clone();
                let tip_theme = theme.clone();
                let group_name = SharedString::from(format!("topbar-recent-pill-grp-{idx}"));

                let mut pill = div()
                    .id(("topbar-recent-file", idx))
                    .group(group_name.clone())
                    .h(px(sizes.button_sm))
                    .px(px(sizes.inset_x_compact))
                    .rounded(small_r)
                    .bg(idle_bg)
                    .border_1()
                    .border_color(idle_border)
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .overflow_hidden()
                    .max_w(px(layout::TOPBAR_RECENT_FILE_MAX_WIDTH))
                    .cursor_pointer()
                    .hover(move |s| {
                        s.max_w(px(layout::TOPBAR_RECENT_FILE_HOVER_MAX_WIDTH))
                            .bg(hover_bg)
                            .border_color(hover_border)
                    })
                    .active(move |s| s.bg(active_bg).border_color(active_border))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div().min_w_0().overflow_hidden().child(
                            Text::new(name)
                                .xs()
                                .medium()
                                .color(theme.button.idle_fg)
                                .group_hover_color(group_name, theme.text.primary)
                                .nowrap()
                                .truncate()
                                .theme(theme.clone()),
                        ),
                    );
                if let Some(ref shadows) = shadows {
                    pill = pill.shadow(shadows.clone());
                }
                if !detail.is_empty() {
                    pill = pill.tooltip(move |_, cx| {
                        Tooltip::new(detail.clone())
                            .frame_tier(FrameTier::Medium)
                            .theme(tip_theme.clone())
                            .density(density)
                            .into_view(cx)
                    });
                }
                if let Some(cb_new_win_mid) = cb_new_win.clone() {
                    let mid_id = id.clone();
                    pill = pill.on_mouse_down(MouseButton::Middle, move |_, window, cx| {
                        cx.stop_propagation();
                        cb_new_win_mid(mid_id.clone(), window, cx);
                    });
                }
                if cb.is_some() || cb_new_win.is_some() {
                    pill = pill.on_click(move |ev, window, cx| {
                        let mods = ev.modifiers();
                        if (mods.control || mods.platform)
                            && let Some(ref open_new) = cb_new_win
                        {
                            open_new(id.clone(), window, cx);
                        } else if let Some(ref open_same) = cb {
                            open_same(id.clone(), window, cx);
                        }
                    });
                }
                pill
            }));

        if show_overflow_pill {
            let overflow_count = hidden_recent.len();
            let is_open = *recent_overflow_open.read(cx);
            let submenu_items: Vec<SubmenuItem> = hidden_recent
                .into_iter()
                .map(|entry| {
                    let mut action = SubmenuAction::new(entry.id, entry.name).icon("file");
                    if !entry.detail.is_empty() {
                        action = action.description(entry.detail);
                    }
                    SubmenuItem::Action(action)
                })
                .collect();

            let toggle_open = recent_overflow_open.clone();
            let trigger_group: SharedString = "topbar-recent-overflow-grp".into();
            let tip_theme = theme.clone();
            let mut trigger = div()
                .id("topbar-recent-overflow-trigger")
                .group(trigger_group.clone())
                .h(px(sizes.button_sm))
                .px(px(sizes.inset_x_compact))
                .rounded(small_r)
                .bg(if is_open { active_bg } else { idle_bg })
                .border_1()
                .border_color(if is_open { active_border } else { idle_border })
                .flex()
                .items_center()
                .flex_shrink_0()
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg).border_color(hover_border))
                .active(move |s| s.bg(active_bg).border_color(active_border))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    toggle_open.update(cx, |open, cx| {
                        *open = !*open;
                        cx.notify();
                    });
                })
                .child(
                    Text::new(format!("+{overflow_count}"))
                        .xs()
                        .medium()
                        .color(if is_open {
                            theme.text.primary
                        } else {
                            theme.button.idle_fg
                        })
                        .group_hover_color(trigger_group, theme.text.primary)
                        .nowrap()
                        .theme(theme.clone()),
                );
            if let Some(ref shadows) = shadows {
                trigger = trigger.shadow(shadows.clone());
            }
            if !is_open {
                trigger = trigger.tooltip(move |_, cx| {
                    Tooltip::new("More recent files")
                        .frame_tier(FrameTier::Medium)
                        .theme(tip_theme.clone())
                        .density(density)
                        .into_view(cx)
                });
            }

            let close_on_select = recent_overflow_open.clone();
            let close_on_dismiss = recent_overflow_open.clone();
            let select_cb = on_open_recent.clone();
            let overflow_menu = Submenu::new("topbar-recent-overflow", submenu_items)
                .trigger(trigger)
                .placement(PopoverPlacement::BottomLeft)
                .open(is_open)
                .on_select(move |id, window, cx| {
                    close_on_select.update(cx, |open, cx| {
                        *open = false;
                        cx.notify();
                    });
                    if let Some(ref cb) = select_cb {
                        cb(id, window, cx);
                    }
                })
                .on_close(move |_, cx| {
                    close_on_dismiss.update(cx, |open, cx| {
                        if *open {
                            *open = false;
                            cx.notify();
                        }
                    });
                })
                .theme(theme.clone())
                .density(density);

            strip = strip.child(overflow_menu);
        }

        strip
    });

    div()
        .ml(dock_offset)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(strip_gap))
        .child(measured_actions)
        .children(recent_strip)
}

impl PageCommand {
    fn is_global_chord(&self) -> bool {
        matches!(
            self,
            Self::Undo
                | Self::Redo
                | Self::New
                | Self::NewWindow
                | Self::Open
                | Self::Save
                | Self::SaveAs
                | Self::PromptPalette
                | Self::ResetZoom
        )
    }
}

fn page_command(ev: &KeyDownEvent) -> Option<PageCommand> {
    page_command_for(ev.keystroke.key.as_str(), ev.keystroke.modifiers)
}

fn page_command_for(key: &str, mods: gpui::Modifiers) -> Option<PageCommand> {
    let plain = !mods.control && !mods.platform && !mods.alt && !mods.shift;
    if is_tab_key(key) && !mods.control && !mods.platform && !mods.alt {
        return Some(PageCommand::ToggleEdit);
    }
    if plain {
        if key.eq_ignore_ascii_case("v") {
            return Some(PageCommand::SelectTool);
        }
        if key.eq_ignore_ascii_case("i") {
            return Some(PageCommand::ImageTool);
        }
        if key.eq_ignore_ascii_case("t") {
            return Some(PageCommand::TextTool);
        }
        if key.eq_ignore_ascii_case("r") {
            return Some(PageCommand::RectTool);
        }
        if key.eq_ignore_ascii_case("e") {
            return Some(PageCommand::EllipseTool);
        }
        if key.eq_ignore_ascii_case("h") {
            return Some(PageCommand::PolygonTool);
        }
        if key.eq_ignore_ascii_case("p") {
            return Some(PageCommand::PathTool);
        }
        if key.eq_ignore_ascii_case("n") {
            return Some(PageCommand::DrawTool);
        }
        if key.eq_ignore_ascii_case("l") {
            return Some(PageCommand::LineTool);
        }
        if key.eq_ignore_ascii_case("c") {
            return Some(PageCommand::CodeTool);
        }
        if key.eq_ignore_ascii_case("m") {
            return Some(PageCommand::MarkdownTool);
        }
        if key.eq_ignore_ascii_case("b") {
            return Some(PageCommand::BookmarkTool);
        }
        if key.eq_ignore_ascii_case("o") {
            return Some(PageCommand::NodeTool);
        }
        if key == "enter" {
            return Some(PageCommand::Confirm);
        }
        if key == "delete" || key == "backspace" || key.eq_ignore_ascii_case("x") {
            return Some(PageCommand::Delete);
        }
        if key == "escape" {
            return Some(PageCommand::Escape);
        }
    }
    if (mods.control || mods.platform) && mods.alt && !mods.shift && !mods.function {
        if key.eq_ignore_ascii_case("c") {
            return Some(PageCommand::CopyStyle);
        }
        if key.eq_ignore_ascii_case("v") {
            return Some(PageCommand::PasteStyle);
        }
        return None;
    }
    if !(mods.control || mods.platform) || mods.alt {
        return None;
    }
    if key.eq_ignore_ascii_case("z") {
        Some(if mods.shift {
            PageCommand::Redo
        } else {
            PageCommand::Undo
        })
    } else if key.eq_ignore_ascii_case("y") && !mods.shift {
        Some(PageCommand::Redo)
    } else if key.eq_ignore_ascii_case("n") {
        Some(if mods.shift {
            PageCommand::NewWindow
        } else {
            PageCommand::New
        })
    } else if key.eq_ignore_ascii_case("o") && !mods.shift {
        Some(PageCommand::Open)
    } else if key.eq_ignore_ascii_case("s") {
        Some(if mods.shift {
            PageCommand::SaveAs
        } else {
            PageCommand::Save
        })
    } else if key.eq_ignore_ascii_case("c") && !mods.shift && !mods.function {
        Some(PageCommand::Copy)
    } else if key.eq_ignore_ascii_case("x") && !mods.shift && !mods.function {
        Some(PageCommand::Cut)
    } else if key.eq_ignore_ascii_case("v") && !mods.function {
        Some(if mods.shift {
            PageCommand::PasteInPlace
        } else {
            PageCommand::Paste
        })
    } else if key.eq_ignore_ascii_case("d") && !mods.function {
        Some(if mods.shift {
            PageCommand::DuplicateWithWires
        } else {
            PageCommand::Duplicate
        })
    } else if key.eq_ignore_ascii_case("p") && mods.shift && !mods.function {
        Some(PageCommand::PromptPalette)
    } else if (key == "0" || key.eq_ignore_ascii_case("digit0")) && !mods.shift {
        Some(PageCommand::ResetZoom)
    } else {
        None
    }
}

fn is_tab_key(key: &str) -> bool {
    key.eq_ignore_ascii_case("tab") || key == "\t" || key.eq_ignore_ascii_case("keyboardtab")
}

fn gesture_keys(modifiers: gpui::Modifiers) -> GestureKeys {
    GestureKeys {
        shift: modifiers.shift,
        control: modifiers.control,
        alt: modifiers.alt,
    }
}

fn stage_point(bounds: Bounds<Pixels>, position: Point<Pixels>) -> Point<Pixels> {
    point(position.x - bounds.origin.x, position.y - bounds.origin.y)
}

pub(crate) fn should_render_single_selection(selection: &CanvasSelection) -> bool {
    selection.show_outline || selection.resizable || selection.rotatable
}

fn selection_layer(
    selection: CanvasSelection,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    on_down: Option<RcGesture>,
    theme: Theme,
    density: Density,
) -> impl IntoElement {
    let id = selection.id.clone();
    if let Some((start, end)) = selection.line_endpoints {
        let mut overlay = SelectionOverlay::line(start, end)
            .show_outline(selection.show_outline)
            .show_rotation_handle(selection.rotatable)
            .theme(theme)
            .density(density);
        if let Some(cb) = on_down.clone() {
            let bounds = bounds.clone();
            let id = id.clone();
            overlay = overlay.on_scale_handle_down(move |handle, at, window, cx| {
                let Some(stage) = bounds.get() else {
                    return;
                };
                let endpoint = match handle {
                    ScaleHandle::West => CanvasLineEndpoint::Start,
                    _ => CanvasLineEndpoint::End,
                };
                cb(
                    CanvasGesture::LineEndpoint {
                        id: id.clone(),
                        endpoint,
                        at: stage_point(stage, at),
                    },
                    window,
                    cx,
                );
            });
        }
        if selection.rotatable
            && let Some(cb) = on_down
        {
            let id = id.clone();
            overlay = overlay.on_rotate_handle_down(move |at, window, cx| {
                let Some(stage) = bounds.get() else {
                    return;
                };
                cb(
                    CanvasGesture::Rotate {
                        id: id.clone(),
                        at: stage_point(stage, at),
                    },
                    window,
                    cx,
                );
            });
        }
        // No rectangular body mouse-down handler: line shaft/arrowhead clicks pass
        // straight through to CanvasStage hit-testing so diagonal AABBs do not block clicks.
        return div()
            .id(SharedString::from(format!("selection-{}", selection.id)))
            .absolute()
            .inset_0()
            .child(overlay);
    }
    let mut overlay = SelectionOverlay::new(selection.size.width, selection.size.height)
        .rotation_degrees(selection.rotation_degrees)
        .show_outline(selection.show_outline)
        .show_scale_handles(selection.resizable)
        .show_rotation_handle(selection.rotatable)
        .theme(theme)
        .density(density);
    if selection.resizable
        && let Some(cb) = on_down.clone()
    {
        let bounds = bounds.clone();
        let id = id.clone();
        overlay = overlay.on_scale_handle_down(move |handle, at, window, cx| {
            let Some(stage) = bounds.get() else {
                return;
            };
            cb(
                CanvasGesture::Scale {
                    id: id.clone(),
                    handle,
                    at: stage_point(stage, at),
                },
                window,
                cx,
            );
        });
    }
    if selection.rotatable
        && let Some(cb) = on_down.clone()
    {
        let bounds = bounds.clone();
        let id = id.clone();
        overlay = overlay.on_rotate_handle_down(move |at, window, cx| {
            let Some(stage) = bounds.get() else {
                return;
            };
            cb(
                CanvasGesture::Rotate {
                    id: id.clone(),
                    at: stage_point(stage, at),
                },
                window,
                cx,
            );
        });
    }
    // No rectangular body mouse-down handler: body clicks pass straight through
    // to CanvasStage hit-testing so empty/transparent areas of paths and SVGs
    // do not block clicks on objects underneath.
    div()
        .id(SharedString::from(format!("selection-{}", selection.id)))
        .absolute()
        .left(selection.origin.x)
        .top(selection.origin.y)
        .w(selection.size.width)
        .h(selection.size.height)
        .child(overlay)
}

/// Computes the oriented `[TL, TR, BR, BL]` group frame corners in stage pixels and whether any
/// selected object is rotatable / resizable. Orientation follows the newest rotatable selection (`0°` if none).
pub(crate) fn multi_selection_group_corners(
    selections: &[CanvasSelection],
) -> Option<([Point<Pixels>; 4], bool, bool)> {
    if selections.is_empty() {
        return None;
    }
    let rotatable = selections.iter().any(|s| s.rotatable);
    let resizable = selections.iter().any(|s| s.resizable);
    let theta_deg = selections
        .iter()
        .rev()
        .find(|s| s.rotatable)
        .map(|s| s.rotation_degrees)
        .unwrap_or(0.0);

    let mut hull = Vec::with_capacity(selections.len() * 4);
    for sel in selections {
        if let Some((start, end)) = sel.line_endpoints {
            hull.push(start);
            hull.push(end);
        } else {
            for corner in box_corners(sel.size.width, sel.size.height, sel.rotation_degrees) {
                hull.push(point(sel.origin.x + corner.x, sel.origin.y + corner.y));
            }
        }
    }

    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for pt in &hull {
        let x = pt.x.as_f32();
        let y = pt.y.as_f32();
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    let c0x = (min_x + max_x) * 0.5;
    let c0y = (min_y + max_y) * 0.5;

    let (sin_t, cos_t) = theta_deg.to_radians().sin_cos();
    let mut min_lx = f32::INFINITY;
    let mut max_lx = f32::NEG_INFINITY;
    let mut min_ly = f32::INFINITY;
    let mut max_ly = f32::NEG_INFINITY;
    for pt in &hull {
        let dx = pt.x.as_f32() - c0x;
        let dy = pt.y.as_f32() - c0y;
        let lx = dx * cos_t + dy * sin_t;
        let ly = -dx * sin_t + dy * cos_t;
        min_lx = min_lx.min(lx);
        max_lx = max_lx.max(lx);
        min_ly = min_ly.min(ly);
        max_ly = max_ly.max(ly);
    }

    let w = (max_lx - min_lx).max(1.0);
    let h = (max_ly - min_ly).max(1.0);
    let mx = (min_lx + max_lx) * 0.5;
    let my = (min_ly + max_ly) * 0.5;
    let cwx = c0x + mx * cos_t - my * sin_t;
    let cwy = c0y + mx * sin_t + my * cos_t;
    let hw = w * 0.5;
    let hh = h * 0.5;

    let corners = [(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)].map(|(lx, ly)| {
        point(
            px(cwx + lx * cos_t - ly * sin_t),
            px(cwy + lx * sin_t + ly * cos_t),
        )
    });
    Some((corners, rotatable, resizable))
}

fn multi_selection_layer(
    corners: [Point<Pixels>; 4],
    rotatable: bool,
    resizable: bool,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    on_down: Option<RcGesture>,
    theme: Theme,
    density: Density,
) -> impl IntoElement {
    let mut overlay = SelectionOverlay::from_corners(corners)
        .show_scale_handles(resizable)
        .show_rotation_handle(rotatable)
        .theme(theme)
        .density(density);
    if resizable && let Some(cb) = on_down.clone() {
        let bounds = bounds.clone();
        overlay = overlay.on_scale_handle_down(move |handle, at, window, cx| {
            let Some(stage) = bounds.get() else {
                return;
            };
            cb(
                CanvasGesture::GroupScale {
                    handle,
                    at: stage_point(stage, at),
                },
                window,
                cx,
            );
        });
    }
    if rotatable && let Some(cb) = on_down {
        overlay = overlay.on_rotate_handle_down(move |at, window, cx| {
            let Some(stage) = bounds.get() else {
                return;
            };
            cb(
                CanvasGesture::GroupRotate {
                    at: stage_point(stage, at),
                },
                window,
                cx,
            );
        });
    }
    div()
        .id("selection-group")
        .absolute()
        .inset_0()
        .child(overlay)
}

#[cfg(test)]
mod tests {
    use gpui::{point, px, size};
    use gpui_duckx_theme::{Density, Theme, layout};

    use super::{
        CanvasSelection, PageCommand, canvas_safe_insets, compute_topbar_recent_max_width,
        page_command_for, selection_union_bounds,
    };

    #[test]
    fn canvas_safe_insets_match_chrome_corridor_desktop_and_touch() {
        let theme = Theme::duckx_light();

        // Desktop: title=48, dock+2*gap=72, reopen=42, zoom=42
        let desktop_default =
            canvas_safe_insets(&theme, Density::Desktop, false, false, true, true);
        assert_eq!(desktop_default.top, px(48.0));
        assert_eq!(desktop_default.left, px(72.0));
        assert_eq!(desktop_default.right, px(42.0));
        assert_eq!(desktop_default.bottom, px(42.0));

        // Desktop with AssetsPanel open + docked ObjectBar simultaneously
        let desktop_both = canvas_safe_insets(&theme, Density::Desktop, true, true, false, true);
        assert_eq!(desktop_both.top, px(48.0 + 36.0 + layout::CHROME_GAP));
        assert_eq!(desktop_both.left, px(72.0));
        assert_eq!(desktop_both.right, px(layout::ASSETS_PANEL_WIDTH));
        assert_eq!(desktop_both.bottom, px(42.0));

        // Desktop bare (no assets, no zoom)
        let desktop_bare = canvas_safe_insets(&theme, Density::Desktop, false, false, false, false);
        assert_eq!(desktop_bare.right, px(layout::CHROME_GAP));
        assert_eq!(desktop_bare.bottom, px(layout::CHROME_GAP));

        // Touch: title=44+20=64, dock=62+20=82, reopen=10+32+10=52, zoom=52
        let touch = canvas_safe_insets(&theme, Density::Touch, false, false, true, true);
        assert_eq!(touch.top, px(64.0));
        assert_eq!(touch.left, px(82.0));
        assert_eq!(touch.right, px(52.0));
        assert_eq!(touch.bottom, px(52.0));
    }

    #[test]
    fn multi_selection_group_corners_handles_oriented_lines_mixed_and_non_rotatable() {
        use super::multi_selection_group_corners;

        assert!(multi_selection_group_corners(&[]).is_none());

        let box_a = CanvasSelection {
            id: "a".into(),
            origin: point(px(10.0), px(20.0)),
            size: size(px(30.0), px(20.0)),
            rotation_degrees: 0.0,
            resizable: true,
            rotatable: true,
            show_outline: true,
            line_endpoints: None,
        };
        let line_b = CanvasSelection {
            id: "b".into(),
            origin: point(px(40.0), px(30.0)),
            size: size(px(40.0), px(0.0)),
            rotation_degrees: 0.0,
            resizable: true,
            rotatable: true,
            show_outline: true,
            line_endpoints: Some((point(px(40.0), px(30.0)), point(px(80.0), px(30.0)))),
        };
        let (corners, rotatable, resizable) =
            multi_selection_group_corners(&[box_a, line_b]).unwrap();
        assert!(rotatable);
        assert!(resizable);
        assert!((corners[0].x.as_f32() - 10.0).abs() < 1e-2);
        assert!((corners[0].y.as_f32() - 20.0).abs() < 1e-2);
        assert!((corners[2].x.as_f32() - 80.0).abs() < 1e-2);
        assert!((corners[2].y.as_f32() - 40.0).abs() < 1e-2);

        // Mixed rotated shape + non-rotatable text (last): follows newest rotatable angle (45°).
        let rotated_box = CanvasSelection {
            id: "r".into(),
            origin: point(px(100.0), px(100.0)),
            size: size(px(40.0), px(20.0)),
            rotation_degrees: 45.0,
            resizable: true,
            rotatable: true,
            show_outline: true,
            line_endpoints: None,
        };
        let locked_text = CanvasSelection {
            id: "t".into(),
            origin: point(px(160.0), px(100.0)),
            size: size(px(50.0), px(20.0)),
            rotation_degrees: 0.0,
            resizable: true,
            rotatable: false,
            show_outline: true,
            line_endpoints: None,
        };
        let (rot_corners, rot_flag, res_flag) =
            multi_selection_group_corners(&[rotated_box, locked_text.clone()]).unwrap();
        assert!(rot_flag);
        assert!(res_flag);
        let top_dx = (rot_corners[1].x - rot_corners[0].x).as_f32();
        let top_dy = (rot_corners[1].y - rot_corners[0].y).as_f32();
        assert!((top_dy.atan2(top_dx).to_degrees() - 45.0).abs() < 0.1);

        // All non-rotatable: rotatable = false, 0°.
        let locked_text_2 = CanvasSelection {
            id: "t2".into(),
            origin: point(px(10.0), px(10.0)),
            size: size(px(30.0), px(20.0)),
            rotation_degrees: 0.0,
            resizable: false,
            rotatable: false,
            show_outline: true,
            line_endpoints: None,
        };
        let (_, all_locked_rot, mixed_res) =
            multi_selection_group_corners(&[locked_text, locked_text_2.clone()]).unwrap();
        assert!(!all_locked_rot);
        assert!(mixed_res);
        let (_, _, all_locked_res) =
            multi_selection_group_corners(&[locked_text_2.clone(), locked_text_2]).unwrap();
        assert!(!all_locked_res);

        // Collinear horizontal lines clamp minimum thickness to >= 1px.
        let h_line_1 = CanvasSelection {
            id: "l1".into(),
            origin: point(px(0.0), px(50.0)),
            size: size(px(40.0), px(0.0)),
            rotation_degrees: 0.0,
            resizable: true,
            rotatable: true,
            show_outline: true,
            line_endpoints: Some((point(px(0.0), px(50.0)), point(px(40.0), px(50.0)))),
        };
        let h_line_2 = CanvasSelection {
            id: "l2".into(),
            origin: point(px(60.0), px(50.0)),
            size: size(px(40.0), px(0.0)),
            rotation_degrees: 0.0,
            resizable: true,
            rotatable: true,
            show_outline: true,
            line_endpoints: Some((point(px(60.0), px(50.0)), point(px(100.0), px(50.0)))),
        };
        let (collinear_corners, _, _) =
            multi_selection_group_corners(&[h_line_1, h_line_2]).unwrap();
        assert!((collinear_corners[2].y - collinear_corners[0].y).as_f32() >= 1.0 - 1e-3);
    }

    #[test]
    fn selection_union_bounds_handles_empty_and_rotated_boxes() {
        assert!(selection_union_bounds(&[]).is_none());

        let unrotated = CanvasSelection {
            id: "a".into(),
            origin: point(px(100.0), px(100.0)),
            size: size(px(80.0), px(40.0)),
            rotation_degrees: 0.0,
            resizable: true,
            rotatable: true,
            show_outline: true,
            line_endpoints: None,
        };
        let b1 = selection_union_bounds(&[unrotated]).unwrap();
        assert_eq!(b1.origin, point(px(100.0), px(100.0)));
        assert_eq!(b1.size, size(px(80.0), px(40.0)));

        let rotated = CanvasSelection {
            id: "b".into(),
            origin: point(px(100.0), px(100.0)),
            size: size(px(100.0), px(100.0)),
            rotation_degrees: 45.0,
            resizable: true,
            rotatable: true,
            show_outline: true,
            line_endpoints: None,
        };
        let b2 = selection_union_bounds(&[rotated]).unwrap();
        assert!(b2.size.width > px(140.0));
        assert!(b2.size.height > px(140.0));
    }

    #[test]
    fn should_render_single_selection_checks_outline_and_handles() {
        use super::should_render_single_selection;

        let base = CanvasSelection {
            id: "n".into(),
            origin: point(px(0.0), px(0.0)),
            size: size(px(200.0), px(100.0)),
            rotation_degrees: 0.0,
            resizable: false,
            rotatable: false,
            show_outline: false,
            line_endpoints: None,
        };
        assert!(!should_render_single_selection(&base));
        assert!(should_render_single_selection(&CanvasSelection {
            show_outline: true,
            ..base.clone()
        }));
        assert!(should_render_single_selection(&CanvasSelection {
            resizable: true,
            ..base.clone()
        }));
        assert!(should_render_single_selection(&CanvasSelection {
            rotatable: true,
            ..base
        }));
    }

    #[test]
    fn x_triggers_delete_only_without_modifiers() {
        let plain = gpui::Modifiers::none();
        assert_eq!(page_command_for("x", plain), Some(PageCommand::Delete));
        assert_eq!(page_command_for("X", plain), Some(PageCommand::Delete));
        assert_eq!(page_command_for("delete", plain), Some(PageCommand::Delete));
        assert_eq!(
            page_command_for("backspace", plain),
            Some(PageCommand::Delete)
        );
        assert_eq!(
            page_command_for(
                "x",
                gpui::Modifiers {
                    control: true,
                    ..plain
                }
            ),
            Some(PageCommand::Cut)
        );
        assert_eq!(
            page_command_for(
                "x",
                gpui::Modifiers {
                    shift: true,
                    ..plain
                }
            ),
            None
        );
    }

    #[test]
    fn only_ctrl_cmd_shortcuts_are_global_chords() {
        let plain = gpui::Modifiers::none();
        let ctrl = gpui::Modifiers {
            control: true,
            ..plain
        };
        for key in [
            "v",
            "t",
            "n",
            "x",
            "backspace",
            "delete",
            "enter",
            "escape",
            "tab",
        ] {
            let cmd = page_command_for(key, plain).expect("plain command");
            assert!(!cmd.is_global_chord(), "{key} must yield to child focus");
        }
        assert_eq!(page_command_for("n", plain), Some(PageCommand::DrawTool));
        assert_eq!(page_command_for("N", plain), Some(PageCommand::DrawTool));
        assert_eq!(page_command_for("n", ctrl), Some(PageCommand::New));
        assert_eq!(page_command_for("N", ctrl), Some(PageCommand::New));
        assert_eq!(
            page_command_for(
                "n",
                gpui::Modifiers {
                    shift: true,
                    ..ctrl
                }
            ),
            Some(PageCommand::NewWindow)
        );
        assert_eq!(
            page_command_for(
                "N",
                gpui::Modifiers {
                    shift: true,
                    ..ctrl
                }
            ),
            Some(PageCommand::NewWindow)
        );
        assert!(PageCommand::NewWindow.is_global_chord());
        for key in ["z", "y", "n", "o", "s", "0"] {
            let cmd = page_command_for(key, ctrl).expect("chord command");
            assert!(cmd.is_global_chord(), "ctrl-{key} should remain global");
        }
    }

    #[test]
    fn ctrl_alt_c_and_v_trigger_style_clipboard_and_yield_to_child_focus() {
        let ctrl_alt = gpui::Modifiers {
            control: true,
            alt: true,
            ..gpui::Modifiers::none()
        };
        let copy = page_command_for("c", ctrl_alt).expect("copy style");
        assert_eq!(copy, PageCommand::CopyStyle);
        assert!(!copy.is_global_chord());

        let paste = page_command_for("V", ctrl_alt).expect("paste style");
        assert_eq!(paste, PageCommand::PasteStyle);
        assert!(!paste.is_global_chord());
    }

    #[test]
    fn l_triggers_line_tool_and_a_is_reserved_for_path_select_points() {
        let plain = gpui::Modifiers::none();
        for (key, expected) in [("l", PageCommand::LineTool), ("L", PageCommand::LineTool)] {
            let cmd = page_command_for(key, plain).expect("line command");
            assert_eq!(cmd, expected);
            assert!(!cmd.is_global_chord());
        }
        // `A` is handled by Editor::handle_path_select_shortcut (Select Points).
        assert_eq!(page_command_for("a", plain), None);
        assert_eq!(page_command_for("A", plain), None);
    }

    #[test]
    fn c_and_m_and_b_trigger_code_markdown_and_bookmark_tools_and_yield_to_child_focus() {
        let plain = gpui::Modifiers::none();
        for (key, expected) in [
            ("c", PageCommand::CodeTool),
            ("C", PageCommand::CodeTool),
            ("m", PageCommand::MarkdownTool),
            ("M", PageCommand::MarkdownTool),
            ("b", PageCommand::BookmarkTool),
            ("B", PageCommand::BookmarkTool),
            ("o", PageCommand::NodeTool),
            ("O", PageCommand::NodeTool),
        ] {
            let cmd = page_command_for(key, plain).expect("code/markdown/bookmark/node command");
            assert_eq!(cmd, expected);
            assert!(!cmd.is_global_chord());
        }
        assert_eq!(
            page_command_for(
                "o",
                gpui::Modifiers {
                    control: true,
                    ..Default::default()
                }
            ),
            Some(PageCommand::Open)
        );
    }

    #[test]
    fn ctrl_c_x_v_d_trigger_clipboard_and_duplicate_and_yield_to_child_focus() {
        let ctrl = gpui::Modifiers {
            control: true,
            ..gpui::Modifiers::none()
        };
        for (key, expected) in [
            ("c", PageCommand::Copy),
            ("C", PageCommand::Copy),
            ("x", PageCommand::Cut),
            ("X", PageCommand::Cut),
            ("v", PageCommand::Paste),
            ("V", PageCommand::Paste),
            ("d", PageCommand::Duplicate),
            ("D", PageCommand::Duplicate),
        ] {
            let cmd = page_command_for(key, ctrl).expect("clipboard/duplicate command");
            assert_eq!(cmd, expected);
            assert!(
                !cmd.is_global_chord(),
                "ctrl-{key} must yield to child focus"
            );
        }
    }

    #[test]
    fn ctrl_shift_d_triggers_duplicate_with_wires_and_yields_to_child_focus() {
        let ctrl_shift = gpui::Modifiers {
            control: true,
            shift: true,
            ..gpui::Modifiers::none()
        };
        for key in ["d", "D"] {
            let cmd = page_command_for(key, ctrl_shift).expect("duplicate with wires");
            assert_eq!(cmd, PageCommand::DuplicateWithWires);
            assert!(
                !cmd.is_global_chord(),
                "ctrl-shift-{key} must yield to child focus"
            );
        }
    }

    #[test]
    fn ctrl_shift_v_triggers_paste_in_place_and_yield_to_child_focus() {
        let ctrl_shift = gpui::Modifiers {
            control: true,
            shift: true,
            ..gpui::Modifiers::none()
        };
        for key in ["v", "V"] {
            let cmd = page_command_for(key, ctrl_shift).expect("paste in place");
            assert_eq!(cmd, PageCommand::PasteInPlace);
            assert!(
                !cmd.is_global_chord(),
                "ctrl-shift-{key} must yield to child focus"
            );
        }
    }

    #[test]
    fn topbar_recent_max_width_uses_measured_edges_and_clamps_to_zero() {
        let theme = Theme::duckx_light();
        let dock_w = layout::tool_dock_width(
            theme.frame.large.padding,
            Density::Desktop.sizes().icon_button,
        );
        let measured = compute_topbar_recent_max_width(
            Some(560.0),
            Some(162.0),
            4.0,
            1280.0,
            8,
            false,
            true,
            dock_w,
            &theme,
            Density::Desktop,
        );
        assert_eq!(measured, 390.0);

        // Non-zero Storybook stage offset shifts both edges equally and cancels out.
        let shifted = compute_topbar_recent_max_width(
            Some(860.0),
            Some(462.0),
            4.0,
            1280.0,
            8,
            false,
            true,
            dock_w,
            &theme,
            Density::Desktop,
        );
        assert_eq!(shifted, 390.0);

        // Narrow viewport where title pill overlaps or sits right next to actions clamps to 0.
        let clamped = compute_topbar_recent_max_width(
            Some(166.0),
            Some(162.0),
            4.0,
            400.0,
            8,
            false,
            true,
            dock_w,
            &theme,
            Density::Desktop,
        );
        assert_eq!(clamped, 0.0);

        // Fallback estimate gives more space when file drawer is collapsed than expanded.
        let expanded_fb = compute_topbar_recent_max_width(
            None,
            None,
            4.0,
            1280.0,
            10,
            false,
            true,
            dock_w,
            &theme,
            Density::Desktop,
        );
        let collapsed_fb = compute_topbar_recent_max_width(
            None,
            None,
            4.0,
            1280.0,
            10,
            false,
            false,
            dock_w,
            &theme,
            Density::Desktop,
        );
        assert!(collapsed_fb > expanded_fb);
        assert!(expanded_fb > 0.0);
    }

    #[test]
    fn partition_topbar_recent_pills_fits_whole_pills_and_reserves_overflow() {
        let widths = [80.0, 90.0, 100.0];
        let gap = 4.0;
        let overflow_w = 32.0;

        // All 3 fit cleanly (80 + 4 + 90 + 4 + 100 = 278) -> no overflow pill needed.
        assert_eq!(
            super::partition_topbar_recent_pills(&widths, 278.0, gap, overflow_w),
            3
        );
        // 277px cannot fit all 3; 80 + 4 + 90 + 4 + 32 = 210 -> fits 2 + "+1".
        assert_eq!(
            super::partition_topbar_recent_pills(&widths, 277.0, gap, overflow_w),
            2
        );
        // 150px fits 1 pill + "+2" (80 + 4 + 32 = 116 <= 150), not 2 pills + "+1" (210).
        assert_eq!(
            super::partition_topbar_recent_pills(&widths, 150.0, gap, overflow_w),
            1
        );
        // 60px cannot fit even the first pill + overflow (116) -> 0 (only "+3" if >= 32px).
        assert_eq!(
            super::partition_topbar_recent_pills(&widths, 60.0, gap, overflow_w),
            0
        );
        // Zero / sub-pixel space -> 0.
        assert_eq!(
            super::partition_topbar_recent_pills(&widths, 0.5, gap, overflow_w),
            0
        );
    }

    struct DeleteWhileDropdownFocused {
        workspace_focus: gpui::FocusHandle,
        dropdown_focus: gpui::FocusHandle,
        text_focus: gpui::FocusHandle,
        deletes: std::rc::Rc<std::cell::Cell<usize>>,
        searchable: bool,
        overlay: bool,
        text_value: gpui::SharedString,
        card_bounds: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
        click_card: bool,
        layers_card: bool,
        uncontrolled_searchable: bool,
    }

    impl gpui::Render for DeleteWhileDropdownFocused {
        fn render(
            &mut self,
            _window: &mut gpui::Window,
            _cx: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            use gpui::{IntoElement, ParentElement, Styled, canvas, div, px};
            use gpui_duckx_primitives::{Dropdown, DropdownOption, TextInput};

            use crate::node_card::NodeCard;
            use crate::node_fields::NodeField;

            let deletes = self.deletes.clone();
            let card_bounds = self.card_bounds.clone();
            let field = if self.layers_card {
                NodeCard::new("layers", "Layers")
                    .width(px(260.0))
                    .child(
                        NodeField::dropdown(
                            "layer-mode-0",
                            vec![
                                gpui_duckx_primitives::DropdownItem::option("multiply", "Multiply"),
                                gpui_duckx_primitives::DropdownItem::option("normal", "Normal"),
                            ],
                            Some("multiply".into()),
                        )
                        .show_label(false)
                        .searchable(true)
                        .search_placeholder("Search blend mode…"),
                    )
                    .into_any_element()
            } else if self.click_card {
                NodeCard::new("filters", "Filters")
                    .width(px(260.0))
                    .child(
                        NodeField::dropdown_options(
                            "filter",
                            vec![
                                DropdownOption::new("blur", "Gaussian Blur"),
                                DropdownOption::new("sharpen", "Sharpen"),
                            ],
                            Some("blur".into()),
                        )
                        .label("Filter"),
                    )
                    .into_any_element()
            } else if self.uncontrolled_searchable {
                Dropdown::new(
                    "blend",
                    vec![
                        DropdownOption::new("multiply", "Multiply"),
                        DropdownOption::new("normal", "Normal"),
                    ],
                    Some("multiply".into()),
                )
                .focus_handle(self.dropdown_focus.clone())
                .searchable(true)
                .into_any_element()
            } else {
                Dropdown::new(
                    "filter",
                    vec![
                        DropdownOption::new("blur", "Gaussian Blur"),
                        DropdownOption::new("sharpen", "Sharpen"),
                    ],
                    Some("blur".into()),
                )
                .focus_handle(self.dropdown_focus.clone())
                .searchable(self.searchable)
                .open(self.searchable)
                .into_any_element()
            };
            let mut workspace = super::CanvasWorkspace::new("Delete focus")
                .focus(self.workspace_focus.clone())
                .on_delete(move |_, _| {
                    deletes.set(deletes.get() + 1);
                })
                .stage_overlay(
                    div()
                        .absolute()
                        .left(px(160.0))
                        .top(px(120.0))
                        .w(px(260.0))
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    card_bounds.set(Some(bounds));
                                    bounds
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                        .child(field)
                        .child(
                            TextInput::new("note", self.text_value.clone())
                                .focus_handle(self.text_focus.clone())
                                .on_change(|_, _, _| {}),
                        ),
                );
            if self.overlay {
                workspace = workspace.overlay(div().absolute().inset_0());
            }
            workspace
        }
    }

    fn mount_delete_focus_view(
        cx: &mut gpui::TestAppContext,
        searchable: bool,
        overlay: bool,
        click_card: bool,
    ) -> (
        gpui::Entity<DeleteWhileDropdownFocused>,
        std::rc::Rc<std::cell::Cell<usize>>,
        &mut gpui::VisualTestContext,
    ) {
        mount_delete_focus_view_ex(cx, searchable, overlay, click_card, false, false)
    }

    fn mount_delete_focus_view_ex(
        cx: &mut gpui::TestAppContext,
        searchable: bool,
        overlay: bool,
        click_card: bool,
        layers_card: bool,
        uncontrolled_searchable: bool,
    ) -> (
        gpui::Entity<DeleteWhileDropdownFocused>,
        std::rc::Rc<std::cell::Cell<usize>>,
        &mut gpui::VisualTestContext,
    ) {
        let deletes = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let deletes_view = deletes.clone();
        let (view, cx) = cx.add_window_view(move |_, cx| DeleteWhileDropdownFocused {
            workspace_focus: cx.focus_handle(),
            dropdown_focus: cx.focus_handle(),
            text_focus: cx.focus_handle(),
            deletes: deletes_view,
            searchable,
            overlay,
            text_value: "box".into(),
            card_bounds: std::rc::Rc::new(std::cell::Cell::new(None)),
            click_card,
            layers_card,
            uncontrolled_searchable,
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        (view, deletes, cx)
    }

    #[gpui::test]
    fn x_deletes_while_dropdown_trigger_is_focused(cx: &mut gpui::TestAppContext) {
        let (view, deletes, cx) = mount_delete_focus_view(cx, false, false, false);
        let (workspace_focus, dropdown_focus) = view.update(cx, |this, _| {
            (this.workspace_focus.clone(), this.dropdown_focus.clone())
        });
        cx.update(|window, cx| {
            dropdown_focus.focus(window, cx);
            window.draw(cx).clear(cx);
        });
        cx.simulate_keystrokes("x");
        assert_eq!(
            deletes.get(),
            1,
            "X should delete while a Dropdown is focused"
        );
        cx.update(|window, _| {
            assert!(
                workspace_focus.is_focused(window),
                "delete should restore canvas focus"
            );
        });
    }

    #[gpui::test]
    fn x_deletes_after_selecting_searchable_blend_mode(cx: &mut gpui::TestAppContext) {
        let (view, deletes, cx) = mount_delete_focus_view_ex(cx, false, false, false, false, true);
        let (workspace_focus, dropdown_focus) = view.update(cx, |this, _| {
            (this.workspace_focus.clone(), this.dropdown_focus.clone())
        });
        cx.update(|window, cx| {
            dropdown_focus.focus(window, cx);
            window.draw(cx).clear(cx);
        });
        cx.simulate_keystrokes("enter");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.simulate_keystrokes("enter");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|window, _| {
            assert!(
                dropdown_focus.is_focused(window),
                "selecting a searchable blend mode should restore trigger focus"
            );
            assert!(
                !workspace_focus.is_focused(window),
                "the searchable Dropdown trigger should keep focus after a selection"
            );
        });
        cx.simulate_keystrokes("x");
        assert_eq!(
            deletes.get(),
            1,
            "X should delete after selecting a searchable Layers blend mode"
        );
    }

    #[gpui::test]
    fn x_deletes_after_clicking_layers_blend_mode_dropdown(cx: &mut gpui::TestAppContext) {
        let (view, deletes, cx) = mount_delete_focus_view_ex(cx, false, false, false, true, false);
        let workspace_focus = view.update(cx, |this, _| this.workspace_focus.clone());
        cx.update(|window, cx| {
            workspace_focus.focus(window, cx);
            window.draw(cx).clear(cx);
        });
        let bounds = view
            .read_with(cx, |this, _| this.card_bounds.get())
            .expect("layers card bounds");
        let click_at = gpui::point(
            bounds.left() + gpui::px(180.0),
            bounds.top() + gpui::px(52.0),
        );
        cx.simulate_mouse_down(
            click_at,
            gpui::MouseButton::Left,
            gpui::Modifiers::default(),
        );
        cx.simulate_mouse_up(
            click_at,
            gpui::MouseButton::Left,
            gpui::Modifiers::default(),
        );
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.simulate_keystrokes("enter");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|window, cx| {
            assert!(
                workspace_focus.contains_focused(window, cx),
                "choosing a Layers blend mode should leave focus inside the canvas"
            );
            assert!(
                !workspace_focus.is_focused(window),
                "the Layers blend-mode trigger should keep focus after the menu closes"
            );
        });
        cx.simulate_keystrokes("x");
        assert_eq!(
            deletes.get(),
            1,
            "X should delete after choosing a Layers blend mode"
        );
    }

    #[gpui::test]
    fn x_deletes_after_clicking_node_filter_dropdown(cx: &mut gpui::TestAppContext) {
        let (view, deletes, cx) = mount_delete_focus_view(cx, false, false, true);
        let workspace_focus = view.update(cx, |this, _| this.workspace_focus.clone());
        cx.update(|window, cx| {
            workspace_focus.focus(window, cx);
            window.draw(cx).clear(cx);
        });
        let bounds = view
            .read_with(cx, |this, _| this.card_bounds.get())
            .expect("filter card bounds");
        let click_at = gpui::point(
            bounds.left() + gpui::px(180.0),
            bounds.top() + gpui::px(52.0),
        );
        cx.simulate_mouse_down(
            click_at,
            gpui::MouseButton::Left,
            gpui::Modifiers::default(),
        );
        cx.simulate_mouse_up(
            click_at,
            gpui::MouseButton::Left,
            gpui::Modifiers::default(),
        );
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|window, cx| {
            assert!(
                workspace_focus.contains_focused(window, cx),
                "clicking the Filter dropdown should focus a child of the canvas"
            );
            assert!(
                !workspace_focus.is_focused(window),
                "the Filter dropdown should take focus away from the canvas"
            );
        });
        cx.simulate_keystrokes("x");
        assert_eq!(
            deletes.get(),
            1,
            "X should delete after clicking the node Filter dropdown"
        );
    }

    #[gpui::test]
    fn x_types_into_searchable_dropdown_instead_of_deleting(cx: &mut gpui::TestAppContext) {
        let (_, deletes, cx) = mount_delete_focus_view(cx, true, false, false);
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        cx.simulate_keystrokes("x");
        assert_eq!(
            deletes.get(),
            0,
            "X should type into the searchable Dropdown field"
        );
    }

    #[gpui::test]
    fn x_does_not_delete_while_text_input_is_focused(cx: &mut gpui::TestAppContext) {
        let (view, deletes, cx) = mount_delete_focus_view(cx, false, false, false);
        let text_focus = view.update(cx, |this, _| this.text_focus.clone());
        cx.update(|window, cx| {
            text_focus.focus(window, cx);
            window.draw(cx).clear(cx);
        });
        cx.simulate_keystrokes("x");
        assert_eq!(deletes.get(), 0, "X should stay in the focused text field");
    }

    #[gpui::test]
    fn x_does_not_delete_from_dropdown_while_overlay_is_open(cx: &mut gpui::TestAppContext) {
        let (view, deletes, cx) = mount_delete_focus_view(cx, false, true, false);
        let dropdown_focus = view.update(cx, |this, _| this.dropdown_focus.clone());
        cx.update(|window, cx| {
            dropdown_focus.focus(window, cx);
            window.draw(cx).clear(cx);
        });
        cx.simulate_keystrokes("x");
        assert_eq!(
            deletes.get(),
            0,
            "an overlay should keep Dropdown-focused X from deleting"
        );
    }
}
