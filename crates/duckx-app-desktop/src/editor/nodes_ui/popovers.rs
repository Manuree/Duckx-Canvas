use super::super::nodes::PinDrag;
use super::pin::{NodeCardSurface, pin_chrome_insets, pin_stage_rect, prune_pins};
use super::*;

impl Editor {
    /// Stage-local layer rendering wires, non-node object socket rails/chips,
    /// `NodeCard` widgets, active connection wires, `SocketPicker`, cut slash, and Output popovers.
    pub(crate) fn node_graph_stage_layer(
        &mut self,
        theme: &Theme,
        density: Density,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.sync_prompt_node_inputs(cx);
        {
            let live = {
                let doc = self.session.document();
                self.nodes
                    .pins
                    .iter()
                    .filter(|pin| matches!(doc.object_payload(pin.id), Some(Payload::Node(_))))
                    .map(|pin| pin.id)
                    .collect::<Vec<_>>()
            };
            prune_pins(&mut self.nodes.pins, |id| live.contains(&id));
            if self
                .nodes
                .pin_drag
                .is_some_and(|drag| !self.nodes.pins.iter().any(|pin| pin.id == drag.id))
            {
                self.nodes.pin_drag = None;
            }
        }

        let doc = self.session.document();
        let viewport = self.session.context().viewport();
        let zoom = viewport.zoom();
        let view = cx.entity();
        let isolated = self.session.isolated_group();
        let in_isolation_scope =
            |id: ObjectId| super::super::nodes::endpoint_visible(doc, id, isolated);
        let in_front =
            |id: ObjectId| isolated.is_none_or(|scope| duckx_core::in_edit_scope(doc, id, scope));

        let has_connections = doc
            .iter_connections()
            .any(|(_, c)| in_isolation_scope(c.from_object) && in_isolation_scope(c.to_object));
        let has_nodes = doc.iter_objects().any(|(id, _)| {
            in_isolation_scope(id) && matches!(doc.object_payload(id), Some(Payload::Node(_)))
        });
        let get_socket_mode = self.session.context().tool() == ToolKind::Node
            && self.nodes.tool_mode == NodeToolMode::GetSocket;

        if !has_connections
            && !has_nodes
            && self.nodes.pins.is_empty()
            && self.nodes.flow.is_idle()
            && self.nodes.wire_cut.is_none()
            && self.nodes.output_popover.is_none()
            && !get_socket_mode
        {
            return None;
        }

        let is_carrying = self.nodes.flow.is_carrying();
        let is_cutting = self.nodes.wire_cut.is_some();
        let is_hover_wire = self.themes.show_node_wires
            && self.nodes.flow.is_idle()
            && !is_cutting
            && self.nodes.hovered_wire.is_some();
        let is_placing = self.nodes.output_place.is_some() || self.nodes.wire_duplicate.is_some();
        let place_open = self.nodes.place_picker.is_some();
        let wire_move_open = self.nodes.wire_move_picker.is_some();
        let wire_drag_live = self.active_wire_drag().is_some();
        let hover_armed = self.socket_hover_armed();
        let prompt_picking = self.ai_nodes.is_picking();

        let stage_bounds_cell: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
        let tracker_bounds_cell = stage_bounds_cell.clone();
        let tracker_entity = view.clone();
        let pin_theme = theme.clone();
        let pin_density = density;
        let pin_drag_live = self.nodes.pin_drag.is_some();
        let stage_tracker = canvas(
            |bounds, _, _| bounds,
            move |bounds, _, window, _| {
                tracker_bounds_cell.set(Some(bounds));
                if !place_open
                    && (is_carrying
                        || is_cutting
                        || is_hover_wire
                        || is_placing
                        || prompt_picking
                        || (!wire_move_open && (get_socket_mode || wire_drag_live)))
                {
                    window.set_window_cursor_style(CursorStyle::Crosshair);
                }
                if pin_drag_live {
                    window.set_window_cursor_style(CursorStyle::ClosedHand);
                }
                if is_placing {
                    let move_active = Rc::new(Cell::new(true));
                    let move_entity = tracker_entity.clone();
                    window.on_mouse_event::<MouseMoveEvent>(move |ev, phase, _, cx| {
                        if phase != DispatchPhase::Capture || !move_active.get() {
                            return;
                        }
                        let x = (ev.position.x - bounds.origin.x).as_f32();
                        let y = (ev.position.y - bounds.origin.y).as_f32();
                        let w = bounds.size.width.as_f32();
                        let h = bounds.size.height.as_f32();
                        if x < 0.0 || y < 0.0 || x > w || y > h {
                            return;
                        }
                        let local = Vec2::new(x, y);
                        move_entity.update(cx, |this, cx| {
                            let placing = this.nodes.output_place.is_some()
                                || this.nodes.wire_duplicate.is_some();
                            if !placing {
                                move_active.set(false);
                                return;
                            }
                            if this
                                .nodes
                                .output_place
                                .as_ref()
                                .is_some_and(|place| place.pending_screen.is_some())
                                || this.placement_cursor == Some(local)
                            {
                                return;
                            }
                            this.placement_cursor = Some(local);
                            cx.notify();
                        });
                    });
                }
                if is_carrying && !place_open {
                    let active = Rc::new(Cell::new(true));
                    let move_active = active.clone();
                    let move_entity = tracker_entity.clone();
                    window.on_mouse_event::<MouseMoveEvent>(move |ev, phase, _, cx| {
                        if phase != DispatchPhase::Capture || !move_active.get() {
                            return;
                        }
                        let local = point(
                            ev.position.x - bounds.origin.x,
                            ev.position.y - bounds.origin.y,
                        );
                        move_entity.update(cx, |this, cx| {
                            if this.nodes.place_picker.is_some() {
                                move_active.set(false);
                                return;
                            }
                            if this.nodes.flow.update_cursor(local) {
                                cx.notify();
                            } else if !this.nodes.flow.is_carrying() {
                                move_active.set(false);
                            }
                        });
                    });
                }
                if hover_armed {
                    let hover_active = Rc::new(Cell::new(true));
                    let hover_entity = tracker_entity.clone();
                    window.on_mouse_event::<MouseMoveEvent>(move |ev, phase, _, cx| {
                        if phase != DispatchPhase::Capture || !hover_active.get() {
                            return;
                        }
                        let x = (ev.position.x - bounds.origin.x).as_f32();
                        let y = (ev.position.y - bounds.origin.y).as_f32();
                        let w = bounds.size.width.as_f32();
                        let h = bounds.size.height.as_f32();
                        let local = if x < 0.0 || y < 0.0 || x > w || y > h {
                            Vec2::new(-1.0, -1.0)
                        } else {
                            Vec2::new(x, y)
                        };
                        hover_entity.update(cx, |this, cx| {
                            if !this.socket_hover_armed() {
                                hover_active.set(false);
                            }
                            this.update_socket_hover(local, cx);
                        });
                    });
                }
                let pin_move_entity = tracker_entity.clone();
                let pin_move_bounds = tracker_bounds_cell.clone();
                let pin_move_theme = pin_theme.clone();
                window.on_mouse_event::<MouseMoveEvent>(move |ev, phase, _, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let dragging = pin_move_entity.update(cx, |this, cx| {
                        let Some(drag) = this.nodes.pin_drag else {
                            return false;
                        };
                        if ev.pressed_button != Some(MouseButton::Left) {
                            this.nodes.pin_drag = None;
                            cx.notify();
                            return true;
                        }
                        this.move_pinned_node(
                            drag,
                            ev.position,
                            &pin_move_bounds,
                            &pin_move_theme,
                            pin_density,
                        );
                        cx.notify();
                        true
                    });
                    if dragging {
                        cx.stop_propagation();
                    }
                });
                let pin_up_entity = tracker_entity.clone();
                window.on_mouse_event::<MouseUpEvent>(move |ev, phase, _, cx| {
                    if phase != DispatchPhase::Capture || ev.button != MouseButton::Left {
                        return;
                    }
                    let ended = pin_up_entity.update(cx, |this, cx| {
                        if this.nodes.pin_drag.is_none() {
                            return false;
                        }
                        this.nodes.pin_drag = None;
                        cx.notify();
                        true
                    });
                    if ended {
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .inset_0();

        let mut layer = div().absolute().inset_0().child(stage_tracker);

        // 1. Committed Bezier wires (painted behind cards; red on hover or slash intersection).
        let moving_wire = self.wire_move_band();
        let drag_insert_wire = self.drag_splice_wire();
        let slash_mode = self.active_wire_slash_mode();
        let mut insert_marker: Option<(Point<Pixels>, Point<Pixels>)> = None;
        if self.themes.show_node_wires {
            for pass_front in [false, true] {
                for (cid, conn) in doc.iter_connections() {
                    if !in_isolation_scope(conn.from_object) || !in_isolation_scope(conn.to_object)
                    {
                        continue;
                    }
                    let front = in_front(conn.from_object) && in_front(conn.to_object);
                    if front != pass_front {
                        continue;
                    }
                    if moving_wire
                        .as_ref()
                        .is_some_and(|band| band.connection == cid)
                    {
                        continue;
                    }
                    let Some((from_pt, to_pt)) = self.wire_endpoints_screen(conn) else {
                        continue;
                    };
                    let sock_color = doc
                        .get_socket(conn.from_object, conn.from_socket, SocketDir::Out)
                        .map(|def| socket_type_to_ui(def.ty).color(theme))
                        .unwrap_or_else(|| theme.wire());
                    let sock_color = if front {
                        sock_color
                    } else {
                        sock_color.opacity(0.35)
                    };
                    let is_cut_hit = front
                        && slash_mode == Some(super::super::nodes::WireSlashMode::Cut)
                        && self
                            .nodes
                            .wire_cut
                            .as_ref()
                            .is_some_and(|cut| cut.hits_wire(from_pt, to_pt));
                    let is_drag_insert = front && drag_insert_wire == Some(cid);
                    let is_hover_hit = front
                        && self.nodes.flow.is_idle()
                        && !is_cutting
                        && self.nodes.hovered_wire == Some(cid);
                    let insert_hit =
                        is_drag_insert || (is_hover_hit && self.place_wire_would_connect(cid));
                    layer = layer.child(
                        WirePreview::new(from_pt, to_pt)
                            .dashed(false)
                            .color(sock_color)
                            .cut_hover(is_hover_hit && !insert_hit)
                            .cut_slash_hit(is_cut_hit)
                            .zoom(zoom)
                            .show_endpoints(false)
                            .theme(theme.clone())
                            .density(density),
                    );
                    if insert_hit {
                        insert_marker = Some((from_pt, to_pt));
                    }
                }
            }
        }
        if let Some(band) = moving_wire {
            layer = layer.child(
                WirePreview::new(band.from, band.to)
                    .dashed(true)
                    .color(socket_type_to_ui(band.ty).color(theme))
                    .zoom(zoom)
                    .show_endpoints(true)
                    .theme(theme.clone())
                    .density(density),
            );
        }

        // 2. Active dashed wire preview for `CarryingWire` or `PickingInput`.
        let stack_width = (theme.node.socket_stack.width * zoom).max(3.0);
        match &self.nodes.flow {
            NodeConnectFlow::CarryingWire {
                source,
                out_key,
                ty,
                cursor,
                ..
            } => {
                if let Some(from_bounds) = object_screen_bounds(doc, viewport, *source) {
                    let from_sockets = object_sockets_ui(doc, *source);
                    let from_pt = node_wire_anchor(
                        doc,
                        from_bounds,
                        *source,
                        SocketDirectionUi::Output,
                        &from_sockets,
                        out_key.as_ref(),
                        stack_width,
                    )
                    .unwrap_or_else(|| {
                        point(
                            from_bounds.right(),
                            from_bounds.top() + from_bounds.size.height * 0.5,
                        )
                    });
                    layer = layer.child(
                        WirePreview::new(from_pt, *cursor)
                            .dashed(true)
                            .color(ty.color(theme))
                            .zoom(zoom)
                            .show_endpoints(true)
                            .theme(theme.clone())
                            .density(density),
                    );
                }
            }
            NodeConnectFlow::PickingInput {
                source,
                out_key,
                ty,
                target,
                ..
            } => {
                if let (Some(from_bounds), Some(dst_b)) = (
                    object_screen_bounds(doc, viewport, *source),
                    object_screen_bounds(doc, viewport, *target),
                ) {
                    let from_sockets = object_sockets_ui(doc, *source);
                    let from_pt = node_wire_anchor(
                        doc,
                        from_bounds,
                        *source,
                        SocketDirectionUi::Output,
                        &from_sockets,
                        out_key.as_ref(),
                        stack_width,
                    )
                    .unwrap_or_else(|| {
                        point(
                            from_bounds.right(),
                            from_bounds.top() + from_bounds.size.height * 0.5,
                        )
                    });
                    let anchor = point(dst_b.left(), dst_b.top() + dst_b.size.height * 0.5);
                    layer = layer.child(
                        WirePreview::new(from_pt, anchor)
                            .dashed(true)
                            .color(ty.color(theme))
                            .zoom(zoom)
                            .show_endpoints(true)
                            .theme(theme.clone())
                            .density(density),
                    );
                }
            }
            NodeConnectFlow::Idle | NodeConnectFlow::PickingOutput { .. } => {}
        }

        // Pending Duplicate-with-Wire: dashed curves for internal wires between
        // ghosts and for external incoming wires from live sources. Paint only.
        if let Some(sources) = self.nodes.wire_duplicate.as_deref()
            && let Some(cursor) = self.placement_cursor
            && let Some(offset) = self.wire_duplicate_world_offset(sources, cursor)
        {
            let mut ghost_bounds: std::collections::HashMap<ObjectId, Bounds<Pixels>> =
                std::collections::HashMap::with_capacity(sources.len());
            for &source in sources {
                if !in_isolation_scope(source) {
                    continue;
                }
                let Some(object) = doc.object(source) else {
                    continue;
                };
                let Some(payload) = doc.object_payload(source) else {
                    continue;
                };
                if !matches!(payload, Payload::Node(_)) {
                    continue;
                }
                let t = object.transform().translation;
                let origin = viewport.world_to_screen(Vec2::new(t.x + offset.x, t.y + offset.y));
                let sz = payload.size();
                ghost_bounds.insert(
                    source,
                    Bounds {
                        origin: point(px(origin.x), px(origin.y)),
                        size: size(px(sz.x * zoom), px(sz.y * zoom)),
                    },
                );
            }
            for &source in sources {
                let Some(&ghost) = ghost_bounds.get(&source) else {
                    continue;
                };
                let ghost_sockets = object_sockets_ui(doc, source);
                for (_, conn) in doc.connections_to(source) {
                    let from_bounds = if let Some(&src_ghost) = ghost_bounds.get(&conn.from_object)
                    {
                        src_ghost
                    } else if in_isolation_scope(conn.from_object) {
                        let Some(live_bounds) =
                            object_screen_bounds(doc, viewport, conn.from_object)
                        else {
                            continue;
                        };
                        live_bounds
                    } else {
                        continue;
                    };
                    let from_sockets = object_sockets_ui(doc, conn.from_object);
                    let Some(from_pt) = node_wire_anchor(
                        doc,
                        from_bounds,
                        conn.from_object,
                        SocketDirectionUi::Output,
                        &from_sockets,
                        conn.from_socket.as_str(),
                        stack_width,
                    ) else {
                        continue;
                    };
                    let Some(to_pt) = node_wire_anchor(
                        doc,
                        ghost,
                        source,
                        SocketDirectionUi::Input,
                        &ghost_sockets,
                        conn.to_socket.as_str(),
                        stack_width,
                    ) else {
                        continue;
                    };
                    let sock_color = doc
                        .get_socket(conn.from_object, conn.from_socket, SocketDir::Out)
                        .map(|def| socket_type_to_ui(def.ty).color(theme))
                        .unwrap_or_else(|| theme.wire());
                    layer = layer.child(
                        WirePreview::new(from_pt, to_pt)
                            .dashed(true)
                            .color(sock_color)
                            .zoom(zoom)
                            .show_endpoints(false)
                            .theme(theme.clone())
                            .density(density),
                    );
                }
            }
        }

        // 3. Connected socket chips on non-node canvas objects (e.g. source-only Image objects).
        for (obj_id, _) in doc.iter_objects() {
            if !self.themes.show_node_wires {
                break;
            }
            if !in_isolation_scope(obj_id) {
                continue;
            }
            let Some(payload) = doc.object_payload(obj_id) else {
                continue;
            };
            if matches!(payload, Payload::Node(_)) {
                continue;
            }
            let front = in_front(obj_id);
            if !front {
                let sockets = object_sockets_ui(doc, obj_id);
                if !sockets.iter().any(|socket| socket.connected) {
                    continue;
                }
                let Some(bounds) = object_screen_bounds(doc, viewport, obj_id) else {
                    continue;
                };
                layer = layer.child(
                    div().opacity(0.45).child(
                        NodeSocketOverlay::from_bounds(
                            SharedString::from(format!("obj-sock-{}", node_key(obj_id))),
                            bounds,
                            sockets,
                        )
                        .zoom(zoom)
                        .theme(theme.clone())
                        .density(density),
                    ),
                );
                continue;
            }
            let sockets = object_sockets_ui(doc, obj_id);
            let any_connected = sockets.iter().any(|s| s.connected);
            if !any_connected {
                continue;
            }
            let Some(bounds) = object_screen_bounds(doc, viewport, obj_id) else {
                continue;
            };
            let overlay = NodeSocketOverlay::from_bounds(
                SharedString::from(format!("obj-sock-{}", node_key(obj_id))),
                bounds,
                sockets,
            )
            .zoom(zoom)
            .on_socket_down({
                let view = view.clone();
                let sb = stage_bounds_cell.clone();
                move |dir, key, pos, window, cx| {
                    let p = to_stage_vec2(pos, &sb);
                    view.update(cx, |this, cx| {
                        if this.try_complete_output_image_place(p, cx) {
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
                    if dir == SocketDirectionUi::Input
                        && let Some(sk) = SocketKey::intern(key.as_ref())
                    {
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
                    view.update(cx, |this, cx| {
                        if this.cancel_output_image_place() || this.cancel_wire_duplicate() {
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
                        let Some(sk) = SocketKey::intern(key.as_ref()) else {
                            return;
                        };
                        let d = match dir {
                            SocketDirectionUi::Input => SocketDir::In,
                            SocketDirectionUi::Output => SocketDir::Out,
                        };
                        this.disconnect_socket_wires(obj_id, d, sk, cx);
                    });
                }
            })
            .theme(theme.clone())
            .density(density);
            layer = layer.child(overlay);
        }

        // 4. Live NodeCard items. Document order, then the selection paints last
        //    so a selected node always sits above other nodes.
        let selection = self.session.selection();
        let node_cards = node_card_paint_order(
            doc.iter_objects()
                .filter_map(|(obj_id, _)| match doc.object_payload(obj_id) {
                    Some(Payload::Node(node)) if in_isolation_scope(obj_id) => Some((obj_id, node)),
                    _ => None,
                }),
            |id| selection.contains(id) && in_front(id),
        );
        let (backdrop_cards, member_cards): (Vec<_>, Vec<_>) =
            node_cards.into_iter().partition(|(id, _)| !in_front(*id));
        for (obj_id, node) in backdrop_cards.into_iter().chain(member_cards) {
            let Some(bounds) = object_screen_bounds(doc, viewport, obj_id) else {
                continue;
            };
            let Some(card) = self.build_node_card(
                obj_id,
                &node,
                NodeCardSurface::Canvas,
                &stage_bounds_cell,
                selection.contains(obj_id),
                zoom,
                theme,
                density,
                window,
                cx,
            ) else {
                continue;
            };
            let mut placed = div().absolute().left(bounds.origin.x).top(bounds.origin.y);
            if !in_front(obj_id) {
                placed = placed.opacity(0.45);
            }
            layer = layer.child(placed.child(card));
        }

        // Pins stay in stage space, including nodes outside the isolation group.
        let pinned_nodes = self.nodes.pins.clone();
        for pin in pinned_nodes {
            let Some(Payload::Node(node)) = doc.object_payload(pin.id) else {
                continue;
            };
            let Some(card) = self.build_node_card(
                pin.id,
                &node,
                NodeCardSurface::Pinned,
                &stage_bounds_cell,
                selection.contains(pin.id),
                zoom,
                theme,
                density,
                window,
                cx,
            ) else {
                continue;
            };
            layer = layer.child(
                div()
                    .absolute()
                    .left(pin.origin.x)
                    .top(pin.origin.y)
                    .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .child(card),
            );
        }

        if let Some((from_pt, to_pt)) = insert_marker {
            layer = layer.child(wire_insert_marker(from_pt, to_pt, theme, density));
        }

        if let Some(hover) = self.socket_hover_element(theme) {
            layer = layer.child(hover);
        }

        // 5. SocketPicker popovers (PickingOutput / PickingInput).
        let picker_w = px(220.0);
        let stage_size = stage_bounds_cell.get().map(|b| b.size).unwrap_or_else(|| {
            let screen = self.session.context().viewport().screen_size();
            size(px(screen.x), px(screen.y))
        });
        let docked_bar = self.has_docked_object_bar();
        let assets_open = self.chrome.assets_open;
        match self.nodes.flow.clone() {
            NodeConnectFlow::PickingOutput { source } => {
                let raw_sockets = object_sockets_ui(doc, source);
                let out_sockets: Vec<_> = raw_sockets
                    .into_iter()
                    .filter(|s| s.dir == SocketDirectionUi::Output)
                    .collect();
                if !out_sockets.is_empty()
                    && let Some(obj_b) = object_screen_bounds(doc, viewport, source)
                {
                    let safe_area = SocketMenuSafeArea {
                        stage_size,
                        theme,
                        density,
                        docked_bar,
                        assets_open,
                    };
                    let origin = self.nodes.picker_cursor.map_or_else(
                        || socket_picker_position(obj_b, stage_size, picker_w, px(228.0), px(56.0)),
                        |cursor| {
                            socket_menu_origin(cursor, out_sockets.len(), picker_w, &safe_area)
                        },
                    );
                    let sb = stage_bounds_cell.clone();
                    let picker = SocketPicker::new(
                        SharedString::from(format!("socket-out-picker-{}", node_key(source))),
                        out_sockets,
                    )
                    .width(picker_w)
                    .on_pick_down({
                        let view = view.clone();
                        move |key, pos, _, cx| {
                            let Some(sk) = SocketKey::intern(key.as_ref()) else {
                                return;
                            };
                            let p = to_stage_vec2(pos, &sb);
                            view.update(cx, |this, cx| {
                                this.start_carrying_wire(source, sk, p, cx);
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density);

                    layer = layer.child(
                        deferred(
                            div()
                                .id("canvas-get-socket-popup")
                                .absolute()
                                .left(origin.x)
                                .top(origin.y)
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                                .child(picker),
                        )
                        .with_priority(5),
                    );
                }
            }
            NodeConnectFlow::PickingInput { target, ty, .. } => {
                let raw_sockets = object_sockets_ui(doc, target);
                let in_sockets: Vec<_> = raw_sockets
                    .into_iter()
                    .filter(|s| s.dir == SocketDirectionUi::Input)
                    .collect();
                if !in_sockets.is_empty()
                    && let Some(obj_b) = object_screen_bounds(doc, viewport, target)
                {
                    let safe_area = SocketMenuSafeArea {
                        stage_size,
                        theme,
                        density,
                        docked_bar,
                        assets_open,
                    };
                    let origin = self.nodes.picker_cursor.map_or_else(
                        || socket_picker_position(obj_b, stage_size, picker_w, px(228.0), px(56.0)),
                        |cursor| socket_menu_origin(cursor, in_sockets.len(), picker_w, &safe_area),
                    );
                    let picker = SocketPicker::new(
                        SharedString::from(format!("socket-in-picker-{}", node_key(target))),
                        in_sockets,
                    )
                    .width(picker_w)
                    .filter_type(Some(ty))
                    .highlight_compatible(true)
                    .on_pick({
                        let view = view.clone();
                        move |key, _, cx| {
                            let Some(sk) = SocketKey::intern(key.as_ref()) else {
                                return;
                            };
                            view.update(cx, |this, cx| {
                                this.connect_carrying_to_input(target, sk, cx);
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density);

                    layer = layer.child(
                        deferred(
                            div()
                                .id("canvas-set-socket-popup")
                                .absolute()
                                .left(origin.x)
                                .top(origin.y)
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                                .child(picker),
                        )
                        .with_priority(5),
                    );
                }
            }
            NodeConnectFlow::Idle | NodeConnectFlow::CarryingWire { .. } => {}
        }

        if let Some(picker) = self.nodes.wire_move_picker.as_ref() {
            let connection = picker.connection;
            let end = picker.end;
            let target = picker.target;
            let cursor = picker.cursor;
            if let Some(conn) = doc.connection(connection)
                && object_screen_bounds(doc, viewport, target).is_some()
            {
                let allowed = self.retarget_sockets(&conn, end, target);
                let side = match end {
                    SocketDir::In => SocketDirectionUi::Input,
                    SocketDir::Out => SocketDirectionUi::Output,
                };
                let sockets: Vec<_> = object_sockets_ui(doc, target)
                    .into_iter()
                    .filter(|sock| sock.dir == side)
                    .map(|sock| {
                        let compatible = allowed
                            .iter()
                            .any(|def| def.key.as_str() == sock.key.as_ref());
                        sock.compatible(compatible)
                    })
                    .collect();
                if !allowed.is_empty() {
                    let safe_area = SocketMenuSafeArea {
                        stage_size,
                        theme,
                        density,
                        docked_bar,
                        assets_open,
                    };
                    let origin = socket_menu_origin(cursor, sockets.len(), picker_w, &safe_area);
                    let menu = SocketPicker::new(
                        SharedString::from(format!("wire-move-picker-{}", node_key(target))),
                        sockets,
                    )
                    .width(picker_w)
                    .highlight_compatible(true)
                    .on_pick({
                        let view = view.clone();
                        move |key, _, cx| {
                            let Some(sk) = SocketKey::intern(key.as_ref()) else {
                                return;
                            };
                            view.update(cx, |this, cx| {
                                this.commit_wire_move(connection, end, target, sk, cx);
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density);
                    layer = layer.child(
                        deferred(
                            div()
                                .id("canvas-wire-move-popup")
                                .absolute()
                                .left(origin.x)
                                .top(origin.y)
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                                .child(menu),
                        )
                        .with_priority(5),
                    );
                }
            }
        }

        if let Some(menu) =
            self.wire_place_combobox(theme, density, stage_size, docked_bar, assets_open, cx)
        {
            layer = layer.child(deferred(menu).with_priority(5));
        }

        // 6. Wire-slash overlay (red cut line + `×`, or accent Reroute bundle line + live dot previews).
        if let Some((cut_start, cut_end)) = self
            .nodes
            .wire_cut
            .as_ref()
            .and_then(NodeWireCut::preview_segment)
        {
            if slash_mode == Some(super::super::nodes::WireSlashMode::Reroute) {
                layer = layer.child(
                    WireCutOverlay::new(cut_start, cut_end)
                        .color(theme.accent)
                        .icon("circle-dot")
                        .theme(theme.clone())
                        .density(density),
                );
                let start_v = Vec2::new(cut_start.x.as_f32(), cut_start.y.as_f32());
                let end_v = Vec2::new(cut_end.x.as_f32(), cut_end.y.as_f32());
                let scaled = if (zoom - 1.0).abs() > 1e-4 {
                    theme.scaled(zoom)
                } else {
                    theme.clone()
                };
                let dot_d = (24.0 * zoom).max(10.0);
                let core_d = (dot_d * 0.5).max(5.0);
                let border_w = (1.5 * zoom).clamp(1.0, 2.5);
                let sizes = theme.control_sizes(density);
                let med_pad = theme.frame.padding(gpui_duckx::FrameTier::Medium);
                let med_radius = theme.frame.radius(gpui_duckx::FrameTier::Medium);
                let badge_gap = theme.frame.gap(gpui_duckx::FrameTier::Large);
                let badge_outer_h = sizes.chip + med_pad * 2.0 + 2.0;
                for preview in self.compute_reroute_slash_bundles(start_v, end_v) {
                    let dot_color = socket_type_to_ui(preview.ty).color(theme);
                    let marker = div()
                        .absolute()
                        .left(preview.screen_center.x - px(dot_d * 0.5))
                        .top(preview.screen_center.y - px(dot_d * 0.5))
                        .size(px(dot_d))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(gpui_duckx::to_hsla(scaled.panel.bg))
                        .border(px(border_w))
                        .border_color(gpui_duckx::to_hsla(dot_color))
                        .shadow(gpui_duckx::elevation_shadows(
                            &scaled,
                            gpui_duckx::Elevation::Dock,
                        ))
                        .child(
                            div()
                                .size(px(core_d))
                                .rounded_full()
                                .bg(gpui_duckx::to_hsla(dot_color)),
                        );
                    layer = layer.child(marker);
                    if preview.connections.len() > 1 {
                        let count_label = format!("{}", preview.connections.len());
                        layer = layer.child(
                            div()
                                .absolute()
                                .left(preview.screen_center.x + px(dot_d * 0.5 + badge_gap))
                                .top(preview.screen_center.y - px(badge_outer_h * 0.5))
                                .flex()
                                .flex_none()
                                .p(px(med_pad))
                                .rounded(px(med_radius))
                                .bg(gpui_duckx::to_hsla(theme.panel.bg))
                                .border_1()
                                .border_color(gpui_duckx::to_hsla(dot_color))
                                .shadow(gpui_duckx::elevation_shadows(
                                    theme,
                                    gpui_duckx::Elevation::Dock,
                                ))
                                .child(
                                    gpui_duckx::Badge::new(count_label)
                                        .color(dot_color)
                                        .filled(true)
                                        .mono()
                                        .theme(theme.clone())
                                        .density(density),
                                ),
                        );
                    }
                }
            } else {
                layer = layer.child(
                    WireCutOverlay::new(cut_start, cut_end)
                        .theme(theme.clone())
                        .density(density),
                );
            }
        }

        if let Some(plug) = self.socket_plug_overlay(theme) {
            layer = layer.child(plug);
        }

        if is_hover_wire
            && self.drag.is_none()
            && self.inline_edit.target.is_none()
            && self.session.context().mode() == duckx_core::EditorMode::Object
            && self.menu.is_none()
            && self.nodes.param_context_menu.is_none()
            && self.nodes.output_popover.is_none()
            && self.nodes.color_ramp_tools_popover.is_none()
            && self.ai_nodes.attach_popover.is_none()
            && !self.ai_nodes.is_picking()
            && self.nodes.place_picker.is_none()
            && self.nodes.wire_move_picker.is_none()
            && !self.chrome.settings_open
            && !self.chrome.new_doc_modal_open
            && !self.chrome.open_doc_modal_open
            && let Some(cid) = self.nodes.hovered_wire
            && let Some(conn) = doc.connection(cid)
            && in_isolation_scope(conn.from_object)
            && in_isolation_scope(conn.to_object)
            && in_front(conn.from_object)
            && in_front(conn.to_object)
            && let Some((from_pt, to_pt)) = self.wire_endpoints_screen(conn)
        {
            let from_socket = socket_display_label(doc, conn.from_object, conn.from_socket);
            let to_socket = socket_display_label(doc, conn.to_object, conn.to_socket);
            let from_color = doc
                .get_socket(conn.from_object, conn.from_socket, SocketDir::Out)
                .map(|d| socket_type_to_ui(d.ty).color(theme))
                .unwrap_or_else(|| theme.wire());
            let to_color = doc
                .get_socket(conn.to_object, conn.to_socket, SocketDir::In)
                .map(|d| socket_type_to_ui(d.ty).color(theme))
                .unwrap_or(from_color);
            let insets =
                canvas_safe_insets(theme, density, docked_bar, assets_open, !assets_open, true);
            let safe = Bounds::new(
                point(insets.left, insets.top),
                size(
                    (stage_size.width - insets.left - insets.right).max(px(0.0)),
                    (stage_size.height - insets.top - insets.bottom).max(px(0.0)),
                ),
            );
            let cursor = self
                .nodes
                .hovered_wire_cursor
                .unwrap_or_else(|| wire_bezier_point(from_pt, to_pt, 0.5));
            let placement = wire_tooltip_placement(
                cursor,
                stage_size,
                safe,
                wire_tooltip_height(theme, density),
            );
            let mut tip_wrap = div().absolute().top(placement.top);
            tip_wrap = match placement.horizontal {
                WireTooltipHorizontal::Left(x) => tip_wrap.left(x),
                WireTooltipHorizontal::Right(r) => tip_wrap.right(r),
            };
            layer = layer.child(
                tip_wrap.child(
                    WireTooltip::new(
                        SharedString::from(format!(
                            "wire-tooltip-{}-{}",
                            cid.index(),
                            cid.generation()
                        )),
                        from_socket,
                        to_socket,
                    )
                    .from_color(from_color)
                    .to_color(to_color)
                    .theme(theme.clone())
                    .density(density),
                ),
            );
        }

        Some(layer.into_any_element())
    }

    pub(super) fn build_output_popover_children(
        &self,
        sink_id: ObjectId,
        kind: OutputPopoverKind,
        settings: &duckx_core::OutputSettings,
        view: &gpui::Entity<Editor>,
        theme: &Theme,
        density: Density,
    ) -> Vec<AnyElement> {
        let mut children: Vec<AnyElement> = Vec::new();

        match kind {
            OutputPopoverKind::Delay => {
                let mut toggle_settings = settings.clone();
                toggle_settings.auto_enabled = !settings.auto_enabled;
                let auto_btn = Button::new(if settings.auto_enabled {
                    "Auto Process: On"
                } else {
                    "Auto Process: Off"
                })
                .id(SharedString::from(format!(
                    "pop-auto-toggle-{}",
                    node_key(sink_id)
                )))
                .small()
                .icon("bolt")
                .selected(settings.auto_enabled)
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.set_node_params(
                                sink_id,
                                NodeParams::ImageOutput(toggle_settings.clone()),
                                false,
                                cx,
                            );
                        });
                    }
                })
                .fill()
                .theme(theme.clone())
                .density(density);

                let delay_input = NumberInput::new(
                    SharedString::from(format!("pop-delay-ms-{}", node_key(sink_id))),
                    settings.auto_delay_ms as f32,
                    0.0..=5000.0,
                )
                .compact()
                .step(25.0)
                .precision(0)
                .on_change({
                    let view = view.clone();
                    let base = settings.clone();
                    move |val, _, cx| {
                        let mut next = base.clone();
                        next.auto_delay_ms = val.round().clamp(0.0, 5000.0) as u32;
                        view.update(cx, |this, cx| {
                            this.set_node_params(sink_id, NodeParams::ImageOutput(next), true, cx);
                        });
                    }
                })
                .theme(theme.clone())
                .density(density);

                children.push(auto_btn.into_any_element());
                children.push(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(theme.frame.gap(gpui_duckx::FrameTier::Large)))
                        .child(
                            div().flex_shrink_0().child(
                                UiText::new("Delay (ms)")
                                    .xs()
                                    .secondary()
                                    .nowrap()
                                    .theme(theme.clone()),
                            ),
                        )
                        .child(div().flex_1().min_w_0().child(delay_input))
                        .into_any_element(),
                );
            }
            OutputPopoverKind::AutoSave => {
                let has_path = settings.auto_save_path.is_some();
                let path_missing = settings
                    .auto_save_path
                    .as_deref()
                    .is_some_and(|p| !resolve_auto_save_path(p, self.doc_io.path.as_deref()).1);
                let auto_save_disabled = !has_path || path_missing;
                let auto_save_on = settings.auto_save_enabled && !auto_save_disabled;

                let mut toggle_settings = settings.clone();
                toggle_settings.auto_save_enabled = !settings.auto_save_enabled;
                let toggle_btn = Button::new(if auto_save_on {
                    "Auto Save: On"
                } else {
                    "Auto Save: Off"
                })
                .id(SharedString::from(format!(
                    "pop-auto-save-toggle-{}",
                    node_key(sink_id)
                )))
                .small()
                .icon("bolt")
                .selected(auto_save_on)
                .disabled(auto_save_disabled)
                .tooltip(if auto_save_disabled {
                    "Choose a valid output file path first"
                } else {
                    "Automatically save full resolution after each process"
                })
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        if auto_save_disabled {
                            return;
                        }
                        view.update(cx, |this, cx| {
                            this.set_node_params(
                                sink_id,
                                NodeParams::ImageOutput(toggle_settings.clone()),
                                false,
                                cx,
                            );
                        });
                    }
                })
                .fill()
                .theme(theme.clone())
                .density(density);

                let folder_icon = if path_missing { "folder-x" } else { "folder" };
                let path_btn_label = if path_missing {
                    "Missing Folder — Pick Path…"
                } else if has_path {
                    "Change Output Path…"
                } else {
                    "Choose Output Path…"
                };
                let path_btn = Button::new(path_btn_label)
                    .id(SharedString::from(format!(
                        "pop-auto-save-path-{}",
                        node_key(sink_id)
                    )))
                    .small()
                    .icon(folder_icon)
                    .danger(path_missing)
                    .on_click({
                        let view = view.clone();
                        move |window, cx| {
                            view.update(cx, |this, cx| {
                                this.prompt_output_save_path(sink_id, window, cx);
                            });
                        }
                    })
                    .fill()
                    .theme(theme.clone())
                    .density(density);

                children.push(toggle_btn.into_any_element());
                if let Some(ref p) = settings.auto_save_path {
                    children.push(
                        div()
                            .w_full()
                            .min_w_0()
                            .child(
                                UiText::new(p.clone())
                                    .xs()
                                    .muted()
                                    .truncate()
                                    .theme(theme.clone()),
                            )
                            .into_any_element(),
                    );
                }
                children.push(path_btn.into_any_element());
            }
            OutputPopoverKind::Resolution => {
                let mut preset_row = div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .gap(px(theme.frame.gap(gpui_duckx::FrameTier::Medium)));
                for pct in PreviewResolution::PERCENT_PRESETS {
                    let active = settings.preview == PreviewResolution::Percent(pct);
                    let mut next = settings.clone();
                    next.preview = PreviewResolution::Percent(pct);
                    preset_row = preset_row.child(
                        div().flex_1().min_w_0().child(
                            Button::new(format!("{pct}%"))
                                .id(SharedString::from(format!(
                                    "pop-res-{pct}-{}",
                                    node_key(sink_id)
                                )))
                                .small()
                                .fill()
                                .selected(active)
                                .on_click({
                                    let view = view.clone();
                                    move |_, cx| {
                                        view.update(cx, |this, cx| {
                                            this.set_node_params(
                                                sink_id,
                                                NodeParams::ImageOutput(next.clone()),
                                                false,
                                                cx,
                                            );
                                        });
                                    }
                                })
                                .theme(theme.clone())
                                .density(density),
                        ),
                    );
                }

                let width_on = matches!(settings.preview, PreviewResolution::LongEdge(_));
                let width_px = match settings.preview {
                    PreviewResolution::LongEdge(px) => px as f32,
                    PreviewResolution::Percent(_) => 128.0,
                };
                let width_switch = Switch::new(
                    SharedString::from(format!("pop-width-on-{}", node_key(sink_id))),
                    width_on,
                )
                .on_toggle({
                    let view = view.clone();
                    let base = settings.clone();
                    move |on, _, cx| {
                        let mut next = base.clone();
                        next.preview = if on {
                            PreviewResolution::LongEdge(width_px.round().clamp(16.0, 8192.0) as u32)
                        } else {
                            PreviewResolution::Percent(100)
                        };
                        view.update(cx, |this, cx| {
                            this.set_node_params(sink_id, NodeParams::ImageOutput(next), false, cx);
                        });
                    }
                })
                .theme(theme.clone())
                .density(density);
                let width_input = NumberInput::new(
                    SharedString::from(format!("pop-width-px-{}", node_key(sink_id))),
                    width_px,
                    16.0..=8192.0,
                )
                .compact()
                .step(16.0)
                .precision(0)
                .disabled(!width_on)
                .on_change({
                    let view = view.clone();
                    let base = settings.clone();
                    move |val, _, cx| {
                        let mut next = base.clone();
                        next.preview =
                            PreviewResolution::LongEdge(val.round().clamp(16.0, 8192.0) as u32);
                        view.update(cx, |this, cx| {
                            this.set_node_params(sink_id, NodeParams::ImageOutput(next), false, cx);
                        });
                    }
                })
                .theme(theme.clone())
                .density(density);

                children.push(
                    UiText::new("Preview Scale")
                        .xs()
                        .secondary()
                        .theme(theme.clone())
                        .into_any_element(),
                );
                children.push(preset_row.into_any_element());
                children.push(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(theme.frame.gap(gpui_duckx::FrameTier::Large)))
                        .child(width_switch)
                        .child(UiText::new("Width").xs().secondary().theme(theme.clone()))
                        .child(div().flex_1().min_w_0().child(width_input))
                        .into_any_element(),
                );
            }
        }

        children
    }

    fn move_pinned_node(
        &mut self,
        drag: PinDrag,
        cursor: Point<Pixels>,
        stage_bounds: &Rc<Cell<Option<Bounds<Pixels>>>>,
        theme: &Theme,
        density: Density,
    ) {
        let local = to_stage_point(cursor, stage_bounds);
        let raw = point(local.x - drag.grab.x, local.y - drag.grab.y);
        let screen = self.session.context().viewport().screen_size();
        let stage = pin_stage_rect(stage_bounds.get(), screen);
        let insets = pin_chrome_insets(
            theme,
            density,
            self.has_docked_object_bar(),
            self.chrome.assets_open,
        );
        let origin = self.clamp_pinned_origin(drag.id, raw, stage, insets, theme, density);
        if let Some(pin) = self.nodes.pins.iter_mut().find(|pin| pin.id == drag.id) {
            pin.origin = origin;
        } else {
            self.nodes.pin_drag = None;
        }
    }
}
