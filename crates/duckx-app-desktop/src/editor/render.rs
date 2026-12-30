//! Main GPUI Render implementation for Editor.

use super::*;

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        gpui_duckx::begin_activatable_frame(window, cx);
        self.register_close_handler(window, cx);
        self.sync_window_title(window);
        self.ensure_autosave_timer(window, cx);
        self.run_startup_file_check(window, cx);
        if window.focused(cx).is_none() {
            if self.prompt_palette.is_open()
                && let Some(handle) = self.prompt_palette.focus_handle(cx)
            {
                handle.focus(window, cx);
            } else if let Some(session) = &self.inline_edit.session {
                let handle = session.read(cx).focus_handle.clone();
                handle.focus(window, cx);
            } else {
                self.focus.focus(window, cx);
            }
        }
        if self.session.context().mode() == EditorMode::EditPath
            && self.selected_path().is_none()
        {
            self.exit_path_edit();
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
        if let Some(pal_id) = self.color_palette_ui.reorder_mode {
            let keep = self.session.selection().len() == 1
                && self.session.selection().contains(pal_id)
                && matches!(
                    self.session.document().object_payload_ref(pal_id),
                    Some(Payload::ColorPalette(pal)) if pal.swatches.len() > 1
                );
            if !keep {
                self.color_palette_ui.reorder_mode = None;
            }
        }
        let doc_epoch = self.session.epoch();
        let modal_structure_dirty = self.session.modal_affects_structure_or_payload();
        let modal_geometry_dirty = self.session.modal_affects_geometry();
        let zoom_settling = self.is_zoom_settling();
        let scan_dirty = modal_structure_dirty || self.render_sync.last_epoch != Some(doc_epoch);
        if scan_dirty {
            self.sync_ascii_metrics(window);
            self.render_sync.copy_files_filters = self
                .session
                .document()
                .iter_objects()
                .filter_map(|(id, _)| {
                    let Payload::CopyFiles(cf) = self.session.document().object_payload_ref(id)?
                    else {
                        return None;
                    };
                    Some((id, cf.status_filter))
                })
                .collect();
            self.render_sync.bookmark_entries = self.bookmark_entries();
            self.path_cache.retain_live(self.session.document());
            self.text_outline_cache.retain_live(self.session.document());
        }
        self.ensure_copy_files_background_scan_poller(window, cx);
        if self.copy_files.needs_initial_scan {
            self.copy_files.needs_initial_scan = false;
            self.refresh_all_copy_files_widget_scans(window, cx);
        }
        for idx in 0..self.render_sync.copy_files_filters.len() {
            let (id, status_filter) = self.render_sync.copy_files_filters[idx];
            let _ = self.ensure_copy_files_widget_tree_cache(id, status_filter);
        }
        let (theme, density) = ui_theme(cx);
        let ascii_edit_id = (self.session.context().mode() == EditorMode::EditAscii)
            .then(|| self.active_ascii_id())
            .flatten();
        let mut needed_output_previews: HashSet<AssetId> = HashSet::new();
        let mut visible_assets: HashSet<AssetId> = HashSet::new();
        let mut visible_animated_assets: HashSet<AssetId> = HashSet::new();
        let mut visible_animated_objects: Vec<(ObjectId, AssetId, bool, u32)> = Vec::new();
        {
            let doc = self.session.document();
            for (id, object) in doc.iter_objects() {
                if let Some(Payload::Node(node)) = doc.payload_ref(object.payload())
                    && node.kind() == duckx_core::NodeKind::ImageOutput
                    && self
                        .nodes
                        .sinks
                        .get(&id)
                        .is_none_or(|s| s.preview_image.is_none())
                    && let Some(asset) = doc.output_preview(id)
                {
                    needed_output_previews.insert(asset);
                }
            }
            let viewport = self.session.context().viewport();
            for id in doc.query_viewport(viewport.world_bounds()) {
                if let Some(payload) = doc.object_payload_ref(id) {
                    if let Payload::AnimatedImage(anim) = payload {
                        visible_animated_assets.insert(anim.asset);
                        visible_animated_objects.push((id, anim.asset, anim.playing, anim.current_frame));
                    } else if !matches!(payload, Payload::Svg(_)) {
                        payload.for_each_asset(&mut |asset| {
                            visible_assets.insert(asset);
                        });
                        if matches!(payload, Payload::Node(n) if n.kind() == duckx_core::NodeKind::ImageOutput)
                            && let Some(asset) = doc.output_preview(id)
                            && needed_output_previews.contains(&asset)
                        {
                            visible_assets.insert(asset);
                        }
                    }
                }
            }
            for pin in &self.nodes.pins {
                if let Some(asset) = doc.output_preview(pin.id)
                    && needed_output_previews.contains(&asset)
                {
                    visible_assets.insert(asset);
                }
            }
        }
        if let Some(asset) = self.quick_look_asset() {
            if let Some(ql_id) = self.quick_look
                && let Some(Payload::AnimatedImage(anim)) =
                    self.session.document().object_payload(ql_id)
            {
                visible_animated_assets.insert(asset);
                if !visible_animated_objects.iter().any(|(oid, ..)| *oid == ql_id) {
                    visible_animated_objects.push((ql_id, anim.asset, anim.playing, anim.current_frame));
                }
            } else {
                visible_assets.insert(asset);
            }
        }
        if let Some(asset) = self.crop_asset() {
            visible_assets.insert(asset);
        }
        for asset in self.pip_active_assets() {
            visible_assets.insert(asset);
        }
        if scan_dirty {
            let mut live_svg_assets: HashSet<AssetId> = HashSet::new();
            for (_, object) in self.session.document().iter_objects() {
                if let Some(Payload::Svg(svg)) =
                    self.session.document().payload_ref(object.payload())
                {
                    live_svg_assets.insert(svg.asset);
                }
            }
            self.custom_svg
                .canvas_cache
                .retain_live(window, &live_svg_assets);
            self.gradient_path_cache
                .retain_live(window, self.session.document());
            self.render_sync.last_epoch = (!modal_structure_dirty).then_some(doc_epoch);
        }
        let decoding = self.images.sync(
            window,
            self.session.document(),
            doc_epoch,
            modal_structure_dirty,
            &visible_assets,
            &needed_output_previews,
        );
        let decoding_anim = self.animated.gallery.sync(
            window,
            self.session.document(),
            doc_epoch,
            modal_structure_dirty,
            &visible_animated_assets,
        );
        let next_anim_wake = self
            .animated
            .gallery
            .advance_visible(std::time::Instant::now(), &visible_animated_objects);
        self.sync_pip_window_textures(window, cx);
        let viewport = self.session.context().viewport();
        let viewport_bounds = viewport.world_bounds();
        let viewport_zoom = viewport.zoom();
        let display_scale = window.scale_factor().clamp(1.0, 3.0);
        let comic_interactive = modal_geometry_dirty || self.is_comic_settling();
        let baking_panels = self.images.sync_comic_panels(
            window,
            self.session.document(),
            doc_epoch,
            viewport_bounds,
            viewport_zoom,
            display_scale,
            zoom_settling,
            modal_geometry_dirty,
            comic_interactive,
        );
        let clip_mask_preview_path = match &self.drag {
            Some(Drag::Point(drag)) => Some((drag.id, drag.path.clone())),
            Some(Drag::PointTransform(drag)) => Some((drag.id, drag.preview_path.clone())),
            _ => None,
        };
        let fallback_fill = self.fallback_path_fill();
        let bundled_fonts = super::rasterize::collect_bundled_fonts(cx);
        if self.text_bar.popover_open {
            self.text_bar.ensure_catalog(bundled_fonts);
        }

        let baking_clips = self.images.sync_clipped_objects(
            window,
            self.session.document(),
            doc_epoch,
            viewport_bounds,
            viewport_zoom,
            zoom_settling,
            modal_geometry_dirty,
            clip_mask_preview_path
                .as_ref()
                .map(|(id, path)| (*id, path)),
            fallback_fill,
            UI_FONT_FAMILY,
            bundled_fonts,
            Some(&mut self.path_cache),
        );
        self.sync_image_decode_task();
        self.sync_nodes(window, cx);
        self.sync_plugin_event_hooks(window, cx);
        self.tasks.prune_expired(Instant::now());
        let comic_panels = self.images.comic_panel_map();
        let clipped_objects = self.images.clipped_object_map();
        let image_hit_masks = self.images.hit_mask_map();
        let placeholder_fill = theme.canvas.bg.mix(theme.text.muted, 0.14);
        let placeholder_border = theme.border;
        let placeholder_track = theme.scrollbar.track;
        let placeholder_bar_fill = theme.accent;
        let loading_phase = self.task_ui.anim_phase;
        let mut image_loading_map: HashMap<AssetId, Option<f32>> = visible_assets
            .iter()
            .filter_map(|&asset| {
                self.images
                    .asset_loading_progress(asset)
                    .map(|progress| (asset, progress))
            })
            .collect();
        for &asset in &visible_animated_assets {
            if let Some(progress) = self.animated.gallery.asset_loading_progress(asset) {
                image_loading_map.insert(asset, progress);
            }
        }
        self.custom_svg.canvas_cache.begin_frame(zoom_settling);
        self.gradient_path_cache.begin_frame(zoom_settling);
        let doc_view = DocumentViewState {
            editing_body: self.inline_edit.target.and_then(EditTarget::body_object_id),
            editing_filename: self
                .inline_edit
                .target
                .and_then(EditTarget::filename_object_id),
            editing_todo_title: self.inline_edit.target.and_then(EditTarget::todo_title_id),
            editing_todo_task_label: self
                .inline_edit
                .target
                .and_then(EditTarget::todo_task_label_id),
            editing_todo_task_detail: self
                .inline_edit
                .target
                .and_then(EditTarget::todo_task_detail_id),
            dragging_todo_task: match &self.drag {
                Some(Drag::TodoTaskReorder(drag)) if drag.active => {
                    Some((drag.list_id, drag.task_id))
                }
                _ => None,
            },
            hovered_palette_swatch: self.color_palette_ui.hovered,
            hovered_palette_swatch_label: self.color_palette_ui.hovered_label,
            hovered_palette_add: self.color_palette_ui.hovered_add,
            copied_palette_swatch: self.color_palette_ui.copied,
            editing_palette_title: self
                .inline_edit
                .target
                .and_then(EditTarget::color_palette_title_id),
            editing_palette_swatch_name: self
                .inline_edit
                .target
                .and_then(EditTarget::color_palette_swatch_name_id),
            reorder_palette_id: self.color_palette_ui.reorder_mode,
            dragging_palette_swatch: match &self.drag {
                Some(Drag::PaletteSwatchReorder(drag)) if drag.active => {
                    Some((drag.palette_id, drag.swatch_id))
                }
                _ => None,
            },
            editing_scheduled_title: self
                .inline_edit
                .target
                .and_then(EditTarget::scheduled_title_id),
            editing_scheduled_task_name: self
                .inline_edit
                .target
                .and_then(EditTarget::scheduled_task_name_id),
            editing_scheduled_bar_name: self
                .inline_edit
                .target
                .and_then(EditTarget::scheduled_bar_name_id),
            scheduled_view_menu_open: self.scheduled.view_menu,
            editing_ascii_title: self.inline_edit.target.and_then(EditTarget::ascii_title_id),
            editing_copy_files_label: self
                .inline_edit
                .target
                .and_then(EditTarget::copy_files_label_id),
            copy_files_scans: Some(&self.copy_files.widget_scans),
            ascii_edit_id,
            ascii_pan_cursor: false,
            ascii_hover_cell: self.ascii.hover_cell,
            ascii_selection: self.ascii.selection,
            ascii_text_cursor: self
                .ascii
                .text_cursor
                .map(|(id, col, row, _)| (id, (col, row))),
            ascii_selected_layer_bounds: self.active_selected_ascii_layer_bounds(),
            code_scroll: Some(&self.inline_edit.code_scroll),
            markdown_scroll_line: Some(&self.inline_edit.markdown_scroll_line),
            markdown_scroll_offset: Some(&self.inline_edit.markdown_scroll_offset),
            image_loading_phase: loading_phase,
            image_loading_track: placeholder_track,
            image_loading_fill: placeholder_bar_fill,
            image_loading_border: placeholder_border,
            clipped_images: Some(&clipped_objects),
            image_hit_masks: Some(&image_hit_masks),
            animated_images: Some(&self.animated.gallery),
            clip_mask_preview: clip_mask_preview_path
                .as_ref()
                .map(|(id, path)| (*id, path)),
            defer_text_engine_init: !duckx_render::is_text_engine_ready(),
            hidden_objects: (!self.live_bridge.pending_reveal.is_empty())
                .then_some(&self.live_bridge.pending_reveal),
            gradient_path_cache: Some(&mut self.gradient_path_cache),
            scale_factor: window.scale_factor(),
        };
        let images = &mut self.images;
        let custom_svg_cache = &mut self.custom_svg.canvas_cache;
        let session = &self.session;
        let (mut shapes, mut selections, grid) = project_with_documents(
            session,
            (theme.accent, placeholder_fill),
            doc_view,
            |asset, degrees| images.frame(window, asset, degrees),
            |asset, w, h, degrees, preserve_colors, color| {
                custom_svg_cache
                    .frame(
                        session.document(),
                        asset,
                        w,
                        h,
                        degrees,
                        preserve_colors,
                        color,
                    )
                    .map(|frame| (frame.texture, frame.hit_mask))
            },
            |asset| image_loading_map.get(&asset).copied(),
            |obj_id, leaf_id| comic_panels.get(&(obj_id, leaf_id)).cloned(),
            Some(&mut self.path_cache),
            Some((&mut self.text_outline_cache, bundled_fonts)),
        );
        self.custom_svg.canvas_cache.flush_drops(window);
        self.gradient_path_cache.flush_drops(window);
        let has_deferred_svg = !zoom_settling && self.custom_svg.canvas_cache.has_deferred();
        let has_deferred_grad = !zoom_settling && self.gradient_path_cache.has_deferred();
        if matches!(
            self.session.context().mode(),
            EditorMode::EditPath | EditorMode::EditAscii | EditorMode::EditComicGrid
        ) || self.active_gradient_target().is_some()
        {
            selections.clear();
        }
        self.push_flow_chrome(&mut shapes);
        let backdrop_split = crate::project::backdrop_split_index(&self.session, &shapes);
        self.push_previews(&mut shapes, theme.accent);
        self.push_rect_from_bounds_preview(&mut shapes, theme.accent);
        if baking_panels || baking_clips {
            self.request_bake_pump(cx);
        }
        if let Some(delay) = next_anim_wake {
            self.request_animation_pump(delay, cx);
        }
        if decoding
            || decoding_anim
            || has_deferred_svg
            || has_deferred_grad
            || self.tasks.has_running()
            || self.tasks.has_expiring()
        {
            self.request_task_pump(cx);
        }
        let screen = self.session.context().viewport().screen_size();
        let dirty = self.session.is_dirty();
        let subtitle = self
            .doc_io
            .status
            .clone()
            .unwrap_or_else(|| "Duckx Canvas".to_string());
        let gesturing = has_pending_gesture(&self.polygon_pending, &self.drag, &self.session);
        let can_undo = self.session.history().can_undo() || gesturing;
        let can_redo = self.session.history().can_redo() && !gesturing;
        let focus = self.focus.clone();

        let mut workspace = CanvasWorkspace::new(self.document_title())
            .subtitle(subtitle)
            .dirty(dirty)
            .settings_open(self.chrome.settings_open)
            .search_open(self.place_search.is_open())
            .can_undo(can_undo)
            .can_redo(can_redo)
            .focus(focus)
            .active_tool(self.tool_id())
            .shapes(shapes)
            .backdrop_split(backdrop_split)
            .selections(selections)
            .bookmarks(self.render_sync.bookmark_entries.clone())
            .marquee(self.marquee_bounds())
            .grid(
                self.themes
                    .show_grid
                    .then(|| grid.with_style(self.themes.grid_style)),
            )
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
                        this.cancel_camera_motion();
                        this.note_zoom_interaction(cx);
                        cx.notify();
                    });
                }
            })
            .zoom_leading(self.snap_zoom_control(&theme, density, cx))
            .zoom_trailing(self.wire_visibility_zoom_control(&theme, density, cx))
            .stage_size(size(px(screen.x), px(screen.y)))
            .on_tool({
                let view = cx.entity();
                move |id, window, cx| {
                    view.update(cx, |this, cx| this.set_tool(id.as_ref(), window, cx));
                }
            })
            .on_bookmark_select({
                let view = cx.entity();
                move |id, window, cx| {
                    view.update(cx, |this, cx| {
                        this.jump_to_bookmark(id.as_ref(), window, cx);
                    });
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
                    view.update(cx, |this, cx| {
                        if this.frame_sync.has_pending_append() {
                            this.confirm_pending_frame_append(cx);
                        } else {
                            this.confirm_pen(cx);
                        }
                    });
                }
            })
            .on_toggle_edit({
                let view = cx.entity();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.toggle_path_edit(None);
                        cx.notify();
                    });
                }
            })
            .on_copy_style({
                let view = cx.entity();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.copy_style_from_selected(cx);
                    });
                }
            })
            .on_paste_style({
                let view = cx.entity();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.paste_style_to_selected(cx);
                    });
                }
            })
            .on_copy({
                let view = cx.entity();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.copy_selection(cx);
                    });
                }
            })
            .on_cut({
                let view = cx.entity();
                move |window, cx| {
                    view.update(cx, |this, cx| {
                        this.cut_selection(window, cx);
                    });
                }
            })
            .on_paste({
                let view = cx.entity();
                move |window, cx| {
                    view.update(cx, |this, cx| {
                        this.paste_at(None, window, cx);
                    });
                }
            })
            .on_paste_in_place({
                let view = cx.entity();
                move |window, cx| {
                    view.update(cx, |this, cx| {
                        this.paste_in_place(window, cx);
                    });
                }
            })
            .on_duplicate({
                let view = cx.entity();
                move |window, cx| {
                    view.update(cx, |this, cx| {
                        this.duplicate_selection(window, cx);
                    });
                }
            })
            .on_duplicate_with_wires({
                let view = cx.entity();
                move |window, cx| {
                    view.update(cx, |this, cx| {
                        this.duplicate_selection_with_wires(window, cx);
                    });
                }
            })
            .on_files_dropped({
                let view = cx.entity();
                move |at, paths, window, cx| {
                    view.update(cx, |this, cx| {
                        if let Some(duckx_path) = paths.iter().find(|p| {
                            p.extension()
                                .and_then(|e| e.to_str())
                                .is_some_and(|e| e.eq_ignore_ascii_case("duckx"))
                        }) {
                            this.request_document_action(
                                PendingDocumentAction::OpenPath(duckx_path.clone()),
                                window,
                                cx,
                            );
                            this.focus.focus(window, cx);
                            return;
                        }
                        let screen = Vec2::new(at.x.as_f32(), at.y.as_f32());
                        this.last_cursor_screen = Some(screen);
                        let world = this.session.context().viewport().screen_to_world(screen);
                        let _ = this.place_files_at(world, &paths, true, false, Some(window), cx);
                    });
                }
            })
            .on_pointer_down({
                let view = cx.entity();
                move |pointer, window, cx| {
                    view.update(cx, |this, cx| this.on_pointer(pointer, window, cx));
                }
            })
            .on_pointer_move({
                let view = cx.entity();
                move |pointer, window, cx| {
                    view.update(cx, |this, cx| {
                        let screen =
                            Vec2::new(pointer.position.x.as_f32(), pointer.position.y.as_f32());
                        this.last_cursor_screen = Some(screen);
                        let hover_world = this.session.context().viewport().screen_to_world(screen);
                        if this.note_flow_hover(hover_world, window.modifiers().alt) {
                            cx.notify();
                        }
                        this.disarm_continuous_place_if_needed(window.modifiers().control, cx);
                        let placing = this.nodes.output_place.is_some()
                            || this.nodes.wire_duplicate.is_some()
                            || this.is_placing_asset();
                        if placing
                            && (this.is_placing_asset()
                                || this.nodes.wire_duplicate.is_some()
                                || this
                                    .nodes
                                    .output_place
                                    .as_ref()
                                    .is_some_and(|place| place.pending_screen.is_none()))
                            && this.placement_cursor != Some(screen)
                        {
                            this.placement_cursor = Some(screen);
                            cx.notify();
                        }
                        if this.session.context().mode() == EditorMode::EditAscii
                            && this.drag.is_none()
                            && this.inline_edit.target.is_none()
                        {
                            this.clear_hovered_link_object(cx);
                            let next = this.active_ascii_id().and_then(|id| {
                                let Payload::AsciiArtboard(ascii) =
                                    this.session.document().object_payload(id)?
                                else {
                                    return None;
                                };
                                let layout = ascii_artboard_layout_for(&this.session, id, &ascii)?;
                                if this.ascii.tool == AsciiEditTool::Select
                                    && let Some((oid, lid)) =
                                        this.active_single_selected_ascii_layer_id()
                                    && oid == id
                                    && let Some(layer) = ascii.layer(lid)
                                    && !layer.locked
                                    && layer.is_resizable()
                                    && let Some(rect) =
                                        layer.clamped_rect(ascii.grid_width, ascii.grid_height)
                                    && layout
                                        .hit_test_layer_handle(pointer.position, rect)
                                        .is_some()
                                {
                                    return None;
                                }
                                layout.cell_at(pointer.position).map(|cell| (id, cell))
                            });
                            if next != this.ascii.hover_cell {
                                this.ascii.hover_cell = next;
                                cx.notify();
                            }
                            return;
                        }
                        if this.session.context().mode() == EditorMode::EditComicGrid
                            && this.drag.is_none()
                            && this.inline_edit.target.is_none()
                        {
                            this.clear_hovered_link_object(cx);
                            this.update_comic_hover(pointer.position, cx);
                            return;
                        }
                        this.update_hovered_link_object(&pointer, cx);
                        if this
                            .path_edit
                            .pen
                            .as_ref()
                            .is_some_and(|p| p.drag.is_none())
                        {
                            let mods = window.modifiers();
                            let world = this.session.context().viewport().screen_to_world(screen);
                            let keys = GestureKeys {
                                shift: mods.shift,
                                control: mods.control || mods.platform,
                                alt: mods.alt,
                            };
                            if this.update_pen(screen, world, keys) {
                                cx.notify();
                            }
                        } else if this.session.context().mode() == EditorMode::EditPath {
                            this.update_path_edit_hover(screen, window.modifiers().alt, cx);
                        }
                        if this.prompt_palette.is_picking() {
                            let world = this
                                .session
                                .context()
                                .viewport()
                                .screen_to_world(screen);
                            this.update_prompt_palette_pick_hover(
                                pointer.hit.as_deref(),
                                world,
                                cx,
                            );
                            return;
                        }
                        if this.ai_nodes.is_picking() {
                            let world = this
                                .session
                                .context()
                                .viewport()
                                .screen_to_world(screen);
                            this.update_prompt_node_pick_hover(
                                pointer.hit.as_deref(),
                                world,
                                cx,
                            );
                            return;
                        }
                        if this.inline_edit.target.is_none()
                            && this.session.context().mode() == EditorMode::Object
                        {
                            if this.nodes.place_picker.is_none() {
                                if this.nodes.flow.update_cursor(pointer.position) {
                                    cx.notify();
                                } else if !this.nodes.flow.is_carrying() {
                                    this.update_hovered_wire(screen, cx);
                                }
                            }
                            this.update_socket_hover(screen, cx);
                            this.update_color_palette_hover(pointer.position, cx);
                        }
                        if !placing
                            && has_placement_preview(this.session.context().tool())
                            && this.inline_edit.target.is_none()
                        {
                            this.placement_cursor = Some(screen);
                            cx.notify();
                        }
                    });
                }
            })
            .on_key_down({
                let view = cx.entity();
                move |ev, window, cx| {
                    view.update(cx, |this, cx| this.handle_workspace_key(ev, window, cx))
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
                move |at, keys, window, cx| {
                    view.update(cx, |this, cx| this.on_drag_up(at, keys, window, cx));
                }
            })
            .on_scroll({
                let view = cx.entity();
                move |at, delta, window, cx| {
                    view.update(cx, |this, cx| {
                        let mods = window.modifiers();
                        if !mods.control
                            && !mods.platform
                            && (this.try_scroll_selected_document(at, delta, cx)
                                || this
                                    .try_scroll_selected_scheduled_tasks(at, delta, mods.shift, cx)
                                || this.try_scroll_selected_copy_files(at, delta, cx)
                                || this.try_scroll_comic_panel_content(at, delta, cx))
                        {
                            return;
                        }
                        this.nodes.hovered_wire = None;
                        this.nodes.hovered_wire_cursor = None;
                        let zoom = this.session.context().viewport().zoom();
                        let factor = if delta > 0.0 { 1.1 } else { 0.9 };
                        this.session
                            .context_mut()
                            .viewport_mut()
                            .zoom_at(Vec2::new(at.x.as_f32(), at.y.as_f32()), zoom * factor);
                        this.cancel_camera_motion();
                        this.note_zoom_interaction(cx);
                        cx.notify();
                    });
                }
            })
            .on_pan_start({
                let view = cx.entity();
                move |at, _, cx| {
                    view.update(cx, |this, cx| this.begin_middle_timeline_pan(at, cx));
                }
            })
            .on_pan({
                let view = cx.entity();
                move |delta, _, cx| {
                    view.update(cx, |this, cx| {
                        if this.update_middle_timeline_pan(delta, cx) {
                            return;
                        }
                        this.nodes.hovered_wire = None;
                        this.nodes.hovered_wire_cursor = None;
                        this.session
                            .context_mut()
                            .viewport_mut()
                            .pan_by_screen(Vec2::new(delta.x.as_f32(), delta.y.as_f32()));
                        this.cancel_camera_motion();
                        cx.notify();
                    });
                }
            })
            .on_pan_end({
                let view = cx.entity();
                move |_, cx| {
                    view.update(cx, |this, _| {
                        this.scheduled.middle_timeline_pan = None;
                    });
                }
            })
            .on_new({
                let view = cx.entity();
                move |window, cx| {
                    view.update(cx, |this, cx| this.open_new_modal(window, cx));
                }
            })
            .on_new_window({
                let view = cx.entity();
                move |window, cx| {
                    view.update(cx, |this, cx| this.open_new_window(None, window, cx));
                }
            })
            .on_open({
                let view = cx.entity();
                move |window, cx| {
                    view.update(cx, |this, cx| this.open_open_modal(window, cx));
                }
            })
            .recovery_count(self.doc_io.pending_recoveries.len())
            .on_open_recovery({
                let view = cx.entity();
                move |window, cx| {
                    view.update(cx, |this, cx| this.open_recovery_modal(window, cx));
                }
            })
            .on_open_recent({
                let view = cx.entity();
                move |id, window, cx| {
                    view.update(cx, |this, cx| {
                        this.open_recent_path(PathBuf::from(id.as_ref()), window, cx);
                    });
                }
            })
            .on_open_recent_in_new_window({
                let view = cx.entity();
                move |id, window, cx| {
                    view.update(cx, |this, cx| {
                        this.open_new_window(Some(PathBuf::from(id.as_ref())), window, cx);
                    });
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
                        this.chrome.toggle_settings();
                        if this.chrome.settings_open {
                            match this.themes.settings_tab {
                                gpui_duckx::SettingsTab::Ai => {
                                    this.maybe_auto_probe_ai_provider(cx);
                                    this.refresh_models_plugins_snapshot();
                                }
                                gpui_duckx::SettingsTab::Addons => {
                                    this.refresh_addons_from_disk(cx);
                                    this.refresh_models_plugins_snapshot();
                                    this.maybe_check_builtin_addons(cx);
                                    this.maybe_probe_runtime_health(cx);
                                }
                                _ => {}
                            }
                        }
                        cx.notify();
                    });
                }
            })
            .on_search({
                let view = cx.entity();
                move |window, cx| {
                    view.update(cx, |this, cx| {
                        if this.place_search.is_open() || this.place_search_allowed() {
                            this.toggle_place_search(window, cx);
                        }
                    });
                }
            })
            .on_prompt_palette({
                let view = cx.entity();
                move |window, cx| {
                    view.update(cx, |this, cx| {
                        this.toggle_prompt_palette(window, cx);
                    });
                }
            })
            .theme(theme.clone())
            .density(density);
        if let Some(bottom_left) = self.bottom_left_controls(&theme, density, cx) {
            workspace = workspace.bottom_left(bottom_left);
        }
        if let Some(update_button) = self.update_title_button(&theme, density, cx) {
            workspace = workspace.window_controls_leading(update_button);
        }
        if self.themes.topbar_recent_enabled {
            workspace = workspace.recent_files(self.chrome.topbar_recent_entries());
        }
        let node_stage_layer = self.node_graph_stage_layer(&theme, density, window, cx);
        let mut extra_stage_overlay: Option<AnyElement> = None;
        if let Some(target) = self.inline_edit.target {
            let id = target.object_id();
            let zoom = self.session.context().viewport().zoom();
            let mut palette_rename_pill: Option<(Bounds<Pixels>, Rgba)> = None;
            let overlay_spec = project_bounds(&self.session, id).and_then(|bounds| {
                let payload = self.session.document().object_payload(id)?;
                match (target, payload) {
                    (EditTarget::Text(_), Payload::Text(text)) => {
                        Some((bounds, text_paint(&text, zoom)))
                    }
                    (EditTarget::Bookmark(_), Payload::Bookmark(bm)) => {
                        Some((bounds, bookmark_paint(&bm, zoom)))
                    }
                    (EditTarget::CodeBody(_), Payload::CodeBlock(code)) => {
                        let layout = DocumentHeaderLayout::compute(bounds, zoom, false);
                        Some((layout.body_bounds, code_body_paint(&code, zoom)))
                    }
                    (EditTarget::CodeFilename(_), Payload::CodeBlock(code)) => {
                        let layout = DocumentHeaderLayout::compute(bounds, zoom, false);
                        let mut paint = document_filename_paint(code.theme, zoom);
                        paint.padding_y =
                            ((layout.filename_bounds.size.height - paint.line_height) * 0.5)
                                .max(px(0.0));
                        Some((layout.filename_bounds, paint))
                    }
                    (EditTarget::MarkdownBody(_), Payload::Markdown(md)) => {
                        let layout = DocumentHeaderLayout::compute(bounds, zoom, true);
                        Some((layout.body_bounds, markdown_body_paint(&md, zoom)))
                    }
                    (EditTarget::MarkdownFilename(_), Payload::Markdown(md)) => {
                        let layout = DocumentHeaderLayout::compute(bounds, zoom, true);
                        let mut paint = document_filename_paint(md.theme, zoom);
                        paint.padding_y =
                            ((layout.filename_bounds.size.height - paint.line_height) * 0.5)
                                .max(px(0.0));
                        Some((layout.filename_bounds, paint))
                    }
                    (EditTarget::TodoTitle(_), Payload::TodoList(todo)) => {
                        let layout = todo_list_layout_for(&self.session, id, &todo)?;
                        let mut paint = todo_title_paint(zoom, theme.text.primary);
                        paint.padding_y = ((layout.title_bounds.size.height - paint.line_height)
                            * 0.5)
                            .max(px(0.0));
                        Some((layout.title_bounds, paint))
                    }
                    (EditTarget::ColorPaletteTitle(_), Payload::ColorPalette(pal)) => {
                        let layout = color_palette_layout_for(&self.session, id, &pal)?;
                        let mut paint = color_palette_title_paint(&pal, zoom, theme.text.primary);
                        paint.padding_y = ((layout.title_bounds.size.height - paint.line_height)
                            * 0.5)
                            .max(px(0.0));
                        Some((layout.title_bounds, paint))
                    }
                    (
                        EditTarget::ColorPaletteSwatchName(_, swatch_id),
                        Payload::ColorPalette(pal),
                    ) => {
                        let layout = color_palette_layout_for(&self.session, id, &pal)?;
                        let (pill_bounds, text_bounds, swatch_color, paint) =
                            color_palette::color_palette_swatch_name_edit_spec(
                                &layout, swatch_id, &pal, zoom, &theme,
                            )?;
                        palette_rename_pill = Some((pill_bounds, swatch_color));
                        Some((text_bounds, paint))
                    }
                    (EditTarget::TodoTaskLabel(_, task_id), Payload::TodoList(todo)) => {
                        let layout = todo_list_layout_for(&self.session, id, &todo)?;
                        let row = layout.tasks.iter().find(|r| r.task_id == task_id)?;
                        let completed = todo.task(task_id).is_some_and(|t| t.completed);
                        let color = if completed {
                            theme.accent
                        } else {
                            theme.text.primary
                        };
                        let mut paint = todo_task_label_paint(&todo, zoom, color);
                        paint.padding_y =
                            ((row.label_bounds.size.height - paint.line_height) * 0.5).max(px(0.0));
                        Some((row.label_bounds, paint))
                    }
                    (EditTarget::TodoTaskDetail(_, task_id), Payload::TodoList(todo)) => {
                        let layout = todo_list_layout_for(&self.session, id, &todo)?;
                        let row = layout.tasks.iter().find(|r| r.task_id == task_id)?;
                        let detail_bounds = row.detail_bounds?;
                        Some((
                            detail_bounds,
                            todo_task_detail_paint(&todo, zoom, theme.text.secondary),
                        ))
                    }
                    (EditTarget::ScheduledTasksTitle(_), Payload::ScheduledTasks(grid)) => {
                        let layout = scheduled_tasks_layout_for(&self.session, id, &grid)?;
                        let mut paint =
                            scheduled_tasks_title_paint(&grid, zoom, theme.text.primary);
                        paint.padding_y = ((layout.title_bounds.size.height - paint.line_height)
                            * 0.5)
                            .max(px(0.0));
                        Some((layout.title_bounds, paint))
                    }
                    (EditTarget::ScheduledTaskName(_, task_id), Payload::ScheduledTasks(grid)) => {
                        let layout = scheduled_tasks_layout_for(&self.session, id, &grid)?;
                        let row = layout.rows.iter().find(|r| r.task_id == task_id)?;
                        let mut paint =
                            scheduled_tasks_small_paint(&grid, zoom, theme.text.primary, px(0.0));
                        paint.padding_y =
                            ((row.name_bounds.size.height - paint.line_height) * 0.5).max(px(0.0));
                        Some((row.name_bounds, paint))
                    }
                    (
                        EditTarget::ScheduledBarName(_, task_id, bar_id),
                        Payload::ScheduledTasks(grid),
                    ) => {
                        let layout = scheduled_tasks_layout_for(&self.session, id, &grid)?;
                        let row = layout.rows.iter().find(|r| r.task_id == task_id)?;
                        let bar = row.bars.iter().find(|b| b.bar_id == bar_id)?;
                        let mut paint = scheduled_tasks_small_paint(
                            &grid,
                            zoom,
                            Color::WHITE,
                            px(6.0 * zoom.max(0.05)),
                        );
                        paint.padding_y =
                            ((bar.bounds.size.height - paint.line_height) * 0.5).max(px(0.0));
                        Some((bar.bounds, paint))
                    }
                    (EditTarget::AsciiTitle(_), Payload::AsciiArtboard(ascii)) => {
                        let layout = ascii_artboard_layout_for(&self.session, id, &ascii)?;
                        let mut paint = ascii_title_paint(&ascii, zoom, theme.text.primary);
                        paint.padding_y = ((layout.title_bounds.size.height - paint.line_height)
                            * 0.5)
                            .max(px(0.0));
                        Some((layout.title_bounds, paint))
                    }
                    (EditTarget::CopyFilesLabel(_), Payload::CopyFiles(cf)) => {
                        let scan_state = self.copy_files.widget_scans.get(&id);
                        let layout = copy_files_layout_for(&self.session, id, &cf, scan_state)?;
                        let mut paint = copy_files_label_paint(&cf, zoom, theme.text.primary);
                        paint.padding_y = ((layout.label_bounds.size.height - paint.line_height)
                            * 0.5)
                            .max(px(0.0));
                        Some((layout.label_bounds, paint))
                    }
                    (EditTarget::FrameName(_), Payload::Frame(_)) => {
                        frame::frame_name_edit_spec(bounds, &theme, density, zoom)
                    }
                    (EditTarget::NodeName(_), Payload::Node(node)) => {
                        nodes_ui::node_name_edit_spec(bounds, &node, &theme, density, zoom)
                    }
                    _ => None,
                }
            });
            if let Some((frame, appearance)) = overlay_spec
                && let Some(session) = self.inline_edit.session.clone()
            {
                session.update(cx, |session, _| {
                    session.frame = frame;
                    session.appearance = appearance;
                });
                extra_stage_overlay = if let Some((pill_bounds, swatch_color)) = palette_rename_pill
                {
                    let dot_top = ((f32::from(pill_bounds.size.height) - 8.0) * 0.5).max(0.0);
                    Some(
                        div()
                            .absolute()
                            .inset_0()
                            .child(
                                div()
                                    .absolute()
                                    .left(pill_bounds.origin.x)
                                    .top(pill_bounds.origin.y)
                                    .w(pill_bounds.size.width)
                                    .h(pill_bounds.size.height)
                                    .rounded(px(theme.frame.radius(FrameTier::Small)))
                                    .bg(to_hsla(theme.field.bg))
                                    .border_1()
                                    .border_color(to_hsla(theme.accent))
                                    .shadow(elevation_shadows(&theme, Elevation::Floating))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .child(
                                        div()
                                            .absolute()
                                            .left(px(6.0))
                                            .top(px(dot_top))
                                            .w(px(8.0))
                                            .h(px(8.0))
                                            .rounded(px(2.5))
                                            .bg(to_hsla(ui_color(swatch_color)))
                                            .border_1()
                                            .border_color(to_hsla(Color::rgba8(0, 0, 0, 0.16))),
                                    ),
                            )
                            .child(session)
                            .into_any_element(),
                    )
                } else {
                    Some(session.into_any_element())
                };
            } else {
                self.drop_text_edit();
            }
        } else if let Some(ghost) = self.output_image_place_overlay(&theme) {
            extra_stage_overlay = Some(ghost);
        } else if let Some(ghost) = self.svg_place_overlay(&theme) {
            extra_stage_overlay = Some(ghost);
        } else if let Some(ghost) = self.png_place_overlay(&theme) {
            extra_stage_overlay = Some(ghost);
        } else if let Some(ghost) = self.emoji_place_overlay(&theme) {
            extra_stage_overlay = Some(ghost);
        } else if let Some(ghost) = self.palette_place_overlay(&theme) {
            extra_stage_overlay = Some(ghost);
        } else if self.menu.is_some() || self.nodes.param_context_menu.is_some() {
            // ContextMenu renders in `workspace.overlay(...)` below so it paints above ObjectBar.
        } else if let Some(popup) = self.scheduled_view_menu_overlay(&theme, density, cx) {
            extra_stage_overlay = Some(popup.into_any_element());
        } else if let Some(popup) = self.scheduled_color_picker_overlay(&theme, density, cx) {
            extra_stage_overlay = Some(popup.into_any_element());
        } else if let Some(popup) = self.polygon_popup(&theme, density, cx) {
            extra_stage_overlay = Some(popup.into_any_element());
        } else if let Some(overlay) = self.draft_controls(&theme, density, cx) {
            extra_stage_overlay = Some(overlay.into_any_element());
        } else if let Some(ghost) = self.wire_duplicate_overlay(&theme) {
            extra_stage_overlay = Some(ghost);
        } else if let Some(ghost) = self.placement_preview_overlay(&theme) {
            extra_stage_overlay = Some(ghost);
        }
        let frame_labels_layer = self.frame_labels_stage_layer(&theme, density, cx);
        let pip_highlights_layer = self.pip_highlights_stage_layer(&theme, density, cx);
        let link_badge_layer = self.link_badge_stage_layer(&theme, density, cx);
        let place_search =
            self.place_search_overlay(&theme, density, size(px(screen.x), px(screen.y)), cx);
        let prompt_palette = self.prompt_palette_overlay(
            &theme,
            density,
            size(px(screen.x), px(screen.y)),
            window,
            cx,
        );
        self.sync_plugin_objects(window, cx);
        let flip_progress = self.flip_progress_overlay(&theme, density);
        let text_extract_progress = self.text_extract_progress_overlay(&theme, density);
        let text_translate_progress = self.text_translate_progress_overlay(&theme, density);
        let mut stage_layers = Vec::new();
        if let Some(flow_pins) = self.flow_stage_layer(&theme, density) {
            stage_layers.push(flow_pins);
        }
        if let Some(frame_labels) = frame_labels_layer {
            stage_layers.push(frame_labels);
        }
        if let Some(pip_highlights) = pip_highlights_layer {
            stage_layers.push(pip_highlights);
        }
        if let Some(nodes) = node_stage_layer {
            stage_layers.push(nodes);
        }
        if let Some(link_badge) = link_badge_layer {
            stage_layers.push(link_badge);
        }
        if let Some(key_overlay) = self.key_object_overlay_layer(&theme) {
            stage_layers.push(key_overlay);
        }
        if let Some(guides) = self.snap_guide_layer(&theme) {
            stage_layers.push(guides);
        }
        if let Some(pick_hl) = self.prompt_palette_pick_overlay(&theme) {
            stage_layers.push(pick_hl);
        }
        if let Some(pick_hl) = self.prompt_node_pick_overlay(&theme, density, cx) {
            stage_layers.push(pick_hl);
        }
        if let Some(grad_handles) = self.gradient_handles_stage_layer(&theme) {
            stage_layers.push(grad_handles);
        }
        if let Some(ascii_handles) = self.ascii_layer_handles_stage_layer(&theme, cx) {
            stage_layers.push(ascii_handles);
        }
        if let Some(extra) = extra_stage_overlay {
            stage_layers.push(extra);
        }
        if let Some(progress) = flip_progress {
            stage_layers.push(progress);
        }
        if let Some(progress) = text_extract_progress {
            stage_layers.push(progress);
        }
        if let Some(progress) = text_translate_progress {
            stage_layers.push(progress);
        }
        if let Some(iso_bar) = self.group_isolation_bar_layer(&theme, density, cx) {
            stage_layers.push(iso_bar);
        }
        if let Some(cursor_layer) = self.live_ai_cursor_layer(&theme, density, window) {
            stage_layers.push(cursor_layer);
        }
        if let Some(presence_bar) = self.live_ai_presence_bar_layer(&theme, density, cx) {
            stage_layers.push(presence_bar);
        }
        if self.step_palette_swatch_sway() {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        if let Some(swatch_pill) = self.palette_swatch_drag_overlay(&theme) {
            stage_layers.push(swatch_pill);
        }
        if let Some(layer) = stack_stage_layers(stage_layers) {
            workspace = workspace.stage_overlay(layer);
        }
        if let Some(bar) = self.node_tool_bar(&theme, density, cx) {
            workspace = workspace.object_bar(bar);
            // Selected images, text, paths, and other non-node objects keep the
            // same follow bar they have on the Select tool.
            if let Some(bar) = self.active_object_bar(&theme, density, cx) {
                workspace = workspace.follow_object_bar(bar);
            }
        } else if let Some(bar) = self.frame_tool_bar(&theme, density, cx) {
            workspace = workspace.object_bar(bar);
            if let Some(bar) = self.active_object_bar(&theme, density, cx) {
                workspace = workspace.follow_object_bar(bar);
            }
        } else if let Some(bar) = self.active_object_bar(&theme, density, cx) {
            workspace = workspace.follow_object_bar(bar);
        } else if let Some(bar) = self.draw_tool_bar(&theme, density, cx) {
            workspace = workspace.object_bar(bar);
        } else if let Some(bar) = self.flow_tool_bar(&theme, density, cx) {
            workspace = workspace.object_bar(bar);
        }
        workspace = if self.chrome.assets_open {
            let tab = self.chrome.assets_tab;
            let info = object_info_details(
                &self.session,
                &mut self.images,
                Some(&self.animated.gallery),
                &self.nodes.sinks,
            );
            let items = asset_entries(&self.session);
            let selected = selected_asset_entry_id(&self.session);
            let mut panel = AssetsPanel::new(tab)
                .object_rows(info.rows)
                .object_tags(info.tags)
                .items(items)
                .selected(selected)
                .on_tab({
                    let view = cx.entity();
                    move |tab, _, cx| {
                        view.update(cx, |this, cx| {
                            this.chrome.assets_tab = tab;
                            this.custom_svg.close_popovers();
                            this.custom_png.close_popovers();
                            cx.notify();
                        });
                    }
                })
                .on_close({
                    let view = cx.entity();
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.chrome.assets_open = false;
                            this.custom_svg.close_popovers();
                            this.custom_png.close_popovers();
                            cx.notify();
                        });
                    }
                })
                .on_select({
                    let view = cx.entity();
                    move |id, window, cx| {
                        view.update(cx, |this, cx| {
                            this.focus_asset_entry(id.as_ref(), window, cx);
                        });
                    }
                })
                .theme(theme.clone())
                .density(density);
            if let Some(name_editor) = self.object_info_name_editor(&theme, density, cx) {
                panel = panel.object_name_editor(name_editor);
            }
            let panel_parts = match tab {
                AssetsTab::Svg => Some(self.build_svg_panel_parts(window, &theme, density, cx)),
                AssetsTab::Png => Some(self.build_png_panel_parts(window, &theme, density, cx)),
                AssetsTab::Emoji => Some(self.build_emoji_panel_parts(window, &theme, density, cx)),
                AssetsTab::Palette => {
                    Some(self.build_palette_panel_parts(window, &theme, density, cx))
                }
                AssetsTab::Assets => None,
            };
            if let Some((header_ext, body)) = panel_parts {
                panel = panel
                    .header_extension(header_ext)
                    .body(body)
                    .content_scroll(false);
            }
            workspace.assets_panel(panel)
        } else {
            workspace.on_open_assets({
                let view = cx.entity();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.chrome.assets_open = true;
                        cx.notify();
                    });
                }
            })
        };
        if let Some(toast) = &self.chrome.toast {
            workspace = workspace.snackbar(
                Snackbar::new(toast.kind, toast.message.clone())
                    .id(SharedString::from(format!("editor-toast-{}", toast.id)))
                    .exiting(toast.exiting)
                    .theme(theme.clone())
                    .density(density),
            );
        }
        if self.tasks.has_visible() {
            let items = self.tasks.to_process_items();
            workspace = workspace.bottom_right(
                ProcessManager::new(items)
                    .expanded(self.task_ui.process_manager_expanded)
                    .phase(loading_phase)
                    .on_toggle({
                        let view = cx.entity();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.task_ui.process_manager_expanded =
                                    !this.task_ui.process_manager_expanded;
                                cx.notify();
                            });
                        }
                    })
                    .on_cancel({
                        let view = cx.entity();
                        move |item_id, _, cx| {
                            view.update(cx, |this, cx| {
                                if let Some(id) = TaskManager::parse_process_id(item_id.as_ref()) {
                                    this.cancel_task(id, cx);
                                }
                            });
                        }
                    })
                    .on_cancel_all({
                        let view = cx.entity();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.cancel_all_tasks(cx);
                            });
                        }
                    })
                    .on_dismiss({
                        let view = cx.entity();
                        move |item_id, _, cx| {
                            view.update(cx, |this, cx| {
                                if let Some(id) = TaskManager::parse_process_id(item_id.as_ref()) {
                                    this.tasks.dismiss(id);
                                    cx.notify();
                                }
                            });
                        }
                    })
                    .on_clear_finished({
                        let view = cx.entity();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.tasks.clear_finished();
                                cx.notify();
                            });
                        }
                    })
                    .on_copy({
                        let view = cx.entity();
                        move |_, _, _, cx| {
                            view.update(cx, |this, cx| {
                                this.show_toast(SnackbarKind::Info, "Copied process log", cx);
                            });
                        }
                    })
                    .on_copy_all({
                        let view = cx.entity();
                        move |_, _, cx| {
                            view.update(cx, |this, cx| {
                                this.show_toast(
                                    SnackbarKind::Info,
                                    "Copied all process logs",
                                    cx,
                                );
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            );
        }
        // Dialogs sit above every modal (for example Save? over the update modal).
        if let Some(dialog) = self.dialog_overlay(&theme, density, window, cx) {
            workspace = workspace.dialog(dialog);
        }
        let mut has_modal_overlay = true;
        if let Some(file_op_modal) = self.file_op_overlay(&theme, density) {
            workspace = workspace.overlay(file_op_modal);
        } else if let Some(crop_modal) =
            self.crop_overlay(window.viewport_size(), &theme, density, window, cx)
        {
            workspace = workspace.overlay(crop_modal);
        } else if let Some(recovery_modal) = self.recovery_modal_overlay(&theme, density, cx) {
            workspace = workspace.overlay(recovery_modal);
        } else if self.chrome.new_doc_modal_open {
            let entries = self.chrome.new_document_entries();
            workspace = workspace.overlay(
                NewDocumentModal::new()
                    .recent(entries)
                    .scroll_handle(self.chrome.new_doc_recent_scroll.clone())
                    .on_close({
                        let view = cx.entity();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.chrome.new_doc_modal_open = false;
                                cx.notify();
                            });
                        }
                    })
                    .on_new({
                        let view = cx.entity();
                        move |window, cx| {
                            view.update(cx, |this, cx| this.request_new_document(window, cx));
                        }
                    })
                    .on_new_window({
                        let view = cx.entity();
                        move |window, cx| {
                            view.update(cx, |this, cx| {
                                this.chrome.new_doc_modal_open = false;
                                this.open_new_window(None, window, cx);
                                cx.notify();
                            });
                        }
                    })
                    .on_open_recent({
                        let view = cx.entity();
                        move |id, window, cx| {
                            view.update(cx, |this, cx| {
                                this.open_recent_or_recovery(id, window, cx);
                            });
                        }
                    })
                    .on_open_recent_in_new_window({
                        let view = cx.entity();
                        move |id, window, cx| {
                            view.update(cx, |this, cx| {
                                this.chrome.new_doc_modal_open = false;
                                if let Some(slot_id) =
                                    crate::file_ops::parse_recovery_entry_id(id.as_ref())
                                {
                                    this.recover_slot_by_id(slot_id, true, window, cx);
                                } else {
                                    this.open_new_window(
                                        Some(PathBuf::from(id.as_ref())),
                                        window,
                                        cx,
                                    );
                                    cx.notify();
                                }
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            );
        } else if self.chrome.open_doc_modal_open {
            let entries = self.chrome.recent_modal_entries();
            workspace = workspace.overlay(
                OpenDocumentModal::new()
                    .recent(entries)
                    .scroll_handle(self.chrome.open_doc_recent_scroll.clone())
                    .on_close({
                        let view = cx.entity();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.chrome.open_doc_modal_open = false;
                                cx.notify();
                            });
                        }
                    })
                    .on_open_disk({
                        let view = cx.entity();
                        move |window, cx| {
                            view.update(cx, |this, cx| this.request_open_from_disk(window, cx));
                        }
                    })
                    .recovery_count(self.doc_io.pending_recoveries.len())
                    .on_open_recovery({
                        let view = cx.entity();
                        move |window, cx| {
                            view.update(cx, |this, cx| this.open_recovery_modal(window, cx));
                        }
                    })
                    .on_open_recent({
                        let view = cx.entity();
                        move |id, window, cx| {
                            view.update(cx, |this, cx| {
                                this.open_recent_path(PathBuf::from(id.as_ref()), window, cx);
                            });
                        }
                    })
                    .on_open_recent_in_new_window({
                        let view = cx.entity();
                        move |id, window, cx| {
                            view.update(cx, |this, cx| {
                                this.chrome.open_doc_modal_open = false;
                                this.open_new_window(
                                    Some(PathBuf::from(id.as_ref())),
                                    window,
                                    cx,
                                );
                                cx.notify();
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density),
            );
        } else if let Some(frame_append_modal) =
            self.frame_append_modal_overlay(&theme, density, cx)
        {
            workspace = workspace.overlay(frame_append_modal);
        } else if let Some(update_modal) = self.update_modal_overlay(&theme, density, cx) {
            workspace = workspace.overlay(update_modal);
        } else if self.chrome.settings_open {
            // Center in the window. The canvas screen size can stay short until the
            // stage reports a real height, which pins the modal to the top.
            let viewport = window.viewport_size();
            let geometry = self
                .chrome
                .settings_geometry
                .unwrap_or_else(|| SettingsModal::default_geometry(viewport));
            let mut settings_props = self.themes.settings_props();
            settings_props.ai_providers = self.ai.props();
            settings_props.models_plugins = self.models_plugins_props();
            settings_props.about = self.update.about_props();
            workspace = workspace.overlay(
                SettingsModal::new(settings_props)
                    .floating(geometry)
                    .on_close({
                        let view = cx.entity();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.themes.flush_overrides();
                                this.chrome.settings_open = false;
                                cx.notify();
                            });
                        }
                    })
                    .on_geometry_change({
                        let view = cx.entity();
                        move |geometry, _, cx| {
                            view.update(cx, |this, cx| {
                                this.chrome.settings_geometry = Some(geometry);
                                cx.notify();
                            });
                        }
                    })
                    .on_tab({
                        let view = cx.entity();
                        move |tab, _, cx| {
                            view.update(cx, |this, cx| {
                                this.themes.settings_tab = tab;
                                match tab {
                                    gpui_duckx::SettingsTab::Ai => {
                                        this.maybe_auto_probe_ai_provider(cx);
                                        this.refresh_models_plugins_snapshot();
                                    }
                                    gpui_duckx::SettingsTab::Addons => {
                                        this.refresh_addons_from_disk(cx);
                                        this.refresh_models_plugins_snapshot();
                                        this.maybe_check_builtin_addons(cx);
                                        this.maybe_probe_runtime_health(cx);
                                    }
                                    _ => {}
                                }
                                cx.notify();
                            });
                        }
                    })
                    .on_toggle_grid({
                        let view = cx.entity();
                        move |on, _, cx| {
                            view.update(cx, |this, cx| {
                                this.themes.set_show_grid(on);
                                cx.notify();
                            });
                        }
                    })
                    .on_grid_style({
                        let view = cx.entity();
                        move |style, _, cx| {
                            view.update(cx, |this, cx| {
                                this.themes.set_grid_style(style);
                                cx.notify();
                            });
                        }
                    })
                    .on_toggle_snap({
                        let view = cx.entity();
                        move |on, _, cx| {
                            view.update(cx, |this, cx| {
                                this.themes.set_snap_to_grid(on);
                                cx.notify();
                            });
                        }
                    })
                    .on_toggle_topbar_recent({
                        let view = cx.entity();
                        move |on, _, cx| {
                            view.update(cx, |this, cx| {
                                this.themes.set_topbar_recent_enabled(on);
                                if on {
                                    this.chrome.refresh_recent_existence();
                                }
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
                                this.themes.set_bento_gap(value);
                                cx.notify();
                            });
                        }
                    })
                    .on_motion_preference({
                        let view = cx.entity();
                        move |pref, _, cx| {
                            view.update(cx, |this, cx| {
                                this.themes.set_motion_preference(pref);
                                gpui_duckx::apply_motion_preference(cx, pref);
                                cx.notify();
                            });
                        }
                    })
                    .on_camera_smoothness({
                        let view = cx.entity();
                        move |value, _, cx| {
                            view.update(cx, |this, cx| {
                                this.themes.set_camera_smoothness(value);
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
                    .on_ai_provider_event({
                        let view = cx.entity();
                        move |event, _, cx| {
                            view.update(cx, |this, cx| this.on_ai_provider_event(event, cx));
                        }
                    })
                    .on_models_plugins_event({
                        let view = cx.entity();
                        move |event, window, cx| {
                            view.update(cx, |this, cx| {
                                this.on_models_plugins_event(event, window, cx);
                            });
                        }
                    })
                    .on_check_update({
                        let view = cx.entity();
                        move |_, cx| {
                            view.update(cx, |this, cx| this.about_update_clicked(cx));
                        }
                    })
                    .on_open_url(|url, _, cx| cx.open_url(url.as_ref()))
                    .theme(theme.clone())
                    .density(density),
            );
        } else {
            has_modal_overlay = false;
        }
        let mut top_overlays: Vec<AnyElement> = Vec::new();
        if let Some(palette) = prompt_palette {
            top_overlays.push(palette);
        }
        if !has_modal_overlay
            && let Some(search) = place_search
        {
            top_overlays.push(search);
        }
        if let Some(translate_modal) = self.text_translate_modal_overlay(&theme, density, cx) {
            top_overlays.push(translate_modal);
        } else if let Some(extract_modal) = self.text_extract_modal_overlay(&theme, density, cx) {
            top_overlays.push(extract_modal);
        } else if let Some(copy_files_modal) =
            self.copy_files_modal_overlay(window.viewport_size(), &theme, density, cx)
        {
            top_overlays.push(copy_files_modal);
        } else if let Some(recovery_modal) =
            crate::package_recovery_modal::package_recovery_modal_overlay(self, &theme, density, cx)
        {
            top_overlays.push(recovery_modal);
        } else if let Some(quick_look) = self.quick_look_overlay(window, &theme, cx) {
            top_overlays.push(quick_look);
        } else if let Some(svg_name_modal) =
            self.svg_name_modal_overlay(window, &theme, density, cx)
        {
            top_overlays.push(svg_name_modal);
        } else if let Some(svg_menu) = self.custom_svg.context_menu.clone() {
            top_overlays.push(
                self.svg_library_context_menu(&svg_menu, &theme, density, cx)
                    .into_any_element(),
            );
        } else if let Some(palette_name_modal) =
            self.palette_name_modal_overlay(window, &theme, density, cx)
        {
            top_overlays.push(palette_name_modal);
        } else if let Some(palette_menu) = self.palette_library.context_menu.clone() {
            top_overlays.push(self.palette_library_context_menu(&palette_menu, &theme, density, cx));
        } else if let Some(menu) = &self.menu {
            top_overlays.push(self.context_menu(menu, &theme, density, cx).into_any_element());
        } else if let Some(param_menu) = &self.nodes.param_context_menu {
            top_overlays.push(
                self.node_param_context_menu(param_menu, &theme, density, cx)
                    .into_any_element(),
            );
        } else if let Some(preset_menu) = &self.styles.preset_context_menu {
            top_overlays.push(
                self.style_preset_delete_menu(preset_menu, &theme, density, cx)
                    .into_any_element(),
            );
        } else if let Some(img_modal) =
            self.ascii_image_modal_overlay(window.viewport_size(), &theme, density, cx)
        {
            top_overlays.push(img_modal);
        } else if let Some(stamps_modal) =
            self.ascii_stamps_modal_overlay(window.viewport_size(), &theme, density, cx)
        {
            top_overlays.push(stamps_modal);
        } else if let Some(layer_modal) =
            self.path_layer_overlay(window.viewport_size(), &theme, density, cx)
        {
            top_overlays.push(layer_modal);
        } else if let Some(group_layers_modal) =
            self.group_layers_overlay(window.viewport_size(), &theme, density, cx)
        {
            top_overlays.push(group_layers_modal);
        } else if let Some(group_interface_modal) =
            self.node_group_editor_overlay(window.viewport_size(), &theme, density, cx)
        {
            top_overlays.push(group_interface_modal);
        }
        if let Some(layers_modal) =
            self.ascii_layers_modal_overlay(window.viewport_size(), &theme, density, cx)
        {
            top_overlays.push(layers_modal);
        }
        for plugin_overlay in self.plugin_ui_overlays(cx) {
            top_overlays.push(
                div()
                    .absolute()
                    .top(px(64.0))
                    .right(px(16.0))
                    .child(plugin_overlay)
                    .into_any_element(),
            );
        }
        if top_overlays.len() == 1 {
            workspace = workspace.overlay(top_overlays.pop().unwrap());
        } else if !top_overlays.is_empty()
            && let Some(layer) = stack_stage_layers(top_overlays)
        {
            workspace = workspace.overlay(layer);
        }
        div()
            .size_full()
            .on_drop(
                cx.listener(|this, drag: &custom_svg_ui::DragSvgAsset, window, cx| {
                    this.handle_svg_drop(drag, window, cx);
                }),
            )
            .on_drop(
                cx.listener(|this, drag: &custom_png_ui::DragPngAsset, window, cx| {
                    this.handle_png_drop(drag, window, cx);
                }),
            )
            .on_drop(
                cx.listener(|this, drag: &emoji_ui::DragEmojiAsset, window, cx| {
                    this.handle_emoji_drop(drag, window, cx);
                }),
            )
            .on_drop(
                cx.listener(
                    |this, drag: &palette_library_ui::DragPaletteAsset, window, cx| {
                        this.handle_palette_drop(drag, window, cx);
                    },
                ),
            )
            .child(workspace)
    }
}

fn stack_stage_layers(layers: Vec<AnyElement>) -> Option<AnyElement> {
    if layers.is_empty() {
        return None;
    }
    // Always pin to the stage surface. A lone `size_full()` child without
    // `absolute().inset_0()` can lay out outside the stage and shift overlays
    // (smart guides) relative to painted shapes.
    let mut layer = div().absolute().inset_0();
    for child in layers {
        layer = layer.child(div().absolute().inset_0().child(child));
    }
    Some(layer.into_any_element())
}
