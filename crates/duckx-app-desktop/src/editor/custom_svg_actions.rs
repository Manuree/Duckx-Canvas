//! Custom SVG library actions: collection creation, save-selection-as-SVG,
//! file import, item/collection context menus, name modal, delete confirmations,
//! and canvas `Export → Save as SVG…`.

use std::path::{Path, PathBuf};

use duckx_core::ObjectId;
use duckx_render::{can_export_objects_to_svg, export_document_objects_to_svg};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, SharedString, Styled, Window, deferred, div,
    px,
};
use gpui_duckx::{
    Button, ContextMenu, ContextMenuItem, Density, DialogButton, DialogButtonRole, DialogLevel,
    Modal, ModalBackdrop, SnackbarKind, Text as UiText, TextInput, Theme,
};

use super::custom_svg_ui::{
    SvgLibraryContextMenu, SvgLibraryMenuTarget, SvgNameModalKind, SvgNameModalState,
};
use super::dialogs::DialogSpec;
use super::image_save::{default_save_file_name_with_ext, write_replacing};
use super::{Editor, PickerOutcome, picker_outcome};
use crate::custom_svg::{CUSTOM_SVG_UNCATEGORIZED, open_folder_in_file_manager};

impl Editor {
    /// Returns the effective canvas selection IDs that can be exported to SVG.
    pub(super) fn svg_exportable_selection_ids(&self) -> Vec<ObjectId> {
        let ids: Vec<ObjectId> = self.session.selection().iter().collect();
        if ids.is_empty() {
            return Vec::new();
        }
        if can_export_objects_to_svg(self.session.document(), &ids) {
            ids
        } else {
            Vec::new()
        }
    }

    pub(super) fn open_svg_name_modal(
        &mut self,
        kind: SvgNameModalKind,
        initial_value: String,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        self.nodes.param_context_menu = None;
        self.styles.preset_context_menu = None;
        self.custom_svg.close_popovers();
        self.custom_png.close_popovers();
        self.custom_svg.name_modal = Some(SvgNameModalState {
            kind,
            value: initial_value,
            focus: cx.focus_handle(),
            needs_focus: true,
        });
        cx.notify();
    }

    pub(super) fn close_svg_name_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.custom_svg.name_modal.take().is_some() {
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    pub(super) fn open_svg_collection_modal(&mut self, cx: &mut Context<Self>) {
        self.open_svg_name_modal(SvgNameModalKind::CreateCollection, String::new(), cx);
    }

    pub(super) fn on_svg_collection_add_click(
        &mut self,
        group_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let export_ids = self.svg_exportable_selection_ids();
        if !export_ids.is_empty() {
            let suggested = export_ids
                .first()
                .and_then(|&id| self.session.document().object(id))
                .map(|o| o.name().trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Custom Shape".to_string());
            self.open_svg_name_modal(
                SvgNameModalKind::SaveSelectionToCollection {
                    group_name: group_name.to_string(),
                },
                suggested,
                cx,
            );
        } else {
            self.prompt_import_svg_to_collection(group_name.to_string(), window, cx);
        }
    }

    pub(super) fn prompt_import_svg_to_collection(
        &mut self,
        group_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.custom_svg.close_popovers();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(rx) = cx.update(|_, cx| {
                cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: true,
                    prompt: Some(SharedString::from("Import SVG")),
                })
            }) else {
                return;
            };
            let paths = match rx.await {
                Ok(Ok(Some(paths))) => paths,
                _ => return,
            };
            let _ = this.update(cx, |this, cx| {
                let mut imported = 0usize;
                let mut first_err: Option<String> = None;
                for path in paths {
                    let is_svg = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("svg"));
                    if !is_svg {
                        if first_err.is_none() {
                            first_err = Some(format!(
                                "Skipped non-SVG file: {}",
                                path.file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("file")
                            ));
                        }
                        continue;
                    }
                    match this
                        .custom_svg
                        .library
                        .import_svg_file_to_collection(&group_name, &path)
                    {
                        Ok(_) => imported += 1,
                        Err(err) => {
                            if first_err.is_none() {
                                first_err = Some(err);
                            }
                        }
                    }
                }
                if imported > 0 {
                    this.show_toast(
                        SnackbarKind::Success,
                        format!("Imported {imported} SVG(s) into {group_name}"),
                        cx,
                    );
                } else if let Some(err) = first_err {
                    this.show_toast(SnackbarKind::Error, err, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn submit_svg_name_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = self.custom_svg.name_modal.clone() else {
            return;
        };
        let raw_value = modal.value.clone();
        match modal.kind {
            SvgNameModalKind::CreateCollection => {
                match self.custom_svg.library.create_collection(&raw_value) {
                    Ok(name) => {
                        self.custom_svg.name_modal = None;
                        self.focus.focus(window, cx);
                        self.show_toast(
                            SnackbarKind::Success,
                            format!("Created collection \"{name}\""),
                            cx,
                        );
                    }
                    Err(err) => {
                        self.show_toast(SnackbarKind::Warning, err, cx);
                    }
                }
            }
            SvgNameModalKind::SaveSelectionToCollection { group_name } => {
                let ids = self.svg_exportable_selection_ids();
                if ids.is_empty() {
                    self.show_toast(
                        SnackbarKind::Warning,
                        "Select SVG-exportable objects on the canvas first",
                        cx,
                    );
                    return;
                }
                let out = match export_document_objects_to_svg(
                    self.session.document(),
                    &ids,
                    0.0,
                    None,
                ) {
                    Ok(out) => out,
                    Err(err) => {
                        self.show_toast(SnackbarKind::Error, err, cx);
                        return;
                    }
                };
                match self.custom_svg.library.save_svg_to_collection(
                    &group_name,
                    &raw_value,
                    out.svg.as_bytes(),
                ) {
                    Ok(item) => {
                        self.custom_svg.name_modal = None;
                        self.focus.focus(window, cx);
                        self.show_toast(
                            SnackbarKind::Success,
                            format!("Saved \"{}\" to {group_name}", item.display_name),
                            cx,
                        );
                    }
                    Err(err) => {
                        self.show_toast(SnackbarKind::Warning, err, cx);
                    }
                }
            }
            SvgNameModalKind::RenameItem { rel_path } => {
                match self.custom_svg.library.rename_svg(&rel_path, &raw_value) {
                    Ok(new_rel) => {
                        if let Some(placing) = self.custom_svg.placing.as_mut()
                            && placing.rel_path == rel_path
                        {
                            placing.rel_path = new_rel;
                        }
                        self.custom_svg.name_modal = None;
                        self.focus.focus(window, cx);
                        self.show_toast(SnackbarKind::Success, "Renamed SVG", cx);
                    }
                    Err(err) => {
                        self.show_toast(SnackbarKind::Warning, err, cx);
                    }
                }
            }
            SvgNameModalKind::RenameCollection { group_name } => {
                match self
                    .custom_svg
                    .library
                    .rename_collection(&group_name, &raw_value)
                {
                    Ok(new_name) => {
                        let old_prefix = format!("{group_name}/");
                        let new_prefix = format!("{new_name}/");
                        if let Some(placing) = self.custom_svg.placing.as_mut()
                            && let Some(rest) = placing.rel_path.strip_prefix(&old_prefix)
                        {
                            placing.rel_path = format!("{new_prefix}{rest}");
                        }
                        self.custom_svg.name_modal = None;
                        self.focus.focus(window, cx);
                        self.show_toast(
                            SnackbarKind::Success,
                            format!("Renamed collection to \"{new_name}\""),
                            cx,
                        );
                    }
                    Err(err) => {
                        self.show_toast(SnackbarKind::Warning, err, cx);
                    }
                }
            }
        }
        cx.notify();
    }

    pub(super) fn svg_name_modal_overlay(
        &mut self,
        window: &mut Window,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (kind, value, focus, needs_focus) = {
            let state = self.custom_svg.name_modal.as_mut()?;
            let needs = state.needs_focus;
            state.needs_focus = false;
            (
                state.kind.clone(),
                state.value.clone(),
                state.focus.clone(),
                needs,
            )
        };
        if needs_focus {
            focus.focus(window, cx);
        }
        let (title, icon, subtitle, placeholder, confirm_label, import_group) = match &kind {
            SvgNameModalKind::CreateCollection => (
                "New Collection",
                "folder-plus",
                "Create a folder in your custom SVG library".to_string(),
                "e.g. My Shapes",
                "Create",
                None,
            ),
            SvgNameModalKind::SaveSelectionToCollection { group_name } => (
                "Save Custom SVG",
                "device-floppy",
                format!("Save selected shapes into {group_name}"),
                "Shape name",
                "Save",
                Some(group_name.clone()),
            ),
            SvgNameModalKind::RenameItem { .. } => (
                "Rename SVG",
                "pencil",
                "Enter a new file name (without .svg)".to_string(),
                "File name",
                "Rename",
                None,
            ),
            SvgNameModalKind::RenameCollection { group_name } => (
                "Rename Collection",
                "pencil",
                format!("Rename folder \"{group_name}\""),
                "Collection name",
                "Rename",
                None,
            ),
        };

        let view = cx.entity();
        let input = TextInput::new("svg-name-modal-input", value)
            .placeholder(placeholder)
            .focus_handle(focus.clone())
            .on_change({
                let view = view.clone();
                move |next, _, cx| {
                    view.update(cx, |this, cx| {
                        if let Some(modal) = this.custom_svg.name_modal.as_mut() {
                            modal.value = next;
                            cx.notify();
                        }
                    });
                }
            })
            .on_submit({
                let view = view.clone();
                move |_, window, cx| {
                    view.update(cx, |this, cx| {
                        this.submit_svg_name_modal(window, cx);
                    });
                }
            })
            .on_escape({
                let view = view.clone();
                move |window, cx| {
                    view.update(cx, |this, cx| {
                        this.close_svg_name_modal(window, cx);
                    });
                }
            })
            .theme(theme.clone())
            .density(density);

        let body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(UiText::new(subtitle).xs().muted().theme(theme.clone()))
            .child(input);

        let mut modal = Modal::new(title)
            .id("svg-name-modal")
            .icon(icon)
            .width(px(360.0))
            .theme(theme.clone())
            .density(density)
            .on_close({
                let view = view.clone();
                move |window, cx| {
                    view.update(cx, |this, cx| this.close_svg_name_modal(window, cx));
                }
            })
            .child(body);

        if let Some(group_name) = import_group {
            let import_btn = Button::new("Import .svg…")
                .id("svg-name-modal-import")
                .ghost()
                .icon("file-plus")
                .theme(theme.clone())
                .density(density)
                .on_click({
                    let view = view.clone();
                    move |window, cx| {
                        let group = group_name.clone();
                        view.update(cx, |this, cx| {
                            this.custom_svg.name_modal = None;
                            this.prompt_import_svg_to_collection(group, window, cx);
                            cx.notify();
                        });
                    }
                });
            modal = modal.action(import_btn);
        }

        let cancel_btn = Button::new("Cancel")
            .id("svg-name-modal-cancel")
            .theme(theme.clone())
            .density(density)
            .on_click({
                let view = view.clone();
                move |window, cx| {
                    view.update(cx, |this, cx| this.close_svg_name_modal(window, cx));
                }
            });

        let confirm_btn = Button::new(confirm_label)
            .id("svg-name-modal-confirm")
            .primary()
            .theme(theme.clone())
            .density(density)
            .on_click({
                let view = view.clone();
                move |window, cx| {
                    view.update(cx, |this, cx| this.submit_svg_name_modal(window, cx));
                }
            });

        modal = modal.action(cancel_btn).action(confirm_btn);

        Some(
            ModalBackdrop::new("svg-name-modal-backdrop")
                .on_dismiss(move |window, cx| {
                    view.update(cx, |this, cx| this.close_svg_name_modal(window, cx));
                })
                .theme(theme.clone())
                .child(modal)
                .into_any_element(),
        )
    }

    pub(super) fn open_svg_library_context_menu(
        &mut self,
        position: gpui::Point<gpui::Pixels>,
        target: SvgLibraryMenuTarget,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        self.nodes.param_context_menu = None;
        self.styles.preset_context_menu = None;
        self.custom_svg.menu_open = false;
        self.custom_png.menu_open = false;
        self.custom_svg.context_menu = Some(SvgLibraryContextMenu {
            position,
            target,
            submenu: None,
        });
        cx.notify();
    }

    pub(super) fn svg_library_context_menu(
        &mut self,
        menu: &SvgLibraryContextMenu,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let items = match &menu.target {
            SvgLibraryMenuTarget::Item {
                group_name, ..
            } => {
                let mut move_rows: Vec<ContextMenuItem> = self
                    .custom_svg
                    .library
                    .collection_names()
                    .into_iter()
                    .filter(|name| name != group_name)
                    .map(|name| {
                        ContextMenuItem::action(format!("move_to:{name}"), name)
                            .with_icon("folder")
                    })
                    .collect();
                if move_rows.is_empty() {
                    move_rows.push(ContextMenuItem::hint("No other collections"));
                }
                vec![
                    ContextMenuItem::action("rename_item", "Rename…").with_icon("pencil"),
                    ContextMenuItem::action("move_item", "Move to Collection")
                        .with_icon("folder")
                        .with_submenu(move_rows),
                    ContextMenuItem::action("duplicate_item", "Duplicate").with_icon("copy"),
                    ContextMenuItem::action("reveal_item", "Reveal in Folder")
                        .with_icon("folder-open"),
                    ContextMenuItem::Separator,
                    ContextMenuItem::action("delete_item", "Delete")
                        .with_icon("trash")
                        .danger(true),
                ]
            }
            SvgLibraryMenuTarget::Collection { group_name } => {
                let mut rows = vec![
                    ContextMenuItem::action("add_svg", "Add SVG…").with_icon("plus"),
                    ContextMenuItem::action("import_svg", "Import .svg File…")
                        .with_icon("file-plus"),
                    ContextMenuItem::action("open_folder", "Open Folder").with_icon("folder-open"),
                ];
                if group_name != CUSTOM_SVG_UNCATEGORIZED {
                    rows.push(ContextMenuItem::Separator);
                    rows.push(
                        ContextMenuItem::action("rename_collection", "Rename…")
                            .with_icon("pencil"),
                    );
                    rows.push(
                        ContextMenuItem::action("delete_collection", "Delete Collection")
                            .with_icon("trash")
                            .danger(true),
                    );
                }
                rows
            }
        };

        let menu_width = px(196.0);
        let separators = items
            .iter()
            .filter(|i| matches!(i, ContextMenuItem::Separator))
            .count();
        let rows = items.len() - separators;
        let gap_count = (rows + separators).saturating_sub(1) as f32;
        let height = rows as f32 * density.sizes().list_row
            + separators as f32
            + gap_count * theme.frame.gap(gpui_duckx::FrameTier::Medium)
            + 2.0 * (theme.frame.medium.padding + 1.0);
        let screen = self.session.context().viewport().screen_size();
        let x = menu
            .position
            .x
            .as_f32()
            .min(screen.x - menu_width.as_f32())
            .max(0.0);
        let y = menu.position.y.as_f32().min(screen.y - height).max(0.0);
        let submenu_on_left = x + menu_width.as_f32() + 196.0 > screen.x;
        let target = menu.target.clone();
        let view = cx.entity();

        deferred(
            div().absolute().left(px(x)).top(px(y)).child(
                ContextMenu::new(items)
                    .width(menu_width)
                    .submenu_width(px(196.0))
                    .submenu_on_left(submenu_on_left)
                    .open_submenu(menu.submenu.clone())
                    .on_submenu_change({
                        let view = view.clone();
                        move |submenu, _, cx| {
                            view.update(cx, |this, cx| {
                                if let Some(menu) = this.custom_svg.context_menu.as_mut() {
                                    menu.submenu = submenu;
                                    cx.notify();
                                }
                            });
                        }
                    })
                    .on_select({
                        let view = view.clone();
                        move |id, window, cx| {
                            let action = id.to_string();
                            let target = target.clone();
                            view.update(cx, |this, cx| {
                                this.on_svg_library_menu_select(&action, target, window, cx);
                            });
                        }
                    })
                    .on_dismiss(move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.custom_svg.context_menu = None;
                            cx.notify();
                        });
                    })
                    .theme(theme.clone())
                    .density(density),
            ),
        )
        .with_priority(5)
    }

    fn on_svg_library_menu_select(
        &mut self,
        action: &str,
        target: SvgLibraryMenuTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.custom_svg.context_menu = None;
        match target {
            SvgLibraryMenuTarget::Item {
                rel_path,
                display_name,
                ..
            } => {
                if action == "rename_item" {
                    self.open_svg_name_modal(
                        SvgNameModalKind::RenameItem { rel_path },
                        display_name,
                        cx,
                    );
                } else if let Some(dest) = action.strip_prefix("move_to:") {
                    match self.custom_svg.library.move_svg(&rel_path, dest) {
                        Ok(new_rel) => {
                            if let Some(placing) = self.custom_svg.placing.as_mut()
                                && placing.rel_path == rel_path
                            {
                                placing.rel_path = new_rel;
                            }
                            self.show_toast(
                                SnackbarKind::Success,
                                format!("Moved to {dest}"),
                                cx,
                            );
                        }
                        Err(err) => self.show_toast(SnackbarKind::Error, err, cx),
                    }
                    cx.notify();
                } else if action == "duplicate_item" {
                    match self.custom_svg.library.duplicate_svg(&rel_path) {
                        Ok(dup) => {
                            self.show_toast(
                                SnackbarKind::Success,
                                format!("Duplicated as \"{}\"", dup.display_name),
                                cx,
                            );
                        }
                        Err(err) => self.show_toast(SnackbarKind::Error, err, cx),
                    }
                    cx.notify();
                } else if action == "reveal_item" {
                    if let Some(item) = self.custom_svg.library.item(&rel_path) {
                        cx.reveal_path(&item.abs_path);
                    }
                    cx.notify();
                } else if action == "delete_item" {
                    self.confirm_delete_svg(rel_path, display_name, window, cx);
                }
            }
            SvgLibraryMenuTarget::Collection { group_name } => match action {
                "add_svg" => {
                    self.on_svg_collection_add_click(&group_name, window, cx);
                }
                "import_svg" => {
                    self.prompt_import_svg_to_collection(group_name, window, cx);
                }
                "open_folder" => {
                    let dir = self.custom_svg.library.collection_dir(&group_name);
                    match open_folder_in_file_manager(&dir) {
                        Ok(()) => self.show_toast(
                            SnackbarKind::Info,
                            format!("Opened {}", dir.display()),
                            cx,
                        ),
                        Err(err) => self.show_toast(SnackbarKind::Error, err, cx),
                    }
                }
                "rename_collection" => {
                    let leaf = group_name
                        .rsplit_once('/')
                        .map(|(_, l)| l)
                        .unwrap_or(group_name.as_str())
                        .to_string();
                    self.open_svg_name_modal(
                        SvgNameModalKind::RenameCollection { group_name },
                        leaf,
                        cx,
                    );
                }
                "delete_collection" => {
                    self.confirm_delete_collection(group_name, window, cx);
                }
                _ => {}
            },
        }
    }

    fn confirm_delete_svg(
        &mut self,
        rel_path: String,
        display_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rx = self.show_dialog(
            DialogSpec::new("Delete SVG?")
                .message(format!(
                    "Delete \"{display_name}.svg\" from your custom SVG library? This cannot be undone."
                ))
                .level(DialogLevel::Warning)
                .button(DialogButton::new("Cancel", DialogButtonRole::Cancel))
                .button(DialogButton::destructive("Delete"))
                .default_button(0)
                .cancel_button(0),
            window,
            cx,
        );
        cx.spawn(async move |this, cx| {
            let Ok(choice) = rx.await else {
                return;
            };
            if choice != 1 {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                match this.custom_svg.library.delete_svg(&rel_path) {
                    Ok(()) => {
                        if this
                            .custom_svg
                            .placing
                            .as_ref()
                            .is_some_and(|p| p.rel_path == rel_path)
                        {
                            this.custom_svg.placing = None;
                        }
                        this.show_toast(
                            SnackbarKind::Info,
                            format!("Deleted \"{display_name}.svg\""),
                            cx,
                        );
                    }
                    Err(err) => this.show_toast(SnackbarKind::Error, err, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn confirm_delete_collection(
        &mut self,
        group_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = self
            .custom_svg
            .library
            .groups()
            .iter()
            .find(|g| g.name == group_name)
            .map(|g| g.items.len())
            .unwrap_or(0);
        let msg = if count > 0 {
            format!(
                "Delete collection \"{group_name}\" and its {count} SVG file(s)? This cannot be undone."
            )
        } else {
            format!("Delete empty collection \"{group_name}\"?")
        };
        let rx = self.show_dialog(
            DialogSpec::new("Delete Collection?")
                .message(msg)
                .level(DialogLevel::Warning)
                .button(DialogButton::new("Cancel", DialogButtonRole::Cancel))
                .button(DialogButton::destructive("Delete"))
                .default_button(0)
                .cancel_button(0),
            window,
            cx,
        );
        cx.spawn(async move |this, cx| {
            let Ok(choice) = rx.await else {
                return;
            };
            if choice != 1 {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                match this.custom_svg.library.delete_collection(&group_name) {
                    Ok(()) => {
                        let prefix = format!("{group_name}/");
                        if this
                            .custom_svg
                            .placing
                            .as_ref()
                            .is_some_and(|p| p.rel_path.starts_with(&prefix))
                        {
                            this.custom_svg.placing = None;
                        }
                        this.show_toast(
                            SnackbarKind::Info,
                            format!("Deleted collection \"{group_name}\""),
                            cx,
                        );
                    }
                    Err(err) => this.show_toast(SnackbarKind::Error, err, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Exports the given canvas object IDs to a user-chosen `.svg` file.
    pub(crate) fn save_selection_as_svg(
        &mut self,
        ids: Vec<ObjectId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ids.is_empty() {
            return;
        }
        let out = match export_document_objects_to_svg(self.session.document(), &ids, 0.0, None) {
            Ok(out) => out,
            Err(err) => {
                self.show_toast(SnackbarKind::Error, err, cx);
                return;
            }
        };
        let base_name = if ids.len() == 1 {
            self.session
                .document()
                .object(ids[0])
                .map(|o| o.name())
                .unwrap_or("shape")
        } else {
            "shapes"
        };
        let suggested = default_save_file_name_with_ext(base_name, "svg");
        let start_dir = self
            .doc_io
            .path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let svg_bytes = out.svg.into_bytes();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(rx) = cx.update(|_, cx| cx.prompt_for_new_path(&start_dir, Some(&suggested)))
            else {
                return;
            };
            let mut chosen = match picker_outcome(rx.await) {
                PickerOutcome::Picked(path) => path,
                PickerOutcome::Cancelled => return,
                PickerOutcome::Failed(message) => {
                    let _ = this.update(cx, |this, cx| this.report_picker_error(message, cx));
                    return;
                }
            };
            if chosen.extension().is_none() {
                chosen.set_extension("svg");
            }
            let _ = this.update(cx, |this, cx| {
                match write_replacing(&chosen, &svg_bytes) {
                    Ok(()) => this.show_toast(
                        SnackbarKind::Success,
                        format!("Saved {}", chosen.display()),
                        cx,
                    ),
                    Err(err) => this.show_toast(
                        SnackbarKind::Error,
                        format!("Could not save SVG: {err}"),
                        cx,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
