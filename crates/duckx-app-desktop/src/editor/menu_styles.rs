//! Context menu, style presets/copy/paste, bookmarks, and toast notifications.

use super::nodes::{NodeParamContextMenu, NodeParamMenuTarget};
use super::*;

use duckx_core::{SocketDir, TextMeasurer};

impl Editor {
    pub(crate) fn document_reference_filename(&self) -> String {
        if let Some(path) = &self.doc_io.path {
            return crate::file_ops::file_display_name(path);
        }
        if let Some(path) = &self.doc_io.legacy_source_path {
            return crate::file_ops::file_display_name(path);
        }
        "Untitled.duckx".to_string()
    }

    pub(crate) fn object_reference_for(&self, id: ObjectId) -> Option<String> {
        duckx_core::format_object_reference(
            &self.document_reference_filename(),
            self.session.document(),
            id,
        )
    }

    pub(crate) fn copy_object_references(&mut self, ids: &[ObjectId], cx: &mut Context<Self>) {
        let wanted: HashSet<ObjectId> = ids.iter().copied().collect();
        if wanted.is_empty() {
            return;
        }
        let ordered: Vec<ObjectId> = self
            .session
            .document()
            .stack_order()
            .into_iter()
            .filter(|id| wanted.contains(id))
            .collect();
        let refs: Vec<String> = ordered
            .into_iter()
            .filter_map(|id| self.object_reference_for(id))
            .collect();
        if refs.is_empty() {
            return;
        }
        let text = refs.join("\n");
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        let message = if refs.len() == 1 {
            format!("Copied {}", refs[0])
        } else {
            format!("Copied {} references", refs.len())
        };
        self.show_toast(SnackbarKind::Success, message, cx);
    }

    fn prepare_open_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.polygon_pending.is_some() {
            self.apply_polygon_pending();
        }
        if self.session.active_modal().is_some() {
            self.menu = None;
            self.nodes.param_context_menu = None;
            cx.notify();
            return false;
        }
        if self.inline_edit.target.is_some() {
            self.finish_text_edit(window, cx);
        }
        if self.group_layers.rename_target.is_some() {
            self.commit_object_bar_rename(window, cx, false);
        }
        self.picker = None;
        self.stroke_dash_open = None;
        self.text_bar.close_popovers();
        self.styles.presets_open = false;
        self.styles.preset_context_menu = None;
        self.custom_svg.context_menu = None;
        self.bento.popover_open = false;
        self.bento.session = None;
        self.cancel_rectangle_from_bounds();
        self.scheduled.view_menu = None;
        self.scheduled.color_picker = None;
        self.nodes.param_context_menu = None;
        self.nodes.output_popover = None;
        self.nodes.model_info_popover = None;
        self.nodes.flow.cancel();
        true
    }

    /// Right-click keeps a selection that already holds the hit object, so a group stays a group.
    pub(super) fn open_menu(
        &mut self,
        pointer: CanvasPointer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.prepare_open_menu(window, cx) {
            return;
        }
        if self.session.context().mode() == EditorMode::EditPath
            && let Some((id, path, transform)) = self.selected_path()
        {
            let screen = Vec2::new(pointer.position.x.as_f32(), pointer.position.y.as_f32());
            let viewport = self.session.context().viewport();
            let outline = path_outline(viewport, transform, &path, path.size());
            let prefer = self.active_contour_for(&path);
            if let Some((contour, index)) =
                super::path_edit::hit_any_outline_anchor(&outline, prefer, screen, ANCHOR_HIT)
            {
                let hit_ref = PathPointRef { contour, index };
                if !self.path_edit.points.contains(&hit_ref) {
                    self.path_edit.active_contour = contour;
                    self.path_edit.points = vec![hit_ref];
                    self.path_edit.sync_key_point();
                }
            }
            self.menu = Some(OpenMenu {
                target: Some(id),
                at: pointer.position,
                submenu: None,
            });
            cx.notify();
            return;
        }
        let hit = pointer
            .hit
            .as_deref()
            .and_then(parse_object_key)
            .filter(|id| self.session.document().object(*id).is_some())
            .and_then(|id| {
                resolve_in_scope(self.session.document(), id, self.session.isolated_group())
            });
        if let Some(id) = hit
            && !self.session.selection().contains(id)
        {
            self.session.select_only(id);
        }
        self.menu = Some(OpenMenu {
            target: hit,
            at: pointer.position,
            submenu: None,
        });
        cx.notify();
    }

    pub(super) fn open_node_title_menu(
        &mut self,
        obj_id: ObjectId,
        stage_local: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.document().object(obj_id).is_none() {
            return;
        }
        if !self.prepare_open_menu(window, cx) {
            return;
        }
        if !self.session.selection().contains(obj_id) {
            self.session.select_only(obj_id);
        }
        self.menu = Some(OpenMenu {
            target: Some(obj_id),
            at: stage_local,
            submenu: None,
        });
        cx.notify();
    }

    pub(crate) fn fallback_path_fill(&self) -> Rgba {
        core_rgba(self.themes.theme.accent)
    }

    pub(crate) fn show_toast(
        &mut self,
        kind: SnackbarKind,
        message: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.chrome.toast_seq = self.chrome.toast_seq.wrapping_add(1);
        let id = self.chrome.toast_seq;
        self.chrome.toast = Some(EditorToast {
            id,
            kind,
            message: message.into(),
            exiting: false,
        });
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(2500))
                .await;
            let exit_dur = this
                .update(cx, |this, cx| {
                    if !this
                        .chrome
                        .toast
                        .as_ref()
                        .is_some_and(|toast| toast.id == id)
                    {
                        return None;
                    }
                    let dur = this.themes.theme.motion.fast_duration();
                    if cx.reduce_motion() || dur.is_zero() {
                        this.chrome.toast = None;
                        cx.notify();
                        return None;
                    }
                    if let Some(toast) = this.chrome.toast.as_mut() {
                        toast.exiting = true;
                    }
                    cx.notify();
                    Some(dur)
                })
                .ok()
                .flatten();
            if let Some(dur) = exit_dur {
                cx.background_executor().timer(dur).await;
                let _ = this.update(cx, |this, cx| {
                    if this
                        .chrome
                        .toast
                        .as_ref()
                        .is_some_and(|toast| toast.id == id)
                    {
                        this.chrome.toast = None;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// Selected ids when every selected object matches `pred`.
    ///
    /// `None` when the selection is empty or mixes in another payload kind.
    pub(crate) fn uniform_selected_ids(
        &self,
        pred: impl Fn(&Payload) -> bool,
    ) -> Option<Vec<ObjectId>> {
        let mut ids = Vec::new();
        for id in self.session.selection().iter() {
            let payload = self.session.document().object_payload(id)?;
            if !pred(&payload) {
                return None;
            }
            ids.push(id);
        }
        if ids.is_empty() { None } else { Some(ids) }
    }

    pub(crate) fn group_selection(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<ObjectId> = self.session.selection().iter().collect();
        let node_count = ids
            .iter()
            .filter(|&&id| {
                matches!(
                    self.session.document().object_payload(id),
                    Some(Payload::Node(_))
                )
            })
            .count();
        if node_count >= 2 {
            if self.session.exec(GroupNodes { ids }).is_done() {
                cx.notify();
            } else {
                self.show_toast(SnackbarKind::Info, "Couldn't group nodes", cx);
            }
            return;
        }
        if self.session.exec(GroupObjects { ids }).is_done() {
            cx.notify();
        } else {
            self.show_toast(SnackbarKind::Info, "Couldn't group selection", cx);
        }
    }

    pub(crate) fn ungroup_selection(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.session.selection().active().filter(|&id| {
            self.session.selection().len() == 1
                && (is_group(self.session.document(), id)
                    || is_node_group(self.session.document(), id))
        }) else {
            self.show_toast(SnackbarKind::Info, "Select one group to ungroup", cx);
            return;
        };
        if self.session.exec(UngroupObjects { id }).is_done() {
            cx.notify();
        } else {
            self.show_toast(SnackbarKind::Info, "Couldn't ungroup", cx);
        }
    }

    pub(crate) fn make_clipping_mask(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<ObjectId> = self.session.selection().iter().collect();
        if self.session.exec(MakeClippingMask { ids }).is_done() {
            cx.notify();
        } else {
            self.show_toast(
                SnackbarKind::Info,
                "Need a Path on top of content to clip",
                cx,
            );
        }
    }

    pub(crate) fn release_clipping_mask(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.session.selection().active().filter(|&id| {
            is_clip_group(self.session.document(), id) && self.session.selection().len() == 1
        }) else {
            self.show_toast(SnackbarKind::Info, "Select a Clip Group to release", cx);
            return;
        };
        if self.session.exec(ReleaseClippingMask { id }).is_done() {
            cx.notify();
        } else {
            self.show_toast(SnackbarKind::Info, "Couldn't release clipping mask", cx);
        }
    }

    fn group_menu_item(&self) -> Option<ContextMenuItem> {
        let ids: Vec<ObjectId> = self.session.selection().iter().collect();
        let document = self.session.document();
        if ids.len() == 1 && (is_group(document, ids[0]) || is_node_group(document, ids[0])) {
            return Some(
                ContextMenuItem::action("ungroup", "Ungroup")
                    .with_icon("layers-linked")
                    .with_shortcut("Ctrl+Shift+G"),
            );
        }
        let node_count = ids
            .iter()
            .filter(|&&id| matches!(document.object_payload(id), Some(Payload::Node(_))))
            .count();
        if node_count >= 2 {
            return Some(
                ContextMenuItem::action("group", "Node Group")
                    .with_icon("box")
                    .with_shortcut("Ctrl+G"),
            );
        }
        let can_group = ids.len() >= 2
            && ids.iter().all(|&id| {
                document.object(id).is_some()
                    && !matches!(document.object_payload(id), Some(Payload::Frame(_)))
            });
        if !can_group {
            return None;
        }
        Some(
            ContextMenuItem::action("group", "Group")
                .with_icon("layers-intersect")
                .with_shortcut("Ctrl+G"),
        )
    }

    fn clipping_mask_menu_item(&self) -> Option<ContextMenuItem> {
        let ids: Vec<ObjectId> = self.session.selection().iter().collect();
        let document = self.session.document();
        let can_release = ids.len() == 1 && is_clip_group(document, ids[0]);
        if can_release {
            return Some(
                ContextMenuItem::action("release_clipping_mask", "Release Clipping Mask")
                    .with_icon("mask-off"),
            );
        }
        let can_make = MakeClippingMask { ids: ids.clone() }.poll(document, self.session.context());
        if can_make {
            Some(
                ContextMenuItem::action("make_clipping_mask", "Make Clipping Mask")
                    .with_icon("mask"),
            )
        } else {
            None
        }
    }

    /// True when the selection holds at least one object and all share a payload kind.
    pub(crate) fn selection_is_one_kind(&self) -> bool {
        let mut kind = None;
        for id in self.session.selection().iter() {
            let Some(payload) = self.session.document().object_payload(id) else {
                return false;
            };
            let next = std::mem::discriminant(&payload);
            if let Some(prev) = kind {
                if prev != next {
                    return false;
                }
            } else {
                kind = Some(next);
            }
        }
        kind.is_some()
    }

    /// Writes a same-kind style batch as one undo step.
    pub(crate) fn commit_style_updates(
        &mut self,
        updates: Vec<(ObjectId, Payload)>,
        coalesce: bool,
        cx: &mut Context<Self>,
    ) {
        self.commit_style_updates_with(updates, Vec::new(), coalesce, cx);
    }

    pub(crate) fn commit_style_updates_with(
        &mut self,
        updates: Vec<(ObjectId, Payload)>,
        transforms: Vec<(ObjectId, Transform2D)>,
        coalesce: bool,
        cx: &mut Context<Self>,
    ) {
        if updates.is_empty() && transforms.is_empty() {
            return;
        }
        if self
            .session
            .exec(ApplyPayloads {
                updates,
                transforms,
                coalesce,
            })
            .is_done()
        {
            if let Some(active) = self.session.selection().active() {
                self.checkpoint_recent_style(active);
            }
            cx.notify();
        }
    }

    pub(crate) fn checkpoint_recent_style(&mut self, id: ObjectId) {
        let Some(payload) = self.session.document().object_payload(id) else {
            return;
        };
        let before = self.styles.recent.clone();
        self.styles
            .recent
            .capture_from_payload(&payload, self.fallback_path_fill());
        if self.styles.recent != before {
            style_store::save_recent_styles(&self.styles.recent);
        }
    }

    pub(crate) fn save_style_preset_from_selected(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let preset_payload = if let Some(id) = self.session.selection().active()
            && let Some(payload) = self.session.document().object_payload(id)
        {
            let Some(preset_payload) =
                capture_preset_from_payload(&payload, self.fallback_path_fill())
            else {
                self.show_toast(
                    SnackbarKind::Warning,
                    "This object type does not support style presets",
                    cx,
                );
                return None;
            };
            preset_payload
        } else if self.session.context().tool() == ToolKind::Draw {
            StylePresetPayload::DrawLine(self.styles.recent.draw_line.clone())
        } else if self.session.context().tool() == ToolKind::Flow {
            let f = &self.styles.recent.flow;
            if f.arrow_start || f.arrow_end {
                StylePresetPayload::Arrow(duckx_core::RecentArrowStyle {
                    stroke: f.stroke,
                    stroke_width: f.stroke_width,
                    arrow_start: f.arrow_start,
                    arrow_end: f.arrow_end,
                    arrow_size_ratio: f.arrow_size_ratio,
                    stroke_dashed: f.stroke_dashed,
                    stroke_dash_length: f.stroke_dash_length,
                    stroke_dash_gap: f.stroke_dash_gap,
                })
            } else {
                StylePresetPayload::DrawLine(RecentDrawLineStyle {
                    stroke: f.stroke,
                    stroke_width: f.stroke_width,
                    stroke_dashed: f.stroke_dashed,
                    stroke_dash_length: f.stroke_dash_length,
                    stroke_dash_gap: f.stroke_dash_gap,
                })
            }
        } else {
            self.show_toast(
                SnackbarKind::Warning,
                "Select an object to save its style",
                cx,
            );
            return None;
        };
        let new_id = self.styles.presets.add(preset_payload);
        style_store::save_style_presets(&self.styles.presets);
        self.show_toast(SnackbarKind::Info, "Style saved to palette", cx);
        Some(new_id)
    }

    pub(crate) fn apply_style_preset_to_selected(
        &mut self,
        preset_id: &str,
        cx: &mut Context<Self>,
    ) -> usize {
        let Some(preset) = self.styles.presets.find(preset_id).cloned() else {
            return 0;
        };
        let mut updates = Vec::new();
        for id in self.session.selection().iter() {
            let Some(mut payload) = self.session.document().object_payload(id) else {
                continue;
            };
            if apply_preset_to_payload(&mut payload, &preset.payload) {
                updates.push((id, payload));
            }
        }
        if updates.is_empty() && self.session.context().tool() == ToolKind::Draw {
            let applied = match &preset.payload {
                StylePresetPayload::DrawLine(d) => {
                    self.styles.recent.draw_line = d.clone();
                    true
                }
                StylePresetPayload::Arrow(a) => {
                    self.styles.recent.draw_line = RecentDrawLineStyle {
                        stroke: a.stroke,
                        stroke_width: a.stroke_width,
                        stroke_dashed: a.stroke_dashed,
                        stroke_dash_length: a.stroke_dash_length,
                        stroke_dash_gap: a.stroke_dash_gap,
                    };
                    true
                }
                _ => false,
            };
            if applied {
                style_store::save_recent_styles(&self.styles.recent);
                cx.notify();
                return 1;
            }
            return 0;
        }
        if updates.is_empty() && self.session.context().tool() == ToolKind::Flow {
            let applied = match &preset.payload {
                StylePresetPayload::DrawLine(d) => {
                    self.styles.recent.flow = RecentFlowStyle {
                        stroke: d.stroke,
                        stroke_width: d.stroke_width,
                        arrow_start: false,
                        arrow_end: false,
                        arrow_size_ratio: self.styles.recent.flow.arrow_size_ratio,
                        stroke_dashed: d.stroke_dashed,
                        stroke_dash_length: d.stroke_dash_length,
                        stroke_dash_gap: d.stroke_dash_gap,
                    };
                    true
                }
                StylePresetPayload::Arrow(a) => {
                    self.styles.recent.flow = RecentFlowStyle {
                        stroke: a.stroke,
                        stroke_width: a.stroke_width,
                        arrow_start: a.arrow_start,
                        arrow_end: a.arrow_end,
                        arrow_size_ratio: a.arrow_size_ratio,
                        stroke_dashed: a.stroke_dashed,
                        stroke_dash_length: a.stroke_dash_length,
                        stroke_dash_gap: a.stroke_dash_gap,
                    };
                    true
                }
                _ => false,
            };
            if applied {
                style_store::save_recent_styles(&self.styles.recent);
                cx.notify();
                return 1;
            }
            return 0;
        }
        let OpResult::Done(count) = self.session.exec(ApplyPayloads {
            updates,
            transforms: Vec::new(),
            coalesce: false,
        }) else {
            return 0;
        };
        if count > 0 {
            if let Some(active) = self.session.selection().active() {
                self.checkpoint_recent_style(active);
            }
            cx.notify();
        }
        count
    }

    pub(crate) fn delete_style_preset(&mut self, preset_id: &str, cx: &mut Context<Self>) {
        if self.styles.presets.remove(preset_id) {
            style_store::save_style_presets(&self.styles.presets);
        }
        self.styles.preset_context_menu = None;
        cx.notify();
    }

    pub(crate) fn copy_style_from_selected(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.session.selection().active() else {
            self.show_toast(SnackbarKind::Info, "Nothing to copy", cx);
            return false;
        };
        let Some(payload) = self.session.document().object_payload(id) else {
            self.show_toast(SnackbarKind::Info, "Nothing to copy", cx);
            return false;
        };
        let Some(clipboard) = copy_style_from(&payload, self.fallback_path_fill()) else {
            self.show_toast(SnackbarKind::Info, "Nothing to copy", cx);
            return false;
        };
        clipboard::write_style_clipboard(clipboard.clone(), cx);
        self.styles.clipboard = Some(clipboard);
        self.show_toast(SnackbarKind::Info, "Style copied", cx);
        true
    }

    pub(crate) fn paste_style_to_selected(&mut self, cx: &mut Context<Self>) -> usize {
        let Some(clipboard) = self
            .styles
            .clipboard
            .clone()
            .or_else(|| clipboard::read_style_clipboard(cx))
        else {
            self.show_toast(SnackbarKind::Info, "Nothing to paste", cx);
            return 0;
        };
        self.styles.clipboard = Some(clipboard.clone());
        let source = clipboard.source();
        let mut updates = Vec::new();
        for id in self.session.selection().iter() {
            let Some(mut payload) = self.session.document().object_payload(id) else {
                continue;
            };
            if apply_style_from_payload(&mut payload, source) {
                updates.push((id, payload));
            }
        }
        let OpResult::Done(count) = self.session.exec(ApplyPayloads {
            updates,
            transforms: Vec::new(),
            coalesce: false,
        }) else {
            self.show_toast(SnackbarKind::Info, "Nothing to paste", cx);
            return 0;
        };
        if count > 0 {
            if let Some(active) = self.session.selection().active() {
                self.checkpoint_recent_style(active);
            }
            self.show_toast(
                SnackbarKind::Info,
                format!("Style pasted to {count} object(s)"),
                cx,
            );
            cx.notify();
        } else {
            self.show_toast(SnackbarKind::Info, "Nothing to paste", cx);
        }
        count
    }

    pub(super) fn select_objects_sharing_style_with(&mut self, target: ObjectId) {
        let mut ids =
            objects_sharing_style(self.session.document(), target, self.fallback_path_fill());
        ids.push(target);
        self.session.select_set(ids);
    }

    pub(super) fn focus_object_in_viewport(
        &mut self,
        id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(aabb) = self.session.document().world_aabb(id) {
            let center = Vec2::new(
                (aabb.min.x + aabb.max.x) * 0.5,
                (aabb.min.y + aabb.max.y) * 0.5,
            );
            self.animate_camera_to(Some(center), None, cx);
        }
        self.session.select_only(id);
        self.set_tool("select", window, cx);
    }

    pub(super) fn next_bookmark_label(&self) -> String {
        let existing: Vec<String> = self
            .session
            .document()
            .iter_objects()
            .filter_map(|(_, object)| {
                let Payload::Bookmark(bm) = self.session.document().payload(object.payload())?
                else {
                    return None;
                };
                Some(bm.label.to_string())
            })
            .collect();
        let mut n = 1usize;
        loop {
            let candidate = format!("Bookmark {n}");
            if !existing.iter().any(|label| label == &candidate) {
                return candidate;
            }
            n += 1;
        }
    }

    pub(super) fn add_bookmark_at(
        &mut self,
        world: Vec2,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = self.next_bookmark_label();
        let mut bookmark = Bookmark::new(
            label.clone(),
            core_rgba(self.themes.theme.accent),
            Bookmark::DEFAULT_TEXT_COLOR,
        );
        bookmark.measure_and_apply_width(&mut GpuiTextMeasurer(window));
        let OpResult::Done(id) = self.session.exec(AddObject {
            name: label,
            object: NewObject::Bookmark(bookmark),
            transform: Transform2D {
                translation: world,
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            return;
        };
        self.session.select_only(id);
        cx.notify();
    }

    pub(super) fn bookmark_entries(&self) -> Vec<BookmarkEntry> {
        self.session
            .document()
            .iter_objects()
            .filter_map(|(id, object)| {
                let Payload::Bookmark(bm) =
                    self.session.document().payload_ref(object.payload())?
                else {
                    return None;
                };
                let label = bm.label.trim();
                let label = if label.is_empty() {
                    let name = object.name().trim();
                    if name.is_empty() { "Bookmark" } else { name }
                } else {
                    label
                };
                Some(BookmarkEntry::new(object_key(id), label))
            })
            .collect()
    }

    pub(super) fn jump_to_bookmark(
        &mut self,
        id_key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = parse_object_key(id_key) else {
            return;
        };
        self.focus_object_in_viewport(id, window, cx);
    }

    pub(super) fn exec_menu_op(
        &mut self,
        op: impl OneShot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.inline_edit.target.is_some() {
            self.finish_text_edit(window, cx);
        }
        if self.group_layers.rename_target.is_some() {
            self.commit_object_bar_rename(window, cx, false);
        }
        let _ = self.session.exec(op);
        self.menu = None;
        cx.notify();
    }

    /// Shrinks a text box to its shaped hard lines. One undo step.
    fn fit_text_bounds(&mut self, id: ObjectId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Payload::Text(mut text)) = self.session.document().object_payload(id) else {
            cx.notify();
            return;
        };
        let sample = if text.content.is_empty() {
            "Text".to_string()
        } else {
            text.content.to_string()
        };
        let runs = if text.content.is_empty() {
            Vec::new()
        } else {
            text.resolved_runs()
        };
        let measured = GpuiTextMeasurer(window).measure_text_max_line_width(
            text.font_size,
            text.font_family.as_deref(),
            text.weight,
            text.italic,
            text.letter_spacing,
            text.kerning,
            &sample,
            &runs,
        );
        let before_width = text.width;
        let before_height = text.height;
        text.fit_bounds(measured);
        if (text.width - before_width).abs() < 0.01 && (text.height - before_height).abs() < 0.01 {
            cx.notify();
            return;
        }
        let _ = self.session.exec(ApplyPayloads {
            updates: vec![(id, Payload::Text(text))],
            transforms: Vec::new(),
            coalesce: false,
        });
        cx.notify();
    }

    pub(super) fn on_menu_select(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(exporter_id) = id.strip_prefix("plugin_export:") {
            self.menu = None;
            if let Some(exp) = self
                .ai
                .plugin_exporters
                .iter()
                .find(|e| e.id == exporter_id)
                .cloned()
            {
                let ext = exp
                    .extensions
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "out".to_string());
                let start_dir = self
                    .doc_io
                    .path
                    .as_deref()
                    .and_then(Path::parent)
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from("."));
                let suggested = format!("export.{ext}");
                let exp_clone = exp.clone();
                cx.spawn_in(window, async move |this, cx| {
                    let Ok(rx) = cx.update(|_, cx| cx.prompt_for_new_path(&start_dir, Some(&suggested))) else {
                        return;
                    };
                    let mut chosen = match picker_outcome(rx.await) {
                        PickerOutcome::Picked(p) => p,
                        PickerOutcome::Cancelled => return,
                        PickerOutcome::Failed(m) => {
                            let _ = this.update(cx, |this, cx| this.report_picker_error(m, cx));
                            return;
                        }
                    };
                    if chosen.extension().is_none() {
                        chosen.set_extension(&ext);
                    }
                    let _ = this.update(cx, |this, cx| {
                        this.start_plugin_export(chosen, exp_clone, None, cx);
                    });
                })
                .detach();
            }
            return;
        }
        if let Some(ui_menu_id) = id.strip_prefix("plugin_ui_menu:") {
            self.menu = None;
            let selected_keys: Vec<String> = self
                .session
                .selection()
                .iter()
                .filter_map(|oid| {
                    self.session
                        .document()
                        .object(oid)
                        .map(|o| o.key().to_string())
                })
                .collect();
            self.dispatch_plugin_ui_event(
                ui_menu_id,
                serde_json::json!({ "action_id": ui_menu_id, "target_keys": selected_keys }),
                Some(window),
                cx,
            );
            return;
        }
        if let Some(panel_id) = id.strip_prefix("plugin_panel_toggle:") {
            self.menu = None;
            self.toggle_plugin_panel(panel_id, cx);
            return;
        }
        if let Some(script_id) = id.strip_prefix("plugin_script:") {
            self.menu = None;
            self.run_plugin_script(script_id, serde_json::json!({}), window, cx);
            return;
        }
        if let Some(tool_id) = id.strip_prefix("plugin_tool:") {
            if let Some(target) = self.menu.take().and_then(|m| m.target) {
                self.start_plugin_tool(target, tool_id, window, cx);
            } else {
                cx.notify();
            }
            return;
        }
        if let Some(match_key) = id.strip_prefix("same_style_focus:") {
            self.menu = None;
            if let Some(match_id) = parse_object_key(match_key) {
                self.focus_object_in_viewport(match_id, window, cx);
            } else {
                cx.notify();
            }
            return;
        }
        if let Some(format) = duckx_render::RasterFormat::from_menu_id(id) {
            self.menu = None;
            self.rasterize_selection(format, window, cx);
            return;
        }
        if let Some(op) = super::path_edit::pathfinder_op(id) {
            self.menu = None;
            self.apply_pathfinder(op, cx);
            return;
        }
        if id == "pathfinder_outline_stroke" {
            self.menu = None;
            self.apply_outline_stroke(cx);
            return;
        }
        match id {
            "path_continue" => {
                self.menu = None;
                let _ = self.begin_continue_from_selected_endpoint(window, cx);
                return;
            }
            "path_merge_points" => {
                self.menu = None;
                let _ = self.merge_selected_path_points(cx);
                return;
            }
            "path_corner_points" => {
                self.menu = None;
                self.path_edit.last_reshape_tool = PathReshapeTool::Corner;
                self.reshape_points(cx, false);
                return;
            }
            "path_curve_points" => {
                self.menu = None;
                self.path_edit.last_reshape_tool = PathReshapeTool::Curve;
                self.reshape_points(cx, true);
                return;
            }
            "path_delete_points" => {
                self.menu = None;
                let _ = self.delete_path_point();
                cx.notify();
                return;
            }
            "path_exit_edit" => {
                self.menu = None;
                self.exit_path_edit();
                cx.notify();
                return;
            }
            _ => {}
        }
        let movement = match id {
            "copy" => {
                self.menu = None;
                self.copy_selection(cx);
                return;
            }
            "copy_object_ref" => {
                let target = self.menu.take().and_then(|m| m.target);
                let mut ids: Vec<ObjectId> = self.session.selection().iter().collect();
                if ids.is_empty()
                    && let Some(id) = target
                {
                    ids.push(id);
                }
                self.copy_object_references(&ids, cx);
                return;
            }
            "copy_share_code" => {
                self.menu = None;
                self.copy_share_code(cx);
                return;
            }
            "cut" => {
                self.menu = None;
                self.cut_selection(window, cx);
                return;
            }
            "paste" => {
                let anchor_world = self.menu.take().map(|menu| {
                    self.session
                        .context()
                        .viewport()
                        .screen_to_world(Vec2::new(menu.at.x.as_f32(), menu.at.y.as_f32()))
                });
                self.paste_at(anchor_world, window, cx);
                return;
            }
            "paste_in_place" => {
                self.menu = None;
                self.paste_in_place(window, cx);
                return;
            }
            "duplicate" => return self.exec_menu_op(DuplicateObjects, window, cx),
            "duplicate_with_wires" => {
                let target = self.menu.take().and_then(|menu| menu.target);
                if self.inline_edit.target.is_some() {
                    self.finish_text_edit(window, cx);
                }
                let selected_nodes: Vec<ObjectId> = self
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
                let ids = if let Some(id) = target {
                    if selected_nodes.contains(&id) {
                        selected_nodes
                    } else if matches!(
                        self.session.document().object_payload(id),
                        Some(Payload::Node(_))
                    ) {
                        vec![id]
                    } else {
                        selected_nodes
                    }
                } else {
                    selected_nodes
                };
                if !ids.is_empty() {
                    self.begin_wire_duplicate(ids, window, cx);
                }
                return;
            }
            "group" => {
                self.menu = None;
                self.group_selection(cx);
                return;
            }
            "ungroup" => {
                self.menu = None;
                self.ungroup_selection(cx);
                return;
            }
            "group_enter" => {
                let target = self
                    .menu
                    .take()
                    .and_then(|m| m.target)
                    .or_else(|| self.session.selection().active());
                if let Some(group_id) = target
                    && (is_group(self.session.document(), group_id)
                        || is_node_group(self.session.document(), group_id))
                {
                    self.enter_group_level(group_id, None, window, cx);
                }
                return;
            }
            "group_layers" => {
                let target = self
                    .menu
                    .take()
                    .and_then(|m| m.target)
                    .or_else(|| self.session.selection().active())
                    .filter(|&id| is_group(self.session.document(), id));
                self.open_group_layers(target, cx);
                return;
            }
            "group_exit_level" => {
                self.menu = None;
                self.exit_group_level(cx);
                return;
            }
            "make_clipping_mask" => {
                self.menu = None;
                self.make_clipping_mask(cx);
                return;
            }
            "release_clipping_mask" => {
                self.menu = None;
                self.release_clipping_mask(cx);
                return;
            }
            "rename_frame" => {
                if let Some(target) = self.menu.take().and_then(|m| m.target) {
                    self.begin_frame_name_edit(target, window, cx);
                }
                return;
            }
            "rename_group" | "rename_image" => {
                if let Some(target) = self.menu.take().and_then(|m| m.target) {
                    self.begin_object_bar_name_edit(target, window, cx);
                }
                return;
            }
            "rename_node" => {
                if let Some(target) = self.menu.take().and_then(|m| m.target) {
                    self.begin_node_name_edit(target, window, cx);
                }
                return;
            }
            "configure_node_group" => {
                if let Some(target) = self.menu.take().and_then(|m| m.target) {
                    self.open_node_group_editor(target, cx);
                }
                return;
            }
            "bento_grid" => {
                self.menu = None;
                self.open_bento_arrange_popover(cx);
                return;
            }
            "copy_image" => {
                if let Some(target) = self.menu.take().and_then(|m| m.target) {
                    self.copy_image_to_system_clipboard(target, cx);
                }
                cx.notify();
                return;
            }
            "copy_comic_panel_image" => {
                self.menu = None;
                let _ = self.copy_selected_comic_panel_image(cx);
                cx.notify();
                return;
            }
            "save_image" => {
                if let Some(target) = self.menu.take().and_then(|m| m.target) {
                    self.save_image_object(target, window, cx);
                }
                return;
            }
            "save_svg" => {
                let target = self.menu.take().and_then(|m| m.target);
                let ids: Vec<ObjectId> = if self.session.selection().len() > 1 {
                    self.session.selection().iter().collect()
                } else if let Some(id) = target {
                    vec![id]
                } else {
                    self.session.selection().iter().collect()
                };
                self.save_selection_as_svg(ids, window, cx);
                return;
            }
            "save_animated_image" => {
                if let Some(target) = self.menu.take().and_then(|m| m.target) {
                    self.save_animated_image_object(target, window, cx);
                }
                return;
            }
            "anim_toggle_play" => {
                if let Some(target) = self.menu.take().and_then(|m| m.target) {
                    self.toggle_animated_image_playback(target, cx);
                }
                return;
            }
            "anim_extract_frame" => {
                if let Some(target) = self.menu.take().and_then(|m| m.target) {
                    self.extract_animated_image_frame(target, cx);
                }
                return;
            }
            "extract_text" => {
                if let Some(target) = self.menu.take().and_then(|m| m.target) {
                    self.open_text_extract_modal(target, cx);
                }
                return;
            }
            "crop_image" => {
                if let Some(target) = self.menu.take().and_then(|m| m.target) {
                    self.begin_crop(target, window, cx);
                }
                return;
            }
            "rectangle_from_bounds" => {
                if let Some(target) = self.menu.take().and_then(|m| m.target) {
                    self.start_rectangle_from_bounds(target, cx);
                }
                return;
            }
            "pip_toggle" => {
                if let Some(menu) = self.menu.take()
                    && let Some(target) = menu.target
                {
                    let anchor = window.bounds().origin + menu.at + point(px(16.0), px(16.0));
                    self.toggle_pip_overlay(target, Some(anchor), window, cx);
                }
                return;
            }
            "pip_lock" => {
                if let Some(target) = self.menu.take().and_then(|m| m.target) {
                    self.toggle_pip_lock(target, cx);
                }
                return;
            }
            "pip_reset" => {
                if let Some(target) = self.menu.take().and_then(|m| m.target) {
                    self.reset_pip_overlay(target, cx);
                }
                return;
            }
            "pip_close_all" => {
                self.menu = None;
                self.close_all_pip_overlays(cx);
                return;
            }
            "flip_horizontal" => {
                let multi = self.session.selection().len() > 1;
                let target = self.menu.take().and_then(|menu| menu.target);
                if multi {
                    self.flip_selected_images_horizontal(window, cx);
                } else if let Some(target) = target {
                    self.flip_image_horizontal(target, window, cx);
                }
                return;
            }
            "flip_vertical" => {
                let multi = self.session.selection().len() > 1;
                let target = self.menu.take().and_then(|menu| menu.target);
                if multi {
                    self.flip_selected_images_vertical(window, cx);
                } else if let Some(target) = target {
                    self.flip_image_vertical(target, window, cx);
                }
                return;
            }
            "copy_style" => {
                self.menu = None;
                self.copy_style_from_selected(cx);
                return;
            }
            "paste_style" => {
                self.menu = None;
                self.paste_style_to_selected(cx);
                return;
            }
            "same_style_all" => {
                if let Some(target) = self.menu.take().and_then(|m| m.target) {
                    self.select_objects_sharing_style_with(target);
                }
                cx.notify();
                return;
            }
            "bounding_fit" => {
                if let Some(target) = self.menu.take().and_then(|m| m.target) {
                    self.fit_text_bounds(target, window, cx);
                }
                return;
            }
            "create_outline" => {
                self.menu = None;
                self.convert_selected_text_to_paths(cx);
                return;
            }
            "translate_text" => {
                self.menu = None;
                self.open_text_translate_modal(cx);
                return;
            }
            "delete" => {
                self.menu = None;
                return self.delete_selection(window, cx);
            }
            "copy_files_open" => {
                if let Some(target) = self.menu.take().and_then(|m| m.target) {
                    self.open_copy_files_modal(target, window, cx);
                }
                return;
            }
            "copy_files_start" => {
                if let Some(target) = self.menu.take().and_then(|m| m.target) {
                    self.start_copy_files_widget_copy(target, window, cx);
                }
                return;
            }
            "reset_node_params" => {
                if let Some(target) = self.menu.take().and_then(|menu| menu.target) {
                    self.reset_all_undriven_node_params(target, cx);
                }
                return;
            }
            "dissolve_reroute" => {
                if let Some(target) = self.menu.take().and_then(|menu| menu.target)
                    && self
                        .session
                        .exec(duckx_core::DissolveReroute { id: target })
                        .is_done()
                {
                    cx.notify();
                }
                return;
            }
            "copy_data" => {
                if let Some(target) = self.menu.take().and_then(|m| m.target)
                    && let Some(Payload::TodoList(todo)) =
                        self.session.document().object_payload(target)
                {
                    let seeds = todo.export_seeds();
                    clipboard::write_todo_data_clipboard(seeds.clone(), cx);
                    self.data_clipboard = Some(seeds);
                    self.show_toast(SnackbarKind::Info, "Data copied", cx);
                }
                cx.notify();
                return;
            }
            "paste_data" => {
                if let Some(target) = self.menu.take().and_then(|m| m.target) {
                    let seeds = self
                        .data_clipboard
                        .clone()
                        .or_else(|| clipboard::read_todo_data_clipboard(cx));
                    let count = if let Some(seeds) = seeds
                        && let Some(Payload::TodoList(mut todo)) =
                            self.session.document().object_payload(target)
                    {
                        let count = todo.append_seeds(&seeds);
                        if count > 0 {
                            let _ = self.session.exec(SetTodoList {
                                id: target,
                                todo_list: todo,
                                coalesce: false,
                            });
                        }
                        count
                    } else {
                        0
                    };
                    if count > 0 {
                        self.show_toast(SnackbarKind::Info, format!("Pasted {count} task(s)"), cx);
                    } else {
                        self.show_toast(SnackbarKind::Info, "Nothing to paste", cx);
                    }
                }
                cx.notify();
                return;
            }
            "bring_to_front" => StackMove::Front,
            "bring_forward" => StackMove::Forward,
            "send_backward" => StackMove::Backward,
            "send_to_back" => StackMove::Back,
            _ => return,
        };
        self.exec_menu_op(ReorderSelection { movement }, window, cx);
    }

    pub(super) fn menu_items(&self, menu: &OpenMenu, cx: &gpui::App) -> Vec<ContextMenuItem> {
        fn push_section(items: &mut Vec<ContextMenuItem>, section: Vec<ContextMenuItem>) {
            if section.is_empty() {
                return;
            }
            if !items.is_empty() {
                items.push(ContextMenuItem::Separator);
            }
            items.extend(section);
        }

        if self.session.context().mode() == EditorMode::EditPath && self.selected_path().is_some() {
            let can_continue = self.selected_open_endpoint().is_some();
            let can_merge = self.can_merge_selected_path_points();
            let has_points = !self.path_edit.points.is_empty();
            let can_copy_points = self.path_edit.points.len() >= 2;
            let can_paste_path = clipboard::can_paste_path_from_clipboard(cx);

            let mut items = Vec::new();
            let mut quick = vec![ContextMenuItem::icon_row([
                ContextMenuIconAction::new("copy", "Copy", "copy")
                    .with_shortcut("Ctrl+C")
                    .disabled(!can_copy_points),
                ContextMenuIconAction::new("cut", "Cut", "scissors")
                    .with_shortcut("Ctrl+X")
                    .disabled(!can_copy_points),
                ContextMenuIconAction::new("paste", "Paste", "clipboard")
                    .with_shortcut("Ctrl+V")
                    .disabled(!can_paste_path),
                ContextMenuIconAction::new("path_delete_points", "Delete Point", "pointer-minus")
                    .with_shortcut("Del / X")
                    .disabled(!has_points)
                    .danger(true),
            ])];
            if can_paste_path {
                quick.push(
                    ContextMenuItem::action("paste_in_place", "Paste in Place")
                        .with_icon("clipboard")
                        .with_shortcut("Ctrl+Shift+V"),
                );
            }
            push_section(&mut items, quick);

            let mut path_ops = Vec::new();
            if can_continue {
                path_ops.push(
                    ContextMenuItem::action("path_continue", "Continue Path")
                        .with_icon("pencil-plus")
                        .with_shortcut("P"),
                );
            }
            if can_merge {
                path_ops.push(
                    ContextMenuItem::action("path_merge_points", "Merge Points")
                        .with_icon("arrows-join-2")
                        .with_shortcut("Ctrl+J"),
                );
            }
            if has_points {
                path_ops.push(
                    ContextMenuItem::action("path_corner_points", "Corner Point")
                        .with_icon("stroke-dynamic"),
                );
                path_ops.push(
                    ContextMenuItem::action("path_curve_points", "Curved Point")
                        .with_icon("stroke-curved"),
                );
            }
            push_section(&mut items, path_ops);
            push_section(
                &mut items,
                vec![
                    ContextMenuItem::action("path_exit_edit", "Done Editing")
                        .with_icon("check")
                        .with_shortcut("Tab"),
                ],
            );
            return items;
        }
        let can_paste = clipboard::can_paste_from_clipboard(cx);
        let Some(target) = menu.target else {
            let mut empty_items = Vec::new();
            if self.session.isolated_group().is_some() {
                push_section(
                    &mut empty_items,
                    vec![
                        ContextMenuItem::action("group_exit_level", "Exit Group Level")
                            .with_icon("corner-left-up")
                            .with_shortcut("Esc"),
                        ContextMenuItem::action("group_layers", "Layers").with_icon("stack-2"),
                    ],
                );
            }
            let mut paste_sec = vec![
                ContextMenuItem::action("paste", "Paste")
                    .with_icon("clipboard")
                    .with_shortcut("Ctrl+V")
                    .disabled(!can_paste),
            ];
            if can_paste {
                paste_sec.push(
                    ContextMenuItem::action("paste_in_place", "Paste in Place")
                        .with_icon("clipboard")
                        .with_shortcut("Ctrl+Shift+V"),
                );
            }
            push_section(&mut empty_items, paste_sec);
            if !self.ai.plugin_scripts.is_empty() {
                let script_items: Vec<ContextMenuItem> = self
                    .ai
                    .plugin_scripts
                    .iter()
                    .map(|s| {
                        ContextMenuItem::action(
                            format!("plugin_script:{}", s.id),
                            s.title.clone(),
                        )
                        .with_icon("script")
                    })
                    .collect();
                push_section(
                    &mut empty_items,
                    vec![
                        ContextMenuItem::action("plugin_scripts", "Add-on Scripts")
                            .with_icon("script")
                            .with_submenu(script_items),
                    ],
                );
            }
                if !self.ai.plugin_ui.context_menu_items.is_empty() {
                let ui_items: Vec<ContextMenuItem> = self
                    .ai
                    .plugin_ui
                    .context_menu_items
                    .iter()
                    .filter(|m| m.target == "canvas" || m.target == "*")
                    .map(|m| {
                        ContextMenuItem::action(
                            format!("plugin_ui_menu:{}", m.id),
                            m.label.clone(),
                        )
                        .with_icon(m.icon.as_deref().unwrap_or("puzzle"))
                    })
                    .collect();
                if !ui_items.is_empty() {
                    push_section(&mut empty_items, ui_items);
                }
            }
            if !self.ai.plugin_ui.panels.is_empty() {
                let panel_items: Vec<ContextMenuItem> = self
                    .ai
                    .plugin_ui
                    .panels
                    .iter()
                    .map(|p| {
                        ContextMenuItem::action(
                            format!("plugin_panel_toggle:{}", p.id),
                            p.title.clone(),
                        )
                        .with_icon(p.icon.clone())
                    })
                    .collect();
                push_section(
                    &mut empty_items,
                    vec![
                        ContextMenuItem::action("plugin_panels", "Add-on Panels")
                            .with_icon("layout-sidebar-right")
                            .with_submenu(panel_items),
                    ],
                );
            }
            if !self.ai.plugin_exporters.is_empty() {
            let exp_items: Vec<ContextMenuItem> = self
                .ai
                .plugin_exporters
                .iter()
                .map(|e| {
                    let ext = e.extensions.first().map(String::as_str).unwrap_or("out");
                    ContextMenuItem::action(
                        format!("plugin_export:{}", e.id),
                        format!("{} (.{ext})", e.title),
                    )
                    .with_icon("file-export")
                })
                .collect();
            push_section(
                &mut empty_items,
                vec![
                    ContextMenuItem::action("plugin_exports", "Export via Add-on")
                        .with_icon("file-export")
                        .with_submenu(exp_items),
                ],
            );
        }
        return empty_items;
        };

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

        let fallback = self.fallback_path_fill();
        let payload = document.object_payload(target);
        let active_has_style = payload
            .as_ref()
            .and_then(|p| style_signature(p, fallback))
            .is_some();
        let can_paste_style = (self.styles.clipboard.is_some()
            || clipboard::read_style_clipboard(cx).is_some())
            && active_has_style;
        let multi = self.session.selection().len() > 1;
        let is_single_image = !multi && matches!(payload, Some(Payload::Image(_)));
        let is_single_animated = !multi && matches!(payload, Some(Payload::AnimatedImage(_)));
        let image_count = self.selected_image_ids_for_bento().len();
        let bento_image_count = image_count;
        let rasterize_count = self.selected_rasterizable_ids().len();
        let can_copy_comic_panel = !multi
            && self.is_comic_edit_mode()
            && self.comic.selected_leaf.is_some_and(|leaf| {
                matches!(
                    &payload,
                    Some(Payload::ComicGrid(grid)) if grid.leaf_image(leaf).is_some()
                )
            });

        let mut items = Vec::new();

        // 1. Compact quick-action icon strip (Copy / Cut / Paste / Duplicate / Delete)
        let mut quick_sec = vec![ContextMenuItem::icon_row([
            ContextMenuIconAction::new("copy", "Copy", "copy").with_shortcut("Ctrl+C"),
            ContextMenuIconAction::new("cut", "Cut", "scissors").with_shortcut("Ctrl+X"),
            ContextMenuIconAction::new("paste", "Paste", "clipboard")
                .with_shortcut("Ctrl+V")
                .disabled(!can_paste),
            ContextMenuIconAction::new("duplicate", "Duplicate", "copy-plus")
                .with_shortcut("Ctrl+D"),
            ContextMenuIconAction::new("delete", "Delete", "trash")
                .with_shortcut("Del")
                .danger(true),
        ])];
        if can_paste {
            quick_sec.push(
                ContextMenuItem::action("paste_in_place", "Paste in Place")
                    .with_icon("clipboard")
                    .with_shortcut("Ctrl+Shift+V"),
            );
        }
        quick_sec.push(
            ContextMenuItem::action(
                "copy_object_ref",
                if multi {
                    "Copy References"
                } else {
                    "Copy Reference"
                },
            )
            .with_icon("at"),
        );
        push_section(&mut items, quick_sec);

        // 2. Primary object-specific actions (shown only when applicable)
        let mut primary_sec = Vec::new();
        if !multi && matches!(payload, Some(Payload::Frame(_))) {
            primary_sec.push(
                ContextMenuItem::action("rename_frame", "Rename Container")
                    .with_icon("pencil")
                    .with_shortcut("F2"),
            );
        }
        if !multi && matches!(payload, Some(Payload::Group(_))) {
            primary_sec.push(
                ContextMenuItem::action("rename_group", "Rename Group")
                    .with_icon("pencil")
                    .with_shortcut("F2"),
            );
        }
        if !multi && matches!(payload, Some(Payload::Image(_) | Payload::AnimatedImage(_))) {
            primary_sec.push(
                ContextMenuItem::action("rename_image", "Rename Image")
                    .with_icon("pencil")
                    .with_shortcut("F2"),
            );
        }
        if !multi
            && let Some(Payload::Node(node)) = &payload
            && !matches!(
                node.params,
                duckx_core::NodeParams::GroupInput | duckx_core::NodeParams::GroupOutput
            )
        {
            let rename_label = if node.kind() == duckx_core::NodeKind::NodeGroup {
                "Rename Group"
            } else {
                "Rename Node"
            };
            primary_sec.push(
                ContextMenuItem::action("rename_node", rename_label)
                    .with_icon("pencil")
                    .with_shortcut("F2"),
            );
            if node.kind() == duckx_core::NodeKind::NodeGroup {
                primary_sec.push(
                    ContextMenuItem::action("configure_node_group", "Group Interface…")
                        .with_icon("adjustments"),
                );
            }
        }
        if !multi
            && let Some(Payload::Node(node)) = &payload
            && node.kind() == duckx_core::NodeKind::Reroute
        {
            let has_in = document
                .connection_to_input(target, duckx_core::SocketKey::INPUT)
                .is_some();
            let has_out = document
                .connections_from(target)
                .iter()
                .any(|(_, conn)| conn.from_socket == duckx_core::SocketKey::OUTPUT);
            if has_in && has_out {
                primary_sec.push(
                    ContextMenuItem::action("dissolve_reroute", "Dissolve Reroute")
                        .with_icon("arrows-join-2"),
                );
            }
        }
        if !multi
            && let Some(Payload::Node(node)) = &payload
            && node.params.has_resettable_params()
        {
            let can_reset = node.params.has_non_default_undriven_params(|sk| {
                document.connection_to_input(target, sk).is_some()
            });
            if can_reset {
                primary_sec.push(
                    ContextMenuItem::action("reset_node_params", "Reset All Parameters")
                        .with_icon("arrow-back-up"),
                );
            }
        }
        let selection_has_nodes = self.session.selection().iter().any(|id| {
            matches!(document.object_payload(id), Some(Payload::Node(_)))
        });
        if selection_has_nodes {
            primary_sec.push(
                ContextMenuItem::action("copy_share_code", "Copy Share Code")
                    .with_icon("share"),
            );
        }
        if selection_has_nodes || matches!(payload, Some(Payload::Node(_))) {
            primary_sec.push(
                ContextMenuItem::action("duplicate_with_wires", "Duplicate with Wire")
                    .with_icon("git-branch")
                    .with_shortcut("Ctrl+Shift+D"),
            );
        }
        if !multi && let Some(Payload::CopyFiles(cf)) = &payload {
            primary_sec.push(
                ContextMenuItem::action("copy_files_open", "Open Copy Files…")
                    .with_icon("arrows-maximize"),
            );
            if !cf.from_path.is_empty() && !cf.to_path.is_empty() {
                primary_sec.push(
                    ContextMenuItem::action("copy_files_start", "Start Copy")
                        .with_icon("player-play"),
                );
            }
        }
        if can_copy_comic_panel {
            primary_sec.push(
                ContextMenuItem::action("copy_comic_panel_image", "Copy Panel Image")
                    .with_icon(COPY_IMAGE_ICON)
                    .with_shortcut("Ctrl+C"),
            );
        }
        if matches!(payload, Some(Payload::TodoList(_))) && !multi {
            let can_paste_data = self
                .data_clipboard
                .as_ref()
                .is_some_and(|seeds| !seeds.is_empty())
                || clipboard::read_todo_data_clipboard(cx).is_some_and(|seeds| !seeds.is_empty());
            primary_sec.push(ContextMenuItem::action("copy_data", "Copy Data").with_icon("copy"));
            if can_paste_data {
                primary_sec.push(
                    ContextMenuItem::action("paste_data", "Paste Data").with_icon("clipboard"),
                );
            }
        }
        push_section(&mut items, primary_sec);

        // 3. Arrange, grouping, masking, vector & layout structure
        let mut structure_sec = Vec::new();
        if can_raise || can_lower {
            structure_sec.push(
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
            );
        }
        if let Some(item) = self.group_menu_item() {
            if !multi && (is_group(document, target) || is_node_group(document, target)) {
                structure_sec.push(
                    ContextMenuItem::action("group_enter", "Edit Group")
                        .with_icon("layers-intersect")
                        .with_shortcut("Double-click"),
                );
            }
            if !multi && is_group(document, target) {
                structure_sec
                    .push(ContextMenuItem::action("group_layers", "Layers").with_icon("stack-2"));
            }
            structure_sec.push(item);
        }
        if let Some(item) = self.clipping_mask_menu_item() {
            structure_sec.push(item);
        }
        if let Some(item) = self.pathfinder_menu_item() {
            structure_sec.push(item);
        }
        if bento_image_count >= 2 {
            structure_sec
                .push(ContextMenuItem::action("bento_grid", "Bento Grid").with_icon("layout-grid"));
        }
        push_section(&mut items, structure_sec);

        // 4. Object-type tool submenus (Image / Text / Export & Rasterize)
        let mut tools_sec = Vec::new();
        if image_count > 0 {
            let mut image_sub = Vec::new();
            if is_single_image {
                image_sub.push(ContextMenuItem::action("crop_image", "Crop Image").with_icon("crop"));
                image_sub.push(
                    ContextMenuItem::action("extract_text", "Extract Text")
                        .with_icon("text-scan-2")
                        .disabled(self.text_extract_busy(target)),
                );
                image_sub.extend(self.plugin_tool_menu_items(target));
                image_sub.push(
                    ContextMenuItem::action("rectangle_from_bounds", "Rectangle from Bounds")
                        .with_icon("rectangle"),
                );
                image_sub.push(ContextMenuItem::Separator);
            }
            image_sub.push(
                ContextMenuItem::action("flip_horizontal", "Flip Horizontal")
                    .with_icon("flip-horizontal"),
            );
            image_sub.push(
                ContextMenuItem::action("flip_vertical", "Flip Vertical")
                    .with_icon("flip-vertical"),
            );
            if is_single_image {
                let pip_active = self.pip_is_active(target);
                let pip_locked = pip_active && self.pip_is_locked(target, cx);
                let pip_count = self.pip_count();
                image_sub.push(ContextMenuItem::Separator);
                image_sub.push(
                    ContextMenuItem::action(
                        "pip_toggle",
                        if pip_active { "Hide PIP" } else { "Show PIP" },
                    )
                    .with_icon(if pip_active {
                        "picture-in-picture-off"
                    } else {
                        "picture-in-picture-on"
                    }),
                );
                if pip_active {
                    image_sub.push(
                        ContextMenuItem::action(
                            "pip_lock",
                            if pip_locked { "Unlock PIP" } else { "Lock PIP" },
                        )
                        .with_icon(if pip_locked { "lock-open" } else { "lock" }),
                    );
                    image_sub.push(
                        ContextMenuItem::action("pip_reset", "Reset PIP").with_icon("refresh"),
                    );
                }
                if pip_count > 1 || (pip_count > 0 && !pip_active) {
                    image_sub.push(
                        ContextMenuItem::action(
                            "pip_close_all",
                            format!("Close All PIPs ({pip_count})"),
                        )
                        .with_icon("x"),
                    );
                }
            }
            tools_sec.push(
                ContextMenuItem::action("image_menu", "Image")
                    .with_icon("photo")
                    .with_submenu(image_sub),
            );
        }

        let is_text = !multi && matches!(payload, Some(Payload::Text(_)));
        let all_text = is_text
            || self
                .uniform_selected_ids(|p| matches!(p, Payload::Text(_)))
                .is_some();
        if all_text {
            let mut text_sub = Vec::new();
            if is_text {
                text_sub.push(
                    ContextMenuItem::action("bounding_fit", "Bounding Fit")
                        .with_icon("text-resize"),
                );
            }
            text_sub.push(
                ContextMenuItem::action("create_outline", "Create Outline")
                    .with_icon("vector-bezier"),
            );
            text_sub.push(
                ContextMenuItem::action("translate_text", "Translate Text…").with_icon("language"),
            );
            tools_sec.push(
                ContextMenuItem::action("text_menu", "Text")
                    .with_icon("typography")
                    .with_submenu(text_sub),
            );
        }

        if let Some(Payload::AnimatedImage(anim)) = &payload
            && is_single_animated
        {
            let anim_sub = vec![
                ContextMenuItem::action(
                    "anim_toggle_play",
                    if anim.playing { "Pause" } else { "Play" },
                )
                .with_icon(if anim.playing {
                    "player-pause"
                } else {
                    "player-play"
                }),
                ContextMenuItem::action("anim_extract_frame", "Extract Frame as Image")
                    .with_icon("photo-plus"),
                ContextMenuItem::Separator,
                ContextMenuItem::action("save_animated_image", "Save To…")
                    .with_icon("device-floppy"),
            ];
            tools_sec.push(
                ContextMenuItem::action("animation_menu", "Animation")
                    .with_icon("gif")
                    .with_submenu(anim_sub),
            );
        }

        let export_target_ids: Vec<ObjectId> = if multi {
            self.session.selection().iter().collect()
        } else {
            vec![target]
        };
        let can_export_svg =
            duckx_render::can_export_objects_to_svg(document, &export_target_ids);
        if is_single_image || can_export_svg || rasterize_count > 0 {
            let mut rasterize_items: Vec<ContextMenuItem> = if rasterize_count > 0 {
                let mut rows: Vec<ContextMenuItem> = duckx_render::RasterFormat::ALL
                    .into_iter()
                    .map(|format| {
                        ContextMenuItem::action(format.menu_id(), format.label())
                            .with_icon(format.icon())
                    })
                    .collect();
                rows.push(ContextMenuItem::Separator);
                rows.push(ContextMenuItem::hint("Hold Shift to replace").with_icon("info-circle"));
                rows
            } else {
                Vec::new()
            };

            if is_single_image || can_export_svg {
                let mut export_sub = Vec::new();
                if is_single_image {
                    export_sub.push(
                        ContextMenuItem::action("copy_image", "Copy Image")
                            .with_icon(COPY_IMAGE_ICON),
                    );
                    export_sub.push(
                        ContextMenuItem::action("save_image", "Save To…")
                            .with_icon("device-floppy"),
                    );
                }
                if can_export_svg {
                    export_sub.push(
                        ContextMenuItem::action("save_svg", "Save as SVG…")
                            .with_icon("device-floppy"),
                    );
                }
                if !rasterize_items.is_empty() {
                    export_sub.push(ContextMenuItem::Separator);
                    export_sub.append(&mut rasterize_items);
                }
                tools_sec.push(
                    ContextMenuItem::action("export_menu", "Export")
                        .with_icon("file-export")
                        .with_submenu(export_sub),
                );
            } else {
                tools_sec.push(
                    ContextMenuItem::action("rasterize", "Rasterize")
                        .with_icon("texture")
                        .with_submenu(rasterize_items),
                );
            }
        }
        push_section(&mut items, tools_sec);

        // 5. Style actions (only shown on objects that actually carry a style)
        if active_has_style {
            let mut style_sec = vec![
                ContextMenuItem::action("copy_style", "Copy Style")
                    .with_icon("palette")
                    .with_shortcut("Ctrl+Alt+C"),
            ];
            if can_paste_style {
                style_sec.push(
                    ContextMenuItem::action("paste_style", "Paste Style")
                        .with_icon("clipboard")
                        .with_shortcut("Ctrl+Alt+V"),
                );
            }
            if !multi {
                let matches = objects_sharing_style(document, target, fallback);
                if !matches.is_empty() {
                    let mut rows = Vec::with_capacity(matches.len() + 2);
                    rows.push(
                        ContextMenuItem::action(
                            "same_style_all",
                            format!("Select all ({})", matches.len()),
                        )
                        .with_icon("select-all"),
                    );
                    rows.push(ContextMenuItem::Separator);
                    for match_id in matches {
                        let Some(object) = document.object(match_id) else {
                            continue;
                        };
                        let Some(payload) = document.object_payload(match_id) else {
                            continue;
                        };
                        let name = if object.name().trim().is_empty() {
                            "Object".to_string()
                        } else {
                            object.name().to_string()
                        };
                        let swatch = ui_color(primary_style_fill(&payload, fallback));
                        rows.push(
                            ContextMenuItem::action(
                                format!("same_style_focus:{}", object_key(match_id)),
                                name,
                            )
                            .with_color_swatch(swatch),
                        );
                    }
                    style_sec.push(
                        ContextMenuItem::action("same_style", "Select Same Style")
                            .with_icon("color-swatch")
                            .with_submenu(rows),
                    );
                }
            }
            push_section(&mut items, style_sec);
        }

        items
    }

    pub(super) fn context_menu(
        &self,
        menu: &OpenMenu,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let items = self.menu_items(menu, cx);
        let separators = items
            .iter()
            .filter(|item| matches!(item, ContextMenuItem::Separator))
            .count();
        let rows = items.len() - separators;
        let gap_count = (rows + separators).saturating_sub(1) as f32;
        let height = rows as f32 * density.sizes().list_row
            + separators as f32
            + gap_count * theme.frame.gap(FrameTier::Medium)
            + 2.0 * (theme.frame.medium.padding + 1.0);
        let screen = self.session.context().viewport().screen_size();
        let x = menu
            .at
            .x
            .as_f32()
            .min(screen.x - chrome_layout::CONTEXT_MENU_WIDTH)
            .max(0.0);
        let y = menu.at.y.as_f32().min(screen.y - height).max(0.0);
        let submenu_width = px(220.0);
        let submenu_on_left = x + chrome_layout::CONTEXT_MENU_WIDTH + 220.0 > screen.x;
        let view = cx.entity();
        div().absolute().left(px(x)).top(px(y)).child(
            ContextMenu::new(items)
                .submenu_width(submenu_width)
                .submenu_on_left(submenu_on_left)
                .open_submenu(menu.submenu.clone())
                .on_submenu_change({
                    let view = view.clone();
                    move |submenu, _, cx| {
                        view.update(cx, |this, cx| {
                            if let Some(menu) = this.menu.as_mut()
                                && menu.submenu != submenu
                            {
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

    pub(super) fn style_preset_delete_menu(
        &self,
        menu: &StylePresetContextMenu,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let menu_width = px(140.0);
        let height = density.sizes().list_row + 2.0 * (theme.frame.medium.padding + 1.0);
        let screen = self.session.context().viewport().screen_size();
        let x = menu
            .position
            .x
            .as_f32()
            .min(screen.x - menu_width.as_f32())
            .max(0.0);
        let y = menu.position.y.as_f32().min(screen.y - height).max(0.0);
        let preset_id = menu.preset_id.clone();
        let view = cx.entity();
        deferred(
            div().absolute().left(px(x)).top(px(y)).child(
                ContextMenu::new(vec![
                    ContextMenuItem::action("delete_preset", "Delete")
                        .with_icon("trash")
                        .danger(true),
                ])
                .width(menu_width)
                .on_select({
                    let view = view.clone();
                    move |id, _, cx| {
                        if id.as_ref() == "delete_preset" {
                            let preset_id = preset_id.clone();
                            view.update(cx, |this, cx| {
                                this.delete_style_preset(&preset_id, cx);
                            });
                        }
                    }
                })
                .on_dismiss(move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.styles.preset_context_menu = None;
                        cx.notify();
                    });
                })
                .theme(theme.clone())
                .density(density),
            ),
        )
        .with_priority(5)
    }

    pub(super) fn node_param_context_menu(
        &self,
        menu: &NodeParamContextMenu,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let items = match &menu.target {
            NodeParamMenuTarget::Disconnect { .. } => {
                vec![ContextMenuItem::action("disconnect", "Disconnect").with_icon("unlink")]
            }
            NodeParamMenuTarget::ResetParam { key } => {
                let is_default = match self.session.document().object_payload(menu.object_id) {
                    Some(Payload::Node(node)) => node.params.is_param_default(key),
                    _ => true,
                };
                vec![
                    ContextMenuItem::action("reset_param", "Reset to Default")
                        .with_icon("arrow-back-up")
                        .disabled(is_default),
                ]
            }
        };
        let menu_width = px(172.0);
        let height = density.sizes().list_row + 2.0 * (theme.frame.medium.padding + 1.0);
        let screen = self.session.context().viewport().screen_size();
        let x = menu
            .position
            .x
            .as_f32()
            .min(screen.x - menu_width.as_f32())
            .max(0.0);
        let y = menu.position.y.as_f32().min(screen.y - height).max(0.0);
        let obj_id = menu.object_id;
        let target = menu.target.clone();
        let view = cx.entity();
        deferred(
            div().absolute().left(px(x)).top(px(y)).child(
                ContextMenu::new(items)
                    .width(menu_width)
                    .on_select({
                        let view = view.clone();
                        move |id, _, cx| {
                            let target = target.clone();
                            view.update(cx, |this, cx| {
                                this.nodes.param_context_menu = None;
                                match (id.as_ref(), target) {
                                    ("disconnect", NodeParamMenuTarget::Disconnect { socket }) => {
                                        this.disconnect_socket_wires(
                                            obj_id,
                                            SocketDir::In,
                                            socket,
                                            cx,
                                        );
                                    }
                                    ("reset_param", NodeParamMenuTarget::ResetParam { key }) => {
                                        this.reset_node_param(obj_id, &key, cx);
                                    }
                                    _ => cx.notify(),
                                }
                            });
                        }
                    })
                    .on_dismiss(move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.nodes.param_context_menu = None;
                            cx.notify();
                        });
                    })
                    .theme(theme.clone())
                    .density(density),
            ),
        )
        .with_priority(5)
    }
}
