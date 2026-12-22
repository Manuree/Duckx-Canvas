//! Compact circular Reroute dot rendering (`NodeKind::Reroute`).
//! Uses the exact `NodeCard` surface (`panel.bg`), `Elevation::Dock` shadow,
//! and Nested Curves (`Medium` outer → `Small` inner `field.bg` title bar) for labels.

use super::*;
use gpui::StatefulInteractiveElement;
use gpui_duckx::{Elevation, Tooltip, elevation_shadows, to_hsla};

impl Editor {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn build_reroute_node(
        &self,
        obj_id: ObjectId,
        node: &NodePayload,
        selected: bool,
        zoom: f32,
        stage_bounds: &Rc<Cell<Option<Bounds<Pixels>>>>,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let doc = self.session.document();
        let obj = doc.object(obj_id)?;
        let view = cx.entity();
        let is_renaming =
            self.inline_edit.target == Some(super::super::EditTarget::NodeName(obj_id));
        let raw_name = obj.name().trim();
        let has_custom_name = !raw_name.is_empty() && !raw_name.eq_ignore_ascii_case("Reroute");
        let label_text = if has_custom_name {
            raw_name.to_string()
        } else {
            String::new()
        };

        let sockets = doc.object_sockets(obj_id);
        let active_ty = sockets
            .iter()
            .find(|def| def.dir == SocketDir::Out)
            .map(|def| def.ty)
            .unwrap_or(SocketType::Any);
        let ui_ty = socket_type_to_ui(active_ty);
        let socket_color = ui_ty.color(theme);
        let is_typed = active_ty != SocketType::Any;

        let mut flow_state = self.nodes.flow.node_flow_state(obj_id, true, theme);
        if flow_state == NodeFlowState::Idle
            && let Some(picker) = &self.nodes.wire_move_picker
            && picker.target == obj_id
            && let Some(band) = self.wire_move_band()
        {
            flow_state = NodeFlowState::PickingInput(socket_type_to_ui(band.ty).color(theme));
        }

        let z = if zoom.is_finite() {
            zoom.clamp(0.1, 8.0)
        } else {
            1.0
        };
        let scaled = if (z - 1.0).abs() > 1e-4 {
            theme.scaled(z)
        } else {
            theme.clone()
        };
        let sizes = scaled.control_sizes(density);
        let med_pad = scaled.frame.padding(FrameTier::Medium);
        let med_radius = scaled.frame.radius(FrameTier::Medium);
        let small_radius = scaled.frame.radius(FrameTier::Small);
        let small_gap = scaled.frame.gap(FrameTier::Small);

        let box_w = (node.width * z).max(1.0);
        let box_h = (node.height * z).max(1.0);
        let dot_d = box_w.min(box_h).max(10.0);
        let dot_left = (box_w - dot_d) * 0.5;
        let dot_top = (box_h - dot_d) * 0.5;
        let core_size = (dot_d * 0.5).max(5.0);
        let border_w = (1.5 * z).clamp(1.0, 2.5);

        let border_color = match flow_state {
            NodeFlowState::WireSource(c) | NodeFlowState::PickingInput(c) => c,
            NodeFlowState::TargetCandidate | NodeFlowState::PickingOutput => scaled.accent,
            NodeFlowState::Error => scaled.status.error,
            NodeFlowState::Idle => {
                if selected {
                    scaled.accent
                } else if is_typed {
                    socket_color
                } else {
                    scaled.border
                }
            }
        };

        let label_border_color = match flow_state {
            NodeFlowState::WireSource(c) | NodeFlowState::PickingInput(c) => c,
            NodeFlowState::TargetCandidate | NodeFlowState::PickingOutput => scaled.accent,
            NodeFlowState::Error => scaled.status.error,
            NodeFlowState::Idle => {
                if selected {
                    scaled.accent
                } else {
                    scaled.border
                }
            }
        };

        let ring_color = match flow_state {
            NodeFlowState::WireSource(c) | NodeFlowState::PickingInput(c) => Some(c.opacity(0.32)),
            NodeFlowState::TargetCandidate | NodeFlowState::PickingOutput => {
                Some(scaled.accent.opacity(0.28))
            }
            NodeFlowState::Error => Some(scaled.status.error.opacity(0.32)),
            NodeFlowState::Idle if selected => Some(scaled.accent.opacity(0.28)),
            NodeFlowState::Idle => None,
        };
        let ring_pad = if ring_color.is_some() {
            (4.0 * z).clamp(2.5, 6.0)
        } else {
            0.0
        };

        let editable = self
            .session
            .isolated_group()
            .is_none_or(|scope| duckx_core::in_edit_scope(doc, obj_id, scope));

        let tip_title = SharedString::from(if has_custom_name {
            raw_name.to_string()
        } else {
            "Reroute".to_string()
        });
        let tip_desc = SharedString::from(format!(
            "{} · Shift+click wire or Shift+right-drag across wires",
            ui_ty.label()
        ));
        let tip_theme = theme.clone();

        let core_hover = to_hsla(socket_color.mix(Color::WHITE, 0.16));
        let dot_id = SharedString::from(format!("node-reroute-{}", node_key(obj_id)));
        let mut dot = div()
            .id(dot_id)
            .absolute()
            .left(px(dot_left))
            .top(px(dot_top))
            .size(px(dot_d))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(to_hsla(scaled.panel.bg))
            .border(px(border_w))
            .border_color(to_hsla(border_color))
            .shadow(elevation_shadows(&scaled, Elevation::Dock))
            .cursor_grab()
            .child(
                div()
                    .size(px(core_size))
                    .rounded_full()
                    .bg(to_hsla(socket_color))
                    .hover(move |s| s.bg(core_hover)),
            )
            .tooltip(move |_, cx| {
                Tooltip::new(tip_title.clone())
                    .description(tip_desc.clone())
                    .theme(tip_theme.clone())
                    .density(density)
                    .into_view(cx)
            });

        if editable {
            let view_left = view.clone();
            let sb_left = stage_bounds.clone();
            let view_right = view.clone();
            let sb_right = stage_bounds.clone();
            dot = dot
                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    cx.stop_propagation();
                    let local = super::to_stage_point(ev.position, &sb_left);
                    let screen = Vec2::new(local.x.as_f32(), local.y.as_f32());
                    view_left.update(cx, |this, cx| {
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
                            this.open_output_picker(obj_id, Some(local), cx);
                            return;
                        }
                        if ev.click_count >= 2 && !ev.modifiers.shift && !ev.modifiers.alt {
                            this.begin_node_name_edit(obj_id, window, cx);
                            return;
                        }
                        if ev.modifiers.shift {
                            this.session.select_toggle(obj_id);
                            cx.notify();
                            return;
                        }
                        this.start_node_header_drag(obj_id, ev.position, window, cx);
                    });
                })
                .on_mouse_down(MouseButton::Right, move |ev, window, cx| {
                    cx.stop_propagation();
                    let local = super::to_stage_point(ev.position, &sb_right);
                    view_right.update(cx, |this, cx| {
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
                            return;
                        }
                        this.open_node_title_menu(obj_id, local, window, cx);
                    });
                });
        }

        let mut root = div().relative().w(px(box_w)).h(px(box_h));
        if let Some(ring) = ring_color {
            root = root.child(
                div()
                    .absolute()
                    .left(px(dot_left - ring_pad))
                    .top(px(dot_top - ring_pad))
                    .size(px(dot_d + ring_pad * 2.0))
                    .rounded_full()
                    .border(px((2.0 * z).clamp(1.0, 3.0)))
                    .border_color(to_hsla(ring)),
            );
        }
        root = root.child(dot);

        // NodeCard-styled label shell: Medium `panel.bg` outer frame -> Small `field.bg` title bar.
        if !is_renaming && has_custom_name {
            let gap = ring_pad + (6.0 * z).max(4.0);
            let title_bar = div()
                .px(px(sizes.inset_x_compact))
                .py(px(med_pad))
                .rounded(px(small_radius))
                .bg(to_hsla(scaled.field.bg))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(small_gap))
                .child(
                    div().flex_shrink_0().child(
                        Icon::new("circle-dot")
                            .size(px(sizes.icon_xs))
                            .color(socket_color)
                            .theme(scaled.clone()),
                    ),
                )
                .child(
                    UiText::new(label_text)
                        .sm()
                        .semibold()
                        .primary()
                        .nowrap()
                        .theme(scaled.clone()),
                );
            root = root.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(box_h - dot_top + gap))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .flex_none()
                            .p(px(med_pad))
                            .rounded(px(med_radius))
                            .bg(to_hsla(scaled.panel.bg))
                            .border_1()
                            .border_color(to_hsla(label_border_color))
                            .shadow(elevation_shadows(&scaled, Elevation::Dock))
                            .child(title_bar),
                    ),
            );
        }

        Some(root.into_any_element())
    }
}
