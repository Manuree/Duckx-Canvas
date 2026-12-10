//! Bounded check of Session undo, redo, transactions, and translate gestures.
//!
//! Every sequence of [`DEPTH`] actions below is run on a fresh [`Session`].
//! See `.agents/skills/verify-session-history/SKILL.md`.

use crate::ObjectId;
use crate::data::VectorPath;
use crate::math::{Transform2D, Vec2};
use crate::ops::{AddObject, ModalKind, NewObject, OpReject, OpResult};
use crate::session::Session;

const DEPTH: usize = 5;
const ACTIONS: [&str; 11] = [
    "Add", "Undo", "Redo", "Begin", "CommitTx", "AbortTx", "Arm", "Nudge", "Seal", "Cancel", "Save",
];

#[derive(Clone, Debug, PartialEq)]
struct Pose {
    id: ObjectId,
    transform: Transform2D,
}

#[derive(Clone, Debug, PartialEq)]
struct Canvas {
    undo: usize,
    redo: usize,
    epoch: u64,
    next_epoch: u64,
    saved: u64,
    in_tx: bool,
    modal: Option<ModalKind>,
    objects: Vec<Pose>,
}

#[derive(Clone)]
struct Anchor {
    epoch: u64,
    undo: usize,
    redo: usize,
    objects: Vec<Pose>,
}

struct Player {
    session: Session,
    anchor: Option<Anchor>,
    arm: Option<Vec<Pose>>,
    cursor_x: f32,
    next_floor: u64,
    added: u32,
}

#[test]
fn history_event_order() {
    let mut seq = [0u8; DEPTH];
    loop {
        if let Err(report) = play(&seq) {
            panic!("{report}");
        }
        if !advance(&mut seq) {
            break;
        }
    }
}

fn play(seq: &[u8]) -> Result<(), String> {
    let mut player = Player::new();
    player.derived()?;
    for (index, action) in seq.iter().enumerate() {
        player.step(*action).map_err(|detail| {
            format!(
                "sequence: {}\nstep {} ({}): {detail}",
                label(seq),
                index + 1,
                ACTIONS[*action as usize]
            )
        })?;
    }
    if player.session.active_modal().is_none() && !player.session.in_transaction() {
        let words = label(seq);
        player
            .round_trip()
            .map_err(|detail| format!("sequence: {words}\n{detail}"))?;
    }
    Ok(())
}

fn advance(seq: &mut [u8]) -> bool {
    for slot in seq {
        if (*slot as usize) + 1 < ACTIONS.len() {
            *slot += 1;
            return true;
        }
        *slot = 0;
    }
    false
}

fn label(seq: &[u8]) -> String {
    seq.iter()
        .map(|action| ACTIONS[*action as usize])
        .collect::<Vec<_>>()
        .join(" -> ")
}

impl Player {
    fn new() -> Self {
        Self {
            session: Session::new(Vec2::new(800.0, 600.0)),
            anchor: None,
            arm: None,
            cursor_x: 400.0,
            next_floor: 0,
            added: 0,
        }
    }

    fn step(&mut self, action: u8) -> Result<(), String> {
        let before = self.canvas();
        match action {
            0 => self.add(&before)?,
            1 => self.undo(&before)?,
            2 => self.redo(&before)?,
            3 => self.begin(&before)?,
            4 => self.commit_tx(&before)?,
            5 => self.abort_tx(&before)?,
            6 => self.arm(&before)?,
            7 => self.nudge(&before)?,
            8 => self.seal(&before)?,
            9 => self.cancel(&before)?,
            10 => self.save(&before)?,
            _ => return Err(format!("unknown action {action}")),
        }
        let after = self.canvas();
        if after.next_epoch < self.next_floor {
            return Err(format!(
                "next_epoch fell from {} to {}",
                self.next_floor, after.next_epoch
            ));
        }
        self.next_floor = after.next_epoch;
        self.derived()?;
        Ok(())
    }

    fn add(&mut self, before: &Canvas) -> Result<(), String> {
        self.added += 1;
        let result = self.session.exec(AddObject {
            name: format!("n{}", self.added),
            object: NewObject::Path(VectorPath::rectangle(10.0, 10.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        });
        let after = self.canvas();
        if before.modal.is_some() {
            if result != OpResult::Rejected(OpReject::ModalBusy) || after != *before {
                return Err(format!(
                    "AddObject during a gesture must be rejected with ModalBusy and change nothing, got {result:?}\n{}",
                    diverge(before, &after)
                ));
            }
            return Ok(());
        }
        if !result.is_done() {
            return Err(format!(
                "AddObject with no parent and no gesture was {result:?}"
            ));
        }
        if after.objects.len() != before.objects.len() + 1 {
            return Err(format!(
                "AddObject did not insert one object\n{}",
                diverge(before, &after)
            ));
        }
        if after.next_epoch != before.next_epoch + 1 || after.epoch != after.next_epoch {
            return Err(format!(
                "a recorded edit must set epoch to the new next_epoch\n{}",
                diverge(before, &after)
            ));
        }
        if before.in_tx {
            if after.undo != before.undo || after.redo != before.redo || !after.in_tx {
                return Err(format!(
                    "an edit inside a transaction must leave both history stacks untouched\n{}",
                    diverge(before, &after)
                ));
            }
        } else if after.undo != before.undo + 1 || after.redo != 0 || after.in_tx {
            return Err(format!(
                "a committed edit must append one undo step and clear redo\n{}",
                diverge(before, &after)
            ));
        }
        if after.modal != before.modal || after.saved != before.saved {
            return Err(format!(
                "AddObject changed the gesture or the saved epoch\n{}",
                diverge(before, &after)
            ));
        }
        Ok(())
    }

    fn undo(&mut self, before: &Canvas) -> Result<(), String> {
        let did = self.session.undo();
        let after = self.canvas();
        if before.modal.is_some() || before.in_tx || before.undo == 0 {
            if did || after != *before {
                return Err(format!(
                    "undo must return false and change nothing when the stack is empty or a gesture or transaction is open, got {did}\n{}",
                    diverge(before, &after)
                ));
            }
            return Ok(());
        }
        if !did
            || after.undo != before.undo - 1
            || after.redo != before.redo + 1
            || after.next_epoch != before.next_epoch
            || after.saved != before.saved
            || after.modal.is_some()
            || after.in_tx
        {
            return Err(format!(
                "undo must move one step from the undo stack onto the redo stack without moving next_epoch\n{}",
                diverge(before, &after)
            ));
        }
        Ok(())
    }

    fn redo(&mut self, before: &Canvas) -> Result<(), String> {
        let did = self.session.redo();
        let after = self.canvas();
        if before.modal.is_some() || before.in_tx || before.redo == 0 {
            if did || after != *before {
                return Err(format!(
                    "redo must return false and change nothing when the stack is empty or a gesture or transaction is open, got {did}\n{}",
                    diverge(before, &after)
                ));
            }
            return Ok(());
        }
        if !did
            || after.redo != before.redo - 1
            || after.undo != before.undo + 1
            || after.next_epoch != before.next_epoch
            || after.saved != before.saved
            || after.modal.is_some()
            || after.in_tx
        {
            return Err(format!(
                "redo must move one step from the redo stack onto the undo stack without moving next_epoch\n{}",
                diverge(before, &after)
            ));
        }
        Ok(())
    }

    fn begin(&mut self, before: &Canvas) -> Result<(), String> {
        let opened = self.session.begin_transaction(None);
        let after = self.canvas();
        if before.modal.is_some() || before.in_tx {
            if opened || after != *before {
                return Err(format!(
                    "begin_transaction must refuse while a gesture or transaction is open\n{}",
                    diverge(before, &after)
                ));
            }
            return Ok(());
        }
        if !opened || !after.in_tx || after.modal.is_some() {
            return Err(format!(
                "begin_transaction must open a transaction and leave the gesture closed, got {opened}"
            ));
        }
        if after.undo != before.undo
            || after.redo != before.redo
            || after.epoch != before.epoch
            || after.next_epoch != before.next_epoch
            || after.saved != before.saved
            || after.objects != before.objects
        {
            return Err(format!(
                "begin_transaction must not edit the canvas or the history stacks\n{}",
                diverge(before, &after)
            ));
        }
        self.anchor = Some(Anchor {
            epoch: after.epoch,
            undo: after.undo,
            redo: after.redo,
            objects: after.objects.clone(),
        });
        Ok(())
    }

    fn commit_tx(&mut self, before: &Canvas) -> Result<(), String> {
        let committed = self.session.commit_transaction();
        let after = self.canvas();
        if !before.in_tx {
            if committed || after != *before {
                return Err(format!(
                    "commit_transaction with nothing open must return false and change nothing\n{}",
                    diverge(before, &after)
                ));
            }
            return Ok(());
        }
        let Some(anchor) = self.anchor.take() else {
            return Err("a transaction is open without a begin snapshot".into());
        };
        if !committed || after.in_tx || after.modal != before.modal {
            return Err(format!(
                "commit_transaction must close the transaction and leave the gesture as it was\n{}",
                diverge(before, &after)
            ));
        }
        if after.next_epoch != before.next_epoch || after.saved != before.saved {
            return Err(format!(
                "commit_transaction must not move next_epoch or the saved epoch\n{}",
                diverge(before, &after)
            ));
        }
        let empty = before.epoch == anchor.epoch;
        if empty {
            // No recorded delta. An open gesture's live pose is not part of the
            // transaction, so the commit leaves that pose in place.
            if after.undo != before.undo
                || after.redo != before.redo
                || after.epoch != anchor.epoch
                || after.objects != before.objects
            {
                return Err(format!(
                    "an empty transaction commit must not push history or change the canvas\n{}",
                    diverge(before, &after)
                ));
            }
        } else if after.undo != before.undo + 1
            || after.redo != 0
            || after.epoch != before.epoch
            || after.objects != before.objects
        {
            return Err(format!(
                "a non-empty transaction commit must append one undo step, clear redo, and keep the edited canvas\n{}",
                diverge(before, &after)
            ));
        }
        Ok(())
    }

    fn abort_tx(&mut self, before: &Canvas) -> Result<(), String> {
        let aborted = self.session.abort_transaction();
        let after = self.canvas();
        if !before.in_tx {
            if aborted || after != *before {
                return Err(format!(
                    "abort_transaction with nothing open must return false and change nothing\n{}",
                    diverge(before, &after)
                ));
            }
            return Ok(());
        }
        let Some(anchor) = self.anchor.take() else {
            return Err("a transaction is open without a begin snapshot".into());
        };
        if !aborted || after.in_tx || after.modal != before.modal {
            return Err(format!(
                "abort_transaction must close the transaction and leave the gesture as it was\n{}",
                diverge(before, &after)
            ));
        }
        if after.undo != anchor.undo
            || after.redo != anchor.redo
            || after.epoch != anchor.epoch
            || after.next_epoch != before.next_epoch
            || after.saved != before.saved
        {
            return Err(format!(
                "abort_transaction must restore the pre-transaction epoch and leave both history stacks untouched\n{}",
                diverge(before, &after)
            ));
        }
        let restored = if before.modal.is_some() {
            same_aside_from_live_drag(&after.objects, &anchor.objects)
        } else {
            after.objects == anchor.objects
        };
        if !restored {
            return Err(format!(
                "abort_transaction must roll back objects recorded in the transaction\nbefore begin {}\nafter abort {}",
                fmt_objects(&anchor.objects),
                fmt_objects(&after.objects)
            ));
        }
        Ok(())
    }

    fn arm(&mut self, before: &Canvas) -> Result<(), String> {
        let selection_empty = self.session.selection().is_empty();
        let result = self.session.invoke_translate(Vec2::new(400.0, 300.0));
        let after = self.canvas();
        if before.modal.is_some() {
            if result != OpResult::Rejected(OpReject::ModalBusy) || after != *before {
                return Err(format!(
                    "invoke_translate during a gesture must be rejected with ModalBusy and change nothing, got {result:?}\n{}",
                    diverge(before, &after)
                ));
            }
            return Ok(());
        }
        if selection_empty {
            if result != OpResult::Rejected(OpReject::PollFailed) || after != *before {
                return Err(format!(
                    "invoke_translate with an empty selection must be rejected with PollFailed and change nothing, got {result:?}\n{}",
                    diverge(before, &after)
                ));
            }
            return Ok(());
        }
        if result != OpResult::Done(()) || after.modal != Some(ModalKind::Translate) {
            return Err(format!(
                "invoke_translate on a selection must open a translate gesture, got {result:?}"
            ));
        }
        if after.undo != before.undo
            || after.redo != before.redo
            || after.epoch != before.epoch
            || after.next_epoch != before.next_epoch
            || after.saved != before.saved
            || after.in_tx != before.in_tx
            || after.objects != before.objects
        {
            return Err(format!(
                "invoke_translate must not record history or move objects\n{}",
                diverge(before, &after)
            ));
        }
        self.arm = Some(before.objects.clone());
        self.cursor_x = 400.0;
        Ok(())
    }

    fn nudge(&mut self, before: &Canvas) -> Result<(), String> {
        if before.modal != Some(ModalKind::Translate) {
            let result = self.session.modal_update(Vec2::new(430.0, 300.0));
            let after = self.canvas();
            if result.is_done() || after != *before {
                return Err(format!(
                    "modal_update with no translate gesture must be rejected and change nothing, got {result:?}\n{}",
                    diverge(before, &after)
                ));
            }
            return Ok(());
        }
        self.cursor_x += 30.0;
        let result = self.session.modal_update(Vec2::new(self.cursor_x, 300.0));
        let after = self.canvas();
        if result != OpResult::Done(()) {
            return Err(format!("modal_update during translate was {result:?}"));
        }
        if after.undo != before.undo
            || after.redo != before.redo
            || after.epoch != before.epoch
            || after.next_epoch != before.next_epoch
            || after.saved != before.saved
            || after.in_tx != before.in_tx
            || after.modal != before.modal
            || ids(&after.objects) != ids(&before.objects)
        {
            return Err(format!(
                "a nudge must not record history or add or remove objects\n{}",
                diverge(before, &after)
            ));
        }
        let live = self
            .arm
            .as_ref()
            .is_some_and(|arm| ids(&before.objects) == ids(arm));
        if live && after.objects == before.objects {
            return Err("a nudge must move the objects captured when the gesture started".into());
        }
        Ok(())
    }

    fn seal(&mut self, before: &Canvas) -> Result<(), String> {
        if before.modal.is_none() {
            let result = self.session.modal_confirm();
            let after = self.canvas();
            if result.is_done() || after != *before {
                return Err(format!(
                    "modal_confirm with no gesture must be rejected and change nothing, got {result:?}\n{}",
                    diverge(before, &after)
                ));
            }
            return Ok(());
        }
        let Some(arm) = self.arm.take() else {
            return Err("a translate gesture is open without an arm snapshot".into());
        };
        let dirty = gesture_dirty(&before.objects, &arm);
        let result = self.session.modal_confirm();
        let after = self.canvas();
        if result != OpResult::Done(()) || after.modal.is_some() || after.objects != before.objects
        {
            return Err(format!(
                "modal_confirm must close the gesture and keep the live pose, got {result:?}\n{}",
                diverge(before, &after)
            ));
        }
        if after.saved != before.saved {
            return Err("modal_confirm changed the saved epoch".into());
        }
        if !dirty {
            if after.undo != before.undo
                || after.redo != before.redo
                || after.epoch != before.epoch
                || after.next_epoch != before.next_epoch
                || after.in_tx != before.in_tx
            {
                return Err(format!(
                    "confirming a gesture that did not move must not record history\n{}",
                    diverge(before, &after)
                ));
            }
            return Ok(());
        }
        if after.next_epoch != before.next_epoch + 1 || after.epoch != after.next_epoch {
            return Err(format!(
                "confirming a move must set epoch to the new next_epoch\n{}",
                diverge(before, &after)
            ));
        }
        if before.in_tx {
            if after.undo != before.undo || after.redo != before.redo || !after.in_tx {
                return Err(format!(
                    "confirming a move inside a transaction must leave both history stacks untouched\n{}",
                    diverge(before, &after)
                ));
            }
        } else if after.undo != before.undo + 1 || after.redo != 0 || after.in_tx {
            return Err(format!(
                "confirming a move must append one undo step and clear redo\n{}",
                diverge(before, &after)
            ));
        }
        Ok(())
    }

    fn cancel(&mut self, before: &Canvas) -> Result<(), String> {
        if before.modal.is_none() {
            let result = self.session.modal_cancel();
            let after = self.canvas();
            if result.is_done() || after != *before {
                return Err(format!(
                    "modal_cancel with no gesture must be rejected and change nothing, got {result:?}\n{}",
                    diverge(before, &after)
                ));
            }
            return Ok(());
        }
        let Some(arm) = self.arm.take() else {
            return Err("a translate gesture is open without an arm snapshot".into());
        };
        let result = self.session.modal_cancel();
        let after = self.canvas();
        if result != OpResult::Done(())
            || after.modal.is_some()
            || after.undo != before.undo
            || after.redo != before.redo
            || after.epoch != before.epoch
            || after.next_epoch != before.next_epoch
            || after.saved != before.saved
            || after.in_tx != before.in_tx
            || ids(&after.objects) != ids(&before.objects)
        {
            return Err(format!(
                "modal_cancel must close the gesture, record nothing, and not add or remove objects, got {result:?}\n{}",
                diverge(before, &after)
            ));
        }
        if !restored_to_arm(&after.objects, &arm) {
            return Err(format!(
                "modal_cancel must put surviving objects back to the pose captured at invoke\narm {}\nafter {}",
                fmt_objects(&arm),
                fmt_objects(&after.objects)
            ));
        }
        Ok(())
    }

    fn save(&mut self, before: &Canvas) -> Result<(), String> {
        self.session.mark_saved();
        let after = self.canvas();
        if after.saved != before.epoch
            || after.epoch != before.epoch
            || after.next_epoch != before.next_epoch
            || after.undo != before.undo
            || after.redo != before.redo
            || after.in_tx != before.in_tx
            || after.modal != before.modal
            || after.objects != before.objects
        {
            return Err(format!(
                "mark_saved must record the current epoch and change nothing else\n{}",
                diverge(before, &after)
            ));
        }
        Ok(())
    }

    fn round_trip(&mut self) -> Result<(), String> {
        let before = self.canvas();
        let mut undone = 0usize;
        while self.session.undo() {
            undone += 1;
            if undone > before.undo + 1 {
                return Err("undo kept succeeding past the undo stack".into());
            }
        }
        if undone != before.undo {
            return Err(format!(
                "undo returned false after {undone} steps while {} undo steps were still unwalked",
                before.undo
            ));
        }
        for _ in 0..undone {
            if !self.session.redo() {
                return Err("redo returned false before the undone steps were replayed".into());
            }
        }
        let after = self.canvas();
        if after != before {
            return Err(format!(
                "undoing every step and redoing them did not restore the session\n{}",
                diverge(&before, &after)
            ));
        }
        self.derived()
    }

    fn derived(&self) -> Result<(), String> {
        let session = &self.session;
        if session.history().can_undo() != (session.history().len() > 0) {
            return Err("can_undo does not match the undo stack".into());
        }
        if session.history().can_redo() != (session.history().redo_len() > 0) {
            return Err("can_redo does not match the redo stack".into());
        }
        if session.is_dirty() != (session.epoch() != session.saved_epoch) {
            return Err(format!(
                "is_dirty is {} while epoch is {} and saved epoch is {}",
                session.is_dirty(),
                session.epoch(),
                session.saved_epoch
            ));
        }
        if session.in_transaction() != session.transaction.is_some() {
            return Err("in_transaction does not match the open transaction".into());
        }
        if session.active_modal().is_some() != session.modal.is_some() {
            return Err("active_modal does not match the open gesture".into());
        }
        if session.next_epoch < session.epoch() {
            return Err(format!(
                "next_epoch {} is behind epoch {}",
                session.next_epoch,
                session.epoch()
            ));
        }
        Ok(())
    }

    fn canvas(&self) -> Canvas {
        Canvas {
            undo: self.session.history().len(),
            redo: self.session.history().redo_len(),
            epoch: self.session.epoch(),
            next_epoch: self.session.next_epoch,
            saved: self.session.saved_epoch,
            in_tx: self.session.in_transaction(),
            modal: self.session.active_modal(),
            objects: poses(&self.session),
        }
    }
}

fn poses(session: &Session) -> Vec<Pose> {
    let mut objects: Vec<Pose> = session
        .document()
        .iter_objects()
        .map(|(id, object)| Pose {
            id,
            transform: object.transform(),
        })
        .collect();
    objects.sort_by_key(|pose| (pose.id.index(), pose.id.generation()));
    objects
}

fn ids(objects: &[Pose]) -> Vec<(u32, u32)> {
    objects
        .iter()
        .map(|pose| (pose.id.index(), pose.id.generation()))
        .collect()
}

fn gesture_dirty(current: &[Pose], arm: &[Pose]) -> bool {
    current.iter().any(|pose| {
        arm.iter()
            .any(|baseline| baseline.id == pose.id && baseline.transform != pose.transform)
    })
}

fn same_aside_from_live_drag(after: &[Pose], anchor: &[Pose]) -> bool {
    if after.len() != anchor.len() {
        return false;
    }
    after.iter().zip(anchor).all(|(got, expected)| {
        got.id == expected.id
            && got.transform.rotation == expected.transform.rotation
            && got.transform.scale == expected.transform.scale
    })
}

fn restored_to_arm(after: &[Pose], arm: &[Pose]) -> bool {
    after.iter().all(|pose| {
        arm.iter()
            .find(|baseline| baseline.id == pose.id)
            .is_none_or(|baseline| baseline.transform == pose.transform)
    })
}

fn fmt_objects(objects: &[Pose]) -> String {
    if objects.is_empty() {
        return "(empty canvas)".into();
    }
    objects
        .iter()
        .map(|pose| {
            format!(
                "{}:{} at ({}, {})",
                pose.id.index(),
                pose.id.generation(),
                pose.transform.translation.x,
                pose.transform.translation.y
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn diverge(before: &Canvas, after: &Canvas) -> String {
    format!("before {}\nafter {}", brief(before), brief(after))
}

fn brief(canvas: &Canvas) -> String {
    format!(
        "undo {} redo {} epoch {} next {} saved {} tx {} modal {:?} objects [{}]",
        canvas.undo,
        canvas.redo,
        canvas.epoch,
        canvas.next_epoch,
        canvas.saved,
        canvas.in_tx,
        canvas.modal,
        fmt_objects(&canvas.objects)
    )
}
