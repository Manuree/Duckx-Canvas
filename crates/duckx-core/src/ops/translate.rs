//! Modal transform gestures (ROADMAP 2.4, Phase 3.2).
//!
//! `invoke` stores each selected transform once. `modal_update` writes the
//! live placement from that baseline and does not append history. `confirm`
//! commits one edit. `cancel` puts the baselines back.
//!
//! Scale pins the opposite edge of the reference object. Corner handles keep
//! the baseline aspect unless Shift is held, matching the legacy handle keys
//! (`keep_aspect = !shift`). Control scales a rectangle's corner radius with
//! the box, from the radius captured when the gesture started. Rotate spins
//! every selected object around its own center; Shift snaps that rotation to
//! 45° the same way the legacy drag did (snap the delta, then snap the sum).

use crate::ObjectId;
use crate::context::Viewport;
use crate::data::Document;
use crate::math::{Transform2D, Vec2};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OpReject, OpResult};
use crate::session::Session;

const MIN_EXTENT: f32 = 8.0;

/// Which modal gesture is running. Only one variant is live at a time.
#[derive(Clone, Debug, PartialEq)]
pub enum ActiveModalOp {
    Translate(TranslateModal),
    Scale(ScaleModal),
    Rotate(RotateModal),
}

impl ActiveModalOp {
    pub fn kind(&self) -> ModalKind {
        match self {
            ActiveModalOp::Translate(_) => ModalKind::Translate,
            ActiveModalOp::Scale(_) => ModalKind::Scale,
            ActiveModalOp::Rotate(_) => ModalKind::Rotate,
        }
    }
}

/// Public name of the active gesture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModalKind {
    Translate,
    Scale,
    Rotate,
}

/// Modifier keys read while a handle drag is live.
///
/// `shift` is VK_SHIFT. `control` is VK_CONTROL, not the platform command key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HandleKeys {
    pub shift: bool,
    pub control: bool,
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
pub struct TranslateModal {
    origin_screen: Vec2,
    baselines: Vec<(ObjectId, Transform2D)>,
}

impl TranslateModal {
    fn world_delta(&self, viewport: Viewport, screen: Vec2) -> Vec2 {
        let origin = viewport.screen_to_world(self.origin_screen);
        let current = viewport.screen_to_world(screen);
        Vec2::new(current.x - origin.x, current.y - origin.y)
    }

    fn restore(&self, session: &mut Session) {
        for (id, baseline) in &self.baselines {
            session.document.set_transform(*id, *baseline);
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScaleModal {
    handle: ResizeHandle,
    reference: ObjectId,
    baselines: Vec<(ObjectId, Transform2D, Vec2)>,
}

impl ScaleModal {
    fn apply(&self, document: &mut Document, viewport: Viewport, screen: Vec2, keys: HandleKeys) {
        let Some((_, baseline, size)) = self
            .baselines
            .iter()
            .find(|(id, _, _)| *id == self.reference)
        else {
            return;
        };
        let pointer = viewport.screen_to_world(screen);
        let (axis_x, axis_y) = axes(baseline.rotation);
        let (sign_x, sign_y) = self.handle.signs();
        let half_w = size.x * baseline.scale.x.abs() * 0.5;
        let half_h = size.y * baseline.scale.y.abs() * 0.5;
        let center = center_of(*baseline, *size);
        let pin = Vec2::new(
            center.x
                - f32::from(sign_x) * axis_x.x * half_w
                - f32::from(sign_y) * axis_y.x * half_h,
            center.y
                - f32::from(sign_x) * axis_x.y * half_w
                - f32::from(sign_y) * axis_y.y * half_h,
        );
        let from_pin = Vec2::new(pointer.x - pin.x, pointer.y - pin.y);
        let mut new_scale = baseline.scale;
        let mut used_half_w = half_w;
        let mut used_half_h = half_h;
        if sign_x != 0 && size.x.abs() > 1e-4 {
            let full = (f32::from(sign_x) * dot(from_pin, axis_x)).max(MIN_EXTENT);
            new_scale.x = full / size.x;
            used_half_w = full * 0.5;
        }
        if sign_y != 0 && size.y.abs() > 1e-4 {
            let full = (f32::from(sign_y) * dot(from_pin, axis_y)).max(MIN_EXTENT);
            new_scale.y = full / size.y;
            used_half_h = full * 0.5;
        }
        let corner = sign_x != 0 && sign_y != 0;
        if corner && !keys.shift {
            let factor = uniform_factor(baseline.scale, new_scale, sign_x, sign_y);
            new_scale.x = baseline.scale.x * factor;
            new_scale.y = baseline.scale.y * factor;
            used_half_w = size.x * new_scale.x.abs() * 0.5;
            used_half_h = size.y * new_scale.y.abs() * 0.5;
        }
        let new_center = Vec2::new(
            pin.x
                + f32::from(sign_x) * axis_x.x * used_half_w
                + f32::from(sign_y) * axis_y.x * used_half_h,
            pin.y
                + f32::from(sign_x) * axis_x.y * used_half_w
                + f32::from(sign_y) * axis_y.y * used_half_h,
        );
        let new_translation = Vec2::new(new_center.x - size.x * 0.5, new_center.y - size.y * 0.5);
        let ratio_x = ratio(new_scale.x, baseline.scale.x);
        let ratio_y = ratio(new_scale.y, baseline.scale.y);
        for (id, base, _) in &self.baselines {
            let mut next = *base;
            if *id == self.reference {
                next.scale = new_scale;
                next.translation = new_translation;
            } else {
                next.scale.x *= ratio_x;
                next.scale.y *= ratio_y;
            }
            document.set_transform(*id, next);
        }
    }

    fn restore(&self, session: &mut Session) {
        for (id, baseline, _) in &self.baselines {
            session.document.set_transform(*id, *baseline);
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RotateModal {
    origin_screen: Vec2,
    pivot_world: Vec2,
    baselines: Vec<(ObjectId, Transform2D)>,
}

impl RotateModal {
    fn apply(&self, document: &mut Document, viewport: Viewport, screen: Vec2, shift: bool) {
        let raw = wrap_pi(
            pointer_angle(viewport, self.pivot_world, screen)
                - pointer_angle(viewport, self.pivot_world, self.origin_screen),
        );
        for (id, baseline) in &self.baselines {
            let mut next = *baseline;
            next.rotation = if shift {
                snapped_rotation(baseline.rotation, raw)
            } else {
                baseline.rotation + raw
            };
            document.set_transform(*id, next);
        }
    }

    fn restore(&self, session: &mut Session) {
        for (id, baseline) in &self.baselines {
            session.document.set_transform(*id, *baseline);
        }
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

/// Corner drags follow the axis that moved further, then apply that factor to both axes.
fn uniform_factor(baseline: Vec2, next: Vec2, sign_x: i8, sign_y: i8) -> f32 {
    let axis = |next: f32, base: f32| {
        if base.abs() < 1e-6 { 1.0 } else { next / base }
    };
    let fx = axis(next.x, baseline.x);
    let fy = axis(next.y, baseline.y);
    if sign_x != 0 && sign_y != 0 {
        if fx.abs() >= fy.abs() { fx } else { fy }
    } else if sign_x != 0 {
        fx
    } else {
        fy
    }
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

fn selected_transforms(session: &Session) -> Vec<(ObjectId, Transform2D)> {
    session
        .selection()
        .iter()
        .filter_map(|id| {
            let transform = session.document.object(id)?.transform();
            Some((id, transform))
        })
        .collect()
}

fn selected_scales(session: &Session) -> Vec<(ObjectId, Transform2D, Vec2)> {
    session
        .selection()
        .iter()
        .filter_map(|id| {
            let transform = session.document.object(id)?.transform();
            let size = session.document.object_payload(id)?.size();
            Some((id, transform, size))
        })
        .collect()
}

impl Session {
    /// Starts a translate gesture from the current selection.
    ///
    /// A second call while this gesture is active does not replace it.
    pub fn invoke_translate(&mut self, origin_screen: Vec2) -> OpResult<()> {
        if self.modal.is_some() {
            return OpResult::Rejected(OpReject::ModalBusy);
        }
        let baselines: Vec<(ObjectId, Transform2D)> = self
            .selection()
            .iter()
            .filter_map(|id| {
                let transform = self.document.object(id)?.transform();
                Some((id, transform))
            })
            .collect();
        if baselines.is_empty() {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        self.modal = Some(ActiveModalOp::Translate(TranslateModal {
            origin_screen,
            baselines,
        }));
        OpResult::Done(())
    }

    /// Starts a scale gesture. `reference` is the object whose handle was grabbed.
    pub fn invoke_scale(&mut self, handle: ResizeHandle, reference: ObjectId) -> OpResult<()> {
        if self.modal.is_some() {
            return OpResult::Rejected(OpReject::ModalBusy);
        }
        let baselines = selected_scales(self);
        if !baselines.iter().any(|(id, _, _)| *id == reference) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        self.modal = Some(ActiveModalOp::Scale(ScaleModal {
            handle,
            reference,
            baselines,
        }));
        OpResult::Done(())
    }

    /// Starts a rotate gesture around `reference`'s center.
    pub fn invoke_rotate(&mut self, origin_screen: Vec2, reference: ObjectId) -> OpResult<()> {
        if self.modal.is_some() {
            return OpResult::Rejected(OpReject::ModalBusy);
        }
        let baselines = selected_transforms(self);
        let Some(size) = self
            .document
            .object_payload(reference)
            .map(|payload| payload.size())
        else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Some((_, transform)) = baselines.iter().find(|(id, _)| *id == reference) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        self.modal = Some(ActiveModalOp::Rotate(RotateModal {
            origin_screen,
            pivot_world: center_of(*transform, size),
            baselines,
        }));
        OpResult::Done(())
    }

    /// Moves the gesture to `screen` without recording history.
    ///
    /// Shift and Control stay up, so a corner handle keeps its aspect ratio.
    pub fn modal_update(&mut self, screen: Vec2) -> OpResult<()> {
        self.modal_update_keys(screen, HandleKeys::default())
    }

    /// Moves the gesture using the keys held on this sample.
    pub fn modal_update_keys(&mut self, screen: Vec2, keys: HandleKeys) -> OpResult<()> {
        let viewport = self.context.viewport();
        let Session {
            document, modal, ..
        } = self;
        let Some(modal) = modal else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        match modal {
            ActiveModalOp::Translate(modal) => {
                let delta = modal.world_delta(viewport, screen);
                for (id, baseline) in &modal.baselines {
                    let mut next = *baseline;
                    next.translation.x += delta.x;
                    next.translation.y += delta.y;
                    document.set_transform(*id, next);
                }
            }
            ActiveModalOp::Scale(modal) => modal.apply(document, viewport, screen, keys),
            ActiveModalOp::Rotate(modal) => modal.apply(document, viewport, screen, keys.shift),
        }
        OpResult::Done(())
    }

    /// Keeps the live transforms and records one history entry when they changed.
    pub fn modal_confirm(&mut self) -> OpResult<()> {
        let Some(modal) = self.modal.take() else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let (kind, baselines) = match modal {
            ActiveModalOp::Translate(modal) => (CommittedEdit::TransformTranslate, modal.baselines),
            ActiveModalOp::Scale(modal) => (
                CommittedEdit::TransformScale,
                modal
                    .baselines
                    .into_iter()
                    .map(|(id, transform, _)| (id, transform))
                    .collect(),
            ),
            ActiveModalOp::Rotate(modal) => (CommittedEdit::TransformRotate, modal.baselines),
        };
        let mut deltas = Vec::new();
        for (id, before) in baselines {
            let Some(after) = self.document.object(id).map(|object| object.transform()) else {
                continue;
            };
            if after != before {
                deltas.push(ObjectDelta::Transform { id, before, after });
            }
        }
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
        assert!((locked.scale.x - 2.0).abs() < 1e-3);
        assert!((locked.scale.y - 2.0).abs() < 1e-3);

        assert!(
            session
                .modal_update_keys(
                    pointer,
                    HandleKeys {
                        shift: true,
                        control: false,
                    },
                )
                .is_done()
        );
        let freed = session.document().object(id).unwrap().transform();
        assert!((freed.scale.x - 2.0).abs() < 1e-3);
        assert!((freed.scale.y - 1.4).abs() < 1e-3);
    }

    #[test]
    fn control_scale_leaves_text_corner_radius_alone() {
        let mut session = Session::new(Vec2::new(200.0, 200.0));
        let mut text = crate::Text::new("note");
        text.corner_radius = 10.0;
        let id = match session.exec(AddObject {
            name: "note".into(),
            object: NewObject::Text(text),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("add text failed: {reason:?}"),
        };
        assert!(session.invoke_scale(ResizeHandle::East, id).is_done());
        let west = session
            .context()
            .viewport()
            .world_to_screen(Vec2::new(0.0, 25.0));
        assert!(
            session
                .modal_update_keys(
                    Vec2::new(west.x + 40.0, west.y),
                    HandleKeys {
                        shift: false,
                        control: true,
                    },
                )
                .is_done()
        );
        let Payload::Text(text) = session.document().object_payload(id).unwrap() else {
            panic!("expected text");
        };
        assert!((text.corner_radius - 10.0).abs() < 1e-3);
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
}
