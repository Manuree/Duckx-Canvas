use crate::context::Context;
use crate::data::{Document, selection_move_ids};
use crate::math::Vec2;
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cardinal {
    Left,
    Right,
    Up,
    Down,
}

impl Cardinal {
    pub fn unit(self) -> Vec2 {
        match self {
            Cardinal::Left => Vec2::new(-1.0, 0.0),
            Cardinal::Right => Vec2::new(1.0, 0.0),
            Cardinal::Up => Vec2::new(0.0, -1.0),
            Cardinal::Down => Vec2::new(0.0, 1.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NudgeDistance {
    Fine,
    Medium,
    Coarse,
}

impl NudgeDistance {
    pub fn from_modifiers(control: bool, shift: bool) -> Self {
        if control {
            NudgeDistance::Fine
        } else if shift {
            NudgeDistance::Coarse
        } else {
            NudgeDistance::Medium
        }
    }

    pub fn screen_px(self) -> f32 {
        match self {
            NudgeDistance::Fine => 1.0,
            NudgeDistance::Medium => 10.0,
            NudgeDistance::Coarse => 100.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NudgeSelection {
    pub cardinal: Cardinal,
    pub control: bool,
    pub shift: bool,
}

/// Nudges the specified objects by `delta` in world units without reading or disturbing selection.
#[derive(Clone, Debug, PartialEq)]
pub struct NudgeObjectIds {
    pub ids: Vec<crate::ObjectId>,
    pub delta: Vec2,
}

impl NudgeSelection {
    fn world_delta(&self, zoom: f32) -> Vec2 {
        let step = NudgeDistance::from_modifiers(self.control, self.shift).screen_px() / zoom;
        let unit = self.cardinal.unit();
        Vec2::new(unit.x * step, unit.y * step)
    }
}

fn nudge_targets(document: &Document, context: &Context) -> Vec<crate::ObjectId> {
    let selected: Vec<_> = context.selection().iter().collect();
    selection_move_ids(document, &selected)
}

fn nudge_ids(session: &mut Session, target_ids: &[crate::ObjectId], delta: Vec2) -> OpResult<()> {
    let ids = selection_move_ids(&session.document, target_ids);
    if ids.is_empty() {
        return OpResult::Rejected(OpReject::PollFailed);
    }
    let mut applied = Vec::with_capacity(ids.len());
    for id in ids {
        let Some(before) = session.document.object(id).map(|object| object.transform()) else {
            continue;
        };
        let mut after = before;
        after.translation.x += delta.x;
        after.translation.y += delta.y;
        if session.document.set_transform(id, after) {
            applied.push((id, before, after));
        }
    }
    if applied.is_empty() {
        return OpResult::Rejected(OpReject::PollFailed);
    }

    let next_epoch = session.next_epoch + 1;
    if session.history.amend_nudge(&applied, next_epoch) {
        session.discard_redo();
        session.next_epoch = next_epoch;
        session.epoch = next_epoch;
        return OpResult::Done(());
    }

    let deltas = applied
        .into_iter()
        .map(|(id, before, after)| ObjectDelta::Transform { id, before, after })
        .collect();
    session.commit(CommittedEdit::Nudge, deltas);
    OpResult::Done(())
}

impl OneShot for NudgeSelection {
    type Output = ();

    fn poll(&self, document: &Document, context: &Context) -> bool {
        !nudge_targets(document, context).is_empty()
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let selected: Vec<_> = session.context.selection().iter().collect();
        let delta = self.world_delta(session.context.viewport().zoom());
        nudge_ids(session, &selected, delta)
    }
}

impl OneShot for NudgeObjectIds {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        self.delta.x.is_finite()
            && self.delta.y.is_finite()
            && (self.delta.x != 0.0 || self.delta.y != 0.0)
            && !selection_move_ids(document, &self.ids).is_empty()
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        nudge_ids(session, &self.ids, self.delta)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{NodeKind, NodePayload};
    use crate::math::{Transform2D, Vec2};
    use crate::ops::{
        AddObject, CommittedEdit, GroupObjects, NewObject, OpReject, OpResult, RenameObject,
    };
    use crate::session::Session;

    fn session() -> Session {
        Session::new(Vec2::new(800.0, 600.0))
    }

    fn add_rect(session: &mut Session, name: &str, translation: Vec2) -> crate::ObjectId {
        match session.exec(AddObject {
            name: name.to_string(),
            object: NewObject::Path(crate::data::VectorPath::rectangle(10.0, 10.0, 0.0)),
            transform: Transform2D {
                translation,
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("add failed: {reason:?}"),
        }
    }

    fn translation(session: &Session, id: crate::ObjectId) -> Vec2 {
        session
            .document()
            .object(id)
            .unwrap()
            .transform()
            .translation
    }

    fn nudge(session: &mut Session, cardinal: Cardinal, control: bool, shift: bool) {
        let result = session.exec(NudgeSelection {
            cardinal,
            control,
            shift,
        });
        assert!(result.is_done(), "{result:?}");
    }

    #[test]
    fn plain_right_moves_the_selection_ten_pixels_and_leaves_the_rest() {
        let mut session = session();
        let selected = add_rect(&mut session, "box", Vec2::ZERO);
        let still = add_rect(&mut session, "other", Vec2::new(5.0, 6.0));
        session.select_only(selected);
        nudge(&mut session, Cardinal::Right, false, false);
        assert_eq!(translation(&session, selected), Vec2::new(10.0, 0.0));
        assert_eq!(translation(&session, still), Vec2::new(5.0, 6.0));
    }

    #[test]
    fn medium_right_halves_at_zoom_two() {
        let mut session = session();
        let id = add_rect(&mut session, "box", Vec2::ZERO);
        session.context_mut().viewport_mut().set_zoom(2.0);
        nudge(&mut session, Cardinal::Right, false, false);
        assert_eq!(translation(&session, id), Vec2::new(5.0, 0.0));
    }

    #[test]
    fn distance_follows_modifiers_and_ctrl_wins() {
        assert_eq!(
            NudgeDistance::from_modifiers(false, false),
            NudgeDistance::Medium
        );
        assert_eq!(
            NudgeDistance::from_modifiers(false, true),
            NudgeDistance::Coarse
        );
        assert_eq!(
            NudgeDistance::from_modifiers(true, false),
            NudgeDistance::Fine
        );
        assert_eq!(
            NudgeDistance::from_modifiers(true, true),
            NudgeDistance::Fine
        );
        assert_eq!(NudgeDistance::Fine.screen_px(), 1.0);
        assert_eq!(NudgeDistance::Medium.screen_px(), 10.0);
        assert_eq!(NudgeDistance::Coarse.screen_px(), 100.0);

        let mut session = session();
        let id = add_rect(&mut session, "box", Vec2::ZERO);
        nudge(&mut session, Cardinal::Right, false, true);
        assert_eq!(translation(&session, id), Vec2::new(100.0, 0.0));
        nudge(&mut session, Cardinal::Right, true, false);
        assert_eq!(translation(&session, id), Vec2::new(101.0, 0.0));
        nudge(&mut session, Cardinal::Right, true, true);
        assert_eq!(translation(&session, id), Vec2::new(102.0, 0.0));
        nudge(&mut session, Cardinal::Left, true, false);
        assert_eq!(translation(&session, id), Vec2::new(101.0, 0.0));
        nudge(&mut session, Cardinal::Down, false, false);
        assert_eq!(translation(&session, id), Vec2::new(101.0, 10.0));
    }

    #[test]
    fn up_decreases_y() {
        let mut session = session();
        let id = add_rect(&mut session, "box", Vec2::new(0.0, 4.0));
        nudge(&mut session, Cardinal::Up, false, false);
        assert_eq!(translation(&session, id), Vec2::new(0.0, -6.0));
    }

    #[test]
    fn a_selected_node_moves_with_the_same_operator() {
        let mut session = session();
        let OpResult::Done(id) = session.exec(AddObject {
            name: "Invert".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Invert)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add node");
        };
        nudge(&mut session, Cardinal::Right, false, false);
        assert_eq!(translation(&session, id), Vec2::new(10.0, 0.0));
    }

    #[test]
    fn nudging_a_group_moves_the_group_and_its_members_together() {
        let mut session = session();
        let a = add_rect(&mut session, "a", Vec2::new(1.0, 2.0));
        let b = add_rect(&mut session, "b", Vec2::new(30.0, 4.0));
        let OpResult::Done(group) = session.exec(GroupObjects { ids: vec![a, b] }) else {
            panic!("group");
        };
        let origin_group = translation(&session, group);
        let origin_a = translation(&session, a);
        let origin_b = translation(&session, b);
        nudge(&mut session, Cardinal::Right, false, false);
        assert_eq!(
            translation(&session, group),
            Vec2::new(origin_group.x + 10.0, origin_group.y)
        );
        assert_eq!(
            translation(&session, a),
            Vec2::new(origin_a.x + 10.0, origin_a.y)
        );
        assert_eq!(
            translation(&session, b),
            Vec2::new(origin_b.x + 10.0, origin_b.y)
        );
    }

    #[test]
    fn repeated_nudges_of_the_same_objects_are_one_undo_step() {
        let mut session = session();
        let id = add_rect(&mut session, "box", Vec2::ZERO);
        let other = add_rect(&mut session, "other", Vec2::new(50.0, 0.0));
        session.select_only(id);
        let before = session.history().len();

        nudge(&mut session, Cardinal::Right, false, false);
        nudge(&mut session, Cardinal::Right, false, false);
        assert_eq!(session.history().len(), before + 1);
        assert_eq!(session.history().last_edit(), Some(CommittedEdit::Nudge));
        assert_eq!(translation(&session, id), Vec2::new(20.0, 0.0));

        nudge(&mut session, Cardinal::Up, false, false);
        assert_eq!(session.history().len(), before + 1);
        assert_eq!(translation(&session, id), Vec2::new(20.0, -10.0));

        assert!(session.undo());
        assert_eq!(translation(&session, id), Vec2::ZERO);
        assert_eq!(session.history().len(), before);

        nudge(&mut session, Cardinal::Right, false, false);
        assert_eq!(session.history().len(), before + 1);
        assert_eq!(session.history().last_edit(), Some(CommittedEdit::Nudge));
        assert_eq!(translation(&session, id), Vec2::new(10.0, 0.0));
        assert!(session.undo());
        assert_eq!(translation(&session, id), Vec2::ZERO);

        session.select_only(id);
        nudge(&mut session, Cardinal::Right, false, false);
        let coalesced = session.history().len();
        session.select_add(other);
        nudge(&mut session, Cardinal::Right, false, false);
        assert_eq!(session.history().len(), coalesced + 1);
        assert_eq!(translation(&session, id), Vec2::new(20.0, 0.0));
        assert_eq!(translation(&session, other), Vec2::new(60.0, 0.0));
    }

    #[test]
    fn a_nudge_does_not_merge_with_a_mouse_translate() {
        let mut session = session();
        let id = add_rect(&mut session, "box", Vec2::ZERO);
        assert!(session.invoke_translate(Vec2::new(0.0, 0.0)).is_done());
        assert!(session.modal_update(Vec2::new(10.0, 0.0)).is_done());
        assert!(session.modal_confirm().is_done());
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::TransformTranslate)
        );
        let len = session.history().len();
        let moved = translation(&session, id);
        nudge(&mut session, Cardinal::Right, false, false);
        assert_eq!(session.history().len(), len + 1);
        assert_eq!(session.history().last_edit(), Some(CommittedEdit::Nudge));
        assert_eq!(
            translation(&session, id),
            Vec2::new(moved.x + 10.0, moved.y)
        );
    }

    #[test]
    fn an_amended_nudge_drops_redo() {
        let mut session = session();
        let id = add_rect(&mut session, "box", Vec2::ZERO);
        session.select_only(id);
        nudge(&mut session, Cardinal::Right, false, false);
        assert!(
            session
                .exec(RenameObject {
                    id,
                    name: "renamed".into(),
                })
                .is_done()
        );
        assert!(session.undo());
        assert!(session.history().can_redo());
        session.select_only(id);
        nudge(&mut session, Cardinal::Right, false, false);
        assert!(!session.history().can_redo());
        assert_eq!(translation(&session, id), Vec2::new(20.0, 0.0));
        assert_eq!(session.document().object(id).unwrap().name(), "box");
        assert!(session.undo());
        assert_eq!(translation(&session, id), Vec2::ZERO);
    }

    #[test]
    fn an_empty_selection_is_rejected() {
        let mut session = session();
        let id = add_rect(&mut session, "box", Vec2::ZERO);
        session.clear_selection();
        let len = session.history().len();
        assert_eq!(
            session.exec(NudgeSelection {
                cardinal: Cardinal::Right,
                control: false,
                shift: false,
            }),
            OpResult::Rejected(OpReject::PollFailed)
        );
        assert_eq!(session.history().len(), len);
        assert_eq!(translation(&session, id), Vec2::ZERO);
    }

    #[test]
    fn nudge_object_ids_works_with_empty_selection_and_undoes() {
        let mut session = session();
        let id = add_rect(&mut session, "box", Vec2::ZERO);
        session.clear_selection();

        assert!(
            session
                .exec(NudgeObjectIds {
                    ids: vec![id],
                    delta: Vec2::new(15.0, -5.0),
                })
                .is_done()
        );
        assert!(session.selection().is_empty());
        assert_eq!(translation(&session, id), Vec2::new(15.0, -5.0));
        assert!(session.undo());
        assert_eq!(translation(&session, id), Vec2::ZERO);
    }
}
