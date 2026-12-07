use super::*;

impl Editor {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn build_node_card(
        &self,
        obj_id: ObjectId,
        node: &NodePayload,
        stage_bounds: &Rc<Cell<Option<Bounds<Pixels>>>>,
        selected: bool,
        zoom: f32,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let doc = self.session.document();
        let obj = doc.object(obj_id)?;
        let title = if obj.name().trim().is_empty() {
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
        let sockets = object_sockets_ui(doc, obj_id);
        let driven_sources = driven_sources_ui(doc, obj_id);
        let view = cx.entity();
        let node_id_str = SharedString::from(format!("node-{}", node_key(obj_id)));
        let has_inputs = doc
            .object_sockets(obj_id)
            .iter()
            .any(|def| def.dir == SocketDir::In);

        let mut flow_state = self.nodes.flow.node_flow_state(obj_id, has_inputs, theme);
        if flow_state == NodeFlowState::Idle
            && let Some(sink) = self.nodes.sinks.get(&obj_id)
            && matches!(sink.eval_state, SinkEvalUiState::Error(_))
        {
            flow_state = NodeFlowState::Error;
        }

        let current_h = node.height;
        let measure_view = view.clone();
        let zoom_settling = self.is_zoom_settling();
        let mut card = NodeCard::new(node_id_str, title)
            .icon(node.kind().icon())
            .width(px(node.width))
            .metrics_scale(node.content_scale)
            .zoom(zoom)
            .selected(selected)
            .collapsed(node.collapsed)
            .flow_state(flow_state)
            .clicks_pass_through(self.nodes.output_place.is_some())
            .sockets(sockets)
            .driven_sources(driven_sources);
        if !zoom_settling {
            card = card.on_measure(move |measured, cx| {
                let z = zoom.max(0.05);
                let world_h = (measured.height.as_f32() / z).clamp(24.0, 2000.0);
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
        let mut card = card
            .on_click({
                let view = view.clone();
                let sb = stage_bounds.clone();
                move |window, cx| {
                    let screen = to_stage_vec2(window.mouse_position(), &sb);
                    view.update(cx, |this, cx| {
                        if this.try_complete_output_image_place(screen, cx) {
                            return;
                        }
                        if this.handle_carrying_wire_click_object(obj_id, cx) {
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
            .on_secondary_click({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        if this.cancel_output_image_place() {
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
                            NodeConnectFlow::CarryingWire { source, .. } if source != obj_id => {
                                let _ = this.handle_carrying_wire_click_object(obj_id, cx);
                            }
                            NodeConnectFlow::PickingOutput { source } if source == obj_id => {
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
                        if this.cancel_output_image_place() {
                            cx.notify();
                            return;
                        }
                        this.disconnect_socket_wires(obj_id, d, sk, cx);
                    });
                }
            })
            .theme(theme.clone())
            .density(density);
        let external_image_preview = node.kind() == NodeKind::ImageOutput
            && !doc.connected_image_preview_targets(obj_id).is_empty();
        if node.height_locked && !external_image_preview {
            card = card.height(px(node.height));
        }

        let ctx = NodeCardParamCtx {
            obj_id,
            node,
            doc,
            view: &view,
            stage_bounds,
            zoom,
            theme,
            density,
        };
        card = self.populate_node_card_params_a(card, &ctx);
        card = self.populate_node_card_params_b(card, &ctx);

        let tool = self.session.context().tool();
        if selected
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

        Some(card.into_any_element())
    }
}
