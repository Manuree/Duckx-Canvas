//! ASCII Artboard Edit Mode: Object & Layer selection, creation, drag-move, 8-handle resize,
//! keyboard shortcuts, transforms, and multi-format export.

use gpui::prelude::FluentBuilder;

use super::*;

impl Editor {
    pub(crate) fn active_ascii_id(&self) -> Option<ObjectId> {
        let id = self.session.context().selection().active()?;
        matches!(
            self.session.document().object_payload(id),
            Some(Payload::AsciiArtboard(_))
        )
        .then_some(id)
    }

    pub(crate) fn active_selected_ascii_layer_ids(&self) -> Option<(ObjectId, Vec<u32>)> {
        let (oid, ids) = self.ascii.selected_layers.as_ref()?;
        if Some(*oid) != self.active_ascii_id() {
            return None;
        }
        let Payload::AsciiArtboard(ascii) = self.session.document().object_payload_ref(*oid)?
        else {
            return None;
        };
        let valid: Vec<u32> = ids
            .iter()
            .copied()
            .filter(|&lid| ascii.layer(lid).is_some())
            .collect();
        (!valid.is_empty()).then_some((*oid, valid))
    }

    pub(crate) fn active_single_selected_ascii_layer_id(&self) -> Option<(ObjectId, u32)> {
        let (oid, ids) = self.active_selected_ascii_layer_ids()?;
        (ids.len() == 1).then_some((oid, ids[0]))
    }

    pub(crate) fn active_selected_ascii_layer_bounds(
        &self,
    ) -> Option<(ObjectId, ((usize, usize), (usize, usize)), bool)> {
        let (oid, ids) = self.active_selected_ascii_layer_ids()?;
        let Payload::AsciiArtboard(ascii) = self.session.document().object_payload_ref(oid)?
        else {
            return None;
        };
        let mut min_x = usize::MAX;
        let mut min_y = usize::MAX;
        let mut max_x = 0usize;
        let mut max_y = 0usize;
        let mut found = false;
        for lid in ids {
            if let Some(layer) = ascii.layer(lid)
                && let Some(((sx, sy), (ex, ey))) =
                    layer.clamped_rect(ascii.grid_width, ascii.grid_height)
            {
                min_x = min_x.min(sx);
                min_y = min_y.min(sy);
                max_x = max_x.max(ex);
                max_y = max_y.max(ey);
                found = true;
            }
        }
        // Third field suppresses the static canvas-clipped handles: the interactive 8-handle
        // stage overlay paints them above the card with directional resize cursors.
        found.then_some((oid, ((min_x, min_y), (max_x, max_y)), true))
    }

    pub(crate) fn edit_active_ascii(
        &mut self,
        cx: &mut Context<Self>,
        mutate: impl FnOnce(&mut AsciiArtboard),
    ) {
        let Some(id) = self.active_ascii_id() else {
            return;
        };
        let Some(Payload::AsciiArtboard(mut ascii)) = self.session.document().object_payload(id)
        else {
            return;
        };
        mutate(&mut ascii);
        let _ = self.session.exec(SetAsciiArtboard {
            id,
            ascii,
            coalesce: false,
        });
        cx.notify();
    }

    /// Applies a style edit to every selected artboard when the selection is only artboards.
    pub(crate) fn edit_selected_ascii(
        &mut self,
        coalesce: bool,
        cx: &mut Context<Self>,
        mut mutate: impl FnMut(&mut AsciiArtboard),
    ) {
        let Some(ids) =
            self.uniform_selected_ids(|payload| matches!(payload, Payload::AsciiArtboard(_)))
        else {
            self.edit_active_ascii(cx, mutate);
            return;
        };
        if ids.len() <= 1 {
            self.edit_active_ascii(cx, mutate);
            return;
        }
        let mut updates = Vec::new();
        for id in ids {
            let Some(Payload::AsciiArtboard(mut ascii)) =
                self.session.document().object_payload(id)
            else {
                continue;
            };
            let before = ascii.clone();
            mutate(&mut ascii);
            if ascii != before {
                updates.push((id, Payload::AsciiArtboard(ascii)));
            }
        }
        self.commit_style_updates(updates, coalesce, cx);
    }

    pub(crate) fn edit_selected_ascii_layer(
        &mut self,
        coalesce: bool,
        cx: &mut Context<Self>,
        mut mutate: impl FnMut(&mut AsciiLayer),
    ) {
        let Some((oid, lids)) = self.active_selected_ascii_layer_ids() else {
            return;
        };
        let Some(Payload::AsciiArtboard(mut ascii)) = self.session.document().object_payload(oid)
        else {
            return;
        };
        let mut changed = false;
        for lid in lids {
            if let Some(layer) = ascii.layer_mut(lid) {
                mutate(layer);
                changed = true;
            }
        }
        if !changed {
            return;
        }
        ascii.recompute_cells();
        let _ = self.session.exec(SetAsciiArtboard {
            id: oid,
            ascii,
            coalesce,
        });
        cx.notify();
    }

    pub(crate) fn delete_selected_ascii_layer(&mut self, cx: &mut Context<Self>) {
        let Some((oid, lids)) = self.active_selected_ascii_layer_ids() else {
            return;
        };
        let Some(Payload::AsciiArtboard(mut ascii)) = self.session.document().object_payload(oid)
        else {
            return;
        };
        let mut removed = false;
        for lid in lids {
            removed |= ascii.remove_layer(lid);
        }
        if removed {
            self.ascii.clear_selected_layers();
            let _ = self.session.exec(SetAsciiArtboard {
                id: oid,
                ascii,
                coalesce: false,
            });
            cx.notify();
        }
    }

    pub(crate) fn duplicate_selected_ascii_layer(&mut self, cx: &mut Context<Self>) {
        let Some((oid, lids)) = self.active_selected_ascii_layer_ids() else {
            return;
        };
        let Some(Payload::AsciiArtboard(mut ascii)) = self.session.document().object_payload(oid)
        else {
            return;
        };
        let mut new_ids = Vec::with_capacity(lids.len());
        for lid in lids {
            if let Some(new_id) = ascii.duplicate_layer(lid, 2, 1) {
                new_ids.push(new_id);
            }
        }
        if !new_ids.is_empty() {
            self.ascii.select_layers(oid, new_ids);
            let _ = self.session.exec(SetAsciiArtboard {
                id: oid,
                ascii,
                coalesce: false,
            });
            cx.notify();
        }
    }

    pub(crate) fn move_selected_ascii_layer_z(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some((oid, lids)) = self.active_selected_ascii_layer_ids() else {
            return;
        };
        let Some(Payload::AsciiArtboard(mut ascii)) = self.session.document().object_payload(oid)
        else {
            return;
        };
        let mut ordered: Vec<u32> = ascii
            .layers
            .iter()
            .filter(|l| lids.contains(&l.id))
            .map(|l| l.id)
            .collect();
        if delta > 0 {
            ordered.reverse();
        }
        let mut moved = false;
        for lid in ordered {
            moved |= ascii.move_layer_z(lid, delta);
        }
        if moved {
            let _ = self.session.exec(SetAsciiArtboard {
                id: oid,
                ascii,
                coalesce: false,
            });
            cx.notify();
        }
    }

    pub(crate) fn reorder_ascii_layer(
        &mut self,
        layer_id: u32,
        to_index: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(oid) = self.active_ascii_id() else {
            return;
        };
        let Some(Payload::AsciiArtboard(mut ascii)) = self.session.document().object_payload(oid)
        else {
            return;
        };
        if ascii.reorder_layer(layer_id, to_index) {
            self.ascii.select_single_layer(oid, layer_id);
            let _ = self.session.exec(SetAsciiArtboard {
                id: oid,
                ascii,
                coalesce: false,
            });
            cx.notify();
        }
    }

    pub(crate) fn copy_active_ascii_as(
        &mut self,
        format: AsciiExportFormat,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.active_ascii_id() else {
            return;
        };
        let Some(Payload::AsciiArtboard(ascii)) = self.session.document().object_payload(id) else {
            return;
        };
        let text = ascii.export_as(format);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.show_toast(
            SnackbarKind::Info,
            format!("Copied as {}", format.label()),
            cx,
        );
    }

    pub(crate) fn flip_active_ascii(&mut self, horizontal: bool, cx: &mut Context<Self>) {
        self.edit_active_ascii(cx, |ascii| {
            if horizontal {
                ascii.flip_horizontal();
            } else {
                ascii.flip_vertical();
            }
        });
    }

    pub(crate) fn trim_active_ascii(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active_ascii_id() else {
            return;
        };
        let Some(Payload::AsciiArtboard(mut ascii)) = self.session.document().object_payload(id)
        else {
            return;
        };
        if ascii.trim_to_content(1) {
            self.ascii.selection = None;
            let _ = self.session.exec(SetAsciiArtboard {
                id,
                ascii,
                coalesce: false,
            });
            self.show_toast(SnackbarKind::Info, "Trimmed artboard to content", cx);
            cx.notify();
        }
    }

    pub(crate) fn clear_active_ascii(&mut self, cx: &mut Context<Self>) {
        self.ascii.selection = None;
        self.ascii.clear_selected_layers();
        self.edit_active_ascii(cx, |ascii| {
            ascii.layers.clear();
            let (w, h) = (ascii.grid_width, ascii.grid_height);
            if w > 0 && h > 0 {
                ascii.clear_region((0, 0), (w - 1, h - 1));
            }
        });
    }

    pub(crate) fn enter_ascii_edit_mode(&mut self, id: ObjectId) {
        if !matches!(
            self.session.document().object_payload(id),
            Some(Payload::AsciiArtboard(_))
        ) {
            return;
        }
        self.exit_path_edit();
        self.session.select_only(id);
        self.session.set_mode(EditorMode::EditAscii);
        self.session.set_tool(ToolKind::Select);
        self.drag = None;
        self.ascii.hover_cell = None;
        self.ascii.selection = None;
        self.ascii.clear_selected_layers();
        self.ascii.text_cursor = None;
        self.ascii.close_popovers();
    }

    pub(crate) fn exit_ascii_edit_mode(&mut self) {
        if self.session.context().mode() == EditorMode::EditAscii {
            self.session.set_mode(EditorMode::Object);
        }
        self.ascii.hover_cell = None;
        self.ascii.selection = None;
        self.ascii.clear_selected_layers();
        self.ascii.text_cursor = None;
        self.ascii.close_popovers();
        if matches!(self.drag, Some(Drag::AsciiEdit(_))) {
            self.drag = None;
        }
    }

    pub(super) fn begin_ascii_title_edit(
        &mut self,
        id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.active_modal().is_some() {
            return;
        }
        let Some(Payload::AsciiArtboard(ascii)) = self.session.document().object_payload(id) else {
            return;
        };
        let content = ascii.title.to_string();
        self.exit_ascii_edit_mode();
        self.start_inline_session(
            super::inline_edit::InlineEditSpec {
                id,
                target: EditTarget::AsciiTitle(id),
                content,
                select_all: true,
                single_line: true,
                tab_inserts_spaces: false,
                cancel_reverts: true,
            },
            |_, _, _, _, cx| cx.notify(),
            window,
            cx,
        );
    }

    pub(super) fn sync_ascii_metrics(&mut self, window: &mut Window) {
        if matches!(self.drag, Some(Drag::AsciiEdit(_))) {
            return;
        }
        self.session
            .sync_all_ascii_metrics(&mut GpuiTextMeasurer(window));
    }

    pub(super) fn handle_ascii_edit_mouse_down(
        &mut self,
        pointer: CanvasPointer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.active_ascii_id() else {
            self.exit_ascii_edit_mode();
            self.begin_select(pointer, window, cx);
            return;
        };
        let Some(Payload::AsciiArtboard(mut ascii)) = self.session.document().object_payload(id)
        else {
            self.exit_ascii_edit_mode();
            self.begin_select(pointer, window, cx);
            return;
        };
        let Some(layout) = ascii_artboard_layout_for(&self.session, id, &ascii) else {
            self.exit_ascii_edit_mode();
            self.begin_select(pointer, window, cx);
            return;
        };

        // Check 8 resize handles BEFORE layout.hit_test so handles resting on the outer grid border
        // never accidentally exit Edit Mode.
        if self.ascii.tool == AsciiEditTool::Select
            && let Some((oid, lid)) = self.active_single_selected_ascii_layer_id()
            && oid == id
            && let Some(layer) = ascii.layer(lid)
            && !layer.locked
            && layer.is_resizable()
            && let Some(rect) = layer.clamped_rect(ascii.grid_width, ascii.grid_height)
            && let Some(handle) = layout.hit_test_layer_handle(pointer.position, rect)
        {
            self.begin_ascii_layer_resize(id, lid, handle, window, cx);
            return;
        }

        match layout.hit_test(pointer.position) {
            None => {
                self.exit_ascii_edit_mode();
                self.begin_select(pointer, window, cx);
            }
            Some(AsciiHitZone::Header) => {
                if pointer.click_count >= 2 {
                    self.begin_ascii_title_edit(id, window, cx);
                } else {
                    self.focus.focus(window, cx);
                    cx.notify();
                }
            }
            Some(AsciiHitZone::GridCell(gx, gy)) => {
                self.focus.focus(window, cx);
                match self.ascii.tool {
                    tool @ (AsciiEditTool::Rect
                    | AsciiEditTool::Ellipse
                    | AsciiEditTool::Diamond
                    | AsciiEditTool::Line
                    | AsciiEditTool::Arrow
                    | AsciiEditTool::Table) => {
                        if !self
                            .session
                            .invoke_payload_edit(id, CommittedEdit::AsciiArtboard)
                            .is_done()
                        {
                            return;
                        }
                        let style = self.ascii.box_style;
                        let (name, kind) = match tool {
                            AsciiEditTool::Line => (
                                "Line",
                                AsciiLayerKind::Line {
                                    x0: gx as i32,
                                    y0: gy as i32,
                                    x1: gx as i32,
                                    y1: gy as i32,
                                    stroke: AsciiStroke::Box { style },
                                    elbow: false,
                                    arrow_start: false,
                                    arrow_end: false,
                                    merge_junctions: true,
                                },
                            ),
                            AsciiEditTool::Arrow => (
                                "Arrow",
                                AsciiLayerKind::Line {
                                    x0: gx as i32,
                                    y0: gy as i32,
                                    x1: gx as i32,
                                    y1: gy as i32,
                                    stroke: AsciiStroke::Box { style },
                                    elbow: true,
                                    arrow_start: false,
                                    arrow_end: true,
                                    merge_junctions: true,
                                },
                            ),
                            AsciiEditTool::Rect => (
                                "Rectangle",
                                AsciiLayerKind::Rect {
                                    x: gx as i32,
                                    y: gy as i32,
                                    width: 1,
                                    height: 1,
                                    fill: AsciiFill::None,
                                    stroke: AsciiStroke::Box { style },
                                    border_radius: u8::from(style == AsciiBoxStyle::Rounded),
                                    shadow: false,
                                    merge_junctions: true,
                                },
                            ),
                            AsciiEditTool::Ellipse => (
                                "Ellipse",
                                AsciiLayerKind::Ellipse {
                                    x: gx as i32,
                                    y: gy as i32,
                                    width: 1,
                                    height: 1,
                                    fill: AsciiFill::None,
                                    stroke: Some('o'),
                                },
                            ),
                            AsciiEditTool::Diamond => (
                                "Diamond",
                                AsciiLayerKind::Diamond {
                                    x: gx as i32,
                                    y: gy as i32,
                                    width: 1,
                                    height: 1,
                                    fill: AsciiFill::None,
                                    stroke: Some('*'),
                                },
                            ),
                            _ => (
                                "Table",
                                AsciiLayerKind::Table {
                                    x: gx as i32,
                                    y: gy as i32,
                                    width: 1,
                                    height: 1,
                                    cols: 0,
                                    rows: 0,
                                    style,
                                    fill: AsciiFill::Blank,
                                },
                            ),
                        };
                        let layer_id = ascii.add_layer(name, kind);
                        let Some(template) = ascii.layer(layer_id).cloned() else {
                            let _ = self.session.modal_cancel();
                            return;
                        };
                        self.ascii.selection = None;
                        self.ascii.select_single_layer(id, layer_id);
                        let _ = self
                            .session
                            .modal_update_payload(Payload::AsciiArtboard(ascii));
                        self.drag = Some(Drag::AsciiEdit(AsciiEditDrag {
                            id,
                            kind: AsciiEditDragKind::CreateLayer {
                                template,
                                tool,
                                start: (gx, gy),
                                dragged: false,
                            },
                        }));
                        self.ensure_drag_poll(window, cx);
                    }
                    AsciiEditTool::Text => {
                        self.ascii.selection = None;
                        if let Some(lid) = ascii.hit_test_layer(gx as i32, gy as i32)
                            && matches!(
                                ascii.layer(lid).map(|l| &l.kind),
                                Some(AsciiLayerKind::Text { .. })
                            )
                        {
                            self.ascii.select_single_layer(id, lid);
                            self.ascii.text_cursor = Some((id, gx, gy, gx));
                        } else {
                            let layer_id = ascii.add_layer(
                                "Text",
                                AsciiLayerKind::Text {
                                    x: gx as i32,
                                    y: gy as i32,
                                    width: 0,
                                    text: String::new(),
                                    align: AsciiTextAlign::Left,
                                    banner_font: None,
                                },
                            );
                            let _ = self.session.exec(SetAsciiArtboard {
                                id,
                                ascii,
                                coalesce: false,
                            });
                            self.ascii.select_single_layer(id, layer_id);
                            self.ascii.text_cursor = Some((id, gx, gy, gx));
                        }
                    }
                    AsciiEditTool::Select => {
                        self.ascii.text_cursor = None;
                        if let Some(lid) = ascii.hit_test_layer(gx as i32, gy as i32) {
                            self.ascii.selection = None;
                            if pointer.shift {
                                self.ascii.toggle_layer(id, lid);
                                cx.notify();
                                return;
                            }
                            if !self.ascii.is_layer_selected(id, lid) {
                                self.ascii.select_single_layer(id, lid);
                            }
                            let selected_ids: Vec<u32> = self
                                .ascii
                                .selected_layer_ids_for(id)
                                .iter()
                                .copied()
                                .filter(|&sel_id| {
                                    ascii.layer(sel_id).is_some_and(|l| l.visible && !l.locked)
                                })
                                .collect();
                            if pointer.click_count >= 2
                                && selected_ids.len() == 1
                                && matches!(
                                    ascii.layer(lid).map(|l| &l.kind),
                                    Some(AsciiLayerKind::Text { .. })
                                )
                            {
                                self.ascii.close_popovers();
                                self.ascii.text_popover_open = true;
                                cx.notify();
                                return;
                            }
                            if selected_ids.is_empty()
                                || !self
                                    .session
                                    .invoke_payload_edit(id, CommittedEdit::AsciiArtboard)
                                    .is_done()
                            {
                                cx.notify();
                                return;
                            }
                            self.drag = Some(Drag::AsciiEdit(AsciiEditDrag {
                                id,
                                kind: AsciiEditDragKind::MoveLayers {
                                    layer_ids: selected_ids,
                                    start_cell: (gx, gy),
                                },
                            }));
                            self.ensure_drag_poll(window, cx);
                            cx.notify();
                            return;
                        }
                        let previous = if pointer.shift {
                            self.ascii.selected_layer_ids_for(id).to_vec()
                        } else {
                            self.ascii.clear_selected_layers();
                            Vec::new()
                        };
                        self.ascii.selection = Some((id, (gx, gy), (gx, gy)));
                        self.drag = Some(Drag::AsciiEdit(AsciiEditDrag {
                            id,
                            kind: AsciiEditDragKind::MarqueeSelect {
                                start_cell: (gx, gy),
                                current_cell: (gx, gy),
                                extend: pointer.shift,
                                previous,
                            },
                        }));
                        self.ensure_drag_poll(window, cx);
                    }
                }
                cx.notify();
            }
        }
    }

    pub(super) fn begin_ascii_layer_resize(
        &mut self,
        id: ObjectId,
        layer_id: u32,
        handle: AsciiLayerHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        self.ascii.close_popovers();
        let Some(Payload::AsciiArtboard(ascii)) = self.session.document().object_payload(id) else {
            return;
        };
        let Some(layer) = ascii.layer(layer_id) else {
            return;
        };
        if layer.locked || !layer.is_resizable() {
            return;
        }
        let orig_bounds = layer.bounds();
        if !self
            .session
            .invoke_payload_edit(id, CommittedEdit::AsciiArtboard)
            .is_done()
        {
            return;
        }
        self.drag = Some(Drag::AsciiEdit(AsciiEditDrag {
            id,
            kind: AsciiEditDragKind::ResizeLayer {
                layer_id,
                handle,
                orig_bounds,
            },
        }));
        self.ensure_drag_poll(window, cx);
        cx.notify();
    }

    pub(super) fn ascii_layer_handles_stage_layer(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.session.context().mode() != EditorMode::EditAscii
            || self.inline_edit.target.is_some()
        {
            return None;
        }
        let active_resize_handle = match &self.drag {
            Some(Drag::AsciiEdit(AsciiEditDrag {
                kind: AsciiEditDragKind::ResizeLayer { handle, .. },
                ..
            })) => Some(*handle),
            _ => None,
        };
        if self.ascii.tool != AsciiEditTool::Select && active_resize_handle.is_none() {
            return None;
        }
        let (oid, ids) = self.active_selected_ascii_layer_ids()?;
        let Payload::AsciiArtboard(ascii) = self.session.document().object_payload_ref(oid)?
        else {
            return None;
        };
        let layout = ascii_artboard_layout_for(&self.session, oid, ascii)?;
        let accent = to_hsla(theme.accent);

        if ids.len() > 1 {
            let member_border = to_hsla(theme.accent.opacity(0.6));
            let mut container = div().absolute().inset_0();
            for lid in ids {
                if let Some(layer) = ascii.layer(lid)
                    && let Some(((sx, sy), (ex, ey))) =
                        layer.clamped_rect(ascii.grid_width, ascii.grid_height)
                {
                    let left = layout.body_bounds.origin.x + layout.cell_width * sx as f32;
                    let top = layout.body_bounds.origin.y + layout.cell_height * sy as f32;
                    let w = layout.cell_width * (ex - sx + 1) as f32;
                    let h = layout.cell_height * (ey - sy + 1) as f32;
                    container = container.child(
                        div()
                            .absolute()
                            .left(left)
                            .top(top)
                            .w(w)
                            .h(h)
                            .border_1()
                            .border_color(member_border),
                    );
                }
            }
            return Some(container.into_any_element());
        }

        let lid = ids[0];
        let layer = ascii.layer(lid)?;
        if layer.locked || !layer.is_resizable() {
            return None;
        }
        let rect = layer.clamped_rect(ascii.grid_width, ascii.grid_height)?;

        let accent_hover = to_hsla(theme.accent.opacity(0.2));
        let handle_fill = to_hsla(theme.panel.bg);
        let hitbox = px(16.0);
        let half = hitbox * 0.5;
        let view = cx.entity();

        let mut container = div().absolute().inset_0();
        for (idx, (handle, center)) in layout.layer_handle_points(rect).into_iter().enumerate() {
            let is_active = active_resize_handle == Some(handle);
            let view = view.clone();
            let square = div()
                .w(px(8.0))
                .h(px(8.0))
                .rounded(px(1.5))
                .bg(if is_active { accent } else { handle_fill })
                .border(px(1.5))
                .border_color(accent);
            container = container.child(
                div()
                    .id(SharedString::from(format!(
                        "ascii-layer-handle-{lid}-{idx}"
                    )))
                    .absolute()
                    .left(center.x - half)
                    .top(center.y - half)
                    .w(hitbox)
                    .h(hitbox)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor(handle.cursor())
                    .when(!is_active, |el| {
                        el.hover(move |style| style.rounded(px(4.0)).bg(accent_hover))
                    })
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        view.update(cx, |this, cx| {
                            this.begin_ascii_layer_resize(oid, lid, handle, window, cx);
                        });
                    })
                    .child(square),
            );
        }
        Some(container.into_any_element())
    }

    pub(super) fn update_ascii_edit_drag(&mut self, screen: Vec2) {
        let Some(Drag::AsciiEdit(mut drag)) = self.drag.take() else {
            return;
        };
        let baseline = match self.session.modal_payload_baseline() {
            Some((id, Payload::AsciiArtboard(ascii))) if id == drag.id => ascii.clone(),
            _ => {
                let Some(Payload::AsciiArtboard(ascii)) =
                    self.session.document().object_payload(drag.id)
                else {
                    self.drag = Some(Drag::AsciiEdit(drag));
                    return;
                };
                ascii
            }
        };
        let Some(layout) = ascii_artboard_layout_for(&self.session, drag.id, &baseline) else {
            self.drag = Some(Drag::AsciiEdit(drag));
            return;
        };
        let pt = point(px(screen.x), px(screen.y));
        let Some(cur) = layout.cell_clamped(pt) else {
            self.drag = Some(Drag::AsciiEdit(drag));
            return;
        };
        self.ascii.hover_cell = Some((drag.id, cur));

        match &mut drag.kind {
            AsciiEditDragKind::CreateLayer {
                template,
                tool,
                start,
                dragged,
            } => {
                if cur != *start {
                    *dragged = true;
                }
                let mut preview = baseline.clone();
                preview.ensure_legacy_paint_layer();
                let mut layer = template.clone();
                let sx = start.0 as i32;
                let sy = start.1 as i32;
                let cx_i = cur.0 as i32;
                let cy_i = cur.1 as i32;
                match tool {
                    AsciiEditTool::Line | AsciiEditTool::Arrow => {
                        if let AsciiLayerKind::Line { x0, y0, x1, y1, .. } = &mut layer.kind {
                            *x0 = sx;
                            *y0 = sy;
                            *x1 = cx_i;
                            *y1 = cy_i;
                        }
                    }
                    _ => {
                        let min_x = sx.min(cx_i);
                        let min_y = sy.min(cy_i);
                        let bw = (sx.max(cx_i) - min_x + 1).max(1) as usize;
                        let bh = (sy.max(cy_i) - min_y + 1).max(1) as usize;
                        layer.set_bounds(min_x, min_y, bw, bh);
                    }
                }
                preview.next_layer_id = preview.next_layer_id.max(layer.id + 1);
                preview.layers.push(layer);
                preview.recompute_cells();
                let _ = self
                    .session
                    .modal_update_payload(Payload::AsciiArtboard(preview));
            }
            AsciiEditDragKind::MoveLayers {
                layer_ids,
                start_cell,
            } => {
                let dx = cur.0 as i32 - start_cell.0 as i32;
                let dy = cur.1 as i32 - start_cell.1 as i32;
                let mut preview = baseline.clone();
                let mut moved = false;
                for &lid in layer_ids.iter() {
                    if let Some(layer) = preview.layer_mut(lid) {
                        layer.translate(dx, dy);
                        moved = true;
                    }
                }
                if moved {
                    preview.recompute_cells();
                }
                let _ = self
                    .session
                    .modal_update_payload(Payload::AsciiArtboard(preview));
            }
            AsciiEditDragKind::MarqueeSelect {
                start_cell,
                current_cell,
                extend,
                previous,
            } => {
                *current_cell = cur;
                self.ascii.selection = Some((drag.id, *start_cell, cur));
                let min_x = start_cell.0.min(cur.0) as i32;
                let max_x = start_cell.0.max(cur.0) as i32;
                let min_y = start_cell.1.min(cur.1) as i32;
                let max_y = start_cell.1.max(cur.1) as i32;
                let hit_ids = baseline.layers_in_rect(min_x, min_y, max_x, max_y);
                let next_ids = if *extend {
                    let mut combined = previous.clone();
                    for lid in hit_ids {
                        if !combined.contains(&lid) {
                            combined.push(lid);
                        }
                    }
                    combined
                } else {
                    hit_ids
                };
                self.ascii.select_layers(drag.id, next_ids);
            }
            AsciiEditDragKind::ResizeLayer {
                layer_id,
                handle,
                orig_bounds,
            } => {
                let Some((col_edge, row_edge)) = layout.grid_line_clamped(pt) else {
                    self.drag = Some(Drag::AsciiEdit(drag));
                    return;
                };
                let (ox, oy, ow, oh) = *orig_bounds;
                let mut left = ox;
                let mut top = oy;
                let mut right = ox + ow as i32;
                let mut bottom = oy + oh as i32;
                match handle {
                    AsciiLayerHandle::TopLeft => {
                        left = col_edge;
                        top = row_edge;
                    }
                    AsciiLayerHandle::Top => {
                        top = row_edge;
                    }
                    AsciiLayerHandle::TopRight => {
                        right = col_edge;
                        top = row_edge;
                    }
                    AsciiLayerHandle::Right => {
                        right = col_edge;
                    }
                    AsciiLayerHandle::BottomRight => {
                        right = col_edge;
                        bottom = row_edge;
                    }
                    AsciiLayerHandle::Bottom => {
                        bottom = row_edge;
                    }
                    AsciiLayerHandle::BottomLeft => {
                        left = col_edge;
                        bottom = row_edge;
                    }
                    AsciiLayerHandle::Left => {
                        left = col_edge;
                    }
                }
                let gw = layout.grid_width as i32;
                let gh = layout.grid_height as i32;
                let max_x = (gw - 1).max(0);
                let max_y = (gh - 1).max(0);
                let nx = left.min(right).clamp(0, max_x);
                let ny = top.min(bottom).clamp(0, max_y);
                let nw = (right - left)
                    .unsigned_abs()
                    .max(1)
                    .min((gw - nx).max(1) as u32) as usize;
                let nh = (bottom - top)
                    .unsigned_abs()
                    .max(1)
                    .min((gh - ny).max(1) as u32) as usize;
                let mut preview = baseline.clone();
                if let Some(layer) = preview.layer_mut(*layer_id) {
                    layer.set_bounds(nx, ny, nw, nh);
                    preview.recompute_cells();
                }
                let _ = self
                    .session
                    .modal_update_payload(Payload::AsciiArtboard(preview));
            }
        }
        self.drag = Some(Drag::AsciiEdit(drag));
    }

    pub(super) fn finish_ascii_edit_drag(&mut self, drag: AsciiEditDrag) {
        if matches!(drag.kind, AsciiEditDragKind::MarqueeSelect { .. }) {
            self.ascii.selection = None;
            return;
        }
        if let AsciiEditDragKind::CreateLayer {
            template,
            tool,
            start,
            dragged,
        } = &drag.kind
        {
            if !dragged
                && let Some(Payload::AsciiArtboard(mut ascii)) =
                    self.session.document().object_payload(drag.id)
            {
                let gw = ascii.grid_width;
                let sx = start.0 as i32;
                let sy = start.1 as i32;
                if let Some(layer) = ascii.layer_mut(template.id) {
                    match tool {
                        AsciiEditTool::Rect => layer.set_bounds(sx, sy, 12, 5),
                        AsciiEditTool::Ellipse => layer.set_bounds(sx, sy, 12, 6),
                        AsciiEditTool::Diamond => layer.set_bounds(sx, sy, 9, 5),
                        AsciiEditTool::Table => layer.set_bounds(sx, sy, 13, 5),
                        AsciiEditTool::Line | AsciiEditTool::Arrow => {
                            if let AsciiLayerKind::Line { x0, y0, x1, y1, .. } = &mut layer.kind {
                                *x0 = sx;
                                *y0 = sy;
                                *x1 = (sx + 7).min(gw.saturating_sub(1) as i32);
                                *y1 = sy;
                            }
                        }
                        _ => {}
                    }
                    ascii.recompute_cells();
                    let _ = self
                        .session
                        .modal_update_payload(Payload::AsciiArtboard(ascii));
                }
            }
            if self.session.active_modal() == Some(ModalKind::PayloadEdit) {
                let _ = self.session.modal_confirm();
            }
            self.ascii.tool = AsciiEditTool::Select;
            return;
        }
        if self.session.active_modal() == Some(ModalKind::PayloadEdit) {
            let _ = self.session.modal_confirm();
        }
    }

    pub(super) fn handle_ascii_edit_key(
        &mut self,
        ev: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.session.context().mode() != EditorMode::EditAscii
            || self.inline_edit.target.is_some()
            || self.ascii.image_modal.is_some()
            || self.ascii.stamps_modal_open
            || self.ascii.text_popover_open
        {
            return false;
        }
        let mods = ev.keystroke.modifiers;
        let ctrl = mods.control || mods.platform;
        let key = ev.keystroke.key.as_str();
        if matches!(key, "escape" | "tab")
            || (ctrl && matches!(key, "z" | "y" | "s" | "o" | "n" | "w" | "q"))
        {
            return false;
        }
        let Some(id) = self.active_ascii_id() else {
            return false;
        };
        let Some(Payload::AsciiArtboard(mut ascii)) = self.session.document().object_payload(id)
        else {
            return false;
        };

        if ctrl {
            match key {
                "c" => {
                    cx.write_to_clipboard(ClipboardItem::new_string(ascii.copy_text_raw()));
                    self.show_toast(SnackbarKind::Info, "Copied ASCII artboard", cx);
                    return true;
                }
                "d" => {
                    if let Some((oid, _)) = self.active_selected_ascii_layer_ids()
                        && oid == id
                    {
                        self.duplicate_selected_ascii_layer(cx);
                        return true;
                    }
                    return false;
                }
                _ => return false,
            }
        }

        if self.ascii.tool == AsciiEditTool::Text
            && let Some((oid, lid)) = self.active_single_selected_ascii_layer_id()
            && oid == id
            && matches!(
                ascii.layer(lid).map(|l| &l.kind),
                Some(AsciiLayerKind::Text { .. })
            )
        {
            let mut changed = false;
            match key {
                "enter" | "return" => {
                    if let Some(AsciiLayerKind::Text { text, .. }) =
                        ascii.layer_mut(lid).map(|l| &mut l.kind)
                    {
                        text.push('\n');
                        changed = true;
                    }
                }
                "backspace" => {
                    if let Some(AsciiLayerKind::Text { text, .. }) =
                        ascii.layer_mut(lid).map(|l| &mut l.kind)
                    {
                        changed = text.pop().is_some();
                    }
                }
                _ if !mods.alt => {
                    let ch = ev
                        .keystroke
                        .key_char
                        .as_deref()
                        .and_then(|s| s.chars().next())
                        .or_else(|| (key == "space").then_some(' '));
                    if let Some(ch) = ch
                        && !ch.is_control()
                        && let Some(AsciiLayerKind::Text { text, .. }) =
                            ascii.layer_mut(lid).map(|l| &mut l.kind)
                    {
                        text.push(ch);
                        changed = true;
                    } else {
                        return false;
                    }
                }
                _ => return false,
            }
            if changed {
                ascii.recompute_cells();
                let _ = self.session.exec(SetAsciiArtboard {
                    id,
                    ascii,
                    coalesce: true,
                });
                cx.notify();
            }
            return true;
        }

        if let Some((oid, _)) = self.active_selected_ascii_layer_ids()
            && oid == id
            && self.ascii.tool != AsciiEditTool::Text
        {
            match key {
                "delete" | "backspace" => {
                    self.delete_selected_ascii_layer(cx);
                    return true;
                }
                "left" | "right" | "up" | "down" => {
                    let step = if mods.shift { 4i32 } else { 1i32 };
                    let (dx, dy) = match key {
                        "left" => (-step, 0),
                        "right" => (step, 0),
                        "up" => (0, -step),
                        _ => (0, step),
                    };
                    self.edit_selected_ascii_layer(true, cx, |layer| {
                        layer.translate(dx, dy);
                    });
                    return true;
                }
                "[" => {
                    self.move_selected_ascii_layer_z(-1, cx);
                    return true;
                }
                "]" => {
                    self.move_selected_ascii_layer_z(1, cx);
                    return true;
                }
                _ => {}
            }
        }

        if !mods.alt && !mods.control && !mods.platform {
            let next_tool = match key {
                "v" => Some(AsciiEditTool::Select),
                "r" => Some(AsciiEditTool::Rect),
                "o" => Some(AsciiEditTool::Ellipse),
                "d" => Some(AsciiEditTool::Diamond),
                "l" => Some(AsciiEditTool::Line),
                "a" => Some(AsciiEditTool::Arrow),
                "t" => Some(AsciiEditTool::Text),
                _ => None,
            };
            if let Some(tool) = next_tool {
                self.ascii.tool = tool;
                self.ascii.close_popovers();
                if tool != AsciiEditTool::Text {
                    self.ascii.text_cursor = None;
                }
                cx.notify();
                return true;
            }
        }

        false
    }
}
