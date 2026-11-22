//! Desktop canvas page: transparent title strip with file actions and the document name, full-height tool sidebar, canvas stage, bottom zoom button, optional right-edge Assets column, and an object-bar slot.
//!
//! Layout lives here so an application does not assemble the work surface itself.
//! The workspace still holds no document. The parent supplies shapes, the active
//! tool id, and callbacks.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Entity, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point,
    RenderOnce, SharedString, Size, Styled, Window, div, point, px, relative,
};
use gpui_duckx_primitives::{Button, Frame, IconVariant, resolve_theme, to_hsla};
use gpui_duckx_theme::{Density, Theme, layout};

use crate::canvas::{
    CanvasGrid, CanvasPointer, CanvasShape, CanvasStage, PointerButton, pointer_at,
};
use crate::modals::AssetsReopenButton;
use crate::selection::{ScaleHandle, SelectionMarquee, SelectionOverlay};
use crate::title_bar::WindowTitleBar;
use crate::tool_dock::ToolDock;

/// One selection box in stage-local pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasSelection {
    pub id: SharedString,
    pub origin: Point<Pixels>,
    pub size: Size<Pixels>,
    pub rotation_degrees: f32,
}

/// Shift and Control held during a handle drag. Control is VK_CONTROL, not Command.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GestureKeys {
    pub shift: bool,
    pub control: bool,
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
    active_tool: SharedString,
    shapes: Vec<CanvasShape>,
    selections: Vec<CanvasSelection>,
    /// Rubber-band rectangle in stage pixels, painted while the select tool is dragging empty space.
    marquee: Option<Bounds<Pixels>>,
    grid: Option<CanvasGrid>,
    zoom: Option<f32>,
    on_zoom_reset: Option<RcAction>,
    stage_size: Size<Pixels>,
    object_bar: Option<AnyElement>,
    on_tool: Option<RcTool>,
    on_pointer_down: Option<RcPointer>,
    on_pointer_move: Option<RcPointer>,
    on_pointer_up: Option<RcPointer>,
    on_scroll: Option<RcScroll>,
    on_pan: Option<RcPan>,
    on_gesture_down: Option<RcGesture>,
    on_gesture_move: Option<RcPoint>,
    on_gesture_up: Option<RcPoint>,
    on_stage_resize: Option<RcResize>,
    on_files_dropped: Option<RcFiles>,
    on_delete: Option<RcAction>,
    on_escape: Option<RcAction>,
    on_confirm: Option<RcAction>,
    #[allow(dead_code)]
    can_undo: bool,
    #[allow(dead_code)]
    can_redo: bool,
    on_undo: Option<RcAction>,
    on_redo: Option<RcAction>,
    on_open: Option<RcAction>,
    on_save: Option<RcAction>,
    on_save_as: Option<RcAction>,
    on_settings: Option<RcAction>,
    assets: Option<AnyElement>,
    on_open_assets: Option<RcAction>,
    overlay: Option<AnyElement>,
    /// Stage-local layer painted above shapes and selection chrome.
    stage_overlay: Option<AnyElement>,
    focus: Option<FocusHandle>,
    theme: Option<Theme>,
    density: Option<Density>,
}

type RcTool = std::rc::Rc<dyn Fn(SharedString, &mut Window, &mut App)>;
type RcPointer = std::rc::Rc<dyn Fn(CanvasPointer, &mut Window, &mut App)>;
type RcScroll = std::rc::Rc<dyn Fn(Point<Pixels>, f32, &mut Window, &mut App)>;
type RcPan = std::rc::Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;
type RcGesture = std::rc::Rc<dyn Fn(CanvasGesture, &mut Window, &mut App)>;
type RcPoint = std::rc::Rc<dyn Fn(Point<Pixels>, GestureKeys, &mut Window, &mut App)>;
type RcResize = std::rc::Rc<dyn Fn(Size<Pixels>, &mut Window, &mut App)>;
type RcFiles = std::rc::Rc<dyn Fn(Point<Pixels>, Vec<std::path::PathBuf>, &mut Window, &mut App)>;
type RcAction = std::rc::Rc<dyn Fn(&mut Window, &mut App)>;

enum PageCommand {
    Undo,
    Redo,
    Open,
    Save,
    SaveAs,
    ResetZoom,
    SelectTool,
    ImageTool,
    TextTool,
    RectTool,
    EllipseTool,
    PolygonTool,
    PathTool,
    Confirm,
    Delete,
    Escape,
}

fn zoom_control(
    zoom: f32,
    on_reset: Option<RcAction>,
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
        .theme(theme)
        .density(density);
    if let Some(cb) = on_reset {
        button = button.on_click(move |window, cx| cb(window, cx));
    }
    div()
        .absolute()
        .bottom(px(layout::CHROME_GAP))
        .left(relative(0.5))
        .w(px(0.0))
        .flex()
        .justify_center()
        .child(button)
}

impl CanvasWorkspace {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            subtitle: None,
            dirty: false,
            interactive_window_controls: true,
            settings_open: false,
            active_tool: "select".into(),
            shapes: Vec::new(),
            selections: Vec::new(),
            marquee: None,
            grid: None,
            zoom: None,
            on_zoom_reset: None,
            stage_size: Size {
                width: px(0.0),
                height: px(0.0),
            },
            object_bar: None,
            on_tool: None,
            on_pointer_down: None,
            on_pointer_move: None,
            on_pointer_up: None,
            on_scroll: None,
            on_pan: None,
            on_gesture_down: None,
            on_gesture_move: None,
            on_gesture_up: None,
            on_stage_resize: None,
            on_files_dropped: None,
            on_delete: None,
            on_escape: None,
            on_confirm: None,
            can_undo: false,
            can_redo: false,
            on_undo: None,
            on_redo: None,
            on_open: None,
            on_save: None,
            on_save_as: None,
            on_settings: None,
            assets: None,
            on_open_assets: None,
            overlay: None,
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

    /// Size the parent already applied to its camera. Skips the resize callback when it matches.
    pub fn stage_size(mut self, size: Size<Pixels>) -> Self {
        self.stage_size = size;
        self
    }

    pub fn object_bar(mut self, bar: impl IntoElement) -> Self {
        self.object_bar = Some(bar.into_any_element());
        self
    }

    pub fn on_tool(mut self, cb: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_tool = Some(std::rc::Rc::new(cb));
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

    /// Middle-button drag, in screen pixels.
    pub fn on_pan(mut self, cb: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static) -> Self {
        self.on_pan = Some(std::rc::Rc::new(cb));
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

    /// Delete and Backspace while the page focus handle is focused.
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

    pub fn on_open(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(std::rc::Rc::new(cb));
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

    /// Floating layer painted over the page, such as the settings modal.
    pub fn overlay(mut self, el: impl IntoElement) -> Self {
        self.overlay = Some(el.into_any_element());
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
            "rect" | "ellipse" | "polygon" | "path" | "image" | "text"
        );
        let file_drawer = window.use_state(cx, |_, _| true);
        let file_drawer_open = *file_drawer.read(cx);
        let dock_w = layout::tool_dock_width(
            theme.frame.large.padding,
            theme.frame.medium.padding,
            density.sizes().icon_button,
        );

        let title = WindowTitleBar::drag_zone()
            .title(self.title.clone())
            .dirty(self.dirty)
            .left_slot(file_actions(
                file_drawer_open,
                file_drawer,
                self.on_open.clone(),
                self.on_save.clone(),
                px(dock_w + layout::CHROME_GAP),
                theme.clone(),
                density,
            ))
            .interactive_window_controls(self.interactive_window_controls)
            .theme(theme.clone())
            .density(density);

        let stage_bounds = Rc::new(Cell::new(None));
        let secondary = self
            .on_pointer_down
            .clone()
            .map(|cb| (cb, self.shapes.clone()));
        let mut stage = CanvasStage::new(self.shapes)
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
        if let Some(cb) = self.on_pan {
            stage = stage.on_pan(move |delta, window, cx| cb(delta, window, cx));
        }
        if let Some(cb) = self.on_stage_resize {
            stage = stage.on_resize(move |size, window, cx| cb(size, window, cx));
        }
        if let Some(cb) = self.on_files_dropped {
            stage = stage.on_files_dropped(move |at, paths, window, cx| cb(at, paths, window, cx));
        }

        let selecting = self.active_tool.as_ref() == "select";
        let mut dock = ToolDock::sidebar(self.active_tool.clone())
            .fill_height()
            .theme(theme.clone())
            .density(density);
        if self.settings_open {
            dock = dock.also_active("settings");
        }
        let on_tool = self.on_tool.clone();
        let on_settings = self.on_settings.clone();
        if on_tool.is_some() || on_settings.is_some() {
            dock = dock.on_select(move |id, window, cx| {
                if id.as_ref() == "settings" {
                    if let Some(cb) = &on_settings {
                        cb(window, cx);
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
                            ev.modifiers.shift,
                            ev.click_count,
                            PointerButton::Secondary,
                            &shapes,
                        ),
                        window,
                        cx,
                    );
                },
            );
        }
        if selecting {
            for selection in self.selections {
                surface = surface.child(selection_layer(
                    selection,
                    stage_bounds.clone(),
                    self.on_gesture_down.clone(),
                    theme.clone(),
                    density,
                ));
            }
            if let Some(bounds) = self.marquee {
                surface = surface.child(
                    SelectionMarquee::from_bounds(bounds)
                        .theme(theme.clone())
                        .density(density),
                );
            }
        }
        if let Some(editor) = self.stage_overlay {
            surface = surface.child(editor);
        }
        let mut canvas_layer = div().absolute().inset_0().child(surface);
        if let Some(bar) = self.object_bar {
            canvas_layer = canvas_layer.child(
                div()
                    .absolute()
                    .top(px(title_h))
                    .left(px(0.0))
                    .right(px(0.0))
                    .flex()
                    .justify_center()
                    .child(bar),
            );
        }

        let mut page = div().id("canvas-workspace");
        if let Some(focus) = self.focus.clone() {
            let on_undo = self.on_undo.clone();
            let on_redo = self.on_redo.clone();
            let on_open = self.on_open.clone();
            let on_save = self.on_save.clone();
            let on_save_as = self.on_save_as.clone();
            let on_zoom_reset = self.on_zoom_reset.clone();
            let on_tool = self.on_tool.clone();
            let on_delete = self.on_delete.clone();
            let on_escape = self.on_escape.clone();
            let on_confirm = self.on_confirm.clone();
            page = page
                .track_focus(&focus)
                .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                    let Some(command) = page_command(ev) else {
                        return;
                    };
                    let mut fire = |callback: &Option<RcAction>| {
                        if let Some(cb) = callback {
                            cx.stop_propagation();
                            cb(window, cx);
                        }
                    };
                    match command {
                        PageCommand::SelectTool => {
                            if let Some(cb) = &on_tool {
                                cx.stop_propagation();
                                cb("select".into(), window, cx);
                            }
                        }
                        PageCommand::ImageTool => {
                            if let Some(cb) = &on_tool {
                                cx.stop_propagation();
                                cb("image".into(), window, cx);
                            }
                        }
                        PageCommand::TextTool => {
                            if let Some(cb) = &on_tool {
                                cx.stop_propagation();
                                cb("text".into(), window, cx);
                            }
                        }
                        PageCommand::RectTool => {
                            if let Some(cb) = &on_tool {
                                cx.stop_propagation();
                                cb("rect".into(), window, cx);
                            }
                        }
                        PageCommand::EllipseTool => {
                            if let Some(cb) = &on_tool {
                                cx.stop_propagation();
                                cb("ellipse".into(), window, cx);
                            }
                        }
                        PageCommand::PolygonTool => {
                            if let Some(cb) = &on_tool {
                                cx.stop_propagation();
                                cb("polygon".into(), window, cx);
                            }
                        }
                        PageCommand::PathTool => {
                            if let Some(cb) = &on_tool {
                                cx.stop_propagation();
                                cb("path".into(), window, cx);
                            }
                        }
                        PageCommand::Confirm => fire(&on_confirm),
                        PageCommand::Delete => fire(&on_delete),
                        PageCommand::Escape => fire(&on_escape),
                        PageCommand::Undo => fire(&on_undo),
                        PageCommand::Redo => fire(&on_redo),
                        PageCommand::Open => fire(&on_open),
                        PageCommand::Save => fire(&on_save),
                        PageCommand::SaveAs => fire(&on_save_as),
                        PageCommand::ResetZoom => fire(&on_zoom_reset),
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
                    .w(px(layout::tool_dock_width(
                        theme.frame.large.padding,
                        theme.frame.medium.padding,
                        density.sizes().icon_button,
                    )))
                    .flex()
                    .flex_col()
                    .child(dock),
            );
        if let Some(zoom) = self.zoom {
            page = page.child(zoom_control(
                zoom,
                self.on_zoom_reset.clone(),
                theme.clone(),
                density,
            ));
        }
        let assets_bottom = if self.zoom.is_some() {
            layout::CHROME_GAP + density.sizes().button_sm + layout::CHROME_GAP
        } else {
            layout::CHROME_GAP
        };
        if let Some(panel) = self.assets {
            page = page.child(
                div()
                    .absolute()
                    .right(px(0.0))
                    .top(px(title_h))
                    .bottom(px(assets_bottom))
                    .w(px(layout::ASSETS_PANEL_WIDTH))
                    .child(panel),
            );
        } else if let Some(on_open) = self.on_open_assets {
            page = page.child(assets_reopen(on_open, title_h, theme.clone(), density));
        }
        if let Some(overlay) = self.overlay {
            page = page.child(overlay);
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
        .child(
            AssetsReopenButton::new()
                .on_click(move |window, cx| on_open(window, cx))
                .theme(theme)
                .density(density),
        )
}

fn file_actions(
    expanded: bool,
    drawer: Entity<bool>,
    on_open: Option<RcAction>,
    on_save: Option<RcAction>,
    dock_offset: Pixels,
    theme: Theme,
    density: Density,
) -> impl IntoElement {
    let mut cluster = Frame::medium()
        .transparent()
        .row()
        .align_center()
        .theme(theme.clone())
        .density(density);

    if expanded {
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
        let mut save_btn = Button::icon_square("device-floppy")
            .id("canvas-save")
            .small()
            .icon_variant(IconVariant::Filled)
            .tooltip("Save")
            .tooltip_shortcut("Ctrl+S")
            .theme(theme.clone())
            .density(density);
        if let Some(cb) = on_save {
            save_btn = save_btn.on_click(move |w, cx| cb(w, cx));
        }
        cluster = cluster.child(open_btn).child(save_btn);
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
    .theme(theme)
    .density(density);

    div().ml(dock_offset).child(cluster.child(chevron))
}

fn page_command(ev: &KeyDownEvent) -> Option<PageCommand> {
    let mods = ev.keystroke.modifiers;
    let key = ev.keystroke.key.as_str();
    let plain = !mods.control && !mods.platform && !mods.alt && !mods.shift;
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
        if key == "enter" {
            return Some(PageCommand::Confirm);
        }
        if key == "delete" || key == "backspace" {
            return Some(PageCommand::Delete);
        }
        if key == "escape" {
            return Some(PageCommand::Escape);
        }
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
    } else if key.eq_ignore_ascii_case("o") && !mods.shift {
        Some(PageCommand::Open)
    } else if key.eq_ignore_ascii_case("s") {
        Some(if mods.shift {
            PageCommand::SaveAs
        } else {
            PageCommand::Save
        })
    } else if (key == "0" || key.eq_ignore_ascii_case("digit0")) && !mods.shift {
        Some(PageCommand::ResetZoom)
    } else {
        None
    }
}

fn gesture_keys(modifiers: gpui::Modifiers) -> GestureKeys {
    GestureKeys {
        shift: modifiers.shift,
        control: modifiers.control,
    }
}

fn stage_point(bounds: Bounds<Pixels>, position: Point<Pixels>) -> Point<Pixels> {
    point(position.x - bounds.origin.x, position.y - bounds.origin.y)
}

fn selection_layer(
    selection: CanvasSelection,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    on_down: Option<RcGesture>,
    theme: Theme,
    density: Density,
) -> impl IntoElement {
    let id = selection.id.clone();
    let mut overlay = SelectionOverlay::new(selection.size.width, selection.size.height)
        .rotation_degrees(selection.rotation_degrees)
        .theme(theme)
        .density(density);
    if let Some(cb) = on_down.clone() {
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
    if let Some(cb) = on_down.clone() {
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
    let mut body = div()
        .id(SharedString::from(format!("selection-{}", selection.id)))
        .absolute()
        .left(selection.origin.x)
        .top(selection.origin.y)
        .w(selection.size.width)
        .h(selection.size.height);
    if let Some(cb) = on_down {
        body = body.on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            let Some(stage) = bounds.get() else {
                return;
            };
            cb(
                CanvasGesture::Move {
                    id: id.clone(),
                    at: stage_point(stage, ev.position),
                    shift: ev.modifiers.shift,
                    click_count: ev.click_count,
                },
                window,
                cx,
            );
        });
    }
    body.child(overlay)
}
