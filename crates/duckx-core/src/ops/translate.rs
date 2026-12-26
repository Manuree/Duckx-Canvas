//! Modal transform gestures (ROADMAP 2.4, Phase 3.2).
//!
//! `invoke` stores each selected transform once. `modal_update` writes the
//! live placement from that baseline and does not append history. `confirm`
//! commits one edit. `cancel` puts the baselines back.
//!
//! Scale pins the opposite edge of the reference object. Corner handles keep
//! the baseline aspect unless Shift is held, matching the legacy handle keys
//! (`keep_aspect = !shift`). Without `Ctrl`, resizing updates only the outer
//! frame (`Transform2D::scale` for [`ResizeMode::TransformScale`] objects;
//! payload `(width, height)` with unit transform scale for
//! [`ResizeMode::FrameBounds`] objects such as `Text`), leaving authored
//! content metrics and border/corner styles fixed. Holding `Ctrl` during a
//! scale drag proportionally scales payload parameters
//! ([`Payload::scale_parameters`]: `font_size`, `line_height`, `padding`,
//! `corner_radius`, `stroke_width`, and active dash length/gap for `Text`;
//! `corner_radius`, `stroke_width`, and active dash length/gap for `Path`) from
//! the baseline captured at gesture start; releasing `Ctrl` mid-drag restores
//! baseline parameters cleanly. Rotate spins every selected object around its
//! own center; Shift snaps that rotation to 45° the same way the legacy drag
//! did (snap the delta, then snap the sum). A selected group scales and rotates
//! its members around the member bounds. The stored group frame follows that box.

use std::collections::HashSet;

use crate::context::{Context, Viewport};
use crate::data::{Document, Line, Payload, ResizeMode, expand_group_members, is_group};
use crate::math::{Transform2D, Vec2};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OpReject, OpResult};
use crate::session::Session;
use crate::{ConnectionId, ObjectId};

const MIN_EXTENT: f32 = 8.0;
const SLOW_MOVE_FACTOR: f32 = 0.1;

/// Which modal gesture is running. Only one variant is live at a time.
#[derive(Clone, Debug, PartialEq)]
pub enum ActiveModalOp {
    Translate(TranslateModal),
    Scale(ScaleModal),
    Rotate(RotateModal),
    LineEndpoint(LineEndpointModal),
    PayloadEdit(PayloadEditModal),
}

impl ActiveModalOp {
    pub fn kind(&self) -> ModalKind {
        match self {
            ActiveModalOp::Translate(_) => ModalKind::Translate,
            ActiveModalOp::Scale(_) => ModalKind::Scale,
            ActiveModalOp::Rotate(_) => ModalKind::Rotate,
            ActiveModalOp::LineEndpoint(_) => ModalKind::LineEndpoint,
            ActiveModalOp::PayloadEdit(_) => ModalKind::PayloadEdit,
        }
    }
}

/// Public name of the active gesture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModalKind {
    Translate,
    Scale,
    Rotate,
    LineEndpoint,
    PayloadEdit,
}

/// Interactive payload edit gesture (such as dragging a bar, seam, or ASCII stroke).
#[derive(Clone, Debug, PartialEq)]
pub struct PayloadEditModal {
    id: ObjectId,
    kind: CommittedEdit,
    baseline: Payload,
}

/// Which endpoint of a [`Line`] is being dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineEndpoint {
    Start,
    End,
}

/// Modifier keys read while a handle or move drag is live.
///
/// `shift` is VK_SHIFT, `control` is VK_CONTROL (not the platform command key),
/// and `alt` is VK_MENU / Alt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HandleKeys {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
}

/// Which selection handle a scale gesture pins against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeHandle {
    North,
    East,
    South,
    West,
    NorthWest,
    NorthEast,
    SouthEast,
    SouthWest,
}

impl ResizeHandle {
    /// `(x, y)` signs of the moving edge. `+1` is east or south.
    fn signs(self) -> (i8, i8) {
        match self {
            ResizeHandle::North => (0, -1),
            ResizeHandle::East => (1, 0),
            ResizeHandle::South => (0, 1),
            ResizeHandle::West => (-1, 0),
            ResizeHandle::NorthWest => (-1, -1),
            ResizeHandle::NorthEast => (1, -1),
            ResizeHandle::SouthEast => (1, 1),
            ResizeHandle::SouthWest => (-1, 1),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct DuplicateDrag {
    original_selection: Vec<ObjectId>,
    clones: Vec<ObjectId>,
    connections: Vec<ConnectionId>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TranslateModal {
    last_world: Vec2,
    accumulated: Vec2,
    /// Last gesture delta written before a snap correction.
    placed: Vec2,
    /// World-space correction from [`Session::modal_set_snap_offset`].
    snap_offset: Vec2,
    baselines: Vec<(ObjectId, Transform2D)>,
    duplicated: Option<DuplicateDrag>,
}

impl TranslateModal {
    pub(crate) fn has_duplicates(&self) -> bool {
        self.duplicated.is_some()
    }

    fn step_delta(&mut self, viewport: Viewport, screen: Vec2, keys: HandleKeys) -> Vec2 {
        let current_world = viewport.screen_to_world(screen);
        let raw_step = Vec2::new(
            current_world.x - self.last_world.x,
            current_world.y - self.last_world.y,
        );
        self.last_world = current_world;
        let scale = if keys.control { SLOW_MOVE_FACTOR } else { 1.0 };
        self.accumulated.x += raw_step.x * scale;
        self.accumulated.y += raw_step.y * scale;
        if keys.shift {
            snap_to_45_degree_ray(self.accumulated)
        } else {
            self.accumulated
        }
    }

    fn place(&self, document: &mut Document, delta: Vec2) {
        for (id, baseline) in &self.baselines {
            let mut next = *baseline;
            next.translation.x += delta.x;
            next.translation.y += delta.y;
            document.set_transform(*id, next);
        }
    }

    fn spawn_duplicates(&mut self, document: &mut Document, context: &mut Context) {
        if self.duplicated.is_some() {
            return;
        }
        // Snap originals back to baseline before cloning so mid-drag Alt leaves originals untouched.
        for (id, baseline) in &self.baselines {
            document.set_transform(*id, *baseline);
        }
        let original_selection: Vec<ObjectId> = context.selection().iter().collect();
        let mut move_set: HashSet<ObjectId> = self.baselines.iter().map(|(id, _)| *id).collect();
        move_set.extend(document.flows_between(&move_set));

        let mut expanded: Vec<ObjectId> = move_set.iter().copied().collect();
        let mut cursor = 0;
        while cursor < expanded.len() {
            let id = expanded[cursor];
            if crate::data::is_node_group(document, id) {
                for child in document.children(id) {
                    if !expanded.contains(&child) {
                        expanded.push(child);
                    }
                }
            }
            cursor += 1;
        }
        let all_sources_set: HashSet<ObjectId> = expanded.into_iter().collect();
        let sources: Vec<ObjectId> = document
            .stack_order()
            .into_iter()
            .filter(|id| all_sources_set.contains(id))
            .collect();
        let mut clones = Vec::with_capacity(sources.len());
        let mut clone_baselines = Vec::with_capacity(move_set.len());
        let mut source_to_clone = std::collections::HashMap::with_capacity(sources.len());
        for source in sources {
            let Some(clone) = document.clone_object(source) else {
                for id in clones {
                    document.remove_object(id);
                }
                return;
            };
            let Some(baseline) = document.object(clone).map(|object| object.transform()) else {
                for id in clones {
                    document.remove_object(id);
                }
                document.remove_object(clone);
                return;
            };
            source_to_clone.insert(source, clone);
            clones.push(clone);
            if move_set.contains(&source) {
                clone_baselines.push((clone, baseline));
            }
        }
        for (&source, &clone) in &source_to_clone {
            if let Some(Payload::Flow(mut flow)) = document.object_payload(clone) {
                flow.remap_targets(None, Vec2::ZERO, |target| {
                    Some(source_to_clone.get(&target).copied().unwrap_or(target))
                });
                document.replace_payload(clone, Payload::Flow(flow));
            }
            let parent = document.object(source).and_then(|object| object.parent());
            if let Some(parent) = parent
                && let Some(&mapped) = source_to_clone.get(&parent)
            {
                let _ = document.set_parent(clone, Some(mapped));
            }
        }
        document.retarget_cloned_group_ports(&source_to_clone);

        let internal_specs: Vec<_> = document
            .connections_touching(&all_sources_set)
            .into_iter()
            .filter(|(_, conn)| {
                source_to_clone.contains_key(&conn.from_object)
                    && source_to_clone.contains_key(&conn.to_object)
            })
            .map(|(_, conn)| {
                (
                    source_to_clone[&conn.from_object],
                    conn.from_socket,
                    source_to_clone[&conn.to_object],
                    conn.to_socket,
                )
            })
            .collect();
        let mut connections = Vec::with_capacity(internal_specs.len());
        for (from_obj, from_sock, to_obj, to_sock) in internal_specs {
            if let Ok(cid) = document.connect(from_obj, from_sock, to_obj, to_sock) {
                connections.push(cid);
            }
        }

        context.selection_mut().clear();
        for &original in &original_selection {
            if let Some(&clone) = source_to_clone.get(&original) {
                context.selection_mut().select_add(clone);
            }
        }
        self.baselines = clone_baselines;
        self.duplicated = Some(DuplicateDrag {
            original_selection,
            clones,
            connections,
        });
    }

    fn restore(&self, session: &mut Session) {
        if let Some(dup) = &self.duplicated {
            for &cid in &dup.connections {
                session.document.disconnect(cid);
            }
            for &clone in &dup.clones {
                session.document.remove_object(clone);
            }
            session.select_set(dup.original_selection.iter().copied());
        } else {
            for (id, baseline) in &self.baselines {
                session.document.set_transform(*id, *baseline);
            }
        }
    }
}

fn snap_to_45_degree_ray(delta: Vec2) -> Vec2 {
    let len = delta.x.hypot(delta.y);
    if len < 1e-6 {
        return delta;
    }
    let step = std::f32::consts::FRAC_PI_4;
    let snapped = (delta.y.atan2(delta.x) / step).round() * step;
    Vec2::new(snapped.cos() * len, snapped.sin() * len)
}

/// Oriented bounding frame wrapping the current selection in world coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SelectionGroupFrame {
    pub center: Vec2,
    pub size: Vec2,
    pub rotation: f32,
    pub rotatable: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct ScaleBaseline {
    id: ObjectId,
    transform: Transform2D,
    size: Vec2,
    payload: Payload,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ScaleTarget {
    Reference(ObjectId),
    Group(SelectionGroupFrame),
}

/// Snapshot of the active scale gesture needed for diagonal-ray snapping in the shell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ActiveScaleSnap {
    pub handle: ResizeHandle,
    pub pin: Vec2,
    pub center: Vec2,
    pub start_handle: Vec2,
    pub grab_offset: Vec2,
    pub rotation: f32,
    pub min_factor: f32,
    pub min_factor_ctrl: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScaleModal {
    handle: ResizeHandle,
    target: ScaleTarget,
    baselines: Vec<ScaleBaseline>,
    /// Invisible group frame rewritten to the gesture box after members scale.
    fit_group: Option<ObjectId>,
    /// World-space offset `start_handle - origin_world` so clicking off-center of a handle
    /// does not cause a jump on the first drag tick.
    grab_offset: Vec2,
}

impl ScaleModal {
    fn apply(&self, document: &mut Document, viewport: Viewport, screen: Vec2, keys: HandleKeys) {
        match self.target {
            ScaleTarget::Reference(reference) => {
                self.apply_reference(reference, document, viewport, screen, keys)
            }
            ScaleTarget::Group(frame) => self.apply_group(frame, document, viewport, screen, keys),
        }
    }

    fn apply_reference(
        &self,
        reference: ObjectId,
        document: &mut Document,
        viewport: Viewport,
        screen: Vec2,
        keys: HandleKeys,
    ) {
        let Some(ref_entry) = self.baselines.iter().find(|entry| entry.id == reference) else {
            return;
        };
        let baseline = ref_entry.transform;
        let size = ref_entry.size;
        let pointer = viewport.screen_to_world(screen);
        let effective = Vec2::new(
            pointer.x + self.grab_offset.x,
            pointer.y + self.grab_offset.y,
        );
        let (axis_x, axis_y) = axes(baseline.rotation);
        let (sign_x, sign_y) = self.handle.signs();
        let base_w = size.x * baseline.scale.x.abs();
        let base_h = size.y * baseline.scale.y.abs();
        let half_w = base_w * 0.5;
        let half_h = base_h * 0.5;
        let center = center_of(baseline, size);
        let pin = pin_world_point(center, half_w, half_h, baseline.rotation, self.handle);
        let (anchor, extent_mul) = if keys.alt {
            (center, 2.0_f32)
        } else {
            (pin, 1.0_f32)
        };
        let from_anchor = Vec2::new(effective.x - anchor.x, effective.y - anchor.y);
        let corner = sign_x != 0 && sign_y != 0;
        let mut new_scale = baseline.scale;
        let mut used_half_w = half_w;
        let mut used_half_h = half_h;
        if corner && !keys.shift {
            let diag_mul = if keys.alt { 0.5_f32 } else { 1.0_f32 };
            let diag = Vec2::new(
                (f32::from(sign_x) * axis_x.x * base_w + f32::from(sign_y) * axis_y.x * base_h)
                    * diag_mul,
                (f32::from(sign_x) * axis_x.y * base_w + f32::from(sign_y) * axis_y.y * base_h)
                    * diag_mul,
            );
            let min_size = if keys.control {
                Vec2::new(MIN_EXTENT, MIN_EXTENT)
            } else {
                ref_entry.payload.min_frame_size()
            };
            let min_factor = min_uniform_factor(base_w, base_h, min_size);
            let factor = project_diagonal_factor(from_anchor, diag, min_factor);
            new_scale.x = baseline.scale.x * factor;
            new_scale.y = baseline.scale.y * factor;
            used_half_w = base_w * factor * 0.5;
            used_half_h = base_h * factor * 0.5;
        } else {
            let sign_base_x = if baseline.scale.x < 0.0 { -1.0 } else { 1.0 };
            let sign_base_y = if baseline.scale.y < 0.0 { -1.0 } else { 1.0 };
            if sign_x != 0 && size.x.abs() > 1e-4 {
                let full =
                    (extent_mul * f32::from(sign_x) * dot(from_anchor, axis_x)).max(MIN_EXTENT);
                new_scale.x = (full / size.x) * sign_base_x;
                used_half_w = full * 0.5;
            }
            if sign_y != 0 && size.y.abs() > 1e-4 {
                let full =
                    (extent_mul * f32::from(sign_y) * dot(from_anchor, axis_y)).max(MIN_EXTENT);
                new_scale.y = (full / size.y) * sign_base_y;
                used_half_h = full * 0.5;
            }
        }
        let new_center = if keys.alt {
            center
        } else {
            Vec2::new(
                pin.x
                    + f32::from(sign_x) * axis_x.x * used_half_w
                    + f32::from(sign_y) * axis_y.x * used_half_h,
                pin.y
                    + f32::from(sign_x) * axis_x.y * used_half_w
                    + f32::from(sign_y) * axis_y.y * used_half_h,
            )
        };
        let ratio_x = ratio(new_scale.x, baseline.scale.x);
        let ratio_y = ratio(new_scale.y, baseline.scale.y);
        let style_scale = style_scale_factor(ratio_x, ratio_y);
        for entry in &self.baselines {
            if !entry.payload.supports_resize() {
                continue;
            }
            let (target_scale, target_center) = if entry.id == reference {
                (new_scale, new_center)
            } else {
                (
                    Vec2::new(
                        entry.transform.scale.x * ratio_x,
                        entry.transform.scale.y * ratio_y,
                    ),
                    center_of(entry.transform, entry.size),
                )
            };
            match entry.payload.resize_mode() {
                ResizeMode::TransformScale => {
                    let mut next = entry.transform;
                    next.scale = target_scale;
                    if entry.id == reference {
                        next.translation = Vec2::new(
                            target_center.x - entry.size.x * 0.5,
                            target_center.y - entry.size.y * 0.5,
                        );
                    }
                    document.set_transform(entry.id, next);
                    let mut target_payload = entry.payload.clone();
                    if keys.control {
                        target_payload.scale_parameters(style_scale);
                    }
                    if document.object_payload(entry.id).as_ref() != Some(&target_payload) {
                        document.replace_payload(entry.id, target_payload);
                    }
                }
                ResizeMode::FrameBounds => {
                    let target_w = (entry.size.x * target_scale.x.abs()).max(MIN_EXTENT);
                    let target_h = (entry.size.y * target_scale.y.abs()).max(MIN_EXTENT);
                    let unit_sx = if target_scale.x < 0.0 { -1.0 } else { 1.0 };
                    let unit_sy = if target_scale.y < 0.0 { -1.0 } else { 1.0 };
                    let mut target_payload = entry.payload.clone();
                    if keys.control {
                        target_payload.scale_parameters(style_scale);
                    }
                    target_payload.set_frame_size(target_w, target_h);
                    let actual = target_payload.size();
                    let actual_center = if entry.id == reference {
                        if keys.alt {
                            center
                        } else {
                            Vec2::new(
                                pin.x
                                    + f32::from(sign_x) * axis_x.x * (actual.x * 0.5)
                                    + f32::from(sign_y) * axis_y.x * (actual.y * 0.5),
                                pin.y
                                    + f32::from(sign_x) * axis_x.y * (actual.x * 0.5)
                                    + f32::from(sign_y) * axis_y.y * (actual.y * 0.5),
                            )
                        }
                    } else {
                        target_center
                    };
                    let next = Transform2D {
                        translation: Vec2::new(
                            actual_center.x - actual.x * 0.5,
                            actual_center.y - actual.y * 0.5,
                        ),
                        rotation: entry.transform.rotation,
                        scale: Vec2::new(unit_sx, unit_sy),
                    };
                    if document.object_payload(entry.id).as_ref() != Some(&target_payload) {
                        document.replace_payload(entry.id, target_payload);
                    }
                    document.set_transform(entry.id, next);
                }
            }
        }
    }

    fn apply_group(
        &self,
        frame: SelectionGroupFrame,
        document: &mut Document,
        viewport: Viewport,
        screen: Vec2,
        keys: HandleKeys,
    ) {
        let pointer = viewport.screen_to_world(screen);
        let effective = Vec2::new(
            pointer.x + self.grab_offset.x,
            pointer.y + self.grab_offset.y,
        );
        let (axis_x, axis_y) = axes(frame.rotation);
        let (sign_x, sign_y) = self.handle.signs();
        let half_w = frame.size.x * 0.5;
        let half_h = frame.size.y * 0.5;
        let pin = pin_world_point(frame.center, half_w, half_h, frame.rotation, self.handle);
        let (anchor, extent_mul) = if keys.alt {
            (frame.center, 2.0_f32)
        } else {
            (pin, 1.0_f32)
        };
        let from_anchor = Vec2::new(effective.x - anchor.x, effective.y - anchor.y);
        let corner = sign_x != 0 && sign_y != 0;
        let (next_w, next_h) = if corner && !keys.shift {
            let diag_mul = if keys.alt { 0.5_f32 } else { 1.0_f32 };
            let diag = Vec2::new(
                (f32::from(sign_x) * axis_x.x * frame.size.x
                    + f32::from(sign_y) * axis_y.x * frame.size.y)
                    * diag_mul,
                (f32::from(sign_x) * axis_x.y * frame.size.x
                    + f32::from(sign_y) * axis_y.y * frame.size.y)
                    * diag_mul,
            );
            let min_factor = min_uniform_factor(
                frame.size.x,
                frame.size.y,
                Vec2::new(MIN_EXTENT, MIN_EXTENT),
            );
            let factor = project_diagonal_factor(from_anchor, diag, min_factor);
            (frame.size.x * factor, frame.size.y * factor)
        } else {
            let w = if sign_x != 0 {
                (extent_mul * f32::from(sign_x) * dot(from_anchor, axis_x)).max(MIN_EXTENT)
            } else {
                frame.size.x
            };
            let h = if sign_y != 0 {
                (extent_mul * f32::from(sign_y) * dot(from_anchor, axis_y)).max(MIN_EXTENT)
            } else {
                frame.size.y
            };
            (w, h)
        };
        let new_center = if keys.alt {
            frame.center
        } else {
            let used_half_w = next_w * 0.5;
            let used_half_h = next_h * 0.5;
            Vec2::new(
                pin.x
                    + f32::from(sign_x) * axis_x.x * used_half_w
                    + f32::from(sign_y) * axis_y.x * used_half_h,
                pin.y
                    + f32::from(sign_x) * axis_x.y * used_half_w
                    + f32::from(sign_y) * axis_y.y * used_half_h,
            )
        };
        let ratio_x = ratio(next_w, frame.size.x);
        let ratio_y = ratio(next_h, frame.size.y);
        let style_scale = style_scale_factor(ratio_x, ratio_y);
        let map_group_point = |p: Vec2| -> Vec2 {
            let rel = Vec2::new(p.x - frame.center.x, p.y - frame.center.y).rotate(-frame.rotation);
            let scaled = Vec2::new(rel.x * ratio_x, rel.y * ratio_y).rotate(frame.rotation);
            Vec2::new(new_center.x + scaled.x, new_center.y + scaled.y)
        };

        for entry in &self.baselines {
            if self.fit_group == Some(entry.id) {
                continue;
            }
            if let Payload::Line(baseline_line) = &entry.payload {
                let (w_from, w_to) = baseline_line.world_endpoints(entry.transform);
                let mut next_line = baseline_line.clone();
                let mut next_transform = entry.transform;
                next_line.set_world_endpoints(
                    &mut next_transform,
                    map_group_point(w_from),
                    map_group_point(w_to),
                );
                let mut target_payload = Payload::Line(next_line);
                if keys.control {
                    target_payload.scale_parameters(style_scale);
                }
                if document.object_payload(entry.id).as_ref() != Some(&target_payload) {
                    document.replace_payload(entry.id, target_payload);
                }
                document.set_transform(entry.id, next_transform);
                continue;
            }

            let target_center = map_group_point(center_of(entry.transform, entry.size));
            if !entry.payload.supports_resize() {
                let mut target_payload = entry.payload.clone();
                if keys.control {
                    target_payload.scale_parameters(style_scale);
                }
                let next_size = target_payload.size();
                let next = Transform2D {
                    translation: Vec2::new(
                        target_center.x - next_size.x * 0.5,
                        target_center.y - next_size.y * 0.5,
                    ),
                    rotation: entry.transform.rotation,
                    scale: entry.transform.scale,
                };
                if document.object_payload(entry.id).as_ref() != Some(&target_payload) {
                    document.replace_payload(entry.id, target_payload);
                }
                document.set_transform(entry.id, next);
                continue;
            }
            let rel_rot = entry.transform.rotation - frame.rotation;
            let (member_rx, member_ry) = if (ratio_x - ratio_y).abs() < 1e-5 || rel_rot.abs() < 1e-4
            {
                (ratio_x.abs(), ratio_y.abs())
            } else {
                let (s, c) = rel_rot.sin_cos();
                (
                    (ratio_x * c).hypot(ratio_y * s),
                    (ratio_x * s).hypot(ratio_y * c),
                )
            };

            match entry.payload.resize_mode() {
                ResizeMode::TransformScale => {
                    let min_sx = if entry.size.x > 1e-4 {
                        (entry.size.x * entry.transform.scale.x.abs()).min(MIN_EXTENT)
                            / entry.size.x
                    } else {
                        1e-4
                    };
                    let min_sy = if entry.size.y > 1e-4 {
                        (entry.size.y * entry.transform.scale.y.abs()).min(MIN_EXTENT)
                            / entry.size.y
                    } else {
                        1e-4
                    };
                    let next_sx = (entry.transform.scale.x.abs() * member_rx)
                        .max(min_sx)
                        .copysign(entry.transform.scale.x);
                    let next_sy = (entry.transform.scale.y.abs() * member_ry)
                        .max(min_sy)
                        .copysign(entry.transform.scale.y);
                    let mut next = entry.transform;
                    next.scale = Vec2::new(next_sx, next_sy);
                    next.translation = Vec2::new(
                        target_center.x - entry.size.x * 0.5,
                        target_center.y - entry.size.y * 0.5,
                    );
                    document.set_transform(entry.id, next);
                    let mut target_payload = entry.payload.clone();
                    if keys.control {
                        target_payload.scale_parameters(style_scale);
                    }
                    if document.object_payload(entry.id).as_ref() != Some(&target_payload) {
                        document.replace_payload(entry.id, target_payload);
                    }
                }
                ResizeMode::FrameBounds => {
                    let target_w =
                        (entry.size.x * entry.transform.scale.x.abs() * member_rx).max(MIN_EXTENT);
                    let target_h =
                        (entry.size.y * entry.transform.scale.y.abs() * member_ry).max(MIN_EXTENT);
                    let unit_sx = if entry.transform.scale.x < 0.0 {
                        -1.0
                    } else {
                        1.0
                    };
                    let unit_sy = if entry.transform.scale.y < 0.0 {
                        -1.0
                    } else {
                        1.0
                    };
                    let mut target_payload = entry.payload.clone();
                    if keys.control {
                        target_payload.scale_parameters(style_scale);
                    }
                    target_payload.set_frame_size(target_w, target_h);
                    let actual = target_payload.size();
                    let next = Transform2D {
                        translation: Vec2::new(
                            target_center.x - actual.x * 0.5,
                            target_center.y - actual.y * 0.5,
                        ),
                        rotation: entry.transform.rotation,
                        scale: Vec2::new(unit_sx, unit_sy),
                    };
                    if document.object_payload(entry.id).as_ref() != Some(&target_payload) {
                        document.replace_payload(entry.id, target_payload);
                    }
                    document.set_transform(entry.id, next);
                }
            }
        }
        self.write_fit_group(
            document,
            new_center,
            Vec2::new(next_w, next_h),
            frame.rotation,
        );
    }

    fn write_fit_group(&self, document: &mut Document, center: Vec2, size: Vec2, rotation: f32) {
        let Some(group_id) = self.fit_group else {
            return;
        };
        let Some(entry) = self.baselines.iter().find(|entry| entry.id == group_id) else {
            return;
        };
        let Payload::Group(mut group) = entry.payload.clone() else {
            return;
        };
        group.set_frame_size(size.x, size.y);
        let next = Transform2D {
            translation: Vec2::new(center.x - size.x * 0.5, center.y - size.y * 0.5),
            rotation,
            scale: Vec2::new(1.0, 1.0),
        };
        let payload = Payload::Group(group);
        if document.object_payload(group_id).as_ref() != Some(&payload) {
            document.replace_payload(group_id, payload);
        }
        document.set_transform(group_id, next);
    }

    fn restore(&self, session: &mut Session) {
        for entry in &self.baselines {
            session.document.set_transform(entry.id, entry.transform);
            if session.document.object_payload(entry.id).as_ref() != Some(&entry.payload) {
                session
                    .document
                    .replace_payload(entry.id, entry.payload.clone());
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct RotateBaseline {
    id: ObjectId,
    transform: Transform2D,
    size: Vec2,
    rotatable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RotateModal {
    origin_screen: Vec2,
    pivot_world: Vec2,
    orbit_around_pivot: bool,
    initial_group_rotation: f32,
    baselines: Vec<RotateBaseline>,
    /// Group frame kept on the member box: id, oriented size, and the payload to restore.
    fit_group: Option<(ObjectId, Vec2, Payload)>,
}

impl RotateModal {
    fn apply(&self, document: &mut Document, viewport: Viewport, screen: Vec2, shift: bool) {
        let raw = wrap_pi(
            pointer_angle(viewport, self.pivot_world, screen)
                - pointer_angle(viewport, self.pivot_world, self.origin_screen),
        );
        if self.orbit_around_pivot {
            let delta = if shift {
                snapped_rotation(self.initial_group_rotation, raw) - self.initial_group_rotation
            } else {
                raw
            };
            for entry in &self.baselines {
                if self
                    .fit_group
                    .as_ref()
                    .is_some_and(|(id, _, _)| *id == entry.id)
                {
                    continue;
                }
                let mut next = entry.transform;
                let c0 = center_of(entry.transform, entry.size);
                let rel =
                    Vec2::new(c0.x - self.pivot_world.x, c0.y - self.pivot_world.y).rotate(delta);
                let new_center = Vec2::new(self.pivot_world.x + rel.x, self.pivot_world.y + rel.y);
                next.translation = Vec2::new(
                    new_center.x - entry.size.x * 0.5,
                    new_center.y - entry.size.y * 0.5,
                );
                if entry.rotatable {
                    next.rotation = entry.transform.rotation + delta;
                }
                document.set_transform(entry.id, next);
            }
            self.write_fit_group(document, delta);
            return;
        }
        for entry in &self.baselines {
            let mut next = entry.transform;
            next.rotation = if shift {
                snapped_rotation(entry.transform.rotation, raw)
            } else {
                entry.transform.rotation + raw
            };
            document.set_transform(entry.id, next);
        }
    }

    fn write_fit_group(&self, document: &mut Document, delta: f32) {
        let Some((group_id, size, baseline)) = &self.fit_group else {
            return;
        };
        let Payload::Group(mut group) = baseline.clone() else {
            return;
        };
        group.set_frame_size(size.x, size.y);
        let next = Transform2D {
            translation: Vec2::new(
                self.pivot_world.x - size.x * 0.5,
                self.pivot_world.y - size.y * 0.5,
            ),
            rotation: self.initial_group_rotation + delta,
            scale: Vec2::new(1.0, 1.0),
        };
        let payload = Payload::Group(group);
        if document.object_payload(*group_id).as_ref() != Some(&payload) {
            document.replace_payload(*group_id, payload);
        }
        document.set_transform(*group_id, next);
    }

    fn restore(&self, session: &mut Session) {
        for entry in &self.baselines {
            session.document.set_transform(entry.id, entry.transform);
        }
        if let Some((group_id, _, baseline)) = &self.fit_group
            && session.document.object_payload(*group_id).as_ref() != Some(baseline)
        {
            session
                .document
                .replace_payload(*group_id, baseline.clone());
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LineEndpointModal {
    id: ObjectId,
    endpoint: LineEndpoint,
    fixed_world: Vec2,
    before_transform: Transform2D,
    before_line: Line,
}

impl LineEndpointModal {
    fn apply(&self, document: &mut Document, viewport: Viewport, screen: Vec2, keys: HandleKeys) {
        let raw_world = viewport.screen_to_world(screen);
        let target = if keys.shift {
            let snapped_delta = snap_to_45_degree_ray(Vec2::new(
                raw_world.x - self.fixed_world.x,
                raw_world.y - self.fixed_world.y,
            ));
            Vec2::new(
                self.fixed_world.x + snapped_delta.x,
                self.fixed_world.y + snapped_delta.y,
            )
        } else {
            raw_world
        };
        let (world_from, world_to) = match self.endpoint {
            LineEndpoint::Start => (target, self.fixed_world),
            LineEndpoint::End => (self.fixed_world, target),
        };
        let mut line = self.before_line.clone();
        let mut transform = self.before_transform;
        line.set_world_endpoints(&mut transform, world_from, world_to);
        document.replace_payload(self.id, Payload::Line(line));
        document.set_transform(self.id, transform);
    }

    fn restore(&self, session: &mut Session) {
        session
            .document
            .set_transform(self.id, self.before_transform);
        session
            .document
            .replace_payload(self.id, Payload::Line(self.before_line.clone()));
    }
}

fn axes(rotation: f32) -> (Vec2, Vec2) {
    let (sin, cos) = rotation.sin_cos();
    (Vec2::new(cos, sin), Vec2::new(-sin, cos))
}

fn center_of(transform: Transform2D, size: Vec2) -> Vec2 {
    Vec2::new(
        transform.translation.x + size.x * 0.5,
        transform.translation.y + size.y * 0.5,
    )
}

fn dot(a: Vec2, b: Vec2) -> f32 {
    a.x * b.x + a.y * b.y
}

fn ratio(next: f32, base: f32) -> f32 {
    if base.abs() < 1e-6 { 1.0 } else { next / base }
}

fn style_scale_factor(ratio_x: f32, ratio_y: f32) -> f32 {
    ((ratio_x.abs() + ratio_y.abs()) * 0.5).max(0.0)
}

fn handle_world_point(
    center: Vec2,
    half_w: f32,
    half_h: f32,
    rotation: f32,
    handle: ResizeHandle,
) -> Vec2 {
    let (axis_x, axis_y) = axes(rotation);
    let (sign_x, sign_y) = handle.signs();
    Vec2::new(
        center.x
            + f32::from(sign_x) * axis_x.x * half_w
            + f32::from(sign_y) * axis_y.x * half_h,
        center.y
            + f32::from(sign_x) * axis_x.y * half_w
            + f32::from(sign_y) * axis_y.y * half_h,
    )
}

fn pin_world_point(
    center: Vec2,
    half_w: f32,
    half_h: f32,
    rotation: f32,
    handle: ResizeHandle,
) -> Vec2 {
    let (axis_x, axis_y) = axes(rotation);
    let (sign_x, sign_y) = handle.signs();
    Vec2::new(
        center.x
            - f32::from(sign_x) * axis_x.x * half_w
            - f32::from(sign_y) * axis_y.x * half_h,
        center.y
            - f32::from(sign_x) * axis_x.y * half_w
            - f32::from(sign_y) * axis_y.y * half_h,
    )
}

fn min_uniform_factor(base_w: f32, base_h: f32, min_size: Vec2) -> f32 {
    let fx = if base_w > 1e-4 {
        (min_size.x / base_w).min(1.0)
    } else {
        1.0
    };
    let fy = if base_h > 1e-4 {
        (min_size.y / base_h).min(1.0)
    } else {
        1.0
    };
    fx.max(fy)
}

/// Orthogonal projection of `from_anchor` onto the diagonal vector `diag`, clamped to `min_factor`.
fn project_diagonal_factor(from_anchor: Vec2, diag: Vec2, min_factor: f32) -> f32 {
    let len2 = diag.x * diag.x + diag.y * diag.y;
    let raw = if len2 > 1e-8 {
        dot(from_anchor, diag) / len2
    } else {
        1.0
    };
    raw.max(min_factor)
}

fn pointer_angle(viewport: Viewport, pivot_world: Vec2, screen: Vec2) -> f32 {
    let pivot = viewport.world_to_screen(pivot_world);
    (screen.y - pivot.y).atan2(screen.x - pivot.x)
}

fn wrap_pi(angle: f32) -> f32 {
    (angle + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
}

/// Legacy rotate handle: snap the drag delta to 45°, then snap `initial + delta` to 45°.
fn snapped_rotation(initial: f32, raw_delta: f32) -> f32 {
    let step = std::f32::consts::FRAC_PI_4;
    let delta = (raw_delta / step).round() * step;
    ((initial + delta) / step).round() * step
}

fn selection_group_frame(
    document: &Document,
    selection: &crate::context::Selection,
) -> Option<SelectionGroupFrame> {
    let ids: Vec<ObjectId> = selection.iter().collect();
    frame_of_objects(document, &ids)
}

fn frame_of_objects(document: &Document, ids: &[ObjectId]) -> Option<SelectionGroupFrame> {
    let entries: Vec<(Transform2D, Payload)> = ids
        .iter()
        .filter_map(|id| {
            let transform = document.object(*id)?.transform();
            let payload = document.object_payload(*id)?;
            Some((transform, payload))
        })
        .collect();
    if entries.is_empty() {
        return None;
    }

    let rotatable = entries
        .iter()
        .any(|(_, payload)| payload.supports_rotation());
    let rotation = entries
        .iter()
        .rev()
        .find(|(_, payload)| payload.supports_rotation())
        .map(|(transform, _)| transform.rotation)
        .unwrap_or(0.0);

    let mut hull = Vec::with_capacity(entries.len() * 4);
    for (transform, payload) in &entries {
        if let Payload::Line(line) = payload {
            let (from, to) = line.world_endpoints(*transform);
            hull.push(from);
            hull.push(to);
        } else {
            let size = payload.size();
            for corner in [
                Vec2::ZERO,
                Vec2::new(size.x, 0.0),
                Vec2::new(size.x, size.y),
                Vec2::new(0.0, size.y),
            ] {
                hull.push(transform.map_point(corner, size));
            }
        }
    }

    let aabb = crate::math::Aabb::from_points(hull.iter().copied())?;
    let c0 = Vec2::new(
        (aabb.min.x + aabb.max.x) * 0.5,
        (aabb.min.y + aabb.max.y) * 0.5,
    );

    let mut min_lx = f32::INFINITY;
    let mut max_lx = f32::NEG_INFINITY;
    let mut min_ly = f32::INFINITY;
    let mut max_ly = f32::NEG_INFINITY;
    for pt in hull {
        let local = Vec2::new(pt.x - c0.x, pt.y - c0.y).rotate(-rotation);
        min_lx = min_lx.min(local.x);
        max_lx = max_lx.max(local.x);
        min_ly = min_ly.min(local.y);
        max_ly = max_ly.max(local.y);
    }

    let w = (max_lx - min_lx).max(1.0);
    let h = (max_ly - min_ly).max(1.0);
    let local_mid = Vec2::new((min_lx + max_lx) * 0.5, (min_ly + max_ly) * 0.5);
    let offset = local_mid.rotate(rotation);
    Some(SelectionGroupFrame {
        center: Vec2::new(c0.x + offset.x, c0.y + offset.y),
        size: Vec2::new(w, h),
        rotation,
        rotatable,
    })
}

fn selected_scales(session: &Session) -> Vec<ScaleBaseline> {
    session
        .selection()
        .iter()
        .filter_map(|id| {
            let transform = session.document.object(id)?.transform();
            let payload = session.document.object_payload(id)?;
            let size = payload.size();
            Some(ScaleBaseline {
                id,
                transform,
                size,
                payload,
            })
        })
        .collect()
}

fn expand_selected_group_scales(
    document: &Document,
    mut baselines: Vec<ScaleBaseline>,
) -> Vec<ScaleBaseline> {
    let ids: Vec<ObjectId> = baselines.iter().map(|entry| entry.id).collect();
    for id in expand_group_members(document, &ids) {
        if baselines.iter().any(|entry| entry.id == id) {
            continue;
        }
        let Some(transform) = document.object(id).map(|object| object.transform()) else {
            continue;
        };
        let Some(payload) = document.object_payload(id) else {
            continue;
        };
        let size = payload.size();
        baselines.push(ScaleBaseline {
            id,
            transform,
            size,
            payload,
        });
    }
    baselines
}

fn grab_offset_for(
    viewport: Viewport,
    origin_screen: Option<Vec2>,
    start_handle: Vec2,
) -> Vec2 {
    match origin_screen {
        Some(origin) => {
            let origin_world = viewport.screen_to_world(origin);
            Vec2::new(
                start_handle.x - origin_world.x,
                start_handle.y - origin_world.y,
            )
        }
        None => Vec2::ZERO,
    }
}

/// Scales a group's members around their own bounds. Returns `None` when
/// `reference` is not a group or it has no members.
fn group_unit_scale(
    document: &Document,
    viewport: Viewport,
    handle: ResizeHandle,
    reference: ObjectId,
    origin_screen: Option<Vec2>,
    mut baselines: Vec<ScaleBaseline>,
) -> Option<ScaleModal> {
    if !is_group(document, reference) {
        return None;
    }
    let member_ids: Vec<ObjectId> = expand_group_members(document, &[reference])
        .into_iter()
        .filter(|id| *id != reference)
        .collect();
    if member_ids.is_empty() {
        return None;
    }
    let frame = frame_of_objects(document, &member_ids)?;
    let start_handle = handle_world_point(
        frame.center,
        frame.size.x * 0.5,
        frame.size.y * 0.5,
        frame.rotation,
        handle,
    );
    let grab_offset = grab_offset_for(viewport, origin_screen, start_handle);
    for id in member_ids {
        if baselines.iter().any(|entry| entry.id == id) {
            continue;
        }
        let transform = document.object(id)?.transform();
        let payload = document.object_payload(id)?;
        let size = payload.size();
        baselines.push(ScaleBaseline {
            id,
            transform,
            size,
            payload,
        });
    }
    Some(ScaleModal {
        handle,
        target: ScaleTarget::Group(frame),
        baselines,
        fit_group: Some(reference),
        grab_offset,
    })
}

/// Orbits a group's members around the member-bounds center.
fn group_unit_rotate(
    document: &Document,
    origin_screen: Vec2,
    reference: ObjectId,
) -> Option<RotateModal> {
    let ids = expand_group_members(document, &[reference]);
    let member_ids: Vec<ObjectId> = ids.iter().copied().filter(|id| *id != reference).collect();
    let frame = frame_of_objects(document, &member_ids)?;
    if !frame.rotatable {
        return None;
    }
    let group_payload = document.object_payload(reference)?;
    let mut baselines = Vec::new();
    for id in ids {
        let payload = document.object_payload(id)?;
        let transform = document.object(id)?.transform();
        baselines.push(RotateBaseline {
            id,
            transform,
            size: payload.size(),
            rotatable: id == reference || payload.supports_rotation(),
        });
    }
    Some(RotateModal {
        origin_screen,
        pivot_world: frame.center,
        orbit_around_pivot: true,
        initial_group_rotation: frame.rotation,
        baselines,
        fit_group: Some((reference, frame.size, group_payload)),
    })
}

fn push_transform_delta(
    document: &Document,
    id: ObjectId,
    before: Transform2D,
    deltas: &mut Vec<ObjectDelta>,
) {
    let Some(after) = document.object(id).map(|object| object.transform()) else {
        return;
    };
    if after != before {
        deltas.push(ObjectDelta::Transform { id, before, after });
    }
}

impl Session {
    /// Starts a translate gesture from the current selection.
    ///
    /// A second call while this gesture is active does not replace it.
    pub fn invoke_translate(&mut self, origin_screen: Vec2) -> OpResult<()> {
        if self.modal.is_some() {
            return OpResult::Rejected(OpReject::ModalBusy);
        }
        let selected: Vec<ObjectId> = self.selection().iter().collect();
        let expanded = crate::data::selection_move_ids(&self.document, &selected);
        let baselines: Vec<(ObjectId, Transform2D)> = expanded
            .iter()
            .filter_map(|id| {
                let transform = self.document.object(*id)?.transform();
                Some((*id, transform))
            })
            .collect();
        if baselines.is_empty() {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        let origin_world = self.context.viewport().screen_to_world(origin_screen);
        self.modal = Some(ActiveModalOp::Translate(TranslateModal {
            last_world: origin_world,
            accumulated: Vec2::ZERO,
            placed: Vec2::ZERO,
            snap_offset: Vec2::ZERO,
            baselines,
            duplicated: None,
        }));
        OpResult::Done(())
    }

    /// Returns the oriented bounding frame wrapping the current selection in world coordinates.
    pub fn selection_group_frame(&self) -> Option<SelectionGroupFrame> {
        selection_group_frame(&self.document, self.selection())
    }

    /// Oriented bounds of a group's members. `None` when `group_id` is not a group
    /// or the group has no members.
    pub fn group_selection_frame(&self, group_id: ObjectId) -> Option<SelectionGroupFrame> {
        if !is_group(&self.document, group_id) {
            return None;
        }
        let member_ids: Vec<ObjectId> = expand_group_members(&self.document, &[group_id])
            .into_iter()
            .filter(|id| *id != group_id)
            .collect();
        if member_ids.is_empty() {
            return None;
        }
        frame_of_objects(&self.document, &member_ids)
    }

    /// Starts a scale gesture. `reference` is the object whose handle was grabbed.
    ///
    /// A group scales its members around the member bounds and refits its frame
    /// to that box. The stored group rectangle is not the gesture frame.
    pub fn invoke_scale(&mut self, handle: ResizeHandle, reference: ObjectId) -> OpResult<()> {
        self.invoke_scale_inner(handle, reference, None)
    }

    /// Starts a scale gesture with grab-offset compensation from `origin_screen`.
    pub fn invoke_scale_at(
        &mut self,
        handle: ResizeHandle,
        reference: ObjectId,
        origin_screen: Vec2,
    ) -> OpResult<()> {
        self.invoke_scale_inner(handle, reference, Some(origin_screen))
    }

    fn invoke_scale_inner(
        &mut self,
        handle: ResizeHandle,
        reference: ObjectId,
        origin_screen: Option<Vec2>,
    ) -> OpResult<()> {
        if self.modal.is_some() {
            return OpResult::Rejected(OpReject::ModalBusy);
        }
        let baselines = selected_scales(self);
        let Some(ref_entry) = baselines.iter().find(|entry| entry.id == reference) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        if !ref_entry.payload.supports_resize() {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        let viewport = self.context.viewport();
        if is_group(&self.document, reference)
            && let Some(modal) = group_unit_scale(
                &self.document,
                viewport,
                handle,
                reference,
                origin_screen,
                baselines.clone(),
            )
        {
            self.modal = Some(ActiveModalOp::Scale(modal));
            return OpResult::Done(());
        }
        let center = center_of(ref_entry.transform, ref_entry.size);
        let half_w = ref_entry.size.x * ref_entry.transform.scale.x.abs() * 0.5;
        let half_h = ref_entry.size.y * ref_entry.transform.scale.y.abs() * 0.5;
        let start_handle = handle_world_point(
            center,
            half_w,
            half_h,
            ref_entry.transform.rotation,
            handle,
        );
        let grab_offset = grab_offset_for(viewport, origin_screen, start_handle);
        self.modal = Some(ActiveModalOp::Scale(ScaleModal {
            handle,
            target: ScaleTarget::Reference(reference),
            baselines,
            fit_group: None,
            grab_offset,
        }));
        OpResult::Done(())
    }

    /// Starts a scale gesture over the entire selection's oriented group frame.
    pub fn invoke_group_scale(&mut self, handle: ResizeHandle) -> OpResult<()> {
        self.invoke_group_scale_inner(handle, None)
    }

    /// Starts a group scale gesture with grab-offset compensation from `origin_screen`.
    pub fn invoke_group_scale_at(
        &mut self,
        handle: ResizeHandle,
        origin_screen: Vec2,
    ) -> OpResult<()> {
        self.invoke_group_scale_inner(handle, Some(origin_screen))
    }

    fn invoke_group_scale_inner(
        &mut self,
        handle: ResizeHandle,
        origin_screen: Option<Vec2>,
    ) -> OpResult<()> {
        if self.modal.is_some() {
            return OpResult::Rejected(OpReject::ModalBusy);
        }
        let baselines = selected_scales(self);
        if baselines.is_empty()
            || !baselines
                .iter()
                .any(|entry| entry.payload.supports_resize())
        {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        let viewport = self.context.viewport();
        if baselines.len() == 1 {
            let id = baselines[0].id;
            if is_group(&self.document, id)
                && let Some(modal) = group_unit_scale(
                    &self.document,
                    viewport,
                    handle,
                    id,
                    origin_screen,
                    baselines.clone(),
                )
            {
                self.modal = Some(ActiveModalOp::Scale(modal));
                return OpResult::Done(());
            }
            let entry = &baselines[0];
            let center = center_of(entry.transform, entry.size);
            let half_w = entry.size.x * entry.transform.scale.x.abs() * 0.5;
            let half_h = entry.size.y * entry.transform.scale.y.abs() * 0.5;
            let start_handle = handle_world_point(
                center,
                half_w,
                half_h,
                entry.transform.rotation,
                handle,
            );
            let grab_offset = grab_offset_for(viewport, origin_screen, start_handle);
            self.modal = Some(ActiveModalOp::Scale(ScaleModal {
                handle,
                target: ScaleTarget::Reference(id),
                baselines,
                fit_group: None,
                grab_offset,
            }));
            return OpResult::Done(());
        }
        let baselines = expand_selected_group_scales(&self.document, baselines);
        let Some(frame) = self.selection_group_frame() else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let start_handle = handle_world_point(
            frame.center,
            frame.size.x * 0.5,
            frame.size.y * 0.5,
            frame.rotation,
            handle,
        );
        let grab_offset = grab_offset_for(viewport, origin_screen, start_handle);
        self.modal = Some(ActiveModalOp::Scale(ScaleModal {
            handle,
            target: ScaleTarget::Group(frame),
            baselines,
            fit_group: None,
            grab_offset,
        }));
        OpResult::Done(())
    }

    /// Starts a rotate gesture around `reference`'s center.
    ///
    /// A group orbits its members around the member-bounds center, including
    /// when the group payload itself does not rotate.
    pub fn invoke_rotate(&mut self, origin_screen: Vec2, reference: ObjectId) -> OpResult<()> {
        if self.modal.is_some() {
            return OpResult::Rejected(OpReject::ModalBusy);
        }
        if is_group(&self.document, reference) {
            let Some(modal) = group_unit_rotate(&self.document, origin_screen, reference) else {
                return OpResult::Rejected(OpReject::PollFailed);
            };
            self.modal = Some(ActiveModalOp::Rotate(modal));
            return OpResult::Done(());
        }
        let Some(ref_payload) = self.document.object_payload(reference) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        if !ref_payload.supports_rotation() {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        let baselines: Vec<RotateBaseline> = self
            .selection()
            .iter()
            .filter_map(|id| {
                let payload = self.document.object_payload(id)?;
                if !payload.supports_rotation() {
                    return None;
                }
                let transform = self.document.object(id)?.transform();
                Some(RotateBaseline {
                    id,
                    transform,
                    size: payload.size(),
                    rotatable: true,
                })
            })
            .collect();
        let size = ref_payload.size();
        let Some(ref_entry) = baselines.iter().find(|entry| entry.id == reference) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let pivot_world = center_of(ref_entry.transform, size);
        self.modal = Some(ActiveModalOp::Rotate(RotateModal {
            origin_screen,
            pivot_world,
            orbit_around_pivot: false,
            initial_group_rotation: 0.0,
            baselines,
            fit_group: None,
        }));
        OpResult::Done(())
    }

    /// Starts a group rotate gesture orbiting all selected objects around the group frame center.
    pub fn invoke_group_rotate(&mut self, origin_screen: Vec2) -> OpResult<()> {
        if self.modal.is_some() {
            return OpResult::Rejected(OpReject::ModalBusy);
        }
        let Some(frame) = self.selection_group_frame() else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        if !frame.rotatable {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        let mut baselines: Vec<RotateBaseline> = self
            .selection()
            .iter()
            .filter_map(|id| {
                let payload = self.document.object_payload(id)?;
                let transform = self.document.object(id)?.transform();
                Some(RotateBaseline {
                    id,
                    transform,
                    size: payload.size(),
                    rotatable: payload.supports_rotation(),
                })
            })
            .collect();
        if baselines.is_empty() {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        let selected_ids: Vec<ObjectId> = baselines.iter().map(|entry| entry.id).collect();
        for id in expand_group_members(&self.document, &selected_ids) {
            if baselines.iter().any(|entry| entry.id == id) {
                continue;
            }
            let Some(payload) = self.document.object_payload(id) else {
                continue;
            };
            let Some(transform) = self.document.object(id).map(|object| object.transform()) else {
                continue;
            };
            baselines.push(RotateBaseline {
                id,
                transform,
                size: payload.size(),
                rotatable: payload.supports_rotation(),
            });
        }
        self.modal = Some(ActiveModalOp::Rotate(RotateModal {
            origin_screen,
            pivot_world: frame.center,
            orbit_around_pivot: baselines.len() > 1,
            initial_group_rotation: frame.rotation,
            baselines,
            fit_group: None,
        }));
        OpResult::Done(())
    }

    /// Starts an interactive endpoint drag on a [`Line`] object, pinning the opposite endpoint.
    pub fn invoke_line_endpoint(&mut self, id: ObjectId, endpoint: LineEndpoint) -> OpResult<()> {
        if self.modal.is_some() {
            return OpResult::Rejected(OpReject::ModalBusy);
        }
        let Some(before_transform) = self.document.object(id).map(|object| object.transform())
        else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Some(Payload::Line(before_line)) = self.document.object_payload(id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let (world_from, world_to) = before_line.world_endpoints(before_transform);
        let fixed_world = match endpoint {
            LineEndpoint::Start => world_to,
            LineEndpoint::End => world_from,
        };
        self.modal = Some(ActiveModalOp::LineEndpoint(LineEndpointModal {
            id,
            endpoint,
            fixed_world,
            before_transform,
            before_line,
        }));
        OpResult::Done(())
    }

    /// Starts an interactive payload edit gesture (such as dragging a bar, seam, or ASCII stroke).
    pub fn invoke_payload_edit(&mut self, id: ObjectId, kind: CommittedEdit) -> OpResult<()> {
        if self.modal.is_some() {
            return OpResult::Rejected(OpReject::ModalBusy);
        }
        let Some(baseline) = self.document.object_payload(id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        // Retain baseline assets so live modal updates cannot drop sole-owner refcounts to zero.
        self.document.retain_payload(&baseline);
        self.modal = Some(ActiveModalOp::PayloadEdit(PayloadEditModal {
            id,
            kind,
            baseline,
        }));
        OpResult::Done(())
    }

    /// Replaces the active payload-edit target's payload without recording history.
    pub fn modal_update_payload(&mut self, payload: Payload) -> OpResult<()> {
        let Some(ActiveModalOp::PayloadEdit(modal)) = self.modal.as_ref() else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        if std::mem::discriminant(&payload) != std::mem::discriminant(&modal.baseline) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        let id = modal.id;
        if !self.document.replace_payload(id, payload) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        OpResult::Done(())
    }

    /// Returns the `(id, baseline)` of the active payload-edit gesture, if any.
    pub fn modal_payload_baseline(&self) -> Option<(ObjectId, &Payload)> {
        match self.modal.as_ref() {
            Some(ActiveModalOp::PayloadEdit(modal)) => Some((modal.id, &modal.baseline)),
            _ => None,
        }
    }

    /// Moves the gesture to `screen` without recording history.
    ///
    /// Shift and Control stay up, so a corner handle keeps its aspect ratio.
    pub fn modal_update(&mut self, screen: Vec2) -> OpResult<()> {
        self.modal_update_keys(screen, HandleKeys::default())
    }

    /// Adds a world-space correction on top of the current translate delta.
    ///
    /// The next [`Self::modal_update_keys`] sample replaces the gesture delta
    /// and drops this correction until the caller sets it again.
    pub fn modal_set_snap_offset(&mut self, offset: Vec2) -> OpResult<()> {
        let Session {
            document, modal, ..
        } = self;
        let Some(ActiveModalOp::Translate(modal)) = modal else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        if modal.snap_offset == offset {
            return OpResult::Done(());
        }
        modal.snap_offset = offset;
        let delta = Vec2::new(
            modal.placed.x + modal.snap_offset.x,
            modal.placed.y + modal.snap_offset.y,
        );
        modal.place(document, delta);
        OpResult::Done(())
    }

    /// The handle of the active scale gesture.
    pub fn active_scale_handle(&self) -> Option<ResizeHandle> {
        match self.modal.as_ref() {
            Some(ActiveModalOp::Scale(modal)) => Some(modal.handle),
            _ => None,
        }
    }

    /// Baseline geometry of the active scale gesture for diagonal-ray snapping.
    pub fn active_scale_snap(&self) -> Option<ActiveScaleSnap> {
        let Some(ActiveModalOp::Scale(modal)) = self.modal.as_ref() else {
            return None;
        };
        match modal.target {
            ScaleTarget::Reference(reference) => {
                let entry = modal.baselines.iter().find(|entry| entry.id == reference)?;
                let base_w = entry.size.x * entry.transform.scale.x.abs();
                let base_h = entry.size.y * entry.transform.scale.y.abs();
                let center = center_of(entry.transform, entry.size);
                let pin = pin_world_point(
                    center,
                    base_w * 0.5,
                    base_h * 0.5,
                    entry.transform.rotation,
                    modal.handle,
                );
                let start_handle = handle_world_point(
                    center,
                    base_w * 0.5,
                    base_h * 0.5,
                    entry.transform.rotation,
                    modal.handle,
                );
                let min_factor =
                    min_uniform_factor(base_w, base_h, entry.payload.min_frame_size());
                let min_factor_ctrl =
                    min_uniform_factor(base_w, base_h, Vec2::new(MIN_EXTENT, MIN_EXTENT));
                Some(ActiveScaleSnap {
                    handle: modal.handle,
                    pin,
                    center,
                    start_handle,
                    grab_offset: modal.grab_offset,
                    rotation: entry.transform.rotation,
                    min_factor,
                    min_factor_ctrl,
                })
            }
            ScaleTarget::Group(frame) => {
                let pin = pin_world_point(
                    frame.center,
                    frame.size.x * 0.5,
                    frame.size.y * 0.5,
                    frame.rotation,
                    modal.handle,
                );
                let start_handle = handle_world_point(
                    frame.center,
                    frame.size.x * 0.5,
                    frame.size.y * 0.5,
                    frame.rotation,
                    modal.handle,
                );
                let min_factor = min_uniform_factor(
                    frame.size.x,
                    frame.size.y,
                    Vec2::new(MIN_EXTENT, MIN_EXTENT),
                );
                Some(ActiveScaleSnap {
                    handle: modal.handle,
                    pin,
                    center: frame.center,
                    start_handle,
                    grab_offset: modal.grab_offset,
                    rotation: frame.rotation,
                    min_factor,
                    min_factor_ctrl: min_factor,
                })
            }
        }
    }

    /// Moves the gesture using the keys held on this sample.
    pub fn modal_update_keys(&mut self, screen: Vec2, keys: HandleKeys) -> OpResult<()> {
        let Session {
            document,
            context,
            modal,
            ..
        } = self;
        let viewport = context.viewport();
        let Some(modal) = modal else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        match modal {
            ActiveModalOp::Translate(modal) => {
                if keys.alt && modal.duplicated.is_none() {
                    modal.spawn_duplicates(document, context);
                }
                let delta = modal.step_delta(viewport, screen, keys);
                modal.placed = delta;
                modal.snap_offset = Vec2::ZERO;
                modal.place(document, delta);
            }
            ActiveModalOp::Scale(modal) => modal.apply(document, viewport, screen, keys),
            ActiveModalOp::Rotate(modal) => modal.apply(document, viewport, screen, keys.shift),
            ActiveModalOp::LineEndpoint(modal) => modal.apply(document, viewport, screen, keys),
            ActiveModalOp::PayloadEdit(_) => return OpResult::Rejected(OpReject::PollFailed),
        }
        OpResult::Done(())
    }

    /// True while a translate modal is active and at least one object has moved or duplicated.
    pub fn modal_translate_moved(&self) -> bool {
        let Some(ActiveModalOp::Translate(modal)) = self.modal.as_ref() else {
            return false;
        };
        modal.duplicated.is_some()
            || modal.baselines.iter().any(|(id, before)| {
                self.document
                    .object(*id)
                    .is_some_and(|obj| obj.transform() != *before)
            })
    }

    /// Keeps the live transforms (and Ctrl-scaled parameters) and records one history entry when they changed.
    pub fn modal_confirm(&mut self) -> OpResult<()> {
        self.modal_confirm_inner(None)
    }

    /// Keeps live transforms and, when confirming a moved/duplicated single node, splices it
    /// onto `connection` in the same undo step using the shared wire-splice helper.
    pub fn modal_confirm_on_wire(&mut self, connection: ConnectionId) -> OpResult<()> {
        self.modal_confirm_inner(Some(connection))
    }

    fn modal_confirm_inner(&mut self, splice_wire: Option<ConnectionId>) -> OpResult<()> {
        let Some(modal) = self.modal.take() else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        if let ActiveModalOp::PayloadEdit(modal) = modal {
            let Some(after) = self.document.object_payload(modal.id) else {
                self.document.release_payload(&modal.baseline);
                return OpResult::Done(());
            };
            if after == modal.baseline {
                self.document.release_payload(&modal.baseline);
                return OpResult::Done(());
            }
            self.document.retain_payload(&after);
            self.commit_held(
                modal.kind,
                vec![ObjectDelta::Payload {
                    id: modal.id,
                    before: modal.baseline,
                    after,
                }],
            );
            self.break_text_burst();
            return OpResult::Done(());
        }
        let mut deltas = Vec::new();
        let kind = match modal {
            ActiveModalOp::Translate(modal) => {
                let single_moved_id = (modal.baselines.len() == 1).then(|| modal.baselines[0].0);
                let kind = if let Some(dup) = modal.duplicated {
                    for id in dup.clones {
                        if let Some(state) = self.document.snapshot(id) {
                            deltas.push(ObjectDelta::Add { id, state });
                        }
                    }
                    for cid in dup.connections {
                        if let Some(connection) = self.document.connection(cid) {
                            deltas.push(ObjectDelta::Connect {
                                id: cid,
                                connection,
                            });
                        }
                    }
                    CommittedEdit::ObjectDuplicate
                } else {
                    for (id, before) in modal.baselines {
                        push_transform_delta(&self.document, id, before, &mut deltas);
                    }
                    CommittedEdit::TransformTranslate
                };
                if !deltas.is_empty()
                    && let (Some(node_id), Some(cid)) = (single_moved_id, splice_wire)
                    && let Some(conn) = self.document.connection(cid)
                {
                    let splice = self.document.wire_splice_for_node(node_id, conn);
                    if splice.connects() {
                        crate::ops::connect::splice_node_into_wire(
                            &mut self.document,
                            node_id,
                            cid,
                            splice,
                            &mut deltas,
                        );
                    }
                }
                kind
            }
            ActiveModalOp::Scale(modal) => {
                for entry in modal.baselines {
                    push_transform_delta(&self.document, entry.id, entry.transform, &mut deltas);
                    if let Some(after) = self.document.object_payload(entry.id)
                        && after != entry.payload
                    {
                        deltas.push(ObjectDelta::Payload {
                            id: entry.id,
                            before: entry.payload,
                            after,
                        });
                    }
                }
                CommittedEdit::TransformScale
            }
            ActiveModalOp::Rotate(modal) => {
                if let Some((group_id, _, baseline)) = modal.fit_group.clone()
                    && let Some(after) = self.document.object_payload(group_id)
                    && after != baseline
                {
                    deltas.push(ObjectDelta::Payload {
                        id: group_id,
                        before: baseline,
                        after,
                    });
                }
                for entry in modal.baselines {
                    push_transform_delta(&self.document, entry.id, entry.transform, &mut deltas);
                }
                CommittedEdit::TransformRotate
            }
            ActiveModalOp::LineEndpoint(modal) => {
                push_transform_delta(
                    &self.document,
                    modal.id,
                    modal.before_transform,
                    &mut deltas,
                );
                let before = Payload::Line(modal.before_line);
                if let Some(after) = self.document.object_payload(modal.id)
                    && after != before
                {
                    deltas.push(ObjectDelta::Payload {
                        id: modal.id,
                        before,
                        after,
                    });
                }
                CommittedEdit::Line
            }
            ActiveModalOp::PayloadEdit(_) => unreachable!(),
        };
        if !deltas.is_empty() {
            self.commit(kind, deltas);
        }
        OpResult::Done(())
    }

    /// Restores the transforms captured at `invoke` and records nothing.
    pub fn modal_cancel(&mut self) -> OpResult<()> {
        let Some(modal) = self.modal.take() else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        match modal {
            ActiveModalOp::Translate(modal) => modal.restore(self),
            ActiveModalOp::Scale(modal) => modal.restore(self),
            ActiveModalOp::Rotate(modal) => modal.restore(self),
            ActiveModalOp::LineEndpoint(modal) => modal.restore(self),
            ActiveModalOp::PayloadEdit(modal) => {
                let _ = self
                    .document
                    .replace_payload(modal.id, modal.baseline.clone());
                self.document.release_payload(&modal.baseline);
            }
        }
        OpResult::Done(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Payload;
    use crate::data::VectorPath;
    use crate::ops::{AddObject, NewObject};
    use crate::session::Session;

    fn placed() -> (Session, ObjectId) {
        let mut session = Session::new(Vec2::new(200.0, 200.0));
        let id = match session.exec(AddObject {
            name: "box".into(),
            object: NewObject::Path(VectorPath::rectangle(10.0, 10.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("add failed: {reason:?}"),
        };
        (session, id)
    }

    #[test]
    fn scale_east_pins_the_west_edge_and_confirm_records_one_edit() {
        let (mut session, id) = placed();
        assert!(session.invoke_scale(ResizeHandle::East, id).is_done());
        let west_screen = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(0.0, 5.0));
        let grown = Vec2::new(west_screen.x + 20.0, west_screen.y);
        let before = session.history().len();
        assert!(session.modal_update(grown).is_done());
        assert_eq!(session.history().len(), before);
        let transform = session.document().object(id).unwrap().transform();
        assert!((transform.scale.x - 2.0).abs() < 1e-3);
        assert!((transform.scale.y - 1.0).abs() < 1e-3);
        assert!((transform.translation.x - 5.0).abs() < 1e-3);
        assert!(session.modal_confirm().is_done());
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::TransformScale)
        );
    }

    #[test]
    fn scaling_an_image_from_an_edge_stretches_that_axis() {
        let mut session = Session::new(Vec2::new(200.0, 200.0));
        let id = match session.exec(AddObject {
            name: "photo".into(),
            object: NewObject::Image {
                width: 20.0,
                height: 10.0,
                bytes: b"pixels".to_vec(),
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("add failed: {reason:?}"),
        };
        assert!(session.invoke_scale(ResizeHandle::East, id).is_done());
        let west = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(0.0, 5.0));
        assert!(
            session
                .modal_update(Vec2::new(west.x + 40.0, west.y))
                .is_done()
        );
        let transform = session.document().object(id).unwrap().transform();
        assert!((transform.scale.x - 2.0).abs() < 1e-3);
        assert!((transform.scale.y - 1.0).abs() < 1e-3);
        assert!((transform.translation.x - 10.0).abs() < 1e-3);
        assert!((transform.translation.y - 0.0).abs() < 1e-3);
    }

    #[test]
    fn corner_scale_keeps_aspect_until_shift_is_held() {
        let (mut session, id) = placed();
        assert!(session.invoke_scale(ResizeHandle::SouthEast, id).is_done());
        let pointer = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(20.0, 14.0));
        assert!(session.modal_update(pointer).is_done());
        let locked = session.document().object(id).unwrap().transform();
        // Diagonal projection of (20, 14) onto (10, 10): (200 + 140) / 200 = 1.7.
        assert!((locked.scale.x - 1.7).abs() < 1e-3);
        assert!((locked.scale.y - 1.7).abs() < 1e-3);

        assert!(
            session
                .modal_update_keys(
                    pointer,
                    HandleKeys {
                        shift: true,
                        control: false,
                        alt: false,
                    },
                )
                .is_done()
        );
        let freed = session.document().object(id).unwrap().transform();
        assert!((freed.scale.x - 2.0).abs() < 1e-3);
        assert!((freed.scale.y - 1.4).abs() < 1e-3);
    }

    #[test]
    fn control_scale_scales_path_parameters_and_undoes_in_one_step() {
        let mut session = Session::new(Vec2::new(200.0, 200.0));
        let mut rect = VectorPath::rectangle(20.0, 20.0, 8.0);
        rect.stroke_width = 4.0;
        rect.border_dashed = true;
        rect.border_dash_length = 10.0;
        rect.border_dash_gap = 6.0;
        let OpResult::Done(id) = session.exec(AddObject {
            name: "box".into(),
            object: NewObject::Path(rect),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add path failed");
        };

        assert!(session.invoke_scale(ResizeHandle::SouthEast, id).is_done());
        let vp = session.context().viewport();
        let double_pt = vp.world_to_screen(Vec2::new(40.0, 40.0));
        let half_pt = vp.world_to_screen(Vec2::new(10.0, 10.0));

        // Without Ctrl, style parameters remain at baseline.
        assert!(session.modal_update(double_pt).is_done());
        let Payload::Path(p) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert!((p.corner_radius - 8.0).abs() < 1e-3);
        assert!((p.stroke_width - 4.0).abs() < 1e-3);
        assert!((p.border_dash_length - 10.0).abs() < 1e-3);
        assert!((p.border_dash_gap - 6.0).abs() < 1e-3);

        // Holding Ctrl at 2x scales all four style parameters by 2x.
        let ctrl_keys = HandleKeys {
            shift: false,
            control: true,
            alt: false,
        };
        assert!(session.modal_update_keys(double_pt, ctrl_keys).is_done());
        let Payload::Path(p) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert!((p.corner_radius - 16.0).abs() < 1e-3);
        assert!((p.stroke_width - 8.0).abs() < 1e-3);
        assert!((p.border_dash_length - 20.0).abs() < 1e-3);
        assert!((p.border_dash_gap - 12.0).abs() < 1e-3);

        // Releasing Ctrl mid-drag restores baseline style parameters cleanly.
        assert!(session.modal_update(double_pt).is_done());
        let Payload::Path(p) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert!((p.corner_radius - 8.0).abs() < 1e-3);
        assert!((p.stroke_width - 4.0).abs() < 1e-3);

        // Holding Ctrl while shrinking to 0.5x scales all four parameters down by 0.5x.
        assert!(session.modal_update_keys(half_pt, ctrl_keys).is_done());
        let Payload::Path(p) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert!((p.corner_radius - 4.0).abs() < 1e-3);
        assert!((p.stroke_width - 2.0).abs() < 1e-3);
        assert!((p.border_dash_length - 5.0).abs() < 1e-3);
        assert!((p.border_dash_gap - 3.0).abs() < 1e-3);

        let before_hist = session.history().len();
        assert!(session.modal_confirm().is_done());
        assert_eq!(session.history().len(), before_hist + 1);
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::TransformScale)
        );

        // Single undo reverts both transform and parameters; redo re-applies both.
        assert!(session.undo());
        assert!((session.document().object(id).unwrap().transform().scale.x - 1.0).abs() < 1e-3);
        let Payload::Path(undone) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert!((undone.corner_radius - 8.0).abs() < 1e-3);
        assert!((undone.stroke_width - 4.0).abs() < 1e-3);
        assert!((undone.border_dash_length - 10.0).abs() < 1e-3);
        assert!((undone.border_dash_gap - 6.0).abs() < 1e-3);

        assert!(session.redo());
        assert!((session.document().object(id).unwrap().transform().scale.x - 0.5).abs() < 1e-3);
        let Payload::Path(redone) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert!((redone.corner_radius - 4.0).abs() < 1e-3);
        assert!((redone.stroke_width - 2.0).abs() < 1e-3);
        assert!((redone.border_dash_length - 5.0).abs() < 1e-3);
        assert!((redone.border_dash_gap - 3.0).abs() < 1e-3);
    }

    #[test]
    fn text_resize_changes_frame_only_until_ctrl_scales_content_and_style() {
        let mut session = Session::new(Vec2::new(200.0, 200.0));
        let mut text = crate::Text::new("hello world");
        text.width = 40.0;
        text.height = 50.0;
        text.corner_radius = 10.0;
        text.stroke_width = 4.0;
        text.border_dashed = true;
        text.border_dash_length = 8.0;
        text.border_dash_gap = 6.0;
        let orig_font_size = text.font_size;
        let orig_line_height = text.line_height;
        let orig_padding = text.padding;
        let OpResult::Done(id) = session.exec(AddObject {
            name: "note".into(),
            object: NewObject::Text(text),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add text failed");
        };

        // Edge resize without Ctrl: updates frame width only, pins west edge, keeps transform scale = 1,
        // and leaves font_size / line_height / padding / border styles untouched.
        assert!(session.invoke_scale(ResizeHandle::East, id).is_done());
        let west = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(0.0, 25.0));
        assert!(
            session
                .modal_update(Vec2::new(west.x + 80.0, west.y))
                .is_done()
        );

        let transform = session.document().object(id).unwrap().transform();
        assert!((transform.scale.x - 1.0).abs() < 1e-3);
        assert!((transform.scale.y - 1.0).abs() < 1e-3);
        let aabb = session.document().world_aabb(id).unwrap();
        assert!((aabb.min.x - 0.0).abs() < 1e-3);
        assert!((aabb.max.x - 80.0).abs() < 1e-3);
        assert!((aabb.min.y - 0.0).abs() < 1e-3);
        assert!((aabb.max.y - 50.0).abs() < 1e-3);

        let Payload::Text(frame_only) = session.document().object_payload(id).unwrap() else {
            panic!("expected text");
        };
        assert!((frame_only.width - 80.0).abs() < 1e-3);
        assert!((frame_only.height - 50.0).abs() < 1e-3);
        assert!((frame_only.font_size - orig_font_size).abs() < 1e-3);
        assert!((frame_only.line_height - orig_line_height).abs() < 1e-3);
        assert!((frame_only.padding - orig_padding).abs() < 1e-3);
        assert!((frame_only.corner_radius - 10.0).abs() < 1e-3);
        assert!((frame_only.stroke_width - 4.0).abs() < 1e-3);
        assert!((frame_only.border_dash_length - 8.0).abs() < 1e-3);
        assert!((frame_only.border_dash_gap - 6.0).abs() < 1e-3);

        // Holding Ctrl scales content and style parameters by style_scale = (2 + 1) / 2 = 1.5.
        let ctrl_keys = HandleKeys {
            shift: false,
            control: true,
            alt: false,
        };
        assert!(
            session
                .modal_update_keys(Vec2::new(west.x + 80.0, west.y), ctrl_keys)
                .is_done()
        );
        let Payload::Text(scaled) = session.document().object_payload(id).unwrap() else {
            panic!("expected text");
        };
        assert!((scaled.width - 80.0).abs() < 1e-3);
        assert!((scaled.height - 50.0).abs() < 1e-3);
        assert!((scaled.font_size - orig_font_size * 1.5).abs() < 1e-3);
        assert!((scaled.line_height - orig_line_height * 1.5).abs() < 1e-3);
        assert!((scaled.padding - orig_padding * 1.5).abs() < 1e-3);
        assert!((scaled.corner_radius - 15.0).abs() < 1e-3);
        assert!((scaled.stroke_width - 6.0).abs() < 1e-3);
        assert!((scaled.border_dash_length - 12.0).abs() < 1e-3);
        assert!((scaled.border_dash_gap - 9.0).abs() < 1e-3);

        // Releasing Ctrl mid-drag restores baseline metrics/styles while keeping the resized frame.
        assert!(
            session
                .modal_update(Vec2::new(west.x + 80.0, west.y))
                .is_done()
        );
        let Payload::Text(released) = session.document().object_payload(id).unwrap() else {
            panic!("expected text");
        };
        assert!((released.width - 80.0).abs() < 1e-3);
        assert!((released.height - 50.0).abs() < 1e-3);
        assert!((released.font_size - orig_font_size).abs() < 1e-3);
        assert!((released.line_height - orig_line_height).abs() < 1e-3);
        assert!((released.padding - orig_padding).abs() < 1e-3);
        assert!((released.corner_radius - 10.0).abs() < 1e-3);
        assert!((released.stroke_width - 4.0).abs() < 1e-3);

        // Cancel restores baseline frame, transform, and parameters with zero history entries.
        let before_hist = session.history().len();
        assert!(session.modal_cancel().is_done());
        assert_eq!(session.history().len(), before_hist);
        assert!((session.document().object(id).unwrap().transform().scale.x - 1.0).abs() < 1e-3);
        let Payload::Text(restored) = session.document().object_payload(id).unwrap() else {
            panic!("expected text");
        };
        assert!((restored.width - 40.0).abs() < 1e-3);
        assert!((restored.height - 50.0).abs() < 1e-3);
        assert!((restored.font_size - orig_font_size).abs() < 1e-3);
        assert!((restored.padding - orig_padding).abs() < 1e-3);
        assert!((restored.corner_radius - 10.0).abs() < 1e-3);
        assert!((restored.stroke_width - 4.0).abs() < 1e-3);
        assert!((restored.border_dash_length - 8.0).abs() < 1e-3);
        assert!((restored.border_dash_gap - 6.0).abs() < 1e-3);
    }

    #[test]
    fn text_corner_aspect_shift_and_undo_redo_follow_shape_contract() {
        let mut session = Session::new(Vec2::new(200.0, 200.0));
        let mut text = crate::Text::new("note");
        text.width = 40.0;
        text.height = 20.0;
        let orig_font_size = text.font_size;
        let orig_padding = text.padding;
        let OpResult::Done(id) = session.exec(AddObject {
            name: "note".into(),
            object: NewObject::Text(text),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add text failed");
        };

        // Corner handle keeps aspect unless Shift is held, and keeps transform scale at 1.
        assert!(session.invoke_scale(ResizeHandle::SouthEast, id).is_done());
        let vp = session.context().viewport();
        let target = vp.world_to_screen(Vec2::new(80.0, 28.0));
        assert!(session.modal_update(target).is_done());
        let Payload::Text(locked) = session.document().object_payload(id).unwrap() else {
            panic!("expected text");
        };
        // Corner handle keeps aspect via diagonal projection:
        // (80*40 + 28*20) / (40^2 + 20^2) = 3760 / 2000 = 1.88 => 75.2 x 37.6.
        assert!((locked.width - 75.2).abs() < 1e-3);
        assert!((locked.height - 37.6).abs() < 1e-3);
        assert!((locked.font_size - orig_font_size).abs() < 1e-3);
        assert!((locked.padding - orig_padding).abs() < 1e-3);

        // Shift frees aspect ratio while still resizing frame only.
        assert!(
            session
                .modal_update_keys(
                    target,
                    HandleKeys {
                        shift: true,
                        control: false,
                        alt: false,
                    },
                )
                .is_done()
        );
        let Payload::Text(freed) = session.document().object_payload(id).unwrap() else {
            panic!("expected text");
        };
        assert!((freed.width - 80.0).abs() < 1e-3);
        assert!((freed.height - 28.0).abs() < 1e-3);
        assert!((freed.font_size - orig_font_size).abs() < 1e-3);
        assert!(session.modal_confirm().is_done());

        assert!(session.undo());
        let Payload::Text(undone) = session.document().object_payload(id).unwrap() else {
            panic!("expected text");
        };
        assert!((undone.width - 40.0).abs() < 1e-3);
        assert!((undone.height - 20.0).abs() < 1e-3);
        assert!((session.document().world_aabb(id).unwrap().min.x - 0.0).abs() < 1e-3);

        assert!(session.redo());
        let Payload::Text(redone) = session.document().object_payload(id).unwrap() else {
            panic!("expected text");
        };
        assert!((redone.width - 80.0).abs() < 1e-3);
        assert!((redone.height - 28.0).abs() < 1e-3);

        // Ctrl-scale confirm + undo + redo scales typography and style in one step.
        assert!(session.invoke_scale(ResizeHandle::SouthEast, id).is_done());
        let double = vp.world_to_screen(Vec2::new(160.0, 56.0));
        assert!(
            session
                .modal_update_keys(
                    double,
                    HandleKeys {
                        shift: false,
                        control: true,
                        alt: false,
                    },
                )
                .is_done()
        );
        assert!(session.modal_confirm().is_done());
        let Payload::Text(ctrl_scaled) = session.document().object_payload(id).unwrap() else {
            panic!("expected text");
        };
        assert!((ctrl_scaled.width - 160.0).abs() < 1e-3);
        assert!((ctrl_scaled.height - 56.0).abs() < 1e-3);
        assert!((ctrl_scaled.font_size - orig_font_size * 2.0).abs() < 1e-3);
        assert!((ctrl_scaled.padding - orig_padding * 2.0).abs() < 1e-3);

        assert!(session.undo());
        let Payload::Text(ctrl_undone) = session.document().object_payload(id).unwrap() else {
            panic!("expected text");
        };
        assert!((ctrl_undone.width - 80.0).abs() < 1e-3);
        assert!((ctrl_undone.font_size - orig_font_size).abs() < 1e-3);

        assert!(session.redo());
        let Payload::Text(ctrl_redone) = session.document().object_payload(id).unwrap() else {
            panic!("expected text");
        };
        assert!((ctrl_redone.width - 160.0).abs() < 1e-3);
        assert!((ctrl_redone.font_size - orig_font_size * 2.0).abs() < 1e-3);
    }

    #[test]
    fn code_block_and_markdown_follow_frame_bounds_and_ctrl_scaling_contract() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(code_id) = session.exec(AddObject {
            name: "Code".into(),
            object: NewObject::CodeBlock(crate::CodeBlock::new("fn main() {}", "rust", "main.rs")),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add code");
        };
        let OpResult::Done(md_id) = session.exec(AddObject {
            name: "Markdown".into(),
            object: NewObject::Markdown(crate::Markdown::new("# Title", "note.md")),
            transform: Transform2D {
                translation: Vec2::new(400.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add markdown");
        };

        // Frame-only resize without Ctrl keeps font_size / padding / corner_radius unchanged.
        session.select_only(code_id);
        assert!(session.invoke_scale(ResizeHandle::East, code_id).is_done());
        let target = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(720.0, 110.0));
        assert!(session.modal_update(target).is_done());
        let Payload::CodeBlock(cb_plain) = session.document().object_payload(code_id).unwrap()
        else {
            panic!("expected code");
        };
        assert!((cb_plain.width - 720.0).abs() < 1e-2);
        assert!((cb_plain.font_size - crate::CodeBlock::DEFAULT_FONT_SIZE).abs() < 1e-3);
        assert!((cb_plain.padding - crate::CodeBlock::DEFAULT_PADDING).abs() < 1e-3);

        // Ctrl held scales font_size, line_height, padding, and corner_radius proportionally.
        assert!(
            session
                .modal_update_keys(
                    target,
                    HandleKeys {
                        shift: false,
                        control: true,
                        alt: false,
                    },
                )
                .is_done()
        );
        let Payload::CodeBlock(cb_ctrl) = session.document().object_payload(code_id).unwrap()
        else {
            panic!("expected code");
        };
        assert!((cb_ctrl.font_size - crate::CodeBlock::DEFAULT_FONT_SIZE * 1.5).abs() < 1e-2);
        assert!((cb_ctrl.padding - crate::CodeBlock::DEFAULT_PADDING * 1.5).abs() < 1e-2);
        assert!(session.modal_confirm().is_done());

        // Markdown frame-only + Ctrl scale + undo.
        session.select_only(md_id);
        assert!(
            session
                .invoke_scale(ResizeHandle::SouthEast, md_id)
                .is_done()
        );
        let md_double = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(400.0 + 720.0, 480.0));
        assert!(
            session
                .modal_update_keys(
                    md_double,
                    HandleKeys {
                        shift: false,
                        control: true,
                        alt: false,
                    },
                )
                .is_done()
        );
        assert!(session.modal_confirm().is_done());
        let Payload::Markdown(md_scaled) = session.document().object_payload(md_id).unwrap() else {
            panic!("expected markdown");
        };
        assert!((md_scaled.width - 720.0).abs() < 1e-2);
        assert!((md_scaled.height - 480.0).abs() < 1e-2);
        assert!((md_scaled.font_size - crate::Markdown::DEFAULT_FONT_SIZE * 2.0).abs() < 1e-2);
        assert!(session.undo());
        let Payload::Markdown(md_undone) = session.document().object_payload(md_id).unwrap() else {
            panic!("expected markdown");
        };
        assert!((md_undone.width - crate::Markdown::DEFAULT_WIDTH).abs() < 1e-2);
        assert!((md_undone.font_size - crate::Markdown::DEFAULT_FONT_SIZE).abs() < 1e-2);
    }

    #[test]
    fn rotated_text_resize_pins_opposite_edge_and_mixed_multi_select_works() {
        let mut session = Session::new(Vec2::new(200.0, 200.0));
        let mut text = crate::Text::new("rot");
        text.width = 40.0;
        text.height = 20.0;
        let orig_font = text.font_size;
        let OpResult::Done(text_id) = session.exec(AddObject {
            name: "rot".into(),
            object: NewObject::Text(text),
            transform: Transform2D {
                translation: Vec2::ZERO,
                rotation: std::f32::consts::FRAC_PI_2,
                scale: Vec2::new(1.0, 1.0),
            },
            parent: None,
        }) else {
            panic!("add rotated text failed");
        };

        // At 90° rotation, local +X points down (+Y in world). Pin west edge (top in world at y = -10).
        let center = Vec2::new(20.0, 10.0);
        let initial_transform = session.document().object(text_id).unwrap().transform();
        let initial_west = initial_transform.map_point(Vec2::new(0.0, 10.0), Vec2::new(40.0, 20.0));
        assert!(session.invoke_scale(ResizeHandle::East, text_id).is_done());
        let target = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(center.x, initial_west.y + 80.0));
        assert!(session.modal_update(target).is_done());
        let Payload::Text(rot_text) = session.document().object_payload(text_id).unwrap() else {
            panic!("expected text");
        };
        assert!((rot_text.width - 80.0).abs() < 1e-3);
        assert!((rot_text.height - 20.0).abs() < 1e-3);
        let updated_transform = session.document().object(text_id).unwrap().transform();
        assert!((updated_transform.scale.x - 1.0).abs() < 1e-3);
        let updated_west = updated_transform.map_point(Vec2::new(0.0, 10.0), Vec2::new(80.0, 20.0));
        assert!((updated_west.x - initial_west.x).abs() < 1e-3);
        assert!((updated_west.y - initial_west.y).abs() < 1e-3);
        assert!(session.modal_confirm().is_done());

        // Mixed multi-select: Path + Text scaled together with Ctrl.
        let mut rect = VectorPath::rectangle(20.0, 20.0, 4.0);
        rect.stroke_width = 2.0;
        let OpResult::Done(rect_id) = session.exec(AddObject {
            name: "rect".into(),
            object: NewObject::Path(rect),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add rect failed");
        };
        session.select_set([rect_id, text_id]);
        assert!(
            session
                .invoke_scale(ResizeHandle::SouthEast, rect_id)
                .is_done()
        );
        let double = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(40.0, 40.0));
        assert!(
            session
                .modal_update_keys(
                    double,
                    HandleKeys {
                        shift: false,
                        control: true,
                        alt: false,
                    },
                )
                .is_done()
        );
        let rect_t = session.document().object(rect_id).unwrap().transform();
        assert!((rect_t.scale.x - 2.0).abs() < 1e-3);
        let Payload::Path(p) = session.document().object_payload(rect_id).unwrap() else {
            panic!("expected path");
        };
        assert!((p.corner_radius - 8.0).abs() < 1e-3);
        assert!((p.stroke_width - 4.0).abs() < 1e-3);

        let text_t = session.document().object(text_id).unwrap().transform();
        assert!((text_t.scale.x - 1.0).abs() < 1e-3);
        let Payload::Text(t) = session.document().object_payload(text_id).unwrap() else {
            panic!("expected text");
        };
        assert!((t.width - 160.0).abs() < 1e-3);
        assert!((t.height - 40.0).abs() < 1e-3);
        assert!((t.font_size - orig_font * 2.0).abs() < 1e-3);
        assert!(session.modal_confirm().is_done());
    }

    #[test]
    fn control_scale_skips_inactive_dash_and_unroundable_corners_and_handles_multi_select() {
        let mut session = Session::new(Vec2::new(200.0, 200.0));
        let mut solid_rect = VectorPath::rectangle(20.0, 20.0, 6.0);
        solid_rect.stroke_width = 3.0;
        solid_rect.border_dashed = false;
        solid_rect.border_dash_length = 9.0;
        solid_rect.border_dash_gap = 5.0;

        let mut ellipse = VectorPath::ellipse(20.0, 20.0);
        ellipse.corner_radius = 12.0;
        ellipse.stroke_width = 2.0;
        ellipse.border_dashed = true;
        ellipse.border_dash_length = 4.0;
        ellipse.border_dash_gap = 2.0;

        let OpResult::Done(id_rect) = session.exec(AddObject {
            name: "rect".into(),
            object: NewObject::Path(solid_rect),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add rect failed");
        };
        let OpResult::Done(id_ellipse) = session.exec(AddObject {
            name: "ellipse".into(),
            object: NewObject::Path(ellipse),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add ellipse failed");
        };
        session.select_set(vec![id_rect, id_ellipse]);

        assert!(
            session
                .invoke_scale(ResizeHandle::SouthEast, id_rect)
                .is_done()
        );
        let target = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(40.0, 40.0));
        assert!(
            session
                .modal_update_keys(
                    target,
                    HandleKeys {
                        shift: false,
                        control: true,
                        alt: false,
                    },
                )
                .is_done()
        );

        let Payload::Path(r) = session.document().object_payload(id_rect).unwrap() else {
            panic!("expected rect");
        };
        assert!((r.corner_radius - 12.0).abs() < 1e-3);
        assert!((r.stroke_width - 6.0).abs() < 1e-3);
        assert!((r.border_dash_length - 9.0).abs() < 1e-3);
        assert!((r.border_dash_gap - 5.0).abs() < 1e-3);

        let Payload::Path(e) = session.document().object_payload(id_ellipse).unwrap() else {
            panic!("expected ellipse");
        };
        assert!((e.corner_radius - 12.0).abs() < 1e-3);
        assert!((e.stroke_width - 4.0).abs() < 1e-3);
        assert!((e.border_dash_length - 8.0).abs() < 1e-3);
        assert!((e.border_dash_gap - 4.0).abs() < 1e-3);

        assert!(session.modal_confirm().is_done());
        assert!(session.undo());

        let Payload::Path(r_undo) = session.document().object_payload(id_rect).unwrap() else {
            panic!("expected rect");
        };
        let Payload::Path(e_undo) = session.document().object_payload(id_ellipse).unwrap() else {
            panic!("expected ellipse");
        };
        assert!((r_undo.corner_radius - 6.0).abs() < 1e-3);
        assert!((r_undo.stroke_width - 3.0).abs() < 1e-3);
        assert!((e_undo.stroke_width - 2.0).abs() < 1e-3);
        assert!((e_undo.border_dash_length - 4.0).abs() < 1e-3);
    }

    #[test]
    fn shift_snaps_rotation_the_way_the_legacy_handle_did() {
        let (mut session, id) = placed();
        let mut transform = session.document().object(id).unwrap().transform();
        transform.rotation = 10.0_f32.to_radians();
        assert!(session.document_mut().set_transform(id, transform));
        let viewport = session.context().viewport();
        let center = viewport.world_to_screen(Vec2::new(5.0, 5.0));
        let start = Vec2::new(center.x + 30.0, center.y);
        assert!(session.invoke_rotate(start, id).is_done());
        let dragged = pointer_at(center, 20.0_f32.to_radians(), 30.0);
        assert!(
            session
                .modal_update_keys(
                    dragged,
                    HandleKeys {
                        shift: true,
                        control: false,
                        alt: false,
                    },
                )
                .is_done()
        );
        let rotation = session.document().object(id).unwrap().transform().rotation;
        assert!(rotation.abs() < 1e-3, "20° rounds to 0°, got {rotation}");

        let dragged = pointer_at(center, 30.0_f32.to_radians(), 30.0);
        assert!(
            session
                .modal_update_keys(
                    dragged,
                    HandleKeys {
                        shift: true,
                        control: false,
                        alt: false,
                    },
                )
                .is_done()
        );
        let rotation = session.document().object(id).unwrap().transform().rotation;
        assert!(
            (rotation - std::f32::consts::FRAC_PI_4).abs() < 1e-3,
            "30° rounds to 45°, got {rotation}"
        );
    }

    fn pointer_at(center: Vec2, radians: f32, radius: f32) -> Vec2 {
        Vec2::new(
            center.x + radians.cos() * radius,
            center.y + radians.sin() * radius,
        )
    }

    #[test]
    fn rotate_follows_the_pointer_angle_and_cancel_restores() {
        let (mut session, id) = placed();
        let viewport = session.context().viewport();
        let center = viewport.world_to_screen(Vec2::new(5.0, 5.0));
        let start = Vec2::new(center.x + 30.0, center.y);
        assert!(session.invoke_rotate(start, id).is_done());
        let below = Vec2::new(center.x, center.y + 30.0);
        assert!(session.modal_update(below).is_done());
        let rotation = session.document().object(id).unwrap().transform().rotation;
        assert!((rotation - std::f32::consts::FRAC_PI_2).abs() < 1e-3);
        let before = session.history().len();
        assert!(session.modal_cancel().is_done());
        assert_eq!(
            session.document().object(id).unwrap().transform().rotation,
            0.0
        );
        assert_eq!(session.history().len(), before);
    }

    #[test]
    fn shift_snaps_translate_to_45_degree_rays_and_releases_cleanly() {
        let (mut session, id) = placed();
        let origin_screen = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(5.0, 5.0));
        assert!(session.invoke_translate(origin_screen).is_done());

        let shift_keys = HandleKeys {
            shift: true,
            control: false,
            alt: false,
        };
        let len = 50.0_f32.hypot(8.0);
        // Almost horizontal -> snaps to 0° (+X).
        assert!(
            session
                .modal_update_keys(
                    Vec2::new(origin_screen.x + 50.0, origin_screen.y + 8.0),
                    shift_keys,
                )
                .is_done()
        );
        let t = session
            .document()
            .object(id)
            .unwrap()
            .transform()
            .translation;
        assert!((t.x - len).abs() < 1e-3, "expected x={len}, got {}", t.x);
        assert!(t.y.abs() < 1e-3, "expected y=0, got {}", t.y);

        // Almost vertical -> snaps to 90° (+Y).
        let len_v = 5.0_f32.hypot(50.0);
        assert!(
            session
                .modal_update_keys(
                    Vec2::new(origin_screen.x + 5.0, origin_screen.y + 50.0),
                    shift_keys,
                )
                .is_done()
        );
        let t = session
            .document()
            .object(id)
            .unwrap()
            .transform()
            .translation;
        assert!(t.x.abs() < 1e-3, "expected x=0, got {}", t.x);
        assert!(
            (t.y - len_v).abs() < 1e-3,
            "expected y={len_v}, got {}",
            t.y
        );

        // Near 45° diagonal -> snaps to 45°.
        let len_d = 35.0_f32.hypot(30.0);
        let diag = len_d * std::f32::consts::FRAC_1_SQRT_2;
        assert!(
            session
                .modal_update_keys(
                    Vec2::new(origin_screen.x + 35.0, origin_screen.y + 30.0),
                    shift_keys,
                )
                .is_done()
        );
        let t = session
            .document()
            .object(id)
            .unwrap()
            .transform()
            .translation;
        assert!((t.x - diag).abs() < 1e-3);
        assert!((t.y - diag).abs() < 1e-3);

        // Releasing Shift restores exact unsnapped accumulated cursor delta.
        assert!(
            session
                .modal_update_keys(
                    Vec2::new(origin_screen.x + 35.0, origin_screen.y + 30.0),
                    HandleKeys::default(),
                )
                .is_done()
        );
        let t = session
            .document()
            .object(id)
            .unwrap()
            .transform()
            .translation;
        assert!((t.x - 35.0).abs() < 1e-3);
        assert!((t.y - 30.0).abs() < 1e-3);
        assert!(session.modal_confirm().is_done());
    }

    #[test]
    fn control_slows_translate_smoothly_without_jumping_on_toggle() {
        let (mut session, id) = placed();
        let origin_screen = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(5.0, 5.0));
        assert!(session.invoke_translate(origin_screen).is_done());

        // Normal move (+20, +10).
        let p1 = Vec2::new(origin_screen.x + 20.0, origin_screen.y + 10.0);
        assert!(session.modal_update(p1).is_done());
        let t1 = session
            .document()
            .object(id)
            .unwrap()
            .transform()
            .translation;
        assert!((t1.x - 20.0).abs() < 1e-3);
        assert!((t1.y - 10.0).abs() < 1e-3);

        // Hold Ctrl and move another (+30, -20) -> only +3, -2 added (total +23, +8).
        let ctrl_keys = HandleKeys {
            shift: false,
            control: true,
            alt: false,
        };
        let p2 = Vec2::new(p1.x + 30.0, p1.y - 20.0);
        assert!(session.modal_update_keys(p2, ctrl_keys).is_done());
        let t2 = session
            .document()
            .object(id)
            .unwrap()
            .transform()
            .translation;
        assert!((t2.x - 23.0).abs() < 1e-3, "got {}", t2.x);
        assert!((t2.y - 8.0).abs() < 1e-3, "got {}", t2.y);

        // Release Ctrl and move (+10, +0) -> adds full +10 without jumping (total +33, +8).
        let p3 = Vec2::new(p2.x + 10.0, p2.y);
        assert!(session.modal_update(p3).is_done());
        let t3 = session
            .document()
            .object(id)
            .unwrap()
            .transform()
            .translation;
        assert!((t3.x - 33.0).abs() < 1e-3, "got {}", t3.x);
        assert!((t3.y - 8.0).abs() < 1e-3, "got {}", t3.y);

        // Ctrl + Shift combined: smooth move (+10, +2) -> accumulated (+34, +8.2), snapped to 0°.
        let ctrl_shift = HandleKeys {
            shift: true,
            control: true,
            alt: false,
        };
        let p4 = Vec2::new(p3.x + 10.0, p3.y + 2.0);
        assert!(session.modal_update_keys(p4, ctrl_shift).is_done());
        let t4 = session
            .document()
            .object(id)
            .unwrap()
            .transform()
            .translation;
        let expected_len = 34.0_f32.hypot(8.2);
        assert!((t4.x - expected_len).abs() < 1e-3, "got {}", t4.x);
        assert!(t4.y.abs() < 1e-3, "got {}", t4.y);
        assert!(session.modal_confirm().is_done());
    }

    #[test]
    fn alt_drag_duplicates_in_place_moves_clones_and_undoes_in_one_step() {
        let mut session = Session::new(Vec2::new(200.0, 200.0));
        let OpResult::Done(rect) = session.exec(AddObject {
            name: "rect".into(),
            object: NewObject::Path(VectorPath::rectangle(10.0, 10.0, 0.0)),
            transform: Transform2D {
                translation: Vec2::new(5.0, 6.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add rect failed");
        };
        let OpResult::Done(photo) = session.exec(AddObject {
            name: "photo".into(),
            object: NewObject::Image {
                width: 8.0,
                height: 8.0,
                bytes: b"alt-drag-image".to_vec(),
            },
            transform: Transform2D {
                translation: Vec2::new(20.0, 30.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add image failed");
        };
        let asset = match session.document().object_payload(photo) {
            Some(Payload::Image(image)) => image.asset,
            other => panic!("expected image, got {other:?}"),
        };
        let ptr = std::sync::Arc::as_ptr(&session.document().asset_bytes(asset).unwrap());
        let initial_refs = session.document().asset_refs(asset);
        session.select_set([rect, photo]);

        let origin = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(10.0, 10.0));
        assert!(session.invoke_translate(origin).is_done());

        let alt_keys = HandleKeys {
            shift: false,
            control: false,
            alt: true,
        };
        let p1 = Vec2::new(origin.x + 15.0, origin.y - 5.0);
        assert!(session.modal_update_keys(p1, alt_keys).is_done());

        // Originals stay untouched at baseline; clones are selected and moved.
        assert_eq!(session.document().object_count(), 4);
        assert_eq!(
            session
                .document()
                .object(rect)
                .unwrap()
                .transform()
                .translation,
            Vec2::new(5.0, 6.0)
        );
        assert_eq!(
            session
                .document()
                .object(photo)
                .unwrap()
                .transform()
                .translation,
            Vec2::new(20.0, 30.0)
        );
        let clones: Vec<ObjectId> = session.selection().iter().collect();
        assert_eq!(clones.len(), 2);
        assert!(!clones.contains(&rect));
        assert!(!clones.contains(&photo));
        assert_eq!(
            session
                .document()
                .object(clones[0])
                .unwrap()
                .transform()
                .translation,
            Vec2::new(20.0, 1.0)
        );
        assert_eq!(
            session
                .document()
                .object(clones[1])
                .unwrap()
                .transform()
                .translation,
            Vec2::new(35.0, 25.0)
        );
        assert_eq!(
            std::sync::Arc::as_ptr(&session.document().asset_bytes(asset).unwrap()),
            ptr
        );
        assert!(session.document().asset_refs(asset) > initial_refs);

        // Releasing Alt mid-drag continues moving the clones rather than reverting.
        let p2 = Vec2::new(origin.x + 25.0, origin.y + 10.0);
        assert!(session.modal_update(p2).is_done());
        assert_eq!(session.document().object_count(), 4);
        assert_eq!(
            session
                .document()
                .object(clones[0])
                .unwrap()
                .transform()
                .translation,
            Vec2::new(30.0, 16.0)
        );

        let before_hist = session.history().len();
        assert!(session.modal_confirm().is_done());
        assert_eq!(session.history().len(), before_hist + 1);
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::ObjectDuplicate)
        );

        // Single undo removes both clones; redo restores them at moved positions.
        assert!(session.undo());
        assert_eq!(session.document().object_count(), 2);
        assert!(
            clones
                .iter()
                .all(|id| session.document().object(*id).is_none())
        );
        assert!(session.document().object(photo).is_some());

        assert!(session.redo());
        assert_eq!(session.document().object_count(), 4);
        assert_eq!(
            session
                .document()
                .object(clones[0])
                .unwrap()
                .transform()
                .translation,
            Vec2::new(30.0, 16.0)
        );
        assert_eq!(
            session
                .document()
                .object(clones[1])
                .unwrap()
                .transform()
                .translation,
            Vec2::new(45.0, 40.0)
        );
    }

    #[test]
    fn alt_pressed_mid_drag_restores_originals_and_moves_clones() {
        let (mut session, id) = placed();
        let origin = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(5.0, 5.0));
        assert!(session.invoke_translate(origin).is_done());

        // Move without Alt first.
        let p1 = Vec2::new(origin.x + 12.0, origin.y + 8.0);
        assert!(session.modal_update(p1).is_done());
        assert_eq!(
            session
                .document()
                .object(id)
                .unwrap()
                .transform()
                .translation,
            Vec2::new(12.0, 8.0)
        );

        // Press Alt mid-drag: original snaps back to baseline (0, 0), clone moves to (20, 15).
        let p2 = Vec2::new(origin.x + 20.0, origin.y + 15.0);
        assert!(
            session
                .modal_update_keys(
                    p2,
                    HandleKeys {
                        shift: false,
                        control: false,
                        alt: true,
                    },
                )
                .is_done()
        );
        assert_eq!(session.document().object_count(), 2);
        assert_eq!(
            session
                .document()
                .object(id)
                .unwrap()
                .transform()
                .translation,
            Vec2::ZERO
        );
        let clone = session.selection().active().unwrap();
        assert_ne!(clone, id);
        assert_eq!(
            session
                .document()
                .object(clone)
                .unwrap()
                .transform()
                .translation,
            Vec2::new(20.0, 15.0)
        );

        assert!(session.modal_confirm().is_done());
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::ObjectDuplicate)
        );
    }

    #[test]
    fn canceling_alt_drag_removes_clones_restores_selection_and_leaves_no_history() {
        let mut session = Session::new(Vec2::new(200.0, 200.0));
        let OpResult::Done(photo) = session.exec(AddObject {
            name: "photo".into(),
            object: NewObject::Image {
                width: 8.0,
                height: 8.0,
                bytes: b"cancel-alt-drag".to_vec(),
            },
            transform: Transform2D {
                translation: Vec2::new(3.0, 4.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add image failed");
        };
        let asset = match session.document().object_payload(photo) {
            Some(Payload::Image(image)) => image.asset,
            other => panic!("expected image, got {other:?}"),
        };
        let initial_refs = session.document().asset_refs(asset);
        let before_hist = session.history().len();

        let origin = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(4.0, 4.0));
        assert!(session.invoke_translate(origin).is_done());
        assert!(
            session
                .modal_update_keys(
                    Vec2::new(origin.x + 40.0, origin.y + 20.0),
                    HandleKeys {
                        shift: false,
                        control: false,
                        alt: true,
                    },
                )
                .is_done()
        );
        let clone = session.selection().active().unwrap();
        assert_ne!(clone, photo);
        assert_eq!(session.document().object_count(), 2);

        assert!(session.modal_cancel().is_done());
        assert_eq!(session.document().object_count(), 1);
        assert!(session.document().object(clone).is_none());
        assert_eq!(
            session
                .document()
                .object(photo)
                .unwrap()
                .transform()
                .translation,
            Vec2::new(3.0, 4.0)
        );
        assert_eq!(session.selection().iter().collect::<Vec<_>>(), vec![photo]);
        assert_eq!(session.history().len(), before_hist);
        assert_eq!(session.document().asset_refs(asset), initial_refs);
    }

    #[test]
    fn text_rotation_is_locked_individually_and_in_mixed_multi_select() {
        let (mut session, rect_id) = placed();
        let OpResult::Done(text_id) = session.exec(AddObject {
            name: "note".into(),
            object: NewObject::Text(crate::Text::new("locked")),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add text failed");
        };

        let viewport = session.context().viewport();
        let center = viewport.world_to_screen(Vec2::new(75.0, 25.0));
        let start = Vec2::new(center.x + 30.0, center.y);
        assert_eq!(
            session.invoke_rotate(start, text_id),
            OpResult::Rejected(OpReject::PollFailed)
        );
        assert_eq!(
            session
                .document()
                .object(text_id)
                .unwrap()
                .transform()
                .rotation,
            0.0
        );

        session.select_set([rect_id, text_id]);
        let rect_center = viewport.world_to_screen(Vec2::new(5.0, 5.0));
        let rect_start = Vec2::new(rect_center.x + 30.0, rect_center.y);
        assert!(session.invoke_rotate(rect_start, rect_id).is_done());
        let rotated_pt = Vec2::new(rect_center.x, rect_center.y + 30.0);
        assert!(session.modal_update(rotated_pt).is_done());
        assert!(session.modal_confirm().is_done());

        assert!(
            (session
                .document()
                .object(rect_id)
                .unwrap()
                .transform()
                .rotation
                - std::f32::consts::FRAC_PI_2)
                .abs()
                < 1e-3
        );
        assert_eq!(
            session
                .document()
                .object(text_id)
                .unwrap()
                .transform()
                .rotation,
            0.0
        );
    }

    fn line_endpoints(session: &Session, id: ObjectId) -> (Vec2, Vec2) {
        let transform = session.document().object(id).unwrap().transform();
        let Payload::Line(line) = session.document().object_payload(id).unwrap() else {
            panic!("expected line");
        };
        line.world_endpoints(transform)
    }

    fn near_vec(a: Vec2, b: Vec2) {
        assert!(
            (a.x - b.x).abs() < 1e-3 && (a.y - b.y).abs() < 1e-3,
            "{a:?} != {b:?}"
        );
    }

    #[test]
    fn line_endpoint_drag_pins_opposite_and_preserves_rotation() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let (line, translation) = Line::from_endpoints(
            Vec2::new(100.0, 100.0),
            Vec2::new(200.0, 100.0),
            crate::Rgba::BLACK,
            2.0,
        );
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Line 1".into(),
            object: NewObject::Line(line),
            transform: Transform2D {
                translation,
                rotation: std::f32::consts::FRAC_PI_2,
                scale: Vec2::new(1.0, 1.0),
            },
            parent: None,
        }) else {
            panic!("add line");
        };

        let (start_before, end_before) = line_endpoints(&session, id);
        near_vec(start_before, Vec2::new(150.0, 50.0));
        near_vec(end_before, Vec2::new(150.0, 150.0));

        assert!(
            session
                .invoke_line_endpoint(id, LineEndpoint::Start)
                .is_done()
        );
        assert_eq!(session.active_modal(), Some(ModalKind::LineEndpoint));
        let vp = session.context().viewport();
        let cursor = Vec2::new(120.0, 60.0);
        assert!(session.modal_update(vp.world_to_screen(cursor)).is_done());

        let (start_mid, end_mid) = line_endpoints(&session, id);
        near_vec(start_mid, cursor);
        near_vec(end_mid, end_before);
        assert!(
            (session.document().object(id).unwrap().transform().rotation
                - std::f32::consts::FRAC_PI_2)
                .abs()
                < 1e-4
        );

        // Shift snaps dragged endpoint to a 45-degree ray from the fixed endpoint.
        let shift_keys = HandleKeys {
            shift: true,
            control: false,
            alt: false,
        };
        let off_axis = Vec2::new(150.0, 100.0);
        assert!(
            session
                .modal_update_keys(vp.world_to_screen(Vec2::new(190.0, 130.0)), shift_keys)
                .is_done()
        );
        let (start_snapped, end_snapped) = line_endpoints(&session, id);
        near_vec(end_snapped, end_before);
        let dx = start_snapped.x - end_before.x;
        let dy = start_snapped.y - end_before.y;
        assert!((dx.abs() - dy.abs()).abs() < 1e-2 || dy.abs() < 1e-2 || dx.abs() < 1e-2);
        let _ = off_axis;

        // Cancel restores original state without adding history.
        let before_hist = session.history().len();
        assert!(session.modal_cancel().is_done());
        assert_eq!(session.history().len(), before_hist);
        let (start_restored, end_restored) = line_endpoints(&session, id);
        near_vec(start_restored, start_before);
        near_vec(end_restored, end_before);

        // Confirm commits one CommittedEdit::Line step that undoes and redoes cleanly.
        assert!(
            session
                .invoke_line_endpoint(id, LineEndpoint::End)
                .is_done()
        );
        let new_end = Vec2::new(220.0, 180.0);
        assert!(session.modal_update(vp.world_to_screen(new_end)).is_done());
        assert!(session.modal_confirm().is_done());
        assert_eq!(session.history().len(), before_hist + 1);
        assert_eq!(session.history().last_edit(), Some(CommittedEdit::Line));
        let (start_after, end_after) = line_endpoints(&session, id);
        near_vec(start_after, start_before);
        near_vec(end_after, new_end);

        assert!(session.undo());
        let (start_undo, end_undo) = line_endpoints(&session, id);
        near_vec(start_undo, start_before);
        near_vec(end_undo, end_before);

        assert!(session.redo());
        let (start_redo, end_redo) = line_endpoints(&session, id);
        near_vec(start_redo, start_before);
        near_vec(end_redo, new_end);
    }

    #[test]
    fn group_scale_pins_opposite_edge_repositions_members_and_maps_line_endpoints() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let mut rect = VectorPath::rectangle(20.0, 20.0, 4.0);
        rect.stroke_width = 2.0;
        let OpResult::Done(rect_id) = session.exec(AddObject {
            name: "rect".into(),
            object: NewObject::Path(rect),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add rect");
        };

        let (line, line_translation) = Line::from_endpoints(
            Vec2::new(20.0, 10.0),
            Vec2::new(60.0, 10.0),
            crate::Rgba::BLACK,
            2.0,
        );
        let OpResult::Done(line_id) = session.exec(AddObject {
            name: "line".into(),
            object: NewObject::Line(line),
            transform: Transform2D {
                translation: line_translation,
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add line");
        };

        let mut text = crate::Text::new("hi");
        text.width = 40.0;
        text.height = 40.0;
        text.font_size = 20.0;
        text.line_height = 24.0;
        text.padding = 4.0;
        let OpResult::Done(text_id) = session.exec(AddObject {
            name: "text".into(),
            object: NewObject::Text(text),
            transform: Transform2D {
                translation: Vec2::new(60.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add text");
        };

        session.select_set([rect_id, line_id, text_id]);
        let frame = session.selection_group_frame().unwrap();
        near_vec(frame.center, Vec2::new(50.0, 20.0));
        near_vec(frame.size, Vec2::new(100.0, 40.0));
        assert!(frame.rotatable);

        assert!(
            session
                .invoke_group_scale(ResizeHandle::SouthEast)
                .is_done()
        );
        let vp = session.context().viewport();

        // Corner drag without Shift keeps aspect via diagonal projection:
        // (200*100 + 50*40) / (100^2 + 40^2) = 22000 / 11600 ≈ 1.89655.
        let corner_pt = vp.world_to_screen(Vec2::new(200.0, 50.0));
        let proj = 22000.0_f32 / 11600.0_f32;
        assert!(session.modal_update(corner_pt).is_done());
        let rect_aabb = session.document().world_aabb(rect_id).unwrap();
        near_vec(rect_aabb.min, Vec2::new(0.0, 0.0));
        near_vec(rect_aabb.max, Vec2::new(20.0 * proj, 20.0 * proj));
        let (l_from, l_to) = line_endpoints(&session, line_id);
        near_vec(l_from, Vec2::new(20.0 * proj, 10.0 * proj));
        near_vec(l_to, Vec2::new(60.0 * proj, 10.0 * proj));
        let text_aabb = session.document().world_aabb(text_id).unwrap();
        near_vec(text_aabb.min, Vec2::new(60.0 * proj, 0.0));
        near_vec(text_aabb.max, Vec2::new(100.0 * proj, 40.0 * proj));
        let Payload::Path(p_plain) = session.document().object_payload(rect_id).unwrap() else {
            panic!("expected path");
        };
        assert!((p_plain.corner_radius - 4.0).abs() < 1e-3);
        let Payload::Text(t_plain) = session.document().object_payload(text_id).unwrap() else {
            panic!("expected text");
        };
        assert!((t_plain.font_size - 20.0).abs() < 1e-3);

        // Shift frees aspect ratio (2x width, 3x height => 200x120).
        let free_pt = vp.world_to_screen(Vec2::new(200.0, 120.0));
        assert!(
            session
                .modal_update_keys(
                    free_pt,
                    HandleKeys {
                        shift: true,
                        control: false,
                        alt: false,
                    },
                )
                .is_done()
        );
        let (l_from_free, l_to_free) = line_endpoints(&session, line_id);
        near_vec(l_from_free, Vec2::new(40.0, 30.0));
        near_vec(l_to_free, Vec2::new(120.0, 30.0));
        let text_aabb_free = session.document().world_aabb(text_id).unwrap();
        near_vec(text_aabb_free.min, Vec2::new(120.0, 0.0));
        near_vec(text_aabb_free.max, Vec2::new(200.0, 120.0));

        // Ctrl scales style & typography parameters by 2x, and releasing Ctrl restores baseline.
        let double_pt = vp.world_to_screen(Vec2::new(200.0, 80.0));
        assert!(
            session
                .modal_update_keys(
                    double_pt,
                    HandleKeys {
                        shift: false,
                        control: true,
                        alt: false,
                    },
                )
                .is_done()
        );
        let Payload::Path(p_ctrl) = session.document().object_payload(rect_id).unwrap() else {
            panic!("expected path");
        };
        assert!((p_ctrl.corner_radius - 8.0).abs() < 1e-3);
        assert!((p_ctrl.stroke_width - 4.0).abs() < 1e-3);
        let Payload::Text(t_ctrl) = session.document().object_payload(text_id).unwrap() else {
            panic!("expected text");
        };
        assert!((t_ctrl.font_size - 40.0).abs() < 1e-3);
        assert!((t_ctrl.padding - 8.0).abs() < 1e-3);

        assert!(
            session
                .modal_update_keys(double_pt, HandleKeys::default())
                .is_done()
        );
        let Payload::Text(t_rel) = session.document().object_payload(text_id).unwrap() else {
            panic!("expected text");
        };
        assert!((t_rel.font_size - 20.0).abs() < 1e-3);

        // Cancel restores baselines without history.
        let before_hist = session.history().len();
        assert!(session.modal_cancel().is_done());
        assert_eq!(session.history().len(), before_hist);
        let (l_restored_from, l_restored_to) = line_endpoints(&session, line_id);
        near_vec(l_restored_from, Vec2::new(20.0, 10.0));
        near_vec(l_restored_to, Vec2::new(60.0, 10.0));

        // Confirm records a single undoable TransformScale edit.
        assert!(
            session
                .invoke_group_scale(ResizeHandle::SouthEast)
                .is_done()
        );
        assert!(
            session
                .modal_update_keys(
                    double_pt,
                    HandleKeys {
                        shift: false,
                        control: true,
                        alt: false,
                    },
                )
                .is_done()
        );
        assert!(session.modal_confirm().is_done());
        assert_eq!(session.history().len(), before_hist + 1);
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::TransformScale)
        );
        assert!(session.undo());
        near_vec(
            session.document().world_aabb(text_id).unwrap().max,
            Vec2::new(100.0, 40.0),
        );
        assert!(session.redo());
        near_vec(
            session.document().world_aabb(text_id).unwrap().max,
            Vec2::new(200.0, 80.0),
        );
    }

    #[test]
    fn group_scale_handles_rotated_group_frame_and_rotated_members() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let OpResult::Done(a_id) = session.exec(AddObject {
            name: "a".into(),
            object: NewObject::Path(VectorPath::rectangle(20.0, 10.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add a");
        };
        let OpResult::Done(b_id) = session.exec(AddObject {
            name: "b".into(),
            object: NewObject::Path(VectorPath::rectangle(20.0, 10.0, 0.0)),
            transform: Transform2D {
                translation: Vec2::new(40.0, 0.0),
                rotation: std::f32::consts::FRAC_PI_2,
                scale: Vec2::new(1.0, 1.0),
            },
            parent: None,
        }) else {
            panic!("add b");
        };

        // Active (last) rotated object sets group orientation to 90°.
        session.select_set([a_id, b_id]);
        let frame = session.selection_group_frame().unwrap();
        assert!((frame.rotation - std::f32::consts::FRAC_PI_2).abs() < 1e-4);
        // World hull: x in [0, 55], y in [-5, 15]. At 90°, group local X is world +Y (height 20),
        // group local Y is world -X (width 55).
        assert!((frame.size.x - 20.0).abs() < 1e-3);
        assert!((frame.size.y - 55.0).abs() < 1e-3);

        // Dragging East in 90°-rotated group space pulls along world +Y to double local X (20 -> 40),
        // pinning West edge at world y = -5 -> new y range [-5, 35].
        assert!(session.invoke_group_scale(ResizeHandle::East).is_done());
        let vp = session.context().viewport();
        let target = vp.world_to_screen(Vec2::new(frame.center.x, -5.0 + 40.0));
        assert!(session.modal_update(target).is_done());
        let new_frame = session.selection_group_frame().unwrap();
        assert!((new_frame.size.x - 40.0).abs() < 1e-2);
        assert!((new_frame.size.y - 55.0).abs() < 1e-2);
        let a_aabb = session.document().world_aabb(a_id).unwrap();
        let b_aabb = session.document().world_aabb(b_id).unwrap();
        assert!(a_aabb.min.y >= -5.0 - 1e-2 && a_aabb.max.y <= 35.0 + 1e-2);
        assert!(b_aabb.min.y >= -5.0 - 1e-2 && b_aabb.max.y <= 35.0 + 1e-2);
        assert!(session.modal_confirm().is_done());
    }

    #[test]
    fn group_rotate_orbits_all_members_around_group_center_and_snaps_with_shift() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let OpResult::Done(t1) = session.exec(AddObject {
            name: "t1".into(),
            object: NewObject::Text(crate::Text::new("one")),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add t1");
        };
        let OpResult::Done(t2) = session.exec(AddObject {
            name: "t2".into(),
            object: NewObject::Text(crate::Text::new("two")),
            transform: Transform2D {
                translation: Vec2::new(200.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add t2");
        };
        session.select_set([t1, t2]);
        assert!(!session.selection_group_frame().unwrap().rotatable);
        assert_eq!(
            session.invoke_group_rotate(Vec2::ZERO),
            OpResult::Rejected(OpReject::PollFailed)
        );

        let OpResult::Done(rect_id) = session.exec(AddObject {
            name: "rect".into(),
            object: NewObject::Path(VectorPath::rectangle(20.0, 20.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add rect");
        };
        let (line, line_translation) = Line::from_endpoints(
            Vec2::new(20.0, 10.0),
            Vec2::new(40.0, 10.0),
            crate::Rgba::BLACK,
            2.0,
        );
        let OpResult::Done(line_id) = session.exec(AddObject {
            name: "line".into(),
            object: NewObject::Line(line),
            transform: Transform2D {
                translation: line_translation,
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add line");
        };
        let mut text = crate::Text::new("rot");
        text.width = 20.0;
        text.height = 20.0;
        let OpResult::Done(text_id) = session.exec(AddObject {
            name: "text".into(),
            object: NewObject::Text(text),
            transform: Transform2D {
                translation: Vec2::new(40.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add text");
        };

        session.select_set([rect_id, line_id, text_id]);
        let frame = session.selection_group_frame().unwrap();
        near_vec(frame.center, Vec2::new(30.0, 10.0));
        assert!(frame.rotatable);

        let vp = session.context().viewport();
        let center_screen = vp.world_to_screen(frame.center);
        let start = pointer_at(center_screen, 0.0, 40.0);
        assert!(session.invoke_group_rotate(start).is_done());

        // Shift snaps group rotation to 45° multiples.
        let shift_keys = HandleKeys {
            shift: true,
            control: false,
            alt: false,
        };
        assert!(
            session
                .modal_update_keys(
                    pointer_at(center_screen, 35.0_f32.to_radians(), 40.0),
                    shift_keys,
                )
                .is_done()
        );
        assert!(
            (session
                .document()
                .object(rect_id)
                .unwrap()
                .transform()
                .rotation
                - std::f32::consts::FRAC_PI_4)
                .abs()
                < 1e-3
        );
        assert_eq!(
            session
                .document()
                .object(text_id)
                .unwrap()
                .transform()
                .rotation,
            0.0
        );

        // Rotating 90° orbits Rect center (10,10) -> (30,-10) and Text center (50,10) -> (30,30).
        let below = pointer_at(center_screen, std::f32::consts::FRAC_PI_2, 40.0);
        assert!(session.modal_update(below).is_done());
        let rect_t = session.document().object(rect_id).unwrap().transform();
        near_vec(
            center_of(rect_t, Vec2::new(20.0, 20.0)),
            Vec2::new(30.0, -10.0),
        );
        assert!((rect_t.rotation - std::f32::consts::FRAC_PI_2).abs() < 1e-3);

        let (l_from, l_to) = line_endpoints(&session, line_id);
        near_vec(l_from, Vec2::new(30.0, 0.0));
        near_vec(l_to, Vec2::new(30.0, 20.0));

        let text_t = session.document().object(text_id).unwrap().transform();
        near_vec(
            center_of(text_t, Vec2::new(20.0, 20.0)),
            Vec2::new(30.0, 30.0),
        );
        assert_eq!(text_t.rotation, 0.0);

        // Cancel restores, Confirm commits one TransformRotate edit with undo/redo.
        let before_hist = session.history().len();
        assert!(session.modal_cancel().is_done());
        assert_eq!(session.history().len(), before_hist);
        near_vec(
            session
                .document()
                .object(text_id)
                .unwrap()
                .transform()
                .translation,
            Vec2::new(40.0, 0.0),
        );

        assert!(session.invoke_group_rotate(start).is_done());
        assert!(session.modal_update(below).is_done());
        assert!(session.modal_confirm().is_done());
        assert_eq!(session.history().len(), before_hist + 1);
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::TransformRotate)
        );
        assert!(session.undo());
        near_vec(
            session
                .document()
                .object(rect_id)
                .unwrap()
                .transform()
                .translation,
            Vec2::ZERO,
        );
        assert!(session.redo());
        near_vec(
            center_of(
                session.document().object(rect_id).unwrap().transform(),
                Vec2::new(20.0, 20.0),
            ),
            Vec2::new(30.0, -10.0),
        );
    }

    #[test]
    fn bookmark_rejects_single_scale_and_keeps_size_during_group_scale() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(bm_id) = session.exec(AddObject {
            name: "Bookmark".into(),
            object: NewObject::Bookmark(crate::Bookmark::new(
                "Bookmark 1",
                crate::Bookmark::DEFAULT_FILL,
                crate::Bookmark::DEFAULT_TEXT_COLOR,
            )),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add bookmark");
        };
        let OpResult::Done(rect_id) = session.exec(AddObject {
            name: "Rect".into(),
            object: NewObject::Path(VectorPath::rectangle(100.0, 40.0, 0.0)),
            transform: Transform2D {
                translation: Vec2::new(150.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add rect");
        };

        session.select_only(bm_id);
        assert_eq!(
            session.invoke_scale(ResizeHandle::SouthEast, bm_id),
            OpResult::Rejected(OpReject::PollFailed)
        );
        assert_eq!(
            session.invoke_group_scale(ResizeHandle::SouthEast),
            OpResult::Rejected(OpReject::PollFailed)
        );

        let before_size = session.document().object_payload(bm_id).unwrap().size();
        session.select_set([bm_id, rect_id]);
        assert!(session.invoke_group_scale(ResizeHandle::East).is_done());
        let vp = session.context().viewport();
        let right_target = vp.world_to_screen(Vec2::new(400.0, 20.0));
        assert!(session.modal_update(right_target).is_done());
        let after_size = session.document().object_payload(bm_id).unwrap().size();
        assert_eq!(after_size, before_size);
        assert!(session.modal_confirm().is_done());
    }

    #[test]
    fn todo_list_resize_pins_opposite_edge_at_min_size_and_ctrl_scales_metrics() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Todo List".into(),
            object: NewObject::TodoList(crate::TodoList::new()),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add todo list");
        };
        let baseline_size = session.document().object_payload(id).unwrap().size();
        assert_eq!(baseline_size, Vec2::new(320.0, 176.0));

        // Drag NorthWest handle inward past needed_height (176.0) and min_width (96.0).
        // Opposite SouthEast corner at (320, 176) must remain pinned.
        session.select_only(id);
        assert!(session.invoke_scale(ResizeHandle::NorthWest, id).is_done());
        let vp = session.context().viewport();
        let past_min = vp.world_to_screen(Vec2::new(300.0, 160.0));
        assert!(
            session
                .modal_update_keys(
                    past_min,
                    HandleKeys {
                        shift: true,
                        control: false,
                        alt: false,
                    },
                )
                .is_done()
        );
        let Payload::TodoList(clamped) = session.document().object_payload(id).unwrap() else {
            panic!("todo list");
        };
        assert_eq!(clamped.width, clamped.min_width());
        assert_eq!(clamped.height, clamped.needed_height());
        let aabb = session.document().world_aabb(id).unwrap();
        near_vec(aabb.max, Vec2::new(320.0, 176.0));
        assert!(session.modal_cancel().is_done());

        // Drag SouthEast outward to 2x with Ctrl held: metrics scale proportionally.
        assert!(session.invoke_scale(ResizeHandle::SouthEast, id).is_done());
        let doubled = vp.world_to_screen(Vec2::new(640.0, 352.0));
        assert!(
            session
                .modal_update_keys(
                    doubled,
                    HandleKeys {
                        shift: false,
                        control: true,
                        alt: false,
                    },
                )
                .is_done()
        );
        assert!(session.modal_confirm().is_done());
        let Payload::TodoList(scaled) = session.document().object_payload(id).unwrap() else {
            panic!("todo list");
        };
        assert!((scaled.font_size - 28.0).abs() < 1e-2);
        assert!((scaled.padding - 16.0).abs() < 1e-2);
        assert!((scaled.width - 640.0).abs() < 1e-1);
    }

    #[test]
    fn ascii_artboard_resize_updates_grid_by_default_and_ctrl_scales_metrics() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let mut board = crate::AsciiArtboard::new();
        crate::pen_stamp(&mut board, 1, 1, '#');
        let orig_size = board.size();
        let orig_cols = board.grid_width;
        let orig_rows = board.grid_height;
        let orig_font = board.font_size;
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Ascii Artboard".into(),
            object: NewObject::AsciiArtboard(board),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add ascii artboard");
        };

        // Without Ctrl: frame resize updates grid dimensions and keeps font_size fixed.
        session.select_only(id);
        assert!(session.invoke_scale(ResizeHandle::SouthEast, id).is_done());
        let vp = session.context().viewport();
        let expanded = vp.world_to_screen(Vec2::new(
            orig_size.x + crate::AsciiArtboard::DEFAULT_CELL_W * 4.0,
            orig_size.y + crate::AsciiArtboard::DEFAULT_CELL_H * 2.0,
        ));
        assert!(
            session
                .modal_update_keys(
                    expanded,
                    HandleKeys {
                        shift: true,
                        control: false,
                        alt: false,
                    },
                )
                .is_done()
        );
        let Payload::AsciiArtboard(resized) = session.document().object_payload(id).unwrap() else {
            panic!("ascii artboard");
        };
        assert_eq!(resized.grid_width, orig_cols + 4);
        assert_eq!(resized.grid_height, orig_rows + 2);
        assert!((resized.font_size - orig_font).abs() < 1e-4);
        assert_eq!(resized.char_at(1, 1), '#');
        assert!(session.modal_cancel().is_done());

        // With Ctrl: corner drag to 2x scales font_size & cell metrics 2x while preserving grid dims.
        assert!(session.invoke_scale(ResizeHandle::SouthEast, id).is_done());
        let doubled = vp.world_to_screen(Vec2::new(orig_size.x * 2.0, orig_size.y * 2.0));
        assert!(
            session
                .modal_update_keys(
                    doubled,
                    HandleKeys {
                        shift: false,
                        control: true,
                        alt: false,
                    },
                )
                .is_done()
        );
        let Payload::AsciiArtboard(scaled) = session.document().object_payload(id).unwrap() else {
            panic!("ascii artboard");
        };
        assert_eq!(scaled.grid_width, orig_cols);
        assert_eq!(scaled.grid_height, orig_rows);
        assert!((scaled.font_size - orig_font * 2.0).abs() < 1e-2);

        // Releasing Ctrl mid-drag reverts font_size to baseline cleanly.
        assert!(
            session
                .modal_update_keys(
                    doubled,
                    HandleKeys {
                        shift: false,
                        control: false,
                        alt: false,
                    },
                )
                .is_done()
        );
        let Payload::AsciiArtboard(reverted) = session.document().object_payload(id).unwrap()
        else {
            panic!("ascii artboard");
        };
        assert!((reverted.font_size - orig_font).abs() < 1e-4);
        assert!(reverted.grid_width > orig_cols);
        assert!(session.modal_confirm().is_done());
    }

    #[test]
    fn payload_edit_modal_lifecycle_undo_redo_cancel_and_coalesce_break() {
        use crate::data::TodoList;
        use crate::ops::SetTodoList;

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let mut initial = TodoList::new();
        initial.add_task("first");
        initial.add_task("second");
        let OpResult::Done(id) = session.exec(AddObject {
            name: "todo".into(),
            object: NewObject::TodoList(initial.clone()),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add todo");
        };

        let history_before = session.history().len();
        assert!(
            session
                .invoke_payload_edit(id, CommittedEdit::TodoList)
                .is_done()
        );
        assert_eq!(session.active_modal(), Some(ModalKind::PayloadEdit));
        assert!(session.modal_payload_baseline().is_some());

        // Mismatched payload variant is rejected.
        assert_eq!(
            session.modal_update_payload(Payload::Path(VectorPath::rectangle(1.0, 1.0, 0.0))),
            OpResult::Rejected(OpReject::PollFailed)
        );

        let mut reordered = initial.clone();
        let first_id = reordered.tasks[0].id;
        assert!(reordered.move_task_to_index(first_id, 2));
        assert_ne!(reordered, initial);
        assert!(
            session
                .modal_update_payload(Payload::TodoList(reordered.clone()))
                .is_done()
        );
        assert_eq!(session.history().len(), history_before);

        assert!(session.modal_confirm().is_done());
        assert_eq!(session.active_modal(), None);
        assert_eq!(session.history().len(), history_before + 1);
        assert_eq!(session.history().last_edit(), Some(CommittedEdit::TodoList));

        // Subsequent coalescing edit must not fold into the modal commit.
        let mut after_edit = reordered.clone();
        after_edit.add_task("third");
        assert!(
            session
                .exec(SetTodoList {
                    id,
                    todo_list: after_edit.clone(),
                    coalesce: true,
                })
                .is_done()
        );
        assert_eq!(session.history().len(), history_before + 2);

        assert!(session.undo());
        assert_eq!(
            session.document().object_payload(id),
            Some(Payload::TodoList(reordered.clone()))
        );
        assert!(session.undo());
        assert_eq!(
            session.document().object_payload(id),
            Some(Payload::TodoList(initial.clone()))
        );
        assert!(session.redo());
        assert_eq!(
            session.document().object_payload(id),
            Some(Payload::TodoList(reordered.clone()))
        );

        // Cancel restores baseline with zero history.
        let before_cancel_len = session.history().len();
        assert!(
            session
                .invoke_payload_edit(id, CommittedEdit::TodoList)
                .is_done()
        );
        assert!(
            session
                .modal_update_payload(Payload::TodoList(initial.clone()))
                .is_done()
        );
        assert!(session.modal_cancel().is_done());
        assert_eq!(session.history().len(), before_cancel_len);
        assert_eq!(
            session.document().object_payload(id),
            Some(Payload::TodoList(reordered.clone()))
        );

        // Unchanged confirm adds zero history.
        assert!(
            session
                .invoke_payload_edit(id, CommittedEdit::TodoList)
                .is_done()
        );
        assert!(session.modal_confirm().is_done());
        assert_eq!(session.history().len(), before_cancel_len);
    }

    #[test]
    fn payload_edit_comic_grid_preserves_asset_refcounts_across_cancel_and_undo() {
        use crate::data::ComicGrid;
        use crate::ops::AssignComicPanelImages;

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let grid = ComicGrid::new();
        let leaf_id = grid.evaluate().leaves[0].node_id;
        let OpResult::Done(id) = session.exec(AddObject {
            name: "comic".into(),
            object: NewObject::ComicGrid(grid),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add comic");
        };
        let bytes = b"fake-png-bytes-for-comic-panel".to_vec();
        assert!(
            session
                .exec(AssignComicPanelImages {
                    id,
                    assignments: vec![(leaf_id, bytes.clone())],
                })
                .is_done()
        );
        let Payload::ComicGrid(with_img) = session.document().object_payload(id).unwrap() else {
            panic!("comic");
        };
        let asset = with_img.leaf_image(leaf_id).expect("leaf image");
        assert!(session.document().asset_bytes(asset).is_some());

        // Drop image during modal update, then cancel -> asset still alive.
        let mut without_img = with_img.clone();
        without_img.set_leaf_image(leaf_id, None);
        assert!(
            session
                .invoke_payload_edit(id, CommittedEdit::ComicGrid)
                .is_done()
        );
        assert!(
            session
                .modal_update_payload(Payload::ComicGrid(without_img.clone()))
                .is_done()
        );
        assert!(session.document().asset_bytes(asset).is_some());
        assert!(session.modal_cancel().is_done());
        assert!(session.document().asset_bytes(asset).is_some());

        // Drop image during modal update, confirm, undo, redo -> asset stays retained by history.
        assert!(
            session
                .invoke_payload_edit(id, CommittedEdit::ComicGrid)
                .is_done()
        );
        assert!(
            session
                .modal_update_payload(Payload::ComicGrid(without_img))
                .is_done()
        );
        assert!(session.modal_confirm().is_done());
        assert!(session.document().asset_bytes(asset).is_some());
        assert!(session.undo());
        assert!(session.document().asset_bytes(asset).is_some());
        assert!(session.redo());
        assert!(session.document().asset_bytes(asset).is_some());
    }

    #[test]
    fn scale_reference_skips_non_resizable_members_like_bookmark() {
        use crate::data::VectorPath;

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(rect_id) = session.exec(AddObject {
            name: "rect".into(),
            object: NewObject::Path(VectorPath::rectangle(100.0, 60.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add rect");
        };
        let mut bm = crate::Bookmark::new(
            "Pin",
            crate::Bookmark::DEFAULT_FILL,
            crate::Bookmark::DEFAULT_TEXT_COLOR,
        );
        bm.recompute_estimated_size();
        let bm_transform_before = Transform2D {
            translation: Vec2::new(200.0, 120.0),
            ..Transform2D::IDENTITY
        };
        let OpResult::Done(bm_id) = session.exec(AddObject {
            name: "bm".into(),
            object: NewObject::Bookmark(bm),
            transform: bm_transform_before,
            parent: None,
        }) else {
            panic!("add bookmark");
        };
        let bm_size_before = session.document().object_payload(bm_id).unwrap().size();

        session.select_set([rect_id, bm_id]);
        assert!(
            session
                .invoke_scale(ResizeHandle::SouthEast, rect_id)
                .is_done()
        );
        let target = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(200.0, 120.0));
        assert!(session.modal_update(target).is_done());
        assert!(session.modal_confirm().is_done());

        let bm_obj = session.document().object(bm_id).unwrap();
        assert_eq!(bm_obj.transform(), bm_transform_before);
        assert_eq!(
            session.document().object_payload(bm_id).unwrap().size(),
            bm_size_before
        );
        let rect_obj = session.document().object(rect_id).unwrap();
        assert!((rect_obj.transform().scale.x - 2.0).abs() < 1e-3);
    }

    #[test]
    fn scaling_a_clip_group_scales_mask_and_content_from_member_bounds() {
        use crate::ops::MakeClippingMask;

        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let OpResult::Done(mask) = session.exec(AddObject {
            name: "mask".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add mask");
        };
        let OpResult::Done(photo) = session.exec(AddObject {
            name: "photo".into(),
            object: NewObject::Image {
                width: 80.0,
                height: 40.0,
                bytes: b"px".to_vec(),
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add photo");
        };
        let OpResult::Done(group) = session.exec(MakeClippingMask {
            ids: vec![mask, photo],
        }) else {
            panic!("make clip");
        };
        assert_eq!(session.selection().iter().collect::<Vec<_>>(), vec![group]);

        let Payload::Group(mut drifted) = session.document().object_payload(group).unwrap() else {
            panic!("group");
        };
        drifted.width = 10.0;
        drifted.height = 10.0;
        assert!(
            session
                .document_mut()
                .replace_payload(group, Payload::Group(drifted))
        );
        assert!(session.document_mut().set_transform(
            group,
            Transform2D {
                translation: Vec2::new(200.0, 200.0),
                ..Transform2D::IDENTITY
            },
        ));
        let frame = session.group_selection_frame(group).unwrap();
        assert!((frame.size.x - 80.0).abs() < 1e-3);
        assert!((frame.size.y - 40.0).abs() < 1e-3);
        assert!((frame.center.x - 40.0).abs() < 1e-3);
        assert!((frame.center.y - 20.0).abs() < 1e-3);

        assert!(session.invoke_scale(ResizeHandle::East, group).is_done());
        let target = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(160.0, 20.0));
        assert!(session.modal_update(target).is_done());

        let photo_t = session.document().object(photo).unwrap().transform();
        assert!((photo_t.scale.x - 2.0).abs() < 1e-3);
        assert!((photo_t.scale.y - 1.0).abs() < 1e-3);
        assert!((photo_t.translation.x - 40.0).abs() < 1e-2);
        let mask_t = session.document().object(mask).unwrap().transform();
        assert!((mask_t.scale.x - 2.0).abs() < 1e-3);
        assert!((mask_t.scale.y - 1.0).abs() < 1e-3);
        let Payload::Group(fitted) = session.document().object_payload(group).unwrap() else {
            panic!("group");
        };
        assert!((fitted.width - 160.0).abs() < 1e-2);
        assert!((fitted.height - 40.0).abs() < 1e-2);
        assert!(fitted.clip);
        let group_t = session.document().object(group).unwrap().transform();
        assert!((group_t.translation.x - 0.0).abs() < 1e-2);
        assert!((group_t.translation.y - 0.0).abs() < 1e-2);

        assert!(session.modal_confirm().is_done());
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::TransformScale)
        );
        assert!(session.undo());
        let photo_back = session.document().object(photo).unwrap().transform();
        assert!((photo_back.scale.x - 1.0).abs() < 1e-3);
        let Payload::Group(restored) = session.document().object_payload(group).unwrap() else {
            panic!("group");
        };
        assert!((restored.width - 10.0).abs() < 1e-3);
        assert!(
            (session
                .document()
                .object(group)
                .unwrap()
                .transform()
                .translation
                .x
                - 200.0)
                .abs()
                < 1e-3
        );

        let viewport = session.context().viewport();
        let pivot = viewport.world_to_screen(Vec2::new(40.0, 20.0));
        let start = Vec2::new(pivot.x + 30.0, pivot.y);
        assert!(session.invoke_rotate(start, group).is_done());
        assert!(
            session
                .modal_update(Vec2::new(pivot.x, pivot.y + 30.0))
                .is_done()
        );
        let quarter = std::f32::consts::FRAC_PI_2;
        assert!(
            (session
                .document()
                .object(photo)
                .unwrap()
                .transform()
                .rotation
                - quarter)
                .abs()
                < 1e-3
        );
        assert!(
            (session
                .document()
                .object(mask)
                .unwrap()
                .transform()
                .rotation
                - quarter)
                .abs()
                < 1e-3
        );
        let mask_center = {
            let t = session.document().object(mask).unwrap().transform();
            Vec2::new(t.translation.x + 20.0, t.translation.y + 20.0)
        };
        assert!((mask_center.x - 40.0).abs() < 1e-2);
        assert!((mask_center.y - 0.0).abs() < 1e-2);
        assert!(session.modal_cancel().is_done());
        assert!(
            (session
                .document()
                .object(photo)
                .unwrap()
                .transform()
                .rotation)
                .abs()
                < 1e-3
        );
    }

    #[test]
    fn alt_scale_resizes_single_object_around_center_and_combines_with_shift_and_ctrl() {
        let mut session = Session::new(Vec2::new(200.0, 200.0));
        let mut rect = VectorPath::rectangle(10.0, 10.0, 4.0);
        rect.stroke_width = 2.0;
        let OpResult::Done(id) = session.exec(AddObject {
            name: "box".into(),
            object: NewObject::Path(rect),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add box failed");
        };
        let vp = session.context().viewport();

        // Alt + East edge drag expands symmetrically around center (5, 5).
        assert!(session.invoke_scale(ResizeHandle::East, id).is_done());
        let east_2x = vp.world_to_screen(Vec2::new(15.0, 5.0));
        let alt_only = HandleKeys {
            shift: false,
            control: false,
            alt: true,
        };
        assert!(session.modal_update_keys(east_2x, alt_only).is_done());
        let t = session.document().object(id).unwrap().transform();
        assert!((t.scale.x - 2.0).abs() < 1e-3);
        assert!((t.scale.y - 1.0).abs() < 1e-3);
        assert!((t.translation.x - 0.0).abs() < 1e-3);
        assert!((t.translation.y - 0.0).abs() < 1e-3);

        // Releasing Alt mid-drag switches back to opposite-edge (west) pinning.
        let plain = HandleKeys::default();
        assert!(session.modal_update_keys(east_2x, plain).is_done());
        let t = session.document().object(id).unwrap().transform();
        assert!((t.scale.x - 1.5).abs() < 1e-3);
        assert!((t.translation.x - 2.5).abs() < 1e-3);

        // Dragging past center with Alt clamps to MIN_EXTENT while keeping center fixed.
        let past_center = vp.world_to_screen(Vec2::new(2.0, 5.0));
        assert!(session.modal_update_keys(past_center, alt_only).is_done());
        let t = session.document().object(id).unwrap().transform();
        assert!((t.scale.x - MIN_EXTENT / 10.0).abs() < 1e-3);
        assert!((t.translation.x - 0.0).abs() < 1e-3);
        assert!(session.modal_cancel().is_done());

        // Corner drag with Alt keeps aspect unless Shift is held, and Ctrl scales parameters.
        assert!(session.invoke_scale(ResizeHandle::SouthEast, id).is_done());
        let corner_pt = vp.world_to_screen(Vec2::new(15.0, 11.0));
        assert!(session.modal_update_keys(corner_pt, alt_only).is_done());
        let t = session.document().object(id).unwrap().transform();
        // From center (5, 5), pointer (15, 11) gives (10, 6) projected onto (5, 5) = 1.6.
        assert!((t.scale.x - 1.6).abs() < 1e-3);
        assert!((t.scale.y - 1.6).abs() < 1e-3);
        assert!((t.translation.x - 0.0).abs() < 1e-3);
        assert!((t.translation.y - 0.0).abs() < 1e-3);

        let alt_shift = HandleKeys {
            shift: true,
            control: false,
            alt: true,
        };
        assert!(session.modal_update_keys(corner_pt, alt_shift).is_done());
        let t = session.document().object(id).unwrap().transform();
        assert!((t.scale.x - 2.0).abs() < 1e-3);
        assert!((t.scale.y - 1.2).abs() < 1e-3);
        assert!((t.translation.x - 0.0).abs() < 1e-3);
        assert!((t.translation.y - 0.0).abs() < 1e-3);

        let alt_ctrl = HandleKeys {
            shift: false,
            control: true,
            alt: true,
        };
        let history_before = session.history().len();
        let corner_2x = vp.world_to_screen(Vec2::new(15.0, 15.0));
        assert!(session.modal_update_keys(corner_2x, alt_ctrl).is_done());
        let Payload::Path(p) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert!((p.corner_radius - 8.0).abs() < 1e-3);
        assert!((p.stroke_width - 4.0).abs() < 1e-3);
        assert!(session.modal_confirm().is_done());
        assert_eq!(session.history().len(), history_before + 1);
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::TransformScale)
        );
        assert!(session.undo());
        let t_undo = session.document().object(id).unwrap().transform();
        assert!((t_undo.scale.x - 1.0).abs() < 1e-3);
        let Payload::Path(p_undo) = session.document().object_payload(id).unwrap() else {
            panic!("expected path");
        };
        assert!((p_undo.corner_radius - 4.0).abs() < 1e-3);
        assert!((p_undo.stroke_width - 2.0).abs() < 1e-3);
    }

    #[test]
    fn alt_scale_frame_bounds_rotated_and_min_clamped_keeps_center_fixed() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let mut text = crate::Text::new("rot");
        text.width = 40.0;
        text.height = 20.0;
        let OpResult::Done(text_id) = session.exec(AddObject {
            name: "rot".into(),
            object: NewObject::Text(text),
            transform: Transform2D {
                translation: Vec2::ZERO,
                rotation: std::f32::consts::FRAC_PI_2,
                scale: Vec2::new(1.0, 1.0),
            },
            parent: None,
        }) else {
            panic!("add rotated text failed");
        };

        let vp = session.context().viewport();
        let alt_only = HandleKeys {
            shift: false,
            control: false,
            alt: true,
        };
        // At 90° rotation, local +X points +Y in world; center is (20, 10).
        assert!(session.invoke_scale(ResizeHandle::East, text_id).is_done());
        let target = vp.world_to_screen(Vec2::new(20.0, 50.0));
        assert!(session.modal_update_keys(target, alt_only).is_done());
        let Payload::Text(rot_text) = session.document().object_payload(text_id).unwrap() else {
            panic!("expected text");
        };
        assert!((rot_text.width - 80.0).abs() < 1e-3);
        assert!((rot_text.height - 20.0).abs() < 1e-3);
        let t = session.document().object(text_id).unwrap().transform();
        let world_center = center_of(t, Vec2::new(rot_text.width, rot_text.height));
        assert!((world_center.x - 20.0).abs() < 1e-3);
        assert!((world_center.y - 10.0).abs() < 1e-3);
        assert!(session.modal_confirm().is_done());

        // Min-clamped FrameBounds object (Node) keeps center fixed when Alt is held.
        let OpResult::Done(node_id) = session.exec(AddObject {
            name: "Invert".into(),
            object: NewObject::Node(crate::NodePayload::new(crate::NodeKind::Invert)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add node failed");
        };
        let Payload::Node(start_node) = session.document().object_payload(node_id).unwrap() else {
            panic!("expected node");
        };
        let min_w = start_node.kind().default_width();
        let start_center = Vec2::new(start_node.width * 0.5, start_node.height * 0.5);
        session.select_only(node_id);
        assert!(session.invoke_scale(ResizeHandle::East, node_id).is_done());
        let clamped_pt = vp.world_to_screen(Vec2::new(start_center.x + 10.0, start_center.y));
        assert!(session.modal_update_keys(clamped_pt, alt_only).is_done());
        let Payload::Node(clamped_node) = session.document().object_payload(node_id).unwrap()
        else {
            panic!("expected node");
        };
        assert!((clamped_node.width - min_w).abs() < 1e-2);
        let node_t = session.document().object(node_id).unwrap().transform();
        let node_center = center_of(node_t, Vec2::new(clamped_node.width, clamped_node.height));
        assert!((node_center.x - start_center.x).abs() < 1e-2);
        assert!((node_center.y - start_center.y).abs() < 1e-2);
        assert!(session.modal_cancel().is_done());
    }

    #[test]
    fn alt_group_scale_and_fit_group_keep_frame_center_fixed() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let OpResult::Done(rect_id) = session.exec(AddObject {
            name: "rect".into(),
            object: NewObject::Path(VectorPath::rectangle(20.0, 20.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add rect failed");
        };
        let mut text = crate::Text::new("b");
        text.width = 20.0;
        text.height = 20.0;
        let OpResult::Done(text_id) = session.exec(AddObject {
            name: "text".into(),
            object: NewObject::Text(text),
            transform: Transform2D {
                translation: Vec2::new(40.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add text failed");
        };

        // Multi-selection frame is 60x20 centered at (30, 10).
        session.select_set([rect_id, text_id]);
        let vp = session.context().viewport();
        let target = vp.world_to_screen(Vec2::new(90.0, 20.0));

        assert!(
            session
                .invoke_group_scale(ResizeHandle::SouthEast)
                .is_done()
        );
        let alt_shift = HandleKeys {
            shift: true,
            control: false,
            alt: true,
        };
        assert!(session.modal_update_keys(target, alt_shift).is_done());
        let r_t = session.document().object(rect_id).unwrap().transform();
        let r_c = center_of(r_t, Vec2::new(20.0, 20.0));
        assert!((r_t.scale.x - 2.0).abs() < 1e-3);
        assert!((r_t.scale.y - 1.0).abs() < 1e-3);
        assert!((r_c.x - (-10.0)).abs() < 1e-3);
        assert!((r_c.y - 10.0).abs() < 1e-3);
        let Payload::Text(tx) = session.document().object_payload(text_id).unwrap() else {
            panic!("expected text");
        };
        assert!((tx.width - 40.0).abs() < 1e-3);
        assert!((tx.height - 20.0).abs() < 1e-3);
        let t_c = center_of(
            session.document().object(text_id).unwrap().transform(),
            Vec2::new(tx.width, tx.height),
        );
        assert!((t_c.x - 70.0).abs() < 1e-3);
        assert!((t_c.y - 10.0).abs() < 1e-3);

        // Without Shift, aspect stays locked via diagonal projection around (30, 10):
        // from_anchor = (60, 10), diag = (30, 10) -> (1800 + 100) / (900 + 100) = 1.9.
        let alt_only = HandleKeys {
            shift: false,
            control: false,
            alt: true,
        };
        assert!(session.modal_update_keys(target, alt_only).is_done());
        let r_t = session.document().object(rect_id).unwrap().transform();
        assert!((r_t.scale.x - 1.9).abs() < 1e-3);
        assert!((r_t.scale.y - 1.9).abs() < 1e-3);
        let r_c = center_of(r_t, Vec2::new(20.0, 20.0));
        assert!((r_c.x - (30.0 - 20.0 * 1.9)).abs() < 1e-3);
        assert!((r_c.y - 10.0).abs() < 1e-3);
        assert!(session.modal_confirm().is_done());
        assert!(session.undo());

        // Explicit Group unit scale with Alt keeps member-bounds center (30, 10) fixed.
        let OpResult::Done(group_id) = session.exec(crate::ops::GroupObjects {
            ids: vec![rect_id, text_id],
        }) else {
            panic!("group objects failed");
        };
        session.select_only(group_id);
        assert!(session.invoke_scale(ResizeHandle::East, group_id).is_done());
        let east_2x = vp.world_to_screen(Vec2::new(90.0, 10.0));
        assert!(session.modal_update_keys(east_2x, alt_only).is_done());
        let Payload::Group(fitted) = session.document().object_payload(group_id).unwrap() else {
            panic!("expected group");
        };
        assert!((fitted.width - 120.0).abs() < 1e-2);
        assert!((fitted.height - 20.0).abs() < 1e-2);
        let group_c = center_of(
            session.document().object(group_id).unwrap().transform(),
            Vec2::new(fitted.width, fitted.height),
        );
        assert!((group_c.x - 30.0).abs() < 1e-2);
        assert!((group_c.y - 10.0).abs() < 1e-2);
        assert!(session.modal_confirm().is_done());
        assert!(session.undo());
        let Payload::Group(undone_group) = session.document().object_payload(group_id).unwrap()
        else {
            panic!("expected group");
        };
        assert!((undone_group.width - 60.0).abs() < 1e-2);
    }

    #[test]
    fn modal_set_snap_offset_zero_is_noop_when_already_zero() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(id) = session.exec(crate::ops::AddObject {
            name: "box".into(),
            object: crate::ops::NewObject::Path(VectorPath::rectangle(40.0, 20.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add box failed");
        };
        session.select_only(id);
        assert!(session.invoke_translate(Vec2::new(0.0, 0.0)).is_done());
        assert!(!session.modal_affects_structure_or_payload());
        assert!(!session.modal_affects_geometry());
        assert!(session.modal_update(Vec2::new(15.0, 25.0)).is_done());
        let after_move = session.document().object(id).unwrap().transform();
        assert!(session.modal_set_snap_offset(Vec2::ZERO).is_done());
        assert_eq!(
            session.document().object(id).unwrap().transform(),
            after_move
        );
        assert!(
            session
                .modal_set_snap_offset(Vec2::new(2.0, -3.0))
                .is_done()
        );
        let after_snap = session.document().object(id).unwrap().transform();
        assert_eq!(
            after_snap.translation,
            Vec2::new(
                after_move.translation.x + 2.0,
                after_move.translation.y - 3.0
            )
        );
        assert!(session.modal_confirm().is_done());
    }

    #[test]
    fn alt_drag_multiple_connected_nodes_clones_internal_wires_and_undoes() {
        use crate::data::{NodeKind, NodePayload, SocketKey};
        use crate::ops::ConnectSockets;

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let add_n = |s: &mut Session, kind: NodeKind, at: Vec2| -> ObjectId {
            let OpResult::Done(id) = s.exec(AddObject {
                name: kind.default_title().into(),
                object: NewObject::Node(NodePayload::new(kind)),
                transform: Transform2D {
                    translation: at,
                    ..Transform2D::IDENTITY
                },
                parent: None,
            }) else {
                panic!("add node failed");
            };
            id
        };
        let upstream = add_n(&mut session, NodeKind::ImageInput, Vec2::new(0.0, 0.0));
        let invert = add_n(&mut session, NodeKind::Invert, Vec2::new(200.0, 0.0));
        let output = add_n(&mut session, NodeKind::ImageOutput, Vec2::new(400.0, 0.0));
        let wire_ext = session.exec(ConnectSockets {
            from_object: upstream,
            from_socket: SocketKey::IMAGE,
            to_object: invert,
            to_socket: SocketKey::IMAGE,
        });
        assert!(wire_ext.is_done());
        let wire_int = session.exec(ConnectSockets {
            from_object: invert,
            from_socket: SocketKey::IMAGE,
            to_object: output,
            to_socket: SocketKey::IMAGE,
        });
        assert!(wire_int.is_done());

        session.select_set([invert, output]);
        let hist_before = session.history().len();
        let origin = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(220.0, 20.0));
        assert!(session.invoke_translate(origin).is_done());
        assert!(
            session
                .modal_update_keys(
                    Vec2::new(origin.x, origin.y + 120.0),
                    HandleKeys {
                        shift: false,
                        control: false,
                        alt: true,
                    },
                )
                .is_done()
        );

        let clones: Vec<ObjectId> = session.selection().iter().collect();
        assert_eq!(clones.len(), 2);
        let c_invert = clones[0];
        let c_output = clones[1];
        assert_ne!(c_invert, invert);
        assert_ne!(c_output, output);
        assert_eq!(session.document().object_count(), 5);
        // Live during drag: internal wire cloned, external wire stays on original only.
        assert_eq!(session.document().connection_count(), 3);
        assert!(
            session
                .document()
                .connections_from(c_invert)
                .iter()
                .any(|(_, c)| c.to_object == c_output)
        );
        assert!(session.document().connections_to(c_invert).is_empty());

        assert!(session.modal_confirm().is_done());
        assert_eq!(session.history().len(), hist_before + 1);
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::ObjectDuplicate)
        );

        assert!(session.undo());
        assert_eq!(session.document().object_count(), 3);
        assert_eq!(session.document().connection_count(), 2);

        assert!(session.redo());
        assert_eq!(session.document().object_count(), 5);
        assert_eq!(session.document().connection_count(), 3);
        assert!(
            session
                .document()
                .connections_from(c_invert)
                .iter()
                .any(|(_, c)| c.to_object == c_output)
        );
    }

    #[test]
    fn canceling_alt_drag_of_connected_nodes_removes_clones_and_wires() {
        use crate::data::{NodeKind, NodePayload, SocketKey};
        use crate::ops::ConnectSockets;

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(a) = session.exec(AddObject {
            name: "a".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::ImageInput)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add a failed");
        };
        let OpResult::Done(b) = session.exec(AddObject {
            name: "b".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::ImageOutput)),
            transform: Transform2D {
                translation: Vec2::new(240.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add b failed");
        };
        assert!(
            session
                .exec(ConnectSockets {
                    from_object: a,
                    from_socket: SocketKey::IMAGE,
                    to_object: b,
                    to_socket: SocketKey::IMAGE,
                })
                .is_done()
        );

        session.select_set([a, b]);
        let hist_before = session.history().len();
        assert!(session.invoke_translate(Vec2::new(50.0, 50.0)).is_done());
        assert!(
            session
                .modal_update_keys(
                    Vec2::new(50.0, 180.0),
                    HandleKeys {
                        shift: false,
                        control: false,
                        alt: true,
                    },
                )
                .is_done()
        );
        assert_eq!(session.document().object_count(), 4);
        assert_eq!(session.document().connection_count(), 2);

        assert!(session.modal_cancel().is_done());
        assert_eq!(session.document().object_count(), 2);
        assert_eq!(session.document().connection_count(), 1);
        assert_eq!(session.history().len(), hist_before);
        let sel: Vec<ObjectId> = session.selection().iter().collect();
        assert_eq!(sel, vec![a, b]);
    }

    #[test]
    fn alt_drag_node_group_clones_children_wires_and_retargets_ports() {
        use crate::data::{NodeKind, NodePayload, SocketKey};
        use crate::ops::{ConnectSockets, GroupNodes};

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(src) = session.exec(AddObject {
            name: "src".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Value)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add src");
        };
        let OpResult::Done(m1) = session.exec(AddObject {
            name: "m1".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Math)),
            transform: Transform2D {
                translation: Vec2::new(150.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add m1");
        };
        let OpResult::Done(m2) = session.exec(AddObject {
            name: "m2".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Math)),
            transform: Transform2D {
                translation: Vec2::new(250.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add m2");
        };
        let OpResult::Done(out) = session.exec(AddObject {
            name: "out".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Math)),
            transform: Transform2D {
                translation: Vec2::new(400.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add out");
        };
        assert!(
            session
                .exec(ConnectSockets {
                    from_object: src,
                    from_socket: SocketKey::VALUE,
                    to_object: m1,
                    to_socket: SocketKey::A,
                })
                .is_done()
        );
        assert!(
            session
                .exec(ConnectSockets {
                    from_object: m1,
                    from_socket: SocketKey::RESULT,
                    to_object: m2,
                    to_socket: SocketKey::A,
                })
                .is_done()
        );
        assert!(
            session
                .exec(ConnectSockets {
                    from_object: m2,
                    from_socket: SocketKey::RESULT,
                    to_object: out,
                    to_socket: SocketKey::A,
                })
                .is_done()
        );
        let OpResult::Done(group) = session.exec(GroupNodes { ids: vec![m1, m2] }) else {
            panic!("group nodes");
        };
        let _out_port = session
            .document()
            .node_group_data(group)
            .unwrap()
            .ports
            .iter()
            .find(|p| p.dir == crate::data::SocketDir::Out)
            .unwrap()
            .key;

        let before_objects = session.document().object_count();
        let before_conns = session.document().connection_count();
        let before_children = session.document().children(group).len();
        session.select_only(group);

        assert!(session.invoke_translate(Vec2::new(100.0, 100.0)).is_done());
        assert!(
            session
                .modal_update_keys(
                    Vec2::new(100.0, 220.0),
                    HandleKeys {
                        shift: false,
                        control: false,
                        alt: true,
                    },
                )
                .is_done()
        );
        let dup_group = session.selection().active().unwrap();
        assert_ne!(dup_group, group);
        assert_eq!(session.document().children(dup_group).len(), before_children);
        assert_eq!(
            session.document().object_count(),
            before_objects + 1 + before_children
        );
        // Internal children did not shift with the outer group drag delta.
        let dup_children = session.document().children(dup_group);
        let orig_m1_pos = session.document().object(m1).unwrap().transform().translation;
        let orig_m2_pos = session.document().object(m2).unwrap().transform().translation;
        let dup_math_positions: Vec<Vec2> = dup_children
            .iter()
            .filter(|&&id| {
                matches!(
                    session.document().object_payload(id),
                    Some(Payload::Node(n)) if n.kind() == NodeKind::Math
                )
            })
            .map(|&id| session.document().object(id).unwrap().transform().translation)
            .collect();
        assert_eq!(dup_math_positions.len(), 2);
        assert!(dup_math_positions.contains(&orig_m1_pos));
        assert!(dup_math_positions.contains(&orig_m2_pos));
        // Group port retargeted to cloned member.
        let dup_child_keys: HashSet<String> = dup_children
            .iter()
            .map(|&id| session.document().object(id).unwrap().key().to_string())
            .collect();
        let dup_ports = session.document().node_group_data(dup_group).unwrap().ports;
        assert!(dup_ports.iter().any(|p| dup_child_keys.contains(&p.member_key)));

        assert!(session.modal_confirm().is_done());
        assert!(session.undo());
        assert_eq!(session.document().object_count(), before_objects);
        assert_eq!(session.document().connection_count(), before_conns);

        assert!(session.redo());
        assert_eq!(
            session.document().object_count(),
            before_objects + 1 + before_children
        );
        assert_eq!(session.document().children(dup_group).len(), before_children);
    }

    #[test]
    fn wide_object_corner_drag_projects_smoothly_onto_diagonal() {
        let mut session = Session::new(Vec2::new(1200.0, 800.0));
        let OpResult::Done(id) = session.exec(AddObject {
            name: "wide".into(),
            object: NewObject::Image {
                width: 600.0,
                height: 200.0,
                bytes: b"px".to_vec(),
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add wide image failed");
        };
        let vp = session.context().viewport();
        assert!(session.invoke_scale(ResizeHandle::SouthEast, id).is_done());

        // Off-diagonal expand (+50, +50): old max(fx, fy) gave 1.25x; projection gives 1.10x.
        let expand_pt = vp.world_to_screen(Vec2::new(650.0, 250.0));
        assert!(session.modal_update(expand_pt).is_done());
        let t = session.document().object(id).unwrap().transform();
        assert!((t.scale.x - 1.1).abs() < 1e-3, "got {}", t.scale.x);
        assert!((t.scale.y - 1.1).abs() < 1e-3, "got {}", t.scale.y);

        // Off-diagonal shrink (-150, -10): old max(fx, fy) stuck near 0.95x; projection gives 0.77x.
        let shrink_pt = vp.world_to_screen(Vec2::new(450.0, 190.0));
        assert!(session.modal_update(shrink_pt).is_done());
        let t = session.document().object(id).unwrap().transform();
        assert!((t.scale.x - 0.77).abs() < 1e-3, "got {}", t.scale.x);
        assert!((t.scale.y - 0.77).abs() < 1e-3, "got {}", t.scale.y);

        // Dragging past the West edge (-10, 190) smoothly shrinks instead of stalling at 1.0x.
        let past_west = vp.world_to_screen(Vec2::new(-10.0, 190.0));
        assert!(session.modal_update(past_west).is_done());
        let t = session.document().object(id).unwrap().transform();
        let expected = ((-10.0_f32 * 600.0 + 190.0 * 200.0) / 400_000.0).max(MIN_EXTENT / 200.0);
        assert!((t.scale.x - expected).abs() < 1e-3, "got {}", t.scale.x);
        assert!((t.scale.y - expected).abs() < 1e-3, "got {}", t.scale.y);
    }

    #[test]
    fn invoke_scale_at_compensates_grab_offset_for_single_and_group_handles() {
        let mut session = Session::new(Vec2::new(1200.0, 800.0));
        let OpResult::Done(id1) = session.exec(AddObject {
            name: "wide".into(),
            object: NewObject::Path(VectorPath::rectangle(600.0, 200.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add rect failed");
        };
        let vp = session.context().viewport();

        // Click 5px off-center from the SE corner (600, 200).
        let click = vp.world_to_screen(Vec2::new(605.0, 196.0));
        assert!(
            session
                .invoke_scale_at(ResizeHandle::SouthEast, id1, click)
                .is_done()
        );
        // Updating at the exact click position yields zero jump (scale remains 1.0).
        assert!(session.modal_update(click).is_done());
        let t0 = session.document().object(id1).unwrap().transform();
        assert!((t0.scale.x - 1.0).abs() < 1e-4);
        assert!((t0.scale.y - 1.0).abs() < 1e-4);
        // Moving (+60, +20) from the click point yields exact 1.10x.
        let moved = vp.world_to_screen(Vec2::new(665.0, 216.0));
        assert!(session.modal_update(moved).is_done());
        let t1 = session.document().object(id1).unwrap().transform();
        assert!((t1.scale.x - 1.1).abs() < 1e-3);
        assert!((t1.scale.y - 1.1).abs() < 1e-3);
        assert!(session.modal_cancel().is_done());

        // Same grab-offset compensation for group scale.
        let OpResult::Done(id2) = session.exec(AddObject {
            name: "second".into(),
            object: NewObject::Path(VectorPath::rectangle(100.0, 100.0, 0.0)),
            transform: Transform2D {
                translation: Vec2::new(0.0, 100.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add second rect failed");
        };
        session.select_set([id1, id2]);
        assert!(
            session
                .invoke_group_scale_at(ResizeHandle::SouthEast, click)
                .is_done()
        );
        assert!(session.modal_update(click).is_done());
        let g0 = session.document().object(id1).unwrap().transform();
        assert!((g0.scale.x - 1.0).abs() < 1e-4);
        assert!((g0.scale.y - 1.0).abs() < 1e-4);
        assert!(session.modal_update(moved).is_done());
        let g1 = session.document().object(id1).unwrap().transform();
        assert!((g1.scale.x - 1.1).abs() < 1e-3);
        assert!((g1.scale.y - 1.1).abs() < 1e-3);
    }

    #[test]
    fn negative_baseline_scale_preserves_sign_during_corner_and_edge_drag() {
        let mut session = Session::new(Vec2::new(400.0, 400.0));
        let OpResult::Done(id) = session.exec(AddObject {
            name: "flipped".into(),
            object: NewObject::Image {
                width: 100.0,
                height: 100.0,
                bytes: b"px".to_vec(),
            },
            transform: Transform2D {
                translation: Vec2::ZERO,
                rotation: 0.0,
                scale: Vec2::new(-1.0, 1.0),
            },
            parent: None,
        }) else {
            panic!("add flipped image failed");
        };
        let vp = session.context().viewport();
        assert!(session.invoke_scale(ResizeHandle::SouthEast, id).is_done());
        let corner_pt = vp.world_to_screen(Vec2::new(200.0, 160.0));
        assert!(session.modal_update(corner_pt).is_done());
        let t = session.document().object(id).unwrap().transform();
        assert!((t.scale.x - (-1.8)).abs() < 1e-3);
        assert!((t.scale.y - 1.8).abs() < 1e-3);

        // Shift free-axis edge/corner also preserves negative baseline X sign.
        assert!(
            session
                .modal_update_keys(
                    corner_pt,
                    HandleKeys {
                        shift: true,
                        control: false,
                        alt: false,
                    },
                )
                .is_done()
        );
        let t_shift = session.document().object(id).unwrap().transform();
        assert!((t_shift.scale.x - (-2.0)).abs() < 1e-3);
        assert!((t_shift.scale.y - 1.6).abs() < 1e-3);
    }

    #[test]
    fn frame_bounds_corner_shrink_stops_proportionally_at_min_frame_size() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let mut cf = crate::CopyFiles::new();
        cf.width = 360.0;
        cf.height = 240.0;
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Copy Files".into(),
            object: NewObject::CopyFiles(cf),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add copy files failed");
        };
        let vp = session.context().viewport();
        assert!(session.invoke_scale(ResizeHandle::SouthEast, id).is_done());

        // Shrink far past minimum: min_w/360 = 180/360 = 0.5, min_h/240 = 120/240 = 0.5.
        // Use a wider starting aspect (480x240) so height hits min_h (0.5) before width (0.375).
        assert!(session.modal_cancel().is_done());
        let mut wide_cf = crate::CopyFiles::new();
        wide_cf.width = 480.0;
        wide_cf.height = 240.0;
        let OpResult::Done(wide_id) = session.exec(AddObject {
            name: "Wide Copy Files".into(),
            object: NewObject::CopyFiles(wide_cf),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add wide copy files failed");
        };
        session.select_only(wide_id);
        assert!(
            session
                .invoke_scale(ResizeHandle::SouthEast, wide_id)
                .is_done()
        );
        let tiny = vp.world_to_screen(Vec2::new(20.0, 20.0));
        assert!(session.modal_update(tiny).is_done());
        let Payload::CopyFiles(clamped) = session.document().object_payload(wide_id).unwrap()
        else {
            panic!("expected copy files");
        };
        // Both axes stop together at factor 0.5 => 240x120 (preserves 2:1 aspect ratio).
        assert!((clamped.width - 240.0).abs() < 1e-2, "got {}", clamped.width);
        assert!((clamped.height - 120.0).abs() < 1e-2, "got {}", clamped.height);
    }
}
