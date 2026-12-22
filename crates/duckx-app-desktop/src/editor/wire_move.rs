//! Press-drag a connected socket to land that wire on another socket.

use duckx_core::{
    Connection, ConnectionId, MoveConnection, MoveConnectionSource, ObjectId, SocketDef, SocketDir,
    SocketKey, SocketType, Vec2,
};
use gpui::{Context, Point, Window, point, px};

use super::nodes::{WireMovePicker, object_screen_bounds, object_sockets_ui};
use super::wire_place::front_object_at;
use super::{CLICK_PX, Drag, Editor};
use gpui_duckx::{SnackbarKind, SocketDirectionUi, socket_stack_bounds_with_width};

/// Live press on a socket chip. The wire stays connected until release.
pub(crate) struct WireSocketDrag {
    pub(crate) connection: ConnectionId,
    pub(crate) end: SocketDir,
    window_origin: Vec2,
    stage_origin: Vec2,
    stage_cursor: Vec2,
    pub(crate) active: bool,
}

impl WireSocketDrag {
    /// `at` is either a stage point (mouse event) or a window point (Windows drag poll).
    fn stage_at(&self, at: Vec2) -> Vec2 {
        let as_window = Vec2::new(
            self.stage_origin.x + (at.x - self.window_origin.x),
            self.stage_origin.y + (at.y - self.window_origin.y),
        );
        let d_stage = (at.x - self.stage_cursor.x).hypot(at.y - self.stage_cursor.y);
        let d_window = (as_window.x - self.stage_cursor.x).hypot(as_window.y - self.stage_cursor.y);
        if d_window < d_stage { as_window } else { at }
    }
}

/// Parameters for starting a wire drag from a socket chip.
pub(crate) struct SocketWireDragSpec {
    pub(crate) object_id: ObjectId,
    pub(crate) dir: SocketDir,
    pub(crate) key: SocketKey,
    pub(crate) window_pos: Point<gpui::Pixels>,
    pub(crate) stage: Vec2,
}

/// Rubber-band drawn while a wire endpoint is detached visually.
pub(crate) struct WireMoveBand {
    pub(crate) connection: ConnectionId,
    pub(crate) from: Point<gpui::Pixels>,
    pub(crate) to: Point<gpui::Pixels>,
    pub(crate) ty: SocketType,
}

impl Editor {
    pub(crate) fn active_wire_drag(&self) -> Option<&WireSocketDrag> {
        match &self.drag {
            Some(Drag::WireSocket(drag)) if drag.active => Some(drag),
            _ => None,
        }
    }

    pub(crate) fn begin_socket_wire_drag(
        &mut self,
        spec: SocketWireDragSpec,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let SocketWireDragSpec {
            object_id,
            dir,
            key,
            window_pos,
            stage,
        } = spec;
        let doc = self.session.document();
        let connections: Vec<ConnectionId> = match dir {
            SocketDir::In => doc
                .connections_to(object_id)
                .into_iter()
                .filter(|(_, conn)| conn.to_socket == key)
                .map(|(id, _)| id)
                .collect(),
            SocketDir::Out => doc
                .connections_from(object_id)
                .into_iter()
                .filter(|(_, conn)| conn.from_socket == key)
                .map(|(id, _)| id)
                .collect(),
        };
        if connections.len() != 1 {
            if dir == SocketDir::Out {
                self.start_carrying_wire(object_id, key, stage, cx);
            }
            return;
        }
        let Some(connection) = connections.first().copied() else {
            return;
        };
        self.nodes.flow.cancel();
        self.nodes.place_picker = None;
        self.nodes.output_popover = None;
        self.nodes.wire_cut = None;
        self.nodes.hovered_wire = None;
        self.nodes.wire_move_picker = None;
        self.nodes.hover_target = None;
        self.drag = Some(Drag::WireSocket(WireSocketDrag {
            connection,
            end: dir,
            window_origin: Vec2::new(window_pos.x.as_f32(), window_pos.y.as_f32()),
            stage_origin: stage,
            stage_cursor: stage,
            active: false,
        }));
        self.ensure_drag_poll(window, cx);
        cx.notify();
    }

    pub(crate) fn update_wire_socket_drag(&mut self, at: Vec2, cx: &mut Context<Self>) {
        let Some(Drag::WireSocket(mut drag)) = self.drag.take() else {
            return;
        };
        let stage = drag.stage_at(at);
        drag.stage_cursor = stage;
        if (stage.x - drag.stage_origin.x).hypot(stage.y - drag.stage_origin.y) >= CLICK_PX {
            drag.active = true;
        }
        let active = drag.active;
        self.drag = Some(Drag::WireSocket(drag));
        if active {
            self.update_socket_hover(stage, cx);
        }
    }

    pub(crate) fn finish_wire_socket_drag(
        &mut self,
        mut drag: WireSocketDrag,
        at: Vec2,
        cx: &mut Context<Self>,
    ) {
        let stage = drag.stage_at(at);
        drag.stage_cursor = stage;
        self.nodes.hover_target = None;
        if !drag.active {
            if drag.end == SocketDir::Out
                && let Some(conn) = self.session.document().connection(drag.connection)
            {
                self.start_carrying_wire(conn.from_object, conn.from_socket, drag.stage_origin, cx);
            } else {
                cx.notify();
            }
            return;
        }
        let Some(conn) = self.session.document().connection(drag.connection) else {
            cx.notify();
            return;
        };
        let object = self.drop_target_at(stage);
        let Some(object) = object else {
            cx.notify();
            return;
        };
        let has_side = self
            .session
            .document()
            .object_sockets(object)
            .iter()
            .any(|def| def.dir == drag.end);
        if !has_side {
            let message = match drag.end {
                SocketDir::In => "This object has no input sockets.",
                SocketDir::Out => "This object has no output sockets.",
            };
            self.show_toast(SnackbarKind::Warning, message, cx);
            return;
        }
        let allowed = self.retarget_sockets(&conn, drag.end, object);
        if allowed.is_empty() {
            self.show_toast(
                SnackbarKind::Warning,
                "Incompatible socket type or cycle.",
                cx,
            );
            return;
        }
        if self.session.document().is_reroute(object) && allowed.len() == 1 {
            self.commit_wire_move(drag.connection, drag.end, object, allowed[0].key, cx);
            return;
        }
        self.nodes.wire_move_picker = Some(WireMovePicker {
            connection: drag.connection,
            end: drag.end,
            target: object,
            cursor: point(px(stage.x), px(stage.y)),
        });
        cx.notify();
    }

    pub(crate) fn commit_wire_move(
        &mut self,
        connection: ConnectionId,
        end: SocketDir,
        object: ObjectId,
        key: SocketKey,
        cx: &mut Context<Self>,
    ) {
        self.nodes.wire_move_picker = None;
        self.nodes.hover_target = None;
        let done = match end {
            SocketDir::In => self
                .session
                .exec(MoveConnection {
                    connection,
                    to_object: object,
                    to_socket: key,
                })
                .is_done(),
            SocketDir::Out => self
                .session
                .exec(MoveConnectionSource {
                    connection,
                    from_object: object,
                    from_socket: key,
                })
                .is_done(),
        };
        if !done {
            self.show_toast(
                SnackbarKind::Warning,
                "Incompatible socket type or cycle.",
                cx,
            );
        }
        cx.notify();
    }

    pub(crate) fn wire_move_band(&self) -> Option<WireMoveBand> {
        let (connection, end, cursor) = if let Some(drag) = self.active_wire_drag() {
            (drag.connection, drag.end, drag.stage_cursor)
        } else if let Some(picker) = &self.nodes.wire_move_picker {
            (
                picker.connection,
                picker.end,
                Vec2::new(picker.cursor.x.as_f32(), picker.cursor.y.as_f32()),
            )
        } else {
            return None;
        };
        let conn = self.session.document().connection(connection)?;
        let (from_pt, to_pt) = self.wire_endpoints_screen(conn)?;
        let cursor_pt = point(px(cursor.x), px(cursor.y));
        let (from, to) = match end {
            SocketDir::In => (from_pt, cursor_pt),
            SocketDir::Out => (cursor_pt, to_pt),
        };
        Some(WireMoveBand {
            connection,
            from,
            to,
            ty: partner_type(self.session.document(), conn, end)?,
        })
    }

    pub(crate) fn retarget_sockets(
        &self,
        conn: &Connection,
        end: SocketDir,
        target: ObjectId,
    ) -> Vec<SocketDef> {
        let doc = self.session.document();
        match end {
            SocketDir::In => doc.compatible_inputs(conn.from_object, conn.from_socket, target),
            SocketDir::Out => doc.compatible_outputs(conn.to_object, conn.to_socket, target),
        }
    }

    /// Object under the pointer: a socket stack wins over the node body, but the
    /// slot itself is not a connection target. The picker chooses the socket.
    fn drop_target_at(&self, stage: Vec2) -> Option<ObjectId> {
        let doc = self.session.document();
        let viewport = self.session.context().viewport();
        let stack_width = (self.themes.theme.node.socket_stack.width * viewport.zoom()).max(3.0);
        let mut stack_hit = None;
        for id in doc.stack_order() {
            let Some(bounds) = object_screen_bounds(doc, viewport, id) else {
                continue;
            };
            let sockets = object_sockets_ui(doc, id);
            for side in [SocketDirectionUi::Input, SocketDirectionUi::Output] {
                let count = sockets
                    .iter()
                    .filter(|sock| sock.dir == side && sock.connected)
                    .count();
                let Some(stack) = socket_stack_bounds_with_width(bounds, side, count, stack_width)
                else {
                    continue;
                };
                let inside = stage.x >= stack.left().as_f32() - 6.0
                    && stage.x <= stack.right().as_f32() + 6.0
                    && stage.y >= stack.top().as_f32() - 6.0
                    && stage.y <= stack.bottom().as_f32() + 6.0;
                if inside {
                    stack_hit = Some(id);
                }
            }
        }
        stack_hit.or_else(|| front_object_at(doc, viewport, stage))
    }
}

fn partner_type(
    doc: &duckx_core::Document,
    conn: Connection,
    end: SocketDir,
) -> Option<SocketType> {
    match end {
        SocketDir::In => doc
            .get_socket(conn.from_object, conn.from_socket, SocketDir::Out)
            .map(|def| def.ty),
        SocketDir::Out => doc
            .get_socket(conn.to_object, conn.to_socket, SocketDir::In)
            .map(|def| def.ty),
    }
}
