//! Freehand ink, line/arrow drafts, box-draw object creation, previews, and polygon popup.

use super::*;

/// Matches [`SetDraw`]: a second normalize plus pivot compensation so stroke-width
/// edits keep the ink in place.
fn compensated_draw_style(
    before_draw: &Draw,
    mut draw: Draw,
    before_transform: Transform2D,
) -> (Draw, Option<Transform2D>) {
    let old_pivot = Vec2::new(before_draw.size.x * 0.5, before_draw.size.y * 0.5);
    let shift = draw.normalize();
    let new_pivot = Vec2::new(draw.size.x * 0.5, draw.size.y * 0.5);
    let pivot_delta = Vec2::new(old_pivot.x - new_pivot.x, old_pivot.y - new_pivot.y);
    let rotated =
        before_transform.map_vector(Vec2::new(shift.x - pivot_delta.x, shift.y - pivot_delta.y));
    let mut after_transform = before_transform;
    after_transform.translation.x += pivot_delta.x + rotated.x;
    after_transform.translation.y += pivot_delta.y + rotated.y;
    let transform = (after_transform != before_transform).then_some(after_transform);
    (draw, transform)
}

impl Editor {
    pub(crate) fn selected_line_id(&self) -> Option<ObjectId> {
        let id = self.session.context().selection().active()?;
        matches!(
            self.session.document().object_payload(id),
            Some(Payload::Line(_))
        )
        .then_some(id)
    }

    pub(crate) fn edit_line_style(
        &mut self,
        cx: &mut Context<Self>,
        mut mutate: impl FnMut(&mut Line),
    ) {
        if let Some(ids) = self.uniform_selected_ids(|payload| matches!(payload, Payload::Line(_)))
            && ids.len() > 1
        {
            let mut updates = Vec::new();
            for id in ids {
                let Some(Payload::Line(mut line)) = self.session.document().object_payload(id)
                else {
                    continue;
                };
                let before = line.clone();
                mutate(&mut line);
                if line != before {
                    updates.push((id, Payload::Line(line)));
                }
            }
            self.commit_style_updates(updates, true, cx);
            return;
        }
        let Some(id) = self.selected_line_id() else {
            return;
        };
        let Some(Payload::Line(mut line)) = self.session.document().object_payload(id) else {
            return;
        };
        mutate(&mut line);
        if self
            .session
            .exec(SetLine {
                id,
                line,
                coalesce: true,
            })
            .is_done()
        {
            self.checkpoint_recent_style(id);
            cx.notify();
        }
    }

    pub(crate) fn selected_draw_id(&self) -> Option<ObjectId> {
        let id = self.session.context().selection().active()?;
        matches!(
            self.session.document().object_payload(id),
            Some(Payload::Draw(_))
        )
        .then_some(id)
    }

    pub(crate) fn edit_draw_style(
        &mut self,
        cx: &mut Context<Self>,
        mut mutate: impl FnMut(&mut Draw),
    ) {
        if let Some(ids) = self.uniform_selected_ids(|payload| matches!(payload, Payload::Draw(_)))
            && ids.len() > 1
        {
            let mut updates = Vec::new();
            let mut transforms = Vec::new();
            for id in ids {
                let Some(Payload::Draw(before_draw)) = self.session.document().object_payload(id)
                else {
                    continue;
                };
                let Some(before_transform) = self
                    .session
                    .document()
                    .object(id)
                    .map(|object| object.transform())
                else {
                    continue;
                };
                let mut draw = before_draw.clone();
                mutate(&mut draw);
                let (draw, transform) =
                    compensated_draw_style(&before_draw, draw, before_transform);
                let after = Payload::Draw(draw);
                let before = Payload::Draw(before_draw);
                if after == before && transform.is_none() {
                    continue;
                }
                updates.push((id, after));
                if let Some(transform) = transform {
                    transforms.push((id, transform));
                }
            }
            self.commit_style_updates_with(updates, transforms, true, cx);
            return;
        }
        let Some(id) = self.selected_draw_id() else {
            return;
        };
        let Some(Payload::Draw(mut draw)) = self.session.document().object_payload(id) else {
            return;
        };
        mutate(&mut draw);
        if self
            .session
            .exec(SetDraw {
                id,
                draw,
                coalesce: true,
            })
            .is_done()
        {
            self.checkpoint_recent_style(id);
            cx.notify();
        }
    }

    pub(crate) fn edit_draw_tool_recent_style(
        &mut self,
        cx: &mut Context<Self>,
        mutate: impl FnOnce(&mut RecentDrawLineStyle),
    ) {
        let before = self.styles.recent.draw_line.clone();
        mutate(&mut self.styles.recent.draw_line);
        if self.styles.recent.draw_line != before {
            style_store::save_recent_styles(&self.styles.recent);
        }
        cx.notify();
    }

    pub(super) fn ink_pen_style(&self, target: Option<ObjectId>) -> (Rgba, f32, bool, f32, f32) {
        if let Some(id) = target
            && let Some(Payload::Draw(draw)) = self.session.document().object_payload(id)
        {
            let width = if draw.default_width > 0.001 {
                draw.default_width.clamp(0.5, 255.0)
            } else {
                2.0
            };
            return (
                draw.default_stroke,
                width,
                draw.default_dashed,
                draw.default_dash_length.clamp(1.0, 255.0),
                draw.default_dash_gap.clamp(1.0, 255.0),
            );
        }
        let d = &self.styles.recent.draw_line;
        let width = if d.stroke_width > 0.001 {
            d.stroke_width.clamp(0.5, 255.0)
        } else {
            2.0
        };
        (
            d.stroke,
            width,
            d.stroke_dashed,
            d.stroke_dash_length.clamp(1.0, 255.0),
            d.stroke_dash_gap.clamp(1.0, 255.0),
        )
    }

    pub(super) fn begin_ink_stroke(
        &mut self,
        world: Vec2,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.selected_draw_id();
        let (color, width, dashed, dash_length, dash_gap) = self.ink_pen_style(target);
        self.drag = Some(Drag::Ink(InkDraft {
            target,
            points_world: vec![world],
            color,
            width,
            dashed,
            dash_length,
            dash_gap,
        }));
        self.ensure_drag_poll(window, cx);
        cx.notify();
    }

    pub(super) fn commit_ink_draft(
        &mut self,
        mut draft: InkDraft,
        world: Vec2,
        cx: &mut Context<Self>,
    ) {
        let min_d2 = INK_DECIMATE_MIN_DIST_CANVAS * INK_DECIMATE_MIN_DIST_CANVAS;
        if draft
            .points_world
            .last()
            .is_some_and(|&last| point_dist_sq(last, world) >= min_d2)
        {
            draft.points_world.push(world);
        }
        let finalized = finalize_ink_stroke(&draft.points_world);
        if finalized.len() < 2 {
            return;
        }
        if let Some(id) = draft.target
            && let Some(object) = self.session.document().object(id)
            && let Some(Payload::Draw(mut draw)) = self.session.document().object_payload(id)
        {
            let transform = object.transform();
            let local_points: Vec<Vec2> = finalized
                .into_iter()
                .map(|pt| transform.unmap_point(pt, draw.size))
                .collect();
            draw.default_stroke = draft.color;
            draw.default_width = draft.width;
            draw.default_dashed = draft.dashed;
            draw.default_dash_length = draft.dash_length;
            draw.default_dash_gap = draft.dash_gap;
            draw.strokes.push(DrawStroke {
                points: local_points,
                color: draft.color,
                width: draft.width,
                dashed: draft.dashed,
                dash_length: draft.dash_length,
                dash_gap: draft.dash_gap,
            });
            if self
                .session
                .exec(SetDraw {
                    id,
                    draw,
                    coalesce: false,
                })
                .is_done()
            {
                self.checkpoint_recent_style(id);
                cx.notify();
            }
            return;
        }
        let Some((draw, translation)) = Draw::from_stroke(DrawStroke {
            points: finalized,
            color: draft.color,
            width: draft.width,
            dashed: draft.dashed,
            dash_length: draft.dash_length,
            dash_gap: draft.dash_gap,
        }) else {
            return;
        };
        let name = format!("Draw {}", self.session.document().object_count() + 1);
        let parent = self.session.isolated_group();
        if let OpResult::Done(id) = self.session.exec(AddObject {
            name,
            object: NewObject::Draw(draw),
            transform: Transform2D {
                translation,
                ..Transform2D::IDENTITY
            },
            parent,
        }) {
            self.checkpoint_recent_style(id);
            cx.notify();
        }
    }

    pub(super) fn begin_ink_erase(
        &mut self,
        world: Vec2,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drag = Some(Drag::InkErase);
        self.erase_draw_stroke_at(world, cx);
        self.ensure_drag_poll(window, cx);
        cx.notify();
    }

    pub(super) fn erase_draw_stroke_at(&mut self, world: Vec2, cx: &mut Context<Self>) {
        let Some(id) = self.selected_draw_id() else {
            return;
        };
        let Some(object) = self.session.document().object(id) else {
            return;
        };
        let Some(Payload::Draw(mut draw)) = self.session.document().object_payload(id) else {
            return;
        };
        let transform = object.transform();
        let zoom = self.session.context().viewport().zoom().max(0.01);
        let scale_max = transform
            .scale
            .x
            .abs()
            .max(transform.scale.y.abs())
            .max(1e-6);
        let mut hit_index = None;
        'outer: for (si, stroke) in draw.strokes.iter().enumerate().rev() {
            let hw = stroke.width * 0.5 * scale_max;
            let threshold_sq = (10.0 / zoom + hw).powi(2);
            if stroke.points.len() < 2 {
                if let Some(&pt) = stroke.points.first() {
                    let w = transform.map_point(pt, draw.size);
                    if point_dist_sq(w, world) <= threshold_sq {
                        hit_index = Some(si);
                        break;
                    }
                }
                continue;
            }
            for pair in stroke.points.windows(2) {
                let a = transform.map_point(pair[0], draw.size);
                let b = transform.map_point(pair[1], draw.size);
                if dist_sq_segment_point(a, b, world) <= threshold_sq {
                    hit_index = Some(si);
                    break 'outer;
                }
            }
        }
        if let Some(ix) = hit_index {
            draw.strokes.remove(ix);
            let _ = self.session.exec(SetDraw {
                id,
                draw,
                coalesce: false,
            });
            cx.notify();
        }
    }

    pub(super) fn begin_box_draft(
        &mut self,
        kind: DraftKind,
        screen: Vec2,
        constrain: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drag = Some(Drag::BoxDraft(BoxDraft {
            kind,
            origin_screen: screen,
            current_screen: screen,
            constrain,
            from_center: false,
        }));
        self.begin_snap(&[]);
        self.ensure_drag_poll(window, cx);
        cx.notify();
    }

    pub(super) fn commit_box_draft(
        &mut self,
        draft: BoxDraft,
        keep_tool: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.placement_cursor = None;
        let (translation, width, height) = self.box_draft_rect(&draft);
        if draft.kind == DraftKind::Polygon {
            self.polygon_pending = Some(PolygonPending {
                translation,
                width,
                height,
                sides: self.styles.recent.shapes.polygon_sides.clamp(3, 64),
                keep_tool,
            });
            cx.notify();
            return;
        }
        if draft.kind == DraftKind::Text {
            self.add_text_in_box(translation, width, height, keep_tool, window, cx);
            return;
        }
        if draft.kind == DraftKind::Code {
            self.add_code_in_box(translation, width, height, cx);
            return;
        }
        if draft.kind == DraftKind::Markdown {
            self.add_markdown_in_box(translation, width, height, cx);
            return;
        }
        if draft.kind == DraftKind::TodoList {
            self.add_todo_list_in_box(translation, width, height, cx);
            return;
        }
        if draft.kind == DraftKind::ScheduledTasks {
            self.add_scheduled_tasks_in_box(translation, width, height, cx);
            return;
        }
        if draft.kind == DraftKind::AsciiArtboard {
            self.add_ascii_in_box(translation, width, height, cx);
            return;
        }
        if draft.kind == DraftKind::ComicGrid {
            self.add_comic_grid_in_box(translation, width, height, cx);
            return;
        }
        if draft.kind == DraftKind::CopyFiles {
            self.add_copy_files_in_box(translation, width, height, window, cx);
            return;
        }
        if draft.kind == DraftKind::Frame {
            self.add_frame_in_box(translation, width, height, cx);
            return;
        }
        let (mut path, label) = if draft.kind == DraftKind::Ellipse {
            (VectorPath::ellipse(width, height), "Ellipse")
        } else {
            (VectorPath::rectangle(width, height, 0.0), "Rectangle")
        };
        self.styles.recent.apply_to_path(&mut path);
        let name = format!("{label} {}", self.session.document().object_count() + 1);
        let parent = self.session.isolated_group();
        let _ = self.session.exec(AddObject {
            name,
            object: NewObject::Path(path),
            transform: Transform2D {
                translation,
                ..Transform2D::IDENTITY
            },
            parent,
        });
        self.session.set_mode(EditorMode::Object);
        self.path_edit.points.clear();
        self.finish_creation_tool(keep_tool);
        cx.notify();
    }

    /// After Image / Text / Shape creation: keep the tool when Ctrl was held,
    /// otherwise return to Select. Shape/Text also arm continuous place so
    /// releasing Ctrl drops back to Select; Image stays sticky (file dialog).
    pub(super) fn finish_creation_tool(&mut self, keep: bool) {
        let tool = self.session.context().tool();
        if keep && supports_ctrl_repeat_place(tool) {
            // Image pickers drop Ctrl while the OS dialog is open — sticky keep.
            self.continuous_place_armed = tool != ToolKind::Image;
            return;
        }
        self.continuous_place_armed = false;
        self.session.set_tool(ToolKind::Select);
    }

    /// While Ctrl-repeat is armed for shape/text, releasing Ctrl returns to Select.
    pub(super) fn disarm_continuous_place_if_needed(
        &mut self,
        control: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.continuous_place_armed || control {
            return;
        }
        if self.drag.is_some() || self.polygon_pending.is_some() {
            return;
        }
        let tool = self.session.context().tool();
        if !supports_ctrl_repeat_place(tool) || tool == ToolKind::Image {
            self.continuous_place_armed = false;
            return;
        }
        self.continuous_place_armed = false;
        self.session.set_tool(ToolKind::Select);
        cx.notify();
    }

    pub(super) fn begin_line_draft(
        &mut self,
        is_arrow: bool,
        screen: Vec2,
        world: Vec2,
        constrain: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drag = Some(Drag::LineDraft(LineDraft {
            anchor_world: world,
            current_world: world,
            start_screen: screen,
            current_screen: screen,
            constrain,
            is_arrow,
        }));
        self.ensure_drag_poll(window, cx);
        cx.notify();
    }

    pub(super) fn line_draft_endpoints(draft: &LineDraft) -> (Vec2, Vec2) {
        let screen_dist = (draft.current_screen.x - draft.start_screen.x)
            .hypot(draft.current_screen.y - draft.start_screen.y);
        if screen_dist < CLICK_PX {
            let half = DEFAULT_LINE_LENGTH * 0.5;
            return (
                Vec2::new(draft.anchor_world.x - half, draft.anchor_world.y),
                Vec2::new(draft.anchor_world.x + half, draft.anchor_world.y),
            );
        }
        let end = if draft.constrain {
            snap_axis(draft.anchor_world, draft.current_world)
        } else {
            draft.current_world
        };
        (draft.anchor_world, end)
    }

    pub(super) fn commit_line_draft(&mut self, draft: LineDraft, cx: &mut Context<Self>) {
        let (from_world, to_world) = Self::line_draft_endpoints(&draft);
        let (mut line, translation) = Line::from_endpoints(from_world, to_world, Rgba::BLACK, 2.0);
        self.styles.recent.apply_to_line(&mut line, draft.is_arrow);
        let label = if draft.is_arrow { "Arrow" } else { "Line" };
        let name = format!("{label} {}", self.session.document().object_count() + 1);
        let parent = self.session.isolated_group();
        let _ = self.session.exec(AddObject {
            name,
            object: NewObject::Line(line),
            transform: Transform2D {
                translation,
                ..Transform2D::IDENTITY
            },
            parent,
        });
        cx.notify();
    }

    pub(super) fn box_draft_rect(&self, draft: &BoxDraft) -> (Vec2, f32, f32) {
        let (origin, current, distance, _) = self.box_draft_world_corners(draft);
        let (default_w, default_h) = match draft.kind {
            DraftKind::Rectangle => (RECT_W, RECT_H),
            DraftKind::Ellipse | DraftKind::Polygon => (RECT_W, RECT_W),
            DraftKind::Text => (Text::DEFAULT_WIDTH, Text::DEFAULT_HEIGHT),
            DraftKind::Code => (CodeBlock::DEFAULT_WIDTH, CodeBlock::DEFAULT_HEIGHT),
            DraftKind::Markdown => (Markdown::DEFAULT_WIDTH, Markdown::DEFAULT_HEIGHT),
            DraftKind::TodoList => (TodoList::DEFAULT_WIDTH, TodoList::default_height()),
            DraftKind::ScheduledTasks => (
                ScheduledTasks::DEFAULT_WIDTH,
                ScheduledTasks::default_height(),
            ),
            DraftKind::AsciiArtboard => {
                let s = AsciiArtboard::default_size();
                (s.x, s.y)
            }
            DraftKind::ComicGrid => (ComicGrid::DEFAULT_WIDTH, ComicGrid::DEFAULT_HEIGHT),
            DraftKind::CopyFiles => (CopyFiles::DEFAULT_WIDTH, CopyFiles::DEFAULT_HEIGHT),
            DraftKind::Frame => (CanvasFrame::DEFAULT_WIDTH, CanvasFrame::DEFAULT_HEIGHT),
        };
        let from_center = shape_draft_from_center(draft.kind, draft.from_center);
        placed_box(origin, current, distance, default_w, default_h, from_center)
    }

    pub(super) fn push_previews(&self, shapes: &mut Vec<CanvasShape>, fill: Color) {
        let viewport = self.session.context().viewport();
        if let Some(Drag::BoxDraft(draft)) = &self.drag {
            let (origin, current, distance, _) = self.box_draft_world_corners(draft);
            let from_center = shape_draft_from_center(draft.kind, draft.from_center);
            let (translation, width, height) = if distance < CLICK_PX {
                (origin, 1.0, 1.0)
            } else {
                placed_box(origin, current, distance, 1.0, 1.0, from_center)
            };
            let path = draft_path(
                draft.kind,
                self.styles.recent.shapes.polygon_sides.clamp(3, 64),
                width,
                height,
            );
            shapes.push(outline_shape(
                "draft",
                Transform2D {
                    translation,
                    ..Transform2D::IDENTITY
                },
                &path,
                path.size(),
                viewport,
                fill,
                true,
            ));
        }
        if let Some(pending) = &self.polygon_pending {
            let mut path = VectorPath::polygon(pending.sides, pending.width, pending.height);
            self.styles.recent.apply_to_path(&mut path);
            shapes.push(styled_path_shape(
                "polygon-pending",
                Transform2D {
                    translation: pending.translation,
                    ..Transform2D::IDENTITY
                },
                &path,
                path.size(),
                viewport,
                fill,
            ));
        }
        if let Some(Drag::Point(drag)) = &self.drag {
            let key = object_key(drag.id);
            shapes.retain(|shape| shape.id != key);
            if let Some(object) = self.session.document().object(drag.id) {
                shapes.push(styled_path_shape(
                    key.as_ref(),
                    object.transform(),
                    &drag.path,
                    drag.pivot,
                    viewport,
                    fill,
                ));
            }
        }
        if let Some(Drag::PointTransform(drag)) = &self.drag {
            let key = object_key(drag.id);
            shapes.retain(|shape| shape.id != key);
            if let Some(object) = self.session.document().object(drag.id) {
                shapes.push(styled_path_shape(
                    key.as_ref(),
                    object.transform(),
                    &drag.preview_path,
                    drag.pivot,
                    viewport,
                    fill,
                ));
            }
        }
        if let Some(Drag::Ink(draft)) = &self.drag {
            let zoom = viewport.zoom();
            let points: Vec<Point<Pixels>> = draft
                .points_world
                .iter()
                .map(|&pt| screen_point(viewport.world_to_screen(pt)))
                .collect();
            if !points.is_empty() {
                shapes.push(CanvasShape {
                    id: "ink-draft".into(),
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
                    label: None,
                    outline: None,
                    strokes: vec![CanvasStroke {
                        points,
                        color: ui_color(draft.color),
                        width: px((draft.width * zoom).max(0.0)),
                        dashed: draft.dashed,
                        dash_length: px((draft.dash_length * zoom).max(0.0)),
                        dash_gap: px((draft.dash_gap * zoom).max(0.0)),
                    }],
                    line: None,
                    hit_mask: None,
                    document: None,
                    todo: None,
                color_palette: None,
                    scheduled_tasks: None,
                    ascii_artboard: None,
                    comic_grid: None,
                    copy_files: None,
                    shadow: false,
                    flow: None,
                    clip_masks: Vec::new(),
                    loading: None,
                });
            }
        }
        if let Some(Drag::LineDraft(draft)) = &self.drag {
            let screen_dist = (draft.current_screen.x - draft.start_screen.x)
                .hypot(draft.current_screen.y - draft.start_screen.y);
            if screen_dist >= 2.0 {
                let zoom = viewport.zoom();
                let (w_start, w_end) = Self::line_draft_endpoints(draft);
                let s_start = screen_point(viewport.world_to_screen(w_start));
                let s_end = screen_point(viewport.world_to_screen(w_end));
                let (arrow_start, arrow_end, arrow_size_ratio, width, stroke_rgba) =
                    if draft.is_arrow {
                        let a = &self.styles.recent.arrow;
                        (
                            a.arrow_start,
                            a.arrow_end,
                            a.arrow_size_ratio,
                            a.stroke_width.max(1.5),
                            a.stroke,
                        )
                    } else {
                        let d = &self.styles.recent.draw_line;
                        (
                            false,
                            false,
                            Line::DEFAULT_ARROW_SIZE_RATIO,
                            d.stroke_width.max(1.5),
                            d.stroke,
                        )
                    };
                let stroke = if stroke_rgba.a > 0.001 {
                    ui_color(stroke_rgba)
                } else {
                    fill
                };
                shapes.push(CanvasShape {
                    id: "line-draft".into(),
                    origin: point(px(0.0), px(0.0)),
                    size: size(px(1.0), px(1.0)),
                    rotation_degrees: 0.0,
                    corner_radius: px(0.0),
                    fill: Color::TRANSPARENT,
                    stroke,
                    stroke_width: px((width * zoom).max(1.5)),
                    stroke_dashed: true,
                    dash_length: px(6.0),
                    dash_gap: px(4.0),
                    image: None,
                    image_frame_index: 0,
                    image_edge_pad: 0,
                    opacity: 1.0,
                    label: None,
                    outline: None,
                    strokes: Vec::new(),
                    line: Some(CanvasLine {
                        start: s_start,
                        end: s_end,
                        color: stroke,
                        width: px((width * zoom).max(1.5)),
                        dashed: true,
                        dash_length: px(6.0),
                        dash_gap: px(4.0),
                        arrow_start,
                        arrow_end,
                        arrow_size_ratio,
                    }),
                    hit_mask: None,
                    document: None,
                    todo: None,
                color_palette: None,
                    scheduled_tasks: None,
                    ascii_artboard: None,
                    comic_grid: None,
                    copy_files: None,
                    shadow: false,
                    flow: None,
                    clip_masks: Vec::new(),
                    loading: None,
                });
            }
        }
        if let Some(pen) = &self.path_edit.pen {
            let mut points = Vec::new();
            let mut attach_existing = 0usize;
            let mut attach_opposite: Option<PathPoint> = None;
            if let Some(attach) = pen.attach
                && let Some((mut start_pt, opposite_pt, existing_len)) =
                    self.attach_endpoints_world(attach)
            {
                if let Some(h_out) = pen.attach_handle_out {
                    start_pt.handle_out = Some(h_out);
                }
                points.push(start_pt);
                attach_existing = existing_len;
                attach_opposite = Some(opposite_pt);
            }
            points.extend(pen.points.iter().cloned());
            let closing =
                pen.close_hover || matches!(pen.drag, Some(PenDrag::Place { closing: true, .. }));
            let close_path = if pen.attach.is_some() {
                if closing
                    && attach_existing + pen.points.len() >= 3
                    && let Some(opp) = attach_opposite
                {
                    points.push(PathPoint {
                        anchor: opp.anchor,
                        handle_in: pen.close_handle_in.or(opp.handle_in),
                        handle_out: None,
                    });
                }
                false
            } else {
                closing && pen.points.len() >= 3
            };
            if !closing
                && let Some(cursor) = pen.cursor
                && points.last().is_none_or(|point| {
                    (point.anchor.x - cursor.x).hypot(point.anchor.y - cursor.y) > 0.5
                })
            {
                points.push(PathPoint::corner(cursor));
            }
            if points.len() >= 2 {
                let mut path = VectorPath::from_parts(points, close_path);
                let shift = path.shift_to_origin();
                shapes.push(outline_shape(
                    "pen-draft",
                    Transform2D {
                        translation: shift,
                        ..Transform2D::IDENTITY
                    },
                    &path,
                    path.size(),
                    viewport,
                    fill,
                    true,
                ));
            }
        } else if self.session.context().mode() == EditorMode::EditPath
            && self.path_edit.tool == PathEditTool::AddPoint
            && self.path_edit.hover_insert.is_none()
            && let Some(cursor) = self.path_edit.hover_continue_cursor
            && let Some((_, start_pt, _)) = self.selected_open_endpoint()
            && (start_pt.anchor.x - cursor.x).hypot(start_pt.anchor.y - cursor.y) > 0.5
        {
            let mut path = VectorPath::from_parts(vec![start_pt, PathPoint::corner(cursor)], false);
            let shift = path.shift_to_origin();
            shapes.push(outline_shape(
                "pen-continue-preview",
                Transform2D {
                    translation: shift,
                    ..Transform2D::IDENTITY
                },
                &path,
                path.size(),
                viewport,
                fill,
                true,
            ));
        }
        if self.session.context().tool() == ToolKind::Bookmark
            && self.inline_edit.target.is_none()
            && let Some(screen) = self.placement_cursor
        {
            let zoom = viewport.zoom();
            let label = self.next_bookmark_label();
            let bm_size = Bookmark::size_for_label(
                &label,
                Bookmark::DEFAULT_FONT_SIZE,
                Bookmark::DEFAULT_LINE_HEIGHT,
                Bookmark::DEFAULT_PADDING,
            );
            let ghost_fill = Color {
                a: fill.a * 0.45,
                ..fill
            };
            let ghost_rect =
                VectorPath::rectangle(bm_size.x, bm_size.y, Bookmark::DEFAULT_CORNER_RADIUS);
            let ghost_outline = resolved_path_outline(
                viewport,
                Transform2D {
                    translation: viewport.screen_to_world(screen),
                    ..Transform2D::IDENTITY
                },
                &ghost_rect,
                bm_size,
            );
            shapes.push(CanvasShape {
                id: "bookmark-draft".into(),
                origin: point(px(screen.x), px(screen.y)),
                size: size(px(bm_size.x * zoom), px(bm_size.y * zoom)),
                rotation_degrees: 0.0,
                corner_radius: px(Bookmark::DEFAULT_CORNER_RADIUS * zoom),
                fill: ghost_fill,
                stroke: fill,
                // Same dashed border as every other draw preview (`outline_shape`).
                stroke_width: px(1.5),
                stroke_dashed: true,
                dash_length: px(6.0),
                dash_gap: px(4.0),
                image: None,
                image_frame_index: 0,
                image_edge_pad: 0,
                opacity: 1.0,
                label: Some(CanvasLabel {
                    content: SharedString::from(label),
                    font_family: SharedString::from(UI_FONT_FAMILY),
                    font_size: px((Bookmark::DEFAULT_FONT_SIZE * zoom).max(1.0)),
                    line_height: px((Bookmark::DEFAULT_LINE_HEIGHT * zoom).max(1.0)),
                    color: Color {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 0.85,
                    },
                    padding_x: px(Bookmark::DEFAULT_PADDING * zoom),
                    padding_y: px(Bookmark::DEFAULT_PADDING * zoom * 0.6),
                    weight: 500.0,
                    italic: false,
                    strikethrough: false,
                    align: CanvasTextAlign::Left,
                    spans: Vec::new(),
                    vector_runs: None,
                }),
                outline: Some(ghost_outline),
                strokes: Vec::new(),
                line: None,
                hit_mask: None,
                document: None,
                todo: None,
                color_palette: None,
                scheduled_tasks: None,
                ascii_artboard: None,
                comic_grid: None,
                copy_files: None,
                shadow: false,
                flow: None,
                clip_masks: Vec::new(),
                loading: None,
            });
        }
        if self.session.context().tool() == ToolKind::ColorPalette
            && self.inline_edit.target.is_none()
            && let Some(screen) = self.placement_cursor
        {
            let zoom = viewport.zoom();
            let pal = ColorPalette::new();
            let pal_size = Vec2::new(pal.width, pal.height);
            let screen_w = pal_size.x * zoom;
            let screen_h = pal_size.y * zoom;
            let screen_origin = point(px(screen.x - screen_w * 0.5), px(screen.y - screen_h * 0.5));
            let world_center = viewport.screen_to_world(screen);
            let ghost_fill = Color {
                a: fill.a * 0.25,
                ..fill
            };
            let ghost_rect = VectorPath::rectangle(pal_size.x, pal_size.y, pal.corner_radius);
            let ghost_outline = resolved_path_outline(
                viewport,
                Transform2D {
                    translation: Vec2::new(
                        world_center.x - pal_size.x * 0.5,
                        world_center.y - pal_size.y * 0.5,
                    ),
                    ..Transform2D::IDENTITY
                },
                &ghost_rect,
                pal_size,
            );
            shapes.push(CanvasShape {
                id: "color-palette-draft".into(),
                origin: screen_origin,
                size: size(px(screen_w), px(screen_h)),
                rotation_degrees: 0.0,
                corner_radius: px(pal.corner_radius * zoom),
                fill: ghost_fill,
                stroke: fill,
                stroke_width: px(1.5),
                stroke_dashed: true,
                dash_length: px(6.0),
                dash_gap: px(4.0),
                image: None,
                image_frame_index: 0,
                image_edge_pad: 0,
                opacity: 1.0,
                label: None,
                outline: Some(ghost_outline),
                strokes: Vec::new(),
                line: None,
                hit_mask: None,
                document: None,
                todo: None,
                color_palette: None,
                scheduled_tasks: None,
                ascii_artboard: None,
                comic_grid: None,
                copy_files: None,
                shadow: false,
                flow: None,
                clip_masks: Vec::new(),
                loading: None,
            });
        }
    }

    pub(super) fn wire_duplicate_overlay(&self, theme: &Theme) -> Option<AnyElement> {
        let sources = self.nodes.wire_duplicate.as_deref()?;
        let cursor = self.placement_cursor?;
        let offset = self.wire_duplicate_world_offset(sources, cursor)?;
        let doc = self.session.document();
        let viewport = self.session.context().viewport();
        let zoom = viewport.zoom();
        let mut layer = div().absolute().inset_0();
        let mut drew_any = false;
        for &source in sources {
            let Some(object) = doc.object(source) else {
                continue;
            };
            let Some(Payload::Node(node)) = doc.object_payload(source) else {
                continue;
            };
            let name = {
                let trimmed = object.name().trim();
                if trimmed.is_empty() {
                    node.kind().default_title().to_string()
                } else {
                    trimmed.to_string()
                }
            };
            let t = object.transform().translation;
            let origin = viewport.world_to_screen(Vec2::new(t.x + offset.x, t.y + offset.y));
            let bounds = Bounds {
                origin: point(px(origin.x), px(origin.y)),
                size: size(px(node.width * zoom), px(node.height * zoom)),
            };
            layer = layer.child(object_placement_ghost_box(
                &name,
                node.kind().icon(),
                bounds,
                zoom,
                8.0,
                theme,
            ));
            drew_any = true;
        }
        drew_any.then(|| layer.into_any_element())
    }

    pub(super) fn placement_preview_overlay(&self, theme: &Theme) -> Option<AnyElement> {
        if self.inline_edit.target.is_some()
            || self.drag.is_some()
            || self.session.active_modal().is_some()
            || self.chrome.settings_open
            || self.chrome.new_doc_modal_open
            || self.chrome.open_doc_modal_open
            || self.custom_svg.is_modal_open()
            || self.frame_sync.has_pending_append()
        {
            return None;
        }
        let cursor = self.placement_cursor?;
        let zoom = self.session.context().viewport().zoom();
        match self.session.context().tool() {
            ToolKind::Code => {
                let bounds = centered_placement_bounds(
                    cursor,
                    Vec2::new(CodeBlock::DEFAULT_WIDTH, CodeBlock::DEFAULT_HEIGHT),
                    zoom,
                );
                Some(object_placement_ghost(
                    "Code",
                    "code",
                    bounds,
                    zoom,
                    CodeBlock::DEFAULT_CORNER_RADIUS,
                    theme,
                ))
            }
            ToolKind::Markdown => {
                let bounds = centered_placement_bounds(
                    cursor,
                    Vec2::new(Markdown::DEFAULT_WIDTH, Markdown::DEFAULT_HEIGHT),
                    zoom,
                );
                Some(object_placement_ghost(
                    "Markdown",
                    "markdown",
                    bounds,
                    zoom,
                    Markdown::DEFAULT_CORNER_RADIUS,
                    theme,
                ))
            }
            ToolKind::TodoList => {
                let bounds = centered_placement_bounds(
                    cursor,
                    Vec2::new(TodoList::DEFAULT_WIDTH, TodoList::default_height()),
                    zoom,
                );
                Some(object_placement_ghost(
                    "Todo List",
                    "list-check",
                    bounds,
                    zoom,
                    TodoList::DEFAULT_CORNER_RADIUS,
                    theme,
                ))
            }
            ToolKind::ScheduledTasks => {
                let bounds = centered_placement_bounds(
                    cursor,
                    Vec2::new(
                        ScheduledTasks::DEFAULT_WIDTH,
                        ScheduledTasks::default_height(),
                    ),
                    zoom,
                );
                Some(object_placement_ghost(
                    "Scheduled Tasks",
                    "calendar",
                    bounds,
                    zoom,
                    ScheduledTasks::DEFAULT_CORNER_RADIUS,
                    theme,
                ))
            }
            ToolKind::AsciiArtboard => {
                let bounds = centered_placement_bounds(cursor, AsciiArtboard::default_size(), zoom);
                Some(object_placement_ghost(
                    "Ascii Artboard",
                    "grid-dots",
                    bounds,
                    zoom,
                    AsciiArtboard::DEFAULT_CORNER_RADIUS,
                    theme,
                ))
            }
            ToolKind::ComicGrid => {
                let bounds = centered_placement_bounds(cursor, ComicGrid::default_size(), zoom);
                Some(object_placement_ghost(
                    "Comic Grid",
                    "layout-collage",
                    bounds,
                    zoom,
                    ComicGrid::DEFAULT_CORNER_RADIUS,
                    theme,
                ))
            }
            ToolKind::CopyFiles => {
                let bounds = centered_placement_bounds(
                    cursor,
                    Vec2::new(CopyFiles::DEFAULT_WIDTH, CopyFiles::DEFAULT_HEIGHT),
                    zoom,
                );
                Some(object_placement_ghost(
                    "Copy Files",
                    "files",
                    bounds,
                    zoom,
                    CopyFiles::DEFAULT_CORNER_RADIUS,
                    theme,
                ))
            }
            ToolKind::Node => {
                let crate::editor::nodes::NodeToolMode::Place(kind) = self.nodes.tool_mode else {
                    return None;
                };
                let preview = duckx_core::NodePayload::new(kind);
                let bounds = centered_placement_bounds(
                    cursor,
                    Vec2::new(preview.width, preview.height),
                    zoom,
                );
                Some(object_placement_ghost(
                    kind.default_title(),
                    kind.icon(),
                    bounds,
                    zoom,
                    8.0,
                    theme,
                ))
            }
            _ => None,
        }
    }

    pub(super) fn apply_polygon_pending(&mut self) {
        let Some(pending) = self.polygon_pending.take() else {
            return;
        };
        let mut path = VectorPath::polygon(pending.sides, pending.width, pending.height);
        self.styles.recent.apply_to_path(&mut path);
        let clamped_sides = pending.sides.clamp(3, 64);
        if self.styles.recent.shapes.polygon_sides != clamped_sides {
            self.styles.recent.shapes.polygon_sides = clamped_sides;
            style_store::save_recent_styles(&self.styles.recent);
        }
        let name = format!("Polygon {}", self.session.document().object_count() + 1);
        let parent = self.session.isolated_group();
        let _ = self.session.exec(AddObject {
            name,
            object: NewObject::Path(path),
            transform: Transform2D {
                translation: pending.translation,
                ..Transform2D::IDENTITY
            },
            parent,
        });
        self.session.set_mode(EditorMode::Object);
        self.path_edit.points.clear();
        self.finish_creation_tool(pending.keep_tool);
    }

    pub(super) fn polygon_popup(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pending = self.polygon_pending.as_ref()?;
        let corner = self.session.context().viewport().world_to_screen(Vec2::new(
            pending.translation.x + pending.width,
            pending.translation.y,
        ));
        let sides = pending.sides;
        let view = cx.entity();
        Some(
            div()
                .absolute()
                .left(px(corner.x + theme.frame.gap(FrameTier::Large)))
                .top(px(corner.y))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    Frame::medium()
                        .surface(SurfaceKind::Floating)
                        .bordered(true)
                        .elevation(Elevation::Floating)
                        .row()
                        .align_center()
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            NumberInput::new("polygon-sides", sides as f32, 3.0..=64.0)
                                .integer()
                                .compact()
                                .label("Sides")
                                .width(px(120.0))
                                .on_change(move |value, _, cx| {
                                    view.update(cx, |this, cx| {
                                        if let Some(pending) = this.polygon_pending.as_mut() {
                                            pending.sides = value.round().clamp(3.0, 64.0) as u32;
                                        }
                                        cx.notify();
                                    });
                                })
                                .theme(theme.clone())
                                .density(density),
                        ),
                )
                .into_any_element(),
        )
    }

    pub(super) fn add_code_in_box(
        &mut self,
        translation: Vec2,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) {
        let index = self.session.document().object_count() + 1;
        let filename = default_code_filename(index, "rust");
        let mut code = CodeBlock::new(CodeBlock::DEFAULT_CODE, "rust", &filename);
        code.width = width.max(CodeBlock::MIN_WIDTH);
        code.height = height.max(CodeBlock::MIN_HEIGHT);
        let name = code.filename.to_string();
        let parent = self.session.isolated_group();
        let _ = self.session.exec(AddObject {
            name,
            object: NewObject::CodeBlock(code),
            transform: Transform2D {
                translation,
                ..Transform2D::IDENTITY
            },
            parent,
        });
        self.session.set_tool(ToolKind::Select);
        cx.notify();
    }

    pub(super) fn add_markdown_in_box(
        &mut self,
        translation: Vec2,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) {
        let index = self.session.document().object_count() + 1;
        let filename = default_markdown_filename(index);
        let mut md = Markdown::new(Markdown::DEFAULT_MARKDOWN, &filename);
        md.width = width.max(Markdown::MIN_WIDTH);
        md.height = height.max(Markdown::MIN_HEIGHT);
        let name = md.filename.to_string();
        let parent = self.session.isolated_group();
        let _ = self.session.exec(AddObject {
            name,
            object: NewObject::Markdown(md),
            transform: Transform2D {
                translation,
                ..Transform2D::IDENTITY
            },
            parent,
        });
        self.session.set_tool(ToolKind::Select);
        cx.notify();
    }

    pub(super) fn add_todo_list_in_box(
        &mut self,
        translation: Vec2,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) {
        let todo = TodoList::with_size(width, height);
        let parent = self.session.isolated_group();
        let _ = self.session.exec(AddObject {
            name: "Todo List".into(),
            object: NewObject::TodoList(todo),
            transform: Transform2D {
                translation,
                ..Transform2D::IDENTITY
            },
            parent,
        });
        self.session.set_tool(ToolKind::Select);
        cx.notify();
    }

    pub(super) fn add_copy_files_in_box(
        &mut self,
        translation: Vec2,
        width: f32,
        height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut cf = CopyFiles::with_size(width, height);
        cf.set_label(&self.next_copy_files_label());
        let name = cf.label.to_string();
        let parent = self.session.isolated_group();
        let OpResult::Done(id) = self.session.exec(AddObject {
            name,
            object: NewObject::CopyFiles(cf),
            transform: Transform2D {
                translation,
                ..Transform2D::IDENTITY
            },
            parent,
        }) else {
            return;
        };
        self.session.set_tool(ToolKind::Select);
        self.open_copy_files_modal(id, window, cx);
    }

    pub(super) fn add_scheduled_tasks_in_box(
        &mut self,
        translation: Vec2,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) {
        let grid = ScheduledTasks::with_size(width, height);
        let parent = self.session.isolated_group();
        let _ = self.session.exec(AddObject {
            name: "Scheduled Tasks".into(),
            object: NewObject::ScheduledTasks(grid),
            transform: Transform2D {
                translation,
                ..Transform2D::IDENTITY
            },
            parent,
        });
        self.session.set_tool(ToolKind::Select);
        cx.notify();
    }

    pub(super) fn add_ascii_in_box(
        &mut self,
        translation: Vec2,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) {
        let ascii = AsciiArtboard::with_frame_size(width, height);
        let name = format!(
            "Ascii Artboard {}",
            self.session.document().object_count() + 1
        );
        let parent = self.session.isolated_group();
        let _ = self.session.exec(AddObject {
            name,
            object: NewObject::AsciiArtboard(ascii),
            transform: Transform2D {
                translation,
                ..Transform2D::IDENTITY
            },
            parent,
        });
        self.session.set_tool(ToolKind::Select);
        cx.notify();
    }

    pub(super) fn add_text_in_box(
        &mut self,
        translation: Vec2,
        width: f32,
        height: f32,
        keep_tool: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut text = Text::new("Text");
        self.styles.recent.apply_to_text(&mut text);
        text.width = width.max(MIN_BOX_EXTENT);
        text.height = height.max(MIN_BOX_EXTENT);
        text.ensure_height_for_content();
        let parent = self.session.isolated_group();
        let added = self.session.exec(AddObject {
            name: format!("Text {}", self.session.document().object_count() + 1),
            object: NewObject::Text(text),
            transform: Transform2D {
                translation,
                ..Transform2D::IDENTITY
            },
            parent,
        });
        let OpResult::Done(id) = added else {
            self.finish_creation_tool(false);
            cx.notify();
            return;
        };
        if keep_tool {
            self.session.select_only(id);
            self.finish_creation_tool(true);
            cx.notify();
            return;
        }
        self.begin_text_edit(id, true, window, cx);
    }
}
