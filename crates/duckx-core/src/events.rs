//! Opt-in session event log for CLI automation, plugin subscribers, and tests.
//!
//! Disabled by default so desktop editing incurs zero allocation overhead.

use crate::ObjectId;
use crate::ops::CommittedEdit;

/// State transition emitted by [`crate::Session`] when event recording is enabled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionEvent {
    Committed {
        kind: CommittedEdit,
        epoch: u64,
        affected_ids: Vec<ObjectId>,
    },
    Undone {
        kind: CommittedEdit,
        epoch: u64,
        affected_ids: Vec<ObjectId>,
    },
    Redone {
        kind: CommittedEdit,
        epoch: u64,
        affected_ids: Vec<ObjectId>,
    },
    SelectionChanged {
        selected: Vec<ObjectId>,
    },
    DocumentReplaced {
        epoch: u64,
    },
}
