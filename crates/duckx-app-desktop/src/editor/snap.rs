//! Gesture-scoped snap targets and smart-guide overlay.
//!
//! Targets are captured once when a gesture starts. Samples only query them.

use duckx_core::{
    Axis, SNAP_TARGET_BUDGET, SnapConfig, SnapGuideOverlay, SnapPoint, SnapQuery, SnapRect,
    SnapTargets,
};
use gpui::Hsla;

use super::*;

pub(crate) struct SnapState {
    pub targets: Option<SnapTargets>,
    pub last_guides: Vec<SnapGuideOverlay>,
    /// Alt is held, so the current sample ignores targets.
    pub bypass: bool,
}

impl SnapState {
    pub fn reset(&mut self) {
        self.targets = None;
        self.last_guides.clear();
        self.bypass = false;
    }
}

impl Default for SnapState {
    fn default() -> Self {
        Self {
            targets: None,
            last_guides: Vec::new(),
            bypass: false,
        }
    }
}

impl Editor {
    pub(super) fn begin_snap(&mut self, exclude: &[ObjectId]) {
        self.snap.targets = Some(self.build_targets(exclude));
        self.snap.last_guides.clear();
        self.snap.bypass = false;
    }

    pub(super) fn end_snap(&mut self) {
        self.snap.reset();
    }

    fn build_targets(&self, exclude: &[ObjectId]) -> SnapTargets {
        let viewport = self.session.context().viewport();
        let zoom = viewport.zoom().max(0.05);
        let margin = (6.0 / zoom * 8.0).max(64.0);
        let bounds = viewport.world_bounds();
        let region = Aabb {
            min: Vec2::new(bounds.min.x - margin, bounds.min.y - margin),
            max: Vec2::new(bounds.max.x + margin, bounds.max.y + margin),
        };
        let focus = self
            .last_cursor_screen
            .map(|screen| viewport.screen_to_world(screen))
            .unwrap_or(Vec2::new(
                (region.min.x + region.max.x) * 0.5,
                (region.min.y + region.max.y) * 0.5,
            ));
        SnapTargets::collect(
            self.session.document(),
            region,
            focus,
            exclude,
            SNAP_TARGET_BUDGET,
        )
    }

    fn snap_config(&self) -> SnapConfig {
        let zoom = f64::from(self.session.context().viewport().zoom().max(0.05));
        SnapConfig {
            threshold_world: 6.0 / zoom,
            grid: self
                .themes
                .show_grid
                .then_some(f64::from(crate::project::GRID_WORLD)),
            enabled: true,
        }
    }

    fn selection_exclude(&self) -> Vec<ObjectId> {
        let selected: Vec<ObjectId> = self.session.selection().iter().collect();
        expand_frame_members(self.session.document(), &selected)
    }

    pub(super) fn update_active_modal(&mut self, screen: Vec2, keys: GestureKeys, duplicate: bool) {
        let mut effective = handle_keys(keys);
        effective.alt |= duplicate;
        self.snap.bypass = keys.alt;
        match self.session.active_modal() {
            Some(ModalKind::Translate) => {
                if self.snap.targets.is_none() {
                    let exclude = self.selection_exclude();
                    self.begin_snap(&exclude);
                }
                let _ = self.session.modal_update_keys(screen, effective);
                if keys.alt {
                    let _ = self.session.modal_set_snap_offset(Vec2::ZERO);
                    self.snap.last_guides.clear();
                } else {
                    self.apply_translate_snap();
                }
            }
            Some(ModalKind::Scale) => {
                if self.snap.targets.is_none() {
                    let exclude = self.selection_exclude();
                    self.begin_snap(&exclude);
                }
                let screen = if keys.alt {
                    self.snap.last_guides.clear();
                    screen
                } else {
                    self.snapped_scale_screen(screen, keys.shift)
                };
                let _ = self.session.modal_update_keys(screen, effective);
            }
            Some(_) => {
                let _ = self.session.modal_update_keys(screen, effective);
            }
            None => {}
        }
    }

    fn apply_translate_snap(&mut self) {
        let Some(rect) = self.moving_tight_rect() else {
            let _ = self.session.modal_set_snap_offset(Vec2::ZERO);
            self.snap.last_guides.clear();
            return;
        };
        let result = {
            let Some(targets) = self.snap.targets.as_ref() else {
                return;
            };
            SnapQuery::resolve_bounds(rect, targets, &self.snap_config())
        };
        self.snap.last_guides = result.guides;
        let _ = self.session.modal_set_snap_offset(Vec2::new(
            result.snapped_delta.x as f32,
            result.snapped_delta.y as f32,
        ));
    }

    fn moving_tight_rect(&self) -> Option<SnapRect> {
        let ids = self.selection_exclude();
        let mut union: Option<Aabb> = None;
        for id in ids {
            let Some(bounds) = self.session.document().object_tight_aabb(id) else {
                continue;
            };
            union = Some(match union {
                None => bounds,
                Some(have) => Aabb {
                    min: Vec2::new(have.min.x.min(bounds.min.x), have.min.y.min(bounds.min.y)),
                    max: Vec2::new(have.max.x.max(bounds.max.x), have.max.y.max(bounds.max.y)),
                },
            });
        }
        union.map(|bounds| {
            SnapRect::new(
                f64::from(bounds.min.x),
                f64::from(bounds.min.y),
                f64::from(bounds.max.x),
                f64::from(bounds.max.y),
            )
        })
    }

    fn snapped_scale_screen(&mut self, screen: Vec2, shift: bool) -> Vec2 {
        let Some(handle) = self.session.active_scale_handle() else {
            return screen;
        };
        let rotation = self
            .session
            .selection_group_frame()
            .map(|frame| frame.rotation)
            .unwrap_or(0.0);
        if rotation.abs() > 1e-3 {
            self.snap.last_guides.clear();
            return screen;
        }
        let (allow_x, allow_y, lock_aspect) = scale_axis_mask(handle, shift);
        let viewport = self.session.context().viewport();
        let world = viewport.screen_to_world(screen);
        let result = {
            let Some(targets) = self.snap.targets.as_ref() else {
                return screen;
            };
            SnapQuery::resolve_point_with(
                SnapPoint::new(f64::from(world.x), f64::from(world.y)),
                targets,
                &[],
                &self.snap_config(),
                allow_x,
                allow_y,
                lock_aspect,
            )
        };
        self.snap.last_guides = result.guides;
        viewport.world_to_screen(Vec2::new(
            world.x + result.snapped_delta.x as f32,
            world.y + result.snapped_delta.y as f32,
        ))
    }

    /// Snaps `world`, optionally keeping the delta on `axis` (Shift constraint).
    pub(super) fn snap_world(
        &mut self,
        world: Vec2,
        siblings: &[Vec2],
        axis: Option<Vec2>,
        alt: bool,
    ) -> Vec2 {
        self.snap.bypass = alt;
        if alt {
            self.snap.last_guides.clear();
            return world;
        }
        if self.snap.targets.is_none() {
            self.begin_snap(&[]);
        }
        let extras: Vec<SnapPoint> = siblings
            .iter()
            .map(|point| SnapPoint::new(f64::from(point.x), f64::from(point.y)))
            .collect();
        let result = {
            let Some(targets) = self.snap.targets.as_ref() else {
                return world;
            };
            SnapQuery::resolve_point_with(
                SnapPoint::new(f64::from(world.x), f64::from(world.y)),
                targets,
                &extras,
                &self.snap_config(),
                true,
                true,
                false,
            )
        };
        let mut delta = Vec2::new(result.snapped_delta.x as f32, result.snapped_delta.y as f32);
        if let Some(axis) = axis {
            delta = project_onto(delta, axis);
            self.snap.last_guides = filter_guides_along(result.guides, axis);
        } else {
            self.snap.last_guides = result.guides;
        }
        Vec2::new(world.x + delta.x, world.y + delta.y)
    }

    pub(super) fn box_draft_world_corners(
        &self,
        draft: &BoxDraft,
    ) -> (Vec2, Vec2, f32, Vec<SnapGuideOverlay>) {
        let viewport = self.session.context().viewport();
        let current_screen =
            drag_corner(draft.origin_screen, draft.current_screen, draft.constrain);
        let raw_origin = viewport.screen_to_world(draft.origin_screen);
        let raw_current = viewport.screen_to_world(current_screen);
        let distance = (current_screen.x - draft.origin_screen.x)
            .hypot(current_screen.y - draft.origin_screen.y);
        if self.snap.bypass || self.snap.targets.is_none() {
            return (raw_origin, raw_current, distance, Vec::new());
        }
        let Some(targets) = self.snap.targets.as_ref() else {
            return (raw_origin, raw_current, distance, Vec::new());
        };
        let cfg = self.snap_config();
        let origin_hit = SnapQuery::resolve_point(
            SnapPoint::new(f64::from(raw_origin.x), f64::from(raw_origin.y)),
            targets,
            &cfg,
        );
        let origin = Vec2::new(
            raw_origin.x + origin_hit.snapped_delta.x as f32,
            raw_origin.y + origin_hit.snapped_delta.y as f32,
        );
        let base_current = if draft.constrain {
            drag_corner(origin, raw_current, true)
        } else {
            raw_current
        };
        let current_hit = SnapQuery::resolve_point(
            SnapPoint::new(f64::from(base_current.x), f64::from(base_current.y)),
            targets,
            &cfg,
        );
        let mut delta = Vec2::new(
            current_hit.snapped_delta.x as f32,
            current_hit.snapped_delta.y as f32,
        );
        let mut guides = current_hit.guides;
        if draft.constrain {
            let axis = Vec2::new(base_current.x - origin.x, base_current.y - origin.y);
            delta = project_onto(delta, axis);
            guides = filter_guides_along(guides, axis);
        }
        let current = Vec2::new(base_current.x + delta.x, base_current.y + delta.y);
        guides.extend(origin_hit.guides);
        (origin, current, distance, guides)
    }

    pub(super) fn sync_box_snap_guides(&mut self) {
        let Some(Drag::BoxDraft(draft)) = &self.drag else {
            return;
        };
        let draft = BoxDraft {
            kind: draft.kind,
            origin_screen: draft.origin_screen,
            current_screen: draft.current_screen,
            constrain: draft.constrain,
        };
        let (_, _, _, guides) = self.box_draft_world_corners(&draft);
        self.snap.last_guides = guides;
    }

    pub(super) fn prepare_anchor_drag(
        &mut self,
        world: Vec2,
        transform: Transform2D,
        keys: GestureKeys,
    ) -> (Vec2, GestureKeys) {
        let Some(Drag::Point(drag)) = &self.drag else {
            return (world, keys);
        };
        if !matches!(drag.grab, Grab::Anchor) {
            return (world, keys);
        }
        let siblings = sibling_anchors(drag, transform);
        let local = transform.unmap_point(world, drag.pivot);
        let delta = anchor_delta(drag.start_local, local, keys.shift);
        let constrained_local =
            Vec2::new(drag.start_local.x + delta.x, drag.start_local.y + delta.y);
        let constrained = transform.map_point(constrained_local, drag.pivot);
        let axis = if keys.shift {
            let local_axis = if delta.x.abs() >= delta.y.abs() {
                Vec2::new(1.0, 0.0)
            } else {
                Vec2::new(0.0, 1.0)
            };
            Some(transform.map_vector(local_axis))
        } else {
            None
        };
        let snapped = self.snap_world(constrained, &siblings, axis, keys.alt);
        (
            snapped,
            GestureKeys {
                shift: false,
                control: keys.control,
                alt: keys.alt,
            },
        )
    }

    pub(crate) fn snap_guide_layer(&self, theme: &Theme) -> Option<AnyElement> {
        if self.snap.bypass || self.snap.last_guides.is_empty() {
            return None;
        }
        let viewport = self.session.context().viewport();
        let accent = to_hsla(theme.accent);
        let mut marks = Vec::new();
        for guide in &self.snap.last_guides {
            match *guide {
                SnapGuideOverlay::AlignmentLine {
                    axis,
                    coord,
                    span_min,
                    span_max,
                    ..
                } => {
                    let (from, to) = match axis {
                        Axis::X => (
                            viewport.world_to_screen(Vec2::new(coord as f32, span_min as f32)),
                            viewport.world_to_screen(Vec2::new(coord as f32, span_max as f32)),
                        ),
                        Axis::Y => (
                            viewport.world_to_screen(Vec2::new(span_min as f32, coord as f32)),
                            viewport.world_to_screen(Vec2::new(span_max as f32, coord as f32)),
                        ),
                    };
                    marks.push(GuideMark::Line(from, to));
                }
                SnapGuideOverlay::TargetPoint { at, .. } => {
                    marks.push(GuideMark::Cross(
                        viewport.world_to_screen(Vec2::new(at.x as f32, at.y as f32)),
                    ));
                }
            }
        }
        if marks.is_empty() {
            return None;
        }
        Some(
            canvas(
                |bounds, _, _| bounds,
                move |bounds, _, window, _| paint_guides(bounds, &marks, accent, window),
            )
            .size_full()
            .into_any_element(),
        )
    }
}

fn scale_axis_mask(handle: ResizeHandle, shift: bool) -> (bool, bool, bool) {
    let (x, y) = match handle {
        ResizeHandle::North | ResizeHandle::South => (false, true),
        ResizeHandle::East | ResizeHandle::West => (true, false),
        ResizeHandle::NorthWest
        | ResizeHandle::NorthEast
        | ResizeHandle::SouthEast
        | ResizeHandle::SouthWest => (true, true),
    };
    (x, y, x && y && !shift)
}

fn sibling_anchors(drag: &PointDrag, transform: Transform2D) -> Vec<Vec2> {
    let moving: HashSet<usize> = drag.originals.iter().map(|(index, _)| *index).collect();
    drag.path
        .contour_points(drag.contour)
        .into_iter()
        .enumerate()
        .filter(|(index, _)| !moving.contains(index))
        .map(|(_, point)| transform.map_point(point.anchor, drag.pivot))
        .collect()
}

fn project_onto(delta: Vec2, axis: Vec2) -> Vec2 {
    let len2 = axis.x * axis.x + axis.y * axis.y;
    if len2 < 1e-8 {
        return Vec2::ZERO;
    }
    let t = (delta.x * axis.x + delta.y * axis.y) / len2;
    Vec2::new(axis.x * t, axis.y * t)
}

fn filter_guides_along(guides: Vec<SnapGuideOverlay>, axis: Vec2) -> Vec<SnapGuideOverlay> {
    let ax = axis.x.abs();
    let ay = axis.y.abs();
    let limit = ax.max(ay).max(1.0) * 1e-3;
    if (ax - ay).abs() <= limit {
        return guides;
    }
    let along_x = ax > ay;
    guides
        .into_iter()
        .filter(|guide| match guide {
            SnapGuideOverlay::AlignmentLine { axis: Axis::X, .. } => along_x,
            SnapGuideOverlay::AlignmentLine { axis: Axis::Y, .. } => !along_x,
            SnapGuideOverlay::TargetPoint { .. } => true,
        })
        .collect()
}

enum GuideMark {
    Line(Vec2, Vec2),
    Cross(Vec2),
}

fn paint_guides(bounds: Bounds<Pixels>, marks: &[GuideMark], accent: Hsla, window: &mut Window) {
    let origin = bounds.origin;
    for mark in marks {
        match mark {
            GuideMark::Line(from, to) => {
                stroke_line(origin, *from, *to, accent, window);
            }
            GuideMark::Cross(at) => {
                let arm = 4.0;
                stroke_line(
                    origin,
                    Vec2::new(at.x - arm, at.y),
                    Vec2::new(at.x + arm, at.y),
                    accent,
                    window,
                );
                stroke_line(
                    origin,
                    Vec2::new(at.x, at.y - arm),
                    Vec2::new(at.x, at.y + arm),
                    accent,
                    window,
                );
            }
        }
    }
}

fn stroke_line(origin: Point<Pixels>, from: Vec2, to: Vec2, accent: Hsla, window: &mut Window) {
    let mut path = PathBuilder::stroke(px(1.0));
    path.move_to(point(origin.x + px(from.x), origin.y + px(from.y)));
    path.line_to(point(origin.x + px(to.x), origin.y + px(to.y)));
    if let Ok(built) = path.build() {
        window.paint_path(built, accent);
    }
}
