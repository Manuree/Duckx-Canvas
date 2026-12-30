//! Pull Socket hover and the carried-wire "search, place, pick a socket, then connect" combobox.

use std::f32::consts::FRAC_PI_4;
use std::time::Duration;

use duckx_core::{
    ConnectionId, Document, NodeCategory, NodeKind, NodeParams, NodePayload, ObjectId, OpResult,
    Payload, PlaceNodeOnWire, SocketDir, SocketKey, SocketType, ToolKind, Transform2D, Vec2,
    Viewport, node_socket_defs,
};
use gpui::{
    AnyElement, Bounds, Context, Easing, Edges, Hsla, InteractiveElement, IntoElement, MouseButton,
    ParentElement, PathBuilder, Pixels, Point, SharedString, Size, Styled, TimedTransformation,
    Transformation, Window, canvas, div, point, px, radians, size,
};
use gpui_duckx::{
    Combobox, Density, DropdownItem, DropdownOption, Elevation, Icon, NodeConnectFlow,
    SocketDirectionUi, Theme, WIRE_HIT_TOLERANCE_PX, canvas_safe_insets, elevation_shadows,
    socket_picker_at_cursor, to_hsla, wire_bezier_point,
};

use super::Editor;
use super::nodes::{
    NodeToolMode, WirePlacePicker, node_wire_anchor, object_screen_bounds, object_sockets_ui,
    socket_type_to_ui,
};

const PLACE_MENU_W: f32 = 280.0;
const PLACE_MENU_H: f32 = 360.0;

impl Editor {
    pub(crate) fn reconcile_wire_hover(&mut self) {
        if !self.nodes.flow.is_carrying() {
            self.nodes.place_picker = None;
        }
        if !self.socket_hover_armed() {
            self.nodes.hover_target = None;
            self.nodes.socket_cursor = None;
        }
    }

    pub(crate) fn socket_hover_armed(&self) -> bool {
        if self.nodes.place_picker.is_some() {
            return false;
        }
        if self.active_wire_drag().is_some() {
            return true;
        }
        let pulling = self.session.context().tool() == ToolKind::Node
            && self.nodes.tool_mode == NodeToolMode::GetSocket
            && !self.nodes.flow.is_carrying();
        pulling || self.nodes.flow.is_carrying()
    }

    pub(crate) fn update_socket_hover(&mut self, screen: Vec2, cx: &mut Context<Self>) {
        if !self.socket_hover_armed() {
            let changed =
                self.nodes.hover_target.take().is_some() | self.nodes.socket_cursor.take().is_some();
            if changed {
                cx.notify();
            }
            return;
        }
        if screen.x < 0.0 || screen.y < 0.0 {
            let changed =
                self.nodes.hover_target.take().is_some() | self.nodes.socket_cursor.take().is_some();
            if changed {
                cx.notify();
            }
            return;
        }
        let next_cursor = if !self.nodes.flow.is_carrying() && self.active_wire_drag().is_none() {
            Some(point(px(screen.x), px(screen.y)))
        } else {
            None
        };
        let doc = self.session.document();
        let viewport = self.session.context().viewport();
        let hit = front_object_at(doc, viewport, screen);
        let next = hit.filter(|id| self.socket_hover_candidate(*id));
        if next != self.nodes.hover_target || next_cursor != self.nodes.socket_cursor {
            self.nodes.hover_target = next;
            self.nodes.socket_cursor = next_cursor;
            cx.notify();
        }
    }

    fn socket_hover_candidate(&self, id: ObjectId) -> bool {
        let wire_move = self
            .active_wire_drag()
            .map(|drag| (drag.connection, drag.end))
            .and_then(|(connection, end)| {
                self.session
                    .document()
                    .connection(connection)
                    .map(|conn| (conn, end))
            });
        if let Some((conn, end)) = wire_move {
            return !self.retarget_sockets(&conn, end, id).is_empty();
        }
        let doc = self.session.document();
        if self.nodes.flow.is_carrying() {
            let Some((source, out_key, _)) = self.nodes.flow.pending_source() else {
                return false;
            };
            let Some(key) = SocketKey::intern(out_key.as_ref()) else {
                return false;
            };
            return !doc.compatible_inputs(source, key, id).is_empty();
        }
        doc.object_sockets(id)
            .iter()
            .any(|def| def.dir == SocketDir::Out)
    }

    pub(crate) fn socket_hover_element(&self, theme: &Theme) -> Option<AnyElement> {
        let id = self.nodes.hover_target?;
        let doc = self.session.document();
        let viewport = self.session.context().viewport();
        let corners = object_screen_corners(doc, viewport, id)?;
        let fill = to_hsla(theme.handle.handle_color.opacity(0.16));
        let stroke = to_hsla(theme.handle.handle_color);
        let width = px(theme.handle.selection_width.max(1.0));
        Some(
            canvas(
                |bounds, _, _| bounds,
                move |bounds, _, window, _| {
                    paint_hover_quad(bounds, corners, fill, stroke, width, window);
                },
            )
            .absolute()
            .inset_0()
            .into_any_element(),
        )
    }

    pub(crate) fn socket_plug_overlay(&self, theme: &Theme) -> Option<AnyElement> {
        if self.nodes.place_picker.is_some()
            || self.nodes.wire_move_picker.is_some()
            || self.nodes.wire_cut.is_some()
            || matches!(
                self.nodes.flow,
                NodeConnectFlow::PickingOutput { .. } | NodeConnectFlow::PickingInput { .. }
            )
        {
            return None;
        }

        let doc = self.session.document();
        let viewport = self.session.context().viewport();
        let zoom = viewport.zoom();
        let stack_width = (theme.node.socket_stack.width * zoom).max(3.0);

        let (cursor, mode, icon_name, color, base_svg_angle, dir_rad) =
            if let Some(band) = self.wire_move_band() {
                let drag = self.active_wire_drag()?;
                let moving_to = drag.end == SocketDir::In;
                let cursor = if moving_to { band.to } else { band.from };
                let dir_rad = plug_tangent_angle(band.from, band.to, moving_to);
                let base_svg_angle = plug_svg_rotation(dir_rad);
                let wire_color = socket_type_to_ui(band.ty).color(theme);
                let cursor_vec = Vec2::new(cursor.x.as_f32(), cursor.y.as_f32());
                let (mode, icon_name, color) = if self.nodes.hover_target.is_some() {
                    (PlugCursorMode::PutReady, "plug-connected", wire_color)
                } else if front_object_at(doc, viewport, cursor_vec).is_some() {
                    (PlugCursorMode::PutBlocked, "plug-x", theme.status.error)
                } else {
                    (PlugCursorMode::Carrying, "plug", wire_color)
                };
                (cursor, mode, icon_name, color, base_svg_angle, dir_rad)
            } else if let NodeConnectFlow::CarryingWire {
                source,
                out_key,
                ty,
                cursor,
                ..
            } = &self.nodes.flow
            {
                let from_pt = object_screen_bounds(doc, viewport, *source).map_or(*cursor, |b| {
                    let from_sockets = object_sockets_ui(doc, *source);
                    node_wire_anchor(
                        doc,
                        b,
                        *source,
                        SocketDirectionUi::Output,
                        &from_sockets,
                        out_key.as_ref(),
                        stack_width,
                    )
                    .unwrap_or_else(|| point(b.right(), b.top() + b.size.height * 0.5))
                });
                let dir_rad = plug_tangent_angle(from_pt, *cursor, true);
                let base_svg_angle = plug_svg_rotation(dir_rad);
                let wire_color = ty.color(theme);
                let cursor_vec = Vec2::new(cursor.x.as_f32(), cursor.y.as_f32());
                let blocked_hit = front_object_at(doc, viewport, cursor_vec)
                    .is_some_and(|hit_id| hit_id != *source);
                let (mode, icon_name, color) = if self.nodes.hover_target.is_some() {
                    (PlugCursorMode::PutReady, "plug-connected", wire_color)
                } else if blocked_hit {
                    (PlugCursorMode::PutBlocked, "plug-x", theme.status.error)
                } else {
                    (PlugCursorMode::Carrying, "plug", wire_color)
                };
                (*cursor, mode, icon_name, color, base_svg_angle, dir_rad)
            } else if self.session.context().tool() == ToolKind::Node
                && self.nodes.tool_mode == NodeToolMode::GetSocket
                && let Some(cursor) = self.nodes.socket_cursor
            {
                let (mode, color) = if self.nodes.hover_target.is_some() {
                    (PlugCursorMode::PullReady, theme.accent)
                } else {
                    (PlugCursorMode::PullIdle, theme.text.primary)
                };
                (cursor, mode, "plug", color, 0.0, 0.0)
            } else {
                return None;
            };

        let timed = plug_timed_transformation(mode, base_svg_angle, dir_rad);
        let badge_size = px(28.0);
        let offset = px(10.0);
        let border_color = match mode {
            PlugCursorMode::PullIdle => theme.border,
            PlugCursorMode::PullReady | PlugCursorMode::PutReady | PlugCursorMode::Carrying => {
                color.opacity(0.6)
            }
            PlugCursorMode::PutBlocked => theme.status.error.opacity(0.75),
        };

        Some(
            div()
                .absolute()
                .left(cursor.x + offset)
                .top(cursor.y + offset)
                .size(badge_size)
                .rounded(px(14.0))
                .flex()
                .items_center()
                .justify_center()
                .bg(to_hsla(theme.floating_surface_with_blur_fallback()))
                .border_1()
                .border_color(to_hsla(border_color))
                .shadow(elevation_shadows(theme, Elevation::Floating))
                .child(
                    Icon::new(icon_name)
                        .size(px(24.0))
                        .color(color)
                        .timed_transformation(timed),
                )
                .into_any_element(),
        )
    }

    pub(crate) fn open_wire_place_picker(
        &mut self,
        cursor: Point<Pixels>,
        screen: Vec2,
        cx: &mut Context<Self>,
    ) {
        let world = self.session.context().viewport().screen_to_world(screen);
        self.place_search.close();
        if let Some(picker) = self.nodes.place_picker.as_mut() {
            picker.cursor = cursor;
            picker.world = world;
        } else {
            self.nodes.place_generation = self.nodes.place_generation.saturating_add(1);
            self.nodes.place_picker = Some(WirePlacePicker {
                cursor,
                world,
                generation: self.nodes.place_generation,
            });
        }
        self.nodes.hover_target = None;
        let _ = self.nodes.flow.update_cursor(cursor);
        cx.notify();
    }

    pub(crate) fn place_carried_node(
        &mut self,
        kind: NodeKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = self.nodes.place_picker.take() else {
            return;
        };
        let Some((source, out_key_str, _)) = self.nodes.flow.pending_source() else {
            return;
        };
        let Some(out_key) = SocketKey::intern(out_key_str.as_ref()) else {
            self.nodes.flow.cancel();
            cx.notify();
            return;
        };
        let prev_selection: Vec<ObjectId> = self.session.selection().iter().collect();
        let prev_key = self.session.selection().key();
        let Some(id) = self.place_node_at(kind, picker.world, window, cx) else {
            self.nodes.flow.cancel();
            cx.notify();
            return;
        };
        if let Some(src_def) = self
            .session
            .document()
            .get_socket(source, out_key, SocketDir::Out)
        {
            match kind {
                NodeKind::IfElse if src_def.ty != SocketType::Bool => {
                    if let Some(Payload::Node(node)) = self.session.document().object_payload(id)
                        && let NodeParams::IfElse { condition, .. } = node.params
                    {
                        self.set_node_params(
                            id,
                            NodeParams::IfElse {
                                data_type: src_def.ty,
                                condition,
                                true_value: duckx_core::GroupPortValue::default_for(src_def.ty),
                                false_value: duckx_core::GroupPortValue::default_for(src_def.ty),
                            },
                            false,
                            cx,
                        );
                    }
                }
                NodeKind::ToText => {
                    let next_ty = match src_def.ty {
                        SocketType::Number => Some(duckx_core::ToTextDataType::Number),
                        SocketType::Bool => Some(duckx_core::ToTextDataType::Bool),
                        SocketType::Vec2 => Some(duckx_core::ToTextDataType::Vec2),
                        SocketType::Color => Some(duckx_core::ToTextDataType::Color),
                        _ => None,
                    };
                    if let Some(data_type) = next_ty
                        && let Some(Payload::Node(node)) =
                            self.session.document().object_payload(id)
                        && let NodeParams::ToText {
                            number,
                            bool_val,
                            vec2,
                            color,
                            decimals,
                            pad_width,
                            color_format,
                            ..
                        } = node.params
                    {
                        self.set_node_params(
                            id,
                            NodeParams::ToText {
                                data_type,
                                number,
                                bool_val,
                                vec2,
                                color,
                                decimals,
                                pad_width,
                                color_format,
                            },
                            false,
                            cx,
                        );
                    }
                }
                NodeKind::Compare => {
                    let cmp_ty = match src_def.ty {
                        SocketType::Number => Some(duckx_core::CompareDataType::Number),
                        SocketType::Vec2 => Some(duckx_core::CompareDataType::Vec2),
                        SocketType::Color => Some(duckx_core::CompareDataType::Color),
                        SocketType::Text => Some(duckx_core::CompareDataType::Text),
                        _ => None,
                    };
                    if let Some(next_ty) = cmp_ty
                        && let Some(Payload::Node(node)) =
                            self.session.document().object_payload(id)
                        && let NodeParams::Compare {
                            op,
                            vec_mode,
                            epsilon,
                            a_num,
                            b_num,
                            a_vec,
                            b_vec,
                            a_color,
                            b_color,
                            a_text,
                            b_text,
                            ..
                        } = node.params
                    {
                        self.set_node_params(
                            id,
                            NodeParams::Compare {
                                data_type: next_ty,
                                op,
                                vec_mode,
                                epsilon,
                                a_num,
                                b_num,
                                a_vec,
                                b_vec,
                                a_color,
                                b_color,
                                a_text,
                                b_text,
                            },
                            false,
                            cx,
                        );
                    }
                }
                _ => {}
            }
        }
        self.session.select_set(prev_selection);
        if let Some(key) = prev_key {
            let _ = self.session.set_key_object(Some(key));
        }
        if self
            .session
            .document()
            .compatible_inputs(source, out_key, id)
            .is_empty()
        {
            self.nodes.flow.cancel();
            self.show_toast(
                gpui_duckx::SnackbarKind::Warning,
                "This node has no compatible input.",
                cx,
            );
            return;
        }
        // Leave the wire carried and open the same input picker as a click on
        // an existing node. The connection waits until a socket is chosen.
        if !self.handle_carrying_wire_click_object(id, cx) {
            self.nodes.flow.cancel();
            self.show_toast(
                gpui_duckx::SnackbarKind::Warning,
                "Could not connect the new node.",
                cx,
            );
        }
    }

    /// Places `kind` on `connection`. Compatible sockets are wired. The rest of the wire drops.
    ///
    /// Returns `None` when the wire is already gone, so the caller can place on empty canvas.
    pub(crate) fn place_node_on_wire(
        &mut self,
        kind: NodeKind,
        world_center: Vec2,
        connection: ConnectionId,
        cx: &mut Context<Self>,
    ) -> Option<ObjectId> {
        let node = NodePayload::new(kind);
        let translation = Vec2::new(
            world_center.x - node.width * 0.5,
            world_center.y - node.height * 0.5,
        );
        let OpResult::Done(id) = self.session.exec(PlaceNodeOnWire {
            name: kind.default_title().to_string(),
            node,
            transform: Transform2D {
                translation,
                ..Transform2D::IDENTITY
            },
            connection,
        }) else {
            return None;
        };
        self.nodes.hovered_wire = None;
        self.nodes.tool_mode = NodeToolMode::Idle;
        self.nodes.open_category = None;
        self.nodes.addons_menu_open = false;
        cx.notify();
        Some(id)
    }

    /// True when the armed Place node has a socket that can take over `connection`.
    pub(crate) fn place_wire_would_connect(&self, connection: ConnectionId) -> bool {
        let NodeToolMode::Place(kind) = self.nodes.tool_mode else {
            return false;
        };
        let doc = self.session.document();
        let Some(conn) = doc.connection(connection) else {
            return false;
        };
        let node = NodePayload::new(kind);
        doc.wire_splice(conn, &node.params).connects()
    }

    /// Returns the compatible wire under the pointer while one node is being translated.
    pub(crate) fn drag_splice_wire(&self) -> Option<ConnectionId> {
        if !self.themes.show_node_wires || !self.session.modal_translate_moved() {
            return None;
        }
        let doc = self.session.document();
        if doc.connection_count() == 0 {
            return None;
        }
        let selection = self.session.selection();
        if selection.len() != 1 {
            return None;
        }
        let node_id = selection.active()?;
        if !matches!(doc.object_payload(node_id), Some(Payload::Node(_))) {
            return None;
        }
        let cursor = self.last_cursor_screen?;
        let cursor = point(px(cursor.x), px(cursor.y));
        let mut wires = Vec::new();
        let isolated = self.session.isolated_group();
        for (cid, conn) in doc.iter_connections() {
            if !super::nodes::endpoint_editable(doc, conn.from_object, isolated)
                || !super::nodes::endpoint_editable(doc, conn.to_object, isolated)
            {
                continue;
            }
            if !doc.wire_splice_for_node(node_id, conn).connects() {
                continue;
            }
            let Some((from_pt, to_pt)) = self.wire_endpoints_screen(conn) else {
                continue;
            };
            wires.push((cid, from_pt, to_pt));
        }
        closest_wire_within_tolerance(&wires, cursor, px(WIRE_HIT_TOLERANCE_PX))
    }

    pub(crate) fn wire_place_combobox(
        &self,
        theme: &Theme,
        density: Density,
        stage_size: Size<Pixels>,
        docked_bar: bool,
        assets_open: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let picker = self.nodes.place_picker.as_ref()?;
        if !self.nodes.flow.is_carrying() {
            return None;
        }
        let (_, _, ty) = self.nodes.flow.pending_source()?;
        let socket_ty = socket_ui_to_core(ty);
        let items = node_items_for_socket(socket_ty);
        let generation = picker.generation;
        let cursor = picker.cursor;
        let view = cx.entity();
        let origin = place_menu_origin(cursor, stage_size, theme, density, docked_bar, assets_open);
        let combo = Combobox::from_items(
            SharedString::from(format!("wire-place-node-{generation}")),
            items,
            None,
        )
        .placeholder("Search nodes…")
        .empty_text("No nodes accept this socket")
        .width(px(PLACE_MENU_W))
        .max_menu_height(px(240.0))
        .expanded(true)
        .autofocus(true)
        .on_select({
            let view = view.clone();
            move |value, window, cx| {
                let Some(kind) = NodeKind::parse(value.as_ref()) else {
                    return;
                };
                view.update(cx, |this, cx| {
                    this.place_carried_node(kind, window, cx);
                });
            }
        })
        .on_cancel({
            let view = view.clone();
            move |_, cx| {
                view.update(cx, |this, cx| {
                    if this.nodes.place_picker.take().is_some() {
                        cx.notify();
                    }
                });
            }
        })
        .theme(theme.clone())
        .density(density);
        Some(
            div()
                .absolute()
                .left(origin.x)
                .top(origin.y)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(combo)
                .into_any_element(),
        )
    }
}

fn place_menu_origin(
    cursor: Point<Pixels>,
    stage_size: Size<Pixels>,
    theme: &Theme,
    density: Density,
    docked_bar: bool,
    assets_open: bool,
) -> Point<Pixels> {
    let insets: Edges<Pixels> =
        canvas_safe_insets(theme, density, docked_bar, assets_open, !assets_open, true);
    let safe = Bounds::new(
        point(insets.left, insets.top),
        size(
            (stage_size.width - insets.left - insets.right).max(px(0.0)),
            (stage_size.height - insets.top - insets.bottom).max(px(0.0)),
        ),
    );
    socket_picker_at_cursor(cursor, size(px(PLACE_MENU_W), px(PLACE_MENU_H)), safe)
}

fn socket_ui_to_core(ty: gpui_duckx::SocketTypeUi) -> SocketType {
    match ty {
        gpui_duckx::SocketTypeUi::Number => SocketType::Number,
        gpui_duckx::SocketTypeUi::Text => SocketType::Text,
        gpui_duckx::SocketTypeUi::Color => SocketType::Color,
        gpui_duckx::SocketTypeUi::Image => SocketType::Image,
        gpui_duckx::SocketTypeUi::Vec2 => SocketType::Vec2,
        gpui_duckx::SocketTypeUi::Bool => SocketType::Bool,
        gpui_duckx::SocketTypeUi::Path => SocketType::Path,
        gpui_duckx::SocketTypeUi::Style => SocketType::Style,
        gpui_duckx::SocketTypeUi::Object => SocketType::Object,
        gpui_duckx::SocketTypeUi::Handle => SocketType::Handle,
        gpui_duckx::SocketTypeUi::Any => SocketType::Any,
    }
}

fn kind_accepts(kind: NodeKind, ty: SocketType) -> bool {
    if kind == NodeKind::Reroute {
        return true;
    }
    if kind == NodeKind::IfElse {
        return SocketType::ALL_USER_TYPES.contains(&ty);
    }
    if kind == NodeKind::Compare {
        return matches!(
            ty,
            SocketType::Number | SocketType::Vec2 | SocketType::Color | SocketType::Text
        );
    }
    if kind == NodeKind::ToText {
        return matches!(
            ty,
            SocketType::Number | SocketType::Bool | SocketType::Vec2 | SocketType::Color
        );
    }
    let node = NodePayload::new(kind);
    node_socket_defs(&node.params)
        .iter()
        .any(|def| def.dir == SocketDir::In && duckx_core::input_accepts(ty, def))
}

fn node_items_for_socket(ty: SocketType) -> Vec<DropdownItem> {
    let mut items = Vec::new();
    for cat in NodeCategory::ALL {
        let subcats = cat.subcategories();
        if subcats.is_empty() {
            let kinds: Vec<NodeKind> = NodeKind::in_category(cat)
                .filter(|kind| kind_accepts(*kind, ty))
                .collect();
            if kinds.is_empty() {
                continue;
            }
            items.push(DropdownItem::group(cat.label()));
            for kind in kinds {
                items.push(DropdownItem::from(
                    DropdownOption::new(kind.as_str(), kind.default_title())
                        .icon(kind.icon())
                        .description(kind.description()),
                ));
            }
        } else {
            for sub in subcats {
                let kinds: Vec<NodeKind> = NodeKind::in_subcategory(*sub)
                    .filter(|kind| kind_accepts(*kind, ty))
                    .collect();
                if kinds.is_empty() {
                    continue;
                }
                items.push(DropdownItem::group(format!(
                    "{} › {}",
                    cat.label(),
                    sub.label()
                )));
                for kind in kinds {
                    items.push(DropdownItem::from(
                        DropdownOption::new(kind.as_str(), kind.default_title())
                            .icon(kind.icon())
                            .description(kind.description()),
                    ));
                }
            }
        }
    }
    items
}

fn object_screen_corners(
    doc: &Document,
    viewport: Viewport,
    id: ObjectId,
) -> Option<[Point<Pixels>; 4]> {
    let obj = doc.object(id)?;
    let local = doc.object_payload(id)?.size();
    let transform = obj.transform();
    let zoom = viewport.zoom();
    let screen_w = (local.x * transform.scale.x).abs() * zoom;
    let screen_h = (local.y * transform.scale.y).abs() * zoom;
    let w = px(screen_w);
    let h = px(screen_h);
    let center = viewport.world_to_screen(Vec2::new(
        transform.translation.x + local.x * 0.5,
        transform.translation.y + local.y * 0.5,
    ));
    let origin = point(px(center.x - screen_w * 0.5), px(center.y - screen_h * 0.5));
    let local_corners =
        gpui_duckx::desktop::selection::box_corners(w, h, transform.rotation.to_degrees());
    Some(local_corners.map(|corner| point(origin.x + corner.x, origin.y + corner.y)))
}

pub(super) fn front_object_at(
    doc: &Document,
    viewport: Viewport,
    screen: Vec2,
) -> Option<ObjectId> {
    let mut hit = None;
    for id in doc.stack_order() {
        let Some(corners) = object_screen_corners(doc, viewport, id) else {
            continue;
        };
        if point_in_corners(screen, corners) {
            hit = Some(id);
        }
    }
    hit
}

/// Same winding test as canvas shape hit-testing, so the highlight is the click target.
fn point_in_corners(screen: Vec2, corners: [Point<Pixels>; 4]) -> bool {
    let x = screen.x;
    let y = screen.y;
    let mut sign = 0.0;
    for index in 0..4 {
        let a = corners[index];
        let b = corners[(index + 1) % 4];
        let cross = (b.x.as_f32() - a.x.as_f32()) * (y - a.y.as_f32())
            - (b.y.as_f32() - a.y.as_f32()) * (x - a.x.as_f32());
        if cross.abs() < 1e-3 {
            continue;
        }
        let next = cross.signum();
        if sign == 0.0 {
            sign = next;
        } else if next != sign {
            return false;
        }
    }
    sign != 0.0
        || corners.iter().any(|corner| {
            (corner.x.as_f32() - x).abs() < 1e-3 && (corner.y.as_f32() - y).abs() < 1e-3
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlugCursorMode {
    PullIdle,
    PullReady,
    Carrying,
    PutReady,
    PutBlocked,
}

/// Direction angle (radians, screen coords `+X` right / `+Y` down) of the moving tip of a wire.
/// Samples the Bézier curve near the moving tip rather than using `to - c2` (which is always horizontal).
fn plug_tangent_angle(from: Point<Pixels>, to: Point<Pixels>, moving_to: bool) -> f32 {
    let (tip, prev) = if moving_to {
        (to, wire_bezier_point(from, to, 0.85))
    } else {
        (from, wire_bezier_point(from, to, 0.15))
    };
    let dx = (tip.x - prev.x).as_f32();
    let dy = (tip.y - prev.y).as_f32();
    if dx.hypot(dy) >= 1e-3 {
        return dy.atan2(dx);
    }
    let (fx, fy) = if moving_to {
        ((to.x - from.x).as_f32(), (to.y - from.y).as_f32())
    } else {
        ((from.x - to.x).as_f32(), (from.y - to.y).as_f32())
    };
    if fx.hypot(fy) >= 1e-3 {
        fy.atan2(fx)
    } else {
        0.0
    }
}

/// Converts a screen-space direction angle into the rotation for Tabler's `plug*.svg` icons,
/// whose prongs point toward top-right (`-FRAC_PI_4` rad).
fn plug_svg_rotation(dir_rad: f32) -> f32 {
    dir_rad + FRAC_PI_4
}

/// Builds the scene-level periodic [`TimedTransformation`] for the floating Plug badge.
/// Keeps scale within `0.82..=1.0` and translation within `2.0px` so GPUI's starting-bounds clip
/// never cuts off the prongs.
fn plug_timed_transformation(
    mode: PlugCursorMode,
    base_svg_angle: f32,
    dir_rad: f32,
) -> TimedTransformation {
    match mode {
        PlugCursorMode::PullIdle => TimedTransformation::new(Duration::from_millis(1100))
            .from(Transformation::scale(size(0.86, 0.86)).with_rotation(radians(-0.08)))
            .to(Transformation::scale(size(0.86, 0.86)).with_rotation(radians(0.08)))
            .with_easing(Easing::EaseInOut)
            .alternate()
            .with_max_fps(30.0),
        PlugCursorMode::PullReady => TimedTransformation::new(Duration::from_millis(650))
            .from(Transformation::scale(size(0.84, 0.84)).with_rotation(radians(-0.06)))
            .to(Transformation::scale(size(1.0, 1.0)).with_rotation(radians(0.06)))
            .with_easing(Easing::EaseInOut)
            .alternate()
            .with_max_fps(60.0),
        PlugCursorMode::Carrying => TimedTransformation::new(Duration::from_millis(900))
            .from(
                Transformation::scale(size(0.88, 0.88))
                    .with_rotation(radians(base_svg_angle - 0.05)),
            )
            .to(
                Transformation::scale(size(0.88, 0.88))
                    .with_rotation(radians(base_svg_angle + 0.05)),
            )
            .with_easing(Easing::EaseInOut)
            .alternate()
            .with_max_fps(30.0),
        PlugCursorMode::PutReady => TimedTransformation::new(Duration::from_millis(900))
            .from(Transformation::scale(size(0.82, 0.82)).with_rotation(radians(base_svg_angle)))
            .to(
                Transformation::scale(size(1.0, 1.0))
                    .with_rotation(radians(base_svg_angle))
                    .with_translation(point(px(dir_rad.cos() * 2.0), px(dir_rad.sin() * 2.0))),
            )
            .with_easing(Easing::Heartbeat)
            .with_max_fps(60.0),
        PlugCursorMode::PutBlocked => TimedTransformation::new(Duration::from_millis(280))
            .from(
                Transformation::scale(size(0.88, 0.88))
                    .with_rotation(radians(base_svg_angle - 0.14)),
            )
            .to(
                Transformation::scale(size(0.88, 0.88))
                    .with_rotation(radians(base_svg_angle + 0.14)),
            )
            .with_easing(Easing::EaseInOut)
            .alternate()
            .with_max_fps(60.0),
    }
}

fn paint_hover_quad(
    bounds: Bounds<Pixels>,
    corners: [Point<Pixels>; 4],
    fill: Hsla,
    stroke: Hsla,
    width: Pixels,
    window: &mut Window,
) {
    let origin = bounds.origin;
    let pts = corners.map(|corner| point(origin.x + corner.x, origin.y + corner.y));
    let mut fill_path = PathBuilder::fill();
    fill_path.move_to(pts[0]);
    for pt in pts.iter().skip(1) {
        fill_path.line_to(*pt);
    }
    fill_path.close();
    if let Ok(path) = fill_path.build() {
        window.paint_path(path, fill);
    }
    let mut stroke_path = PathBuilder::stroke(width);
    stroke_path.move_to(pts[0]);
    for pt in pts.iter().skip(1) {
        stroke_path.line_to(*pt);
    }
    stroke_path.close();
    if let Ok(path) = stroke_path.build() {
        window.paint_path(path, stroke);
    }
}

const DRAG_WIRE_SAMPLE_STEPS: usize = 24;

fn point_to_segment_dist_sq(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let abx = bx - ax;
    let aby = by - ay;
    let len_sq = abx * abx + aby * aby;
    let t = if len_sq <= 1e-6 {
        0.0
    } else {
        (((px - ax) * abx + (py - ay) * aby) / len_sq).clamp(0.0, 1.0)
    };
    let proj_x = ax + t * abx;
    let proj_y = ay + t * aby;
    let dx = px - proj_x;
    let dy = py - proj_y;
    dx * dx + dy * dy
}

/// Closest wire whose sampled curve is within `tolerance` of `cursor`.
fn closest_wire_within_tolerance<Id: Copy>(
    wires: &[(Id, Point<Pixels>, Point<Pixels>)],
    cursor: Point<Pixels>,
    tolerance: Pixels,
) -> Option<Id> {
    let tol = tolerance.as_f32().max(0.0);
    let tol_sq = tol * tol;
    let cx = cursor.x.as_f32();
    let cy = cursor.y.as_f32();
    let mut best: Option<(Id, f32)> = None;
    for &(id, from, to) in wires {
        let mut dist_sq = f32::INFINITY;
        let mut prev = wire_bezier_point(from, to, 0.0);
        for step in 1..=DRAG_WIRE_SAMPLE_STEPS {
            let next = wire_bezier_point(from, to, step as f32 / DRAG_WIRE_SAMPLE_STEPS as f32);
            let segment_sq = point_to_segment_dist_sq(
                cx,
                cy,
                prev.x.as_f32(),
                prev.y.as_f32(),
                next.x.as_f32(),
                next.y.as_f32(),
            );
            if segment_sq < dist_sq {
                dist_sq = segment_sq;
            }
            prev = next;
        }
        if dist_sq <= tol_sq && best.is_none_or(|(_, best_sq)| dist_sq < best_sq) {
            best = Some((id, dist_sq));
        }
    }
    best.map(|(id, _)| id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_socket_lists_processors_and_skips_value() {
        assert!(kind_accepts(NodeKind::Invert, SocketType::Image));
        assert!(kind_accepts(NodeKind::ImageOutput, SocketType::Image));
        assert!(!kind_accepts(NodeKind::Value, SocketType::Image));
        assert!(kind_accepts(NodeKind::Math, SocketType::Number));
        assert!(kind_accepts(NodeKind::Invert, SocketType::Number));
        assert!(!kind_accepts(NodeKind::Value, SocketType::Number));
        let image_items = node_items_for_socket(SocketType::Image);
        assert!(image_items.iter().any(|item| matches!(
            item,
            DropdownItem::Option(opt) if opt.value.as_ref() == "invert"
        )));
        assert!(!image_items.iter().any(|item| matches!(
            item,
            DropdownItem::Option(opt) if opt.value.as_ref() == "value"
        )));
    }

    #[test]
    fn point_in_corners_covers_the_quad_and_rejects_outside() {
        let corners = [
            point(px(0.0), px(0.0)),
            point(px(10.0), px(0.0)),
            point(px(10.0), px(10.0)),
            point(px(0.0), px(10.0)),
        ];
        assert!(point_in_corners(Vec2::new(5.0, 5.0), corners));
        assert!(!point_in_corners(Vec2::new(12.0, 5.0), corners));
    }

    #[test]
    fn straight_wire_accepts_a_pointer_on_the_curve_and_rejects_one_thirty_px_away() {
        let wires = [(1u32, point(px(0.0), px(100.0)), point(px(400.0), px(100.0)))];
        let tolerance = px(8.0);
        assert_eq!(
            closest_wire_within_tolerance(&wires, point(px(200.0), px(100.0)), tolerance),
            Some(1)
        );
        // (200, 130) is 30px from the wire, outside the 8px hit tolerance.
        // That point sits inside the old grazing node bounds, which started at y=98 with height 60.
        // Those bounds used to splice because the wire crossed the node body.
        assert_eq!(
            closest_wire_within_tolerance(&wires, point(px(200.0), px(130.0)), tolerance),
            None
        );
    }

    #[test]
    fn nearer_wire_wins_when_two_curves_are_inside_the_hit_tolerance() {
        let wires = [
            (
                100u32,
                point(px(0.0), px(100.0)),
                point(px(400.0), px(100.0)),
            ),
            (
                106u32,
                point(px(0.0), px(106.0)),
                point(px(400.0), px(106.0)),
            ),
        ];
        assert_eq!(
            closest_wire_within_tolerance(&wires, point(px(200.0), px(106.0)), px(8.0)),
            Some(106)
        );
    }

    #[test]
    fn plug_tangent_angle_follows_wire_tip_and_handles_zero_length() {
        let horiz = plug_tangent_angle(point(px(0.0), px(0.0)), point(px(200.0), px(0.0)), true);
        assert!(horiz.abs() < 0.05, "horiz={horiz}");

        let down = plug_tangent_angle(point(px(0.0), px(0.0)), point(px(100.0), px(200.0)), true);
        assert!(down > 0.2, "down={down}");

        let up = plug_tangent_angle(point(px(0.0), px(200.0)), point(px(100.0), px(0.0)), true);
        assert!(up < -0.2, "up={up}");

        let from_tip =
            plug_tangent_angle(point(px(0.0), px(0.0)), point(px(200.0), px(0.0)), false);
        assert!(
            (from_tip.abs() - std::f32::consts::PI).abs() < 0.05,
            "from_tip={from_tip}"
        );

        let zero = plug_tangent_angle(point(px(10.0), px(10.0)), point(px(10.0), px(10.0)), true);
        assert_eq!(zero, 0.0);
    }

    #[test]
    fn plug_svg_rotation_offsets_tabler_diagonal_prongs() {
        assert!((plug_svg_rotation(0.0) - FRAC_PI_4).abs() < 1e-6);
        assert!(plug_svg_rotation(-FRAC_PI_4).abs() < 1e-6);
    }

    #[test]
    fn plug_timed_transformation_is_distinct_for_each_mode() {
        let modes = [
            PlugCursorMode::PullIdle,
            PlugCursorMode::PullReady,
            PlugCursorMode::Carrying,
            PlugCursorMode::PutReady,
            PlugCursorMode::PutBlocked,
        ];
        let transforms: Vec<_> = modes
            .iter()
            .map(|&mode| plug_timed_transformation(mode, FRAC_PI_4, 0.0))
            .collect();
        for i in 0..transforms.len() {
            for j in (i + 1)..transforms.len() {
                assert_ne!(
                    transforms[i], transforms[j],
                    "modes {:?} and {:?} must have distinct animations",
                    modes[i], modes[j]
                );
            }
        }
    }
}
