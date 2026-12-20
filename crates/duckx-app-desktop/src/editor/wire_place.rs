//! Pull Socket hover and the carried-wire "search, place, pick a socket, then connect" combobox.

use duckx_core::{
    ConnectionId, Document, NodeCategory, NodeKind, NodePayload, ObjectId, OpResult, Payload,
    PlaceNodeOnWire, SocketDir, SocketKey, SocketType, ToolKind, Transform2D, Vec2, Viewport,
    node_socket_defs,
};
use gpui::{
    AnyElement, Bounds, Context, Edges, Hsla, InteractiveElement, IntoElement, MouseButton,
    ParentElement, PathBuilder, Pixels, Point, SharedString, Size, Styled, Window, canvas, div,
    point, px, size,
};
use gpui_duckx::{
    Combobox, Density, DropdownItem, DropdownOption, Theme, WIRE_HIT_TOLERANCE_PX,
    canvas_safe_insets, socket_picker_at_cursor, to_hsla, wire_bezier_point,
};

use super::Editor;
use super::nodes::{NodeToolMode, WirePlacePicker};

const PLACE_MENU_W: f32 = 280.0;
const PLACE_MENU_H: f32 = 360.0;

impl Editor {
    pub(crate) fn reconcile_wire_hover(&mut self) {
        if !self.nodes.flow.is_carrying() {
            self.nodes.place_picker = None;
        }
        if !self.socket_hover_armed() {
            self.nodes.hover_target = None;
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
            if self.nodes.hover_target.take().is_some() {
                cx.notify();
            }
            return;
        }
        let doc = self.session.document();
        let viewport = self.session.context().viewport();
        let hit = front_object_at(doc, viewport, screen);
        let next = hit.filter(|id| self.socket_hover_candidate(*id));
        if next != self.nodes.hover_target {
            self.nodes.hover_target = next;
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
        if !self.session.modal_translate_moved() {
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
        let Some(cursor) = self.last_cursor_screen else {
            return None;
        };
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
    }
}

fn kind_accepts(kind: NodeKind, ty: SocketType) -> bool {
    let node = NodePayload::new(kind);
    node_socket_defs(&node.params)
        .iter()
        .any(|def| def.dir == SocketDir::In && duckx_core::input_accepts(ty, def))
}

fn node_items_for_socket(ty: SocketType) -> Vec<DropdownItem> {
    let mut items = Vec::new();
    for cat in NodeCategory::ALL {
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
}
