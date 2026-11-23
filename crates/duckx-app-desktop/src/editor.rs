//! Desktop editor view. It owns a [`Session`] and renders only [`CanvasWorkspace`].

use std::path::{Path, PathBuf};
use std::time::Duration;

use duckx_core::{
    Aabb, AddObject, DeleteObjects, Document, DuplicateObjects, EditorMode, HandleKeys, NewObject,
    ObjectId, OneShot, OpResult, PathPoint, Payload, ReorderSelection, ResizeHandle, Rgba, Session,
    SetPath, SetText, StackMove, Text, TextAlign, ToolKind, Transform2D, Vec2, VectorPath,
    load_duckx, save_duckx,
};
use gpui::{
    AnyElement, AppContext, Bounds, Context, FocusHandle, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, ParentElement, PathPromptOptions, Pixels, Point, PromptLevel,
    Render, SharedString, Size, Styled, Window, div, point, px, size,
};
use gpui_duckx::{
    AssetEntry, AssetsPanel, AssetsTab, Badge, Button, CanvasGesture, CanvasHandle, CanvasOutline,
    CanvasPointer, CanvasShape, CanvasWorkspace, Color, ColorPicker, ContextMenu, ContextMenuItem,
    Density, GestureKeys, ModalGeometry, NumberInput, ObjectBar, PointerButton, ScaleHandle,
    SettingsModal, Theme, ThemeEditorEvent, chrome_layout, set_ui_theme, ui_theme,
};

use crate::images::{ImageGallery, image_label, image_origins, is_image_path};
use crate::project::{path_outline, project, project_bounds, text_paint};
use crate::text_edit::TextSession;
use crate::theme_host::{ThemeEffect, ThemeHost};

const RECT_W: f32 = 160.0;
const RECT_H: f32 = 100.0;
const IMAGE_MAX: f32 = 320.0;
const IMAGE_CELL: f32 = 240.0;
const IMAGE_GAP: f32 = 16.0;
const IMAGE_ROW: f32 = 720.0;

/// A click that has not yet moved far enough to translate.
struct MoveDrag {
    origin: Vec2,
    active: bool,
}

/// Rubber-band select. `previous` is restored when Escape cancels the drag.
struct MarqueeDrag {
    anchor: Vec2,
    current: Vec2,
    extend: bool,
    previous: Vec<ObjectId>,
}

enum Drag {
    Move(MoveDrag),
    Marquee(MarqueeDrag),
    Shape(ShapeDraft),
    Point(PointDrag),
}

const MARQUEE_MIN: f32 = 3.0;
const CLICK_PX: f32 = 4.0;
const CLOSE_PX: f32 = 8.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum DraftShape {
    Rectangle,
    Ellipse,
    Polygon,
}

struct ShapeDraft {
    kind: DraftShape,
    origin_screen: Vec2,
    current_screen: Vec2,
}

/// Bounds of a polygon drag, waiting for the side-count popup to close.
struct PolygonPending {
    translation: Vec2,
    width: f32,
    height: f32,
    sides: u32,
}

const POLYGON_SIDES: u32 = 6;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum PathEditTool {
    #[default]
    Select,
    AddLine,
    AddPoint,
    DeletePoint,
}

struct PenGesture {
    index: usize,
    start_screen: Vec2,
    pulled: bool,
    closing: bool,
}

struct PenDraft {
    points: Vec<PathPoint>,
    cursor: Option<Vec2>,
    drag: Option<PenGesture>,
    /// Selected open path that new points are appended to.
    attach: Option<ObjectId>,
}

#[derive(Clone, Copy)]
enum Grab {
    Anchor,
    HandleIn,
    HandleOut,
}

struct PointDrag {
    id: ObjectId,
    index: usize,
    grab: Grab,
    pivot: Vec2,
    path: VectorPath,
}

/// The object context menu. `at` is stage-local.
struct OpenMenu {
    at: Point<Pixels>,
    submenu: Option<SharedString>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TextChrome {
    Ink,
    Fill,
    Stroke,
}

pub struct Editor {
    session: Session,
    drag: Option<Drag>,
    menu: Option<OpenMenu>,
    editing: Option<ObjectId>,
    text_session: Option<gpui::Entity<TextSession>>,
    picker: Option<TextChrome>,
    focus: FocusHandle,
    path: Option<PathBuf>,
    status: Option<String>,
    themes: ThemeHost,
    settings_open: bool,
    settings_geometry: Option<ModalGeometry>,
    assets_open: bool,
    assets_tab: AssetsTab,
    tool: String,
    images: ImageGallery,
    decode_pump: bool,
    polygon_pending: Option<PolygonPending>,
    pen: Option<PenDraft>,
    path_point: Option<usize>,
    path_edit_tool: PathEditTool,
}

impl Editor {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let themes = ThemeHost::load();
        gpui_duckx::init_with(cx, themes.theme.clone(), Density::Desktop);
        Self {
            session: Session::new(Vec2::new(1.0, 1.0)),
            drag: None,
            menu: None,
            editing: None,
            text_session: None,
            picker: None,
            focus: cx.focus_handle(),
            path: None,
            status: None,
            themes,
            settings_open: false,
            settings_geometry: None,
            assets_open: false,
            assets_tab: AssetsTab::Assets,
            tool: "select".to_string(),
            images: ImageGallery::new(),
            decode_pump: false,
            polygon_pending: None,
            pen: None,
            path_point: None,
            path_edit_tool: PathEditTool::Select,
        }
    }

    fn publish_theme(&mut self, cx: &mut Context<Self>) {
        set_ui_theme(cx, self.themes.theme.clone(), Density::Desktop);
        cx.notify();
    }

    fn on_theme_event(&mut self, event: ThemeEditorEvent, cx: &mut Context<Self>) {
        match self.themes.handle(event) {
            ThemeEffect::Refresh => self.publish_theme(cx),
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
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if let Err(err) = this.themes.import_file(&path) {
                    this.status = Some(err);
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
            let Ok(Ok(Some(mut path))) = rx.await else {
                return;
            };
            if path.extension().is_none() {
                path.set_extension("json");
            }
            let _ = this.update(cx, |this, cx| {
                if let Err(err) = this.themes.export_to(&path, theme) {
                    this.status = Some(err);
                }
                this.publish_theme(cx);
            });
        })
        .detach();
    }

    fn document_title(&self) -> String {
        self.path
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".to_string())
    }

    fn commit_gesture(&mut self) {
        if self.session.active_modal().is_some() {
            let _ = self.session.modal_confirm();
        }
        if let Some(Drag::Marquee(marquee)) = self.drag.take() {
            self.apply_marquee(marquee);
        }
        self.drag = None;
    }

    fn open_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            self.finish_text_edit(window, cx);
        }
        if !self.session.is_dirty() {
            self.prompt_open(cx);
            return;
        }
        let rx = window.prompt(
            PromptLevel::Warning,
            "Save changes before opening another file?",
            None,
            &["Save", "Don't Save", "Cancel"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            let answer = rx.await.unwrap_or(2);
            if answer == 2 {
                return;
            }
            if answer == 0 && !save_current(this.clone(), cx).await {
                return;
            }
            let _ = this.update(cx, |this, cx| this.prompt_open(cx));
        })
        .detach();
    }

    fn prompt_open(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let rx = cx.update(|cx| {
                cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some("Open .duckx".into()),
                })
            });
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let loaded = std::fs::read(&path)
                .map_err(|err| err.to_string())
                .and_then(|bytes| load_duckx(&bytes).map_err(|err| err.to_string()));
            let _ = this.update(cx, |this, cx| match loaded {
                Ok(document) => this.install_document(document, path, cx),
                Err(err) => {
                    this.status = Some(err);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn install_document(&mut self, document: Document, path: PathBuf, cx: &mut Context<Self>) {
        if self.session.active_modal().is_some() {
            let _ = self.session.modal_cancel();
            self.drag = None;
        }
        self.drop_text_edit();
        self.session.replace_document(document);
        self.path = Some(path);
        self.status = None;
        cx.notify();
    }

    fn save_file(&mut self, save_as: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            self.finish_text_edit(window, cx);
        }
        self.commit_gesture();
        if !save_as && let Some(path) = self.path.clone() {
            self.write_document(&path, cx);
            return;
        }
        let directory = save_directory(self.path.as_deref());
        let suggested = self
            .path
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled.duckx".to_string());
        cx.spawn(async move |this, cx| {
            let rx = cx.update(|cx| cx.prompt_for_new_path(&directory, Some(&suggested)));
            let Ok(Ok(Some(path))) = rx.await else {
                return;
            };
            let path = with_duckx_extension(path);
            let _ = this.update(cx, |this, cx| this.write_document(&path, cx));
        })
        .detach();
    }

    fn write_document(&mut self, path: &Path, cx: &mut Context<Self>) -> bool {
        let bytes = match save_duckx(self.session.document()) {
            Ok(bytes) => bytes,
            Err(err) => {
                self.status = Some(err.to_string());
                cx.notify();
                return false;
            }
        };
        if let Err(err) = std::fs::write(path, bytes) {
            self.status = Some(err.to_string());
            cx.notify();
            return false;
        }
        self.path = Some(path.to_path_buf());
        self.session.mark_saved();
        self.status = None;
        cx.notify();
        true
    }

    fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            self.finish_text_edit(window, cx);
        }
        if self.session.active_modal().is_some() {
            let _ = self.session.modal_cancel();
            self.drag = None;
            cx.notify();
            return;
        }
        if self.session.undo() {
            cx.notify();
        }
    }

    fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            self.finish_text_edit(window, cx);
        }
        if self.session.active_modal().is_some() {
            return;
        }
        if self.session.redo() {
            cx.notify();
        }
    }

    fn tool_id(&self) -> String {
        self.tool.clone()
    }

    fn set_tool(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.polygon_pending.is_some() {
            self.apply_polygon_pending();
        }
        if self.editing.is_some() {
            self.finish_text_edit(window, cx);
        }
        if self.session.active_modal().is_some() {
            let _ = self.session.modal_cancel();
        }
        self.drag = None;
        if id != "path" {
            self.pen = None;
        }
        if self.session.context().mode() == EditorMode::EditPath {
            self.session.set_mode(EditorMode::Object);
            self.path_point = None;
            self.path_edit_tool = PathEditTool::Select;
        }
        self.tool = id.to_string();
        let tool = match id {
            "rect" => ToolKind::Rectangle,
            "ellipse" => ToolKind::Ellipse,
            "polygon" => ToolKind::Polygon,
            "path" => ToolKind::Path,
            "image" => ToolKind::Image,
            "text" => ToolKind::Text,
            "draw" => ToolKind::Draw,
            _ => ToolKind::Select,
        };
        self.session.set_tool(tool);
        cx.notify();
    }

    fn on_pointer(&mut self, pointer: CanvasPointer, window: &mut Window, cx: &mut Context<Self>) {
        if pointer.button == PointerButton::Secondary {
            self.open_menu(pointer, window, cx);
            return;
        }
        self.menu = None;
        let viewport = self.session.context().viewport();
        let world = viewport.screen_to_world(Vec2::new(
            pointer.position.x.as_f32(),
            pointer.position.y.as_f32(),
        ));
        if self.editing.is_some() {
            self.finish_text_edit(window, cx);
        }
        self.session.break_text_burst();
        if self.polygon_pending.is_some() {
            self.apply_polygon_pending();
            cx.notify();
            return;
        }
        let screen = Vec2::new(pointer.position.x.as_f32(), pointer.position.y.as_f32());
        match self.session.context().tool() {
            ToolKind::Rectangle => self.begin_shape(DraftShape::Rectangle, screen, cx),
            ToolKind::Ellipse => self.begin_shape(DraftShape::Ellipse, screen, cx),
            ToolKind::Polygon => self.begin_shape(DraftShape::Polygon, screen, cx),
            ToolKind::Path => self.pen_down(pointer, world, cx),
            ToolKind::Image => self.prompt_image(world, window, cx),
            ToolKind::Text => self.add_text(world, window, cx),
            ToolKind::Select => {
                if self.session.context().mode() == EditorMode::EditPath
                    && self.path_edit_tool != PathEditTool::Select
                {
                    self.pen_edit_click(pointer, world, cx);
                    return;
                }
                if pointer.click_count >= 2
                    && let Some(id) = pointer.hit.as_deref().and_then(parse_object_key)
                    && matches!(
                        self.session.document().object_payload(id),
                        Some(Payload::Text(_))
                    )
                {
                    self.begin_text_edit(id, false, window, cx);
                    return;
                }
                if pointer.click_count >= 2
                    && let Some(id) = pointer.hit.as_deref().and_then(parse_object_key)
                    && matches!(
                        self.session.document().object_payload(id),
                        Some(Payload::Path(_))
                    )
                {
                    self.toggle_path_edit(Some(id));
                    cx.notify();
                    return;
                }
                self.begin_select(pointer, cx);
            }
            _ => {}
        }
    }

    /// Right-click keeps a selection that already holds the hit object, so a group stays a group.
    fn open_menu(&mut self, pointer: CanvasPointer, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.active_modal().is_some() {
            self.menu = None;
            cx.notify();
            return;
        }
        if self.editing.is_some() {
            self.finish_text_edit(window, cx);
        }
        let hit = pointer
            .hit
            .as_deref()
            .and_then(parse_object_key)
            .filter(|id| self.session.document().object(*id).is_some());
        self.menu = hit.map(|id| {
            if !self.session.selection().contains(id) {
                self.session.select_only(id);
            }
            OpenMenu {
                at: pointer.position,
                submenu: None,
            }
        });
        cx.notify();
    }

    fn exec_menu_op(&mut self, op: impl OneShot, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            self.finish_text_edit(window, cx);
        }
        let _ = self.session.exec(op);
        self.menu = None;
        cx.notify();
    }

    fn on_menu_select(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let movement = match id {
            "duplicate" => return self.exec_menu_op(DuplicateObjects, window, cx),
            "delete" => {
                self.menu = None;
                return self.delete_selection(window, cx);
            }
            "bring_to_front" => StackMove::Front,
            "bring_forward" => StackMove::Forward,
            "send_backward" => StackMove::Backward,
            "send_to_back" => StackMove::Back,
            _ => return,
        };
        self.exec_menu_op(ReorderSelection { movement }, window, cx);
    }

    fn menu_items(&self) -> Vec<ContextMenuItem> {
        let document = self.session.document();
        let context = self.session.context();
        let can_raise = ReorderSelection {
            movement: StackMove::Front,
        }
        .poll(document, context);
        let can_lower = ReorderSelection {
            movement: StackMove::Back,
        }
        .poll(document, context);
        vec![
            ContextMenuItem::action("z_order", "Z-Order")
                .with_icon("layers-subtract")
                .with_submenu(vec![
                    ContextMenuItem::action("bring_to_front", "Bring to Front")
                        .with_icon("arrow-up-right")
                        .disabled(!can_raise),
                    ContextMenuItem::action("bring_forward", "Bring Forward")
                        .with_icon("chevron-up")
                        .disabled(!can_raise),
                    ContextMenuItem::action("send_backward", "Send Backward")
                        .with_icon("chevron-down")
                        .disabled(!can_lower),
                    ContextMenuItem::action("send_to_back", "Send to Back")
                        .with_icon("arrow-back-up")
                        .disabled(!can_lower),
                ]),
            ContextMenuItem::Separator,
            ContextMenuItem::action("duplicate", "Duplicate").with_icon("copy"),
            ContextMenuItem::Separator,
            ContextMenuItem::action("delete", "Delete")
                .with_icon("trash")
                .danger(true),
        ]
    }

    fn context_menu(
        &self,
        menu: &OpenMenu,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let items = self.menu_items();
        let separators = items
            .iter()
            .filter(|item| matches!(item, ContextMenuItem::Separator))
            .count();
        let rows = items.len() - separators;
        let height = rows as f32 * density.sizes().list_row
            + 2.0 * theme.frame.large.padding
            + (separators + 1) as f32 * 2.0 * theme.frame.medium.padding;
        let screen = self.session.context().viewport().screen_size();
        let x = menu
            .at
            .x
            .as_f32()
            .min(screen.x - chrome_layout::CONTEXT_MENU_WIDTH)
            .max(0.0);
        let y = menu.at.y.as_f32().min(screen.y - height).max(0.0);
        let view = cx.entity();
        div().absolute().left(px(x)).top(px(y)).child(
            ContextMenu::new(items)
                .open_submenu(menu.submenu.clone())
                .on_submenu_change({
                    let view = view.clone();
                    move |submenu, _, cx| {
                        view.update(cx, |this, cx| {
                            if let Some(menu) = this.menu.as_mut() {
                                menu.submenu = submenu;
                                cx.notify();
                            }
                        });
                    }
                })
                .on_select({
                    let view = view.clone();
                    move |id, window, cx| {
                        view.update(cx, |this, cx| this.on_menu_select(id.as_ref(), window, cx));
                    }
                })
                .on_dismiss(move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.menu = None;
                        cx.notify();
                    });
                })
                .theme(theme.clone())
                .density(density),
        )
    }

    fn begin_select(&mut self, pointer: CanvasPointer, cx: &mut Context<Self>) {
        let screen = Vec2::new(pointer.position.x.as_f32(), pointer.position.y.as_f32());
        if let Some(id) = pointer.hit.as_deref().and_then(parse_object_key) {
            if self.arm_object_drag(id, pointer.shift, screen) {
                cx.notify();
            }
            return;
        }
        let previous = self.session.selection().iter().collect();
        if !pointer.shift {
            self.session.clear_selection();
        }
        self.drag = Some(Drag::Marquee(MarqueeDrag {
            anchor: screen,
            current: screen,
            extend: pointer.shift,
            previous,
        }));
        cx.notify();
    }

    /// Shift toggles membership. A plain click keeps a group when the object is already in it.
    /// Returns whether a translate may start.
    fn arm_object_drag(&mut self, id: ObjectId, shift: bool, screen: Vec2) -> bool {
        let keep = if shift {
            self.session.select_toggle(id);
            self.session.selection().contains(id)
        } else if self.session.selection().contains(id) {
            true
        } else {
            self.session.select_only(id)
        };
        self.drag = if keep {
            Some(Drag::Move(MoveDrag {
                origin: screen,
                active: false,
            }))
        } else {
            None
        };
        true
    }

    fn apply_marquee(&mut self, marquee: MarqueeDrag) {
        let width = (marquee.anchor.x - marquee.current.x).abs();
        let height = (marquee.anchor.y - marquee.current.y).abs();
        if width < MARQUEE_MIN || height < MARQUEE_MIN {
            return;
        }
        let viewport = self.session.context().viewport();
        let Some(bounds) = Aabb::from_points([
            viewport.screen_to_world(marquee.anchor),
            viewport.screen_to_world(marquee.current),
        ]) else {
            return;
        };
        let hits = self.session.document().query_viewport(bounds);
        if marquee.extend {
            self.session.select_extend(hits);
        } else {
            self.session.select_set(hits);
        }
    }

    fn marquee_bounds(&self) -> Option<Bounds<Pixels>> {
        let Drag::Marquee(marquee) = self.drag.as_ref()? else {
            return None;
        };
        Some(screen_bounds(marquee.anchor, marquee.current))
    }

    fn delete_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.context().mode() == EditorMode::EditPath {
            let _ = self.delete_path_point();
            cx.notify();
            return;
        }
        if self.editing.is_some() {
            self.finish_text_edit(window, cx);
        }
        if self.session.active_modal().is_some() {
            return;
        }
        self.drag = None;
        let _ = self.session.exec(DeleteObjects);
        cx.notify();
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            cx.notify();
            return;
        }
        if self.polygon_pending.is_some() {
            self.apply_polygon_pending();
            cx.notify();
            return;
        }
        if self.editing.is_some() {
            self.finish_text_edit(window, cx);
            return;
        }
        if self.session.active_modal().is_some() {
            let _ = self.session.modal_cancel();
            self.drag = None;
            cx.notify();
            return;
        }
        if let Some(Drag::Marquee(marquee)) = self.drag.take() {
            self.session.select_set(marquee.previous);
            cx.notify();
            return;
        }
        if matches!(self.drag, Some(Drag::Shape(_)) | Some(Drag::Point(_))) {
            self.drag = None;
            cx.notify();
            return;
        }
        if self.pen.take().is_some() {
            cx.notify();
            return;
        }
        if self.session.context().mode() == EditorMode::EditPath {
            self.session.set_mode(EditorMode::Object);
            self.path_point = None;
            self.path_edit_tool = PathEditTool::Select;
            self.pen = None;
            cx.notify();
            return;
        }
        if !self.session.selection().is_empty() {
            self.session.clear_selection();
            cx.notify();
            return;
        }
        if self.session.context().tool() != ToolKind::Select {
            self.set_tool("select", window, cx);
        }
    }

    fn on_gesture(&mut self, gesture: CanvasGesture, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            self.finish_text_edit(window, cx);
        }
        if self.session.context().tool() != ToolKind::Select {
            return;
        }
        match gesture {
            CanvasGesture::Pointer(_) => {}
            CanvasGesture::Move {
                id,
                at,
                shift,
                click_count,
            } => {
                if let Some(id) = parse_object_key(id.as_ref()) {
                    if click_count >= 2
                        && matches!(
                            self.session.document().object_payload(id),
                            Some(Payload::Text(_))
                        )
                    {
                        self.begin_text_edit(id, false, window, cx);
                        return;
                    }
                    if click_count >= 2
                        && matches!(
                            self.session.document().object_payload(id),
                            Some(Payload::Path(_))
                        )
                    {
                        self.toggle_path_edit(Some(id));
                        self.drag = None;
                        cx.notify();
                        return;
                    }
                    self.arm_object_drag(id, shift, Vec2::new(at.x.as_f32(), at.y.as_f32()));
                }
            }
            CanvasGesture::Scale { id, handle, at } => {
                if let Some(id) = parse_object_key(id.as_ref())
                    && self
                        .session
                        .invoke_scale(resize_handle(handle), id)
                        .is_done()
                {
                    self.drag = Some(Drag::Move(MoveDrag {
                        origin: Vec2::new(at.x.as_f32(), at.y.as_f32()),
                        active: true,
                    }));
                }
            }
            CanvasGesture::Rotate { id, at } => {
                let screen = Vec2::new(at.x.as_f32(), at.y.as_f32());
                if let Some(id) = parse_object_key(id.as_ref())
                    && self.session.invoke_rotate(screen, id).is_done()
                {
                    self.drag = Some(Drag::Move(MoveDrag {
                        origin: screen,
                        active: true,
                    }));
                }
            }
        }
        cx.notify();
    }

    fn on_drag_move(&mut self, at: Point<Pixels>, keys: GestureKeys, cx: &mut Context<Self>) {
        let screen = Vec2::new(at.x.as_f32(), at.y.as_f32());
        let world = self.session.context().viewport().screen_to_world(screen);
        if self.update_pen(screen, world, keys) {
            cx.notify();
            if self
                .pen
                .as_ref()
                .and_then(|pen| pen.drag.as_ref())
                .is_some()
                || self.drag.is_none()
            {
                return;
            }
        }
        let point_transform = match &self.drag {
            Some(Drag::Point(drag)) => self
                .session
                .document()
                .object(drag.id)
                .map(|object| object.transform()),
            _ => None,
        };
        match self.drag.as_mut() {
            Some(Drag::Marquee(marquee)) => marquee.current = screen,
            Some(Drag::Shape(draft)) => draft.current_screen = screen,
            Some(Drag::Point(drag)) => {
                if let Some(transform) = point_transform {
                    apply_point(drag, world, transform);
                }
            }
            Some(Drag::Move(drag)) => {
                if !drag.active {
                    let dx = screen.x - drag.origin.x;
                    let dy = screen.y - drag.origin.y;
                    if dx.hypot(dy) < 4.0 {
                        return;
                    }
                    let origin = drag.origin;
                    if !self.session.invoke_translate(origin).is_done() {
                        return;
                    }
                    drag.active = true;
                }
                let _ = self.session.modal_update_keys(screen, handle_keys(keys));
            }
            None => return,
        }
        cx.notify();
    }

    fn on_drag_up(&mut self, at: Point<Pixels>, keys: GestureKeys, cx: &mut Context<Self>) {
        let screen = Vec2::new(at.x.as_f32(), at.y.as_f32());
        if self.finish_pen_drag(cx) {
            cx.notify();
            return;
        }
        match self.drag.take() {
            Some(Drag::Move(drag)) if drag.active => {
                let _ = self.session.modal_update_keys(screen, handle_keys(keys));
                let _ = self.session.modal_confirm();
            }
            Some(Drag::Marquee(marquee)) => self.apply_marquee(marquee),
            Some(Drag::Shape(mut draft)) => {
                draft.current_screen = screen;
                self.commit_shape(draft, cx);
            }
            Some(Drag::Point(mut drag)) => {
                let world = self.session.context().viewport().screen_to_world(screen);
                if let Some(transform) = self
                    .session
                    .document()
                    .object(drag.id)
                    .map(|object| object.transform())
                {
                    apply_point(&mut drag, world, transform);
                }
                let id = drag.id;
                let path = drag.path;
                let _ = self.session.exec(SetPath { id, path });
            }
            _ => {}
        }
        cx.notify();
    }

    fn begin_shape(&mut self, kind: DraftShape, screen: Vec2, cx: &mut Context<Self>) {
        self.drag = Some(Drag::Shape(ShapeDraft {
            kind,
            origin_screen: screen,
            current_screen: screen,
        }));
        cx.notify();
    }

    fn commit_shape(&mut self, draft: ShapeDraft, cx: &mut Context<Self>) {
        let viewport = self.session.context().viewport();
        let origin = viewport.screen_to_world(draft.origin_screen);
        let current = viewport.screen_to_world(draft.current_screen);
        let distance = (draft.current_screen.x - draft.origin_screen.x)
            .hypot(draft.current_screen.y - draft.origin_screen.y);
        let (default_w, default_h) = match draft.kind {
            DraftShape::Rectangle => (RECT_W, RECT_H),
            DraftShape::Ellipse | DraftShape::Polygon => (RECT_W, RECT_W),
        };
        let (translation, width, height) =
            placed_box(origin, current, distance, default_w, default_h);
        if draft.kind == DraftShape::Polygon {
            self.polygon_pending = Some(PolygonPending {
                translation,
                width,
                height,
                sides: POLYGON_SIDES,
            });
            cx.notify();
            return;
        }
        let (path, label) = if draft.kind == DraftShape::Ellipse {
            (VectorPath::ellipse(width, height), "Ellipse")
        } else {
            (VectorPath::rectangle(width, height, 0.0), "Rectangle")
        };
        let name = format!("{label} {}", self.session.document().object_count() + 1);
        let _ = self.session.exec(AddObject {
            name,
            object: NewObject::Path(path),
            transform: Transform2D {
                translation,
                ..Transform2D::IDENTITY
            },
            parent: None,
        });
        self.session.set_mode(EditorMode::Object);
        self.path_point = None;
        self.session.set_tool(ToolKind::Select);
        self.tool = "select".to_string();
        cx.notify();
    }

    fn pen_down(&mut self, pointer: CanvasPointer, world: Vec2, cx: &mut Context<Self>) {
        let screen = Vec2::new(pointer.position.x.as_f32(), pointer.position.y.as_f32());
        let mut draft = self.pen.take().unwrap_or(PenDraft {
            points: Vec::new(),
            cursor: None,
            drag: None,
            attach: None,
        });
        if pointer.click_count >= 2 && draft.points.len() >= 2 {
            self.pen = Some(draft);
            self.commit_pen(false, cx);
            return;
        }
        let mut at = world;
        if pointer.shift
            && let Some(last) = draft.points.last()
        {
            at = snap_axis(last.anchor, world);
        }
        if draft.points.len() >= 3 && !draft.attach.is_some() {
            let first = self
                .session
                .context()
                .viewport()
                .world_to_screen(draft.points[0].anchor);
            if (first.x - screen.x).hypot(first.y - screen.y) <= CLOSE_PX {
                draft.cursor = Some(draft.points[0].anchor);
                draft.drag = Some(PenGesture {
                    index: 0,
                    start_screen: screen,
                    pulled: false,
                    closing: true,
                });
                self.pen = Some(draft);
                cx.notify();
                return;
            }
        }
        draft.points.push(PathPoint::corner(at));
        let index = draft.points.len() - 1;
        draft.cursor = Some(at);
        draft.drag = Some(PenGesture {
            index,
            start_screen: screen,
            pulled: false,
            closing: false,
        });
        self.pen = Some(draft);
        cx.notify();
    }

    fn update_pen(&mut self, screen: Vec2, world: Vec2, keys: GestureKeys) -> bool {
        let Some(pen) = self.pen.as_mut() else {
            return false;
        };
        let dragged = pen
            .drag
            .as_ref()
            .map(|drag| (drag.index, drag.start_screen, drag.pulled, drag.closing));
        if let Some((index, start, mut pulled, closing)) = dragged {
            if (screen.x - start.x).abs().max((screen.y - start.y).abs()) >= CLICK_PX {
                pulled = true;
            }
            if let Some(drag) = pen.drag.as_mut() {
                drag.pulled = pulled;
            }
            if pulled && index < pen.points.len() {
                let anchor = pen.points[index].anchor;
                let tip = if keys.shift {
                    snap_axis(anchor, world)
                } else {
                    world
                };
                let handle = Vec2::new(tip.x - anchor.x, tip.y - anchor.y);
                let point = &mut pen.points[index];
                let mirror = Vec2::new(-handle.x, -handle.y);
                if closing {
                    point.handle_in = Some(handle);
                    if !keys.control {
                        point.handle_out = Some(mirror);
                    }
                } else {
                    point.handle_out = Some(handle);
                    if index > 0 && !keys.control {
                        point.handle_in = Some(mirror);
                    }
                }
            }
            return true;
        }
        let cursor = if keys.shift
            && let Some(last) = pen.points.last()
        {
            snap_axis(last.anchor, world)
        } else {
            world
        };
        pen.cursor = Some(cursor);
        true
    }

    fn finish_pen_drag(&mut self, cx: &mut Context<Self>) -> bool {
        let closing = self
            .pen
            .as_mut()
            .and_then(|pen| pen.drag.take())
            .is_some_and(|drag| drag.closing);
        if closing {
            self.commit_pen(true, cx);
            return true;
        }
        self.pen.as_ref().is_some_and(|pen| pen.drag.is_none()) && self.drag.is_none()
    }

    fn commit_pen(&mut self, closed: bool, cx: &mut Context<Self>) {
        let Some(draft) = self.pen.take() else {
            return;
        };
        if let Some(id) = draft.attach {
            self.append_pen(id, draft, closed, cx);
            return;
        }
        if draft.points.len() < 2 || (closed && draft.points.len() < 3) {
            self.pen = Some(draft);
            return;
        }
        let mut path = VectorPath {
            points: draft.points,
            closed,
        };
        let shift = path.shift_to_origin();
        let name = format!("Path {}", self.session.document().object_count() + 1);
        let _ = self.session.exec(AddObject {
            name,
            object: NewObject::Path(path),
            transform: Transform2D {
                translation: shift,
                ..Transform2D::IDENTITY
            },
            parent: None,
        });
        cx.notify();
    }

    fn append_pen(&mut self, id: ObjectId, draft: PenDraft, closed: bool, cx: &mut Context<Self>) {
        if draft.points.is_empty() {
            return;
        }
        let Some(transform) = self
            .session
            .document()
            .object(id)
            .map(|object| object.transform())
        else {
            return;
        };
        let Some(Payload::Path(mut path)) = self.session.document().object_payload(id) else {
            return;
        };
        if path.closed {
            return;
        }
        let pivot = path.size();
        for point in draft.points {
            path.points
                .push(world_point_to_local(point, transform, pivot));
        }
        if closed {
            path.closed = true;
        }
        let _ = self.session.exec(SetPath { id, path });
        self.path_edit_tool = PathEditTool::Select;
        cx.notify();
    }

    fn toggle_path_edit(&mut self, id: Option<ObjectId>) {
        if self.session.context().mode() == EditorMode::EditPath {
            self.session.set_mode(EditorMode::Object);
            self.path_point = None;
            self.path_edit_tool = PathEditTool::Select;
            self.pen = None;
            return;
        }
        let Some(id) = id.or_else(|| self.session.context().selection().active()) else {
            return;
        };
        if !matches!(
            self.session.document().object_payload(id),
            Some(Payload::Path(_))
        ) {
            return;
        }
        self.session.select_only(id);
        self.session.set_mode(EditorMode::EditPath);
        self.session.set_tool(ToolKind::Select);
        self.tool = "select".to_string();
        self.path_point = None;
        self.path_edit_tool = PathEditTool::Select;
    }

    fn pen_edit_click(&mut self, pointer: CanvasPointer, world: Vec2, cx: &mut Context<Self>) {
        let screen = Vec2::new(pointer.position.x.as_f32(), pointer.position.y.as_f32());
        match self.path_edit_tool {
            PathEditTool::AddLine => {
                if self.pen.is_none() {
                    let id = self.session.context().selection().active();
                    self.pen = Some(PenDraft {
                        points: Vec::new(),
                        cursor: None,
                        drag: None,
                        attach: id,
                    });
                }
                self.pen_down(pointer, world, cx);
            }
            PathEditTool::AddPoint => self.insert_point_at(screen, cx),
            PathEditTool::DeletePoint => self.delete_point_at(screen, cx),
            PathEditTool::Select => {}
        }
    }

    fn path_endpoint_world(&self, id: ObjectId) -> Option<Vec2> {
        let object = self.session.document().object(id)?;
        let Payload::Path(path) = self.session.document().object_payload(id)? else {
            return None;
        };
        let point = path.points.last()?;
        Some(object.transform().map_point(point.anchor, path.size()))
    }

    fn selected_path(&self) -> Option<(ObjectId, VectorPath, Transform2D)> {
        let id = self.session.context().selection().active()?;
        let transform = self.session.document().object(id)?.transform();
        let Payload::Path(path) = self.session.document().object_payload(id)? else {
            return None;
        };
        Some((id, path, transform))
    }

    fn insert_point_at(&mut self, screen: Vec2, cx: &mut Context<Self>) {
        let Some((id, mut path, transform)) = self.selected_path() else {
            return;
        };
        let viewport = self.session.context().viewport();
        let outline = path_outline(viewport, transform, &path, path.size());
        let Some((index, t)) = hit_outline_segment(&outline, screen) else {
            return;
        };
        if path.split_segment(index, t) {
            let _ = self.session.exec(SetPath { id, path });
            cx.notify();
        }
    }

    fn delete_point_at(&mut self, screen: Vec2, cx: &mut Context<Self>) {
        let Some((id, mut path, transform)) = self.selected_path() else {
            return;
        };
        let viewport = self.session.context().viewport();
        let outline = path_outline(viewport, transform, &path, path.size());
        let Some(index) = hit_outline_anchor(&outline, screen) else {
            return;
        };
        let minimum = if path.closed { 3 } else { 2 };
        if path.points.len() <= minimum {
            return;
        }
        path.points.remove(index);
        self.path_point = None;
        let _ = self.session.exec(SetPath { id, path });
        cx.notify();
    }

    fn confirm_pen(&mut self, cx: &mut Context<Self>) {
        if self.pen.is_some() {
            self.commit_pen(false, cx);
        }
    }

    fn delete_path_point(&mut self) -> bool {
        let Some(id) = self.session.context().selection().active() else {
            return false;
        };
        let Some(index) = self.path_point else {
            return false;
        };
        let Some(Payload::Path(mut path)) = self.session.document().object_payload(id) else {
            return false;
        };
        let minimum = if path.closed { 3 } else { 2 };
        if path.points.len() <= minimum || index >= path.points.len() {
            return true;
        }
        path.points.remove(index);
        self.path_point = Some(index.min(path.points.len().saturating_sub(1)));
        let _ = self.session.exec(SetPath { id, path });
        true
    }

    fn begin_point_drag(&mut self, index: usize, grab: Grab, cx: &mut Context<Self>) {
        let Some(id) = self.session.context().selection().active() else {
            return;
        };
        let Some(Payload::Path(path)) = self.session.document().object_payload(id) else {
            return;
        };
        self.path_point = Some(index);
        self.drag = Some(Drag::Point(PointDrag {
            id,
            index,
            grab,
            pivot: path.size(),
            path,
        }));
        cx.notify();
    }

    fn push_previews(&self, shapes: &mut Vec<CanvasShape>, fill: Color) {
        let viewport = self.session.context().viewport();
        if let Some(Drag::Shape(draft)) = &self.drag {
            let origin = viewport.screen_to_world(draft.origin_screen);
            let current = viewport.screen_to_world(draft.current_screen);
            let distance = (draft.current_screen.x - draft.origin_screen.x)
                .hypot(draft.current_screen.y - draft.origin_screen.y);
            let (translation, width, height) = if distance < CLICK_PX {
                (origin, 1.0, 1.0)
            } else {
                placed_box(origin, current, distance, 1.0, 1.0)
            };
            let path = draft_path(draft.kind, POLYGON_SIDES, width, height);
            shapes.push(outline_shape(
                "draft",
                Transform2D {
                    translation,
                    ..Transform2D::IDENTITY
                },
                &path,
                path.size(),
                viewport,
                fill,
                true,
            ));
        }
        if let Some(pending) = &self.polygon_pending {
            let path = VectorPath::polygon(pending.sides, pending.width, pending.height);
            shapes.push(outline_shape(
                "polygon-pending",
                Transform2D {
                    translation: pending.translation,
                    ..Transform2D::IDENTITY
                },
                &path,
                path.size(),
                viewport,
                fill,
                false,
            ));
        }
        if let Some(Drag::Point(drag)) = &self.drag {
            let key = object_key(drag.id);
            shapes.retain(|shape| shape.id != key);
            if let Some(object) = self.session.document().object(drag.id) {
                shapes.push(outline_shape(
                    key.as_ref(),
                    object.transform(),
                    &drag.path,
                    drag.pivot,
                    viewport,
                    fill,
                    false,
                ));
            }
        }
        if let Some(pen) = &self.pen {
            let mut points = Vec::new();
            if let Some(id) = pen.attach
                && let Some(start) = self.path_endpoint_world(id)
            {
                points.push(PathPoint::corner(start));
            }
            points.extend(pen.points.iter().cloned());
            let closing = pen.drag.as_ref().is_some_and(|drag| drag.closing);
            if !closing
                && let Some(cursor) = pen.cursor
                && points.last().is_none_or(|point| {
                    (point.anchor.x - cursor.x).hypot(point.anchor.y - cursor.y) > 0.5
                })
            {
                points.push(PathPoint::corner(cursor));
            }
            if points.len() >= 2 {
                let mut path = VectorPath {
                    points,
                    closed: false,
                };
                let shift = path.shift_to_origin();
                shapes.push(outline_shape(
                    "pen-draft",
                    Transform2D {
                        translation: shift,
                        ..Transform2D::IDENTITY
                    },
                    &path,
                    path.size(),
                    viewport,
                    fill,
                    true,
                ));
            }
        }
    }

    fn path_edit_overlay(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.session.context().mode() != EditorMode::EditPath {
            return None;
        }
        let id = self.session.context().selection().active()?;
        let (path, transform, pivot) = if let Some(Drag::Point(drag)) = &self.drag {
            if drag.id != id {
                return None;
            }
            let transform = self.session.document().object(id)?.transform();
            (drag.path.clone(), transform, drag.pivot)
        } else {
            let Payload::Path(path) = self.session.document().object_payload(id)? else {
                return None;
            };
            let transform = self.session.document().object(id)?.transform();
            let pivot = path.size();
            (path, transform, pivot)
        };
        let viewport = self.session.context().viewport();
        let outline = path_outline(viewport, transform, &path, pivot);
        let selected = self.path_point;
        let view = cx.entity();
        let mut layer = div().absolute().top_0().left_0();
        for (index, point) in outline.points.iter().enumerate() {
            layer = layer.child(handle_knob(
                point.anchor,
                index,
                Grab::Anchor,
                selected == Some(index),
                view.clone(),
                theme,
                density,
            ));
            if let Some(at) = point.handle_in {
                layer = layer.child(handle_knob(
                    at,
                    index,
                    Grab::HandleIn,
                    false,
                    view.clone(),
                    theme,
                    density,
                ));
            }
            if let Some(at) = point.handle_out {
                layer = layer.child(handle_knob(
                    at,
                    index,
                    Grab::HandleOut,
                    false,
                    view.clone(),
                    theme,
                    density,
                ));
            }
        }
        Some(layer.into_any_element())
    }

    fn apply_polygon_pending(&mut self) {
        let Some(pending) = self.polygon_pending.take() else {
            return;
        };
        let name = format!("Polygon {}", self.session.document().object_count() + 1);
        let _ = self.session.exec(AddObject {
            name,
            object: NewObject::Path(VectorPath::polygon(
                pending.sides,
                pending.width,
                pending.height,
            )),
            transform: Transform2D {
                translation: pending.translation,
                ..Transform2D::IDENTITY
            },
            parent: None,
        });
        self.session.set_mode(EditorMode::Object);
        self.path_point = None;
        self.session.set_tool(ToolKind::Select);
        self.tool = "select".to_string();
    }

    fn polygon_popup(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pending = self.polygon_pending.as_ref()?;
        let corner = self.session.context().viewport().world_to_screen(Vec2::new(
            pending.translation.x + pending.width,
            pending.translation.y,
        ));
        let sides = pending.sides;
        let view = cx.entity();
        Some(
            div()
                .absolute()
                .left(px(corner.x + 8.0))
                .top(px(corner.y))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    NumberInput::new("polygon-sides", sides as f32, 3.0..=64.0)
                        .integer()
                        .compact()
                        .label("Sides")
                        .width(px(120.0))
                        .on_change(move |value, _, cx| {
                            view.update(cx, |this, cx| {
                                if let Some(pending) = this.polygon_pending.as_mut() {
                                    pending.sides = value.round().clamp(3.0, 64.0) as u32;
                                }
                                cx.notify();
                            });
                        })
                        .theme(theme.clone())
                        .density(density),
                )
                .into_any_element(),
        )
    }

    fn prompt_image(&mut self, world: Vec2, _window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let rx = cx.update(|cx| {
                cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: true,
                    prompt: Some("Place images".into()),
                })
            });
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| this.place_image_files(world, &paths, cx));
        })
        .detach();
    }

    fn place_image_files(&mut self, world: Vec2, paths: &[PathBuf], cx: &mut Context<Self>) {
        let mut loaded = Vec::new();
        let mut skipped = 0usize;
        for path in paths {
            if !is_image_path(path) {
                skipped += 1;
                continue;
            }
            match read_image(path) {
                Some((bytes, width, height)) => {
                    loaded.push((image_label(path), bytes, width, height));
                }
                None => skipped += 1,
            }
        }
        if loaded.is_empty() {
            self.status = Some("No supported images in that selection".into());
            cx.notify();
            return;
        }
        let max_edge = if loaded.len() == 1 {
            IMAGE_MAX
        } else {
            IMAGE_CELL
        };
        let sizes: Vec<(f32, f32)> = loaded
            .iter()
            .map(|(_, _, width, height)| fit_edge(*width, *height, max_edge))
            .collect();
        let origins = image_origins(&sizes, IMAGE_GAP, IMAGE_ROW);
        let mut ids = Vec::new();
        for ((name, bytes, _, _), ((width, height), (x, y))) in
            loaded.into_iter().zip(sizes.into_iter().zip(origins))
        {
            let result = self.session.exec(AddObject {
                name,
                object: NewObject::Image {
                    width,
                    height,
                    bytes,
                },
                transform: Transform2D {
                    translation: Vec2::new(world.x + x, world.y + y),
                    ..Transform2D::IDENTITY
                },
                parent: None,
            });
            if let OpResult::Done(id) = result {
                ids.push(id);
            }
        }
        if ids.is_empty() {
            self.status = Some("Could not place those images".into());
            cx.notify();
            return;
        }
        self.session.select_set(ids);
        self.session.set_tool(ToolKind::Select);
        self.tool = "select".to_string();
        self.status = if skipped == 0 {
            None
        } else {
            Some(format!("Skipped {skipped} unsupported files"))
        };
        cx.notify();
    }

    fn drop_text_edit(&mut self) {
        self.text_session = None;
        self.editing = None;
        self.picker = None;
        self.session.set_mode(EditorMode::Object);
        self.session.break_text_burst();
    }

    fn finish_text_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_none() && self.text_session.is_none() {
            return;
        }
        self.drop_text_edit();
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn begin_text_edit(
        &mut self,
        id: ObjectId,
        select_all: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.active_modal().is_some() {
            return;
        }
        let Some(Payload::Text(text)) = self.session.document().object_payload(id) else {
            return;
        };
        let content = text.content.to_string();
        self.session.select_only(id);
        self.session.set_mode(EditorMode::EditText);
        self.session.set_tool(ToolKind::Select);
        self.tool = "select".to_string();
        self.drag = None;
        self.session.break_text_burst();
        self.editing = Some(id);
        let view = cx.entity().downgrade();
        let session = cx.new(|cx| {
            TextSession::new(
                cx,
                content,
                select_all,
                {
                    let view = view.clone();
                    move |content, app| {
                        let content = content.to_string();
                        let _ =
                            view.update(app, |editor, cx| editor.apply_text_draft(&content, cx));
                    }
                },
                move |window, app| {
                    let _ = view.update(app, |editor, cx| editor.finish_text_edit(window, cx));
                },
            )
        });
        self.text_session = Some(session.clone());
        window.defer(cx, move |window, cx| {
            session.update(cx, |session, cx| {
                session.focus_handle.focus(window, cx);
            });
        });
        cx.notify();
    }

    fn apply_text_draft(&mut self, content: &str, cx: &mut Context<Self>) {
        let Some(id) = self.editing else {
            return;
        };
        let Some(Payload::Text(mut text)) = self.session.document().object_payload(id) else {
            return;
        };
        text.set_content(content);
        let _ = self.session.exec(SetText {
            id,
            text,
            coalesce: true,
        });
        cx.notify();
    }

    fn edit_active_text(&mut self, cx: &mut Context<Self>, mutate: impl FnOnce(&mut Text)) {
        let Some(id) = self.session.context().selection().active() else {
            return;
        };
        let Some(Payload::Text(mut text)) = self.session.document().object_payload(id) else {
            return;
        };
        mutate(&mut text);
        let coalesce = self.editing == Some(id);
        let _ = self.session.exec(SetText { id, text, coalesce });
        cx.notify();
    }

    fn add_text(&mut self, world: Vec2, window: &mut Window, cx: &mut Context<Self>) {
        let (theme, _) = ui_theme(cx);
        let mut text = Text::new("Text");
        text.color = core_rgba(theme.text.primary);
        let width = Text::DEFAULT_WIDTH;
        let height = Text::DEFAULT_HEIGHT;
        let added = self.session.exec(AddObject {
            name: format!("Text {}", self.session.document().object_count() + 1),
            object: NewObject::Text(text),
            transform: Transform2D {
                translation: Vec2::new(world.x - width * 0.5, world.y - height * 0.5),
                ..Transform2D::IDENTITY
            },
            parent: None,
        });
        let OpResult::Done(id) = added else {
            cx.notify();
            return;
        };
        self.begin_text_edit(id, true, window, cx);
    }

    fn path_bar(&self, theme: &Theme, density: Density, cx: &mut Context<Self>) -> ObjectBar {
        let view = cx.entity();
        let editing = self.session.context().mode() == EditorMode::EditPath;
        let tool = self.path_edit_tool;
        let mode = Button::icon_square(if editing { "vector-bezier" } else { "box" })
            .id("path-mode")
            .small()
            .selected(editing)
            .tooltip(if editing { "Edit Mode" } else { "Object Mode" })
            .on_click({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.toggle_path_edit(None);
                        cx.notify();
                    });
                }
            })
            .theme(theme.clone())
            .density(density);
        let mut bar = ObjectBar::empty().id("canvas-path-bar").group_items([mode]);
        if editing {
            let edit_button =
                |id: &'static str, icon: &'static str, tip: &'static str, kind: PathEditTool| {
                    let view = view.clone();
                    let theme = theme.clone();
                    Button::icon_square(icon)
                        .id(id)
                        .small()
                        .selected(tool == kind)
                        .tooltip(tip)
                        .on_click(move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.path_edit_tool = if this.path_edit_tool == kind {
                                    PathEditTool::Select
                                } else {
                                    kind
                                };
                                if this.path_edit_tool != PathEditTool::AddLine {
                                    this.pen = None;
                                }
                                cx.notify();
                            });
                        })
                        .theme(theme)
                        .density(density)
                };
            bar = bar.group_items([
                edit_button(
                    "path-add-line",
                    "pointer-bolt",
                    "Add line",
                    PathEditTool::AddLine,
                ),
                edit_button(
                    "path-add-point",
                    "pointer-plus",
                    "Add point",
                    PathEditTool::AddPoint,
                ),
                edit_button(
                    "path-delete-point",
                    "trash",
                    "Delete point",
                    PathEditTool::DeletePoint,
                ),
            ]);
        }
        bar
    }

    fn text_bar(
        &self,
        text: &Text,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> ObjectBar {
        let view = cx.entity();
        let bold = text.weight >= 650.0;
        let align_icon = match text.align {
            TextAlign::Left => "align-left",
            TextAlign::Center => "align-center",
            TextAlign::Right => "align-right",
        };
        let align_tip = match text.align {
            TextAlign::Left => "Align Center",
            TextAlign::Center => "Align Right",
            TextAlign::Right => "Align Left",
        };
        ObjectBar::empty()
            .id("canvas-text-bar")
            .group_items([Badge::new("Text")
                .icon("typography")
                .filled(true)
                .theme(theme.clone())
                .density(density)])
            .group_items([
                Button::icon_square("bold")
                    .id("text-bold")
                    .small()
                    .selected(bold)
                    .tooltip("Bold")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_active_text(cx, |text| {
                                    text.weight = if text.weight >= 650.0 { 500.0 } else { 700.0 };
                                });
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
                Button::icon_square("italic")
                    .id("text-italic")
                    .small()
                    .selected(text.italic)
                    .tooltip("Italic")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_active_text(cx, |text| text.italic = !text.italic);
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
                Button::icon_square("strikethrough")
                    .id("text-strike")
                    .small()
                    .selected(text.strikethrough)
                    .tooltip("Strikethrough")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_active_text(cx, |text| {
                                    text.strikethrough = !text.strikethrough
                                });
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
                Button::icon_square(align_icon)
                    .id("text-align")
                    .small()
                    .tooltip(align_tip)
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_active_text(cx, |text| {
                                    text.align = match text.align {
                                        TextAlign::Left => TextAlign::Center,
                                        TextAlign::Center => TextAlign::Right,
                                        TextAlign::Right => TextAlign::Left,
                                    };
                                });
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            ])
            .group_items([
                NumberInput::new("text-size", text.font_size, 6.0..=512.0)
                    .integer()
                    .compact()
                    .label("Size")
                    .width(px(88.0))
                    .on_change({
                        let view = view.clone();
                        move |value, _, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_active_text(cx, |text| text.set_font_size(value));
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
                NumberInput::new("text-padding", text.padding, 0.0..=128.0)
                    .compact()
                    .label("Pad")
                    .width(px(88.0))
                    .on_change({
                        let view = view.clone();
                        move |value, _, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_active_text(cx, |text| {
                                    text.padding = value.max(0.0);
                                    text.ensure_height_for_content();
                                });
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            ])
            .group_items([
                self.color_picker(
                    "text-ink",
                    "Ink",
                    TextChrome::Ink,
                    text.color,
                    theme,
                    density,
                    cx,
                ),
                self.color_picker(
                    "text-fill",
                    "Fill",
                    TextChrome::Fill,
                    text.fill,
                    theme,
                    density,
                    cx,
                ),
                self.color_picker(
                    "text-stroke",
                    "Stroke",
                    TextChrome::Stroke,
                    text.stroke,
                    theme,
                    density,
                    cx,
                ),
            ])
            .group_items([
                NumberInput::new("text-stroke-width", text.stroke_width, 0.0..=64.0)
                    .compact()
                    .label("Stroke")
                    .width(px(96.0))
                    .on_change({
                        let view = view.clone();
                        move |value, _, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_active_text(cx, |text| {
                                    text.stroke_width = value.max(0.0)
                                });
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
                NumberInput::new("text-radius", text.corner_radius, 0.0..=512.0)
                    .compact()
                    .label("Radius")
                    .width(px(96.0))
                    .on_change({
                        let view = view;
                        move |value, _, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_active_text(cx, |text| {
                                    text.corner_radius = value.max(0.0)
                                });
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            ])
            .theme(theme.clone())
            .density(density)
    }

    fn color_picker(
        &self,
        id: &'static str,
        label: &'static str,
        which: TextChrome,
        color: Rgba,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> ColorPicker {
        let view = cx.entity();
        ColorPicker::new(id, ui_color(color))
            .label(label)
            .compact()
            .open(self.picker == Some(which))
            .on_toggle_open({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.picker = if this.picker == Some(which) {
                            None
                        } else {
                            Some(which)
                        };
                        cx.notify();
                    });
                }
            })
            .on_change({
                let view = view;
                move |color, _, cx| {
                    view.update(cx, |this, cx| {
                        this.edit_active_text(cx, |text| match which {
                            TextChrome::Ink => text.color = core_rgba(color),
                            TextChrome::Fill => text.fill = core_rgba(color),
                            TextChrome::Stroke => text.stroke = core_rgba(color),
                        });
                    });
                }
            })
            .theme(theme.clone())
            .density(density)
    }

    fn request_decode_pump(&mut self, cx: &mut Context<Self>) {
        if self.decode_pump {
            return;
        }
        self.decode_pump = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(32))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.decode_pump = false;
                cx.notify();
            });
        })
        .detach();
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

fn handle_keys(keys: GestureKeys) -> HandleKeys {
    HandleKeys {
        shift: keys.shift,
        control: keys.control,
    }
}

fn resize_handle(handle: ScaleHandle) -> ResizeHandle {
    match handle {
        ScaleHandle::North => ResizeHandle::North,
        ScaleHandle::East => ResizeHandle::East,
        ScaleHandle::South => ResizeHandle::South,
        ScaleHandle::West => ResizeHandle::West,
        ScaleHandle::NorthWest => ResizeHandle::NorthWest,
        ScaleHandle::NorthEast => ResizeHandle::NorthEast,
        ScaleHandle::SouthEast => ResizeHandle::SouthEast,
        ScaleHandle::SouthWest => ResizeHandle::SouthWest,
    }
}

fn save_directory(path: Option<&Path>) -> PathBuf {
    path.and_then(|path| path.parent())
        .filter(|path| path.is_dir())
        .map(Path::to_path_buf)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

fn with_duckx_extension(path: PathBuf) -> PathBuf {
    if path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("duckx"))
    {
        path
    } else {
        let mut name = path.into_os_string();
        name.push(".duckx");
        PathBuf::from(name)
    }
}

async fn save_current(this: gpui::WeakEntity<Editor>, cx: &mut gpui::AsyncApp) -> bool {
    let snapshot = this.update(cx, |this, cx| {
        this.drop_text_edit();
        this.commit_gesture();
        this.path.clone().map(|path| this.write_document(&path, cx))
    });
    match snapshot {
        Ok(Some(saved)) => saved,
        Ok(None) => {
            let directory = save_directory(None);
            let rx = cx.update(|cx| cx.prompt_for_new_path(&directory, Some("Untitled.duckx")));
            let Ok(Ok(Some(path))) = rx.await else {
                return false;
            };
            let path = with_duckx_extension(path);
            this.update(cx, |this, cx| this.write_document(&path, cx))
                .unwrap_or(false)
        }
        Err(_) => false,
    }
}

fn object_key(id: ObjectId) -> SharedString {
    format!("{}:{}", id.index(), id.generation()).into()
}

fn parse_object_key(key: &str) -> Option<ObjectId> {
    let (index, generation) = key.split_once(':')?;
    ObjectId::from_parts(index.parse().ok()?, generation.parse().ok()?)
}

fn object_info_rows(session: &Session) -> Vec<(SharedString, SharedString)> {
    let Some(id) = session.context().selection().active() else {
        return Vec::new();
    };
    let Some(object) = session.document().object(id) else {
        return Vec::new();
    };
    let kind = match session.document().payload(object.payload()) {
        Some(Payload::Path(_)) => "Path",
        Some(Payload::Image(_)) => "Image",
        Some(Payload::Text(_)) => "Text",
        None => "Object",
    };
    vec![
        ("Name".into(), object.name().into()),
        ("Type".into(), kind.into()),
    ]
}

fn asset_entries(session: &Session) -> Vec<AssetEntry> {
    session
        .document()
        .iter_objects()
        .filter_map(|(id, object)| {
            let payload = session.document().payload(object.payload())?;
            matches!(payload, Payload::Image(_)).then(|| {
                let label = object.name().trim();
                let label = if label.is_empty() { "Image" } else { label };
                AssetEntry::new(object_key(id), label).icon("photo")
            })
        })
        .collect()
}

fn placed_box(
    origin: Vec2,
    current: Vec2,
    screen_distance: f32,
    default_w: f32,
    default_h: f32,
) -> (Vec2, f32, f32) {
    if screen_distance < CLICK_PX {
        return (
            Vec2::new(current.x - default_w * 0.5, current.y - default_h * 0.5),
            default_w,
            default_h,
        );
    }
    (
        Vec2::new(origin.x.min(current.x), origin.y.min(current.y)),
        (origin.x - current.x).abs(),
        (origin.y - current.y).abs(),
    )
}

fn draft_path(kind: DraftShape, sides: u32, width: f32, height: f32) -> VectorPath {
    match kind {
        DraftShape::Rectangle => VectorPath::rectangle(width, height, 0.0),
        DraftShape::Ellipse => VectorPath::ellipse(width, height),
        DraftShape::Polygon => VectorPath::polygon(sides, width, height),
    }
}

fn apply_point(drag: &mut PointDrag, world: Vec2, transform: Transform2D) {
    if drag.index >= drag.path.points.len() {
        return;
    }
    let local = transform.unmap_point(world, drag.pivot);
    let point = &mut drag.path.points[drag.index];
    match drag.grab {
        Grab::Anchor => point.anchor = local,
        Grab::HandleIn => point.handle_in = handle_offset(point.anchor, local),
        Grab::HandleOut => point.handle_out = handle_offset(point.anchor, local),
    }
}

fn handle_offset(anchor: Vec2, local: Vec2) -> Option<Vec2> {
    let offset = Vec2::new(local.x - anchor.x, local.y - anchor.y);
    if offset.x.abs() < 1e-3 && offset.y.abs() < 1e-3 {
        None
    } else {
        Some(offset)
    }
}

fn snap_axis(origin: Vec2, point: Vec2) -> Vec2 {
    let dx = point.x - origin.x;
    let dy = point.y - origin.y;
    let len = dx.hypot(dy);
    if len < 1e-3 {
        return point;
    }
    let step = std::f32::consts::FRAC_PI_4;
    let snapped = (dy.atan2(dx) / step).round() * step;
    Vec2::new(
        origin.x + snapped.cos() * len,
        origin.y + snapped.sin() * len,
    )
}

fn world_point_to_local(point: PathPoint, transform: Transform2D, pivot: Vec2) -> PathPoint {
    let anchor = transform.unmap_point(point.anchor, pivot);
    let local_offset = |offset: Option<Vec2>| {
        offset.map(|offset| {
            let tip = transform.unmap_point(
                Vec2::new(point.anchor.x + offset.x, point.anchor.y + offset.y),
                pivot,
            );
            Vec2::new(tip.x - anchor.x, tip.y - anchor.y)
        })
    };
    PathPoint {
        anchor,
        handle_in: local_offset(point.handle_in),
        handle_out: local_offset(point.handle_out),
    }
}

fn px_vec(point: Point<Pixels>) -> Vec2 {
    Vec2::new(point.x.as_f32(), point.y.as_f32())
}

fn cubic_at(p0: Vec2, c1: Vec2, c2: Vec2, p1: Vec2, t: f32) -> Vec2 {
    let u = 1.0 - t;
    let uu = u * u;
    let tt = t * t;
    Vec2::new(
        uu * u * p0.x + 3.0 * uu * t * c1.x + 3.0 * u * tt * c2.x + tt * t * p1.x,
        uu * u * p0.y + 3.0 * uu * t * c1.y + 3.0 * u * tt * c2.y + tt * t * p1.y,
    )
}

fn hit_outline_anchor(outline: &CanvasOutline, screen: Vec2) -> Option<usize> {
    outline
        .points
        .iter()
        .enumerate()
        .find_map(|(index, point)| {
            let at = px_vec(point.anchor);
            ((at.x - screen.x).hypot(at.y - screen.y) <= CLOSE_PX).then_some(index)
        })
}

fn hit_outline_segment(outline: &CanvasOutline, screen: Vec2) -> Option<(usize, f32)> {
    let count = outline.points.len();
    if count < 2 {
        return None;
    }
    let segments = if outline.closed { count } else { count - 1 };
    let mut best: Option<(usize, f32, f32)> = None;
    for index in 0..segments {
        let current = &outline.points[index];
        let next = &outline.points[(index + 1) % count];
        let p0 = px_vec(current.anchor);
        let p1 = px_vec(next.anchor);
        let c1 = current.handle_out.map(px_vec).unwrap_or(p0);
        let c2 = next.handle_in.map(px_vec).unwrap_or(p1);
        for step in 1..24 {
            let t = step as f32 / 24.0;
            let at = cubic_at(p0, c1, c2, p1, t);
            let dist = (at.x - screen.x).hypot(at.y - screen.y);
            if dist <= CLOSE_PX && best.is_none_or(|(_, _, best_dist)| dist < best_dist) {
                best = Some((index, t, dist));
            }
        }
    }
    best.map(|(index, t, _)| (index, t))
}

fn outline_shape(
    id: &str,
    transform: Transform2D,
    path: &VectorPath,
    pivot: Vec2,
    viewport: duckx_core::Viewport,
    fill: Color,
    dashed: bool,
) -> CanvasShape {
    let outline = path_outline(viewport, transform, path, pivot);
    let zoom = viewport.zoom();
    let screen_w = (pivot.x * transform.scale.x).abs() * zoom;
    let screen_h = (pivot.y * transform.scale.y).abs() * zoom;
    let center = viewport.world_to_screen(Vec2::new(
        transform.translation.x + pivot.x * 0.5,
        transform.translation.y + pivot.y * 0.5,
    ));
    CanvasShape {
        id: id.into(),
        origin: point(px(center.x - screen_w * 0.5), px(center.y - screen_h * 0.5)),
        size: size(px(screen_w), px(screen_h)),
        rotation_degrees: transform.rotation.to_degrees(),
        corner_radius: px(0.0),
        fill: if dashed { Color::TRANSPARENT } else { fill },
        stroke: fill,
        stroke_width: px(1.5),
        stroke_dashed: dashed,
        image: None,
        label: None,
        outline: Some(outline),
    }
}

fn handle_knob(
    at: Point<Pixels>,
    index: usize,
    grab: Grab,
    selected: bool,
    view: gpui::Entity<Editor>,
    theme: &Theme,
    density: Density,
) -> impl IntoElement {
    let handle = if matches!(grab, Grab::Anchor) {
        CanvasHandle::anchor(selected)
    } else {
        CanvasHandle::circle()
    };
    div()
        .absolute()
        .left(at.x - px(8.0))
        .top(at.y - px(8.0))
        .w(px(16.0))
        .h(px(16.0))
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _, cx| {
            cx.stop_propagation();
            view.update(cx, |this, cx| this.begin_point_drag(index, grab, cx));
        })
        .child(handle.theme(theme.clone()).density(density))
}

fn screen_bounds(anchor: Vec2, current: Vec2) -> Bounds<Pixels> {
    Bounds {
        origin: Point {
            x: px(anchor.x.min(current.x)),
            y: px(anchor.y.min(current.y)),
        },
        size: Size {
            width: px((anchor.x - current.x).abs()),
            height: px((anchor.y - current.y).abs()),
        },
    }
}

fn ui_color(color: Rgba) -> Color {
    Color {
        r: color.r,
        g: color.g,
        b: color.b,
        a: color.a,
    }
}

fn core_rgba(color: Color) -> Rgba {
    Rgba {
        r: color.r,
        g: color.g,
        b: color.b,
        a: color.a,
    }
}

fn fit_edge(width: f32, height: f32, max_edge: f32) -> (f32, f32) {
    let width = width.max(1.0);
    let height = height.max(1.0);
    let scale = (max_edge / width.max(height)).min(1.0);
    (width * scale, height * scale)
}

fn read_image(path: &PathBuf) -> Option<(Vec<u8>, f32, f32)> {
    let bytes = std::fs::read(path).ok()?;
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes.clone()))
        .with_guessed_format()
        .ok()?;
    let (width, height) = reader.into_dimensions().ok()?;
    if width == 0 || height == 0 {
        return None;
    }
    Some((bytes, width as f32, height as f32))
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
        let (theme, density) = ui_theme(cx);
        let decoding = self.images.sync(window, self.session.document());
        let images = &mut self.images;
        let editing = self.editing;
        let session = &self.session;
        let (mut shapes, selections, grid) = project(
            session,
            theme.accent,
            theme.node.socket.image,
            editing,
            |asset, degrees| images.frame(window, asset, degrees),
        );
        self.push_previews(&mut shapes, theme.accent);
        if decoding {
            self.request_decode_pump(cx);
        }
        let screen = self.session.context().viewport().screen_size();
        let dirty = self.session.is_dirty();
        let subtitle = self
            .status
            .clone()
            .unwrap_or_else(|| "Duckx Canvas".to_string());
        let gesturing = self.session.active_modal().is_some();
        let can_undo = self.session.history().can_undo() || gesturing;
        let can_redo = self.session.history().can_redo() && !gesturing;
        let focus = self.focus.clone();

        let mut workspace = CanvasWorkspace::new(self.document_title())
            .subtitle(subtitle)
            .dirty(dirty)
            .settings_open(self.settings_open)
            .can_undo(can_undo)
            .can_redo(can_redo)
            .focus(focus)
            .active_tool(self.tool_id())
            .shapes(shapes)
            .selections(selections)
            .marquee(self.marquee_bounds())
            .grid(self.themes.show_grid.then_some(grid))
            .zoom(self.session.context().viewport().zoom())
            .on_zoom_reset({
                let view = cx.entity();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        let screen = this.session.context().viewport().screen_size();
                        this.session
                            .context_mut()
                            .viewport_mut()
                            .zoom_at(Vec2::new(screen.x * 0.5, screen.y * 0.5), 1.0);
                        cx.notify();
                    });
                }
            })
            .stage_size(size(px(screen.x), px(screen.y)))
            .on_tool({
                let view = cx.entity();
                move |id, window, cx| {
                    view.update(cx, |this, cx| this.set_tool(id.as_ref(), window, cx));
                }
            })
            .on_delete({
                let view = cx.entity();
                move |window, cx| {
                    view.update(cx, |this, cx| this.delete_selection(window, cx));
                }
            })
            .on_escape({
                let view = cx.entity();
                move |window, cx| {
                    view.update(cx, |this, cx| this.escape(window, cx));
                }
            })
            .on_confirm({
                let view = cx.entity();
                move |_, cx| {
                    view.update(cx, |this, cx| this.confirm_pen(cx));
                }
            })
            .on_files_dropped({
                let view = cx.entity();
                move |at, paths, _, cx| {
                    view.update(cx, |this, cx| {
                        let world = this
                            .session
                            .context()
                            .viewport()
                            .screen_to_world(Vec2::new(at.x.as_f32(), at.y.as_f32()));
                        this.place_image_files(world, &paths, cx);
                    });
                }
            })
            .on_pointer_down({
                let view = cx.entity();
                move |pointer, window, cx| {
                    view.update(cx, |this, cx| this.on_pointer(pointer, window, cx));
                }
            })
            .on_gesture_down({
                let view = cx.entity();
                move |gesture, window, cx| {
                    view.update(cx, |this, cx| this.on_gesture(gesture, window, cx));
                }
            })
            .on_gesture_move({
                let view = cx.entity();
                move |at, keys, _, cx| {
                    view.update(cx, |this, cx| this.on_drag_move(at, keys, cx));
                }
            })
            .on_gesture_up({
                let view = cx.entity();
                move |at, keys, _, cx| {
                    view.update(cx, |this, cx| this.on_drag_up(at, keys, cx));
                }
            })
            .on_scroll({
                let view = cx.entity();
                move |at, delta, _, cx| {
                    view.update(cx, |this, cx| {
                        let zoom = this.session.context().viewport().zoom();
                        let factor = if delta > 0.0 { 1.1 } else { 0.9 };
                        this.session
                            .context_mut()
                            .viewport_mut()
                            .zoom_at(Vec2::new(at.x.as_f32(), at.y.as_f32()), zoom * factor);
                        cx.notify();
                    });
                }
            })
            .on_pan({
                let view = cx.entity();
                move |delta, _, cx| {
                    view.update(cx, |this, cx| {
                        this.session
                            .context_mut()
                            .viewport_mut()
                            .pan_by_screen(Vec2::new(delta.x.as_f32(), delta.y.as_f32()));
                        cx.notify();
                    });
                }
            })
            .on_open({
                let view = cx.entity();
                move |window, cx| {
                    view.update(cx, |this, cx| this.open_file(window, cx));
                }
            })
            .on_save({
                let view = cx.entity();
                move |window, cx| {
                    view.update(cx, |this, cx| this.save_file(false, window, cx));
                }
            })
            .on_save_as({
                let view = cx.entity();
                move |window, cx| {
                    view.update(cx, |this, cx| this.save_file(true, window, cx));
                }
            })
            .on_undo({
                let view = cx.entity();
                move |window, cx| {
                    view.update(cx, |this, cx| this.undo(window, cx));
                }
            })
            .on_redo({
                let view = cx.entity();
                move |window, cx| {
                    view.update(cx, |this, cx| this.redo(window, cx));
                }
            })
            .on_stage_resize({
                let view = cx.entity();
                move |next, _, cx| {
                    let view = view.clone();
                    cx.defer(move |cx| {
                        view.update(cx, |this, cx| this.resize_stage(next, cx));
                    });
                }
            })
            .on_settings({
                let view = cx.entity();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.settings_open = true;
                        cx.notify();
                    });
                }
            })
            .theme(theme.clone())
            .density(density);
        if let Some(id) = self.editing {
            if let Some(bounds) = project_bounds(&self.session, id)
                && let Some(Payload::Text(text)) = self.session.document().object_payload(id)
                && let Some(session) = self.text_session.clone()
            {
                let scale = self
                    .session
                    .document()
                    .object(id)
                    .map(|object| object.transform().scale)
                    .unwrap_or(Vec2::new(1.0, 1.0));
                let zoom = self.session.context().viewport().zoom();
                let appearance = text_paint(&text, scale.x.abs() * zoom, scale.y.abs() * zoom);
                session.update(cx, |session, _| {
                    session.frame = bounds;
                    session.appearance = appearance;
                });
                workspace = workspace.stage_overlay(session);
            } else {
                self.drop_text_edit();
            }
        } else if let Some(menu) = &self.menu {
            workspace = workspace.stage_overlay(self.context_menu(menu, &theme, density, cx));
        } else if let Some(popup) = self.polygon_popup(&theme, density, cx) {
            workspace = workspace.stage_overlay(popup);
        } else if let Some(overlay) = self.path_edit_overlay(&theme, density, cx) {
            workspace = workspace.stage_overlay(overlay);
        }
        if let Some(id) = self.session.context().selection().active() {
            match self.session.document().object_payload(id) {
                Some(Payload::Text(text)) => {
                    workspace = workspace.object_bar(self.text_bar(&text, &theme, density, cx));
                }
                Some(Payload::Path(_)) if self.session.context().tool() == ToolKind::Select => {
                    workspace = workspace.object_bar(self.path_bar(&theme, density, cx));
                }
                _ => {}
            }
        }
        workspace = if self.assets_open {
            let tab = self.assets_tab;
            let rows = object_info_rows(&self.session);
            let items = asset_entries(&self.session);
            let selected = self.session.context().selection().active().map(object_key);
            workspace.assets_panel(
                AssetsPanel::new(tab)
                    .object_rows(rows)
                    .items(items)
                    .selected(selected)
                    .on_tab({
                        let view = cx.entity();
                        move |tab, _, cx| {
                            view.update(cx, |this, cx| {
                                this.assets_tab = tab;
                                cx.notify();
                            });
                        }
                    })
                    .on_close({
                        let view = cx.entity();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.assets_open = false;
                                cx.notify();
                            });
                        }
                    })
                    .on_select({
                        let view = cx.entity();
                        move |id, window, cx| {
                            view.update(cx, |this, cx| {
                                if let Some(object) = parse_object_key(id.as_ref()) {
                                    this.session.select_only(object);
                                    this.set_tool("select", window, cx);
                                } else {
                                    cx.notify();
                                }
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            )
        } else {
            workspace.on_open_assets({
                let view = cx.entity();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.assets_open = true;
                        cx.notify();
                    });
                }
            })
        };
        if self.settings_open {
            // Center in the window. The canvas screen size can stay short until the
            // stage reports a real height, which pins the modal to the top.
            let viewport = window.viewport_size();
            let geometry = self
                .settings_geometry
                .clone()
                .unwrap_or_else(|| SettingsModal::default_geometry(viewport));
            workspace = workspace.overlay(
                SettingsModal::new(self.themes.settings_props())
                    .floating(geometry)
                    .on_close({
                        let view = cx.entity();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.settings_open = false;
                                cx.notify();
                            });
                        }
                    })
                    .on_geometry_change({
                        let view = cx.entity();
                        move |geometry, _, cx| {
                            view.update(cx, |this, cx| {
                                this.settings_geometry = Some(geometry);
                                cx.notify();
                            });
                        }
                    })
                    .on_tab({
                        let view = cx.entity();
                        move |tab, _, cx| {
                            view.update(cx, |this, cx| {
                                this.themes.settings_tab = tab;
                                cx.notify();
                            });
                        }
                    })
                    .on_toggle_grid({
                        let view = cx.entity();
                        move |on, _, cx| {
                            view.update(cx, |this, cx| {
                                this.themes.show_grid = on;
                                cx.notify();
                            });
                        }
                    })
                    .on_toggle_snap({
                        let view = cx.entity();
                        move |on, _, cx| {
                            view.update(cx, |this, cx| {
                                this.themes.snap_to_grid = on;
                                cx.notify();
                            });
                        }
                    })
                    .on_panel_opacity({
                        let view = cx.entity();
                        move |value, _, cx| {
                            view.update(cx, |this, cx| {
                                this.themes.panel_opacity = value;
                                cx.notify();
                            });
                        }
                    })
                    .on_bento_gap({
                        let view = cx.entity();
                        move |value, _, cx| {
                            view.update(cx, |this, cx| {
                                this.themes.bento_gap = value;
                                cx.notify();
                            });
                        }
                    })
                    .on_theme_event({
                        let view = cx.entity();
                        move |event, _, cx| {
                            view.update(cx, |this, cx| this.on_theme_event(event, cx));
                        }
                    })
                    .theme(theme)
                    .density(density),
            );
        }
        workspace
    }
}
