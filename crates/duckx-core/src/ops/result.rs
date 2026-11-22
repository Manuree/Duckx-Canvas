//! Operator results (ROADMAP 2.4).

use crate::data::DocumentError;

/// Outcome of a one-shot operator or a modal step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpResult<T> {
    Done(T),
    Rejected(OpReject),
}

impl<T> OpResult<T> {
    pub fn is_done(&self) -> bool {
        matches!(self, OpResult::Done(_))
    }
}

/// Why an operator did not run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpReject {
    /// `poll` returned false.
    PollFailed,
    /// A modal gesture is already active.
    ModalBusy,
    /// The document refused the edit.
    Document(DocumentError),
}
