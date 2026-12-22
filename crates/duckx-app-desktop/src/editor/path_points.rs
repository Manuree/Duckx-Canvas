//! Path point merging, point alignment/distribution, continuation from open endpoints,
//! and hover insert / edge-center preview helpers.

use duckx_core::{AlignKind, AlignPathPoints, AnchorRef, DistributeKind, DistributePathPoints, MergePathPoints};

use super::path_edit::{hit_any_outline_anchor, hit_any_outline_segment};
use super::*;

impl Editor {
    pub(crate) fn selected_anchor_refs(&self) -> Vec<AnchorRef> {
        self.path_edit
            .points
            .iter()
            .map(|p| AnchorRef {
                contour: p.contour,
                anchor: p.index,
            })
            .collect()
    }

    pub(crate) fn can_merge_selected_path_points(&self) -> bool {
        let Some((_, path, _)) = self.selected_path() else {
            return false;
        };
        let refs = self.selected_anchor_refs();
        path.can_merge_anchors(&refs)
    }

    pub(crate) fn merge_selected_path_points(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((id, _, _)) = self.selected_path() else {
            return false;
        };
        let points = self.selected_anchor_refs();
        match self.session.exec(MergePathPoints { id, points }) {
            OpResult::Done(merged) => {
                self.path_edit.points = merged
                    .iter()
                    .map(|a| PathPointRef {
                        contour: a.contour,
                        index: a.anchor,
                    })
                    .collect();
                self.path_edit.sync_key_point();
                if let Some(first) = merged.first() {
                    self.path_edit.active_contour = first.contour;
                }
                self.path_edit.round = None;
                self.path_edit.round_open = false;
                self.path_edit.hover_insert = None;
                self.path_edit.hover_continue_cursor = None;
                cx.notify();
                true
            }
            OpResult::Rejected(_) => {
                self.show_toast(
                    SnackbarKind::Warning,
                    "Select adjacent points or two open endpoints to merge",
                    cx,
                );
                false
            }
        }
    }

    pub(crate) fn merge_point_at(&mut self, screen: Vec2, cx: &mut Context<Self>) {
        let Some((id, path, transform)) = self.selected_path() else {
            return;
        };
        let prefer = self.active_contour_for(&path);
        let viewport = self.session.context().viewport();
        let outline = path_outline(viewport, transform, &path, path.size());
        let Some((contour, index)) = hit_any_outline_anchor(&outline, prefer, screen, ANCHOR_HIT)
        else {
            if !self.path_edit.points.is_empty() {
                self.path_edit.points.clear();
                cx.notify();
            }
            return;
        };
        self.path_edit.active_contour = contour;
        let hit = PathPointRef { contour, index };
        if self.path_edit.points.is_empty() || self.path_edit.points == vec![hit] {
            self.path_edit.points = vec![hit];
            self.path_edit.sync_key_point();
            cx.notify();
            return;
        }
        let mut candidate_refs = self.selected_anchor_refs();
        let hit_ref = AnchorRef {
            contour: hit.contour,
            anchor: hit.index,
        };
        if !candidate_refs.contains(&hit_ref) {
            candidate_refs.push(hit_ref);
        }
        if path.can_merge_anchors(&candidate_refs)
            && let OpResult::Done(merged) = self.session.exec(MergePathPoints {
                id,
                points: candidate_refs,
            })
        {
            self.path_edit.points = merged
                .iter()
                .map(|a| PathPointRef {
                    contour: a.contour,
                    index: a.anchor,
                })
                .collect();
            self.path_edit.sync_key_point();
            if let Some(first) = merged.first() {
                self.path_edit.active_contour = first.contour;
            }
            self.path_edit.round = None;
            self.path_edit.round_open = false;
            cx.notify();
            return;
        }
        self.path_edit.points = vec![hit];
        self.path_edit.sync_key_point();
        self.show_toast(
            SnackbarKind::Info,
            "Select an adjacent point or matching open endpoint to merge",
            cx,
        );
        cx.notify();
    }

    pub(crate) fn align_selected_path_points(&mut self, kind: AlignKind, cx: &mut Context<Self>) {
        let Some((id, _, _)) = self.selected_path() else {
            return;
        };
        let points = self.selected_anchor_refs();
        let key_point = self
            .path_edit
            .key_point
            .filter(|kp| self.path_edit.points.len() >= 2 && self.path_edit.points.contains(kp))
            .map(|kp| AnchorRef {
                contour: kp.contour,
                anchor: kp.index,
            });
        if self
            .session
            .exec(AlignPathPoints {
                id,
                points,
                kind,
                key_point,
            })
            .is_done()
        {
            self.path_edit.round = None;
            self.path_edit.round_open = false;
            cx.notify();
        }
    }

    pub(crate) fn distribute_selected_path_points(
        &mut self,
        kind: DistributeKind,
        cx: &mut Context<Self>,
    ) {
        let Some((id, _, _)) = self.selected_path() else {
            return;
        };
        let points = self.selected_anchor_refs();
        if self
            .session
            .exec(DistributePathPoints { id, points, kind })
            .is_done()
        {
            self.path_edit.round = None;
            self.path_edit.round_open = false;
            cx.notify();
        }
    }

    pub(super) fn handle_path_edit_shortcuts(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.session.context().mode() != EditorMode::EditPath {
            return false;
        }
        if self.inline_edit.target.is_some()
            || self.session.active_modal().is_some()
            || self.place_search.is_open()
            || self.chrome.settings_open
        {
            return false;
        }
        let mods = ev.keystroke.modifiers;
        if (mods.control || mods.platform)
            && !mods.alt
            && !mods.shift
            && ev.keystroke.key.eq_ignore_ascii_case("j")
        {
            let _ = self.merge_selected_path_points(cx);
            return true;
        }
        if !mods.control
            && !mods.platform
            && !mods.alt
            && !mods.shift
            && ev.keystroke.key.eq_ignore_ascii_case("s")
        {
            self.toggle_path_transform_handles(window, cx);
            return true;
        }
        false
    }

    pub(super) fn attach_endpoints_world(
        &self,
        attach: PenAttach,
    ) -> Option<(PathPoint, PathPoint, usize)> {
        let object = self.session.document().object(attach.id)?;
        let Payload::Path(path) = self.session.document().object_payload(attach.id)? else {
            return None;
        };
        if attach.contour >= path.contour_count() || path.contour_closed(attach.contour) {
            return None;
        }
        let pts = path.contour_points(attach.contour);
        let len = pts.len();
        if len < 2 {
            return None;
        }
        let transform = object.transform();
        let pivot = path.size();
        let (start_local, opposite_local) = match attach.end {
            PenAttachEnd::End => (*pts.last()?, *pts.first()?),
            PenAttachEnd::Start => {
                let first = *pts.first()?;
                let last = *pts.last()?;
                (
                    PathPoint {
                        anchor: first.anchor,
                        handle_in: first.handle_out,
                        handle_out: first.handle_in,
                    },
                    PathPoint {
                        anchor: last.anchor,
                        handle_in: last.handle_out,
                        handle_out: last.handle_in,
                    },
                )
            }
        };
        Some((
            local_point_to_world(start_local, transform, pivot),
            local_point_to_world(opposite_local, transform, pivot),
            len,
        ))
    }

    pub(crate) fn selected_open_endpoint(&self) -> Option<(PenAttach, PathPoint, PathPoint)> {
        if self.path_edit.points.len() != 1 {
            return None;
        }
        let point_ref = self.path_edit.points[0];
        let (id, path, _) = self.selected_path()?;
        if point_ref.contour >= path.contour_count() || path.contour_closed(point_ref.contour) {
            return None;
        }
        let pts = path.contour_points(point_ref.contour);
        let len = pts.len();
        if len < 2 {
            return None;
        }
        let end = if point_ref.index == 0 {
            PenAttachEnd::Start
        } else if point_ref.index + 1 == len {
            PenAttachEnd::End
        } else {
            return None;
        };
        let attach = PenAttach {
            id,
            contour: point_ref.contour,
            end,
        };
        let (start_world, opposite_world, _) = self.attach_endpoints_world(attach)?;
        Some((attach, start_world, opposite_world))
    }

    pub(super) fn hit_open_endpoint(&self, screen: Vec2) -> Option<PenAttach> {
        let (id, path, transform) = self.selected_path()?;
        let prefer = self.active_contour_for(&path);
        let viewport = self.session.context().viewport();
        let outline = path_outline(viewport, transform, &path, path.size());
        let mut best: Option<(PenAttach, f32)> = None;
        for (contour, c_outline) in outline.contours.iter().enumerate() {
            if c_outline.closed || c_outline.points.len() < 2 {
                continue;
            }
            let len = c_outline.points.len();
            for (index, end) in [(0, PenAttachEnd::Start), (len - 1, PenAttachEnd::End)] {
                let at = px_vec(c_outline.points[index].anchor);
                let dist = (at.x - screen.x).hypot(at.y - screen.y);
                if dist <= ANCHOR_HIT {
                    let take = match best {
                        None => true,
                        Some((best_attach, best_d)) => {
                            dist < best_d - f32::EPSILON
                                || ((dist - best_d).abs() <= f32::EPSILON
                                    && best_attach.contour != prefer
                                    && contour == prefer)
                        }
                    };
                    if take {
                        best = Some((
                            PenAttach { id, contour, end },
                            dist,
                        ));
                    }
                }
            }
        }
        best.map(|(attach, _)| attach)
    }

    pub(crate) fn begin_continue_from_selected_endpoint(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((attach, start_world, _)) = self.selected_open_endpoint() else {
            return false;
        };
        self.path_edit.active_contour = attach.contour;
        self.path_edit.tool = PathEditTool::AddPoint;
        self.path_edit.last_point_tool = PathPointTool::AddPoint;
        self.path_edit.hover_insert = None;
        self.path_edit.hover_continue_cursor = None;
        self.path_edit.round = None;
        self.path_edit.round_open = false;
        self.path_edit.close_popovers();
        self.begin_snap(&[attach.id]);
        let draft = PenDraft {
            points: Vec::new(),
            cursor: Some(start_world.anchor),
            drag: None,
            attach: Some(attach),
            attach_handle_out: None,
            close_handle_in: None,
            redo: Vec::new(),
            close_hover: false,
        };
        let (siblings, centers) = self.pen_sibling_snap_points(&draft, None);
        let cursor = self.last_cursor_screen.map(|screen| {
            let world = self.session.context().viewport().screen_to_world(screen);
            self.snap_world_with_centers(world, &siblings, &centers, None, false)
        });
        let mut draft = draft;
        draft.cursor = cursor.or(Some(start_world.anchor));
        self.path_edit.pen = Some(draft);
        cx.notify();
        true
    }

    pub(super) fn compute_insert_hit(
        &self,
        screen: Vec2,
        bypass_snap: bool,
    ) -> Option<HoverPathInsert> {
        let (_, path, transform) = self.selected_path()?;
        let prefer = self.active_contour_for(&path);
        let viewport = self.session.context().viewport();
        let outline = path_outline(viewport, transform, &path, path.size());
        let (contour, segment, t) = hit_any_outline_segment(&outline, prefer, screen)?;
        let c = outline.contours.get(contour)?;
        let count = c.points.len();
        if count < 2 {
            return None;
        }
        let current = &c.points[segment];
        let next = &c.points[(segment + 1) % count];
        let p0 = px_vec(current.anchor);
        let p1 = px_vec(next.anchor);
        let c1 = current.handle_out.map(px_vec).unwrap_or(p0);
        let c2 = next.handle_in.map(px_vec).unwrap_or(p1);
        let mid_screen = cubic_at(p0, c1, c2, p1, 0.5);
        let snap_center = !bypass_snap
            && self.themes.snap_enabled
            && (self.themes.snap_to_point || self.themes.smart_guides)
            && (mid_screen.x - screen.x).hypot(mid_screen.y - screen.y) <= 8.0;
        if snap_center {
            Some(HoverPathInsert {
                contour,
                segment,
                t: 0.5,
                screen: mid_screen,
                snapped_center: true,
            })
        } else {
            Some(HoverPathInsert {
                contour,
                segment,
                t,
                screen: cubic_at(p0, c1, c2, p1, t),
                snapped_center: false,
            })
        }
    }

    pub(super) fn update_path_edit_hover(
        &mut self,
        screen: Vec2,
        alt: bool,
        cx: &mut Context<Self>,
    ) {
        if self.session.context().mode() != EditorMode::EditPath
            || self.drag.is_some()
            || self.path_edit.pen.is_some()
        {
            if self.path_edit.hover_insert.take().is_some()
                || self.path_edit.hover_continue_cursor.take().is_some()
            {
                cx.notify();
            }
            return;
        }
        if self.path_edit.tool != PathEditTool::AddPoint {
            if self.path_edit.hover_insert.take().is_some()
                || self.path_edit.hover_continue_cursor.take().is_some()
            {
                cx.notify();
            }
            return;
        }
        let prev_insert = self.path_edit.hover_insert;
        let prev_cursor = self.path_edit.hover_continue_cursor;
        let next_insert = if self.hit_open_endpoint(screen).is_some() {
            None
        } else {
            self.compute_insert_hit(screen, alt)
        };
        self.path_edit.hover_insert = next_insert;

        if next_insert.is_some() {
            self.path_edit.hover_continue_cursor = None;
            if !self.snap.last_guides.is_empty() {
                self.snap.last_guides.clear();
                cx.notify();
                return;
            }
        } else if self.hit_open_endpoint(screen).is_none()
            && let Some((attach, _, opposite)) = self.selected_open_endpoint()
        {
            let world = self.session.context().viewport().screen_to_world(screen);
            let viewport = self.session.context().viewport();
            let close_screen = viewport.world_to_screen(opposite.anchor);
            let (_, _, existing_len) = self
                .attach_endpoints_world(attach)
                .unwrap_or((PathPoint::corner(Vec2::ZERO), opposite, 0));
            if existing_len >= 3 && near_screen(close_screen, screen, ANCHOR_HIT) {
                self.path_edit.hover_continue_cursor = Some(opposite.anchor);
                self.snap.last_guides.clear();
            } else {
                if self.snap.targets.is_none() {
                    self.begin_snap(&[attach.id]);
                }
                let draft = PenDraft {
                    points: Vec::new(),
                    cursor: None,
                    drag: None,
                    attach: Some(attach),
                    attach_handle_out: None,
                    close_handle_in: None,
                    redo: Vec::new(),
                    close_hover: false,
                };
                let (siblings, centers) = self.pen_sibling_snap_points(&draft, None);
                let snapped =
                    self.snap_world_with_centers(world, &siblings, &centers, None, alt);
                self.path_edit.hover_continue_cursor = Some(snapped);
            }
        } else {
            self.path_edit.hover_continue_cursor = None;
            if !self.snap.last_guides.is_empty() {
                self.snap.last_guides.clear();
                cx.notify();
                return;
            }
        }

        if self.path_edit.hover_insert != prev_insert
            || self.path_edit.hover_continue_cursor != prev_cursor
            || !self.snap.last_guides.is_empty()
        {
            cx.notify();
        }
    }

    pub(super) fn pen_sibling_snap_points(
        &self,
        draft: &PenDraft,
        skip_draft_index: Option<usize>,
    ) -> (Vec<Vec2>, Vec<Vec2>) {
        let mut anchors = Vec::new();
        let mut centers = Vec::new();
        if let Some(attach) = draft.attach
            && let Some(object) = self.session.document().object(attach.id)
            && let Some(Payload::Path(path)) = self.session.document().object_payload(attach.id)
        {
            let transform = object.transform();
            let pivot = path.size();
            for contour in 0..path.contour_count() {
                let pts = path.contour_points(contour);
                let closed = path.contour_closed(contour);
                for pt in &pts {
                    anchors.push(transform.map_point(pt.anchor, pivot));
                }
                let segs = if closed {
                    pts.len()
                } else {
                    pts.len().saturating_sub(1)
                };
                for seg_idx in 0..segs {
                    if let Some(mid_local) = path.segment_midpoint(contour, seg_idx) {
                        centers.push(transform.map_point(mid_local, pivot));
                    }
                }
            }
        }
        for (i, pt) in draft.points.iter().enumerate() {
            if Some(i) != skip_draft_index {
                anchors.push(pt.anchor);
            }
        }
        if draft.points.len() >= 2 {
            for i in 0..(draft.points.len() - 1) {
                if Some(i) == skip_draft_index || Some(i + 1) == skip_draft_index {
                    continue;
                }
                let a = draft.points[i];
                let b = draft.points[i + 1];
                let p0 = a.anchor;
                let p1 = b.anchor;
                let c1 = a.handle_out.map_or(p0, |h| Vec2::new(p0.x + h.x, p0.y + h.y));
                let c2 = b.handle_in.map_or(p1, |h| Vec2::new(p1.x + h.x, p1.y + h.y));
                centers.push(cubic_at(p0, c1, c2, p1, 0.5));
            }
        }
        (anchors, centers)
    }
}

fn local_point_to_world(point: PathPoint, transform: Transform2D, pivot: Vec2) -> PathPoint {
    let anchor = transform.map_point(point.anchor, pivot);
    let world_offset = |offset: Option<Vec2>| {
        offset.map(|offset| {
            let tip = transform.map_point(
                Vec2::new(point.anchor.x + offset.x, point.anchor.y + offset.y),
                pivot,
            );
            Vec2::new(tip.x - anchor.x, tip.y - anchor.y)
        })
    };
    PathPoint {
        anchor,
        handle_in: world_offset(point.handle_in),
        handle_out: world_offset(point.handle_out),
    }
}
