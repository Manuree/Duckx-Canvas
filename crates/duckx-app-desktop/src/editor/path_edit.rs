//! Pen tool, path anchor/handle editing, corner rounding, and path overlays.

use duckx_core::PathfinderOp;
use gpui::AnyElement;
use gpui_duckx::{
    Button, CanvasOutlineContour, Column, Divider, Frame, ObjectBarItem, PopoverPlacement, Row,
    chrome_layout,
};

use super::*;

struct PathfinderCommand {
    id: &'static str,
    icon: &'static str,
    label: &'static str,
    op: PathfinderOp,
}

const PATHFINDER_COMMANDS: &[PathfinderCommand] = &[
    PathfinderCommand {
        id: "pathfinder_unite",
        icon: "layers-union",
        label: "Unite",
        op: PathfinderOp::Unite,
    },
    PathfinderCommand {
        id: "pathfinder_subtract",
        icon: "layers-subtract",
        label: "Subtract",
        op: PathfinderOp::Subtract,
    },
    PathfinderCommand {
        id: "pathfinder_intersect",
        icon: "layers-intersect",
        label: "Intersect",
        op: PathfinderOp::Intersect,
    },
    PathfinderCommand {
        id: "pathfinder_exclude",
        icon: "layers-difference",
        label: "Exclude",
        op: PathfinderOp::Exclude,
    },
    PathfinderCommand {
        id: "pathfinder_divide",
        icon: "divide",
        label: "Divide",
        op: PathfinderOp::Divide,
    },
];

const PATHFINDER_EXTRA_COMMANDS: &[PathfinderCommand] = &[
    PathfinderCommand {
        id: "pathfinder_trim",
        icon: "cut",
        label: "Trim",
        op: PathfinderOp::Trim,
    },
    PathfinderCommand {
        id: "pathfinder_merge",
        icon: "arrow-merge",
        label: "Merge",
        op: PathfinderOp::Merge,
    },
    PathfinderCommand {
        id: "pathfinder_crop",
        icon: "crop",
        label: "Crop",
        op: PathfinderOp::Crop,
    },
];

const OUTLINE_STROKE_ID: &str = "pathfinder_outline_stroke";

fn pathfinder_command(id: &str) -> Option<&'static PathfinderCommand> {
    PATHFINDER_COMMANDS
        .iter()
        .chain(PATHFINDER_EXTRA_COMMANDS)
        .find(|cmd| cmd.id == id)
}

pub(super) fn pathfinder_op(id: &str) -> Option<PathfinderOp> {
    pathfinder_command(id).map(|cmd| cmd.op)
}

impl Editor {
    pub(super) fn pen_down(
        &mut self,
        pointer: CanvasPointer,
        world: Vec2,
        control: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let screen = Vec2::new(pointer.position.x.as_f32(), pointer.position.y.as_f32());
        let mut draft = self.path_edit.pen.take().unwrap_or(PenDraft {
            points: Vec::new(),
            cursor: None,
            drag: None,
            attach: None,
            attach_handle_out: None,
            close_handle_in: None,
            redo: Vec::new(),
            close_hover: false,
        });
        if pointer.click_count >= 2
            && (draft.points.len() >= 2 || (draft.attach.is_some() && !draft.points.is_empty()))
        {
            self.path_edit.pen = Some(draft);
            self.commit_pen(false, cx);
            return;
        }
        let viewport = self.session.context().viewport();
        let to_screen = move |at: Vec2| viewport.world_to_screen(at);
        let attach_endpoints = draft.attach.and_then(|a| self.attach_endpoints_world(a));
        if let Some((_, opposite_pt, existing_len)) = attach_endpoints
            && existing_len + draft.points.len() >= 3
            && near_screen(to_screen(opposite_pt.anchor), screen, ANCHOR_HIT)
        {
            draft.cursor = Some(opposite_pt.anchor);
            draft.close_hover = true;
            draft.drag = Some(PenDrag::Place {
                index: usize::MAX,
                start_screen: screen,
                pulled: false,
                closing: true,
            });
            self.arm_pen(draft, window, cx);
            return;
        }
        if !draft.points.is_empty() {
            if draft.attach.is_none()
                && draft.points.len() >= 3
                && near_screen(to_screen(draft.points[0].anchor), screen, ANCHOR_HIT)
            {
                draft.cursor = Some(draft.points[0].anchor);
                draft.close_hover = true;
                draft.drag = Some(PenDrag::Place {
                    index: 0,
                    start_screen: screen,
                    pulled: false,
                    closing: true,
                });
                self.arm_pen(draft, window, cx);
                return;
            }
            if let Some((index, inbound)) = hit_draft_handle(&draft.points, screen, to_screen) {
                draft.close_hover = false;
                draft.drag = Some(PenDrag::Handle { index, inbound });
                self.arm_pen(draft, window, cx);
                return;
            }
            if control && let Some(index) = hit_draft_anchor(&draft.points, screen, to_screen) {
                let anchor = draft.points[index].anchor;
                draft.close_hover = false;
                draft.drag = Some(PenDrag::Move {
                    index,
                    start_world: world,
                    anchor,
                });
                self.arm_pen(draft, window, cx);
                return;
            }
        }
        let exclude: Vec<ObjectId> = draft.attach.map(|a| a.id).into_iter().collect();
        self.begin_snap(&exclude);
        let (siblings, centers) = self.pen_sibling_snap_points(&draft, None);
        let mut at = world;
        let locked = if pointer.shift {
            draft
                .points
                .last()
                .map(|point| point.anchor)
                .or_else(|| attach_endpoints.map(|(start, _, _)| start.anchor))
        } else {
            None
        };
        if let Some(origin) = locked {
            at = snap_axis(origin, world);
        }
        let axis = locked.map(|origin| Vec2::new(at.x - origin.x, at.y - origin.y));
        at = self.snap_world_with_centers(at, &siblings, &centers, axis, pointer.alt);
        draft.redo.clear();
        draft.close_hover = false;
        draft.points.push(PathPoint::corner(at));
        let index = draft.points.len() - 1;
        draft.cursor = Some(at);
        draft.drag = Some(PenDrag::Place {
            index,
            start_screen: screen,
            pulled: false,
            closing: false,
        });
        self.arm_pen(draft, window, cx);
    }

    pub(super) fn arm_pen(&mut self, draft: PenDraft, window: &mut Window, cx: &mut Context<Self>) {
        self.path_edit.pen = Some(draft);
        self.ensure_drag_poll(window, cx);
        cx.notify();
    }

    pub(super) fn update_pen(&mut self, screen: Vec2, world: Vec2, keys: GestureKeys) -> bool {
        let viewport = self.session.context().viewport();
        let to_screen = move |at: Vec2| viewport.world_to_screen(at);
        let Some(pen) = self.path_edit.pen.as_ref() else {
            return false;
        };
        let anchors: Vec<Vec2> = pen.points.iter().map(|point| point.anchor).collect();
        let drag = pen.drag;
        let attach = pen.attach;
        let attach_endpoints = attach.and_then(|a| self.attach_endpoints_world(a));
        let skip_idx = match drag {
            Some(PenDrag::Move { index, .. }) => Some(index),
            _ => None,
        };
        let (siblings, centers) = self.pen_sibling_snap_points(pen, skip_idx);
        if self.snap.targets.is_none() {
            let exclude: Vec<ObjectId> = attach.map(|a| a.id).into_iter().collect();
            self.begin_snap(&exclude);
        }
        let snapped_cursor = match drag {
            Some(PenDrag::Move {
                index,
                start_world,
                anchor,
            }) => {
                let next = Vec2::new(
                    anchor.x + world.x - start_world.x,
                    anchor.y + world.y - start_world.y,
                );
                Some((
                    index,
                    self.snap_world_with_centers(next, &siblings, &centers, None, keys.alt),
                ))
            }
            None => {
                let prev_anchor = anchors
                    .last()
                    .copied()
                    .or_else(|| attach_endpoints.map(|(start, _, _)| start.anchor));
                let mut cursor = if keys.shift
                    && let Some(last) = prev_anchor
                {
                    snap_axis(last, world)
                } else {
                    world
                };
                let axis = prev_anchor
                    .filter(|_| keys.shift)
                    .map(|origin| Vec2::new(cursor.x - origin.x, cursor.y - origin.y));
                cursor =
                    self.snap_world_with_centers(cursor, &siblings, &centers, axis, keys.alt);
                Some((usize::MAX, cursor))
            }
            _ => None,
        };
        let Some(pen) = self.path_edit.pen.as_mut() else {
            return false;
        };
        if let Some((index, at)) = snapped_cursor {
            if index == usize::MAX {
                pen.cursor = Some(at);
            } else if index < pen.points.len() {
                pen.points[index].anchor = at;
            }
        }
        match pen.drag {
            Some(PenDrag::AttachHandle {
                start_screen,
                pulled,
            }) => {
                let pulled = pulled
                    || (screen.x - start_screen.x)
                        .abs()
                        .max((screen.y - start_screen.y).abs())
                        >= CLICK_PX;
                if let Some(PenDrag::AttachHandle { pulled: flag, .. }) = pen.drag.as_mut() {
                    *flag = pulled;
                }
                if pulled && let Some((start_pt, _, _)) = attach_endpoints {
                    let anchor = start_pt.anchor;
                    let tip = if keys.shift {
                        snap_axis(anchor, world)
                    } else {
                        world
                    };
                    pen.attach_handle_out = Some(Vec2::new(tip.x - anchor.x, tip.y - anchor.y));
                }
            }
            Some(PenDrag::Place {
                index,
                start_screen,
                pulled,
                closing,
            }) => {
                let pulled = pulled
                    || (screen.x - start_screen.x)
                        .abs()
                        .max((screen.y - start_screen.y).abs())
                        >= CLICK_PX;
                if let Some(PenDrag::Place { pulled: flag, .. }) = pen.drag.as_mut() {
                    *flag = pulled;
                }
                if pulled && closing && index == usize::MAX {
                    if let Some((_, opposite_pt, _)) = attach_endpoints {
                        let anchor = opposite_pt.anchor;
                        let tip = if keys.shift {
                            snap_axis(anchor, world)
                        } else {
                            world
                        };
                        pen.close_handle_in = Some(Vec2::new(tip.x - anchor.x, tip.y - anchor.y));
                    }
                } else if pulled && index < pen.points.len() {
                    let anchor = pen.points[index].anchor;
                    let tip = if keys.shift {
                        snap_axis(anchor, world)
                    } else {
                        world
                    };
                    let handle = Vec2::new(tip.x - anchor.x, tip.y - anchor.y);
                    let point = &mut pen.points[index];
                    if closing {
                        set_draft_handle(point, handle, true, !keys.alt);
                    } else if index == 0 && pen.attach.is_none() {
                        point.handle_out = Some(handle);
                        point.handle_in = None;
                    } else {
                        set_draft_handle(point, handle, false, !keys.alt);
                    }
                }
            }
            Some(PenDrag::Handle { index, inbound }) => {
                if index < pen.points.len() {
                    let anchor = pen.points[index].anchor;
                    let tip = if keys.shift {
                        snap_axis(anchor, world)
                    } else {
                        world
                    };
                    let handle = Vec2::new(tip.x - anchor.x, tip.y - anchor.y);
                    set_draft_handle(&mut pen.points[index], handle, inbound, !keys.alt);
                }
            }
            Some(PenDrag::Move { .. }) => {}
            None => {
                let mut cursor = pen.cursor.unwrap_or(world);
                pen.close_hover = false;
                if let Some((_, opposite_pt, existing_len)) = attach_endpoints {
                    if existing_len + pen.points.len() >= 3
                        && near_screen(to_screen(opposite_pt.anchor), screen, ANCHOR_HIT)
                    {
                        cursor = opposite_pt.anchor;
                        pen.close_hover = true;
                        self.snap.last_guides.clear();
                    }
                } else if pen.attach.is_none()
                    && pen.points.len() >= 3
                    && near_screen(to_screen(pen.points[0].anchor), screen, ANCHOR_HIT)
                {
                    cursor = pen.points[0].anchor;
                    pen.close_hover = true;
                    self.snap.last_guides.clear();
                }
                pen.cursor = Some(cursor);
            }
        }
        true
    }

    pub(super) fn finish_pen_drag(&mut self, cx: &mut Context<Self>) -> bool {
        let drag = self.path_edit.pen.as_mut().and_then(|pen| pen.drag.take());
        let closing = matches!(drag, Some(PenDrag::Place { closing: true, .. }));
        if closing {
            self.commit_pen(true, cx);
            return true;
        }
        if matches!(drag, Some(PenDrag::AttachHandle { .. })) {
            return true;
        }
        self.path_edit
            .pen
            .as_ref()
            .is_some_and(|pen| pen.drag.is_none())
            && self.drag.is_none()
    }

    pub(super) fn undo_pen_point(&mut self) -> bool {
        let Some(pen) = self.path_edit.pen.as_mut() else {
            return false;
        };
        if pen.points.is_empty() {
            return false;
        }
        pen.redo.push(pen.points.clone());
        pen.points.pop();
        pen.cursor = pen.points.last().map(|point| point.anchor);
        pen.drag = None;
        pen.close_hover = false;
        true
    }

    pub(super) fn redo_pen_point(&mut self) -> bool {
        let Some(pen) = self.path_edit.pen.as_mut() else {
            return false;
        };
        let Some(points) = pen.redo.pop() else {
            return false;
        };
        pen.points = points;
        pen.cursor = pen.points.last().map(|point| point.anchor);
        pen.drag = None;
        pen.close_hover = false;
        true
    }

    pub(super) fn commit_pen(&mut self, closed: bool, cx: &mut Context<Self>) {
        let Some(draft) = self.path_edit.pen.take() else {
            return;
        };
        if let Some(attach) = draft.attach {
            self.end_snap();
            self.append_pen(attach, draft, closed, cx);
            return;
        }
        if draft.points.len() < 2 || (closed && draft.points.len() < 3) {
            self.path_edit.pen = Some(draft);
            return;
        }
        self.end_snap();
        let mut path = VectorPath::from_parts(draft.points, closed);
        let shift = path.shift_to_origin();
        self.styles.recent.apply_to_path(&mut path);
        let name = format!("Path {}", self.session.document().object_count() + 1);
        let parent = self.session.isolated_group();
        let _ = self.session.exec(AddObject {
            name,
            object: NewObject::Path(path),
            transform: Transform2D {
                translation: shift,
                ..Transform2D::IDENTITY
            },
            parent,
        });
        cx.notify();
    }

    pub(super) fn append_pen(
        &mut self,
        attach: PenAttach,
        draft: PenDraft,
        closed: bool,
        cx: &mut Context<Self>,
    ) {
        if draft.points.is_empty() && !closed {
            return;
        }
        let Some(transform) = self
            .session
            .document()
            .object(attach.id)
            .map(|object| object.transform())
        else {
            return;
        };
        let Some(Payload::Path(mut path)) = self.session.document().object_payload(attach.id)
        else {
            return;
        };
        let contour = attach.contour.min(path.contour_count().saturating_sub(1));
        if path.contour_closed(contour) {
            return;
        }
        let pivot = path.size();
        let mut pts = path.contour_points(contour);
        if pts.len() + draft.points.len() < if closed { 3 } else { 2 } {
            return;
        }
        let world_offset_to_local = |anchor_local: Vec2, offset_world: Vec2| -> Vec2 {
            let anchor_world = transform.map_point(anchor_local, pivot);
            let tip_world = Vec2::new(
                anchor_world.x + offset_world.x,
                anchor_world.y + offset_world.y,
            );
            let tip_local = transform.unmap_point(tip_world, pivot);
            Vec2::new(tip_local.x - anchor_local.x, tip_local.y - anchor_local.y)
        };
        let reverse_pts = |list: &mut Vec<PathPoint>| {
            list.reverse();
            for pt in list.iter_mut() {
                std::mem::swap(&mut pt.handle_in, &mut pt.handle_out);
            }
        };
        if attach.end == PenAttachEnd::Start {
            reverse_pts(&mut pts);
        }
        if let Some(h_out) = draft.attach_handle_out
            && let Some(last) = pts.last_mut()
        {
            last.handle_out = Some(world_offset_to_local(last.anchor, h_out));
        }
        for point in draft.points {
            pts.push(world_point_to_local(point, transform, pivot));
        }
        if closed
            && let Some(h_in) = draft.close_handle_in
            && let Some(first) = pts.first_mut()
        {
            first.handle_in = Some(world_offset_to_local(first.anchor, h_in));
        }
        if attach.end == PenAttachEnd::Start {
            reverse_pts(&mut pts);
        }
        let selected_index = match (attach.end, closed) {
            (_, true) => 0,
            (PenAttachEnd::Start, false) => 0,
            (PenAttachEnd::End, false) => pts.len().saturating_sub(1),
        };
        path.set_contour_points(contour, pts, closed);
        let _ = self.session.exec(SetPath {
            id: attach.id,
            path,
            coalesce: false,
        });
        self.path_edit.active_contour = contour;
        self.path_edit.points = vec![PathPointRef {
            contour,
            index: selected_index,
        }];
        self.path_edit.sync_key_point();
        self.path_edit.tool = PathEditTool::Select;
        self.path_edit.hover_insert = None;
        self.path_edit.hover_continue_cursor = None;
        cx.notify();
    }

    pub(super) fn active_contour_for(&self, path: &VectorPath) -> usize {
        self.path_edit
            .active_contour
            .min(path.contour_count().saturating_sub(1))
    }

    /// Switch to the path Select Points tool (Illustrator-style Direct Selection).
    pub(crate) fn activate_path_select_tool(&mut self, cx: &mut Context<Self>) {
        self.path_edit.tool = PathEditTool::Select;
        self.path_edit.pen = None;
        self.path_edit.round = None;
        self.path_edit.hover_insert = None;
        self.path_edit.hover_continue_cursor = None;
        self.end_snap();
        self.path_edit.close_popovers();
        cx.notify();
    }

    /// `A` activates Select Points while editing a path (or enters Edit Path first).
    pub(super) fn handle_path_select_shortcut(
        &mut self,
        ev: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let mods = ev.keystroke.modifiers;
        if mods.control || mods.platform || mods.alt || mods.shift {
            return false;
        }
        if !ev.keystroke.key.eq_ignore_ascii_case("a") {
            return false;
        }
        if self.inline_edit.target.is_some()
            || self.session.active_modal().is_some()
            || self.place_search.is_open()
            || self.chrome.settings_open
        {
            return false;
        }
        match self.session.context().mode() {
            EditorMode::EditPath => {
                self.activate_path_select_tool(cx);
                true
            }
            EditorMode::Object
                if self.selected_path().is_some()
                    || self
                        .session
                        .context()
                        .selection()
                        .active()
                        .is_some_and(|id| is_clip_group(self.session.document(), id)) =>
            {
                self.enter_path_edit(None);
                self.activate_path_select_tool(cx);
                true
            }
            _ => false,
        }
    }

    pub(crate) fn select_path_contour(&mut self, contour: usize) {
        let Some((_, path, _)) = self.selected_path() else {
            return;
        };
        let count = path.contour_count();
        if count == 0 {
            return;
        }
        let next = contour.min(count - 1);
        let point_count = path.contour_points(next).len();
        self.path_edit.active_contour = next;
        self.path_edit.points = (0..point_count)
            .map(|index| PathPointRef {
                contour: next,
                index,
            })
            .collect();
        self.path_edit.sync_key_point();
        self.path_edit.tool = PathEditTool::Select;
        self.path_edit.show_transform_handles = false;
        self.path_edit.round = None;
        self.path_edit.round_open = false;
        self.path_edit.pen = None;
    }

    pub(crate) fn toggle_path_edit(&mut self, id: Option<ObjectId>) {
        if self.session.context().mode() == EditorMode::EditAscii {
            self.exit_ascii_edit_mode();
            return;
        }
        if self.session.context().mode() == EditorMode::EditComicGrid {
            self.exit_comic_edit_mode();
            return;
        }
        if self.session.context().mode() == EditorMode::EditPath {
            self.exit_path_edit();
            return;
        }
        if let Some(target_id) = id.or_else(|| self.session.context().selection().active()) {
            match self.session.document().object_payload(target_id) {
                Some(Payload::AsciiArtboard(_)) => {
                    self.enter_ascii_edit_mode(target_id);
                    return;
                }
                Some(Payload::ComicGrid(_)) => {
                    self.enter_comic_edit_mode(target_id);
                    return;
                }
                Some(Payload::Group(_)) if is_clip_group(self.session.document(), target_id) => {
                    self.enter_path_edit(Some(target_id));
                    return;
                }
                _ => {}
            }
        }
        self.enter_path_edit(id);
    }

    /// Resolves a Clip Group selection to its mask path so Tab can open normal path edit.
    pub(crate) fn path_edit_target_id(&self, id: ObjectId) -> Option<ObjectId> {
        let document = self.session.document();
        if is_clip_group(document, id) {
            return clip_mask_id(document, id);
        }
        matches!(document.object_payload(id), Some(Payload::Path(_))).then_some(id)
    }

    pub(crate) fn enter_path_edit(&mut self, id: Option<ObjectId>) {
        let Some(selected) = id.or_else(|| self.session.context().selection().active()) else {
            return;
        };
        let Some(id) = self.path_edit_target_id(selected) else {
            return;
        };
        self.session.select_only(id);
        self.session.set_mode(EditorMode::EditPath);
        self.path_edit.points.clear();
        self.path_edit.key_point = None;
        self.path_edit.active_contour = 0;
        self.path_edit.tool = PathEditTool::Select;
        self.path_edit.show_transform_handles = false;
        self.path_edit.round = None;
        self.path_edit.hover_insert = None;
        self.path_edit.hover_continue_cursor = None;
        self.path_edit.close_popovers();
        self.stroke_dash_open = None;
        self.path_edit.pen = None;
    }

    pub(crate) fn exit_path_edit(&mut self) {
        // After editing a Clip Group mask, reselect the group (Illustrator-style).
        let restore_clip_group = (self.session.context().mode() == EditorMode::EditPath)
            .then(|| self.session.context().selection().active())
            .flatten()
            .and_then(|id| {
                let parent = self.session.document().object(id)?.parent()?;
                is_clip_group(self.session.document(), parent).then_some(parent)
            });
        if self.session.context().mode() == EditorMode::EditPath {
            self.session.set_mode(EditorMode::Object);
            self.path_edit.pen = None;
        }
        self.path_edit.points.clear();
        self.path_edit.key_point = None;
        self.path_edit.active_contour = 0;
        self.path_edit.tool = PathEditTool::Select;
        self.path_edit.show_transform_handles = false;
        self.path_edit.round = None;
        self.path_edit.hover_insert = None;
        self.path_edit.hover_continue_cursor = None;
        self.path_edit.close_popovers();
        self.end_snap();
        self.stroke_dash_open = None;
        if let Some(group) = restore_clip_group {
            self.session.select_only(group);
        }
    }

    /// Select tool inside edit mode: handles, anchors, then a point marquee.
    pub(super) fn edit_pointer(
        &mut self,
        pointer: CanvasPointer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        let world = self.session.context().viewport().screen_to_world(Vec2::new(
            pointer.position.x.as_f32(),
            pointer.position.y.as_f32(),
        ));
        if self.path_edit.tool != PathEditTool::Select {
            self.pen_edit_click(pointer, world, window.modifiers().control, window, cx);
            return;
        }
        let Some((id, path, transform)) = self.selected_path() else {
            self.exit_path_edit();
            self.begin_select(pointer, window, cx);
            return;
        };
        let screen = Vec2::new(pointer.position.x.as_f32(), pointer.position.y.as_f32());
        if self.try_begin_point_transform_drag(screen, world, window, cx) {
            return;
        }
        let viewport = self.session.context().viewport();
        let outline = path_outline(viewport, transform, &path, path.size());
        let prefer = self.active_contour_for(&path);
        let (contour, hit_handle, hit_anchor) = hit_edit_target(&outline, prefer, screen);
        if contour != self.path_edit.active_contour {
            self.path_edit.active_contour = contour;
            self.path_edit.round = None;
            self.path_edit.round_open = false;
        }
        // Anchors win over overlapping Bezier handles so short arms stay movable.
        if let Some(index) = hit_anchor {
            let point_ref = PathPointRef { contour, index };
            let extend = pointer.shift || window.modifiers().control;
            let key_candidate = (!extend
                && !pointer.alt
                && self.path_edit.points.len() >= 2
                && self.path_edit.points.contains(&point_ref))
            .then_some(point_ref);
            edit_point_selection(&mut self.path_edit.points, point_ref, extend);
            self.path_edit.sync_key_point();
            let pivot = path.size();
            let start_local = transform.unmap_point(world, pivot);
            let originals = self
                .path_edit
                .points
                .iter()
                .filter_map(|selected| {
                    path.contour_points(selected.contour)
                        .get(selected.index)
                        .map(|point| (*selected, point.anchor))
                })
                .collect::<Vec<_>>();
            if originals.is_empty() {
                cx.notify();
                return;
            }
            let pivot = path.size();
            self.begin_point_drag(
                PointDragSpec {
                    id,
                    contour,
                    index,
                    grab: Grab::Anchor,
                    pivot,
                    start_screen: screen,
                    start_local,
                    originals,
                    path,
                    key_candidate,
                    cancel_selection: None,
                },
                window,
                cx,
            );
            return;
        }
        if let Some((index, inbound)) = hit_handle {
            let grab = if inbound {
                Grab::HandleIn
            } else {
                Grab::HandleOut
            };
            let pivot = path.size();
            self.begin_point_drag(
                PointDragSpec {
                    id,
                    contour,
                    index,
                    grab,
                    pivot,
                    start_screen: screen,
                    start_local: Vec2::ZERO,
                    originals: Vec::new(),
                    path,
                    key_candidate: None,
                    cancel_selection: None,
                },
                window,
                cx,
            );
            return;
        }
        if self.try_begin_point_transform_fill_drag(
            id,
            &path,
            transform,
            &outline,
            prefer,
            screen,
            world,
            pointer.shift,
            window,
            cx,
        ) {
            return;
        }
        let ctrl = window.modifiers().control || window.modifiers().platform;
        let mode = if ctrl {
            PointMarqueeMode::Subtract
        } else if pointer.shift {
            PointMarqueeMode::Add
        } else {
            PointMarqueeMode::Replace
        };
        self.drag = Some(Drag::PointMarquee {
            anchor: screen,
            current: screen,
            mode,
            previous: self.path_edit.points.clone(),
        });
        self.ensure_drag_poll(window, cx);
        cx.notify();
    }

    pub(super) fn apply_point_marquee(
        &mut self,
        anchor: Vec2,
        current: Vec2,
        mode: PointMarqueeMode,
        previous: Vec<PathPointRef>,
    ) {
        let Some((_, path, transform)) = self.selected_path() else {
            return;
        };
        let viewport = self.session.context().viewport();
        let outline = path_outline(viewport, transform, &path, path.size());
        let left = anchor.x.min(current.x);
        let right = anchor.x.max(current.x);
        let top = anchor.y.min(current.y);
        let bottom = anchor.y.max(current.y);
        let hits = point_marquee_hits(&outline, left, right, top, bottom);
        let next = match mode {
            PointMarqueeMode::Replace => hits,
            PointMarqueeMode::Add => {
                let mut next = previous;
                for hit in hits {
                    if !next.contains(&hit) {
                        next.push(hit);
                    }
                }
                next
            }
            PointMarqueeMode::Subtract => previous
                .into_iter()
                .filter(|point| !hits.contains(point))
                .collect(),
        };
        if let Some(point) = next.last()
            && point.contour != self.path_edit.active_contour
        {
            self.path_edit.active_contour = point.contour;
            self.path_edit.round = None;
            self.path_edit.round_open = false;
        }
        self.path_edit.points = next;
        self.path_edit.sync_key_point();
    }

    pub(super) fn pen_edit_click(
        &mut self,
        pointer: CanvasPointer,
        world: Vec2,
        control: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let screen = Vec2::new(pointer.position.x.as_f32(), pointer.position.y.as_f32());
        match self.path_edit.tool {
            PathEditTool::AddPoint => {
                if self.path_edit.pen.is_some() {
                    self.pen_down(pointer, world, control, window, cx);
                    return;
                }
                if let Some(attach) = self.hit_open_endpoint(screen)
                    && let Some((id, path, _)) = self.selected_path()
                    && attach.id == id
                {
                    let len = path.contour_points(attach.contour).len();
                    let idx = match attach.end {
                        PenAttachEnd::Start => 0,
                        PenAttachEnd::End => len.saturating_sub(1),
                    };
                    self.path_edit.active_contour = attach.contour;
                    self.path_edit.points = vec![PathPointRef {
                        contour: attach.contour,
                        index: idx,
                    }];
                    self.path_edit.sync_key_point();
                    self.path_edit.hover_insert = None;
                    self.path_edit.hover_continue_cursor = None;
                    self.begin_snap(&[attach.id]);
                    let start_anchor = self
                        .attach_endpoints_world(attach)
                        .map(|(s, _, _)| s.anchor);
                    let draft = PenDraft {
                        points: Vec::new(),
                        cursor: start_anchor,
                        drag: Some(PenDrag::AttachHandle {
                            start_screen: screen,
                            pulled: false,
                        }),
                        attach: Some(attach),
                        attach_handle_out: None,
                        close_handle_in: None,
                        redo: Vec::new(),
                        close_hover: false,
                    };
                    self.arm_pen(draft, window, cx);
                    return;
                }
                if let Some(hit) = self.compute_insert_hit(screen, pointer.alt)
                    && let Some((id, mut path, transform)) = self.selected_path()
                {
                    self.path_edit.active_contour = hit.contour;
                    let pivot = path.size();
                    if path.split_segment_in(hit.contour, hit.segment, hit.t) {
                        let inserted = hit.segment + 1;
                        path.clear_handles_in(hit.contour, &[inserted]);
                        let previous_points = std::mem::replace(
                            &mut self.path_edit.points,
                            vec![PathPointRef {
                                contour: hit.contour,
                                index: inserted,
                            }],
                        );
                        self.path_edit.sync_key_point();
                        self.path_edit.hover_insert = None;
                        self.path_edit.hover_continue_cursor = None;
                        self.begin_point_drag(
                            PointDragSpec {
                                id,
                                contour: hit.contour,
                                index: inserted,
                                grab: Grab::InsertedHandle { pulled: None },
                                pivot,
                                start_screen: screen,
                                start_local: transform.unmap_point(world, pivot),
                                originals: Vec::new(),
                                path,
                                key_candidate: None,
                                cancel_selection: Some(previous_points),
                            },
                            window,
                            cx,
                        );
                    }
                    return;
                }
                if let Some((attach, start_world, _)) = self.selected_open_endpoint() {
                    self.path_edit.hover_insert = None;
                    self.path_edit.hover_continue_cursor = None;
                    self.path_edit.pen = Some(PenDraft {
                        points: Vec::new(),
                        cursor: Some(start_world.anchor),
                        drag: None,
                        attach: Some(attach),
                        attach_handle_out: None,
                        close_handle_in: None,
                        redo: Vec::new(),
                        close_hover: false,
                    });
                    self.pen_down(pointer, world, control, window, cx);
                }
            }
            PathEditTool::DeletePoint => self.delete_point_at(screen, cx),
            PathEditTool::MergePoint => self.merge_point_at(screen, cx),
            PathEditTool::CornerPoint => self.reshape_point_at(screen, false, cx),
            PathEditTool::CurvePoint => self.reshape_point_at(screen, true, cx),
            PathEditTool::RoundCorner => self.round_point_at(screen, world, window, cx),
            PathEditTool::Select => {}
        }
    }

    pub(super) fn selected_path(&self) -> Option<(ObjectId, VectorPath, Transform2D)> {
        let id = self.session.context().selection().active()?;
        let transform = self.session.document().object(id)?.transform();
        let Payload::Path(path) = self.session.document().object_payload(id)? else {
            return None;
        };
        Some((id, path, transform))
    }

    pub(super) fn delete_point_at(&mut self, screen: Vec2, cx: &mut Context<Self>) {
        let Some((id, path, transform)) = self.selected_path() else {
            return;
        };
        let prefer = self.active_contour_for(&path);
        let viewport = self.session.context().viewport();
        let outline = path_outline(viewport, transform, &path, path.size());
        let Some((contour, index)) = hit_any_outline_anchor(&outline, prefer, screen, ANCHOR_HIT)
        else {
            return;
        };
        self.path_edit.active_contour = contour;
        let hit = PathPointRef { contour, index };
        let selected = if self.path_edit.points.contains(&hit) && self.path_edit.points.len() > 1 {
            self.path_edit.points.clone()
        } else {
            vec![hit]
        };
        let refs = selected
            .into_iter()
            .map(|p| duckx_core::AnchorRef {
                contour: p.contour,
                anchor: p.index,
            })
            .collect();
        if self.delete_selected_path_points_exec(id, refs) {
            cx.notify();
        }
    }

    pub(super) fn confirm_pen(&mut self, cx: &mut Context<Self>) {
        if self.crop.is_open() {
            self.apply_crop(false, cx);
            return;
        }
        if self.polygon_pending.is_some() {
            self.apply_polygon_pending();
            cx.notify();
            return;
        }
        if self.path_edit.pen.is_some() {
            self.commit_pen(false, cx);
        }
    }

    pub(super) fn delete_path_point(&mut self) -> bool {
        let Some(id) = self.session.context().selection().active() else {
            return false;
        };
        if self.path_edit.points.is_empty() {
            return false;
        }
        let refs = self.selected_anchor_refs();
        self.delete_selected_path_points_exec(id, refs)
    }

    pub(super) fn begin_point_drag(
        &mut self,
        spec: PointDragSpec,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_snap(&[spec.id]);
        self.drag = Some(Drag::Point(PointDrag {
            id: spec.id,
            contour: spec.contour,
            index: spec.index,
            grab: spec.grab,
            pivot: spec.pivot,
            path: spec.path,
            start_screen: spec.start_screen,
            start_local: spec.start_local,
            originals: spec.originals,
            key_candidate: spec.key_candidate,
            cancel_selection: spec.cancel_selection,
        }));
        self.ensure_drag_poll(window, cx);
        cx.notify();
    }
}

pub(super) struct PointDragSpec {
    pub(super) id: ObjectId,
    pub(super) contour: usize,
    pub(super) index: usize,
    pub(super) grab: Grab,
    pub(super) pivot: Vec2,
    pub(super) start_screen: Vec2,
    pub(super) start_local: Vec2,
    pub(super) originals: Vec<(PathPointRef, Vec2)>,
    pub(super) path: VectorPath,
    pub(super) key_candidate: Option<PathPointRef>,
    pub(super) cancel_selection: Option<Vec<PathPointRef>>,
}

impl Editor {
    pub(super) fn path_edit_overlay(
        &self,
        theme: &Theme,
        density: Density,
        _cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.session.context().mode() != EditorMode::EditPath {
            return None;
        }
        let id = self.session.context().selection().active()?;
        let (path, transform, pivot, active_contour) = if let Some(Drag::Point(drag)) = &self.drag {
            if drag.id != id {
                return None;
            }
            let transform = self.session.document().object(id)?.transform();
            (drag.path.clone(), transform, drag.pivot, drag.contour)
        } else if let Some(Drag::PointTransform(drag)) = &self.drag {
            if drag.id != id {
                return None;
            }
            let transform = self.session.document().object(id)?.transform();
            let c = self.active_contour_for(&drag.preview_path);
            (drag.preview_path.clone(), transform, drag.pivot, c)
        } else {
            let Payload::Path(path) = self.session.document().object_payload(id)? else {
                return None;
            };
            let transform = self.session.document().object(id)?.transform();
            let pivot = path.size();
            let c = self.active_contour_for(&path);
            (path, transform, pivot, c)
        };
        let viewport = self.session.context().viewport();
        let outline = path_outline(viewport, transform, &path, pivot);
        let selected = self.path_edit.points.clone();
        let active_key_point = self
            .path_edit
            .key_point
            .filter(|kp| selected.len() >= 2 && selected.contains(kp));
        let accent = to_hsla(theme.handle.handle_color);
        let muted_accent = to_hsla(theme.handle.handle_color.with_alpha(0.45));

        let mut guide_contours: Vec<(CanvasOutlineContour, bool)> = Vec::new();
        let mut stems: Vec<(Point<Pixels>, Point<Pixels>, bool)> = Vec::new();
        let mut handle_positions: Vec<(Point<Pixels>, bool)> = Vec::new();
        let mut anchor_positions: Vec<(Point<Pixels>, bool, bool)> = Vec::new();
        let mut key_point_screen: Option<Point<Pixels>> = None;

        for (contour_idx, contour) in outline.contours.into_iter().enumerate() {
            let is_active = contour_idx == active_contour;
            let len = contour.points.len();
            let close_target_index = self.path_edit.pen.as_ref().and_then(|pen| {
                if !pen.close_hover {
                    return None;
                }
                let attach = pen.attach?;
                if attach.id == id && attach.contour == contour_idx && len >= 3 {
                    Some(match attach.end {
                        PenAttachEnd::Start => len - 1,
                        PenAttachEnd::End => 0,
                    })
                } else {
                    None
                }
            });
            for (index, point) in contour.points.iter().enumerate() {
                let point_ref = PathPointRef {
                    contour: contour_idx,
                    index,
                };
                let selected_anchor =
                    selected.contains(&point_ref) || close_target_index == Some(index);
                if active_key_point == Some(point_ref) {
                    key_point_screen = Some(point.anchor);
                } else {
                    anchor_positions.push((point.anchor, selected_anchor, is_active));
                }
                for tip in [point.handle_in, point.handle_out].into_iter().flatten() {
                    stems.push((point.anchor, tip, is_active));
                    handle_positions.push((tip, is_active));
                }
            }
            guide_contours.push((contour, is_active));
        }

        let hover_insert = self.path_edit.hover_insert;
        let guide_layer = canvas(
            |bounds, _, _| bounds,
            move |bounds, _, window, _| {
                let origin = bounds.origin;
                for (contour, is_active) in &guide_contours {
                    let mut path = PathBuilder::stroke(px(1.0));
                    trace_contour_guide(&mut path, origin, contour);
                    if let Ok(built) = path.build() {
                        window.paint_path(built, if *is_active { accent } else { muted_accent });
                    }
                }
                for (from, to, is_active) in &stems {
                    let mut line = PathBuilder::stroke(px(1.0));
                    line.move_to(point(origin.x + from.x, origin.y + from.y));
                    line.line_to(point(origin.x + to.x, origin.y + to.y));
                    if let Ok(built) = line.build() {
                        window.paint_path(built, if *is_active { accent } else { muted_accent });
                    }
                }
                if let Some(hit) = hover_insert
                    && hit.snapped_center
                {
                    let arm = 5.0;
                    for (dx, dy) in [(arm, 0.0), (0.0, arm)] {
                        let mut cross = PathBuilder::stroke(px(1.5));
                        cross.move_to(point(
                            origin.x + px(hit.screen.x - dx),
                            origin.y + px(hit.screen.y - dy),
                        ));
                        cross.line_to(point(
                            origin.x + px(hit.screen.x + dx),
                            origin.y + px(hit.screen.y + dy),
                        ));
                        if let Ok(built) = cross.build() {
                            window.paint_path(built, accent);
                        }
                    }
                }
            },
        )
        .size_full();

        let mut layer = div().absolute().inset_0().child(guide_layer);
        // Paint inactive knobs first so the active contour stays on top.
        for (at, is_active) in handle_positions.iter().copied() {
            if !is_active {
                layer = layer.child(handle_knob(at, false, false, theme, density));
            }
        }
        for (at, is_selected, is_active) in anchor_positions.iter().copied() {
            if !is_active {
                layer = layer.child(handle_knob(at, true, is_selected, theme, density));
            }
        }
        for (at, is_active) in handle_positions {
            if is_active {
                layer = layer.child(handle_knob(at, false, false, theme, density));
            }
        }
        for (at, is_selected, is_active) in anchor_positions {
            if is_active {
                layer = layer.child(handle_knob(at, true, is_selected, theme, density));
            }
        }
        if let Some(hit) = hover_insert {
            layer = layer.child(handle_knob(
                point(px(hit.screen.x), px(hit.screen.y)),
                true,
                hit.snapped_center,
                theme,
                density,
            ));
        }
        if let Some(at) = key_point_screen {
            layer = layer.child(key_point_knob(at, theme));
        }
        if let Some(tbox) = self.point_transform_overlay(theme, density) {
            layer = layer.child(tbox);
        }
        Some(layer.into_any_element())
    }

    pub(crate) fn active_point_drag_bounds(&self, id: ObjectId) -> Option<Bounds<Pixels>> {
        let (path, pivot) = match &self.drag {
            Some(Drag::Point(drag)) if drag.id == id => (&drag.path, drag.pivot),
            Some(Drag::PointTransform(drag)) if drag.id == id => (&drag.preview_path, drag.pivot),
            _ => return None,
        };
        let transform = self.session.document().object(id)?.transform();
        let outline = path_outline(
            self.session.context().viewport(),
            transform,
            path,
            pivot,
        );
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut any = false;
        for pt in outline.contours.iter().flat_map(|c| c.points.iter()) {
            for p in [Some(pt.anchor), pt.handle_in, pt.handle_out]
                .into_iter()
                .flatten()
            {
                let x = p.x.as_f32();
                let y = p.y.as_f32();
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
                any = true;
            }
        }
        any.then(|| {
            Bounds::new(
                point(px(min_x), px(min_y)),
                size(px(max_x - min_x), px(max_y - min_y)),
            )
        })
    }

    /// Anchor squares and handle stems for the path that is still being drawn.
    pub(super) fn pen_overlay(
        &self,
        theme: &Theme,
        density: Density,
        _cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pen = self.path_edit.pen.as_ref()?;
        if pen.points.is_empty() && pen.attach_handle_out.is_none() && pen.close_handle_in.is_none()
        {
            return None;
        }
        let viewport = self.session.context().viewport();
        let mut segments = Vec::new();
        let mut knobs = Vec::new();
        if let Some(attach) = pen.attach
            && let Some((start_pt, opposite_pt, _)) = self.attach_endpoints_world(attach)
        {
            if let Some(handle) = pen.attach_handle_out {
                let anchor = screen_point(viewport.world_to_screen(start_pt.anchor));
                let tip = screen_point(viewport.world_to_screen(Vec2::new(
                    start_pt.anchor.x + handle.x,
                    start_pt.anchor.y + handle.y,
                )));
                segments.push((anchor, tip));
                knobs.push((tip, false, false));
            }
            if let Some(handle) = pen.close_handle_in {
                let anchor = screen_point(viewport.world_to_screen(opposite_pt.anchor));
                let tip = screen_point(viewport.world_to_screen(Vec2::new(
                    opposite_pt.anchor.x + handle.x,
                    opposite_pt.anchor.y + handle.y,
                )));
                segments.push((anchor, tip));
                knobs.push((tip, false, false));
            }
        }
        for (index, point) in pen.points.iter().enumerate() {
            let anchor = screen_point(viewport.world_to_screen(point.anchor));
            for handle in [point.handle_in, point.handle_out].into_iter().flatten() {
                let tip = screen_point(viewport.world_to_screen(Vec2::new(
                    point.anchor.x + handle.x,
                    point.anchor.y + handle.y,
                )));
                segments.push((anchor, tip));
                knobs.push((tip, false, false));
            }
            knobs.push((anchor, true, pen.close_hover && index == 0));
        }
        let accent = to_hsla(theme.handle.handle_color);
        let mut layer = div().absolute().inset_0().child(canvas(
            |bounds, _, _| bounds,
            move |bounds, _, window, _| {
                let origin = bounds.origin;
                for (from, to) in &segments {
                    let mut line = PathBuilder::stroke(px(1.0));
                    line.move_to(point(origin.x + from.x, origin.y + from.y));
                    line.line_to(point(origin.x + to.x, origin.y + to.y));
                    if let Ok(path) = line.build() {
                        window.paint_path(path, accent);
                    }
                }
            },
        ));
        for (at, _, selected) in knobs.iter().copied().filter(|(_, anchor, _)| !*anchor) {
            let handle = CanvasHandle::circle().selected(false).size(px(8.0));
            layer = layer.child(
                div()
                    .absolute()
                    .left(at.x - px(8.0))
                    .top(at.y - px(8.0))
                    .w(px(16.0))
                    .h(px(16.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(handle.theme(theme.clone()).density(density)),
            );
            let _ = selected;
        }
        for (at, _, selected) in knobs.into_iter().filter(|(_, anchor, _)| *anchor) {
            let handle = CanvasHandle::anchor(selected);
            layer = layer.child(
                div()
                    .absolute()
                    .left(at.x - px(8.0))
                    .top(at.y - px(8.0))
                    .w(px(16.0))
                    .h(px(16.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(handle.theme(theme.clone()).density(density)),
            );
        }
        Some(layer.into_any_element())
    }

    pub(super) fn draft_controls(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut children = Vec::new();
        if let Some(edit) = self.path_edit_overlay(theme, density, cx) {
            children.push(edit);
        }
        if let Some(pen) = self.pen_overlay(theme, density, cx) {
            children.push(pen);
        }
        if let Some(comic) = self.comic_edit_overlay(theme, density) {
            children.push(comic);
        }
        if children.is_empty() {
            None
        } else if children.len() == 1 {
            children.into_iter().next()
        } else {
            let mut layer = div().absolute().inset_0();
            for child in children {
                layer = layer.child(child);
            }
            Some(layer.into_any_element())
        }
    }

    pub(crate) fn edit_path_style(
        &mut self,
        cx: &mut Context<Self>,
        mut mutate: impl FnMut(&mut VectorPath),
    ) {
        if let Some(ids) = self.uniform_selected_ids(|payload| matches!(payload, Payload::Path(_)))
            && ids.len() > 1
        {
            let mut updates = Vec::new();
            for id in ids {
                let Some(Payload::Path(mut path)) = self.session.document().object_payload(id)
                else {
                    continue;
                };
                let before = path.clone();
                mutate(&mut path);
                if path != before {
                    updates.push((id, Payload::Path(path)));
                }
            }
            self.commit_style_updates(updates, true, cx);
            return;
        }
        let Some((id, mut path, _)) = self.selected_path() else {
            return;
        };
        mutate(&mut path);
        let _ = self.session.exec(SetPath {
            id,
            path,
            coalesce: true,
        });
        self.checkpoint_recent_style(id);
        cx.notify();
    }

    fn apply_reshape_points(
        &mut self,
        id: ObjectId,
        mut path: VectorPath,
        points: &[PathPointRef],
        curve: bool,
    ) {
        let mut by_contour: std::collections::BTreeMap<usize, Vec<usize>> =
            std::collections::BTreeMap::new();
        for point in points {
            by_contour
                .entry(point.contour)
                .or_default()
                .push(point.index);
        }
        let mut changed = false;
        for (contour, indexes) in by_contour {
            changed |= if curve {
                path.curve_handles_in(contour, &indexes)
            } else {
                path.clear_handles_in(contour, &indexes)
            };
        }
        if changed {
            let _ = self.session.exec(SetPath {
                id,
                path,
                coalesce: false,
            });
        }
    }

    pub(crate) fn reshape_points(&mut self, cx: &mut Context<Self>, curve: bool) {
        let Some((id, path, _)) = self.selected_path() else {
            return;
        };
        let points = self.path_edit.points.clone();
        self.apply_reshape_points(id, path, &points, curve);
        self.path_edit.tool = PathEditTool::Select;
        self.path_edit.show_transform_handles = false;
        self.path_edit.round = None;
        cx.notify();
    }

    pub(super) fn reshape_point_at(&mut self, screen: Vec2, curve: bool, cx: &mut Context<Self>) {
        let Some((id, path, transform)) = self.selected_path() else {
            return;
        };
        let prefer = self.active_contour_for(&path);
        let viewport = self.session.context().viewport();
        let outline = path_outline(viewport, transform, &path, path.size());
        let Some((contour, index)) = hit_any_outline_anchor(&outline, prefer, screen, ANCHOR_HIT)
        else {
            return;
        };
        self.path_edit.active_contour = contour;
        let hit = PathPointRef { contour, index };
        let targets = if self.path_edit.points.contains(&hit) && self.path_edit.points.len() > 1 {
            self.path_edit.points.clone()
        } else {
            self.path_edit.points = vec![hit];
            self.path_edit.sync_key_point();
            vec![hit]
        };
        self.apply_reshape_points(id, path, &targets, curve);
        self.path_edit.round = None;
        self.path_edit.round_open = false;
        cx.notify();
    }

    pub(super) fn round_point_at(
        &mut self,
        screen: Vec2,
        world: Vec2,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((id, path, transform)) = self.selected_path() else {
            return;
        };
        let prefer = self.active_contour_for(&path);
        let viewport = self.session.context().viewport();
        let outline = path_outline(viewport, transform, &path, path.size());
        let Some((contour, index)) = hit_any_outline_anchor(&outline, prefer, screen, ANCHOR_HIT)
        else {
            self.path_edit.round_open = false;
            cx.notify();
            return;
        };
        self.path_edit.active_contour = contour;
        let hit = PathPointRef { contour, index };
        let indexes = {
            let on_contour = indexes_on_contour(&self.path_edit.points, contour);
            if self.path_edit.points.contains(&hit) && on_contour.len() > 1 {
                on_contour
            } else {
                vec![index]
            }
        };
        self.path_edit.round = Some(RoundBase {
            id,
            contour,
            transform,
            path: path.clone(),
            indexes: indexes.clone(),
        });
        self.path_edit.round_radius = 0.0;
        self.path_edit.round_open = false;
        self.path_edit.points = indexes
            .iter()
            .map(|&index| PathPointRef { contour, index })
            .collect();
        self.path_edit.sync_key_point();
        self.drag = Some(Drag::Round {
            id,
            indexes,
            primary: index,
            start_local: transform.unmap_point(world, path.size()),
        });
        self.ensure_drag_poll(window, cx);
        cx.notify();
    }

    pub(super) fn drag_round(
        &mut self,
        id: ObjectId,
        indexes: Vec<usize>,
        primary: usize,
        start_local: Vec2,
        world: Vec2,
        cx: &mut Context<Self>,
    ) {
        let radius = {
            let Some(base) = self.path_edit.round.as_ref() else {
                return;
            };
            let current = base.transform.unmap_point(world, base.path.size());
            let distance = (current.x - start_local.x).hypot(current.y - start_local.y);
            corner_drag_radius(&base.path, base.contour, primary, distance)
        };
        self.path_edit.round_radius = radius;
        self.apply_round(id, indexes, cx);
    }

    pub(crate) fn apply_round(
        &mut self,
        id: ObjectId,
        indexes: Vec<usize>,
        cx: &mut Context<Self>,
    ) {
        let Some((current_id, current, current_transform)) = self.selected_path() else {
            return;
        };
        if current_id != id || indexes.is_empty() {
            return;
        }
        let contour = self.active_contour_for(&current);
        let (base, target_contour, base_transform) =
            if self.path_edit.round.as_ref().is_some_and(|round| {
                round.id == id && round.contour == contour && round.indexes == indexes
            }) {
                let r = self.path_edit.round.as_ref().unwrap();
                (r.path.clone(), r.contour, r.transform)
            } else {
                self.path_edit.round = Some(RoundBase {
                    id,
                    contour,
                    transform: current_transform,
                    path: current.clone(),
                    indexes: indexes.clone(),
                });
                (current, contour, current_transform)
            };
        let base_size = base.size();
        let mut path = base.clone();
        let rounded = path
            .round_corners_in(target_contour, &indexes, self.path_edit.round_radius)
            .unwrap_or_else(|| {
                path = base;
                indexes.clone()
            });
        self.path_edit.points = rounded
            .into_iter()
            .map(|index| PathPointRef {
                contour: target_contour,
                index,
            })
            .collect();
        self.path_edit.sync_key_point();
        let _ = self.session.exec(SetPathFromBase {
            id,
            path,
            base_size,
            base_transform,
            coalesce: true,
        });
        cx.notify();
    }

    /// Pathfinder-eligible selection: 2+ paths, or one compound path (contour inputs).
    /// Mixed non-path selections return `None`.
    pub(crate) fn pathfinder_ids(&self) -> Option<Vec<ObjectId>> {
        let ids = self.uniform_selected_ids(|payload| matches!(payload, Payload::Path(_)))?;
        if ids.len() >= 2 {
            return Some(ids);
        }
        if ids.len() == 1 {
            let Payload::Path(path) = self.session.document().object_payload(ids[0])? else {
                return None;
            };
            if path.is_compound() {
                return Some(ids);
            }
        }
        None
    }

    pub(crate) fn apply_pathfinder(&mut self, op: PathfinderOp, cx: &mut Context<Self>) {
        let Some(ids) = self.pathfinder_ids() else {
            return;
        };
        if self
            .session
            .exec(duckx_core::PathfinderApply { op, ids })
            .is_done()
        {
            self.path_edit.reset();
            cx.notify();
        } else {
            self.show_toast(SnackbarKind::Warning, "Couldn't apply pathfinder", cx);
        }
    }

    /// Single Pathfinder ObjectBar control: one trigger, all ops in a popover.
    pub(crate) fn pathfinder_item(&self, cx: &mut Context<Self>) -> ObjectBarItem {
        let view = cx.entity();
        let open = self.path_edit.pathfinder_more_open;
        let multi = self.pathfinder_ids().is_some();
        let mut trigger = ObjectBarItem::icon_button("pathfinder-trigger", "layers-union")
            .selected(open)
            .on_click({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        let opening = !this.path_edit.pathfinder_more_open;
                        this.close_transient_popovers();
                        this.path_edit.pathfinder_more_open = opening;
                        cx.notify();
                    });
                }
            });
        if !open {
            trigger = trigger.tooltip("Pathfinder");
        }
        ObjectBarItem::popover_for("pathfinder", trigger)
            .open(open)
            .placement(PopoverPlacement::BottomLeft)
            .frame(Frame::medium().row().align_center())
            .on_close({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        if this.path_edit.pathfinder_more_open {
                            this.path_edit.pathfinder_more_open = false;
                            cx.notify();
                        }
                    });
                }
            })
            .content(move |theme, density| pathfinder_popover_row(view, multi, theme, density))
            .into()
    }

    pub(crate) fn apply_outline_stroke(&mut self, cx: &mut Context<Self>) {
        let Some(ids) = self.uniform_selected_ids(|payload| matches!(payload, Payload::Path(_)))
        else {
            return;
        };
        if self
            .session
            .exec(duckx_core::OutlineStroke { ids })
            .is_done()
        {
            self.path_edit.reset();
            cx.notify();
        } else {
            self.show_toast(SnackbarKind::Warning, "Couldn't outline stroke", cx);
        }
    }

    pub(super) fn pathfinder_menu_item(&self) -> Option<ContextMenuItem> {
        // Show Pathfinder whenever the selection is path-only; ops enable for multi or compound.
        self.uniform_selected_ids(|payload| matches!(payload, Payload::Path(_)))?;
        let enabled = self.pathfinder_ids().is_some();
        let mut children: Vec<ContextMenuItem> = PATHFINDER_COMMANDS
            .iter()
            .map(|cmd| {
                ContextMenuItem::action(cmd.id, cmd.label)
                    .with_icon(cmd.icon)
                    .disabled(!enabled)
            })
            .collect();
        children.push(ContextMenuItem::Separator);
        children.extend(PATHFINDER_EXTRA_COMMANDS.iter().map(|cmd| {
            ContextMenuItem::action(cmd.id, cmd.label)
                .with_icon(cmd.icon)
                .disabled(!enabled)
        }));
        children.push(
            ContextMenuItem::action(OUTLINE_STROKE_ID, "Outline Stroke").with_icon("vector-spline"),
        );
        Some(
            ContextMenuItem::action("pathfinder", "Pathfinder")
                .with_icon("slice")
                .with_submenu(children),
        )
    }

    pub(crate) fn make_compound_selection(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<ObjectId> = self.session.selection().iter().collect();
        if self
            .session
            .exec(duckx_core::MakeCompoundPath {
                ids,
                fill_rule: duckx_core::FillRule::EvenOdd,
            })
            .is_done()
        {
            self.path_edit.reset();
            cx.notify();
        }
    }

    pub(crate) fn release_active_compound(&mut self, id: ObjectId, cx: &mut Context<Self>) {
        if self
            .session
            .exec(duckx_core::ReleaseCompoundPath { id })
            .is_done()
        {
            self.exit_path_edit();
            cx.notify();
        }
    }

    pub(crate) fn toggle_active_path_fill_rule(&mut self, id: ObjectId, cx: &mut Context<Self>) {
        let Some(Payload::Path(path)) = self.session.document().object_payload(id) else {
            return;
        };
        let next = match path.fill_rule() {
            duckx_core::FillRule::EvenOdd => duckx_core::FillRule::NonZero,
            duckx_core::FillRule::NonZero => duckx_core::FillRule::EvenOdd,
        };
        if self
            .session
            .exec(duckx_core::SetPathFillRule {
                id,
                fill_rule: next,
            })
            .is_done()
        {
            cx.notify();
        }
    }

    pub(super) fn path_layer_overlay(
        &self,
        viewport: Size<Pixels>,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.path_edit.layer_open || self.session.context().mode() != EditorMode::EditPath {
            return None;
        }
        let (_, path, _) = self.selected_path()?;
        let count = path.contour_count();
        if count == 0 {
            return None;
        }
        let view = cx.entity();
        let active = self.active_contour_for(&path);
        let geometry = self.path_edit.layer_geometry.unwrap_or_else(|| {
            initial_path_layer_geometry(viewport, density, self.chrome.assets_open)
        });

        let mut rows = Frame::medium()
            .transparent()
            .theme(theme.clone())
            .density(density);
        for contour in 0..count {
            let points = path.contour_points(contour).len();
            let closed = path.contour_closed(contour);
            let selected = contour == active;
            let label = format!(
                "Path {} · {} pts{}",
                contour + 1,
                points,
                if closed { " · closed" } else { " · open" }
            );
            let btn = Button::new(label)
                .id(SharedString::from(format!("path-layer-{contour}")))
                .small()
                .ghost()
                .selected(selected)
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.select_path_contour(contour);
                            cx.notify();
                        });
                    }
                })
                .theme(theme.clone())
                .density(density);
            rows = rows.child(
                Row::new()
                    .fill()
                    .theme(theme.clone())
                    .density(density)
                    .child(btn),
            );
        }

        let scroll_body = div()
            .relative()
            .w_full()
            .overflow_hidden()
            .child(
                div()
                    .id("path-layer-scroll")
                    .w_full()
                    .max_h(px(280.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.path_edit.layer_scroll)
                    .on_scroll(|_, window, cx| {
                        cx.stop_propagation();
                        window.refresh();
                    })
                    .child(
                        Column::new()
                            .fill()
                            .gap_small()
                            .theme(theme.clone())
                            .density(density)
                            .child(rows),
                    ),
            )
            .child(
                gpui_duckx::ScrollEdgeFade::vertical(&self.path_edit.layer_scroll)
                    .surface(gpui_duckx::SurfaceKind::Modal)
                    .theme(theme.clone())
                    .density(density),
            );

        Some(
            Modal::new("Path Layers")
                .id("path-layer-picker")
                .icon("stack-2")
                .floating(geometry)
                .resizable(true)
                .on_geometry_change({
                    let view = view.clone();
                    move |geometry, _, cx| {
                        view.update(cx, |this, cx| {
                            this.path_edit.layer_geometry = Some(geometry);
                            cx.notify();
                        });
                    }
                })
                .on_close({
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.path_edit.layer_open = false;
                            cx.notify();
                        });
                    }
                })
                .child(scroll_body)
                .theme(theme.clone())
                .density(density)
                .into_any_element(),
        )
    }
}

/// Right-edge placement: vertically centered, left of the Assets reopen button
/// (`padding + button + padding`) or Assets panel (`panel width + padding`).
fn initial_path_layer_geometry(
    viewport: Size<Pixels>,
    density: Density,
    assets_open: bool,
) -> ModalGeometry {
    let preferred = size(px(280.0), px(360.0));
    let min_size = size(px(220.0), px(200.0));
    let pad = px(chrome_layout::CHROME_GAP);
    let right_inset = if assets_open {
        px(chrome_layout::ASSETS_PANEL_WIDTH) + pad
    } else {
        pad + px(density.sizes().button_sm) + pad
    };
    let min_w = min_size.width.max(px(1.0));
    let min_h = min_size.height.max(px(1.0));
    let max_w = (viewport.width - right_inset - pad).max(min_w);
    let max_h = (viewport.height - pad * 2.0).max(min_h);
    let modal_size = size(
        preferred.width.clamp(min_w, max_w),
        preferred.height.clamp(min_h, max_h),
    );
    let position = point(
        (viewport.width - modal_size.width - right_inset).max(px(0.0)),
        ((viewport.height - modal_size.height) * 0.5).max(px(0.0)),
    );
    ModalGeometry::new(position, modal_size).min_size(size(min_w, min_h))
}

/// Prefer `prefer` contour when distances tie; otherwise nearest hit across all contours.
fn hit_edit_target(
    outline: &CanvasOutline,
    prefer: usize,
    screen: Vec2,
) -> (usize, Option<(usize, bool)>, Option<usize>) {
    let mut best_handle: Option<(usize, usize, bool, f32)> = None;
    let mut best_anchor: Option<(usize, usize, f32)> = None;
    for contour in 0..outline.contours.len() {
        if let Some((index, inbound)) = hit_outline_handle(outline, contour, screen) {
            let tip = &outline.contours[contour].points[index];
            let at = if inbound {
                tip.handle_in
            } else {
                tip.handle_out
            };
            if let Some(at) = at {
                let dist = (at.x.as_f32() - screen.x).hypot(at.y.as_f32() - screen.y);
                let take = match best_handle {
                    None => true,
                    Some((best_c, _, _, best_d)) => {
                        dist < best_d - f32::EPSILON
                            || ((dist - best_d).abs() <= f32::EPSILON
                                && best_c != prefer
                                && contour == prefer)
                    }
                };
                if take {
                    best_handle = Some((contour, index, inbound, dist));
                }
            }
        }
        if let Some(index) = hit_outline_anchor(outline, contour, screen, ANCHOR_HIT) {
            let at = px_vec(outline.contours[contour].points[index].anchor);
            let dist = (at.x - screen.x).hypot(at.y - screen.y);
            let take = match best_anchor {
                None => true,
                Some((best_c, _, best_d)) => {
                    dist < best_d - f32::EPSILON
                        || ((dist - best_d).abs() <= f32::EPSILON
                            && best_c != prefer
                            && contour == prefer)
                }
            };
            if take {
                best_anchor = Some((contour, index, dist));
            }
        }
    }
    // Prefer anchors whenever both fall in range — short Bezier arms otherwise steal the drag.
    if let Some((contour, index, _)) = best_anchor {
        return (contour, None, Some(index));
    }
    if let Some((contour, index, inbound, _)) = best_handle {
        return (contour, Some((index, inbound)), None);
    }
    (
        prefer.min(outline.contours.len().saturating_sub(1)),
        None,
        None,
    )
}

pub(super) fn hit_any_outline_anchor(
    outline: &CanvasOutline,
    prefer: usize,
    screen: Vec2,
    radius: f32,
) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize, f32)> = None;
    for contour in 0..outline.contours.len() {
        let Some(index) = hit_outline_anchor(outline, contour, screen, radius) else {
            continue;
        };
        let at = px_vec(outline.contours[contour].points[index].anchor);
        let dist = (at.x - screen.x).hypot(at.y - screen.y);
        let take = match best {
            None => true,
            Some((best_c, _, best_d)) => {
                dist < best_d - f32::EPSILON
                    || ((dist - best_d).abs() <= f32::EPSILON
                        && best_c != prefer
                        && contour == prefer)
            }
        };
        if take {
            best = Some((contour, index, dist));
        }
    }
    best.map(|(c, i, _)| (c, i))
}

pub(super) fn hit_any_outline_segment(
    outline: &CanvasOutline,
    prefer: usize,
    screen: Vec2,
) -> Option<(usize, usize, f32)> {
    let mut best: Option<(usize, usize, f32, f32)> = None;
    for contour in 0..outline.contours.len() {
        let Some((index, t)) = hit_outline_segment(outline, contour, screen) else {
            continue;
        };
        // Approximate distance via the chosen segment's sample at t isn't exposed;
        // fall back to preferring the active contour, then first hit order.
        let dist = if contour == prefer {
            0.0
        } else {
            1.0 + contour as f32
        };
        let take = match best {
            None => true,
            Some((_, _, _, best_d)) => dist < best_d,
        };
        if take {
            best = Some((contour, index, t, dist));
        }
    }
    best.map(|(c, i, t, _)| (c, i, t))
}

fn pathfinder_popover_row(
    view: gpui::Entity<Editor>,
    multi: bool,
    theme: &Theme,
    density: Density,
) -> AnyElement {
    let op_btn = |cmd: &PathfinderCommand, enabled: bool| {
        let op = cmd.op;
        let view = view.clone();
        Button::icon_square(cmd.icon)
            .id(cmd.id)
            .small()
            .tooltip(cmd.label)
            .disabled(!enabled)
            .on_click(move |_, cx| {
                view.update(cx, |this, cx| {
                    this.path_edit.pathfinder_more_open = false;
                    this.apply_pathfinder(op, cx);
                });
            })
            .theme(theme.clone())
            .density(density)
    };

    let mut row = Row::new()
        .gap_small()
        .align_center(true)
        .theme(theme.clone())
        .density(density);
    for cmd in PATHFINDER_COMMANDS {
        row = row.child(op_btn(cmd, multi));
    }
    row = row.child(
        Divider::vertical()
            .length(px(density.sizes().chip))
            .theme(theme.clone()),
    );
    for cmd in PATHFINDER_EXTRA_COMMANDS {
        row = row.child(op_btn(cmd, multi));
    }
    let view = view.clone();
    row = row.child(
        Button::icon_square("vector-spline")
            .id(OUTLINE_STROKE_ID)
            .small()
            .tooltip("Outline Stroke")
            .on_click(move |_, cx| {
                view.update(cx, |this, cx| {
                    this.path_edit.pathfinder_more_open = false;
                    this.apply_outline_stroke(cx);
                });
            })
            .theme(theme.clone())
            .density(density),
    );
    row.into_any_element()
}

fn trace_contour_guide(
    path: &mut PathBuilder,
    origin: Point<Pixels>,
    contour: &CanvasOutlineContour,
) {
    if contour.points.len() < 2 {
        return;
    }
    let at = |p: Point<Pixels>| point(origin.x + p.x, origin.y + p.y);
    path.move_to(at(contour.points[0].anchor));
    let count = contour.points.len();
    let segments = if contour.closed {
        count
    } else {
        count.saturating_sub(1)
    };
    for index in 0..segments {
        let current = &contour.points[index];
        let next = &contour.points[(index + 1) % count];
        let to = at(next.anchor);
        if current.handle_out.is_none() && next.handle_in.is_none() {
            path.line_to(to);
        } else {
            let control_out = at(current.handle_out.unwrap_or(current.anchor));
            let control_in = at(next.handle_in.unwrap_or(next.anchor));
            path.cubic_bezier_to(to, control_out, control_in);
        }
    }
    if contour.closed {
        path.close();
    }
}

#[cfg(test)]
mod tests {
    use super::{PATHFINDER_COMMANDS, pathfinder_command};
    use duckx_core::PathfinderOp;

    #[test]
    fn pathfinder_menu_ids_map_to_stage_2a_ops() {
        let rows: Vec<_> = PATHFINDER_COMMANDS
            .iter()
            .map(|cmd| {
                let resolved = pathfinder_command(cmd.id).expect("id resolves");
                assert_eq!(super::pathfinder_op(cmd.id), Some(cmd.op));
                (resolved.id, resolved.icon, resolved.label, resolved.op)
            })
            .collect();
        assert_eq!(
            rows,
            vec![
                (
                    "pathfinder_unite",
                    "layers-union",
                    "Unite",
                    PathfinderOp::Unite
                ),
                (
                    "pathfinder_subtract",
                    "layers-subtract",
                    "Subtract",
                    PathfinderOp::Subtract
                ),
                (
                    "pathfinder_intersect",
                    "layers-intersect",
                    "Intersect",
                    PathfinderOp::Intersect
                ),
                (
                    "pathfinder_exclude",
                    "layers-difference",
                    "Exclude",
                    PathfinderOp::Exclude
                ),
                (
                    "pathfinder_divide",
                    "divide",
                    "Divide",
                    PathfinderOp::Divide
                ),
            ]
        );
        assert!(pathfinder_command("pathfinder").is_none());
        assert!(pathfinder_command("layers-union").is_none());
        assert_eq!(
            super::PATHFINDER_EXTRA_COMMANDS
                .iter()
                .map(|cmd| (cmd.id, cmd.icon, cmd.op))
                .collect::<Vec<_>>(),
            vec![
                ("pathfinder_trim", "cut", PathfinderOp::Trim),
                ("pathfinder_merge", "arrow-merge", PathfinderOp::Merge),
                ("pathfinder_crop", "crop", PathfinderOp::Crop),
            ]
        );
        assert!(pathfinder_command(super::OUTLINE_STROKE_ID).is_none());
        for cmd in super::PATHFINDER_EXTRA_COMMANDS {
            assert_eq!(super::pathfinder_op(cmd.id), Some(cmd.op));
        }
    }

    #[test]
    fn inserted_handle_drag_stays_corner_on_click_and_pulls_symmetric_handles_on_drag() {
        use super::super::{CLICK_PX, GestureKeys, Grab, PointDrag, apply_point};
        use duckx_core::{ObjectId, PathPoint, Transform2D, Vec2, VectorPath};

        let mut path = VectorPath::try_new(
            vec![
                PathPoint::corner(Vec2::new(0.0, 0.0)),
                PathPoint::corner(Vec2::new(100.0, 0.0)),
            ],
            false,
        )
        .unwrap();
        assert!(path.split_segment_in(0, 0, 0.5));
        assert!(!path.clear_handles_in(0, &[1]));
        let inserted_pt = &path.contour_points(0)[1];
        assert_eq!(inserted_pt.handle_in, None);
        assert_eq!(inserted_pt.handle_out, None);

        let pivot = path.size();
        let make_drag = |path: VectorPath| PointDrag {
            id: ObjectId::from_parts(1, 1).unwrap(),
            contour: 0,
            index: 1,
            grab: Grab::InsertedHandle { pulled: None },
            pivot,
            path,
            start_screen: Vec2::new(50.0, 0.0),
            start_local: Vec2::new(50.0, 0.0),
            originals: Vec::new(),
            key_candidate: None,
            cancel_selection: None,
        };

        let idle_keys = GestureKeys::default();
        let mut drag = make_drag(path.clone());
        apply_point(
            &mut drag,
            Vec2::new(50.0 + CLICK_PX * 0.5, 0.0),
            Vec2::new(50.0 + CLICK_PX * 0.5, 0.0),
            Transform2D::default(),
            idle_keys,
        );
        assert!(matches!(drag.grab, Grab::InsertedHandle { pulled: None }));
        let pt = &drag.path.contour_points(0)[1];
        assert_eq!(pt.handle_in, None);
        assert_eq!(pt.handle_out, None);

        // Drag forward along the segment (+x) => HandleOut follows cursor, HandleIn mirrors.
        apply_point(
            &mut drag,
            Vec2::new(50.0 + CLICK_PX + 10.0, 12.0),
            Vec2::new(65.0, 12.0),
            Transform2D::default(),
            idle_keys,
        );
        assert!(matches!(
            drag.grab,
            Grab::InsertedHandle {
                pulled: Some(false)
            }
        ));
        let pt = &drag.path.contour_points(0)[1];
        assert_eq!(pt.handle_out, Some(Vec2::new(15.0, 12.0)));
        assert_eq!(pt.handle_in, Some(Vec2::new(-15.0, -12.0)));

        // Dragging back inside CLICK_PX retracts both handles back to None.
        apply_point(
            &mut drag,
            Vec2::new(51.0, 0.0),
            Vec2::new(51.0, 0.0),
            Transform2D::default(),
            idle_keys,
        );
        let pt = &drag.path.contour_points(0)[1];
        assert_eq!(pt.handle_in, None);
        assert_eq!(pt.handle_out, None);

        // Starting backward along the segment (-x) locks HandleIn to the cursor without twisting.
        let mut reverse_drag = make_drag(path);
        apply_point(
            &mut reverse_drag,
            Vec2::new(50.0 - (CLICK_PX + 10.0), 8.0),
            Vec2::new(35.0, 8.0),
            Transform2D::default(),
            idle_keys,
        );
        assert!(matches!(
            reverse_drag.grab,
            Grab::InsertedHandle { pulled: Some(true) }
        ));
        let pt = &reverse_drag.path.contour_points(0)[1];
        assert_eq!(pt.handle_in, Some(Vec2::new(-15.0, 8.0)));
        assert_eq!(pt.handle_out, Some(Vec2::new(15.0, -8.0)));
    }
}
