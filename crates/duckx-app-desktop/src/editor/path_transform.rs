//! Path Edit mode transform handles (scale & rotate selected points) and path-point clipboard helpers.

use duckx_core::{
    Aabb, AnchorRef, Axis, ClipboardBundle, ClipboardObject, DeletePathPoints,
    DeletePathPointsResult, EditorMode, ObjectId, OpResult, PathData, Payload, SubPath,
    Transform2D, TransformPathPoints, Vec2, VectorPath, extract_path_subpaths_world,
    hit_path_fill_contours, path_contours_fill_contains, path_points_world_aabb,
    transform_path_points,
};
use gpui::{
    AnyElement, Context, CursorStyle, IntoElement, ParentElement, PathBuilder, Pixels, Point,
    Styled, Window, canvas, div, point, px,
};
use gpui_duckx::{
    CanvasHandle, CanvasOutline, Density, HandleShape, ScaleHandle, Theme, chrome_layout, to_hsla,
};

use super::path_edit::hit_any_outline_segment;
use super::{CLICK_PX, Drag, Editor, PathEditTool, PathPointRef};

fn scale_handle_signs(handle: ScaleHandle) -> (i8, i8) {
    match handle {
        ScaleHandle::North => (0, -1),
        ScaleHandle::East => (1, 0),
        ScaleHandle::South => (0, 1),
        ScaleHandle::West => (-1, 0),
        ScaleHandle::NorthWest => (-1, -1),
        ScaleHandle::NorthEast => (1, -1),
        ScaleHandle::SouthEast => (1, 1),
        ScaleHandle::SouthWest => (-1, 1),
    }
}

fn midpoint_px(a: Point<Pixels>, b: Point<Pixels>) -> Point<Pixels> {
    point((a.x + b.x) * 0.5, (a.y + b.y) * 0.5)
}

fn edge_midpoints(corners: [Point<Pixels>; 4]) -> [Point<Pixels>; 4] {
    [
        midpoint_px(corners[0], corners[1]),
        midpoint_px(corners[1], corners[2]),
        midpoint_px(corners[2], corners[3]),
        midpoint_px(corners[3], corners[0]),
    ]
}

fn rotate_point_px(center: Point<Pixels>, target: Point<Pixels>, degrees: f32) -> Point<Pixels> {
    if degrees.abs() < 1e-5 {
        return target;
    }
    let (sin, cos) = degrees.to_radians().sin_cos();
    let dx = (target.x - center.x).as_f32();
    let dy = (target.y - center.y).as_f32();
    point(
        center.x + px(dx * cos - dy * sin),
        center.y + px(dx * sin + dy * cos),
    )
}

fn corners_rotation_degrees(corners: [Point<Pixels>; 4]) -> f32 {
    let dx = (corners[1].x - corners[0].x).as_f32();
    let dy = (corners[1].y - corners[0].y).as_f32();
    if dx * dx + dy * dy < 1e-6 {
        0.0
    } else {
        dy.atan2(dx).to_degrees()
    }
}

fn rotation_handle_point(corners: [Point<Pixels>; 4], offset: Pixels) -> Point<Pixels> {
    let top_mid = midpoint_px(corners[0], corners[1]);
    let dx = (corners[1].x - corners[0].x).as_f32();
    let dy = (corners[1].y - corners[0].y).as_f32();
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-3 {
        return point(top_mid.x, top_mid.y - offset);
    }
    let nx = dy / len;
    let ny = -dx / len;
    let off = offset.as_f32();
    point(top_mid.x + px(nx * off), top_mid.y + px(ny * off))
}

const TRANSFORM_BOX_PAD_PX: f32 = 12.0;
const TRANSFORM_HANDLE_HIT_PX: f32 = 10.0;
const MIN_POINT_TRANSFORM_EXTENT: f32 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PointTransformKind {
    Scale { handle: ScaleHandle },
    Rotate,
    Move,
}

pub(crate) struct PointTransformDrag {
    pub(crate) id: ObjectId,
    pub(crate) kind: PointTransformKind,
    pub(crate) points: Vec<AnchorRef>,
    pub(crate) base_path: VectorPath,
    pub(crate) preview_path: VectorPath,
    pub(crate) pivot: Vec2,
    pub(crate) base_transform: Transform2D,
    pub(crate) start_aabb: Aabb,
    pub(crate) start_world: Vec2,
    pub(crate) start_screen: Vec2,
    pub(crate) current_pivot_world: Vec2,
    pub(crate) current_scale: Vec2,
    pub(crate) current_rotation: f32,
    pub(crate) current_translation: Vec2,
    pub(crate) moved: bool,
}

struct PointTransformBox {
    corners: [Point<Pixels>; 4],
    mids: [Point<Pixels>; 4],
    rot_pt: Point<Pixels>,
    rot_deg: f32,
    active_handles: Vec<(ScaleHandle, Point<Pixels>)>,
}

fn wrap_pi(angle: f32) -> f32 {
    (angle + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
}

fn compute_scale_params(
    start_aabb: Aabb,
    handle: ScaleHandle,
    delta_world: Vec2,
    shift: bool,
    alt: bool,
    snapped_axis: Option<Axis>,
) -> (Vec2, Vec2) {
    let base_w = start_aabb.width();
    let base_h = start_aabb.height();
    let center = Vec2::new(
        (start_aabb.min.x + start_aabb.max.x) * 0.5,
        (start_aabb.min.y + start_aabb.max.y) * 0.5,
    );
    let (sign_x, sign_y) = scale_handle_signs(handle);
    let extent_mul = if alt { 2.0 } else { 1.0 };
    let next_w = if sign_x != 0 && base_w > 1e-3 {
        (base_w + extent_mul * f32::from(sign_x) * delta_world.x).max(MIN_POINT_TRANSFORM_EXTENT)
    } else {
        base_w
    };
    let next_h = if sign_y != 0 && base_h > 1e-3 {
        (base_h + extent_mul * f32::from(sign_y) * delta_world.y).max(MIN_POINT_TRANSFORM_EXTENT)
    } else {
        base_h
    };
    let (sx, sy) = if sign_x != 0 && sign_y != 0 && base_w > 1e-3 && base_h > 1e-3 && !shift {
        let fx = next_w / base_w;
        let fy = next_h / base_h;
        let min_factor = MIN_POINT_TRANSFORM_EXTENT / base_w.max(base_h);
        let chosen = match snapped_axis {
            Some(Axis::X) => fx,
            Some(Axis::Y) => fy,
            None => {
                if (fx - 1.0).abs() >= (fy - 1.0).abs() {
                    fx
                } else {
                    fy
                }
            }
        };
        let factor = chosen.max(min_factor);
        (factor, factor)
    } else {
        let sx = if base_w > 1e-3 {
            next_w / base_w
        } else {
            1.0
        };
        let sy = if base_h > 1e-3 {
            next_h / base_h
        } else {
            1.0
        };
        (sx, sy)
    };
    let pivot_world = if alt {
        center
    } else {
        let px = if sign_x > 0 {
            start_aabb.min.x
        } else if sign_x < 0 {
            start_aabb.max.x
        } else {
            center.x
        };
        let py = if sign_y > 0 {
            start_aabb.min.y
        } else if sign_y < 0 {
            start_aabb.max.y
        } else {
            center.y
        };
        Vec2::new(px, py)
    };
    (pivot_world, Vec2::new(sx, sy))
}

fn transform_box_from_aabb(
    aabb: Aabb,
    viewport: duckx_core::Viewport,
    pivot_world: Vec2,
    scale: Vec2,
    rotation: f32,
    translation: Vec2,
) -> Option<PointTransformBox> {
    let w = aabb.width();
    let h = aabb.height();
    let has_x = w > 1e-3;
    let has_y = h > 1e-3;
    if !has_x && !has_y {
        return None;
    }

    let apply_world = |p: Vec2| -> Vec2 {
        let rel = Vec2::new(
            (p.x - pivot_world.x) * scale.x,
            (p.y - pivot_world.y) * scale.y,
        );
        let rot = rel.rotate(rotation);
        Vec2::new(
            pivot_world.x + rot.x + translation.x,
            pivot_world.y + rot.y + translation.y,
        )
    };

    let s_min = viewport.world_to_screen(apply_world(aabb.min));
    let s_max = viewport.world_to_screen(apply_world(aabb.max));
    let pad = TRANSFORM_BOX_PAD_PX;
    let (corners, mids, rot_deg) = if rotation.abs() < 1e-5 {
        let left = s_min.x.min(s_max.x) - pad;
        let right = s_min.x.max(s_max.x) + pad;
        let top = s_min.y.min(s_max.y) - pad;
        let bottom = s_min.y.max(s_max.y) + pad;
        let c = [
            point(px(left), px(top)),
            point(px(right), px(top)),
            point(px(right), px(bottom)),
            point(px(left), px(bottom)),
        ];
        let m = edge_midpoints(c);
        (c, m, 0.0)
    } else {
        // Compute unrotated scaled screen corners, pad outward, then rotate around screen pivot.
        let unrot_min = viewport.world_to_screen(Vec2::new(
            pivot_world.x + (aabb.min.x - pivot_world.x) * scale.x + translation.x,
            pivot_world.y + (aabb.min.y - pivot_world.y) * scale.y + translation.y,
        ));
        let unrot_max = viewport.world_to_screen(Vec2::new(
            pivot_world.x + (aabb.max.x - pivot_world.x) * scale.x + translation.x,
            pivot_world.y + (aabb.max.y - pivot_world.y) * scale.y + translation.y,
        ));
        let s_pivot = viewport.world_to_screen(Vec2::new(
            pivot_world.x + translation.x,
            pivot_world.y + translation.y,
        ));
        let left = unrot_min.x.min(unrot_max.x) - pad;
        let right = unrot_min.x.max(unrot_max.x) + pad;
        let top = unrot_min.y.min(unrot_max.y) - pad;
        let bottom = unrot_min.y.max(unrot_max.y) + pad;
        let deg = rotation.to_degrees();
        let pivot_px = point(px(s_pivot.x), px(s_pivot.y));
        let c = [
            rotate_point_px(pivot_px, point(px(left), px(top)), deg),
            rotate_point_px(pivot_px, point(px(right), px(top)), deg),
            rotate_point_px(pivot_px, point(px(right), px(bottom)), deg),
            rotate_point_px(pivot_px, point(px(left), px(bottom)), deg),
        ];
        let m = edge_midpoints(c);
        (c, m, corners_rotation_degrees(c))
    };

    let rot_pt = rotation_handle_point(corners, px(chrome_layout::ROTATION_HANDLE_OFFSET));
    let mut active_handles = Vec::new();
    if has_x && has_y {
        active_handles.push((ScaleHandle::NorthWest, corners[0]));
        active_handles.push((ScaleHandle::NorthEast, corners[1]));
        active_handles.push((ScaleHandle::SouthEast, corners[2]));
        active_handles.push((ScaleHandle::SouthWest, corners[3]));
        active_handles.push((ScaleHandle::North, mids[0]));
        active_handles.push((ScaleHandle::East, mids[1]));
        active_handles.push((ScaleHandle::South, mids[2]));
        active_handles.push((ScaleHandle::West, mids[3]));
    } else if has_x {
        active_handles.push((ScaleHandle::West, mids[3]));
        active_handles.push((ScaleHandle::East, mids[1]));
    } else {
        active_handles.push((ScaleHandle::North, mids[0]));
        active_handles.push((ScaleHandle::South, mids[2]));
    }

    Some(PointTransformBox {
        corners,
        mids,
        rot_pt,
        rot_deg,
        active_handles,
    })
}

fn hit_transform_box_handle(b: &PointTransformBox, screen: Vec2) -> Option<PointTransformKind> {
    let dist = |p: Point<Pixels>| (p.x.as_f32() - screen.x).hypot(p.y.as_f32() - screen.y);
    if dist(b.rot_pt) <= TRANSFORM_HANDLE_HIT_PX {
        return Some(PointTransformKind::Rotate);
    }
    for &(handle, pos) in &b.active_handles {
        if dist(pos) <= TRANSFORM_HANDLE_HIT_PX {
            return Some(PointTransformKind::Scale { handle });
        }
    }
    None
}

impl Editor {
    pub(crate) fn toggle_path_transform_handles(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.path_edit.tool != PathEditTool::Select {
            self.path_edit.tool = PathEditTool::Select;
            self.path_edit.pen = None;
            self.path_edit.round = None;
            self.path_edit.hover_insert = None;
            self.path_edit.hover_continue_cursor = None;
            self.end_snap();
            self.path_edit.close_popovers();
            self.path_edit.show_transform_handles = true;
        } else {
            self.path_edit.show_transform_handles = !self.path_edit.show_transform_handles;
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn current_point_transform_box(&self) -> Option<PointTransformBox> {
        if self.session.context().mode() != EditorMode::EditPath {
            return None;
        }
        let viewport = self.session.context().viewport();
        if let Some(Drag::PointTransform(drag)) = &self.drag {
            return transform_box_from_aabb(
                drag.start_aabb,
                viewport,
                drag.current_pivot_world,
                drag.current_scale,
                drag.current_rotation,
                drag.current_translation,
            );
        }
        if !self.path_edit.show_transform_handles
            || self.path_edit.tool != PathEditTool::Select
            || self.path_edit.pen.is_some()
            || self.drag.is_some()
        {
            return None;
        }
        let refs = self.selected_anchor_refs();
        if refs.len() < 2 {
            return None;
        }
        let (_, path, transform) = self.selected_path()?;
        let aabb = path_points_world_aabb(&path, transform, &refs)?;
        let center = Vec2::new(
            (aabb.min.x + aabb.max.x) * 0.5,
            (aabb.min.y + aabb.max.y) * 0.5,
        );
        transform_box_from_aabb(aabb, viewport, center, Vec2::new(1.0, 1.0), 0.0, Vec2::ZERO)
    }

    pub(super) fn try_begin_point_transform_drag(
        &mut self,
        screen: Vec2,
        world: Vec2,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.path_edit.show_transform_handles
            || self.path_edit.tool != PathEditTool::Select
            || self.path_edit.pen.is_some()
        {
            return false;
        }
        let Some(tbox) = self.current_point_transform_box() else {
            return false;
        };
        let Some(kind) = hit_transform_box_handle(&tbox, screen) else {
            return false;
        };
        let Some((id, path, transform)) = self.selected_path() else {
            return false;
        };
        let points = self.selected_anchor_refs();
        let Some(start_aabb) = path_points_world_aabb(&path, transform, &points) else {
            return false;
        };
        let center = Vec2::new(
            (start_aabb.min.x + start_aabb.max.x) * 0.5,
            (start_aabb.min.y + start_aabb.max.y) * 0.5,
        );
        let pivot = path.size();
        if matches!(kind, PointTransformKind::Scale { .. }) {
            self.begin_path_transform_snap(id, &path, transform, &points);
        }
        self.drag = Some(Drag::PointTransform(PointTransformDrag {
            id,
            kind,
            points,
            preview_path: path.clone(),
            base_path: path,
            pivot,
            base_transform: transform,
            start_aabb,
            start_world: world,
            start_screen: screen,
            current_pivot_world: center,
            current_scale: Vec2::new(1.0, 1.0),
            current_rotation: 0.0,
            current_translation: Vec2::ZERO,
            moved: false,
        }));
        self.ensure_drag_poll(window, cx);
        cx.notify();
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn try_begin_point_transform_fill_drag(
        &mut self,
        id: ObjectId,
        path: &VectorPath,
        transform: Transform2D,
        outline: &CanvasOutline,
        prefer: usize,
        screen: Vec2,
        world: Vec2,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.path_edit.show_transform_handles
            || self.path_edit.tool != PathEditTool::Select
            || self.path_edit.pen.is_some()
        {
            return false;
        }
        let contour_refs = |contours: &[usize]| -> Vec<PathPointRef> {
            let mut out = Vec::new();
            for &c in contours {
                let len = path.contour_points(c).len();
                for index in 0..len {
                    out.push(PathPointRef { contour: c, index });
                }
            }
            out
        };
        let mut selected_contours: Vec<usize> =
            self.path_edit.points.iter().map(|p| p.contour).collect();
        selected_contours.sort_unstable();
        selected_contours.dedup();

        let hit_selected_fill = !selected_contours.is_empty()
            && path_contours_fill_contains(path, transform, &selected_contours, world);
        let hit_fill_contours = hit_path_fill_contours(path, transform, world);
        let hit_contours_or_seg = if !hit_selected_fill && hit_fill_contours.is_none() {
            hit_any_outline_segment(outline, prefer, screen).map(|(c, _, _)| vec![c])
        } else {
            hit_fill_contours
        };
        if !hit_selected_fill && hit_contours_or_seg.is_none() {
            return false;
        }

        if shift {
            let target_contours =
                hit_contours_or_seg.unwrap_or_else(|| selected_contours.clone());
            let refs = contour_refs(&target_contours);
            if refs.is_empty() {
                return false;
            }
            let all_selected = refs.iter().all(|r| self.path_edit.points.contains(r));
            if all_selected {
                self.path_edit.points.retain(|p| !refs.contains(p));
                self.path_edit.sync_key_point();
                cx.notify();
                return true;
            }
            for r in refs {
                if !self.path_edit.points.contains(&r) {
                    self.path_edit.points.push(r);
                }
            }
            if target_contours[0] != self.path_edit.active_contour {
                self.path_edit.active_contour = target_contours[0];
                self.path_edit.round = None;
                self.path_edit.round_open = false;
            }
            self.path_edit.sync_key_point();
        } else if !hit_selected_fill {
            let Some(contours) = hit_contours_or_seg else {
                return false;
            };
            let is_only_seg_on_selected = hit_path_fill_contours(path, transform, world).is_none()
                && contours.iter().all(|c| selected_contours.contains(c));
            if !is_only_seg_on_selected {
                self.path_edit.points = contour_refs(&contours);
                if contours[0] != self.path_edit.active_contour {
                    self.path_edit.active_contour = contours[0];
                    self.path_edit.round = None;
                    self.path_edit.round_open = false;
                }
                self.path_edit.sync_key_point();
            }
        }

        let points = self.selected_anchor_refs();
        let Some(start_aabb) = path_points_world_aabb(path, transform, &points) else {
            cx.notify();
            return true;
        };
        let center = Vec2::new(
            (start_aabb.min.x + start_aabb.max.x) * 0.5,
            (start_aabb.min.y + start_aabb.max.y) * 0.5,
        );
        self.begin_path_transform_snap(id, path, transform, &points);
        self.drag = Some(Drag::PointTransform(PointTransformDrag {
            id,
            kind: PointTransformKind::Move,
            points,
            preview_path: path.clone(),
            base_path: path.clone(),
            pivot: path.size(),
            base_transform: transform,
            start_aabb,
            start_world: world,
            start_screen: screen,
            current_pivot_world: center,
            current_scale: Vec2::new(1.0, 1.0),
            current_rotation: 0.0,
            current_translation: Vec2::ZERO,
            moved: false,
        }));
        self.ensure_drag_poll(window, cx);
        cx.notify();
        true
    }

    pub(super) fn update_point_transform_drag(
        &mut self,
        screen: Vec2,
        world: Vec2,
        keys: super::GestureKeys,
    ) -> bool {
        let viewport = self.session.context().viewport();
        let (kind, start_aabb, start_world, start_screen, moved) = match self.drag.as_ref() {
            Some(Drag::PointTransform(drag)) => (
                drag.kind,
                drag.start_aabb,
                drag.start_world,
                drag.start_screen,
                drag.moved,
            ),
            _ => return false,
        };
        match kind {
            PointTransformKind::Scale { handle } => {
                let raw_delta = Vec2::new(world.x - start_world.x, world.y - start_world.y);
                let (delta, snapped_axis) = self.snap_point_transform_scale(
                    start_aabb,
                    handle,
                    raw_delta,
                    keys.shift,
                    keys.alt,
                );
                let (pivot_world, scale) = compute_scale_params(
                    start_aabb,
                    handle,
                    delta,
                    keys.shift,
                    keys.alt,
                    snapped_axis,
                );
                let Some(Drag::PointTransform(drag)) = self.drag.as_mut() else {
                    return false;
                };
                drag.current_pivot_world = pivot_world;
                drag.current_scale = scale;
                drag.current_rotation = 0.0;
                drag.current_translation = Vec2::ZERO;
                drag.moved = true;
                drag.preview_path = transform_path_points(
                    &drag.base_path,
                    drag.base_transform,
                    &drag.points,
                    pivot_world,
                    scale,
                    0.0,
                    Vec2::ZERO,
                );
            }
            PointTransformKind::Move => {
                if !moved
                    && (screen.x - start_screen.x).hypot(screen.y - start_screen.y) < CLICK_PX
                {
                    return false;
                }
                let raw_delta = Vec2::new(world.x - start_world.x, world.y - start_world.y);
                let translation =
                    self.snap_point_transform_move(start_aabb, raw_delta, keys.shift, keys.alt);
                let Some(Drag::PointTransform(drag)) = self.drag.as_mut() else {
                    return false;
                };
                drag.current_scale = Vec2::new(1.0, 1.0);
                drag.current_rotation = 0.0;
                drag.current_translation = translation;
                drag.moved = true;
                drag.preview_path = transform_path_points(
                    &drag.base_path,
                    drag.base_transform,
                    &drag.points,
                    drag.current_pivot_world,
                    Vec2::new(1.0, 1.0),
                    0.0,
                    translation,
                );
            }
            PointTransformKind::Rotate => {
                let Some(Drag::PointTransform(drag)) = self.drag.as_mut() else {
                    return false;
                };
                let center = Vec2::new(
                    (drag.start_aabb.min.x + drag.start_aabb.max.x) * 0.5,
                    (drag.start_aabb.min.y + drag.start_aabb.max.y) * 0.5,
                );
                let cs = viewport.world_to_screen(center);
                let start_angle = (drag.start_screen.y - cs.y).atan2(drag.start_screen.x - cs.x);
                let cur_angle = (screen.y - cs.y).atan2(screen.x - cs.x);
                let raw = wrap_pi(cur_angle - start_angle);
                let angle = if keys.shift {
                    let step = std::f32::consts::FRAC_PI_4;
                    (raw / step).round() * step
                } else {
                    raw
                };
                drag.current_pivot_world = center;
                drag.current_scale = Vec2::new(1.0, 1.0);
                drag.current_rotation = angle;
                drag.current_translation = Vec2::ZERO;
                drag.moved = true;
                drag.preview_path = transform_path_points(
                    &drag.base_path,
                    drag.base_transform,
                    &drag.points,
                    center,
                    Vec2::new(1.0, 1.0),
                    angle,
                    Vec2::ZERO,
                );
            }
        }
        true
    }

    pub(super) fn finish_point_transform_drag(&mut self, drag: PointTransformDrag) {
        self.end_snap();
        if !drag.moved {
            return;
        }
        let _ = self.session.exec(TransformPathPoints {
            id: drag.id,
            points: drag.points,
            pivot_world: Some(drag.current_pivot_world),
            scale: drag.current_scale,
            rotation: drag.current_rotation,
            translation: drag.current_translation,
        });
    }

    pub(super) fn point_transform_overlay(
        &self,
        theme: &Theme,
        density: Density,
    ) -> Option<AnyElement> {
        let tbox = self.current_point_transform_box()?;
        let active_kind = match &self.drag {
            Some(Drag::PointTransform(drag)) => Some(drag.kind),
            _ => None,
        };
        let stroke_w = theme.handle.selection_width.max(1.0);
        let accent = to_hsla(theme.handle.handle_color);
        let corners = tbox.corners;
        let top_mid = tbox.mids[0];
        let rot_pt = tbox.rot_pt;

        let outline = canvas(
            |bounds, _, _| bounds,
            move |bounds, _, window, _| {
                let o = bounds.origin;
                let mut pb = PathBuilder::stroke(px(stroke_w));
                pb.move_to(point(o.x + corners[0].x, o.y + corners[0].y));
                pb.line_to(point(o.x + corners[1].x, o.y + corners[1].y));
                pb.line_to(point(o.x + corners[2].x, o.y + corners[2].y));
                pb.line_to(point(o.x + corners[3].x, o.y + corners[3].y));
                pb.close();
                if let Ok(path) = pb.build() {
                    window.paint_path(path, accent);
                }
                let mut stem = PathBuilder::stroke(px(stroke_w));
                stem.move_to(point(o.x + top_mid.x, o.y + top_mid.y));
                stem.line_to(point(o.x + rot_pt.x, o.y + rot_pt.y));
                if let Ok(path) = stem.build() {
                    window.paint_path(path, accent);
                }
            },
        )
        .absolute()
        .inset_0();

        let mut layer = div().absolute().inset_0().child(outline);
        for (handle, pos) in tbox.active_handles {
            let is_active = active_kind == Some(PointTransformKind::Scale { handle });
            let size_px = if is_active {
                chrome_layout::SELECTION_HANDLE + 2.0
            } else {
                chrome_layout::SELECTION_HANDLE
            };
            let half = size_px * 0.5;
            layer = layer.child(
                div()
                    .absolute()
                    .left(pos.x - px(half))
                    .top(pos.y - px(half))
                    .w(px(size_px))
                    .h(px(size_px))
                    .cursor(handle.cursor_rotated(tbox.rot_deg))
                    .child(
                        CanvasHandle::square()
                            .size(px(size_px))
                            .selected(true)
                            .active(is_active)
                            .cursor(handle.cursor_rotated(tbox.rot_deg))
                            .theme(theme.clone())
                            .density(density),
                    ),
            );
        }
        let rot_active = active_kind == Some(PointTransformKind::Rotate);
        let rot_size = if rot_active {
            chrome_layout::SELECTION_HANDLE + 2.0
        } else {
            chrome_layout::SELECTION_HANDLE
        };
        let rot_half = rot_size * 0.5;
        layer = layer.child(
            div()
                .absolute()
                .left(rot_pt.x - px(rot_half))
                .top(rot_pt.y - px(rot_half))
                .w(px(rot_size))
                .h(px(rot_size))
                .cursor(CursorStyle::PointingHand)
                .child(
                    CanvasHandle::square()
                        .shape(HandleShape::Circle)
                        .size(px(rot_size))
                        .selected(true)
                        .active(rot_active)
                        .cursor(CursorStyle::PointingHand)
                        .theme(theme.clone())
                        .density(density),
                ),
        );
        Some(layer.into_any_element())
    }

    pub(super) fn delete_selected_path_points_exec(
        &mut self,
        id: ObjectId,
        points: Vec<AnchorRef>,
    ) -> bool {
        match self.session.exec(DeletePathPoints { id, points }) {
            OpResult::Done(DeletePathPointsResult::Updated) => {
                self.path_edit.points.clear();
                self.path_edit.sync_key_point();
                self.path_edit.round = None;
                self.path_edit.round_open = false;
                self.path_edit.hover_insert = None;
                self.path_edit.hover_continue_cursor = None;
                if let Some(Payload::Path(path)) = self.session.document().object_payload(id) {
                    self.path_edit.active_contour = self
                        .path_edit
                        .active_contour
                        .min(path.contour_count().saturating_sub(1));
                }
                true
            }
            OpResult::Done(DeletePathPointsResult::DeletedObject) => {
                self.exit_path_edit();
                true
            }
            OpResult::Rejected(_) => false,
        }
    }

    pub(super) fn sync_path_edit_after_history(&mut self) {
        if self.session.context().mode() != EditorMode::EditPath {
            return;
        }
        let Some((_, path, _)) = self.selected_path() else {
            self.exit_path_edit();
            return;
        };
        let count = path.contour_count();
        if count == 0 {
            self.exit_path_edit();
            return;
        }
        self.path_edit.active_contour = self.path_edit.active_contour.min(count - 1);
        self.path_edit.points.retain(|p| {
            path.geometry
                .subpath(p.contour)
                .is_some_and(|sp| p.index < sp.points.len())
        });
        self.path_edit.sync_key_point();
        self.path_edit.round = None;
        self.path_edit.round_open = false;
        self.path_edit.hover_insert = None;
        self.path_edit.hover_continue_cursor = None;
    }
}

/// Builds a standalone [`ClipboardBundle`] from the currently selected path anchors.
pub(super) fn build_path_points_clipboard_bundle(
    source_path: &VectorPath,
    transform: Transform2D,
    points: &[PathPointRef],
) -> Option<ClipboardBundle> {
    let refs: Vec<AnchorRef> = points
        .iter()
        .map(|p| AnchorRef {
            contour: p.contour,
            anchor: p.index,
        })
        .collect();
    let subpaths = extract_path_subpaths_world(source_path, transform, &refs);
    if subpaths.is_empty() {
        return None;
    }
    let mut extracted = VectorPath::from_geometry(PathData::new(subpaths, source_path.fill_rule()));
    extracted.fill = source_path.fill;
    extracted.stroke = source_path.stroke;
    extracted.stroke_width = source_path.stroke_width;
    extracted.stroke_cap = source_path.stroke_cap;
    extracted.stroke_join = source_path.stroke_join;
    extracted.stroke_miter_limit = source_path.stroke_miter_limit;
    extracted.stroke_align = source_path.stroke_align;
    extracted.border_dashed = source_path.border_dashed;
    extracted.border_dash_length = source_path.border_dash_length;
    extracted.border_dash_gap = source_path.border_dash_gap;
    let shift = extracted.shift_to_origin();
    let bounds_size = extracted.size();
    Some(ClipboardBundle {
        objects: vec![ClipboardObject {
            name: "Path".to_string(),
            parent: None,
            transform: Transform2D {
                translation: shift,
                ..Transform2D::IDENTITY
            },
            payload: Payload::Path(extracted),
        }],
        connections: Vec::new(),
        bounds_min: shift,
        bounds_size,
        assets: Vec::new(),
    })
}

/// Extracts all world-space subpaths from any `Payload::Path` objects inside `bundle`.
pub(super) fn extract_world_subpaths_from_bundle(
    bundle: &ClipboardBundle,
) -> Option<(Vec<SubPath>, Aabb)> {
    let mut subpaths = Vec::new();
    let mut aabb_points = Vec::new();
    for obj in &bundle.objects {
        let Payload::Path(p) = &obj.payload else {
            continue;
        };
        let geom = if p.corner_radius > 0.0001 {
            p.resolved_geometry(obj.transform.scale).into_owned()
        } else {
            p.geometry.clone()
        };
        let affine = obj.transform.to_affine(p.size());
        for sp in geom.subpaths {
            if !sp.is_valid() {
                continue;
            }
            let world_sp = sp.transformed(affine);
            for pt in &world_sp.points {
                for sample in pt.samples() {
                    aabb_points.push(Vec2::new(sample.x as f32, sample.y as f32));
                }
            }
            subpaths.push(world_sp);
        }
    }
    if subpaths.is_empty() {
        return None;
    }
    let aabb = Aabb::from_points(aabb_points)?;
    Some((subpaths, aabb))
}

pub(super) fn translate_world_subpaths(subpaths: &mut [SubPath], delta: Vec2) {
    if delta.x.abs() < 1e-6 && delta.y.abs() < 1e-6 {
        return;
    }
    let dx = f64::from(delta.x);
    let dy = f64::from(delta.y);
    for sp in subpaths {
        for pt in &mut sp.points {
            pt.anchor.x += dx;
            pt.anchor.y += dy;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::Viewport;

    #[test]
    fn compute_scale_params_handles_corner_aspect_shift_and_alt() {
        let aabb = Aabb {
            min: Vec2::new(10.0, 20.0),
            max: Vec2::new(110.0, 70.0),
        };
        // Corner SE with locked aspect (shift=false, alt=false).
        let (pivot, scale) = compute_scale_params(
            aabb,
            ScaleHandle::SouthEast,
            Vec2::new(100.0, 10.0),
            false,
            false,
            None,
        );
        assert_eq!(pivot, Vec2::new(10.0, 20.0));
        assert!((scale.x - 2.0).abs() < 1e-4);
        assert!((scale.y - 2.0).abs() < 1e-4);

        // Snapped axis overrides the larger delta on aspect-locked corner drags.
        let (_, y_snapped_scale) = compute_scale_params(
            aabb,
            ScaleHandle::SouthEast,
            Vec2::new(100.0, 25.0),
            false,
            false,
            Some(Axis::Y),
        );
        assert!((y_snapped_scale.x - 1.5).abs() < 1e-4);
        assert!((y_snapped_scale.y - 1.5).abs() < 1e-4);

        // Free corner (shift=true, alt=false).
        let (_, free_scale) = compute_scale_params(
            aabb,
            ScaleHandle::SouthEast,
            Vec2::new(100.0, 50.0),
            true,
            false,
            None,
        );
        assert!((free_scale.x - 2.0).abs() < 1e-4);
        assert!((free_scale.y - 2.0).abs() < 1e-4);

        // Alt centers pivot and doubles extent change.
        let (alt_pivot, alt_scale) = compute_scale_params(
            aabb,
            ScaleHandle::East,
            Vec2::new(25.0, 0.0),
            false,
            true,
            None,
        );
        assert_eq!(alt_pivot, Vec2::new(60.0, 45.0));
        assert!((alt_scale.x - 1.5).abs() < 1e-4);
        assert!((alt_scale.y - 1.0).abs() < 1e-4);
    }

    #[test]
    fn hit_transform_box_handle_finds_rotation_and_scale_handles() {
        let aabb = Aabb {
            min: Vec2::new(100.0, 100.0),
            max: Vec2::new(200.0, 160.0),
        };
        let viewport = Viewport::new(Vec2::new(800.0, 600.0));
        let center = Vec2::new(150.0, 130.0);
        let tbox = transform_box_from_aabb(
            aabb,
            viewport,
            center,
            Vec2::new(1.0, 1.0),
            0.0,
            Vec2::ZERO,
        )
        .expect("box");
        let rot = Vec2::new(tbox.rot_pt.x.as_f32(), tbox.rot_pt.y.as_f32());
        assert_eq!(
            hit_transform_box_handle(&tbox, rot),
            Some(PointTransformKind::Rotate)
        );
        let nw = Vec2::new(tbox.corners[0].x.as_f32(), tbox.corners[0].y.as_f32());
        assert_eq!(
            hit_transform_box_handle(&tbox, nw),
            Some(PointTransformKind::Scale {
                handle: ScaleHandle::NorthWest
            })
        );
        assert_eq!(hit_transform_box_handle(&tbox, Vec2::new(150.0, 130.0)), None);

        let moved = transform_box_from_aabb(
            aabb,
            viewport,
            center,
            Vec2::new(1.0, 1.0),
            0.0,
            Vec2::new(25.0, -15.0),
        )
        .expect("moved box");
        assert!(((moved.corners[0].x - tbox.corners[0].x).as_f32() - 25.0).abs() < 1e-3);
        assert!(((moved.corners[0].y - tbox.corners[0].y).as_f32() + 15.0).abs() < 1e-3);
        assert!(((moved.rot_pt.x - tbox.rot_pt.x).as_f32() - 25.0).abs() < 1e-3);
        assert!(((moved.rot_pt.y - tbox.rot_pt.y).as_f32() + 15.0).abs() < 1e-3);
    }

    #[test]
    fn clipboard_bundle_round_trips_path_points_and_subpaths() {
        let rect = VectorPath::rectangle(80.0, 40.0, 0.0);
        let xform = Transform2D {
            translation: Vec2::new(20.0, 30.0),
            ..Transform2D::IDENTITY
        };
        let pts = vec![
            PathPointRef {
                contour: 0,
                index: 0,
            },
            PathPointRef {
                contour: 0,
                index: 1,
            },
            PathPointRef {
                contour: 0,
                index: 2,
            },
            PathPointRef {
                contour: 0,
                index: 3,
            },
        ];
        let bundle = build_path_points_clipboard_bundle(&rect, xform, &pts).expect("bundle");
        let json = bundle.encode_json().expect("encode");
        let decoded = ClipboardBundle::decode_json(&json).expect("decode");
        let (subpaths, aabb) = extract_world_subpaths_from_bundle(&decoded).expect("extract");
        assert_eq!(subpaths.len(), 1);
        assert!(subpaths[0].closed);
        assert!((aabb.min.x - 20.0).abs() < 1e-3);
        assert!((aabb.min.y - 30.0).abs() < 1e-3);
        assert!((aabb.max.x - 100.0).abs() < 1e-3);
        assert!((aabb.max.y - 70.0).abs() < 1e-3);
    }
}
