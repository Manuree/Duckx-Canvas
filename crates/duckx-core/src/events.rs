//! Opt-in session event log for CLI automation, plugin subscribers, and tests.
//!
//! Disabled by default so desktop editing incurs zero allocation overhead.

use serde::{Deserialize, Serialize};

use crate::ObjectId;
use crate::data::Document;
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

/// JSON-serializable [`SessionEvent`] payload mapping ephemeral [`ObjectId`]s to persistent keys.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionEventDto {
    /// `"committed"`, `"undone"`, `"redone"`, `"selection_changed"`, or `"document_replaced"`.
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epoch: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub affected_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selected_keys: Vec<String>,
}

impl SessionEvent {
    /// Converts this event into a persistent-key JSON DTO safe to send to plugins/CLI.
    pub fn to_dto(&self, doc: &Document) -> SessionEventDto {
        let map_keys = |ids: &[ObjectId]| -> Vec<String> {
            ids.iter()
                .filter_map(|id| doc.object(*id).map(|obj| obj.key().to_string()))
                .collect()
        };
        match self {
            Self::Committed {
                kind,
                epoch,
                affected_ids,
            } => SessionEventDto {
                kind: "committed".to_string(),
                edit_kind: Some(format!("{kind:?}")),
                epoch: Some(*epoch),
                affected_keys: map_keys(affected_ids),
                selected_keys: Vec::new(),
            },
            Self::Undone {
                kind,
                epoch,
                affected_ids,
            } => SessionEventDto {
                kind: "undone".to_string(),
                edit_kind: Some(format!("{kind:?}")),
                epoch: Some(*epoch),
                affected_keys: map_keys(affected_ids),
                selected_keys: Vec::new(),
            },
            Self::Redone {
                kind,
                epoch,
                affected_ids,
            } => SessionEventDto {
                kind: "redone".to_string(),
                edit_kind: Some(format!("{kind:?}")),
                epoch: Some(*epoch),
                affected_keys: map_keys(affected_ids),
                selected_keys: Vec::new(),
            },
            Self::SelectionChanged { selected } => SessionEventDto {
                kind: "selection_changed".to_string(),
                edit_kind: None,
                epoch: None,
                affected_keys: Vec::new(),
                selected_keys: map_keys(selected),
            },
            Self::DocumentReplaced { epoch } => SessionEventDto {
                kind: "document_replaced".to_string(),
                edit_kind: None,
                epoch: Some(*epoch),
                affected_keys: Vec::new(),
                selected_keys: Vec::new(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Transform2D, data::Text};

    #[test]
    fn session_event_to_dto_maps_persistent_keys() {
        let mut doc = Document::new();
        let id = doc
            .add_text("T", Text::new("Hi"), Transform2D::IDENTITY, None)
            .unwrap();
        let key = doc.object(id).unwrap().key().to_string();
        let ev = SessionEvent::SelectionChanged { selected: vec![id] };
        let dto = ev.to_dto(&doc);
        assert_eq!(dto.kind, "selection_changed");
        assert_eq!(dto.selected_keys, vec![key]);
        let json = serde_json::to_value(&dto).unwrap();
        assert_eq!(json["kind"], "selection_changed");
    }
}
