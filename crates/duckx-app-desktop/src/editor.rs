//! Desktop editor view. It owns a [`Session`] and renders only [`CanvasWorkspace`].

use std::path::{Path, PathBuf};
use std::time::Duration;

use duckx_core::{
    Aabb, AddObject, DeleteObjects, Document, DuplicateObjects, EditorMode, HandleKeys, NewObject,
    ObjectId, OneShot, OpResult, Payload, ReorderSelection, ResizeHandle, Rgba, Session, SetText,
    StackMove, Text, TextAlign, ToolKind, Transform2D, Vec2, VectorPath, load_duckx, save_duckx,
};
use gpui::{
    AppContext, Bounds, Context, FocusHandle, IntoElement, ParentElement, PathPromptOptions,
    Pixels, Point, PromptLevel, Render, SharedString, Size, Styled, Window, div, px, size,
};
use gpui_duckx::{
    AssetEntry, AssetsPanel, AssetsTab, Badge, Button, CanvasGesture, CanvasPointer,
    CanvasWorkspace, Color, ColorPicker, ContextMenu, ContextMenuItem, Density, GestureKeys,
    ModalGeometry, NumberInput, ObjectBar, PointerButton, ScaleHandle, SettingsModal, Theme,
    ThemeEditorEvent, chrome_layout, set_ui_theme, ui_theme,
};

use crate::images::{ImageGallery, image_label, image_origins, is_image_path};
use crate::project::{project, project_bounds, text_paint};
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
}

const MARQUEE_MIN: f32 = 3.0;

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
        if self.editing.is_some() {
            self.finish_text_edit(window, cx);
        }
        if self.session.active_modal().is_some() {
            let _ = self.session.modal_cancel();
        }
        self.drag = None;
        self.tool = id.to_string();
        let tool = match id {
            "rect" => ToolKind::Rectangle,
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
        match self.session.context().tool() {
            ToolKind::Rectangle => self.add_path(world, cx),
            ToolKind::Image => self.prompt_image(world, window, cx),
            ToolKind::Text => self.add_text(world, window, cx),
            ToolKind::Select => {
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
        match self.drag.as_mut() {
            Some(Drag::Marquee(marquee)) => marquee.current = screen,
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
        match self.drag.take() {
            Some(Drag::Move(drag)) if drag.active => {
                let _ = self.session.modal_update_keys(screen, handle_keys(keys));
                let _ = self.session.modal_confirm();
            }
            Some(Drag::Marquee(marquee)) => self.apply_marquee(marquee),
            _ => {}
        }
        cx.notify();
    }

    fn add_path(&mut self, world: Vec2, cx: &mut Context<Self>) {
        let name = format!("Rectangle {}", self.session.document().object_count() + 1);
        let _ = self.session.exec(AddObject {
            name,
            object: NewObject::Path(VectorPath::rectangle(RECT_W, RECT_H, 0.0)),
            transform: Transform2D {
                translation: Vec2::new(world.x - RECT_W * 0.5, world.y - RECT_H * 0.5),
                ..Transform2D::IDENTITY
            },
            parent: None,
        });
        cx.notify();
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
        Some(Payload::Path(_)) => "Rectangle",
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
        let (shapes, selections, grid) = project(
            session,
            theme.accent,
            theme.node.socket.image,
            editing,
            |asset, degrees| images.frame(window, asset, degrees),
        );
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
        }
        if let Some(id) = self.session.context().selection().active()
            && let Some(Payload::Text(text)) = self.session.document().object_payload(id)
        {
            workspace = workspace.object_bar(self.text_bar(&text, &theme, density, cx));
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
