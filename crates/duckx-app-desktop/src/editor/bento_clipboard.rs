//! Canvas clipboard (copy/cut/paste/duplicate), image clipboard, and Bento arrange.

use super::*;

/// Tabler icon for every Copy Image control. The object bar and the context menu
/// both call [`Editor::copy_image_to_system_clipboard`], so they share this icon.
pub(crate) const COPY_IMAGE_ICON: &str = "copy";

enum PastePlacement {
    /// Center the paste around a world anchor, or the cursor / viewport pan when `None`.
    At(Option<Vec2>),
    /// Keep Duckx clipboard objects at their original world positions.
    InPlace,
}

impl Editor {
    pub(super) fn prompt_image(
        &mut self,
        world: Vec2,
        keep_tool: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let rx = cx.update(|cx| {
                cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: true,
                    prompt: Some("Place images".into()),
                })
            });
            let paths = match picker_outcome(rx.await) {
                PickerOutcome::Picked(paths) => paths,
                PickerOutcome::Cancelled => return,
                PickerOutcome::Failed(message) => {
                    let _ = this.update(cx, |this, cx| this.report_picker_error(message, cx));
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.place_image_files(world, &paths, keep_tool, cx)
            });
        })
        .detach();
    }

    pub(super) fn can_dispatch_canvas_clipboard(&self) -> bool {
        self.inline_edit.target.is_none()
            && self.doc_io.file_op.is_none()
            && !self.chrome.settings_open
            && !self.chrome.new_doc_modal_open
            && !self.chrome.open_doc_modal_open
            && !self.custom_svg.is_modal_open()
            && !self.frame_sync.has_pending_append()
            && self.copy_files.modal.is_none()
            && !self.crop.is_open()
            && self.session.active_modal().is_none()
            && self.session.context().mode() != EditorMode::EditAscii
    }

    pub(super) fn resolve_paste_anchor(&mut self, token: &str, base_anchor: Vec2) -> Vec2 {
        if let Some((prev_token, prev_base, count)) = &self.last_paste
            && prev_token == token
            && (prev_base.x - base_anchor.x).hypot(prev_base.y - base_anchor.y) <= 2.0
        {
            let next_count = count + 1;
            let offset = next_count as f32 * 24.0;
            self.last_paste = Some((token.to_string(), base_anchor, next_count));
            Vec2::new(base_anchor.x + offset, base_anchor.y + offset)
        } else {
            self.last_paste = Some((token.to_string(), base_anchor, 0));
            base_anchor
        }
    }

    pub(crate) fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.can_dispatch_canvas_clipboard() {
            return false;
        }
        if self.session.context().mode() == EditorMode::EditPath {
            return self.copy_selected_path_points(cx);
        }
        // In Comic edit mode, Copy extracts the selected panel image so it can
        // be pasted back as a free Image (Ctrl+Shift+V keeps its world position).
        if self.copy_selected_comic_panel_image(cx) {
            return true;
        }
        match self
            .session
            .copy_selection_to_host(&mut GpuiClipboardHost(&mut *cx))
        {
            Ok(true) => {
                self.show_toast(SnackbarKind::Info, "Copied", cx);
                true
            }
            Ok(false) => {
                self.show_toast(SnackbarKind::Info, "Nothing to copy", cx);
                false
            }
            Err(err) => {
                log::warn!("Clipboard copy failed: {err}");
                self.show_toast(SnackbarKind::Error, "Failed to copy to clipboard", cx);
                false
            }
        }
    }

    pub(crate) fn copy_share_code(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.can_dispatch_canvas_clipboard() {
            return false;
        }
        let selected: Vec<_> = self.session.selection().iter().collect();
        match duckx_core::encode_nodes_share_code(
            self.session.document(),
            &selected,
            duckx_core::ShareEncodeOptions::default(),
        ) {
            Ok(out) => {
                let chars = out.code.len();
                cx.write_to_clipboard(ClipboardItem::new_string(out.code));
                let node_word = if out.node_count == 1 { "node" } else { "nodes" };
                let wire_word = if out.connection_count == 1 {
                    "wire"
                } else {
                    "wires"
                };
                let mut detail = format!(
                    "Copied share code ({} {node_word}, {} {wire_word} · {chars} chars)",
                    out.node_count, out.connection_count
                );
                if out.skipped_non_nodes > 0 {
                    detail.push_str(&format!(
                        " · skipped {} non-node",
                        out.skipped_non_nodes
                    ));
                }
                if out.stripped_local_paths > 0 {
                    detail.push_str(" · stripped local path");
                }
                self.show_toast(SnackbarKind::Info, detail, cx);
                true
            }
            Err(duckx_core::ShareError::NoNodes) => {
                self.show_toast(SnackbarKind::Info, "Select at least one node to share", cx);
                false
            }
            Err(err) => {
                log::warn!("Share code encode failed: {err}");
                self.show_toast(
                    SnackbarKind::Error,
                    format!("Failed to encode share code: {err}"),
                    cx,
                );
                false
            }
        }
    }

    pub(crate) fn cut_selection(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.can_dispatch_canvas_clipboard() {
            return false;
        }
        if self.session.context().mode() == EditorMode::EditPath {
            return self.cut_selected_path_points(cx);
        }
        match self
            .session
            .copy_selection_to_host(&mut GpuiClipboardHost(&mut *cx))
        {
            Ok(true) => {
                self.bento.popover_open = false;
                self.bento.session = None;
                let selected: Vec<_> = self.session.selection().iter().collect();
                let expanded = expand_frame_members(self.session.document(), &selected);
                let _ = self.session.exec(DeleteObjectIds { ids: expanded });
                self.show_toast(SnackbarKind::Info, "Cut", cx);
                true
            }
            Ok(false) => {
                self.show_toast(SnackbarKind::Info, "Nothing to cut", cx);
                false
            }
            Err(err) => {
                log::warn!("Clipboard cut failed: {err}");
                self.show_toast(SnackbarKind::Error, "Failed to cut to clipboard", cx);
                false
            }
        }
    }

    pub(crate) fn paste_at(
        &mut self,
        anchor_world: Option<Vec2>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.paste_with_placement(PastePlacement::At(anchor_world), window, cx)
    }

    /// Paste clipboard objects at their original world positions (`Ctrl/Cmd+Shift+V`).
    pub(crate) fn paste_in_place(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.paste_with_placement(PastePlacement::InPlace, window, cx)
    }

    fn paste_with_placement(
        &mut self,
        placement: PastePlacement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_dispatch_canvas_clipboard() {
            return false;
        }
        if self.session.context().mode() == EditorMode::EditPath {
            return self.paste_into_active_path(placement, window, cx);
        }
        let viewport = self.session.context().viewport();
        let cursor_or_pan = self
            .last_cursor_screen
            .map(|screen| viewport.screen_to_world(screen))
            .unwrap_or_else(|| viewport.pan());

        match clipboard::read_clipboard_action(cx) {
            ClipboardPasteAction::Bundle { token, bundle } => {
                let anchor_center = match placement {
                    PastePlacement::InPlace => {
                        self.last_paste = None;
                        Vec2::new(
                            bundle.bounds_min.x + bundle.bounds_size.x * 0.5,
                            bundle.bounds_min.y + bundle.bounds_size.y * 0.5,
                        )
                    }
                    PastePlacement::At(anchor_world) => {
                        let base_anchor = anchor_world.unwrap_or(cursor_or_pan);
                        self.resolve_paste_anchor(&token, base_anchor)
                    }
                };
                let OpResult::Done(_) = self.session.exec(PasteObjects {
                    bundle,
                    anchor_center,
                }) else {
                    self.show_toast(SnackbarKind::Info, "Nothing to paste", cx);
                    return false;
                };
                self.bento.popover_open = false;
                self.bento.session = None;
                self.session.set_tool(ToolKind::Select);
                self.sync_copy_files_after_document_mutation();
                self.focus.focus(window, cx);
                cx.notify();
                true
            }
            ClipboardPasteAction::ExternalFiles(paths) => {
                // External files have no canvas origin; place at cursor / provided anchor.
                let base_anchor = match placement {
                    PastePlacement::At(Some(anchor)) => anchor,
                    PastePlacement::At(None) | PastePlacement::InPlace => cursor_or_pan,
                };
                self.place_files_at(base_anchor, &paths, false, false, Some(window), cx)
            }
            ClipboardPasteAction::ExternalImage {
                bytes,
                width,
                height,
                hash_token,
            } => {
                let base_anchor = match placement {
                    PastePlacement::At(Some(anchor)) => anchor,
                    PastePlacement::At(None) | PastePlacement::InPlace => cursor_or_pan,
                };
                let anchor = self.resolve_paste_anchor(&hash_token, base_anchor);
                let (w, h) = fit_edge(width, height, IMAGE_MAX);
                let translation = Vec2::new(anchor.x - w * 0.5, anchor.y - h * 0.5);
                let is_animated = duckx_core::is_animated_image_bytes(&bytes);
                let name = format!(
                    "{} {}",
                    if is_animated { "Animation" } else { "Image" },
                    self.session.document().object_count() + 1
                );
                let parent = self.session.isolated_group();
                let object = if is_animated {
                    NewObject::AnimatedImage {
                        width: w,
                        height: h,
                        bytes,
                    }
                } else {
                    NewObject::Image {
                        width: w,
                        height: h,
                        bytes,
                    }
                };
                if self
                    .session
                    .exec(AddObject {
                        name,
                        object,
                        transform: Transform2D {
                            translation,
                            ..Transform2D::IDENTITY
                        },
                        parent,
                    })
                    .is_done()
                {
                    self.bento.popover_open = false;
                    self.bento.session = None;
                    self.session.set_tool(ToolKind::Select);
                    self.focus.focus(window, cx);
                    cx.notify();
                    true
                } else {
                    false
                }
            }
            ClipboardPasteAction::ExternalText { text, hash_token } => {
                if let Some(graph) = duckx_core::try_decode_node_share_code(&text) {
                    let node_count = graph.nodes.len();
                    let base_anchor = match placement {
                        PastePlacement::At(Some(anchor)) => anchor,
                        PastePlacement::At(None) | PastePlacement::InPlace => cursor_or_pan,
                    };
                    let anchor_center = self.resolve_paste_anchor(&hash_token, base_anchor);
                    if self
                        .session
                        .exec(duckx_core::ImportSharedNodes {
                            graph,
                            anchor_center,
                        })
                        .is_done()
                    {
                        self.bento.popover_open = false;
                        self.bento.session = None;
                        self.session.set_tool(ToolKind::Select);
                        self.sync_copy_files_after_document_mutation();
                        self.focus.focus(window, cx);
                        let label = if node_count == 1 { "node" } else { "nodes" };
                        self.show_toast(
                            SnackbarKind::Info,
                            format!("Pasted {node_count} shared {label}"),
                            cx,
                        );
                        cx.notify();
                        return true;
                    }
                }
                let base_anchor = match placement {
                    PastePlacement::At(Some(anchor)) => anchor,
                    PastePlacement::At(None) | PastePlacement::InPlace => cursor_or_pan,
                };
                let anchor = self.resolve_paste_anchor(&hash_token, base_anchor);
                let mut text_obj = Text::new(text);
                self.styles.recent.apply_to_text(&mut text_obj);
                let max_chars = text_obj
                    .content
                    .lines()
                    .map(|l| l.chars().count())
                    .max()
                    .unwrap_or(12);
                let approx_w =
                    (max_chars as f32 * text_obj.font_size * 0.56 + text_obj.padding * 2.0 + 16.0)
                        .clamp(Text::DEFAULT_WIDTH, 480.0);
                text_obj.width = approx_w;
                text_obj.ensure_height_for_content();
                let translation = Vec2::new(
                    anchor.x - text_obj.width * 0.5,
                    anchor.y - text_obj.height * 0.5,
                );
                let name = format!("Text {}", self.session.document().object_count() + 1);
                let parent = self.session.isolated_group();
                if self
                    .session
                    .exec(AddObject {
                        name,
                        object: NewObject::Text(text_obj),
                        transform: Transform2D {
                            translation,
                            ..Transform2D::IDENTITY
                        },
                        parent,
                    })
                    .is_done()
                {
                    self.bento.popover_open = false;
                    self.bento.session = None;
                    self.session.set_tool(ToolKind::Select);
                    self.focus.focus(window, cx);
                    cx.notify();
                    true
                } else {
                    false
                }
            }
            ClipboardPasteAction::Empty => {
                self.show_toast(SnackbarKind::Info, "Nothing to paste", cx);
                false
            }
        }
    }

    fn copy_selected_path_points(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((_, path, transform)) = self.selected_path() else {
            self.show_toast(SnackbarKind::Info, "Nothing to copy", cx);
            return false;
        };
        let Some(bundle) = super::path_transform::build_path_points_clipboard_bundle(
            &path,
            transform,
            &self.path_edit.points,
        ) else {
            self.show_toast(SnackbarKind::Info, "Select at least 2 points to copy", cx);
            return false;
        };
        match clipboard::write_objects_to_clipboard(bundle, cx) {
            Ok(_) => {
                self.show_toast(SnackbarKind::Info, "Copied", cx);
                true
            }
            Err(err) => {
                log::warn!("Clipboard copy failed: {err}");
                self.show_toast(SnackbarKind::Error, "Failed to copy to clipboard", cx);
                false
            }
        }
    }

    fn cut_selected_path_points(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((_, path, transform)) = self.selected_path() else {
            self.show_toast(SnackbarKind::Info, "Nothing to cut", cx);
            return false;
        };
        let Some(bundle) = super::path_transform::build_path_points_clipboard_bundle(
            &path,
            transform,
            &self.path_edit.points,
        ) else {
            self.show_toast(SnackbarKind::Info, "Select at least 2 points to cut", cx);
            return false;
        };
        match clipboard::write_objects_to_clipboard(bundle, cx) {
            Ok(_) => {
                let _ = self.delete_path_point();
                self.show_toast(SnackbarKind::Info, "Cut", cx);
                cx.notify();
                true
            }
            Err(err) => {
                log::warn!("Clipboard cut failed: {err}");
                self.show_toast(SnackbarKind::Error, "Failed to cut to clipboard", cx);
                false
            }
        }
    }

    fn paste_into_active_path(
        &mut self,
        placement: PastePlacement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((id, _, _)) = self.selected_path() else {
            return false;
        };
        let viewport = self.session.context().viewport();
        let cursor_or_pan = self
            .last_cursor_screen
            .map(|screen| viewport.screen_to_world(screen))
            .unwrap_or_else(|| viewport.pan());

        let ClipboardPasteAction::Bundle { token, bundle } = clipboard::read_clipboard_action(cx)
        else {
            self.show_toast(SnackbarKind::Info, "Nothing to paste into path", cx);
            return false;
        };
        let Some((mut subpaths, aabb)) =
            super::path_transform::extract_world_subpaths_from_bundle(&bundle)
        else {
            self.show_toast(SnackbarKind::Info, "Nothing to paste into path", cx);
            return false;
        };
        let delta = match placement {
            PastePlacement::InPlace => {
                self.last_paste = None;
                Vec2::ZERO
            }
            PastePlacement::At(anchor_world) => {
                let base_anchor = anchor_world.unwrap_or(cursor_or_pan);
                let target_center = self.resolve_paste_anchor(&token, base_anchor);
                let src_center = Vec2::new(
                    (aabb.min.x + aabb.max.x) * 0.5,
                    (aabb.min.y + aabb.max.y) * 0.5,
                );
                Vec2::new(target_center.x - src_center.x, target_center.y - src_center.y)
            }
        };
        super::path_transform::translate_world_subpaths(&mut subpaths, delta);
        match self.session.exec(duckx_core::PastePathSubpaths {
            id,
            subpaths_world: subpaths,
        }) {
            OpResult::Done(new_anchors) => {
                self.path_edit.points = new_anchors
                    .iter()
                    .map(|a| PathPointRef {
                        contour: a.contour,
                        index: a.anchor,
                    })
                    .collect();
                if let Some(last) = new_anchors.last() {
                    self.path_edit.active_contour = last.contour;
                }
                self.path_edit.sync_key_point();
                self.path_edit.round = None;
                self.path_edit.round_open = false;
                self.path_edit.hover_insert = None;
                self.path_edit.hover_continue_cursor = None;
                self.path_edit.tool = PathEditTool::Select;
                self.focus.focus(window, cx);
                cx.notify();
                true
            }
            OpResult::Rejected(_) => {
                self.show_toast(SnackbarKind::Info, "Nothing to paste into path", cx);
                false
            }
        }
    }

    pub(crate) fn duplicate_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_dispatch_canvas_clipboard() {
            return;
        }
        if self.session.exec(DuplicateObjects).is_done() {
            self.bento.popover_open = false;
            self.bento.session = None;
            self.sync_copy_files_after_document_mutation();
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    /// Arms place-ghosts for all selected nodes. A click drops the copies,
    /// preserves internal wires, and reconnects external incoming wires.
    pub(crate) fn duplicate_selection_with_wires(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_dispatch_canvas_clipboard() {
            return;
        }
        let ids: Vec<ObjectId> = self
            .session
            .selection()
            .iter()
            .filter(|&id| {
                matches!(
                    self.session.document().object_payload(id),
                    Some(Payload::Node(_))
                )
            })
            .collect();
        if ids.is_empty() {
            return;
        }
        self.begin_wire_duplicate(ids, window, cx);
    }

    pub(crate) fn begin_wire_duplicate(
        &mut self,
        ids: Vec<ObjectId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut unique = Vec::with_capacity(ids.len());
        let mut seen = HashSet::with_capacity(ids.len());
        for id in ids {
            if matches!(
                self.session.document().object_payload(id),
                Some(Payload::Node(_))
            ) && seen.insert(id)
            {
                unique.push(id);
            }
        }
        if unique.is_empty() {
            return;
        }
        self.cancel_output_image_place();
        self.custom_svg.placing = None;
        self.custom_png.placing = None;
        self.palette_library.placing = None;
        self.emoji.placing = None;
        self.menu = None;
        self.bento.popover_open = false;
        self.bento.session = None;
        self.nodes.close_popovers();
        self.nodes.wire_duplicate = Some(unique);
        self.placement_cursor = self.last_cursor_screen;
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn wire_duplicate_world_offset(
        &self,
        sources: &[ObjectId],
        cursor_screen: Vec2,
    ) -> Option<Vec2> {
        let doc = self.session.document();
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut found = false;
        for &id in sources {
            let Some(object) = doc.object(id) else {
                continue;
            };
            let Some(Payload::Node(node)) = doc.object_payload(id) else {
                continue;
            };
            let t = object.transform().translation;
            min_x = min_x.min(t.x);
            min_y = min_y.min(t.y);
            max_x = max_x.max(t.x + node.width);
            max_y = max_y.max(t.y + node.height);
            found = true;
        }
        if !found {
            return None;
        }
        let union_center = Vec2::new((min_x + max_x) * 0.5, (min_y + max_y) * 0.5);
        let cursor_world = self.session.context().viewport().screen_to_world(cursor_screen);
        Some(Vec2::new(
            cursor_world.x - union_center.x,
            cursor_world.y - union_center.y,
        ))
    }

    pub(super) fn cancel_wire_duplicate(&mut self) -> bool {
        if self.nodes.wire_duplicate.take().is_none() {
            return false;
        }
        self.placement_cursor = None;
        true
    }

    pub(super) fn commit_wire_duplicate(
        &mut self,
        screen: Vec2,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sources) = self.nodes.wire_duplicate.take() else {
            return;
        };
        let Some(offset) = self.wire_duplicate_world_offset(&sources, screen) else {
            self.placement_cursor = None;
            cx.notify();
            return;
        };
        self.placement_cursor = None;
        if self
            .session
            .exec(DuplicateNodesWithWires { sources, offset })
            .is_done()
        {
            self.bento.popover_open = false;
            self.bento.session = None;
            self.sync_copy_files_after_document_mutation();
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn copy_image_to_system_clipboard(&mut self, id: ObjectId, cx: &mut Context<Self>) {
        let Some(Payload::Image(img)) = self.session.document().object_payload(id) else {
            return;
        };
        let Some(bytes) = self.session.document().asset_bytes(img.asset) else {
            self.show_toast(SnackbarKind::Error, "Image data missing", cx);
            return;
        };
        match clipboard::copy_image_bytes_to_system_clipboard(&bytes, cx) {
            Ok(()) => self.show_toast(SnackbarKind::Info, "Copied image to clipboard", cx),
            Err(err) => self.show_toast(SnackbarKind::Error, err, cx),
        }
    }

    pub(crate) fn selected_image_ids_for_bento(&self) -> Vec<ObjectId> {
        let mut entries: Vec<(ObjectId, f32, f32)> = self
            .session
            .selection()
            .iter()
            .filter_map(|id| {
                let Payload::Image(_) = self.session.document().object_payload(id)? else {
                    return None;
                };
                let aabb = self.session.document().world_aabb(id)?;
                Some((id, aabb.min.y, aabb.min.x))
            })
            .collect();
        entries.sort_by(|a, b| {
            a.1.partial_cmp(&b.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal))
        });
        entries.into_iter().map(|(id, _, _)| id).collect()
    }

    pub(crate) fn open_bento_arrange_popover(&mut self, cx: &mut Context<Self>) {
        if self.selected_image_ids_for_bento().len() < 2 {
            self.show_toast(
                SnackbarKind::Warning,
                "Select at least 2 images to arrange",
                cx,
            );
            return;
        }
        self.picker = None;
        self.stroke_dash_open = None;
        self.text_bar.close_popovers();
        self.styles.presets_open = false;
        self.styles.preset_context_menu = None;
        self.cancel_rectangle_from_bounds();
        self.bento.session = None;
        self.bento.popover_open = true;
        self.apply_bento_arrange(false, cx);
    }

    pub(crate) fn close_bento_arrange_popover(&mut self, cx: &mut Context<Self>) {
        if self.bento.popover_open || self.bento.session.is_some() {
            self.bento.popover_open = false;
            self.bento.session = None;
            cx.notify();
        }
    }

    pub(crate) fn bento_gap(&self) -> f32 {
        self.themes.bento_gap
    }

    pub(crate) fn bento_pattern(&self) -> BentoPattern {
        self.bento.pattern
    }

    pub(crate) fn set_bento_gap(&mut self, gap: f32, cx: &mut Context<Self>) {
        self.themes.set_bento_gap(gap);
        if self.bento.popover_open {
            self.apply_bento_arrange(true, cx);
        } else {
            cx.notify();
        }
    }

    pub(crate) fn set_bento_pattern(&mut self, pattern: BentoPattern, cx: &mut Context<Self>) {
        if self.bento.pattern == pattern && !self.bento.popover_open {
            return;
        }
        self.bento.pattern = pattern;
        if self.bento.popover_open {
            self.apply_bento_arrange(true, cx);
        } else {
            cx.notify();
        }
    }

    pub(crate) fn apply_bento_arrange(&mut self, coalesce: bool, cx: &mut Context<Self>) {
        let image_ids = self.selected_image_ids_for_bento();
        if image_ids.len() < 2 {
            return;
        }

        let (origin, items) = if let Some(session) = &self.bento.session {
            (session.origin, session.items.clone())
        } else {
            let mut min_x = f32::INFINITY;
            let mut min_y = f32::INFINITY;
            let mut items = Vec::with_capacity(image_ids.len());
            for id in &image_ids {
                let Some(object) = self.session.document().object(*id) else {
                    continue;
                };
                let Some(Payload::Image(img)) = self.session.document().object_payload(*id) else {
                    continue;
                };
                let Some(aabb) = self.session.document().world_aabb(*id) else {
                    continue;
                };
                min_x = min_x.min(aabb.min.x);
                min_y = min_y.min(aabb.min.y);
                let scale = object.transform().scale;
                let w = (img.width * scale.x).abs().max(1.0);
                let h = (img.height * scale.y).abs().max(1.0);
                items.push(BentoItem {
                    id: *id,
                    aspect: w / h,
                    area: w * h,
                });
            }
            if items.len() < 2 {
                return;
            }
            let origin = Vec2::new(min_x, min_y);
            self.bento.session = Some(BentoArrangeSession {
                origin,
                items: items.clone(),
            });
            (origin, items)
        };

        let placements =
            compute_bento_layout_with(&items, self.themes.bento_gap, self.bento.pattern);
        if placements.is_empty() {
            return;
        }

        let mut updates = Vec::with_capacity(placements.len());
        for placement in placements {
            let Some(object) = self.session.document().object(placement.id) else {
                continue;
            };
            let Some(Payload::Image(img)) = self.session.document().object_payload(placement.id)
            else {
                continue;
            };
            let target_origin =
                Vec2::new(origin.x + placement.origin.x, origin.y + placement.origin.y);
            let next_transform = bento_transform_for_box(
                Vec2::new(img.width, img.height),
                object.transform().scale,
                target_origin,
                placement.size,
            );
            updates.push((placement.id, next_transform));
        }

        if updates.is_empty() {
            return;
        }
        let _ = self.session.exec(ApplyTransforms { updates, coalesce });
        cx.notify();
    }

    pub(super) fn place_image_files(
        &mut self,
        world: Vec2,
        paths: &[PathBuf],
        keep_tool: bool,
        cx: &mut Context<Self>,
    ) {
        let _ = self.place_files_at(world, paths, false, keep_tool, None, cx);
    }
}
