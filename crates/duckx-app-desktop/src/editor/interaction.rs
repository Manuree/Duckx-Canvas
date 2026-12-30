//! Canvas pointer, selection, marquee, drag, gesture, and escape handling.

use super::*;

impl Editor {
    pub(super) fn on_pointer(
        &mut self,
        pointer: CanvasPointer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let screen = Vec2::new(pointer.position.x.as_f32(), pointer.position.y.as_f32());
        self.last_cursor_screen = Some(screen);
        if self.prompt_palette.is_picking() {
            if pointer.button == PointerButton::Secondary {
                self.cancel_prompt_palette_pick(window, cx);
                return;
            }
            if pointer.button == PointerButton::Primary {
                self.complete_prompt_palette_pick(
                    pointer.hit.as_deref(),
                    screen,
                    pointer.shift || window.modifiers().shift,
                    window,
                    cx,
                );
                return;
            }
        }
        if self.ai_nodes.is_picking() {
            if pointer.button == PointerButton::Secondary {
                self.cancel_prompt_node_pick(cx);
                return;
            }
            if pointer.button == PointerButton::Primary {
                self.complete_prompt_node_pick(
                    pointer.hit.as_deref(),
                    screen,
                    pointer.shift || window.modifiers().shift,
                    cx,
                );
                return;
            }
        }
        if self.place_search.is_open() {
            self.close_place_search(window, cx);
            return;
        }
        if self.nodes.output_place.is_some() {
            if pointer.button == PointerButton::Secondary {
                self.cancel_output_image_place();
                cx.notify();
                return;
            }
            if pointer.button == PointerButton::Primary {
                self.complete_output_image_place(screen, cx);
                return;
            }
        }
        if self.nodes.wire_duplicate.is_some() {
            if pointer.button == PointerButton::Secondary {
                self.cancel_wire_duplicate();
                cx.notify();
                return;
            }
            if pointer.button == PointerButton::Primary {
                self.commit_wire_duplicate(screen, window, cx);
                return;
            }
        }
        if self.custom_svg.is_placing() {
            if pointer.button == PointerButton::Secondary {
                self.custom_svg.placing = None;
                cx.notify();
                return;
            }
            if pointer.button == PointerButton::Primary {
                self.complete_svg_place(screen, pointer.shift, cx);
                return;
            }
        }
        if self.custom_png.is_placing() {
            if pointer.button == PointerButton::Secondary {
                self.custom_png.placing = None;
                cx.notify();
                return;
            }
            if pointer.button == PointerButton::Primary {
                self.complete_png_place(screen, pointer.shift, cx);
                return;
            }
        }
        if self.emoji.is_placing() {
            if pointer.button == PointerButton::Secondary {
                self.emoji.placing = None;
                cx.notify();
                return;
            }
            if pointer.button == PointerButton::Primary {
                self.complete_emoji_place(screen, pointer.shift, cx);
                return;
            }
        }
        if self.palette_library.is_placing() {
            if pointer.button == PointerButton::Secondary {
                self.palette_library.placing = None;
                cx.notify();
                return;
            }
            if pointer.button == PointerButton::Primary {
                self.complete_palette_place(screen, pointer.shift, cx);
                return;
            }
        }
        if !self.nodes.flow.is_idle() {
            if pointer.button == PointerButton::Secondary {
                self.nodes.flow.cancel();
                self.nodes.place_picker = None;
                self.nodes.hover_target = None;
                cx.notify();
                return;
            }
            if self.nodes.flow.is_carrying() {
                if let Some(id) = pointer.hit.as_deref().and_then(parse_object_key) {
                    self.handle_carrying_wire_click_object(id, cx);
                } else {
                    self.open_wire_place_picker(pointer.position, screen, cx);
                }
                return;
            }
            self.nodes.flow.cancel();
            cx.notify();
            return;
        }
        if pointer.button == PointerButton::Secondary {
            self.scheduled.view_menu = None;
            self.scheduled.color_picker = None;
            if pointer.hit.is_none()
                && self.themes.show_node_wires
                && self.session.document().connection_count() > 0
                && self.session.context().mode() == EditorMode::Object
            {
                let mode = if pointer.shift || window.modifiers().shift {
                    super::nodes::WireSlashMode::Reroute
                } else {
                    super::nodes::WireSlashMode::Cut
                };
                self.nodes.wire_cut = Some(gpui_duckx::NodeWireCut::new(pointer.position));
                self.nodes.hovered_wire = None;
                self.drag = Some(Drag::WireCut {
                    button: PointerButton::Secondary,
                    mode,
                    start_pointer: pointer,
                });
                self.ensure_drag_poll(window, cx);
                cx.notify();
                return;
            }
            self.open_menu(pointer, window, cx);
            return;
        }
        self.menu = None;
        self.bento.popover_open = false;
        self.bento.session = None;
        self.scheduled.view_menu = None;
        self.scheduled.color_picker = None;
        self.nodes.close_popovers();
        self.embed_link.close_popovers();
        self.embed_link.hovered_object = None;
        self.embed_link.badge_hovered = false;
        let viewport = self.session.context().viewport();
        let world = viewport.screen_to_world(screen);
        if self.inline_edit.target.is_some() {
            self.finish_text_edit(window, cx);
        }
        self.session.break_text_burst();
        if pointer.button == PointerButton::Primary && self.rect_bounds.is_some() {
            self.commit_rectangle_from_bounds(cx);
            return;
        }
        if self.polygon_pending.is_some() {
            self.apply_polygon_pending();
            cx.notify();
            return;
        }
        if self.session.context().mode() == EditorMode::EditPath {
            self.edit_pointer(pointer, window, cx);
            return;
        }
        let screen = Vec2::new(pointer.position.x.as_f32(), pointer.position.y.as_f32());
        match self.session.context().tool() {
            ToolKind::Rectangle => {
                self.begin_box_draft(DraftKind::Rectangle, screen, pointer.shift, window, cx)
            }
            ToolKind::Ellipse => {
                self.begin_box_draft(DraftKind::Ellipse, screen, pointer.shift, window, cx)
            }
            ToolKind::Polygon => {
                self.begin_box_draft(DraftKind::Polygon, screen, pointer.shift, window, cx)
            }
            ToolKind::Line => {
                self.begin_line_draft(false, screen, world, pointer.shift, window, cx)
            }
            ToolKind::Arrow => {
                self.begin_line_draft(true, screen, world, pointer.shift, window, cx)
            }
            ToolKind::Path => self.pen_down(pointer, world, window.modifiers().control, window, cx),
            ToolKind::Image => self.prompt_image(world, window.modifiers().control, window, cx),
            ToolKind::Text => {
                self.begin_box_draft(DraftKind::Text, screen, pointer.shift, window, cx)
            }
            ToolKind::Code => {
                self.begin_box_draft(DraftKind::Code, screen, pointer.shift, window, cx)
            }
            ToolKind::Markdown => {
                self.begin_box_draft(DraftKind::Markdown, screen, pointer.shift, window, cx)
            }
            ToolKind::TodoList => {
                self.begin_box_draft(DraftKind::TodoList, screen, pointer.shift, window, cx)
            }
            ToolKind::ScheduledTasks => {
                self.begin_box_draft(DraftKind::ScheduledTasks, screen, pointer.shift, window, cx)
            }
            ToolKind::AsciiArtboard => {
                self.begin_box_draft(DraftKind::AsciiArtboard, screen, pointer.shift, window, cx)
            }
            ToolKind::ComicGrid => {
                self.begin_box_draft(DraftKind::ComicGrid, screen, pointer.shift, window, cx)
            }
            ToolKind::CopyFiles => {
                self.begin_box_draft(DraftKind::CopyFiles, screen, pointer.shift, window, cx)
            }
            ToolKind::Frame => {
                self.begin_box_draft(DraftKind::Frame, screen, pointer.shift, window, cx)
            }
            ToolKind::Bookmark => {
                if let Some(id) = pointer.hit.as_deref().and_then(parse_object_key) {
                    self.set_tool("select", window, cx);
                    self.session.select_only(id);
                    cx.notify();
                } else {
                    self.add_bookmark_at(world, window, cx);
                }
            }
            ToolKind::ColorPalette => {
                if let Some(id) = pointer.hit.as_deref().and_then(parse_object_key) {
                    self.set_tool("select", window, cx);
                    self.session.select_only(id);
                    cx.notify();
                } else {
                    self.add_color_palette_at(world, window, cx);
                }
            }
            ToolKind::Node => {
                self.handle_node_tool_pointer(pointer, window, cx);
            }
            ToolKind::Flow => self.flow_pointer_down(world, window, cx),
            ToolKind::Draw => match self.draw_tool_mode {
                DrawToolMode::Pen => self.begin_ink_stroke(world, window, cx),
                DrawToolMode::Eraser => self.begin_ink_erase(world, window, cx),
            },
            ToolKind::Select => {
                if self.try_flow_select_down(world, screen, pointer.click_count, window, cx) {
                    return;
                }
                let alt_down = pointer.alt || window.modifiers().alt;
                if self.try_gradient_or_picker_select_down(screen, alt_down, window, cx) {
                    return;
                }
                if self.session.context().mode() == EditorMode::EditAscii {
                    self.handle_ascii_edit_mouse_down(pointer, window, cx);
                    return;
                }
                if self.session.context().mode() == EditorMode::EditComicGrid {
                    if self.comic.pending_image_pick
                        && self.try_pick_comic_panel_image(pointer.clone(), cx)
                    {
                        return;
                    }
                    if self.try_begin_comic_interaction(pointer.clone(), cx) {
                        self.ensure_drag_poll(window, cx);
                        return;
                    }
                    if self.try_pick_comic_panel_image(pointer.clone(), cx) {
                        return;
                    }
                    self.exit_comic_edit_mode();
                }
                if self.session.context().mode() == EditorMode::EditPath
                    && self.path_edit.tool != PathEditTool::Select
                {
                    self.pen_edit_click(pointer, world, window.modifiers().control, window, cx);
                    return;
                }
                let alt = pointer.alt || window.modifiers().alt;
                if let Some(raw_id) = pointer.hit.as_deref().and_then(parse_object_key) {
                    let doc = self.session.document();
                    let resolved = resolve_in_scope(doc, raw_id, self.session.isolated_group());
                    if let Some(target_id) = resolved {
                        if is_group(doc, target_id) || is_node_group(doc, target_id) {
                            if pointer.click_count >= 2 && !alt && !pointer.shift {
                                self.enter_group_level(target_id, Some(raw_id), window, cx);
                                return;
                            }
                        } else if !alt
                            && self.try_interactive_card_pointer_down(
                                target_id,
                                pointer.position,
                                pointer.shift,
                                alt,
                                pointer.click_count,
                                window,
                                cx,
                            )
                        {
                            return;
                        }
                    }
                }
                self.begin_select(pointer, window, cx);
            }
            _ => {}
        }
    }

    pub(super) fn begin_select(
        &mut self,
        pointer: CanvasPointer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let screen = Vec2::new(pointer.position.x.as_f32(), pointer.position.y.as_f32());
        let alt = pointer.alt || window.modifiers().alt;
        if let Some(id) = pointer.hit.as_deref().and_then(parse_object_key) {
            self.nodes.hovered_wire = None;
            let doc = self.session.document();
            let resolved = resolve_in_scope(doc, id, self.session.isolated_group());
            if let Some(target_id) = resolved
                && (is_group(doc, target_id) || is_node_group(doc, target_id))
                && pointer.click_count >= 2
                && !pointer.shift
                && !alt
            {
                self.enter_group_level(target_id, Some(id), window, cx);
                return;
            }
            if self.arm_object_drag(id, pointer.shift, alt, screen) {
                if self.drag.is_some() {
                    self.ensure_drag_poll(window, cx);
                }
                cx.notify();
            }
            return;
        }
        if let Some(wire_id) = self.hit_test_wire(screen) {
            if pointer.shift {
                let world = self.session.context().viewport().screen_to_world(screen);
                if self
                    .place_node_on_wire(duckx_core::NodeKind::Reroute, world, wire_id, cx)
                    .is_some()
                {
                    return;
                }
            }
            self.cut_wire(wire_id, cx);
            return;
        }
        if self.session.isolated_group().is_some()
            && pointer.click_count >= 2
            && !pointer.shift
            && !alt
        {
            self.exit_group_level(cx);
            return;
        }
        self.nodes.hovered_wire = None;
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
        self.ensure_drag_poll(window, cx);
        cx.notify();
    }

    /// Shift toggles membership unless Alt is held to duplicate-drag.
    /// A plain click keeps a group when the object is already in it.
    /// Returns whether a translate may start.
    pub(super) fn arm_object_drag(
        &mut self,
        id: ObjectId,
        shift: bool,
        alt: bool,
        screen: Vec2,
    ) -> bool {
        // Resolve the hit object at the active group scope (outermost group when at
        // top level, or direct child of `isolated_group` when editing inside a group).
        let Some(id) = resolve_in_scope(self.session.document(), id, self.session.isolated_group())
        else {
            return false;
        };
        let key_candidate = (!alt
            && !shift
            && self.session.selection().len() >= 2
            && self.session.selection().contains(id))
        .then_some(id);
        let keep = if alt {
            if self.session.selection().contains(id) {
                true
            } else {
                self.session.select_only(id)
            }
        } else if shift {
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
                duplicate: alt,
                key_candidate,
            }))
        } else {
            None
        };
        true
    }

    pub(super) fn apply_marquee(&mut self, marquee: MarqueeDrag) {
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
        let hits = duckx_core::select_in_scope(
            self.session.document(),
            self.session.document().query_viewport(bounds),
            self.session.isolated_group(),
        );
        if marquee.extend {
            self.session.select_extend(hits);
        } else {
            self.session.select_set(hits);
        }
    }

    pub(super) fn marquee_bounds(&self) -> Option<Bounds<Pixels>> {
        let (anchor, current) = match self.drag.as_ref()? {
            Drag::Marquee(marquee) => (marquee.anchor, marquee.current),
            Drag::PointMarquee {
                anchor, current, ..
            } => (*anchor, *current),
            _ => return None,
        };
        Some(screen_bounds(anchor, current))
    }

    pub(super) fn delete_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.crop.is_open() {
            return;
        }
        if self.polygon_pending.take().is_some() {
            self.focus.focus(window, cx);
            cx.notify();
            return;
        }
        if self.undo_pen_point() {
            cx.notify();
            return;
        }
        if self.session.context().mode() == EditorMode::EditAscii {
            if let Some((sid, a, b)) = self.ascii.selection
                && Some(sid) == self.active_ascii_id()
                && let Some(Payload::AsciiArtboard(mut ascii)) =
                    self.session.document().object_payload(sid)
            {
                if ascii.clear_region(a, b) {
                    let _ = self.session.exec(SetAsciiArtboard {
                        id: sid,
                        ascii,
                        coalesce: false,
                    });
                }
                cx.notify();
            }
            return;
        }
        if self.session.context().mode() == EditorMode::EditPath {
            let _ = self.delete_path_point();
            cx.notify();
            return;
        }
        if self.delete_selected_comic_cut(cx) {
            return;
        }
        if self.delete_selected_gradient_stop(cx) {
            return;
        }
        if self.inline_edit.target.is_some() {
            self.finish_text_edit(window, cx);
        }
        if self.session.active_modal().is_some() {
            return;
        }
        self.drag = None;
        self.scheduled.view_menu = None;
        self.scheduled.color_picker = None;
        let _ = self.session.exec(DeleteObjects);
        self.sync_copy_files_after_document_mutation();
        self.reconcile_pip_windows(cx);
        cx.notify();
    }

    pub(super) fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cancel_gradient_gesture() {
            cx.notify();
            return;
        }
        if self.cancel_flow_gesture() {
            cx.notify();
            return;
        }
        if self.crop.is_open() {
            self.cancel_crop();
            cx.notify();
            return;
        }
        if self.doc_io.file_op.is_some() {
            return;
        }
        if self.chrome.new_doc_modal_open {
            self.chrome.new_doc_modal_open = false;
            cx.notify();
            return;
        }
        if self.chrome.open_doc_modal_open {
            self.chrome.open_doc_modal_open = false;
            cx.notify();
            return;
        }
        if self.frame_sync.cancel_pending_append() {
            cx.notify();
            return;
        }
        if self.package_recovery.open {
            self.close_package_recovery_modal(cx);
            return;
        }
        if self.text_translate.modal_open {
            self.close_text_translate_modal(cx);
            return;
        }
        if self.text_extract.modal_target.is_some() {
            self.close_text_extract_modal(cx);
            return;
        }
        if self.prompt_palette.is_picking() {
            self.cancel_prompt_palette_pick(window, cx);
            return;
        }
        if self.ai_nodes.attach_popover.take().is_some() {
            cx.notify();
            return;
        }
        if self.ai_nodes.is_picking() {
            self.cancel_prompt_node_pick(cx);
            return;
        }
        if self.place_search.is_open() {
            self.close_place_search(window, cx);
            return;
        }
        if self.copy_files.modal.as_ref().is_some_and(|modal| {
            modal.row_context_menu.is_some()
                || modal.path_context_menu.is_some()
                || modal.status_legend_side.is_some()
        }) {
            self.copy_files_modal_close_overlays();
            cx.notify();
            return;
        }
        if self
            .copy_files
            .modal
            .as_ref()
            .is_some_and(|modal| !modal.headless)
        {
            self.close_copy_files_modal(window, cx);
            return;
        }
        if self.styles.preset_context_menu.take().is_some() {
            cx.notify();
            return;
        }
        if self.embed_link.open_for.is_some() {
            self.cancel_embed_link_popover(window, cx);
            return;
        }
        if self.styles.presets_open {
            self.styles.presets_open = false;
            cx.notify();
            return;
        }
        if self.nodes.param_context_menu.take().is_some() {
            cx.notify();
            return;
        }
        if self.custom_svg.is_modal_open() {
            self.close_svg_name_modal(window, cx);
            return;
        }
        if self.custom_svg.context_menu.take().is_some() {
            cx.notify();
            return;
        }
        if self.palette_library.is_modal_open() {
            self.close_palette_name_modal(window, cx);
            return;
        }
        if self.palette_library.context_menu.take().is_some() {
            cx.notify();
            return;
        }
        if self.menu.take().is_some() {
            cx.notify();
            return;
        }
        if self.polygon_pending.is_some() {
            self.apply_polygon_pending();
            cx.notify();
            return;
        }
        if self.path_edit.round_open
            || self.path_edit.point_tools_open
            || self.path_edit.reshape_tools_open
            || self.path_edit.align_open
        {
            self.path_edit.round_open = false;
            self.path_edit.point_tools_open = false;
            self.path_edit.reshape_tools_open = false;
            self.path_edit.align_open = false;
            cx.notify();
            return;
        }
        if self.snap.options_open {
            self.snap.options_open = false;
            cx.notify();
            return;
        }
        if self.stroke_dash_open.take().is_some() {
            cx.notify();
            return;
        }
        if self.picker.take().is_some() {
            self.gradient_edit.selected_stop = None;
            cx.notify();
            return;
        }
        if self.text_bar.popover_open || self.text_bar.background_open {
            self.text_bar.close_popovers();
            cx.notify();
            return;
        }
        if self.cancel_output_image_place() {
            cx.notify();
            return;
        }
        if self.cancel_wire_duplicate() {
            cx.notify();
            return;
        }
        if self.custom_svg.menu_open || self.custom_png.menu_open {
            self.custom_svg.close_popovers();
            self.custom_png.close_popovers();
            cx.notify();
            return;
        }
        if self.custom_svg.placing.take().is_some()
            || self.custom_png.placing.take().is_some()
            || self.palette_library.placing.take().is_some()
            || self.emoji.placing.take().is_some()
        {
            cx.notify();
            return;
        }
        if self.nodes.place_picker.take().is_some() {
            cx.notify();
            return;
        }
        if self.nodes.wire_move_picker.take().is_some() {
            cx.notify();
            return;
        }
        if matches!(self.drag, Some(Drag::WireSocket(_))) {
            self.drag = None;
            self.nodes.hover_target = None;
            cx.notify();
            return;
        }
        if self.nodes.open_category.take().is_some()
            || std::mem::take(&mut self.nodes.addons_menu_open)
            || self.nodes.output_popover.take().is_some()
            || self.nodes.model_info_popover.take().is_some()
            || self.nodes.wire_cut.take().is_some()
            || self.nodes.flow.cancel()
        {
            if matches!(self.drag, Some(Drag::WireCut { .. })) {
                self.drag = None;
            }
            cx.notify();
            return;
        }
        if self.session.context().tool() == ToolKind::Node
            && self.nodes.tool_mode != super::nodes::NodeToolMode::Idle
        {
            self.nodes.tool_mode = super::nodes::NodeToolMode::Idle;
            self.nodes.pending_custom_node = None;
            cx.notify();
            return;
        }
        if self.scheduled.view_menu.take().is_some() || self.scheduled.color_picker.take().is_some()
        {
            cx.notify();
            return;
        }
        if self.ascii.image_modal.is_some() {
            self.ascii.image_modal = None;
            cx.notify();
            return;
        }
        if self.ascii.stamps_modal_open {
            self.ascii.stamps_modal_open = false;
            cx.notify();
            return;
        }
        if self.ascii.fill_popover_open
            || self.ascii.stroke_popover_open
            || self.ascii.text_popover_open
            || self.ascii.transform_popover_open
            || self.ascii.export_popover_open
        {
            self.ascii.fill_popover_open = false;
            self.ascii.stroke_popover_open = false;
            self.ascii.text_popover_open = false;
            self.ascii.transform_popover_open = false;
            self.ascii.export_popover_open = false;
            cx.notify();
            return;
        }
        if self.session.context().mode() == EditorMode::EditAscii
            && self.ascii.clear_selected_layers()
        {
            cx.notify();
            return;
        }
        if self.path_edit.layer_open {
            self.path_edit.layer_open = false;
            cx.notify();
            return;
        }
        if self.comic.layout_popover_open {
            self.comic.layout_popover_open = false;
            cx.notify();
            return;
        }
        if self.comic.pending_image_pick {
            self.comic.pending_image_pick = false;
            cx.notify();
            return;
        }
        if self.bento.popover_open {
            self.close_bento_arrange_popover(cx);
            return;
        }
        if self.align.popover_open {
            self.align.popover_open = false;
            cx.notify();
            return;
        }
        if self.cancel_rectangle_from_bounds() {
            cx.notify();
            return;
        }
        if self.inline_edit.target.is_some() {
            self.finish_text_edit(window, cx);
            return;
        }
        if self.session.active_modal().is_some() {
            let _ = self.session.modal_cancel();
            self.drag = None;
            self.last_drag_sample = None;
            if cx.has_global::<ActiveColorDrop>() {
                cx.remove_global::<ActiveColorDrop>();
            }
            self.end_snap();
            cx.notify();
            return;
        }
        if let Some(Drag::Marquee(marquee)) = self.drag.take() {
            self.session.select_set(marquee.previous);
            cx.notify();
            return;
        }
        if matches!(
            self.drag,
            Some(Drag::BoxDraft(_))
                | Some(Drag::Point(_))
                | Some(Drag::PointTransform(_))
                | Some(Drag::PointMarquee { .. })
                | Some(Drag::Round { .. })
                | Some(Drag::Ink(_))
                | Some(Drag::InkErase)
                | Some(Drag::LineDraft(_))
                | Some(Drag::TodoTaskReorder(_))
                | Some(Drag::PaletteSwatchColor(_))
                | Some(Drag::PaletteSwatchReorder(_))
                | Some(Drag::ScheduledScrollbar(_))
                | Some(Drag::CopyFilesScroll(_))
                | Some(Drag::AsciiEdit(_))
                | Some(Drag::ComicKnife(_))
        ) {
            if let Some(Drag::Point(drag)) = &self.drag
                && let Some(prev) = drag.cancel_selection.clone()
            {
                self.path_edit.points = prev;
                self.path_edit.sync_key_point();
            }
            self.drag = None;
            self.last_drag_sample = None;
            if cx.has_global::<ActiveColorDrop>() {
                cx.remove_global::<ActiveColorDrop>();
            }
            self.end_snap();
            cx.notify();
            return;
        }
        if self.path_edit.pen.take().is_some() {
            self.end_snap();
            cx.notify();
            return;
        }
        if self.session.context().mode() == EditorMode::EditComicGrid {
            self.exit_comic_edit_mode();
            cx.notify();
            return;
        }
        if self.color_palette_ui.reorder_mode.take().is_some() {
            cx.notify();
            return;
        }
        if self.session.context().mode() == EditorMode::EditAscii {
            if self.ascii.selection.take().is_some() || self.ascii.text_cursor.take().is_some() {
                cx.notify();
                return;
            }
            self.exit_ascii_edit_mode();
            cx.notify();
            return;
        }
        if self.session.context().mode() == EditorMode::EditPath {
            if self.path_edit.key_point.take().is_some() {
                cx.notify();
                return;
            }
            self.exit_path_edit();
            cx.notify();
            return;
        }
        if has_placement_preview(self.session.context().tool()) {
            self.set_tool("select", window, cx);
            return;
        }
        if self.session.selection().key().is_some() {
            self.session.set_key_object(None);
            cx.notify();
            return;
        }
        if !self.session.selection().is_empty() {
            self.session.clear_selection();
            cx.notify();
            return;
        }
        if self.session.isolated_group().is_some() {
            self.exit_group_level(cx);
            return;
        }
        if self.group_layers.open {
            self.group_layers.open = false;
            cx.notify();
            return;
        }
        if self.session.context().tool() != ToolKind::Select {
            self.set_tool("select", window, cx);
        }
    }

    pub(super) fn on_gesture(
        &mut self,
        gesture: CanvasGesture,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.scheduled.view_menu = None;
        self.scheduled.color_picker = None;
        if self.inline_edit.target.is_some() {
            self.finish_text_edit(window, cx);
        }
        if matches!(
            self.session.context().mode(),
            EditorMode::EditPath | EditorMode::EditAscii | EditorMode::EditComicGrid
        ) || self.active_gradient_target().is_some()
        {
            return;
        }
        let tool = self.session.context().tool();
        // Node-tool selection chrome is visible. Handle drags resize and rotate.
        // Body moves stay on the Select tool so a click on the object still pulls a socket.
        let node_handle = tool == ToolKind::Node
            && matches!(
                gesture,
                CanvasGesture::Scale { .. }
                    | CanvasGesture::Rotate { .. }
                    | CanvasGesture::LineEndpoint { .. }
                    | CanvasGesture::GroupScale { .. }
                    | CanvasGesture::GroupRotate { .. }
            );
        if tool != ToolKind::Select && !node_handle {
            return;
        }
        match gesture {
            CanvasGesture::Pointer(_) => {}
            CanvasGesture::Move {
                id,
                at,
                shift,
                alt,
                click_count,
            } => {
                if let Some(raw_id) = parse_object_key(id.as_ref()) {
                    let alt = alt || window.modifiers().alt;
                    let doc = self.session.document();
                    let resolved = resolve_in_scope(doc, raw_id, self.session.isolated_group());
                    if let Some(target_id) = resolved {
                        if is_group(doc, target_id) || is_node_group(doc, target_id) {
                            if click_count >= 2 && !alt && !shift {
                                self.enter_group_level(target_id, Some(raw_id), window, cx);
                                return;
                            }
                        } else if !alt
                            && self.try_interactive_card_pointer_down(
                                target_id,
                                at,
                                shift,
                                alt,
                                click_count,
                                window,
                                cx,
                            )
                        {
                            return;
                        }
                    }
                    self.arm_object_drag(
                        raw_id,
                        shift,
                        alt,
                        Vec2::new(at.x.as_f32(), at.y.as_f32()),
                    );
                }
            }
            CanvasGesture::Scale { id, handle, at } => {
                let screen = Vec2::new(at.x.as_f32(), at.y.as_f32());
                if let Some(id) = parse_object_key(id.as_ref())
                    && self
                        .session
                        .invoke_scale_at(resize_handle(handle), id, screen)
                        .is_done()
                {
                    self.drag = Some(Drag::Move(MoveDrag {
                        origin: screen,
                        active: true,
                        duplicate: false,
                        key_candidate: None,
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
                        duplicate: false,
                        key_candidate: None,
                    }));
                }
            }
            CanvasGesture::LineEndpoint { id, endpoint, at } => {
                if let Some(id) = parse_object_key(id.as_ref())
                    && self
                        .session
                        .invoke_line_endpoint(id, line_endpoint(endpoint))
                        .is_done()
                {
                    self.drag = Some(Drag::Move(MoveDrag {
                        origin: Vec2::new(at.x.as_f32(), at.y.as_f32()),
                        active: true,
                        duplicate: false,
                        key_candidate: None,
                    }));
                }
            }
            CanvasGesture::GroupScale { handle, at } => {
                let screen = Vec2::new(at.x.as_f32(), at.y.as_f32());
                if self
                    .session
                    .invoke_group_scale_at(resize_handle(handle), screen)
                    .is_done()
                {
                    self.drag = Some(Drag::Move(MoveDrag {
                        origin: screen,
                        active: true,
                        duplicate: false,
                        key_candidate: None,
                    }));
                }
            }
            CanvasGesture::GroupRotate { at } => {
                let screen = Vec2::new(at.x.as_f32(), at.y.as_f32());
                if self.session.invoke_group_rotate(screen).is_done() {
                    self.drag = Some(Drag::Move(MoveDrag {
                        origin: screen,
                        active: true,
                        duplicate: false,
                        key_candidate: None,
                    }));
                }
            }
        }
        self.ensure_drag_poll(window, cx);
        cx.notify();
    }

    pub(super) fn on_drag_move(
        &mut self,
        at: Point<Pixels>,
        keys: GestureKeys,
        cx: &mut Context<Self>,
    ) {
        self.last_drag_sample = Some((at, keys));
        let screen = Vec2::new(at.x.as_f32(), at.y.as_f32());
        let world = self.session.context().viewport().screen_to_world(screen);
        if self.flow_drag_move(world, keys.alt) {
            cx.notify();
            return;
        }
        if self.gradient_drag_move(screen, world, keys) {
            cx.notify();
            return;
        }
        if self.update_pen(screen, world, keys) {
            cx.notify();
            if self
                .path_edit
                .pen
                .as_ref()
                .and_then(|pen| pen.drag.as_ref())
                .is_some()
                || self.drag.is_none()
            {
                return;
            }
        }
        if self.update_point_transform_drag(screen, world, keys) {
            cx.notify();
            return;
        }
        if let Some((id, indexes, primary, start_local)) = match &self.drag {
            Some(Drag::Round {
                id,
                indexes,
                primary,
                start_local,
            }) => Some((*id, indexes.clone(), *primary, *start_local)),
            _ => None,
        } {
            self.drag_round(id, indexes, primary, start_local, world, cx);
            return;
        }
        let point_transform = match &self.drag {
            Some(Drag::Point(drag)) => self
                .session
                .document()
                .object(drag.id)
                .map(|object| object.transform()),
            _ => None,
        };
        self.snap.bypass = keys.alt;
        let mut modal_duplicate = None;
        match self.drag.as_mut() {
            Some(Drag::Marquee(marquee)) => marquee.current = screen,
            Some(Drag::BoxDraft(draft)) => {
                draft.current_screen = screen;
                draft.constrain = keys.shift;
                draft.from_center = keys.alt;
            }
            Some(Drag::Point(_)) => {}
            Some(Drag::PointTransform(_)) => {}
            Some(Drag::PointMarquee { current, .. }) => *current = screen,
            Some(Drag::Ink(draft)) => {
                let min_d2 = INK_DECIMATE_MIN_DIST_CANVAS * INK_DECIMATE_MIN_DIST_CANVAS;
                let should_push = draft
                    .points_world
                    .last()
                    .is_none_or(|&last| point_dist_sq(last, world) >= min_d2);
                if should_push {
                    draft.points_world.push(world);
                }
            }
            Some(Drag::InkErase) => {
                self.erase_draw_stroke_at(world, cx);
                return;
            }
            Some(Drag::LineDraft(draft)) => {
                draft.current_world = world;
                draft.current_screen = screen;
                draft.constrain = keys.shift;
            }
            Some(Drag::Move(drag)) => {
                if !drag.active {
                    drag.duplicate |= keys.alt;
                    let dx = screen.x - drag.origin.x;
                    let dy = screen.y - drag.origin.y;
                    if dx.hypot(dy) < CLICK_PX {
                        return;
                    }
                    let origin = drag.origin;
                    if !self.session.invoke_translate(origin).is_done() {
                        return;
                    }
                    drag.active = true;
                }
                modal_duplicate = Some(drag.duplicate);
            }
            Some(Drag::TodoTaskReorder(drag)) => {
                if !drag.active {
                    let dx = screen.x - drag.origin_screen.x;
                    let dy = screen.y - drag.origin_screen.y;
                    if dx.hypot(dy) < CLICK_PX {
                        return;
                    }
                    if !self
                        .session
                        .invoke_payload_edit(drag.list_id, CommittedEdit::TodoList)
                        .is_done()
                    {
                        return;
                    }
                    drag.active = true;
                }
                let list_id = drag.list_id;
                let task_id = drag.task_id;
                if let Some(Payload::TodoList(mut todo)) =
                    self.session.document().object_payload(list_id)
                    && let Some(layout) = todo_list_layout_for(&self.session, list_id, &todo)
                {
                    let target_index = layout.drop_index(at.y);
                    if todo.move_task_to_index(task_id, target_index) {
                        let _ = self.session.modal_update_payload(Payload::TodoList(todo));
                    }
                }
            }
            Some(Drag::PaletteSwatchColor(drag)) => {
                let dx = screen.x - drag.last_sample_screen.x;
                drag.last_sample_screen = screen;
                drag.current_screen = screen;
                if !drag.active {
                    let odx = screen.x - drag.origin_screen.x;
                    let ody = screen.y - drag.origin_screen.y;
                    if odx.hypot(ody) < CLICK_PX {
                        return;
                    }
                    drag.active = true;
                    drag.last_step = Instant::now();
                    cx.set_global(ActiveColorDrop {
                        color: ui_color(drag.color),
                        consumed: false,
                    });
                }
                drag.angular_vel = (drag.angular_vel - dx * 0.18).clamp(-15.0, 15.0);
                cx.notify();
            }
            Some(Drag::PaletteSwatchReorder(drag)) => {
                if !drag.active {
                    let dx = screen.x - drag.origin_screen.x;
                    let dy = screen.y - drag.origin_screen.y;
                    if dx.hypot(dy) < CLICK_PX {
                        return;
                    }
                    if !self
                        .session
                        .invoke_payload_edit(drag.palette_id, CommittedEdit::ColorPalette)
                        .is_done()
                    {
                        return;
                    }
                    drag.active = true;
                }
                let palette_id = drag.palette_id;
                let swatch_id = drag.swatch_id;
                if let Some(Payload::ColorPalette(mut pal)) =
                    self.session.document().object_payload(palette_id)
                    && let Some(layout) = color_palette_layout_for(&self.session, palette_id, &pal)
                {
                    let target_index = layout.drop_index(at.x);
                    if pal.move_swatch_to_index(swatch_id, target_index) {
                        let _ = self.session.modal_update_payload(Payload::ColorPalette(pal));
                    }
                }
                cx.notify();
            }
            Some(Drag::ScheduledBar(drag)) => {
                let grid_id = drag.grid_id;
                let task_id = drag.task_id;
                let bar_id = drag.bar_id;
                let zoom = self.session.context().viewport().zoom();
                if let Some(Payload::ScheduledTasks(mut grid)) =
                    self.session.document().object_payload(grid_id)
                {
                    let col_screen = grid.effective_col_width() * zoom;
                    if col_screen <= 0.0 {
                        return;
                    }
                    let dx_cols = (screen.x - drag.drag_start_x) / col_screen;
                    let step = grid.granularity.step_secs();
                    let (start, end) = match drag.kind {
                        ScheduledBarDragKind::Move => {
                            let delta = (dx_cols.round() as i64) * step;
                            (drag.initial_start + delta, drag.initial_end + delta)
                        }
                        ScheduledBarDragKind::ResizeStart => {
                            let raw = drag.initial_start + (dx_cols * step as f32).round() as i64;
                            let snapped = snap_to_nearest_boundary(grid.granularity, raw);
                            (snapped.min(drag.initial_end - step), drag.initial_end)
                        }
                        ScheduledBarDragKind::ResizeEnd => {
                            let raw = drag.initial_end + (dx_cols * step as f32).round() as i64;
                            let snapped = snap_to_nearest_boundary(grid.granularity, raw);
                            (drag.initial_start, snapped.max(drag.initial_start + step))
                        }
                    };
                    if grid.set_bar_range(task_id, bar_id, start, end) {
                        let _ = self
                            .session
                            .modal_update_payload(Payload::ScheduledTasks(grid));
                    } else {
                        return;
                    }
                } else {
                    return;
                }
            }
            Some(Drag::ScheduledScrollbar(drag)) => {
                let grid_id = drag.grid_id;
                let zoom = self.session.context().viewport().zoom();
                if let Some(Payload::ScheduledTasks(grid)) =
                    self.session.document().object_payload(grid_id)
                {
                    let content_local = grid.timeline_content_width();
                    let viewport_local = grid.timeline_viewport_width();
                    let max_scroll = (content_local - viewport_local).max(0.0);
                    if max_scroll <= 0.0 {
                        return;
                    }
                    let track_screen = viewport_local * zoom;
                    let thumb_ratio = (viewport_local / content_local.max(1.0)).clamp(0.05, 1.0);
                    let thumb_screen = thumb_ratio * track_screen;
                    let travel = (track_screen - thumb_screen).max(0.0001);
                    let dx = screen.x - drag.drag_start_x;
                    let next_scroll =
                        (drag.initial_scroll + dx / travel * max_scroll).clamp(0.0, max_scroll);
                    if !self
                        .session
                        .set_scheduled_tasks_scroll_x(grid_id, next_scroll)
                    {
                        return;
                    }
                } else {
                    return;
                }
            }
            Some(Drag::CopyFilesScroll(drag)) => {
                let drag = *drag;
                let zoom = self.session.context().viewport().zoom().max(0.05);
                let visible_count = self.copy_files_widget_visible_preview_count(drag.widget_id);
                let has_filter_row = self.copy_files_widget_has_preview_entries(drag.widget_id);
                if let Some(Payload::CopyFiles(cf)) =
                    self.session.document().object_payload(drag.widget_id)
                {
                    let max_scroll = cf.max_scroll_y(visible_count, has_filter_row);
                    if max_scroll <= 0.0 {
                        return;
                    }
                    let viewport_local = cf.list_viewport_height(has_filter_row);
                    let content_local = cf.list_content_height(visible_count);
                    let track_screen = viewport_local * zoom;
                    let thumb_ratio = (viewport_local / content_local.max(1.0)).clamp(0.05, 1.0);
                    let thumb_screen = thumb_ratio * track_screen;
                    let travel = (track_screen - thumb_screen).max(1.0);
                    let dy = screen.y - drag.drag_start_y.as_f32();
                    let next_scroll =
                        (drag.initial_scroll_y + dy / travel * max_scroll).clamp(0.0, max_scroll);
                    if !self.session.set_copy_files_scroll_y(
                        drag.widget_id,
                        next_scroll,
                        visible_count,
                        has_filter_row,
                    ) {
                        return;
                    }
                } else {
                    return;
                }
            }
            Some(Drag::AsciiEdit(_)) => {
                self.update_ascii_edit_drag(screen);
            }
            Some(Drag::ComicKnife(_)) => {
                if let Some(Drag::ComicKnife(mut knife)) = self.drag.take() {
                    self.update_comic_knife_drag(&mut knife, at, keys);
                    self.drag = Some(Drag::ComicKnife(knife));
                }
            }
            Some(Drag::ComicSeam(_)) => {
                if let Some(Drag::ComicSeam(seam)) = self.drag.take() {
                    self.update_comic_seam_drag(&seam, at, keys);
                    self.drag = Some(Drag::ComicSeam(seam));
                }
            }
            Some(Drag::ComicContent(_)) => {
                if let Some(Drag::ComicContent(content)) = self.drag.take() {
                    self.update_comic_content_drag(&content, at);
                    self.drag = Some(Drag::ComicContent(content));
                }
            }
            Some(Drag::WireCut { .. }) => {
                if let Some(ref mut cut) = self.nodes.wire_cut {
                    cut.update(at);
                }
            }
            Some(Drag::WireSocket(_)) => self.update_wire_socket_drag(screen, cx),
            Some(Drag::Round { .. }) | None => return,
        }
        if let Some(duplicate) = modal_duplicate {
            self.update_active_modal(screen, keys, duplicate);
        }
        if matches!(self.drag, Some(Drag::BoxDraft(_))) {
            self.sync_box_snap_guides();
        }
        if let Some(transform) = point_transform {
            let (world, keys) = self.prepare_anchor_drag(world, transform, keys);
            if let Some(Drag::Point(drag)) = self.drag.as_mut() {
                apply_point(drag, screen, world, transform, keys);
            }
        }
        cx.notify();
    }

    pub(super) fn on_drag_up(
        &mut self,
        at: Point<Pixels>,
        keys: GestureKeys,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.last_drag_sample = None;
        let screen = Vec2::new(at.x.as_f32(), at.y.as_f32());
        let released_without_canvas_drag = self.drag.is_none();
        if self.flow_drag_up(screen, keys.alt, cx) {
            return;
        }
        if self.gradient_drag_up(cx) {
            return;
        }
        if self.finish_pen_drag(cx) {
            if self.path_edit.pen.is_none() {
                self.end_snap();
            }
            if released_without_canvas_drag {
                self.confirm_node_param_gesture(cx);
            }
            cx.notify();
            return;
        }
        match self.drag.take() {
            Some(Drag::Move(drag)) if drag.active => {
                self.update_active_modal(screen, keys, drag.duplicate);
                self.confirm_modal(window, cx);
                self.end_snap();
            }
            Some(Drag::Move(drag)) => {
                if let Some(id) = drag.key_candidate {
                    self.session.toggle_key_object(id);
                }
            }
            Some(Drag::Marquee(marquee)) => self.apply_marquee(marquee),
            Some(Drag::BoxDraft(mut draft)) => {
                draft.current_screen = screen;
                draft.constrain = keys.shift;
                draft.from_center = keys.alt;
                self.snap.bypass = keys.alt;
                self.commit_box_draft(draft, keys.control, window, cx);
                self.end_snap();
            }
            Some(Drag::Point(drag)) => {
                let is_inserted = matches!(drag.grab, Grab::InsertedHandle { .. });
                let was_pulled = matches!(drag.grab, Grab::InsertedHandle { pulled: Some(_) });
                let moved = (screen.x - drag.start_screen.x).hypot(screen.y - drag.start_screen.y)
                    >= CLICK_PX;
                if moved || is_inserted {
                    let world = self.session.context().viewport().screen_to_world(screen);
                    let transform = self
                        .session
                        .document()
                        .object(drag.id)
                        .map(|object| object.transform());
                    self.drag = Some(Drag::Point(drag));
                    if (moved || was_pulled)
                        && let Some(transform) = transform
                    {
                        let (world, keys) = self.prepare_anchor_drag(world, transform, keys);
                        if let Some(Drag::Point(drag)) = self.drag.as_mut() {
                            apply_point(drag, screen, world, transform, keys);
                        }
                    }
                    if let Some(Drag::Point(drag)) = self.drag.take() {
                        let id = drag.id;
                        let path = drag.path;
                        let _ = self.session.exec(SetPath {
                            id,
                            path,
                            coalesce: false,
                        });
                    }
                } else if let Some(kp) = drag.key_candidate {
                    self.path_edit.toggle_key_point(kp);
                }
                self.end_snap();
            }
            Some(Drag::PointMarquee {
                anchor,
                current,
                mode,
                previous,
            }) => {
                self.apply_point_marquee(anchor, current, mode, previous);
            }
            Some(Drag::PointTransform(drag)) => {
                self.finish_point_transform_drag(drag);
            }
            Some(Drag::Round { .. }) => {
                let keep = self.path_edit.round.is_some();
                self.path_edit.round_open = keep;
                if keep {
                    self.path_edit.reshape_tools_open = true;
                    self.path_edit.point_tools_open = false;
                }
            }
            Some(Drag::Ink(draft)) => {
                let world = self.session.context().viewport().screen_to_world(screen);
                self.commit_ink_draft(draft, world, cx);
            }
            Some(Drag::InkErase) => {}
            Some(Drag::LineDraft(mut draft)) => {
                draft.current_world = self.session.context().viewport().screen_to_world(screen);
                draft.current_screen = screen;
                draft.constrain = keys.shift;
                self.commit_line_draft(draft, cx);
            }
            Some(Drag::TodoTaskReorder(drag)) => {
                if drag.active {
                    let _ = self.session.modal_confirm();
                }
            }
            Some(Drag::PaletteSwatchColor(drag)) => {
                self.finish_palette_swatch_drag(drag, screen, keys, cx);
            }
            Some(Drag::PaletteSwatchReorder(drag)) => {
                if drag.active {
                    let _ = self.session.modal_confirm();
                }
            }
            Some(Drag::ScheduledBar(_drag)) => {
                let _ = self.session.modal_confirm();
            }
            Some(Drag::ScheduledScrollbar(_)) => {}
            Some(Drag::CopyFilesScroll(_)) => {}
            Some(Drag::AsciiEdit(drag)) => self.finish_ascii_edit_drag(drag),
            Some(Drag::ComicKnife(mut drag)) => {
                self.update_comic_knife_drag(&mut drag, at, keys);
                self.finish_comic_knife_drag(drag);
            }
            Some(Drag::ComicSeam(drag)) => {
                self.update_comic_seam_drag(&drag, at, keys);
                self.finish_comic_seam_drag(drag);
            }
            Some(Drag::ComicContent(drag)) => {
                self.update_comic_content_drag(&drag, at);
                self.finish_comic_content_drag(drag);
            }
            Some(Drag::WireCut {
                button,
                mode,
                start_pointer,
            }) => {
                let menu_ptr = (button == PointerButton::Secondary).then_some(start_pointer);
                self.finish_wire_cut(screen, mode, button, menu_ptr, window, cx);
            }
            Some(Drag::WireSocket(drag)) => self.finish_wire_socket_drag(drag, screen, cx),
            _ => {}
        }
        if released_without_canvas_drag {
            self.confirm_node_param_gesture(cx);
        }
        cx.notify();
    }

    /// On Windows, GPUI does not deliver mouse-move while the left button is held.
    /// Poll the cursor so a handle pulled during a draw follows the pointer.
    pub(super) fn ensure_drag_poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.drag_poll || !self.tracking_pointer() {
            return;
        }
        #[cfg(windows)]
        {
            self.last_drag_sample = None;
            let is_right_drag = matches!(
                self.drag,
                Some(Drag::WireCut {
                    button: PointerButton::Secondary,
                    ..
                })
            );
            let pressed = if is_right_drag {
                win_pointer::right_down()
            } else {
                win_pointer::left_down()
            };
            if !pressed {
                return;
            }
            self.drag_poll = true;
            cx.spawn_in(window, async move |this, async_cx| {
                loop {
                    async_cx
                        .background_executor()
                        .timer(Duration::from_millis(8))
                        .await;
                    let keep = this
                        .update_in(async_cx, |this, window, cx| this.poll_drag(window, cx))
                        .unwrap_or(false);
                    if !keep {
                        break;
                    }
                }
            })
            .detach();
        }
        #[cfg(not(windows))]
        {
            let _ = (window, cx);
        }
    }

    pub(super) fn tracking_pointer(&self) -> bool {
        self.drag.is_some()
            || self.flow.busy()
            || self.gradient_edit.is_dragging()
            || self
                .path_edit
                .pen
                .as_ref()
                .is_some_and(|pen| pen.drag.is_some())
    }

    #[cfg(windows)]
    pub(super) fn poll_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.tracking_pointer() {
            self.drag_poll = false;
            return false;
        }
        let Some(at) = win_pointer::client_cursor(window) else {
            return true;
        };
        let keys = GestureKeys {
            shift: win_pointer::key_down(win_pointer::VK_SHIFT),
            control: win_pointer::key_down(win_pointer::VK_CONTROL),
            alt: win_pointer::key_down(win_pointer::VK_MENU),
        };
        let is_right_drag = matches!(
            self.drag,
            Some(Drag::WireCut {
                button: PointerButton::Secondary,
                ..
            })
        );
        let pressed = if is_right_drag {
            win_pointer::right_down()
        } else {
            win_pointer::left_down()
        };
        if !pressed {
            self.drag_poll = false;
            self.on_drag_up(at, keys, window, cx);
            return false;
        }
        if self.last_drag_sample == Some((at, keys)) {
            return true;
        }
        self.on_drag_move(at, keys, cx);
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn try_interactive_card_pointer_down(
        &mut self,
        id: ObjectId,
        at: Point<Pixels>,
        shift: bool,
        alt: bool,
        click_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        enum CardKind {
            Document,
            Todo,
            ColorPalette,
            Scheduled,
            CopyFiles,
            InlineEdit,
            Other,
        }
        let kind = match self.session.document().object_payload_ref(id) {
            Some(Payload::CodeBlock(_) | Payload::Markdown(_)) => CardKind::Document,
            Some(Payload::TodoList(_)) => CardKind::Todo,
            Some(Payload::ColorPalette(_)) => CardKind::ColorPalette,
            Some(Payload::ScheduledTasks(_)) => CardKind::Scheduled,
            Some(Payload::CopyFiles(_)) => CardKind::CopyFiles,
            Some(
                Payload::Text(_)
                | Payload::Bookmark(_)
                | Payload::AsciiArtboard(_)
                | Payload::Frame(_),
            ) => CardKind::InlineEdit,
            _ => CardKind::Other,
        };
        match kind {
            CardKind::Document => {
                if click_count < 2 && self.try_document_header_button_click(id, at, cx) {
                    return true;
                }
                click_count >= 2 && self.try_begin_document_edit(id, at, window, cx)
            }
            CardKind::Todo => {
                self.try_todo_pointer_down(id, at, shift, alt, click_count, window, cx)
            }
            CardKind::ColorPalette => {
                self.try_color_palette_pointer_down(id, at, shift, alt, click_count, window, cx)
            }
            CardKind::Scheduled => {
                self.try_scheduled_tasks_pointer_down(id, at, shift, alt, click_count, window, cx)
            }
            CardKind::CopyFiles => {
                self.try_copy_files_pointer_down(id, at, shift, alt, click_count, window, cx)
            }
            CardKind::InlineEdit => {
                click_count >= 2 && self.try_begin_document_edit(id, at, window, cx)
            }
            CardKind::Other => false,
        }
    }
}
