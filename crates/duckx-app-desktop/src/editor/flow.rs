//! Flow tool: press-drag a connector, then retarget its ends and pins.

use duckx_core::{
    AddFlow, Flow, FlowAnchor, FlowAnchorMode, FlowEnd, FlowPointer, FlowSide, ObjectId, Payload,
    ToolKind, Vec2,
};
use gpui::{AnyElement, Context, IntoElement, ParentElement, Pixels, Styled, div, point, px, size};

use gpui_duckx::{
    CanvasFlow, CanvasShape, Color, Density, FlowPointerPin, FlowPortDots, Theme, flow_pin_origin,
};

use super::helpers::object_key;

use super::Editor;

const HANDLE_PX: f32 = 10.0;

#[derive(Clone, Debug)]
pub(crate) struct FlowEditState {
    pub mode: FlowAnchorMode,
    draft: Option<FlowDraft>,
    /// Retarget or pin drag on the selected flow.
    edit: Option<FlowHandleDrag>,
    pub label_open: bool,
    pub label_draft: String,
    pub label_focus: gpui::FocusHandle,
    pub note_open: bool,
    pub note_draft: String,
    pub note_focus: gpui::FocusHandle,
    /// Cursor while the Flow tool is armed, so port dots can follow the hover.
    hover: Option<Vec2>,
    hover_alt: bool,
}

#[derive(Clone, Debug)]
struct FlowDraft {
    start: FlowEnd,
    start_screen: Vec2,
    current: Vec2,
    alt: bool,
}

#[derive(Clone, Copy, Debug)]
enum FlowHandleDrag {
    End { id: ObjectId, side: FlowSide },
    Pin { id: ObjectId, side: FlowSide },
}

impl FlowEditState {
    pub(crate) fn new(label_focus: gpui::FocusHandle, note_focus: gpui::FocusHandle) -> Self {
        Self {
            mode: FlowAnchorMode::Four,
            draft: None,
            edit: None,
            label_open: false,
            label_draft: String::new(),
            label_focus,
            note_open: false,
            note_draft: String::new(),
            note_focus,
            hover: None,
            hover_alt: false,
        }
    }

    pub(crate) fn reset(&mut self) {
        self.draft = None;
        self.edit = None;
        self.label_open = false;
        self.label_draft.clear();
        self.note_open = false;
        self.note_draft.clear();
        self.hover = None;
        self.hover_alt = false;
    }

    pub(crate) fn close_popovers(&mut self) {
        self.label_open = false;
        self.label_draft.clear();
        self.note_open = false;
        self.note_draft.clear();
    }

    pub(crate) fn busy(&self) -> bool {
        self.draft.is_some() || self.edit.is_some()
    }
}

impl Editor {
    pub(super) fn flow_pointer_down(
        &mut self,
        world: Vec2,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let alt = window.modifiers().alt;
        let start = self.flow_end_at(world, alt, Vec2::ZERO);
        let start_screen = self.session.context().viewport().world_to_screen(world);
        self.flow.hover = None;
        self.flow.draft = Some(FlowDraft {
            start,
            start_screen,
            current: world,
            alt,
        });
        self.ensure_drag_poll(window, cx);
        cx.notify();
    }

    /// Opens the label popover seeded with the active flow's current label.
    pub(crate) fn open_flow_label(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.selected_flow() else {
            return;
        };
        let Some(Payload::Flow(flow)) = self.session.document().object_payload(id) else {
            return;
        };
        self.close_transient_popovers();
        self.flow.label_draft = flow.label.as_deref().unwrap_or("").to_string();
        self.flow.label_open = true;
        let focus = self.flow.label_focus.clone();
        window.defer(cx, move |window, cx| {
            focus.focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn commit_flow_label(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if !self.flow.label_open {
            return;
        }
        self.flow.label_open = false;
        let text = std::mem::take(&mut self.flow.label_draft);
        self.edit_active_flow(cx, |flow, _| flow.set_label(Some(&text)));
        self.focus.focus(window, cx);
    }

    pub(crate) fn cancel_flow_label(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if self.flow.label_open {
            self.flow.label_open = false;
            self.flow.label_draft.clear();
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn clear_flow_label(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        self.flow.label_open = false;
        self.flow.label_draft.clear();
        self.edit_active_flow(cx, |flow, _| flow.set_label(None));
        self.focus.focus(window, cx);
    }

    /// Opens the pointer-note popover seeded with the first pointer note.
    pub(crate) fn open_flow_note(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.selected_flow() else {
            return;
        };
        let Some(Payload::Flow(flow)) = self.session.document().object_payload(id) else {
            return;
        };
        self.close_transient_popovers();
        self.flow.note_draft = flow
            .end
            .pointer()
            .or_else(|| flow.start.pointer())
            .and_then(|pointer| pointer.note.as_deref())
            .unwrap_or("")
            .to_string();
        self.flow.note_open = true;
        let focus = self.flow.note_focus.clone();
        window.defer(cx, move |window, cx| {
            focus.focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn commit_flow_note(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if !self.flow.note_open {
            return;
        }
        self.flow.note_open = false;
        let text = std::mem::take(&mut self.flow.note_draft);
        self.edit_active_flow(cx, |flow, _| {
            let note = text.trim();
            for side in [FlowSide::Start, FlowSide::End] {
                if let FlowEnd::Object {
                    pointer: Some(pointer),
                    ..
                } = flow.end_mut(side)
                {
                    pointer.note = (!note.is_empty()).then(|| std::sync::Arc::from(note));
                }
            }
        });
        self.focus.focus(window, cx);
    }

    pub(crate) fn cancel_flow_note(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if self.flow.note_open {
            self.flow.note_open = false;
            self.flow.note_draft.clear();
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn clear_flow_note(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        self.flow.note_open = false;
        self.flow.note_draft.clear();
        self.edit_active_flow(cx, |flow, _| {
            for side in [FlowSide::Start, FlowSide::End] {
                if let FlowEnd::Object {
                    pointer: Some(pointer),
                    ..
                } = flow.end_mut(side)
                {
                    pointer.note = None;
                }
            }
        });
        self.focus.focus(window, cx);
    }

    /// Starts an endpoint or pin drag when the click lands on the selected flow.
    /// A double-click opens the label popover.
    pub(super) fn try_flow_select_down(
        &mut self,
        world: Vec2,
        screen: Vec2,
        click_count: usize,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(id) = self.selected_flow() else {
            return false;
        };
        if click_count >= 2 && self.near_flow_midpoint(id, screen) {
            self.open_flow_label(window, cx);
            return true;
        }
        let Some(drag) = self.flow_handle_at(id, screen) else {
            return false;
        };
        self.flow.edit = Some(drag);
        self.session
            .invoke_payload_edit(id, duckx_core::CommittedEdit::Flow);
        let _ = world;
        self.ensure_drag_poll(window, cx);
        cx.notify();
        true
    }

    pub(super) fn flow_drag_move(&mut self, world: Vec2, alt: bool) -> bool {
        if let Some(draft) = self.flow.draft.as_mut() {
            draft.current = world;
            draft.alt = alt;
            return true;
        }
        let Some(edit) = self.flow.edit else {
            return false;
        };
        self.flow.hover = Some(world);
        self.flow.hover_alt = alt;
        let id = match edit {
            FlowHandleDrag::End { id, .. } | FlowHandleDrag::Pin { id, .. } => id,
        };
        let Some(Payload::Flow(mut flow)) = self.session.document().object_payload(id) else {
            return true;
        };
        let origin = self.session.document().flow_origin(id);
        let mode = flow
            .start
            .anchor()
            .or_else(|| flow.end.anchor())
            .map(|anchor| anchor.mode())
            .unwrap_or(self.flow.mode);
        match edit {
            FlowHandleDrag::End { side, .. } => {
                *flow.end_mut(side) = self.flow_end_at_with_mode(world, alt, origin, mode);
            }
            FlowHandleDrag::Pin { side, .. } => {
                let Some(target) = flow.end(side).target() else {
                    return true;
                };
                let Some(uv) = duckx_core::flow_target_uv(self.session.document(), target, world)
                else {
                    return true;
                };
                let note = flow
                    .end(side)
                    .pointer()
                    .and_then(|pointer| pointer.note.clone());
                if let FlowEnd::Object { pointer, .. } = flow.end_mut(side) {
                    *pointer = Some(FlowPointer::new(uv.x, uv.y).with_note(note));
                }
            }
        }
        let _ = self.session.modal_update_payload(Payload::Flow(flow));
        true
    }

    pub(super) fn flow_drag_up(&mut self, screen: Vec2, alt: bool, cx: &mut Context<Self>) -> bool {
        if self.flow.edit.take().is_some() {
            self.flow.hover = None;
            let _ = self.session.modal_confirm();
            cx.notify();
            return true;
        }
        let Some(mut draft) = self.flow.draft.take() else {
            return false;
        };
        let viewport = self.session.context().viewport();
        let world = viewport.screen_to_world(screen);
        draft.current = world;
        let end = self.flow_end_at(world, alt, Vec2::ZERO);
        // A bare click with nothing attached (or on the same target) would make a zero-length flow.
        if (screen.x - draft.start_screen.x).hypot(screen.y - draft.start_screen.y) < 4.0
            && draft.start.target() == end.target()
        {
            self.flow.hover = Some(world);
            cx.notify();
            return true;
        }
        let name = format!("Flow {}", self.session.document().object_count() + 1);
        let mut flow = Flow::new(draft.start, end);
        self.styles.recent.apply_to_flow(&mut flow);
        let _ = self.session.exec(AddFlow { name, flow });
        self.flow.hover = Some(world);
        cx.notify();
        true
    }

    pub(super) fn cancel_flow_gesture(&mut self) -> bool {
        if !self.flow.busy() && !self.flow.label_open && !self.flow.note_open {
            return false;
        }
        if self.flow.edit.take().is_some() {
            let _ = self.session.modal_cancel();
        }
        self.flow.draft = None;
        self.flow.hover = None;
        self.flow.label_open = false;
        self.flow.note_open = false;
        true
    }

    /// Tracks the Flow-tool cursor so attachment dots follow the hover.
    pub(super) fn note_flow_hover(&mut self, world: Vec2, alt: bool) -> bool {
        if self.session.context().tool() != ToolKind::Flow || self.flow.draft.is_some() {
            let was = self.flow.hover.take().is_some();
            self.flow.hover_alt = false;
            return was;
        }
        let moved = self
            .flow
            .hover
            .is_none_or(|at| (at.x - world.x).hypot(at.y - world.y) > 0.5)
            || self.flow.hover_alt != alt;
        self.flow.hover = Some(world);
        self.flow.hover_alt = alt;
        moved
    }

    /// Draft curve goes behind objects. Pin hit pads stay in front so a click
    /// on a numbered ring selects the flow.
    pub(super) fn push_flow_chrome(&self, shapes: &mut Vec<CanvasShape>) {
        let screen = self.screen_point();
        let mut behind = Vec::new();
        if let Some(draft) = &self.flow.draft {
            let end = self.flow_end_at(draft.current, draft.alt, Vec2::ZERO);
            let mut flow = Flow::new(draft.start.clone(), end);
            self.styles.recent.apply_to_flow(&mut flow);
            if let Some(geometry) = self.session.document().resolve_flow_payload(&flow) {
                let zoom = self.session.context().viewport().zoom();
                let [p0, p1, p2, p3] = geometry.control_points();
                behind.push(curve_shape(
                    "flow-draft",
                    [screen(p0), screen(p1), screen(p2), screen(p3)],
                    &flow,
                    zoom,
                ));
            }
        }
        if !behind.is_empty() {
            let at = self.object_tier_index(shapes);
            shapes.splice(at..at, behind);
        }
        let document = self.session.document();
        let isolated = self.session.isolated_group();
        for id in document.flow_ids() {
            if !duckx_core::shown_on_canvas(document, id, isolated) {
                continue;
            }
            let Some(geometry) = document.resolve_flow(id) else {
                continue;
            };
            for at in geometry.pins() {
                push_pin_hit(shapes, id, screen(at));
            }
        }
    }

    /// Numbered pins and attachment dots, painted above objects and behind the node graph.
    pub(super) fn flow_stage_layer(&self, theme: &Theme, density: Density) -> Option<AnyElement> {
        let screen = self.screen_point();
        let mut children: Vec<AnyElement> = Vec::new();
        let ports = self.port_screen_points(&screen);
        if !ports.is_empty() {
            children.push(
                FlowPortDots::new(ports)
                    .theme(theme.clone())
                    .into_any_element(),
            );
        }
        let document = self.session.document();
        let isolated = self.session.isolated_group();
        let selected = self.selected_flow();
        let cursor = self.last_cursor_screen;
        let radius = px((theme.frame.radius_min + 2.0).max(6.0));
        for id in document.flow_ids() {
            if !duckx_core::shown_on_canvas(document, id, isolated) {
                continue;
            }
            let Some(geometry) = document.resolve_flow(id) else {
                continue;
            };
            for (index, at) in geometry.pins().enumerate() {
                let center = screen(at);
                let origin = flow_pin_origin(center, radius);
                let hovered = cursor.is_some_and(|cursor| {
                    (cursor.x - center.x.as_f32()).hypot(cursor.y - center.y.as_f32()) <= 12.0
                });
                children.push(
                    div()
                        .absolute()
                        .left(origin.x)
                        .top(origin.y)
                        .child(
                            FlowPointerPin::new(index + 1)
                                .selected(selected == Some(id))
                                .hovered(hovered)
                                .theme(theme.clone())
                                .density(density),
                        )
                        .into_any_element(),
                );
            }
        }
        if children.is_empty() {
            None
        } else {
            Some(
                div()
                    .absolute()
                    .inset_0()
                    .children(children)
                    .into_any_element(),
            )
        }
    }

    fn screen_point(&self) -> impl Fn(Vec2) -> gpui::Point<Pixels> + '_ {
        let viewport = self.session.context().viewport();
        move |world: Vec2| {
            let at = viewport.world_to_screen(world);
            point(px(at.x), px(at.y))
        }
    }

    fn port_screen_points(
        &self,
        screen: &impl Fn(Vec2) -> gpui::Point<Pixels>,
    ) -> Vec<gpui::Point<Pixels>> {
        let mut points = Vec::new();
        let (world, mode) = if let Some(draft) = &self.flow.draft {
            (Some(draft.current), self.flow.mode)
        } else if let Some(FlowHandleDrag::End { id, .. }) = self.flow.edit {
            let mode = match self.session.document().object_payload_ref(id) {
                Some(Payload::Flow(flow)) => flow
                    .start
                    .anchor()
                    .or_else(|| flow.end.anchor())
                    .map(|anchor| anchor.mode())
                    .unwrap_or(self.flow.mode),
                _ => self.flow.mode,
            };
            (self.flow.hover, mode)
        } else if self.session.context().tool() == ToolKind::Flow {
            (self.flow.hover, self.flow.mode)
        } else {
            (None, self.flow.mode)
        };
        if let Some(world) = world {
            points.extend(
                self.ports_near_with_mode(world, mode)
                    .into_iter()
                    .map(|(_, at)| screen(at)),
            );
        }
        if let Some(id) = self.selected_flow()
            && let Some(geometry) = self.session.document().resolve_flow(id)
        {
            points.push(screen(geometry.start.port));
            points.push(screen(geometry.end.port));
        }
        points
    }

    fn object_tier_index(&self, shapes: &[CanvasShape]) -> usize {
        let document = self.session.document();
        shapes
            .iter()
            .position(|shape| {
                let Some(id) = super::helpers::parse_object_key(shape.id.as_ref()) else {
                    return false;
                };
                !matches!(
                    document.object_payload_ref(id),
                    Some(Payload::Frame(_)) | Some(Payload::Flow(_))
                )
            })
            .unwrap_or(shapes.len())
    }

    pub(crate) fn selected_flow(&self) -> Option<ObjectId> {
        let id = self.session.context().selection().active()?;
        matches!(
            self.session.document().object_payload_ref(id),
            Some(Payload::Flow(_))
        )
        .then_some(id)
    }

    fn flow_end_at(&self, world: Vec2, alt: bool, origin: Vec2) -> FlowEnd {
        self.flow_end_at_with_mode(world, alt, origin, self.flow.mode)
    }

    fn flow_end_at_with_mode(
        &self,
        world: Vec2,
        alt: bool,
        origin: Vec2,
        mode: FlowAnchorMode,
    ) -> FlowEnd {
        let document = self.session.document();
        let Some(target) = document
            .hit_test_in_scope(world, self.session.isolated_group())
            .filter(|id| document.is_flow_target(*id))
        else {
            return FlowEnd::Canvas(Vec2::new(world.x - origin.x, world.y - origin.y));
        };
        let uv = duckx_core::flow_target_uv(document, target, world).unwrap_or(Vec2::new(0.5, 0.5));
        let inside = (0.12..0.88).contains(&uv.x) && (0.12..0.88).contains(&uv.y);
        let image = matches!(document.object_payload_ref(target), Some(Payload::Image(_)));
        let want_pointer = if image { !alt } else { alt };
        let anchor = self.anchor_for_mode(target, world, mode);
        if inside && want_pointer {
            return FlowEnd::Object {
                target,
                anchor,
                pointer: Some(FlowPointer::new(uv.x, uv.y)),
            };
        }
        FlowEnd::Object {
            target,
            anchor,
            pointer: None,
        }
    }

    fn anchor_for_mode(&self, target: ObjectId, world: Vec2, mode: FlowAnchorMode) -> FlowAnchor {
        let document = self.session.document();
        match mode {
            FlowAnchorMode::Free => duckx_core::flow_target_edge_point(document, target, world)
                .map(|(anchor, _)| anchor)
                .unwrap_or_else(|| FlowAnchor::free(0.5, 0.0)),
            FlowAnchorMode::Four | FlowAnchorMode::Eight => {
                let ports = duckx_core::flow_target_ports(document, target, mode);
                nearest_port(&ports, world).unwrap_or(match mode {
                    FlowAnchorMode::Eight => FlowAnchor::Eight(None),
                    _ => FlowAnchor::Four(None),
                })
            }
        }
    }

    fn ports_near_with_mode(&self, world: Vec2, mode: FlowAnchorMode) -> Vec<(FlowAnchor, Vec2)> {
        let document = self.session.document();
        let Some(target) = document
            .hit_test_in_scope(world, self.session.isolated_group())
            .filter(|id| document.is_flow_target(*id))
        else {
            return Vec::new();
        };
        if mode == FlowAnchorMode::Free {
            return duckx_core::flow_target_edge_point(document, target, world)
                .into_iter()
                .collect();
        }
        duckx_core::flow_target_ports(document, target, mode)
    }

    fn flow_handle_at(&self, id: ObjectId, screen: Vec2) -> Option<FlowHandleDrag> {
        let geometry = self.session.document().resolve_flow(id)?;
        let viewport = self.session.context().viewport();
        let near = |world: Vec2| {
            let at = viewport.world_to_screen(world);
            (at.x - screen.x).hypot(at.y - screen.y) <= HANDLE_PX
        };
        if geometry.end.pinned && near(geometry.end.point) {
            return Some(FlowHandleDrag::Pin {
                id,
                side: FlowSide::End,
            });
        }
        if geometry.start.pinned && near(geometry.start.point) {
            return Some(FlowHandleDrag::Pin {
                id,
                side: FlowSide::Start,
            });
        }
        if near(geometry.end.port) {
            return Some(FlowHandleDrag::End {
                id,
                side: FlowSide::End,
            });
        }
        if near(geometry.start.port) {
            return Some(FlowHandleDrag::End {
                id,
                side: FlowSide::Start,
            });
        }
        None
    }

    fn near_flow_midpoint(&self, id: ObjectId, screen: Vec2) -> bool {
        let Some(geometry) = self.session.document().resolve_flow(id) else {
            return false;
        };
        let at = self
            .session
            .context()
            .viewport()
            .world_to_screen(geometry.midpoint());
        (at.x - screen.x).hypot(at.y - screen.y) <= 16.0
    }

    /// Applies `edit` to every selected flow as one undo step.
    pub(crate) fn edit_selected_flow(
        &mut self,
        cx: &mut Context<Self>,
        edit: impl Fn(&mut Flow, Option<&duckx_core::FlowGeometry>),
    ) {
        let ids: Vec<ObjectId> = self
            .session
            .selection()
            .iter()
            .filter(|id| {
                matches!(
                    self.session.document().object_payload_ref(*id),
                    Some(Payload::Flow(_))
                )
            })
            .collect();
        self.edit_flows(&ids, cx, edit);
    }

    /// Applies `edit` to the active flow only (label and pointer note).
    pub(crate) fn edit_active_flow(
        &mut self,
        cx: &mut Context<Self>,
        edit: impl Fn(&mut Flow, Option<&duckx_core::FlowGeometry>),
    ) {
        let Some(id) = self.selected_flow() else {
            return;
        };
        self.edit_flows(&[id], cx, edit);
    }

    fn edit_flows(
        &mut self,
        ids: &[ObjectId],
        cx: &mut Context<Self>,
        edit: impl Fn(&mut Flow, Option<&duckx_core::FlowGeometry>),
    ) {
        let mut updates = Vec::new();
        for &id in ids {
            let Some(Payload::Flow(before)) = self.session.document().object_payload(id) else {
                continue;
            };
            let resolved = self.session.document().resolve_flow(id);
            let mut flow = before.clone();
            edit(&mut flow, resolved.as_ref());
            if flow != before {
                updates.push((id, Payload::Flow(flow)));
            }
        }
        self.commit_style_updates(updates, true, cx);
        if let Some(active) = self.selected_flow() {
            self.checkpoint_recent_style(active);
        }
        cx.notify();
    }

    pub(crate) fn edit_flow_tool_recent_style(
        &mut self,
        cx: &mut Context<Self>,
        mutate: impl FnOnce(&mut duckx_core::RecentFlowStyle),
    ) {
        let before = self.styles.recent.flow.clone();
        mutate(&mut self.styles.recent.flow);
        if self.styles.recent.flow != before {
            crate::style_store::save_recent_styles(&self.styles.recent);
        }
        cx.notify();
    }
}

fn nearest_port(ports: &[(FlowAnchor, Vec2)], world: Vec2) -> Option<FlowAnchor> {
    ports
        .iter()
        .min_by(|a, b| {
            let da = (a.1.x - world.x).hypot(a.1.y - world.y);
            let db = (b.1.x - world.x).hypot(b.1.y - world.y);
            da.total_cmp(&db)
        })
        .map(|(anchor, _)| anchor.clone())
}

fn curve_shape(
    id: &str,
    points: [gpui::Point<Pixels>; 4],
    flow: &Flow,
    zoom: f32,
) -> CanvasShape {
    blank_shape(id).flow(CanvasFlow {
        p0: points[0],
        p1: points[1],
        p2: points[2],
        p3: points[3],
        color: super::ui_color(flow.stroke),
        width: px((flow.stroke_width * zoom).max(0.0)),
        dashed: flow.stroke_dashed,
        dash_length: px((flow.stroke_dash_length * zoom).max(1.0)),
        dash_gap: px((flow.stroke_dash_gap * zoom).max(1.0)),
        arrow_start: flow.arrow_visible(FlowSide::Start),
        arrow_end: flow.arrow_visible(FlowSide::End),
        arrow_size_ratio: flow.arrow_size_ratio,
        label: None,
    })
}

fn push_pin_hit(shapes: &mut Vec<CanvasShape>, id: ObjectId, at: gpui::Point<Pixels>) {
    let key = object_key(id);
    let mut shape = blank_shape(&key);
    shape.origin = point(at.x - px(8.0), at.y - px(8.0));
    shape.size = size(px(16.0), px(16.0));
    shapes.push(shape);
}

fn blank_shape(id: &str) -> CanvasShape {
    CanvasShape {
        id: id.into(),
        origin: point(px(0.0), px(0.0)),
        size: size(px(1.0), px(1.0)),
        rotation_degrees: 0.0,
        corner_radius: px(0.0),
        fill: Color::TRANSPARENT,
        stroke: Color::TRANSPARENT,
        stroke_width: px(0.0),
        stroke_dashed: false,
        dash_length: px(0.0),
        dash_gap: px(0.0),
        image: None,
        image_frame_index: 0,
        image_edge_pad: 0,
        opacity: 1.0,
        loading: None,
        label: None,
        outline: None,
        strokes: Vec::new(),
        line: None,
        flow: None,
        hit_mask: None,
        document: None,
        todo: None,
        scheduled_tasks: None,
        ascii_artboard: None,
        comic_grid: None,
        copy_files: None,
        shadow: false,
        clip_masks: Vec::new(),
    }
}

trait WithFlow {
    fn flow(self, flow: CanvasFlow) -> Self;
}

impl WithFlow for CanvasShape {
    fn flow(mut self, flow: CanvasFlow) -> Self {
        self.flow = Some(flow);
        self.size = size(px(0.0), px(0.0));
        self
    }
}
