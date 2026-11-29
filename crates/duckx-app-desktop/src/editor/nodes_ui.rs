//! Node UI rendering inside `CanvasWorkspace`:
//! - Fixed top-docked Node `ObjectBar` (`Pull Socket` + category dropdowns)
//! - Shared Pull Socket icon button for any object's `ObjectBar`
//! - Wire rendering + hover/slash-cut highlight + non-node `NodeSocketOverlay`s + interactive `NodeCard`s
//! - Compact minimal icon controls and anchored popovers for Output Image
//! - `SocketPicker` popovers for click-pick-click wiring (`PickingOutput` -> `CarryingWire` -> `PickingInput`)

use std::cell::Cell;
use std::rc::Rc;

use duckx_core::{
    BlankBackground, BlankUnit, BlendMode, ChannelMode, FilterMode, LogicOp, MathOp, NodeCategory,
    NodeKind, NodeParams, NodePayload, ObjectId, Payload, PreviewResolution, ResizeFilter,
    ResizeFit, SocketDir, SocketKey, ToolKind, Vec2, VectorXyMode,
};
use gpui::{
    AnyElement, Bounds, Context, CursorStyle, DispatchPhase, ElementId, ImageSource,
    InteractiveElement, IntoElement, MouseButton, MouseMoveEvent, ParentElement, Pixels, Point,
    SharedString, Size, Styled, StyledImage, canvas, div, img, point, px, size,
};
use gpui_duckx::{
    Button, CanvasGesture, Color, Density, DropdownOption, Elevation, Frame, Icon, NodeCard,
    NodeConnectFlow, NodeField, NodeFileFilter, NodeFlowState, NodeSocketOverlay, NodeStatusKind,
    NodeWireCut, NumberInput, ObjectBar, ObjectBarItem, PopoverPlacement, SegmentedOption,
    SocketDirectionUi, SocketPicker, SocketTypeUi, SurfaceKind, Switch, Text as UiText, Theme,
    WireCutOverlay, WirePreview, canvas_safe_insets, socket_picker_at_cursor, socket_picker_height,
    socket_picker_position, wire_bezier_point,
};

use super::Editor;
use super::nodes::{
    NodeToolMode, OutputPopoverKind, SinkEvalUiState, driven_sources_ui, effective_scalar_input,
    object_screen_bounds, object_sockets_ui, resolve_auto_save_path, socket_type_to_ui,
};
use gpui_duckx::desktop::node_card::NodeFrameResize;

use crate::project::object_key;

fn wire_insert_marker(
    from: Point<Pixels>,
    to: Point<Pixels>,
    theme: &Theme,
    density: Density,
) -> AnyElement {
    let mid = wire_bezier_point(from, to, 0.5);
    let icon_xs = theme.control_sizes(density).icon_xs;
    let half = icon_xs * 0.5;
    div()
        .absolute()
        .left(mid.x - px(half))
        .top(mid.y - px(half))
        .child(
            Icon::new("plus")
                .size(px(icon_xs))
                .color(theme.accent)
                .theme(theme.clone())
                .density(density),
        )
        .into_any_element()
}

fn to_stage_vec2(
    global_pos: Point<Pixels>,
    stage_bounds: &Rc<Cell<Option<Bounds<Pixels>>>>,
) -> Vec2 {
    match stage_bounds.get() {
        Some(b) => Vec2::new(
            (global_pos.x - b.origin.x).as_f32(),
            (global_pos.y - b.origin.y).as_f32(),
        ),
        None => Vec2::new(global_pos.x.as_f32(), global_pos.y.as_f32()),
    }
}

fn socket_menu_origin(
    cursor: Point<Pixels>,
    row_count: usize,
    picker_w: Pixels,
    stage_size: Size<Pixels>,
    theme: &Theme,
    density: Density,
    docked_bar: bool,
    assets_open: bool,
) -> Point<Pixels> {
    let insets = canvas_safe_insets(theme, density, docked_bar, assets_open, !assets_open, true);
    let safe = Bounds::new(
        point(insets.left, insets.top),
        size(
            (stage_size.width - insets.left - insets.right).max(px(0.0)),
            (stage_size.height - insets.top - insets.bottom).max(px(0.0)),
        ),
    );
    socket_picker_at_cursor(
        cursor,
        size(picker_w, socket_picker_height(row_count, theme, density)),
        safe,
    )
}

fn node_key(id: ObjectId) -> String {
    object_key(id.index(), id.generation())
}

/// Back-to-front paint order for node cards.
///
/// Unselected cards keep their incoming order. Selected cards move to the end
/// and keep their relative order, so a selected node always paints above the
/// others.
fn node_card_paint_order<T>(
    items: impl IntoIterator<Item = (ObjectId, T)>,
    selected: impl Fn(ObjectId) -> bool,
) -> Vec<(ObjectId, T)> {
    let mut back = Vec::new();
    let mut front = Vec::new();
    for (id, item) in items {
        if selected(id) {
            front.push((id, item));
        } else {
            back.push((id, item));
        }
    }
    back.extend(front);
    back
}

/// Operator buttons on the Math node. Tabler outline icons, icon-only.
fn math_op_segment(op: MathOp) -> SegmentedOption {
    let (icon, tip) = match op {
        MathOp::Add => ("plus", "Add"),
        MathOp::Sub => ("minus", "Subtract"),
        MathOp::Mul => ("x", "Multiply"),
        MathOp::Div => ("divide", "Divide"),
    };
    SegmentedOption::icon_only(icon).tooltip(tip)
}

fn blank_params(
    width: f32,
    height: f32,
    unit: BlankUnit,
    ppi: f32,
    background: BlankBackground,
    r: f32,
    g: f32,
    b: f32,
) -> NodeParams {
    NodeParams::Blank {
        width,
        height,
        unit,
        ppi,
        background,
        r,
        g,
        b,
    }
}

/// Stores a length typed in the resolved unit back into the authored unit.
///
/// Uses the same pixel count the card displayed, so a wired resolution does not
/// change the stored length on the way back.
fn blank_length_to_stored(
    typed: f32,
    shown: BlankUnit,
    stored: BlankUnit,
    shown_ppi: f32,
    stored_ppi: f32,
) -> f32 {
    if shown == stored {
        typed
    } else {
        let pixels = shown.pixel_edge(typed, shown_ppi) as f32;
        stored.from_pixels(pixels, stored_ppi)
    }
}

fn resize_image_params(
    filter: ResizeFilter,
    fit: ResizeFit,
    width: u32,
    height: u32,
    scale: f32,
    long_edge: u32,
    lock_ratio: bool,
) -> NodeParams {
    NodeParams::ResizeImage {
        filter,
        fit,
        width,
        height,
        scale,
        long_edge,
        lock_ratio,
    }
}

fn enum_dropdown_options<'a, T: Copy + 'a>(
    items: impl IntoIterator<Item = &'a T>,
    as_str: impl Fn(T) -> &'static str,
    label: impl Fn(T) -> &'static str,
) -> Vec<DropdownOption> {
    items
        .into_iter()
        .map(|&item| DropdownOption::new(as_str(item), label(item)))
        .collect()
}

fn scalar_display(val: Option<duckx_core::ScalarValue>) -> String {
    match val {
        Some(duckx_core::ScalarValue::Number(n)) => format!("{n:.2}"),
        Some(duckx_core::ScalarValue::Bool(b)) => b.to_string(),
        Some(duckx_core::ScalarValue::Text(s)) => s,
        Some(duckx_core::ScalarValue::Vec2(x, y)) => format!("{x:.2}, {y:.2}"),
        None => "—".to_string(),
    }
}

impl Editor {
    /// Icon button that opens this object's output socket picker.
    ///
    /// Any object `ObjectBar` can include it. Returns `None` when the object
    /// exposes no output sockets. Clicking again while that picker is open closes it.
    pub(crate) fn pull_socket_button(
        &self,
        id: ObjectId,
        cx: &mut Context<Self>,
    ) -> Option<ObjectBarItem> {
        let has_outputs = self
            .session
            .document()
            .object_sockets(id)
            .iter()
            .any(|def| def.dir == SocketDir::Out);
        if !has_outputs {
            return None;
        }
        let open = matches!(
            self.nodes.flow,
            NodeConnectFlow::PickingOutput { source } if source == id
        );
        let view = cx.entity();
        Some(
            ObjectBarItem::icon_button("object-pull-socket", "plug")
                .selected(open)
                .tooltip("Pull Socket")
                .tooltip_description("Choose an output socket to pull a wire")
                .on_click(move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.toggle_object_pull_socket(id, cx);
                    });
                })
                .into(),
        )
    }

    /// Opens or closes the output picker for the object behind a Pull Socket button.
    pub(crate) fn toggle_object_pull_socket(&mut self, id: ObjectId, cx: &mut Context<Self>) {
        if matches!(
            self.nodes.flow,
            NodeConnectFlow::PickingOutput { source } if source == id
        ) {
            self.nodes.flow.cancel();
            self.nodes.picker_cursor = None;
            cx.notify();
            return;
        }
        self.open_output_picker(id, None, cx);
    }

    /// Fixed top-docked `ObjectBar` when the Node tool (`O`) is active.
    pub(crate) fn node_tool_bar(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<ObjectBar> {
        if self.session.context().tool() != ToolKind::Node {
            return None;
        }
        let view = cx.entity();
        let get_socket_active = self.nodes.tool_mode == NodeToolMode::GetSocket;
        let active_place_kind = match self.nodes.tool_mode {
            NodeToolMode::Place(kind) => Some(kind),
            _ => None,
        };

        let mut bar = ObjectBar::empty()
            .id("canvas-node-tool-bar")
            .theme(theme.clone())
            .density(density)
            .section([ObjectBarItem::button("node-get-socket", "Pull Socket")
                .icon("plug")
                .selected(get_socket_active)
                .tooltip("Pull Socket — Click a canvas object to pull an output wire")
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.nodes.open_category = None;
                            this.nodes.tool_mode =
                                if this.nodes.tool_mode == NodeToolMode::GetSocket {
                                    NodeToolMode::Idle
                                } else {
                                    NodeToolMode::GetSocket
                                };
                            this.nodes.flow = NodeConnectFlow::Idle;
                            cx.notify();
                        });
                    }
                })]);

        let category_items: Vec<ObjectBarItem> = NodeCategory::ALL
            .into_iter()
            .map(|cat| {
                let is_open = self.nodes.open_category == Some(cat);
                let has_active_kind = active_place_kind.is_some_and(|k| k.category() == cat);
                let view_click = view.clone();
                let view_close = view.clone();
                let view_content = view.clone();
                ObjectBarItem::popover_button(format!("node-cat-{}", cat.as_str()), cat.label())
                    .icon(cat.icon())
                    .selected(is_open || has_active_kind)
                    .open(is_open)
                    .placement(PopoverPlacement::BottomLeft)
                    .frame(Frame::medium())
                    .col()
                    .min_width(px(210.0))
                    .tooltip(format!("Browse {} nodes", cat.label()))
                    .on_click(move |_, cx| {
                        view_click.update(cx, |this, cx| {
                            this.nodes.open_category = if this.nodes.open_category == Some(cat) {
                                None
                            } else {
                                Some(cat)
                            };
                            this.nodes.flow = NodeConnectFlow::Idle;
                            this.nodes.output_popover = None;
                            cx.notify();
                        });
                    })
                    .on_close(move |_, cx| {
                        view_close.update(cx, |this, cx| {
                            if this.nodes.open_category == Some(cat) {
                                this.nodes.open_category = None;
                                cx.notify();
                            }
                        });
                    })
                    .content(move |pop_theme, pop_density| {
                        let mut list = div().w_full().flex().flex_col().gap(px(2.0));
                        for kind in NodeKind::in_category(cat) {
                            let trailing = if kind.is_placeholder() { "Soon" } else { "" };
                            let v = view_content.clone();
                            let row = Button::list_row(kind.default_title(), trailing)
                                .id(ElementId::Name(SharedString::from(format!(
                                    "node-pick-{}",
                                    kind.as_str()
                                ))))
                                .icon(kind.icon())
                                .small()
                                .ghost()
                                .selected(active_place_kind == Some(kind))
                                .tooltip(kind.description())
                                .on_click(move |_, cx| {
                                    v.update(cx, |this, cx| {
                                        this.nodes.tool_mode = NodeToolMode::Place(kind);
                                        this.nodes.open_category = None;
                                        this.nodes.flow = NodeConnectFlow::Idle;
                                        cx.notify();
                                    });
                                })
                                .theme(pop_theme.clone())
                                .density(pop_density);
                            list = list.child(row);
                        }
                        list.into_any_element()
                    })
                    .into()
            })
            .collect();

        bar = bar.section(category_items);

        if let Some(kind) = active_place_kind {
            let cancel_view = view.clone();
            let badge: ObjectBarItem =
                ObjectBarItem::badge(format!("Place: {}", kind.default_title()))
                    .icon(kind.icon())
                    .into();
            let cancel_btn: ObjectBarItem = ObjectBarItem::icon_button("node-place-cancel", "x")
                .tooltip("Cancel placement (Esc)")
                .on_click(move |_, cx| {
                    cancel_view.update(cx, |this, cx| {
                        this.nodes.tool_mode = NodeToolMode::Idle;
                        cx.notify();
                    });
                })
                .into();
            bar = bar.section([badge, cancel_btn]);
        }

        Some(bar)
    }

    /// Stage-local layer rendering wires, non-node object socket rails/chips,
    /// `NodeCard` widgets, active connection wires, `SocketPicker`, cut slash, and Output popovers.
    pub(crate) fn node_graph_stage_layer(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let doc = self.session.document();
        let viewport = self.session.context().viewport();
        let zoom = viewport.zoom();
        let view = cx.entity();

        let has_connections = doc.connection_count() > 0;
        let has_nodes = doc
            .iter_objects()
            .any(|(id, _)| matches!(doc.object_payload(id), Some(Payload::Node(_))));
        let get_socket_mode = self.session.context().tool() == ToolKind::Node
            && self.nodes.tool_mode == NodeToolMode::GetSocket;

        if !has_connections
            && !has_nodes
            && self.nodes.flow.is_idle()
            && self.nodes.wire_cut.is_none()
            && self.nodes.output_popover.is_none()
            && !get_socket_mode
        {
            return None;
        }

        let is_carrying = self.nodes.flow.is_carrying();
        let is_cutting = self.nodes.wire_cut.is_some();
        let is_hover_wire =
            self.nodes.flow.is_idle() && !is_cutting && self.nodes.hovered_wire.is_some();
        let is_placing = self.nodes.output_place.is_some();
        let place_open = self.nodes.place_picker.is_some();
        let hover_armed = self.socket_hover_armed();

        let stage_bounds_cell: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
        let tracker_bounds_cell = stage_bounds_cell.clone();
        let tracker_entity = view.clone();
        let stage_tracker = canvas(
            |bounds, _, _| bounds,
            move |bounds, _, window, _| {
                tracker_bounds_cell.set(Some(bounds));
                if !place_open && (is_carrying || is_cutting || is_hover_wire || is_placing) {
                    window.set_window_cursor_style(CursorStyle::Crosshair);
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
                            let Some(place) = &this.nodes.output_place else {
                                move_active.set(false);
                                return;
                            };
                            if place.pending_screen.is_some()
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
            },
        )
        .absolute()
        .inset_0();

        let mut layer = div().absolute().inset_0().child(stage_tracker);

        // 1. Committed Bezier wires (painted behind cards; red on hover or slash intersection).
        let moving_wire = self.wire_move_band();
        for (cid, conn) in doc.iter_connections() {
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
            let is_cut_hit = self
                .nodes
                .wire_cut
                .as_ref()
                .is_some_and(|cut| cut.hits_wire(from_pt, to_pt));
            let is_hover_hit =
                self.nodes.flow.is_idle() && !is_cutting && self.nodes.hovered_wire == Some(cid);
            let insert_hit = is_hover_hit && self.place_wire_would_connect(cid);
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
                layer = layer.child(wire_insert_marker(from_pt, to_pt, theme, density));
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
                    let from_pt = gpui_duckx::socket_wire_anchor_by_key_with_width(
                        from_bounds,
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
                    let from_pt = gpui_duckx::socket_wire_anchor_by_key_with_width(
                        from_bounds,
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

        // 3. Connected socket chips on non-node canvas objects (e.g. source-only Image objects).
        for (obj_id, _) in doc.iter_objects() {
            let Some(payload) = doc.object_payload(obj_id) else {
                continue;
            };
            if matches!(payload, Payload::Node(_)) {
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
                                && let Some(sk) = SocketKey::parse(key.as_ref())
                            {
                                this.start_carrying_wire(obj_id, sk, p, cx);
                            }
                            return;
                        }
                        let Some(sk) = SocketKey::parse(key.as_ref()) else {
                            return;
                        };
                        let socket_dir = match dir {
                            SocketDirectionUi::Input => SocketDir::In,
                            SocketDirectionUi::Output => SocketDir::Out,
                        };
                        this.begin_socket_wire_drag(obj_id, socket_dir, sk, pos, p, window, cx);
                    });
                }
            })
            .on_socket_click({
                let view = view.clone();
                move |dir, key, _, cx| {
                    if dir == SocketDirectionUi::Input
                        && let Some(sk) = SocketKey::parse(key.as_ref())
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
                        if this.cancel_output_image_place() {
                            cx.notify();
                            return;
                        }
                        if let Some(sk) = SocketKey::parse(key.as_ref()) {
                            let d = match dir {
                                SocketDirectionUi::Input => SocketDir::In,
                                SocketDirectionUi::Output => SocketDir::Out,
                            };
                            this.disconnect_socket_wires(obj_id, d, sk, cx);
                        }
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
                    Some(Payload::Node(node)) => Some((obj_id, node)),
                    _ => None,
                }),
            |id| selection.contains(id),
        );
        for (obj_id, node) in node_cards {
            let Some(bounds) = object_screen_bounds(doc, viewport, obj_id) else {
                continue;
            };
            let Some(card) = self.build_node_card(
                obj_id,
                &node,
                &stage_bounds_cell,
                selection.contains(obj_id),
                zoom,
                theme,
                density,
                cx,
            ) else {
                continue;
            };
            layer = layer.child(
                div()
                    .absolute()
                    .left(bounds.origin.x)
                    .top(bounds.origin.y)
                    .child(card),
            );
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
        let docked_bar = self.session.context().tool() == ToolKind::Node;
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
                    let origin = self.nodes.picker_cursor.map_or_else(
                        || socket_picker_position(obj_b, stage_size, picker_w, px(228.0), px(56.0)),
                        |cursor| {
                            socket_menu_origin(
                                cursor,
                                out_sockets.len(),
                                picker_w,
                                stage_size,
                                theme,
                                density,
                                docked_bar,
                                assets_open,
                            )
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
                            let Some(sk) = SocketKey::parse(key.as_ref()) else {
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
                        div()
                            .id("canvas-get-socket-popup")
                            .absolute()
                            .left(origin.x)
                            .top(origin.y)
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                            .child(picker),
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
                    let origin = self.nodes.picker_cursor.map_or_else(
                        || socket_picker_position(obj_b, stage_size, picker_w, px(228.0), px(56.0)),
                        |cursor| {
                            socket_menu_origin(
                                cursor,
                                in_sockets.len(),
                                picker_w,
                                stage_size,
                                theme,
                                density,
                                docked_bar,
                                assets_open,
                            )
                        },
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
                            let Some(sk) = SocketKey::parse(key.as_ref()) else {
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
                        div()
                            .id("canvas-set-socket-popup")
                            .absolute()
                            .left(origin.x)
                            .top(origin.y)
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                            .child(picker),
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
                    let origin = socket_menu_origin(
                        cursor,
                        sockets.len(),
                        picker_w,
                        stage_size,
                        theme,
                        density,
                        docked_bar,
                        assets_open,
                    );
                    let menu = SocketPicker::new(
                        SharedString::from(format!("wire-move-picker-{}", node_key(target))),
                        sockets,
                    )
                    .width(picker_w)
                    .highlight_compatible(true)
                    .on_pick({
                        let view = view.clone();
                        move |key, _, cx| {
                            let Some(sk) = SocketKey::parse(key.as_ref()) else {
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
                        div()
                            .id("canvas-wire-move-popup")
                            .absolute()
                            .left(origin.x)
                            .top(origin.y)
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                            .child(menu),
                    );
                }
            }
        }

        if let Some(menu) =
            self.wire_place_combobox(theme, density, stage_size, docked_bar, assets_open, cx)
        {
            layer = layer.child(menu);
        }

        // 6. Red dashed wire-cutting slash line + `x` indicator.
        if let Some((cut_start, cut_end)) = self
            .nodes
            .wire_cut
            .as_ref()
            .and_then(NodeWireCut::preview_segment)
        {
            layer = layer.child(
                WireCutOverlay::new(cut_start, cut_end)
                    .theme(theme.clone())
                    .density(density),
            );
        }

        // 7. Anchored Output Image popovers (Auto delay ms / Preview resolution).
        if let Some((sink_id, pop_kind)) = self.nodes.output_popover
            && let Some(Payload::Node(node)) = doc.object_payload(sink_id)
            && let NodeParams::ImageOutput(ref settings) = node.params
            && let Some(bounds) = object_screen_bounds(doc, viewport, sink_id)
        {
            let popover =
                self.build_output_popover(sink_id, pop_kind, settings, theme, density, cx);
            layer = layer.child(
                div()
                    .absolute()
                    .left(bounds.origin.x)
                    .top(bounds.origin.y + bounds.size.height + px(6.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .child(popover),
            );
        }

        Some(layer.into_any_element())
    }

    #[allow(clippy::too_many_arguments)]
    fn build_node_card(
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
            node.kind().default_title().to_string()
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
            .driven_sources(driven_sources)
            .on_measure(move |measured, cx| {
                let z = zoom.max(0.05);
                let world_h = (measured.height.as_f32() / z).clamp(40.0, 2000.0);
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
            })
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
                    let local = match sb.get() {
                        Some(bounds) => point(pos.x - bounds.origin.x, pos.y - bounds.origin.y),
                        None => pos,
                    };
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
                                && let Some(sk) = SocketKey::parse(key.as_ref())
                            {
                                this.start_carrying_wire(obj_id, sk, p, cx);
                            }
                            return;
                        }
                        let Some(sk) = SocketKey::parse(key.as_ref()) else {
                            return;
                        };
                        let socket_dir = match dir {
                            SocketDirectionUi::Input => SocketDir::In,
                            SocketDirectionUi::Output => SocketDir::Out,
                        };
                        this.begin_socket_wire_drag(obj_id, socket_dir, sk, pos, p, window, cx);
                    });
                }
            })
            .on_socket_click({
                let view = view.clone();
                move |dir, key, _, cx| {
                    let Some(sk) = SocketKey::parse(key.as_ref()) else {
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
                    let Some(sk) = SocketKey::parse(key.as_ref()) else {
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
        if node.height_locked {
            card = card.height(px(node.height));
        }

        match &node.params {
            NodeParams::Value { value } => {
                let val = *value;
                card = card.child(
                    NodeField::float(SocketKey::VALUE.as_str(), val, -10000.0..=10000.0)
                        .label("Value")
                        .step(1.0)
                        .precision(2)
                        .on_change({
                            let view = view.clone();
                            move |next, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Value { value: next },
                                        true,
                                        cx,
                                    );
                                });
                            }
                        }),
                );
            }
            NodeParams::Math { op, a, b } => {
                let op = *op;
                let a = *a;
                let b = *b;
                let result = effective_scalar_input(doc, obj_id, SocketKey::A, a);
                let rhs = effective_scalar_input(doc, obj_id, SocketKey::B, b);
                let evaluated = op.eval(result, rhs);
                let selected_idx = MathOp::ALL.iter().position(|x| *x == op).unwrap_or(0);
                card = card
                    .child(
                        NodeField::segmented(
                            "op",
                            MathOp::ALL.iter().copied().map(math_op_segment).collect(),
                            selected_idx,
                        )
                        .label("Op")
                        .show_label(false)
                        .on_select({
                            let view = view.clone();
                            move |idx, _, cx| {
                                if let Some(&next_op) = MathOp::ALL.get(idx) {
                                    view.update(cx, |this, cx| {
                                        this.set_node_math_op(obj_id, next_op, cx);
                                    });
                                }
                            }
                        }),
                    )
                    .child(
                        NodeField::float(SocketKey::A.as_str(), result, -10000.0..=10000.0)
                            .label("A")
                            .step(0.5)
                            .precision(2)
                            .on_change({
                                let view = view.clone();
                                move |next, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.set_node_params(
                                            obj_id,
                                            NodeParams::Math { op, a: next, b },
                                            true,
                                            cx,
                                        );
                                    });
                                }
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::B.as_str(), rhs, -10000.0..=10000.0)
                            .label("B")
                            .step(0.5)
                            .precision(2)
                            .on_change({
                                let view = view.clone();
                                move |next, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.set_node_params(
                                            obj_id,
                                            NodeParams::Math { op, a, b: next },
                                            true,
                                            cx,
                                        );
                                    });
                                }
                            }),
                    )
                    .child(
                        NodeField::display("result", format!("{evaluated:.2}"))
                            .label("Out")
                            .socket_type(gpui_duckx::SocketTypeUi::Number),
                    );
            }
            NodeParams::Invert { amount } => {
                let amount = *amount;
                let eff = effective_scalar_input(doc, obj_id, SocketKey::AMOUNT, amount);
                card = card.child(
                    NodeField::float(SocketKey::AMOUNT.as_str(), eff, 0.0..=100.0)
                        .label("Amount")
                        .unit("%")
                        .step(1.0)
                        .precision(0)
                        .slider(true)
                        .on_change({
                            let view = view.clone();
                            move |next, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Invert { amount: next },
                                        true,
                                        cx,
                                    );
                                });
                            }
                        }),
                );
            }
            NodeParams::Levels {
                in_black,
                in_white,
                gamma,
                out_black,
                out_white,
            } => {
                let ib = *in_black;
                let iw = *in_white;
                let gm = *gamma;
                let ob = *out_black;
                let ow = *out_white;
                let eff_ib = effective_scalar_input(doc, obj_id, SocketKey::IN_BLACK, ib);
                let eff_iw = effective_scalar_input(doc, obj_id, SocketKey::IN_WHITE, iw);
                let eff_gm = effective_scalar_input(doc, obj_id, SocketKey::GAMMA, gm);
                let eff_ob = effective_scalar_input(doc, obj_id, SocketKey::OUT_BLACK, ob);
                let eff_ow = effective_scalar_input(doc, obj_id, SocketKey::OUT_WHITE, ow);

                let mk_levels_field =
                    |key: SocketKey,
                     lbl: &'static str,
                     val: f32,
                     range: std::ops::RangeInclusive<f32>,
                     step: f32,
                     precision: usize,
                     update: fn(NodeParams, f32) -> NodeParams| {
                        let view = view.clone();
                        let cur = NodeParams::Levels {
                            in_black: ib,
                            in_white: iw,
                            gamma: gm,
                            out_black: ob,
                            out_white: ow,
                        };
                        NodeField::float(key.as_str(), val, range)
                            .label(lbl)
                            .step(step)
                            .precision(precision)
                            .on_change(move |next, _, cx| {
                                let next_params = update(cur.clone(), next);
                                view.update(cx, |this, cx| {
                                    this.set_node_params(obj_id, next_params, true, cx);
                                });
                            })
                    };

                card = card
                    .child(mk_levels_field(
                        SocketKey::IN_BLACK,
                        "In Black",
                        eff_ib,
                        0.0..=255.0,
                        1.0,
                        0,
                        |p, v| match p {
                            NodeParams::Levels {
                                in_white,
                                gamma,
                                out_black,
                                out_white,
                                ..
                            } => NodeParams::Levels {
                                in_black: v,
                                in_white,
                                gamma,
                                out_black,
                                out_white,
                            },
                            other => other,
                        },
                    ))
                    .child(mk_levels_field(
                        SocketKey::IN_WHITE,
                        "In White",
                        eff_iw,
                        0.0..=255.0,
                        1.0,
                        0,
                        |p, v| match p {
                            NodeParams::Levels {
                                in_black,
                                gamma,
                                out_black,
                                out_white,
                                ..
                            } => NodeParams::Levels {
                                in_black,
                                in_white: v,
                                gamma,
                                out_black,
                                out_white,
                            },
                            other => other,
                        },
                    ))
                    .child(mk_levels_field(
                        SocketKey::GAMMA,
                        "Gamma",
                        eff_gm,
                        0.01..=10.0,
                        0.05,
                        2,
                        |p, v| match p {
                            NodeParams::Levels {
                                in_black,
                                in_white,
                                out_black,
                                out_white,
                                ..
                            } => NodeParams::Levels {
                                in_black,
                                in_white,
                                gamma: v,
                                out_black,
                                out_white,
                            },
                            other => other,
                        },
                    ))
                    .child(mk_levels_field(
                        SocketKey::OUT_BLACK,
                        "Out Black",
                        eff_ob,
                        0.0..=255.0,
                        1.0,
                        0,
                        |p, v| match p {
                            NodeParams::Levels {
                                in_black,
                                in_white,
                                gamma,
                                out_white,
                                ..
                            } => NodeParams::Levels {
                                in_black,
                                in_white,
                                gamma,
                                out_black: v,
                                out_white,
                            },
                            other => other,
                        },
                    ))
                    .child(mk_levels_field(
                        SocketKey::OUT_WHITE,
                        "Out White",
                        eff_ow,
                        0.0..=255.0,
                        1.0,
                        0,
                        |p, v| match p {
                            NodeParams::Levels {
                                in_black,
                                in_white,
                                gamma,
                                out_black,
                                ..
                            } => NodeParams::Levels {
                                in_black,
                                in_white,
                                gamma,
                                out_black,
                                out_white: v,
                            },
                            other => other,
                        },
                    ));
            }
            NodeParams::ImageOutput(settings) => {
                let action_theme = theme.scaled(zoom);
                let sink = self.nodes.sinks.get(&obj_id);
                let has_path = settings.auto_save_path.is_some();
                let path_missing = settings
                    .auto_save_path
                    .as_deref()
                    .is_some_and(|p| !resolve_auto_save_path(p, self.doc_io.path.as_deref()).1);
                let res_open =
                    self.nodes.output_popover == Some((obj_id, OutputPopoverKind::Resolution));
                let delay_open =
                    self.nodes.output_popover == Some((obj_id, OutputPopoverKind::Delay));

                let preview_content: AnyElement =
                    if let Some(image) = sink.and_then(|s| s.preview_image.clone()) {
                        div()
                            .relative()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                img(ImageSource::Render(image))
                                    .size_full()
                                    .object_fit(gpui::ObjectFit::Contain),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                UiText::new("Connect image source")
                                    .xs()
                                    .muted()
                                    .theme(action_theme.clone()),
                            )
                            .into_any_element()
                    };

                card = card.child(
                    NodeField::preview("preview", preview_content)
                        .show_label(false)
                        .height(px(116.0))
                        .fill_height(node.height_locked)
                        .checkerboard(true),
                );

                // Minimal icon-only control row (`player-play`, `bolt`, `photo-scan`, `photo`, `device-floppy`, `folder`/`folder-x`).
                let settings_clone = settings.clone();
                let play_btn = Button::icon_square("player-play")
                    .id(SharedString::from(format!("out-play-{}", node_key(obj_id))))
                    .small()
                    .tooltip("Process Output Image")
                    .on_click({
                        let view = view.clone();
                        move |window, cx| {
                            view.update(cx, |this, cx| {
                                this.trigger_sink_process(obj_id, window, cx);
                            });
                        }
                    })
                    .theme(action_theme.clone())
                    .density(density);

                let auto_btn = Button::icon_square("bolt")
                    .id(SharedString::from(format!("out-auto-{}", node_key(obj_id))))
                    .small()
                    .selected(settings.auto_enabled)
                    .tooltip(if delay_open {
                        format!(
                            "Auto Process: {} ms (configure below)",
                            settings.auto_delay_ms
                        )
                    } else {
                        format!(
                            "Auto Process ({} ms — click to configure)",
                            settings.auto_delay_ms
                        )
                    })
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                let target = (obj_id, OutputPopoverKind::Delay);
                                this.nodes.output_popover =
                                    if this.nodes.output_popover == Some(target) {
                                        None
                                    } else {
                                        Some(target)
                                    };
                                cx.notify();
                            });
                        }
                    })
                    .theme(action_theme.clone())
                    .density(density);

                let res_btn = Button::icon_square("photo-scan")
                    .id(SharedString::from(format!("out-res-{}", node_key(obj_id))))
                    .small()
                    .selected(res_open)
                    .tooltip(format!("Preview Resolution: {}", settings.preview.label()))
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                let target = (obj_id, OutputPopoverKind::Resolution);
                                this.nodes.output_popover =
                                    if this.nodes.output_popover == Some(target) {
                                        None
                                    } else {
                                        Some(target)
                                    };
                                cx.notify();
                            });
                        }
                    })
                    .theme(action_theme.clone())
                    .density(density);

                let place_armed = self
                    .nodes
                    .output_place
                    .as_ref()
                    .is_some_and(|place| place.sink_id == obj_id);
                let can_place = sink
                    .and_then(|state| state.preview_image.as_ref())
                    .is_some();
                let place_btn = Button::icon_square("photo")
                    .id(SharedString::from(format!(
                        "out-place-{}",
                        node_key(obj_id)
                    )))
                    .small()
                    .selected(place_armed)
                    .disabled(!can_place)
                    .tooltip(if !can_place {
                        "Process the image before placing".to_string()
                    } else if place_armed {
                        "Click the canvas to place · Esc cancels".to_string()
                    } else {
                        "Place".to_string()
                    })
                    .on_click({
                        let view = view.clone();
                        let sb = stage_bounds.clone();
                        move |window, cx| {
                            let screen = to_stage_vec2(window.mouse_position(), &sb);
                            view.update(cx, |this, cx| {
                                this.begin_output_image_place(obj_id, screen, window, cx);
                            });
                        }
                    })
                    .theme(action_theme.clone())
                    .density(density);

                let save_disabled = !has_path || path_missing;
                let save_btn = Button::icon_square("device-floppy")
                    .id(SharedString::from(format!("out-save-{}", node_key(obj_id))))
                    .small()
                    .selected(settings.auto_save_enabled && !save_disabled)
                    .disabled(save_disabled)
                    .tooltip(if save_disabled {
                        "Auto-Save (choose a valid output path first)"
                    } else if settings.auto_save_enabled {
                        "Auto-Save Enabled (saves full resolution on every process)"
                    } else {
                        "Auto-Save Disabled"
                    })
                    .on_click({
                        let view = view.clone();
                        let mut next_settings = settings_clone.clone();
                        next_settings.auto_save_enabled = !next_settings.auto_save_enabled;
                        move |_, cx| {
                            if save_disabled {
                                return;
                            }
                            view.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::ImageOutput(next_settings.clone()),
                                    false,
                                    cx,
                                );
                            });
                        }
                    })
                    .theme(action_theme.clone())
                    .density(density);

                let folder_icon = if path_missing { "folder-x" } else { "folder" };
                let path_tip = match (&settings.auto_save_path, path_missing) {
                    (Some(p), true) => {
                        format!("Missing folder: {p} (click to pick an existing folder)")
                    }
                    (Some(p), false) => format!("Output path: {p}"),
                    (None, _) => "Choose Output File Path...".to_string(),
                };
                let path_btn = Button::icon_square(folder_icon)
                    .id(SharedString::from(format!("out-path-{}", node_key(obj_id))))
                    .small()
                    .danger(path_missing)
                    .selected(has_path && !path_missing)
                    .tooltip(path_tip)
                    .on_click({
                        let view = view.clone();
                        move |window, cx| {
                            view.update(cx, |this, cx| {
                                this.prompt_output_save_path(obj_id, window, cx);
                            });
                        }
                    })
                    .theme(action_theme.clone())
                    .density(density);

                let mut actions_row = div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px((4.0 * zoom).max(1.5)));
                if self.nodes.output_place.is_none() {
                    actions_row = actions_row
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
                }
                let actions_row = actions_row
                    .child(play_btn)
                    .child(auto_btn)
                    .child(res_btn)
                    .child(place_btn)
                    .child(save_btn)
                    .child(path_btn);

                card = card.child(NodeField::custom("output-actions", actions_row));

                // Status / progress line.
                if let Some(sink) = sink {
                    match &sink.eval_state {
                        SinkEvalUiState::Queued => {
                            card = card.child(NodeField::status(
                                "state",
                                NodeStatusKind::Info,
                                "Queued…",
                            ));
                        }
                        SinkEvalUiState::Running { progress, stage } => {
                            card = card.child(
                                NodeField::progress("progress", *progress)
                                    .label(stage.clone())
                                    .show_label(true)
                                    .show_percent(true),
                            );
                        }
                        SinkEvalUiState::Cancelled => {
                            card = card.child(NodeField::status(
                                "state",
                                NodeStatusKind::Warning,
                                "Cancelled (Auto paused)",
                            ));
                        }
                        SinkEvalUiState::Error(err) => {
                            card = card.child(NodeField::status(
                                "state",
                                NodeStatusKind::Error,
                                err.clone(),
                            ));
                        }
                        SinkEvalUiState::Idle => {
                            if let Some((pw, ph)) = sink.preview_dims {
                                let label = if let Some((fw, fh)) = sink.full_dims {
                                    if (pw, ph) != (fw, fh) {
                                        format!(
                                            "{}{}x{} (full {fw}x{fh})",
                                            if sink.dirty { "Stale • " } else { "" },
                                            pw,
                                            ph
                                        )
                                    } else {
                                        format!(
                                            "{}{fw}x{fh}{}",
                                            if sink.dirty { "Stale • " } else { "" },
                                            sink.last_elapsed_ms
                                                .map(|ms| format!(" • {ms}ms"))
                                                .unwrap_or_default()
                                        )
                                    }
                                } else {
                                    format!("{pw}x{ph}")
                                };
                                card =
                                    card.child(NodeField::display("info", label).show_label(false));
                            }
                        }
                    }
                }
            }
            NodeParams::Output => {
                let text = scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::INPUT));
                card = card.child(NodeField::display("out", text).label("Value"));
            }
            NodeParams::ImageInput { source } => {
                let source = source.clone();
                let size_label = match doc.eval_lightweight_output(obj_id, SocketKey::VECTOR) {
                    Some(duckx_core::ScalarValue::Vec2(w, h)) => {
                        format!("{:.0}×{:.0}", w, h)
                    }
                    _ => "—".to_string(),
                };
                let v_path = view.clone();
                let v_browse = view.clone();
                let v_reload = view.clone();
                card = card
                    .child(
                        NodeField::file_path("source", source.clone())
                            .label("File")
                            .placeholder("Choose an image file…")
                            .filters(vec![NodeFileFilter::new(
                                "Images",
                                ["png", "jpg", "jpeg", "webp", "gif", "bmp", "ico"],
                            )])
                            .on_change(move |next, _, cx| {
                                v_path.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::ImageInput { source: next },
                                        true,
                                        cx,
                                    );
                                });
                            })
                            .on_browse(move |window, cx| {
                                v_browse.update(cx, |this, cx| {
                                    this.prompt_image_input_file(obj_id, window, cx);
                                });
                            })
                            .on_reload(move |_, cx| {
                                v_reload.update(cx, |_, cx| cx.notify());
                            }),
                    )
                    .child(NodeField::display("size", size_label).label("Size"));
            }
            NodeParams::Blank {
                width,
                height,
                unit,
                ppi,
                background,
                r,
                g,
                b,
            } => {
                let (stored_w, stored_h, stored_unit, stored_ppi, stored_bg, r, g, b) =
                    (*width, *height, *unit, *ppi, *background, *r, *g, *b);
                let (width, height, unit, ppi, background) = match doc.resolved_blank_params(obj_id)
                {
                    Some(NodeParams::Blank {
                        width,
                        height,
                        unit,
                        ppi,
                        background,
                        ..
                    }) => (width, height, unit, ppi, background),
                    _ => (stored_w, stored_h, stored_unit, stored_ppi, stored_bg),
                };
                let (min_len, max_len) = unit.length_bounds(ppi);
                let (decimals, step) = match unit {
                    BlankUnit::Pixels => (0usize, 1.0),
                    BlankUnit::Inches | BlankUnit::Centimeters => (3usize, 0.01),
                };
                let (pw, ph) = (unit.pixel_edge(width, ppi), unit.pixel_edge(height, ppi));
                let vw = view.clone();
                let vh = view.clone();
                let vu = view.clone();
                let vp = view.clone();
                let vb = view.clone();
                let vc = view.clone();
                card = card
                    .child(
                        NodeField::float("width", width, min_len..=max_len)
                            .label("Width")
                            .step(step)
                            .precision(decimals)
                            .tooltip("Page width in the selected unit")
                            .on_change(move |next, _, cx| {
                                let next = blank_length_to_stored(
                                    next, unit, stored_unit, ppi, stored_ppi,
                                );
                                vw.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        blank_params(
                                            next, stored_h, stored_unit, stored_ppi, stored_bg, r,
                                            g, b,
                                        ),
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float("height", height, min_len..=max_len)
                            .label("Height")
                            .step(step)
                            .precision(decimals)
                            .tooltip("Page height in the selected unit")
                            .on_change(move |next, _, cx| {
                                let next = blank_length_to_stored(
                                    next, unit, stored_unit, ppi, stored_ppi,
                                );
                                vh.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        blank_params(
                                            stored_w, next, stored_unit, stored_ppi, stored_bg, r,
                                            g, b,
                                        ),
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::dropdown_options(
                            "unit",
                            enum_dropdown_options(&BlankUnit::ALL, |u| u.as_str(), |u| u.label()),
                            Some(SharedString::from(unit.as_str())),
                        )
                        .label("Unit")
                        .tooltip("Switching units keeps the same pixel size")
                        .on_select(move |val, _, cx| {
                            let Some(next_unit) = BlankUnit::parse(val.as_ref()) else {
                                return;
                            };
                            let next_w =
                                BlankUnit::convert(stored_w, stored_unit, next_unit, stored_ppi);
                            let next_h =
                                BlankUnit::convert(stored_h, stored_unit, next_unit, stored_ppi);
                            vu.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    blank_params(
                                        next_w, next_h, next_unit, stored_ppi, stored_bg, r, g, b,
                                    ),
                                    false,
                                    cx,
                                );
                            });
                        }),
                    )
                    .child(
                        NodeField::int(
                            "ppi",
                            ppi.round() as i32,
                            BlankUnit::MIN_PPI as i32..=BlankUnit::MAX_PPI as i32,
                        )
                        .label("Resolution")
                        .tooltip(
                            "Pixels per inch. Changes the bitmap when the unit is inches or centimeters",
                        )
                        .on_change(move |next, _, cx| {
                            vp.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    blank_params(
                                        stored_w,
                                        stored_h,
                                        stored_unit,
                                        next as f32,
                                        stored_bg,
                                        r,
                                        g,
                                        b,
                                    ),
                                    true,
                                    cx,
                                );
                            });
                        }),
                    )
                    .child(
                        NodeField::dropdown_options(
                            "background",
                            enum_dropdown_options(
                                &BlankBackground::ALL,
                                |bg| bg.as_str(),
                                |bg| bg.label(),
                            ),
                            Some(SharedString::from(background.as_str())),
                        )
                        .label("Background")
                        .tooltip("White, black, a custom color, or fully transparent")
                        .on_select(move |val, _, cx| {
                            let Some(next_bg) = BlankBackground::parse(val.as_ref()) else {
                                return;
                            };
                            vb.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    blank_params(
                                        stored_w, stored_h, stored_unit, stored_ppi, next_bg, r, g,
                                        b,
                                    ),
                                    false,
                                    cx,
                                );
                            });
                        }),
                    );
                if background == BlankBackground::Custom {
                    let color = Color::rgb8(
                        r.round().clamp(0.0, 255.0) as u8,
                        g.round().clamp(0.0, 255.0) as u8,
                        b.round().clamp(0.0, 255.0) as u8,
                    );
                    card = card.child(
                        NodeField::color("color", color)
                            .label("Color")
                            .tooltip("Custom page color. Kept when you switch background")
                            .on_change(move |next, _, cx| {
                                let [nr, ng, nb] = next.to_rgb8();
                                vc.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        blank_params(
                                            stored_w,
                                            stored_h,
                                            stored_unit,
                                            stored_ppi,
                                            stored_bg,
                                            nr as f32,
                                            ng as f32,
                                            nb as f32,
                                        ),
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    );
                }
                card = card.child(
                    NodeField::display("pixels", format!("{pw} × {ph} px"))
                        .label("Pixels")
                        .mono(true),
                );
            }
            NodeParams::RgbColor { r, g, b } => {
                let (r, g, b) = (*r, *g, *b);
                let eff_r = effective_scalar_input(doc, obj_id, SocketKey::R, r);
                let eff_g = effective_scalar_input(doc, obj_id, SocketKey::G, g);
                let eff_b = effective_scalar_input(doc, obj_id, SocketKey::BL, b);
                let v_r = view.clone();
                let v_g = view.clone();
                let v_b = view.clone();
                card = card
                    .child(
                        NodeField::float(SocketKey::R.as_str(), eff_r, 0.0..=255.0)
                            .label("R")
                            .step(1.0)
                            .precision(0)
                            .on_change(move |next, _, cx| {
                                v_r.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::RgbColor { r: next, g, b },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::G.as_str(), eff_g, 0.0..=255.0)
                            .label("G")
                            .step(1.0)
                            .precision(0)
                            .on_change(move |next, _, cx| {
                                v_g.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::RgbColor { r, g: next, b },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::BL.as_str(), eff_b, 0.0..=255.0)
                            .label("B")
                            .step(1.0)
                            .precision(0)
                            .on_change(move |next, _, cx| {
                                v_b.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::RgbColor { r, g, b: next },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    );
            }
            NodeParams::Channels { mode } => {
                let mode = *mode;
                let idx = ChannelMode::ALL
                    .iter()
                    .position(|m| *m == mode)
                    .unwrap_or(0);
                let v = view.clone();
                card = card.child(
                    NodeField::segmented(
                        "mode",
                        ChannelMode::ALL
                            .iter()
                            .map(|m| SegmentedOption::new(m.label()))
                            .collect(),
                        idx,
                    )
                    .label("Mode")
                    .show_label(false)
                    .on_select(move |next_idx, _, cx| {
                        if let Some(&next_mode) = ChannelMode::ALL.get(next_idx) {
                            v.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::Channels { mode: next_mode },
                                    false,
                                    cx,
                                );
                            });
                        }
                    }),
                );
            }
            NodeParams::Hsl {
                hue,
                saturation,
                lightness,
            } => {
                let (hue, saturation, lightness) = (*hue, *saturation, *lightness);
                let eff_h = effective_scalar_input(doc, obj_id, SocketKey::HUE, hue);
                let eff_s = effective_scalar_input(doc, obj_id, SocketKey::SATURATION, saturation);
                let eff_l = effective_scalar_input(doc, obj_id, SocketKey::LIGHTNESS, lightness);
                let vh = view.clone();
                let vs = view.clone();
                let vl = view.clone();
                card = card
                    .child(
                        NodeField::float(SocketKey::HUE.as_str(), eff_h, -180.0..=180.0)
                            .label("Hue")
                            .step(1.0)
                            .precision(0)
                            .slider(true)
                            .on_change(move |next, _, cx| {
                                vh.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Hsl {
                                            hue: next,
                                            saturation,
                                            lightness,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::SATURATION.as_str(), eff_s, -100.0..=100.0)
                            .label("Sat")
                            .step(1.0)
                            .precision(0)
                            .slider(true)
                            .on_change(move |next, _, cx| {
                                vs.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Hsl {
                                            hue,
                                            saturation: next,
                                            lightness,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::LIGHTNESS.as_str(), eff_l, -100.0..=100.0)
                            .label("Light")
                            .step(1.0)
                            .precision(0)
                            .slider(true)
                            .on_change(move |next, _, cx| {
                                vl.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Hsl {
                                            hue,
                                            saturation,
                                            lightness: next,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    );
            }
            NodeParams::Threshold { threshold } => {
                let threshold = *threshold;
                let eff = effective_scalar_input(doc, obj_id, SocketKey::THRESHOLD, threshold);
                let v = view.clone();
                card = card.child(
                    NodeField::float(SocketKey::THRESHOLD.as_str(), eff, 0.0..=255.0)
                        .label("Threshold")
                        .step(1.0)
                        .precision(0)
                        .slider(true)
                        .on_change(move |next, _, cx| {
                            v.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::Threshold { threshold: next },
                                    true,
                                    cx,
                                );
                            });
                        }),
                );
            }
            NodeParams::Filters { filter, radius } => {
                let (filter, radius) = (*filter, *radius);
                let eff_r = effective_scalar_input(doc, obj_id, SocketKey::RADIUS, radius);
                let vf = view.clone();
                let vr = view.clone();
                card = card
                    .child(
                        NodeField::dropdown_options(
                            "filter",
                            enum_dropdown_options(&FilterMode::ALL, |m| m.as_str(), |m| m.label()),
                            Some(SharedString::from(filter.as_str())),
                        )
                        .label("Filter")
                        .on_select(move |val, _, cx| {
                            if let Some(next_f) = FilterMode::parse(val.as_ref()) {
                                vf.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Filters {
                                            filter: next_f,
                                            radius,
                                        },
                                        false,
                                        cx,
                                    );
                                });
                            }
                        }),
                    )
                    .child(
                        NodeField::float(SocketKey::RADIUS.as_str(), eff_r, 0.0..=64.0)
                            .label("Radius")
                            .step(0.5)
                            .precision(1)
                            .slider(true)
                            .on_change(move |next, _, cx| {
                                vr.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Filters {
                                            filter,
                                            radius: next,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    );
            }
            NodeParams::ResizeImage {
                filter,
                fit,
                width,
                height,
                scale,
                long_edge,
                lock_ratio,
            } => {
                let (filter, fit, width, height, scale, long_edge, lock_ratio) = (
                    *filter,
                    *fit,
                    *width,
                    *height,
                    *scale,
                    *long_edge,
                    *lock_ratio,
                );
                let w_driven = doc.connection_to_input(obj_id, SocketKey::WIDTH).is_some();
                let h_driven = doc.connection_to_input(obj_id, SocketKey::HEIGHT).is_some();
                let base_w = w_driven.then(|| {
                    effective_scalar_input(doc, obj_id, SocketKey::WIDTH, width as f32)
                        .round()
                        .clamp(1.0, 16_384.0) as u32
                });
                let base_h = h_driven.then(|| {
                    effective_scalar_input(doc, obj_id, SocketKey::HEIGHT, height as f32)
                        .round()
                        .clamp(1.0, 16_384.0) as u32
                });
                let aspect = if lock_ratio {
                    match (base_w, base_h) {
                        (Some(bw), Some(bh)) => (bw, bh),
                        _ => (width, height),
                    }
                } else {
                    (width, height)
                };
                let vf = view.clone();
                let vfit = view.clone();
                let vw = view.clone();
                let vh = view.clone();
                let vl = view.clone();
                let vs = view.clone();
                let ve = view.clone();
                card = card.child(
                    NodeField::dropdown_options(
                        "filter",
                        enum_dropdown_options(&ResizeFilter::ALL, |m| m.as_str(), |m| m.label()),
                        Some(SharedString::from(filter.as_str())),
                    )
                    .label("Filter")
                    .on_select(move |val, _, cx| {
                        if let Some(next_f) = ResizeFilter::parse(val.as_ref()) {
                            vf.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    resize_image_params(
                                        next_f, fit, width, height, scale, long_edge, lock_ratio,
                                    ),
                                    false,
                                    cx,
                                );
                            });
                        }
                    }),
                );
                card = card.child(
                    NodeField::dropdown_options(
                        "fit",
                        enum_dropdown_options(&ResizeFit::ALL, |m| m.as_str(), |m| m.label()),
                        Some(SharedString::from(fit.as_str())),
                    )
                    .label("Fit")
                    .tooltip("Pixels types W and H. Scale and Long edge use the connected base.")
                    .on_select(move |val, _, cx| {
                        if let Some(next_fit) = ResizeFit::parse(val.as_ref()) {
                            vfit.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    resize_image_params(
                                        filter, next_fit, width, height, scale, long_edge,
                                        lock_ratio,
                                    ),
                                    false,
                                    cx,
                                );
                            });
                        }
                    }),
                );
                if w_driven || h_driven {
                    let base_text = match (base_w, base_h) {
                        (Some(w), Some(h)) => format!("{w} × {h}"),
                        (Some(w), None) => format!("W {w}"),
                        (None, Some(h)) => format!("H {h}"),
                        (None, None) => String::new(),
                    };
                    if !base_text.is_empty() {
                        card = card.child(
                            NodeField::display("base", base_text)
                                .label("Base")
                                .mono(true),
                        );
                    }
                }
                match fit {
                    ResizeFit::Pixels => {
                        card = card.child(
                            NodeField::row("size")
                                .child(
                                    NodeField::int("out-w", width as i32, 1..=16384)
                                        .label("W")
                                        .tooltip("Output width in pixels")
                                        .on_change(move |next, _, cx| {
                                            let (next_w, next_h) = NodeParams::apply_locked_resize(
                                                aspect.0,
                                                aspect.1,
                                                lock_ratio,
                                                true,
                                                next.max(1) as u32,
                                            );
                                            vw.update(cx, |this, cx| {
                                                this.set_node_params(
                                                    obj_id,
                                                    resize_image_params(
                                                        filter, fit, next_w, next_h, scale,
                                                        long_edge, lock_ratio,
                                                    ),
                                                    true,
                                                    cx,
                                                );
                                            });
                                        }),
                                )
                                .fixed_child(
                                    NodeField::button("lock_ratio", "Lock ratio")
                                        .icon(if lock_ratio { "link" } else { "unlink" })
                                        .icon_only(true)
                                        .fill_width(false)
                                        .selected(lock_ratio)
                                        .tooltip(if lock_ratio {
                                            "Unlock ratio"
                                        } else {
                                            "Lock ratio"
                                        })
                                        .on_click(move |_, cx| {
                                            vl.update(cx, |this, cx| {
                                                this.set_node_params(
                                                    obj_id,
                                                    resize_image_params(
                                                        filter,
                                                        fit,
                                                        width,
                                                        height,
                                                        scale,
                                                        long_edge,
                                                        !lock_ratio,
                                                    ),
                                                    false,
                                                    cx,
                                                );
                                            });
                                        }),
                                )
                                .child(
                                    NodeField::int("out-h", height as i32, 1..=16384)
                                        .label("H")
                                        .tooltip("Output height in pixels")
                                        .on_change(move |next, _, cx| {
                                            let (next_w, next_h) = NodeParams::apply_locked_resize(
                                                aspect.0,
                                                aspect.1,
                                                lock_ratio,
                                                false,
                                                next.max(1) as u32,
                                            );
                                            vh.update(cx, |this, cx| {
                                                this.set_node_params(
                                                    obj_id,
                                                    resize_image_params(
                                                        filter, fit, next_w, next_h, scale,
                                                        long_edge, lock_ratio,
                                                    ),
                                                    true,
                                                    cx,
                                                );
                                            });
                                        }),
                                ),
                        );
                    }
                    ResizeFit::Scale => {
                        card = card.child(
                            NodeField::float("scale", scale, 1.0..=1000.0)
                                .label("Scale")
                                .step(1.0)
                                .precision(0)
                                .unit("%")
                                .tooltip("Percent of the base size")
                                .on_change(move |next, _, cx| {
                                    vs.update(cx, |this, cx| {
                                        this.set_node_params(
                                            obj_id,
                                            resize_image_params(
                                                filter, fit, width, height, next, long_edge,
                                                lock_ratio,
                                            ),
                                            true,
                                            cx,
                                        );
                                    });
                                }),
                        );
                    }
                    ResizeFit::LongEdge => {
                        card = card.child(
                            NodeField::int("long-edge", long_edge as i32, 1..=16384)
                                .label("Edge")
                                .tooltip("Long side of the output, in pixels")
                                .on_change(move |next, _, cx| {
                                    ve.update(cx, |this, cx| {
                                        this.set_node_params(
                                            obj_id,
                                            resize_image_params(
                                                filter,
                                                fit,
                                                width,
                                                height,
                                                scale,
                                                next.max(1) as u32,
                                                lock_ratio,
                                            ),
                                            true,
                                            cx,
                                        );
                                    });
                                }),
                        );
                    }
                }
                if let (Some(bw), Some(bh)) = (base_w, base_h)
                    && !matches!(fit, ResizeFit::Pixels)
                {
                    let (out_w, out_h) = fit.output_size(width, height, scale, long_edge, bw, bh);
                    card = card.child(
                        NodeField::display("out", format!("{out_w} × {out_h}"))
                            .label("Out")
                            .mono(true),
                    );
                }
            }
            NodeParams::BlendingEffect { mode, opacity } => {
                let (mode, opacity) = (*mode, *opacity);
                let eff_op = effective_scalar_input(doc, obj_id, SocketKey::OPACITY, opacity);
                let vm = view.clone();
                let vo = view.clone();
                card = card
                    .child(
                        NodeField::dropdown_options(
                            "blend",
                            enum_dropdown_options(&BlendMode::ALL, |m| m.as_str(), |m| m.label()),
                            Some(SharedString::from(mode.as_str())),
                        )
                        .label("Mode")
                        .on_select(move |val, _, cx| {
                            if let Some(next_m) = BlendMode::parse(val.as_ref()) {
                                vm.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::BlendingEffect {
                                            mode: next_m,
                                            opacity,
                                        },
                                        false,
                                        cx,
                                    );
                                });
                            }
                        }),
                    )
                    .child(
                        NodeField::float(SocketKey::OPACITY.as_str(), eff_op, 0.0..=100.0)
                            .label("Opacity")
                            .tooltip("Opacity")
                            .tooltip_description(
                                "A connected image replaces this percent. White is fully on, black and transparent are off.",
                            )
                            .unit("%")
                            .step(1.0)
                            .precision(0)
                            .slider(true)
                            .on_change(move |next, _, cx| {
                                vo.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::BlendingEffect {
                                            mode,
                                            opacity: next,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    );
            }
            NodeParams::Mix { factor } => {
                let factor = *factor;
                let eff = effective_scalar_input(doc, obj_id, SocketKey::FACTOR, factor);
                let v = view.clone();
                card = card.child(
                    NodeField::float(SocketKey::FACTOR.as_str(), eff, 0.0..=100.0)
                        .label("Factor")
                        .tooltip("Factor")
                        .tooltip_description(
                            "A connected image replaces this percent. White is fully on, black and transparent are off.",
                        )
                        .unit("%")
                        .step(1.0)
                        .precision(0)
                        .slider(true)
                        .on_change(move |next, _, cx| {
                            v.update(cx, |this, cx| {
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::Mix { factor: next },
                                    true,
                                    cx,
                                );
                            });
                        }),
                );
            }
            NodeParams::Transform {
                x,
                y,
                rotation,
                scale,
            } => {
                let (x, y, rotation, scale) = (*x, *y, *rotation, *scale);
                let eff_x = effective_scalar_input(doc, obj_id, SocketKey::X, x);
                let eff_y = effective_scalar_input(doc, obj_id, SocketKey::Y, y);
                let eff_rot = effective_scalar_input(doc, obj_id, SocketKey::ROTATION, rotation);
                let eff_scale = effective_scalar_input(doc, obj_id, SocketKey::SCALE, scale);
                let vx = view.clone();
                let vy = view.clone();
                let vr = view.clone();
                let vs = view.clone();
                card = card
                    .child(
                        NodeField::float(SocketKey::X.as_str(), eff_x, -16_384.0..=16_384.0)
                            .label("X")
                            .step(1.0)
                            .precision(1)
                            .on_change(move |next, _, cx| {
                                vx.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Transform {
                                            x: next,
                                            y,
                                            rotation,
                                            scale,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::Y.as_str(), eff_y, -16_384.0..=16_384.0)
                            .label("Y")
                            .step(1.0)
                            .precision(1)
                            .on_change(move |next, _, cx| {
                                vy.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Transform {
                                            x,
                                            y: next,
                                            rotation,
                                            scale,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::ROTATION.as_str(), eff_rot, -3_600.0..=3_600.0)
                            .label("Rotation")
                            .unit("°")
                            .step(1.0)
                            .precision(1)
                            .on_change(move |next, _, cx| {
                                vr.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Transform {
                                            x,
                                            y,
                                            rotation: next,
                                            scale,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::SCALE.as_str(), eff_scale, 0.01..=64.0)
                            .label("Scale")
                            .step(0.1)
                            .precision(2)
                            .on_change(move |next, _, cx| {
                                vs.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Transform {
                                            x,
                                            y,
                                            rotation,
                                            scale: next,
                                        },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    );
            }
            NodeParams::VectorXy { mode, x, y } => {
                let (mode, x, y) = (*mode, *x, *y);
                let eff_x = effective_scalar_input(doc, obj_id, SocketKey::X, x);
                let eff_y = effective_scalar_input(doc, obj_id, SocketKey::Y, y);
                let summary = match mode {
                    VectorXyMode::Separate => {
                        let xs = scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::X));
                        let ys = scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::Y));
                        format!("{xs}, {ys}")
                    }
                    VectorXyMode::Combine => {
                        scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::VECTOR))
                    }
                };
                let idx = VectorXyMode::ALL
                    .iter()
                    .position(|m| *m == mode)
                    .unwrap_or(0);
                let vm = view.clone();
                let vx = view.clone();
                let vy = view.clone();
                card = card
                    .child(
                        NodeField::segmented(
                            "mode",
                            VectorXyMode::ALL
                                .iter()
                                .map(|m| SegmentedOption::new(m.label()))
                                .collect(),
                            idx,
                        )
                        .label("Mode")
                        .show_label(false)
                        .on_select(move |next_idx, _, cx| {
                            if let Some(&next_mode) = VectorXyMode::ALL.get(next_idx) {
                                vm.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::VectorXy {
                                            mode: next_mode,
                                            x,
                                            y,
                                        },
                                        false,
                                        cx,
                                    );
                                });
                            }
                        }),
                    )
                    .child(
                        NodeField::float(SocketKey::X.as_str(), eff_x, -10000.0..=10000.0)
                            .label("X")
                            .step(1.0)
                            .precision(2)
                            .on_change(move |next, _, cx| {
                                vx.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::VectorXy { mode, x: next, y },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::float(SocketKey::Y.as_str(), eff_y, -10000.0..=10000.0)
                            .label("Y")
                            .step(1.0)
                            .precision(2)
                            .on_change(move |next, _, cx| {
                                vy.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::VectorXy { mode, x, y: next },
                                        true,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(NodeField::display("out", summary).label("Out"));
            }
            NodeParams::Sum => {
                let text = scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::SUM));
                card = card.child(
                    NodeField::display("sum", text)
                        .label("Sum")
                        .socket_type(SocketTypeUi::Number),
                );
            }
            NodeParams::Logic { op, a, b } => {
                let (op, a, b) = (*op, *a, *b);
                let idx = LogicOp::ALL.iter().position(|m| *m == op).unwrap_or(0);
                let evaluated =
                    scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::RESULT));
                let vo = view.clone();
                let va = view.clone();
                let vb = view.clone();
                card = card
                    .child(
                        NodeField::segmented(
                            "op",
                            LogicOp::ALL
                                .iter()
                                .map(|m| SegmentedOption::new(m.label()))
                                .collect(),
                            idx,
                        )
                        .label("Op")
                        .show_label(false)
                        .on_select(move |next_idx, _, cx| {
                            if let Some(&next_op) = LogicOp::ALL.get(next_idx) {
                                vo.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Logic { op: next_op, a, b },
                                        false,
                                        cx,
                                    );
                                });
                            }
                        }),
                    )
                    .child(
                        NodeField::bool(SocketKey::A.as_str(), a)
                            .label("A")
                            .on_change(move |next, _, cx| {
                                va.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Logic { op, a: next, b },
                                        false,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::bool(SocketKey::B.as_str(), b)
                            .label("B")
                            .on_change(move |next, _, cx| {
                                vb.update(cx, |this, cx| {
                                    this.set_node_params(
                                        obj_id,
                                        NodeParams::Logic { op, a, b: next },
                                        false,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .child(
                        NodeField::display("result", evaluated)
                            .label("Out")
                            .socket_type(SocketTypeUi::Bool),
                    );
            }
            NodeParams::NodeGroup => {
                let name = scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::NAME));
                let value = scalar_display(doc.eval_lightweight_output(obj_id, SocketKey::VALUE));
                card = card
                    .child(NodeField::display("name", name).label("Name"))
                    .child(
                        NodeField::display("value", value)
                            .label("Value")
                            .socket_type(SocketTypeUi::Number),
                    );
            }
        }

        let tool = self.session.context().tool();
        if selected
            && self.session.selection().len() == 1
            && (tool == ToolKind::Select || tool == ToolKind::Node)
        {
            let mode = if node.kind() == NodeKind::ImageOutput {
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

    fn build_output_popover(
        &self,
        sink_id: ObjectId,
        kind: OutputPopoverKind,
        settings: &duckx_core::OutputSettings,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let mut frame = Frame::medium()
            .surface(SurfaceKind::Floating)
            .bordered(true)
            .elevation(Elevation::Floating)
            .width(px(236.0))
            .theme(theme.clone())
            .density(density);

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

                frame = frame.child(auto_btn).child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div().flex_shrink_0().child(
                                UiText::new("Delay (ms)")
                                    .xs()
                                    .secondary()
                                    .nowrap()
                                    .theme(theme.clone()),
                            ),
                        )
                        .child(div().flex_1().min_w_0().child(delay_input)),
                );
            }
            OutputPopoverKind::Resolution => {
                let mut preset_row = div().w_full().min_w_0().flex().flex_row().gap(px(4.0));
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
                    let width_px = width_px;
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

                frame = frame
                    .child(
                        UiText::new("Preview Scale")
                            .xs()
                            .secondary()
                            .theme(theme.clone()),
                    )
                    .child(preset_row)
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(width_switch)
                            .child(UiText::new("Width").xs().secondary().theme(theme.clone()))
                            .child(div().flex_1().min_w_0().child(width_input)),
                    );
            }
        }

        frame.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn oid(index: u32) -> ObjectId {
        ObjectId::from_parts(index, 1).unwrap()
    }

    #[test]
    fn selected_nodes_paint_after_unselected_and_keep_relative_order() {
        let items = [(oid(1), "a"), (oid(2), "b"), (oid(3), "c"), (oid(4), "d")];
        let selected = [oid(1), oid(3)];
        let order = node_card_paint_order(items, |id| selected.contains(&id));
        assert_eq!(
            order,
            vec![(oid(2), "b"), (oid(4), "d"), (oid(1), "a"), (oid(3), "c")]
        );
    }

    #[test]
    fn paint_order_is_unchanged_when_nothing_is_selected() {
        let items = [(oid(1), ()), (oid(2), ())];
        let order = node_card_paint_order(items, |_| false);
        assert_eq!(order, vec![(oid(1), ()), (oid(2), ())]);
    }
}
