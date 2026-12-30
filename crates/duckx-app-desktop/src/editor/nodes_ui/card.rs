use super::super::nodes::PinDrag;
use super::pin::{
    NodeCardSurface, PinnedCardLayout, bring_pin_to_front, clamp_pin_box, clamp_pin_origin,
    pin_chrome_insets, pin_chrome_reserve, pin_image_box, pin_param_width, pin_safe_size,
    pin_stage_rect, toggle_pin,
};
use super::*;

impl Editor {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn build_node_card(
        &self,
        obj_id: ObjectId,
        node: &NodePayload,
        surface: NodeCardSurface,
        stage_bounds: &Rc<Cell<Option<Bounds<Pixels>>>>,
        selected: bool,
        zoom: f32,
        theme: &Theme,
        density: Density,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let doc = self.session.document();
        let obj = doc.object(obj_id)?;
        let pinned = matches!(surface, NodeCardSurface::Pinned);
        if node.kind() == NodeKind::Reroute {
            if pinned {
                return None;
            }
            return self.build_reroute_node(
                obj_id,
                node,
                selected,
                zoom,
                stage_bounds,
                theme,
                density,
                cx,
            );
        }
        let is_renaming =
            !pinned && self.inline_edit.target == Some(super::super::EditTarget::NodeName(obj_id));
        let title = if is_renaming {
            String::new()
        } else if obj.name().trim().is_empty() {
            match &node.params {
                NodeParams::Custom(custom) if !custom.title.trim().is_empty() => {
                    custom.title.clone()
                }
                NodeParams::Custom(custom) if !custom.type_id.trim().is_empty() => {
                    custom.type_id.clone()
                }
                _ => node.kind().default_title().to_string(),
            }
        } else {
            obj.name().to_string()
        };
        let pin_layout = pinned.then(|| {
            let screen = self.session.context().viewport().screen_size();
            let stage = pin_stage_rect(stage_bounds.get(), screen);
            let insets = pin_chrome_insets(
                theme,
                density,
                self.has_docked_object_bar(),
                self.chrome.assets_open,
            );
            self.pinned_card_layout(obj_id, node.kind(), theme, density, stage, insets)
        });
        let sockets = if pinned {
            Vec::new()
        } else {
            object_sockets_ui(doc, obj_id)
        };
        let driven_sources = driven_sources_ui(doc, obj_id);
        let view = cx.entity();
        let node_id_str = SharedString::from(if pinned {
            format!("node-pin-{}", node_key(obj_id))
        } else {
            format!("node-{}", node_key(obj_id))
        });
        let has_inputs = doc
            .object_sockets(obj_id)
            .iter()
            .any(|def| def.dir == SocketDir::In);

        let mut flow_state = self.nodes.flow.node_flow_state(obj_id, has_inputs, theme);
        if flow_state == NodeFlowState::Idle
            && let Some(picker) = &self.nodes.wire_move_picker
            && picker.target == obj_id
            && let Some(band) = self.wire_move_band()
        {
            flow_state = NodeFlowState::PickingInput(socket_type_to_ui(band.ty).color(theme));
        }
        let addon_fault = match &node.params {
            NodeParams::Custom(custom) => self.addon_node_fault(obj_id, custom),
            _ => None,
        };
        if flow_state == NodeFlowState::Idle
            && let Some(sink) = self.nodes.sinks.get(&obj_id)
            && matches!(sink.eval_state, SinkEvalUiState::Error(_))
        {
            flow_state = NodeFlowState::Error;
        }
        if addon_fault.is_some() {
            flow_state = NodeFlowState::Error;
        }

        let wiring_active = !self.nodes.flow.is_idle()
            || self.active_wire_drag().is_some()
            || self.nodes.wire_move_picker.is_some()
            || (self.session.context().tool() == ToolKind::Node
                && self.nodes.tool_mode == NodeToolMode::GetSocket);

        let card_width = pin_layout
            .as_ref()
            .map(|layout| layout.card_width)
            .unwrap_or(node.width);
        let mut card = NodeCard::new(node_id_str.clone(), title)
            .icon(if addon_fault.is_some() {
                "alert-triangle"
            } else {
                node.kind().icon()
            })
            .width(px(card_width))
            .metrics_scale(if pinned { 1.0 } else { node.content_scale })
            .zoom(if pinned { 1.0 } else { zoom })
            .selected(selected)
            .collapsed(if pinned { false } else { node.collapsed })
            .dragging(pinned && self.nodes.pin_drag.is_some_and(|drag| drag.id == obj_id))
            .flow_state(flow_state)
            .clicks_pass_through(
                !pinned
                    && (self.nodes.output_place.is_some()
                        || self.nodes.wire_duplicate.is_some()
                        || self.ai_nodes.is_picking()
                        || self.prompt_palette.is_picking()
                        || wiring_active),
            )
            .sockets(sockets)
            .driven_sources(driven_sources);
        if let Some(ref fault) = addon_fault {
            card = card.accent(theme.status.error);
            if !pinned && zoom < gpui_duckx::NODE_COLLAPSED_ZOOM_THRESHOLD {
                card = card.subtitle(fault.badge_label());
            } else {
                let header_theme = if pinned {
                    theme.clone()
                } else {
                    theme.scaled(zoom * node.content_scale)
                };
                card = card.header_action(
                    gpui_duckx::Badge::new(fault.badge_label())
                        .icon("alert-triangle")
                        .color(header_theme.status.error)
                        .filled(true)
                        .theme(header_theme)
                        .density(density),
                );
            }
        }
        let editable = pinned
            || self
                .session
                .isolated_group()
                .is_none_or(|scope| duckx_core::in_edit_scope(doc, obj_id, scope));
        if node.kind() == NodeKind::NodeGroup && editable {
            let enter = view.clone();
            card = card.on_double_click(move |window, cx| {
                enter.update(cx, |this, cx| {
                    this.enter_group_level(obj_id, None, window, cx);
                });
            });
        }
        if pinned {
            card = card.show_socket_overlay(false).show_output_rail(false);
        } else if !self.themes.show_node_wires {
            card = card.show_socket_overlay(false);
        }
        if !pinned && !self.is_zoom_settling() {
            let current_h = node.height;
            let preserve_height = addon_fault.as_ref().is_some_and(|f| f.is_disconnected());
            let measure_view = view.clone();
            card = card.on_measure(move |measured, cx| {
                let z = zoom.max(0.05);
                let mut world_h = (measured.height.as_f32() / z).clamp(24.0, 2000.0);
                if preserve_height {
                    world_h = world_h.max(current_h);
                }
                if (world_h - current_h).abs() > 0.75 {
                    let v = measure_view.clone();
                    cx.defer(move |cx| {
                        v.update(cx, |this, cx| {
                            if this.session.set_node_measured_height(obj_id, world_h) {
                                cx.notify();
                            }
                        });
                    });
                }
            });
        }
        if editable {
            if matches!(
                node.params,
                NodeParams::NodeGroup(_) | NodeParams::GroupInput | NodeParams::GroupOutput
            ) {
                let header_theme = if pinned {
                    theme.clone()
                } else {
                    theme.scaled(zoom * node.content_scale)
                };
                let iface_view = view.clone();
                card = card.header_action(
                    Button::icon_square("adjustments")
                        .id(SharedString::from(format!("{node_id_str}-interface")))
                        .small()
                        .ghost()
                        .tooltip("Group Interface")
                        .on_click(move |_, cx| {
                            iface_view.update(cx, |this, cx| {
                                this.open_node_group_editor(obj_id, cx);
                            });
                        })
                        .theme(header_theme)
                        .density(density),
                );
            }
            if let NodeParams::Custom(custom) = &node.params
                && custom
                    .param_defs
                    .iter()
                    .any(|d| matches!(d.kind, CustomParamKind::ModelFile { .. }))
            {
                card = card.header_action(self.build_model_info_header_action(
                    obj_id,
                    &node_id_str,
                    custom,
                    pinned,
                    zoom,
                    node.content_scale,
                    theme,
                    density,
                    &view,
                ));
            }
            card = card
                .on_secondary_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            let mut cancelled =
                                this.cancel_output_image_place() || this.cancel_wire_duplicate();
                            if this.nodes.wire_move_picker.take().is_some() {
                                cancelled = true;
                            }
                            if this.nodes.place_picker.take().is_some() {
                                cancelled = true;
                            }
                            if this.nodes.flow.cancel() {
                                cancelled = true;
                            }
                            if this.session.context().tool() == ToolKind::Node
                                && this.nodes.tool_mode == NodeToolMode::GetSocket
                            {
                                this.nodes.tool_mode = NodeToolMode::Idle;
                                cancelled = true;
                            }
                            if cancelled {
                                this.nodes.picker_cursor = None;
                                this.nodes.hover_target = None;
                                cx.notify();
                            }
                        });
                    }
                })
                .on_title_context_menu({
                    let view = view.clone();
                    let sb = stage_bounds.clone();
                    move |pos, window, cx| {
                        let local = to_stage_point(pos, &sb);
                        view.update(cx, |this, cx| {
                            this.open_node_title_menu(obj_id, local, window, cx);
                        });
                    }
                })
                .on_field_context_menu({
                    let view = view.clone();
                    let sb = stage_bounds.clone();
                    move |ev, window, cx| {
                        let local = to_stage_point(ev.position, &sb);
                        view.update(cx, |this, cx| {
                            this.open_node_param_context_menu(obj_id, ev, local, window, cx);
                        });
                    }
                });
            if pinned {
                card = card
                    .on_click({
                        let view = view.clone();
                        move |window, cx| {
                            view.update(cx, |this, cx| {
                                if window.modifiers().shift {
                                    this.session.select_toggle(obj_id);
                                } else {
                                    this.session.select_only(obj_id);
                                }
                                cx.notify();
                            });
                        }
                    })
                    .on_header_drag_start({
                        let view = view.clone();
                        let sb = stage_bounds.clone();
                        move |pos, _, cx| {
                            view.update(cx, |this, cx| {
                                this.begin_pin_drag(obj_id, pos, &sb);
                                cx.notify();
                            });
                        }
                    });
            } else {
                card = card
                    .on_click({
                        let view = view.clone();
                        let sb = stage_bounds.clone();
                        move |window, cx| {
                            let screen = to_stage_vec2(window.mouse_position(), &sb);
                            view.update(cx, |this, cx| {
                                if this.try_complete_output_image_place(screen, cx) {
                                    return;
                                }
                                if this.nodes.wire_duplicate.is_some() {
                                    this.commit_wire_duplicate(screen, window, cx);
                                    return;
                                }
                                if this.handle_carrying_wire_click_object(obj_id, cx) {
                                    return;
                                }
                                if this.nodes.wire_move_picker.take().is_some() {
                                    this.nodes.hover_target = None;
                                    cx.notify();
                                    return;
                                }
                                if !this.nodes.flow.is_idle() {
                                    this.nodes.flow.cancel();
                                    this.nodes.picker_cursor = None;
                                    this.nodes.place_picker = None;
                                    this.nodes.hover_target = None;
                                    cx.notify();
                                    return;
                                }
                                if this.session.context().tool() == ToolKind::Node
                                    && this.nodes.tool_mode == NodeToolMode::GetSocket
                                {
                                    let local = to_stage_point(window.mouse_position(), &sb);
                                    this.open_output_picker(obj_id, Some(local), cx);
                                    return;
                                }
                                if window.modifiers().shift {
                                    this.session.select_toggle(obj_id);
                                } else {
                                    this.session.select_only(obj_id);
                                }
                                this.nodes.flow.cancel();
                                this.nodes.hovered_wire = None;
                                this.nodes.output_popover = None;
                                this.nodes.param_context_menu = None;
                                this.menu = None;
                                cx.notify();
                            });
                        }
                    })
                    .on_header_drag_start({
                        let view = view.clone();
                        let sb = stage_bounds.clone();
                        move |pos, window, cx| {
                            let screen = to_stage_vec2(pos, &sb);
                            view.update(cx, |this, cx| {
                                if this.try_complete_output_image_place(screen, cx) {
                                    return;
                                }
                                this.start_node_header_drag(obj_id, pos, window, cx);
                            });
                        }
                    })
                    .on_collapse_toggle({
                        let view = view.clone();
                        move |collapsed, _, cx| {
                            view.update(cx, |this, cx| {
                                this.toggle_node_collapsed(obj_id, collapsed, cx);
                            });
                        }
                    })
                    .on_output_rail_click({
                        let view = view.clone();
                        let sb = stage_bounds.clone();
                        move |window, cx| {
                            let pos = window.mouse_position();
                            let local = to_stage_point(pos, &sb);
                            view.update(cx, |this, cx| {
                                this.nodes.wire_cut = None;
                                this.nodes.hovered_wire = None;
                                match this.nodes.flow.clone() {
                                    NodeConnectFlow::CarryingWire { source, .. }
                                        if source != obj_id =>
                                    {
                                        let _ = this.handle_carrying_wire_click_object(obj_id, cx);
                                    }
                                    NodeConnectFlow::PickingOutput { source }
                                        if source == obj_id =>
                                    {
                                        this.nodes.flow.cancel();
                                        this.nodes.picker_cursor = None;
                                        cx.notify();
                                    }
                                    _ => {
                                        this.open_output_picker(obj_id, Some(local), cx);
                                    }
                                }
                            });
                        }
                    })
                    .on_socket_down({
                        let view = view.clone();
                        let sb = stage_bounds.clone();
                        move |dir, key, pos, window, cx| {
                            let p = to_stage_vec2(pos, &sb);
                            view.update(cx, |this, cx| {
                                if this.try_complete_output_image_place(p, cx) {
                                    return;
                                }
                                if this.nodes.wire_duplicate.is_some() {
                                    this.commit_wire_duplicate(p, window, cx);
                                    return;
                                }
                                if this.nodes.flow.is_carrying() {
                                    if dir == SocketDirectionUi::Output
                                        && let Some(sk) = SocketKey::intern(key.as_ref())
                                    {
                                        this.start_carrying_wire(obj_id, sk, p, cx);
                                    }
                                    return;
                                }
                                let Some(sk) = SocketKey::intern(key.as_ref()) else {
                                    return;
                                };
                                let socket_dir = match dir {
                                    SocketDirectionUi::Input => SocketDir::In,
                                    SocketDirectionUi::Output => SocketDir::Out,
                                };
                                this.begin_socket_wire_drag(
                                    crate::editor::wire_move::SocketWireDragSpec {
                                        object_id: obj_id,
                                        dir: socket_dir,
                                        key: sk,
                                        window_pos: pos,
                                        stage: p,
                                    },
                                    window,
                                    cx,
                                );
                            });
                        }
                    })
                    .on_socket_click({
                        let view = view.clone();
                        move |dir, key, _, cx| {
                            let Some(sk) = SocketKey::intern(key.as_ref()) else {
                                return;
                            };
                            if dir == SocketDirectionUi::Input {
                                view.update(cx, |this, cx| {
                                    if this.nodes.flow.is_carrying() {
                                        this.connect_carrying_to_input(obj_id, sk, cx);
                                    }
                                });
                            }
                        }
                    })
                    .on_socket_right_click({
                        let view = view.clone();
                        move |dir, key, _, cx| {
                            let Some(sk) = SocketKey::intern(key.as_ref()) else {
                                return;
                            };
                            let d = match dir {
                                SocketDirectionUi::Input => SocketDir::In,
                                SocketDirectionUi::Output => SocketDir::Out,
                            };
                            view.update(cx, |this, cx| {
                                if this.cancel_output_image_place() || this.cancel_wire_duplicate()
                                {
                                    cx.notify();
                                    return;
                                }
                                if this.nodes.wire_move_picker.take().is_some()
                                    || this.nodes.place_picker.take().is_some()
                                    || this.nodes.flow.cancel()
                                {
                                    this.nodes.picker_cursor = None;
                                    this.nodes.hover_target = None;
                                }
                                this.disconnect_socket_wires(obj_id, d, sk, cx);
                            });
                        }
                    });
            }
        }
        let interface_node = matches!(
            node.params,
            NodeParams::GroupInput | NodeParams::GroupOutput
        );
        if !pinned
            && !interface_node
            && let Some(group) = nearest_node_group_parent(doc, obj_id)
            && self.isolated_node_group() == Some(group)
        {
            let expose: Vec<SharedString> = doc
                .object_sockets(obj_id)
                .iter()
                .map(|def| SharedString::from(def.key.as_str()))
                .collect();
            let member_key = obj.key().to_string();
            let mut exposed: Vec<SharedString> = match doc.object_payload(group) {
                Some(Payload::Node(group_node)) => match &group_node.params {
                    NodeParams::NodeGroup(data) => data
                        .ports
                        .iter()
                        .filter(|port| port.member_key == member_key)
                        .map(|port| SharedString::from(port.socket.as_str()))
                        .collect(),
                    _ => Vec::new(),
                },
                _ => Vec::new(),
            };
            let (group_inputs, group_outputs) = doc.group_interface_nodes(group);
            for in_id in group_inputs {
                for (_, conn) in doc.connections_from(in_id) {
                    if conn.to_object == obj_id {
                        let s = SharedString::from(conn.to_socket.as_str());
                        if !exposed.contains(&s) {
                            exposed.push(s);
                        }
                    }
                }
            }
            for (_, conn) in doc.connections_from(obj_id) {
                if group_outputs.contains(&conn.to_object) {
                    let s = SharedString::from(conn.from_socket.as_str());
                    if !exposed.contains(&s) {
                        exposed.push(s);
                    }
                }
            }
            let expose_view = view.clone();
            card = card
                .expose_sockets(expose)
                .exposed_sockets(exposed)
                .on_expose_socket(move |key, _, cx| {
                    let Some(socket) = SocketKey::intern(key.as_ref()) else {
                        return;
                    };
                    expose_view.update(cx, |this, cx| {
                        this.toggle_group_exposure(obj_id, socket, cx);
                    });
                });
        }
        card = card.theme(theme.clone()).density(density);
        let external_image_preview = node.kind() == NodeKind::ImageOutput
            && !doc.connected_image_preview_targets(obj_id).is_empty();
        if !pinned && node_card_keeps_frame_height(node.height_locked, external_image_preview, zoom)
        {
            card = card.height(px(node.height));
        }

        let (prompt_focused, prompt_focus_handle) = if node.kind() == NodeKind::Prompt {
            let eff_zoom = if pinned { 1.0 } else { zoom };
            self.configure_prompt_node_input(
                obj_id,
                theme,
                density,
                eff_zoom,
                node.content_scale,
                window,
                cx,
            )
        } else {
            (false, None)
        };
        let ctx = NodeCardParamCtx {
            obj_id,
            node,
            doc,
            view: &view,
            stage_bounds,
            zoom: if pinned { 1.0 } else { zoom },
            card_width,
            pin_preview: pin_layout.as_ref().and_then(|layout| layout.preview_height),
            prompt_focused,
            prompt_focus_handle,
            theme,
            density,
        };
        card = self.populate_node_card_params_a(card, &ctx);
        card = self.populate_node_card_params_b(card, &ctx);
        card = self.populate_node_card_photo_tone(card, &ctx);
        card = self.populate_node_card_photo_color(card, &ctx);
        card = self.populate_node_card_photo_effects(card, &ctx);

        let tool = self.session.context().tool();
        if !pinned
            && selected
            && self.session.selection().len() == 1
            && (tool == ToolKind::Select || tool == ToolKind::Node)
        {
            let mode = if node.kind() == NodeKind::ImageOutput && !external_image_preview {
                NodeFrameResize::Both
            } else {
                NodeFrameResize::Width
            };
            let id_key = SharedString::from(object_key(obj_id.index(), obj_id.generation()));
            let sb = stage_bounds.clone();
            let gesture_view = view.clone();
            card = card.on_frame_resize(mode, move |handle, pos, window, cx| {
                let Some(stage) = sb.get() else {
                    return;
                };
                let at = point(pos.x - stage.origin.x, pos.y - stage.origin.y);
                gesture_view.update(cx, |this, cx| {
                    let screen = Vec2::new(at.x.as_f32(), at.y.as_f32());
                    if this.try_complete_output_image_place(screen, cx) {
                        return;
                    }
                    if this.nodes.wire_duplicate.is_some() {
                        this.commit_wire_duplicate(screen, window, cx);
                        return;
                    }
                    this.on_gesture(
                        CanvasGesture::Scale {
                            id: id_key.clone(),
                            handle,
                            at,
                        },
                        window,
                        cx,
                    );
                });
            });
        }

        let pin_selected = self.nodes.pins.iter().any(|pin| pin.id == obj_id);
        let pin_view = view.clone();
        let pin_bounds = stage_bounds.clone();
        let pin_theme = theme.clone();
        card = card.on_pin(pin_selected, move |_, cx| {
            pin_view.update(cx, |this, cx| {
                this.toggle_node_pin(obj_id, &pin_bounds, &pin_theme, density);
                cx.notify();
            });
        });

        Some(card.into_any_element())
    }

    fn toggle_node_pin(
        &mut self,
        id: ObjectId,
        stage_bounds: &Rc<Cell<Option<Bounds<Pixels>>>>,
        theme: &Theme,
        density: Density,
    ) {
        let viewport = self.session.context().viewport();
        let raw_origin =
            object_screen_bounds(self.session.document(), viewport, id).map(|bounds| bounds.origin);
        let stage = pin_stage_rect(stage_bounds.get(), viewport.screen_size());
        let insets = pin_chrome_insets(
            theme,
            density,
            self.has_docked_object_bar(),
            self.chrome.assets_open,
        );
        let raw = raw_origin.unwrap_or(point(
            stage.origin.x + insets.left,
            stage.origin.y + insets.top,
        ));
        let origin = self.clamp_pinned_origin(id, raw, stage, insets, theme, density);
        if toggle_pin(&mut self.nodes.pins, id, origin) {
            bring_pin_to_front(&mut self.nodes.pins, id);
        } else if self.nodes.pin_drag.is_some_and(|drag| drag.id == id) {
            self.nodes.pin_drag = None;
        }
    }

    fn pinned_card_layout(
        &self,
        obj_id: ObjectId,
        kind: NodeKind,
        theme: &Theme,
        density: Density,
        stage: Bounds<Pixels>,
        insets: gpui::Edges<Pixels>,
    ) -> PinnedCardLayout {
        let (safe_w, safe_h) = pin_safe_size(stage, insets);
        let pad = theme.frame.padding(gpui_duckx::FrameTier::Medium);
        let med_gap = theme.frame.gap(gpui_duckx::FrameTier::Medium);
        let small_gap = theme.frame.gap(gpui_duckx::FrameTier::Small);
        let sizes = theme.control_sizes(density);
        let (chrome_x, chrome_y) = pin_chrome_reserve(
            pad,
            med_gap,
            small_gap,
            sizes.button_md + 2.0 * pad,
            sizes.button_sm + small_gap + sizes.field_row,
            theme.typography.xs.max(12.0),
        );
        if kind == NodeKind::ImageOutput
            && let Some((image_w, image_h)) = self.nodes.sinks.get(&obj_id).and_then(|sink| {
                sink.preview_dims
                    .or(sink.full_dims)
                    .map(|(w, h)| (w as f32, h as f32))
            })
        {
            let image = pin_image_box(image_w, image_h, safe_w, safe_h, chrome_x, chrome_y);
            return PinnedCardLayout {
                card_width: image.card_width,
                card_height: Some(image.card_height),
                preview_height: Some(image.preview_height),
            };
        }
        PinnedCardLayout {
            card_width: pin_param_width(kind.default_width(), safe_w),
            card_height: None,
            preview_height: None,
        }
    }

    pub(super) fn clamp_pinned_origin(
        &self,
        id: ObjectId,
        raw: Point<Pixels>,
        stage: Bounds<Pixels>,
        insets: gpui::Edges<Pixels>,
        theme: &Theme,
        density: Density,
    ) -> Point<Pixels> {
        let kind = match self.session.document().object_payload(id) {
            Some(Payload::Node(node)) => node.kind(),
            _ => return clamp_pin_origin(raw, stage, insets),
        };
        let layout = self.pinned_card_layout(id, kind, theme, density, stage, insets);
        match layout.card_height {
            Some(height) => clamp_pin_box(raw, layout.card_width, height, stage, insets),
            None => clamp_pin_origin(raw, stage, insets),
        }
    }

    fn begin_pin_drag(
        &mut self,
        id: ObjectId,
        cursor: Point<Pixels>,
        stage_bounds: &Rc<Cell<Option<Bounds<Pixels>>>>,
    ) {
        bring_pin_to_front(&mut self.nodes.pins, id);
        let Some(origin) = self
            .nodes
            .pins
            .iter()
            .find(|pin| pin.id == id)
            .map(|pin| pin.origin)
        else {
            return;
        };
        let local = to_stage_point(cursor, stage_bounds);
        self.nodes.pin_drag = Some(PinDrag {
            id,
            grab: point(local.x - origin.x, local.y - origin.y),
        });
    }
}

pub(crate) fn node_name_edit_spec(
    bounds: Bounds<Pixels>,
    node: &NodePayload,
    theme: &Theme,
    density: Density,
    zoom: f32,
) -> Option<(Bounds<Pixels>, crate::project::TextPaint)> {
    if node.kind() == NodeKind::Reroute {
        let z = if zoom.is_finite() {
            zoom.clamp(0.1, 8.0)
        } else {
            1.0
        };
        let scaled = theme.scaled(z);
        let sizes = scaled.control_sizes(density);
        let med_pad = scaled.frame.padding(gpui_duckx::FrameTier::Medium);
        let font_size = scaled.typography.size(gpui_duckx::TextSize::Sm);
        let line_height = (font_size * 1.38).max(1.0);
        let title_bar_h = (sizes.button_sm + med_pad * 2.0)
            .max(sizes.button_md)
            .max(line_height);
        let edit_w = (140.0 * z).max(80.0);
        let edit_h = title_bar_h;
        let center_x = bounds.origin.x.as_f32() + bounds.size.width.as_f32() * 0.5;
        let gap = (4.0 * z).clamp(2.5, 6.0) + (6.0 * z).max(4.0) + med_pad + 1.0;
        let inner = Bounds {
            origin: point(
                px(center_x - edit_w * 0.5),
                px(bounds.origin.y.as_f32() - edit_h - gap),
            ),
            size: size(px(edit_w), px(edit_h)),
        };
        let paint = crate::project::TextPaint {
            font_family: super::super::UI_FONT_FAMILY.into(),
            font_size: px(font_size),
            line_height: px(line_height),
            color: gpui_duckx::to_hsla(scaled.text.primary),
            weight: 600.0,
            italic: false,
            strikethrough: false,
            align: gpui::TextAlign::Center,
            padding_x: px(sizes.inset_x_compact),
            padding_y: px(((edit_h - line_height) * 0.5).max(0.0)),
            spans: Vec::new(),
        };
        return Some((inner, paint));
    }
    let theme_scale = (zoom * node.content_scale).max(0.05);
    let scaled = theme.scaled(theme_scale);
    let sizes = scaled.control_sizes(density);
    let med_pad = scaled.frame.padding(gpui_duckx::FrameTier::Medium);
    let small_gap = scaled.frame.gap(gpui_duckx::FrameTier::Small);
    let zoom_collapsed = zoom < gpui_duckx::NODE_COLLAPSED_ZOOM_THRESHOLD;

    let outer_inset = med_pad + 1.0;
    let bar_w = (bounds.size.width.as_f32() - outer_inset * 2.0).max(1.0);
    let collapse_w = if zoom_collapsed {
        0.0
    } else {
        sizes.button_sm + small_gap
    };
    let left_inset =
        sizes.inset_x_compact + sizes.icon_xs + small_gap + collapse_w + sizes.icon_xs + small_gap;
    let extra_actions = if node.kind() == NodeKind::NodeGroup {
        sizes.button_sm + small_gap
    } else {
        0.0
    };
    let right_inset = if zoom_collapsed {
        sizes.inset_x_compact
    } else {
        sizes.inset_x_compact + sizes.button_sm + small_gap + extra_actions
    };
    let edit_w = (bar_w - left_inset - right_inset).max(24.0);
    let font_size = scaled.typography.size(gpui_duckx::TextSize::Sm);
    let line_height = (font_size * 1.38).max(1.0);
    let title_bar_h = (sizes.button_sm + med_pad * 2.0)
        .max(sizes.button_md)
        .max(line_height);
    let padding_y = ((title_bar_h - line_height) * 0.5).max(0.0);

    let inner = Bounds {
        origin: point(
            bounds.origin.x + px(outer_inset + left_inset),
            bounds.origin.y + px(outer_inset),
        ),
        size: size(px(edit_w), px(title_bar_h)),
    };
    let paint = crate::project::TextPaint {
        font_family: super::super::UI_FONT_FAMILY.into(),
        font_size: px(font_size),
        line_height: px(line_height),
        color: gpui_duckx::to_hsla(scaled.text.primary),
        weight: 600.0,
        italic: false,
        strikethrough: false,
        align: gpui::TextAlign::Left,
        padding_x: px(0.0),
        padding_y: px(padding_y),
        spans: Vec::new(),
    };
    Some((inner, paint))
}

/// Same zoom clamp as `NodeCard`. Below the collapse threshold the body is hidden,
/// and the card still fills the stored frame so the bounding rectangle stays visible.
pub(crate) fn node_card_keeps_frame_height(
    height_locked: bool,
    external_image_preview: bool,
    zoom: f32,
) -> bool {
    let z = if zoom.is_finite() {
        zoom.clamp(0.1, 8.0)
    } else {
        1.0
    };
    z < gpui_duckx::NODE_COLLAPSED_ZOOM_THRESHOLD || (height_locked && !external_image_preview)
}

#[cfg(test)]
mod tests {
    use super::{node_card_keeps_frame_height, node_name_edit_spec};
    use duckx_core::{NodeKind, NodePayload};
    use gpui::{Bounds, point, px, size};
    use gpui_duckx::{Density, FrameTier, Theme};

    #[test]
    fn node_name_edit_spec_clears_header_icons_and_stays_in_title_bar() {
        let theme = Theme::duckx_light();
        let node = NodePayload::new(NodeKind::NodeGroup);
        let bounds = Bounds {
            origin: point(px(100.0), px(80.0)),
            size: size(px(260.0), px(180.0)),
        };
        let (edit_bounds, paint) =
            node_name_edit_spec(bounds, &node, &theme, Density::Desktop, 1.0).expect("edit spec");
        let sizes = theme.control_sizes(Density::Desktop);
        let med_pad = theme.frame.padding(FrameTier::Medium);
        let small_gap = theme.frame.gap(FrameTier::Small);
        let outer_inset = med_pad + 1.0;
        let expected_left = bounds.origin.x.as_f32()
            + outer_inset
            + sizes.inset_x_compact
            + sizes.icon_xs
            + small_gap
            + sizes.button_sm
            + small_gap
            + sizes.icon_xs
            + small_gap;
        assert!((edit_bounds.origin.x.as_f32() - expected_left).abs() < 1e-3);
        assert!(
            (edit_bounds.origin.y.as_f32() - (bounds.origin.y.as_f32() + outer_inset)).abs() < 1e-3
        );
        assert!(edit_bounds.size.width.as_f32() > 50.0);
        assert!((paint.weight - 600.0).abs() < 1e-3);
    }

    #[test]
    fn minimized_node_keeps_its_frame_like_a_resized_output_image() {
        assert!(
            node_card_keeps_frame_height(false, false, 0.2),
            "zoomed-out node keeps the stored frame"
        );
        assert!(
            !node_card_keeps_frame_height(false, false, 1.0),
            "expanded node sizes to its controls"
        );
        assert!(
            node_card_keeps_frame_height(true, false, 1.0),
            "height-locked output image keeps its frame at normal zoom"
        );
        assert!(
            !node_card_keeps_frame_height(true, true, 1.0),
            "external preview drops the locked frame at normal zoom"
        );
        assert!(
            node_card_keeps_frame_height(true, true, 0.2),
            "external preview still shows the frame when minimized"
        );
        assert!(!node_card_keeps_frame_height(false, false, 0.35));
        assert!(!node_card_keeps_frame_height(false, false, f32::NAN));
    }
}
