//! JSON-serializable command API for CLI, Python scripting, and future Command Palette.
//!
//! Commands target objects by their persistent [`crate::Object::key`] rather than
//! ephemeral arena [`crate::ObjectId`]s so scripts stay valid across save/load.

use serde::{Deserialize, Serialize};

use crate::ObjectId;
use crate::data::{CustomNodeData, NodeParams, NodePayload, SocketKey, Text, VectorPath};
use crate::math::{Transform2D, Vec2};
use crate::ops::{
    AddObject, ConnectSockets, DeleteObjectIds, DisconnectSockets, NewObject, OpResult,
    RenameObject, SetDocumentMeta, SetObjectMeta,
};
use crate::session::Session;

/// Serializable high-level edit command executable against a [`Session`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    AddRect {
        name: String,
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        width: f32,
        height: f32,
        #[serde(default)]
        corner_radius: f32,
        #[serde(default)]
        parent_key: Option<String>,
    },
    AddText {
        name: String,
        text: String,
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        #[serde(default = "default_text_width")]
        width: f32,
        #[serde(default = "default_font_size")]
        font_size: f32,
        #[serde(default)]
        parent_key: Option<String>,
    },
    AddCustomNode {
        name: String,
        custom: CustomNodeData,
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        #[serde(default)]
        parent_key: Option<String>,
    },
    DeleteByKeys {
        keys: Vec<String>,
    },
    MoveByKey {
        key: String,
        x: f32,
        y: f32,
    },
    RenameByKey {
        key: String,
        name: String,
    },
    SetObjectMeta {
        key: String,
        meta_key: String,
        #[serde(default)]
        value: Option<serde_json::Value>,
    },
    SetDocumentMeta {
        meta_key: String,
        #[serde(default)]
        value: Option<serde_json::Value>,
    },
    ConnectByKeys {
        from_key: String,
        from_socket: String,
        to_key: String,
        to_socket: String,
    },
    DisconnectByKeys {
        to_key: String,
        to_socket: String,
    },
    SelectByKeys {
        keys: Vec<String>,
    },
    Undo,
    Redo,
    BeginTransaction {
        #[serde(default)]
        label: Option<String>,
    },
    CommitTransaction,
    AbortTransaction,
}

fn default_text_width() -> f32 {
    240.0
}

fn default_font_size() -> f32 {
    16.0
}

/// Serializable result returned by [`Session::dispatch_command`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CommandResult {
    ObjectCreated { key: String },
    Affected { count: usize },
    Changed { changed: bool },
    Ok,
}

fn resolve_parent(session: &Session, parent_key: Option<&str>) -> Result<Option<ObjectId>, String> {
    match parent_key {
        Some(pk) => session
            .document()
            .object_by_key(pk)
            .ok_or_else(|| format!("missing parent key `{pk}`"))
            .map(Some),
        None => Ok(None),
    }
}

fn require_object(session: &Session, key: &str) -> Result<ObjectId, String> {
    session
        .document()
        .object_by_key(key)
        .ok_or_else(|| format!("missing object key `{key}`"))
}

impl Session {
    /// Executes one serializable [`Command`] against this session.
    pub fn dispatch_command(&mut self, command: Command) -> Result<CommandResult, String> {
        match command {
            Command::AddRect {
                name,
                x,
                y,
                width,
                height,
                corner_radius,
                parent_key,
            } => {
                if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
                    return Err("rectangle width and height must be positive".to_string());
                }
                let parent = resolve_parent(self, parent_key.as_deref())?;
                let id = match self.exec(AddObject {
                    name,
                    object: NewObject::Path(VectorPath::rectangle(width, height, corner_radius)),
                    transform: Transform2D {
                        translation: Vec2::new(x, y),
                        ..Transform2D::IDENTITY
                    },
                    parent,
                }) {
                    OpResult::Done(id) => id,
                    OpResult::Rejected(r) => return Err(format!("add_rect rejected: {r:?}")),
                };
                let key = self
                    .document()
                    .object(id)
                    .map(|o| o.key().to_string())
                    .unwrap_or_default();
                Ok(CommandResult::ObjectCreated { key })
            }
            Command::AddText {
                name,
                text,
                x,
                y,
                width,
                font_size,
                parent_key,
            } => {
                let parent = resolve_parent(self, parent_key.as_deref())?;
                let mut payload = Text::new(text);
                payload.width = width.max(24.0);
                payload.font_size = font_size.clamp(6.0, 512.0);
                let id = match self.exec(AddObject {
                    name,
                    object: NewObject::Text(payload),
                    transform: Transform2D {
                        translation: Vec2::new(x, y),
                        ..Transform2D::IDENTITY
                    },
                    parent,
                }) {
                    OpResult::Done(id) => id,
                    OpResult::Rejected(r) => return Err(format!("add_text rejected: {r:?}")),
                };
                let key = self
                    .document()
                    .object(id)
                    .map(|o| o.key().to_string())
                    .unwrap_or_default();
                Ok(CommandResult::ObjectCreated { key })
            }
            Command::AddCustomNode {
                name,
                custom,
                x,
                y,
                parent_key,
            } => {
                let parent = resolve_parent(self, parent_key.as_deref())?;
                let id = match self.exec(AddObject {
                    name,
                    object: NewObject::Node(NodePayload::from_params(
                        NodeParams::Custom(custom),
                        false,
                    )),
                    transform: Transform2D {
                        translation: Vec2::new(x, y),
                        ..Transform2D::IDENTITY
                    },
                    parent,
                }) {
                    OpResult::Done(id) => id,
                    OpResult::Rejected(r) => {
                        return Err(format!("add_custom_node rejected: {r:?}"));
                    }
                };
                let key = self
                    .document()
                    .object(id)
                    .map(|o| o.key().to_string())
                    .unwrap_or_default();
                Ok(CommandResult::ObjectCreated { key })
            }
            Command::DeleteByKeys { keys } => {
                let mut ids = Vec::with_capacity(keys.len());
                for key in &keys {
                    ids.push(require_object(self, key)?);
                }
                let count = match self.exec(DeleteObjectIds { ids }) {
                    OpResult::Done(count) => count,
                    OpResult::Rejected(r) => return Err(format!("delete rejected: {r:?}")),
                };
                Ok(CommandResult::Affected { count })
            }
            Command::MoveByKey { key, x, y } => {
                let id = require_object(self, &key)?;
                let Some(mut transform) = self.document().object(id).map(|o| o.transform()) else {
                    return Err(format!("missing object key `{key}`"));
                };
                transform.translation = Vec2::new(x, y);
                let count = match self.exec(crate::ApplyTransforms {
                    updates: vec![(id, transform)],
                    coalesce: false,
                }) {
                    OpResult::Done(count) => count,
                    OpResult::Rejected(r) => return Err(format!("move rejected: {r:?}")),
                };
                Ok(CommandResult::Affected { count })
            }
            Command::RenameByKey { key, name } => {
                let id = require_object(self, &key)?;
                match self.exec(RenameObject { id, name }) {
                    OpResult::Done(changed) => Ok(CommandResult::Changed { changed }),
                    OpResult::Rejected(r) => Err(format!("rename rejected: {r:?}")),
                }
            }
            Command::SetObjectMeta {
                key,
                meta_key,
                value,
            } => {
                let id = require_object(self, &key)?;
                match self.exec(SetObjectMeta {
                    id,
                    key: meta_key,
                    value,
                }) {
                    OpResult::Done(()) => Ok(CommandResult::Ok),
                    OpResult::Rejected(r) => Err(format!("set_object_meta rejected: {r:?}")),
                }
            }
            Command::SetDocumentMeta { meta_key, value } => {
                match self.exec(SetDocumentMeta {
                    key: meta_key,
                    value,
                }) {
                    OpResult::Done(()) => Ok(CommandResult::Ok),
                    OpResult::Rejected(r) => Err(format!("set_document_meta rejected: {r:?}")),
                }
            }
            Command::ConnectByKeys {
                from_key,
                from_socket,
                to_key,
                to_socket,
            } => {
                let from_object = require_object(self, &from_key)?;
                let to_object = require_object(self, &to_key)?;
                let from_socket = SocketKey::intern(&from_socket)
                    .ok_or_else(|| format!("invalid socket `{from_socket}`"))?;
                let to_socket = SocketKey::intern(&to_socket)
                    .ok_or_else(|| format!("invalid socket `{to_socket}`"))?;
                match self.exec(ConnectSockets {
                    from_object,
                    from_socket,
                    to_object,
                    to_socket,
                }) {
                    OpResult::Done(_) => Ok(CommandResult::Ok),
                    OpResult::Rejected(r) => Err(format!("connect rejected: {r:?}")),
                }
            }
            Command::DisconnectByKeys { to_key, to_socket } => {
                let to_object = require_object(self, &to_key)?;
                let to_socket = SocketKey::intern(&to_socket)
                    .ok_or_else(|| format!("invalid socket `{to_socket}`"))?;
                let Some((connection, _)) =
                    self.document().connection_to_input(to_object, to_socket)
                else {
                    return Ok(CommandResult::Changed { changed: false });
                };
                match self.exec(DisconnectSockets { connection }) {
                    OpResult::Done(()) => Ok(CommandResult::Changed { changed: true }),
                    OpResult::Rejected(r) => Err(format!("disconnect rejected: {r:?}")),
                }
            }
            Command::SelectByKeys { keys } => {
                let mut ids = Vec::with_capacity(keys.len());
                for key in &keys {
                    ids.push(require_object(self, key)?);
                }
                let count = ids.len();
                self.select_set(ids);
                Ok(CommandResult::Affected { count })
            }
            Command::Undo => Ok(CommandResult::Changed {
                changed: self.undo(),
            }),
            Command::Redo => Ok(CommandResult::Changed {
                changed: self.redo(),
            }),
            Command::BeginTransaction { label } => Ok(CommandResult::Changed {
                changed: self.begin_transaction(label),
            }),
            Command::CommitTransaction => Ok(CommandResult::Changed {
                changed: self.commit_transaction(),
            }),
            Command::AbortTransaction => Ok(CommandResult::Changed {
                changed: self.abort_transaction(),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::SessionEvent;
    use crate::ops::CommittedEdit;

    #[test]
    fn json_commands_transactions_and_events_round_trip() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        session.set_event_recording(true);

        let batch: Vec<Command> = serde_json::from_str(
            r#"[
                { "cmd": "begin_transaction", "label": "script" },
                { "cmd": "add_rect", "name": "BoxA", "x": 10.0, "y": 20.0, "width": 100.0, "height": 60.0 },
                { "cmd": "add_text", "name": "LabelA", "text": "Hello", "x": 15.0, "y": 25.0 },
                { "cmd": "set_document_meta", "meta_key": "plugin.script", "value": { "runs": 1 } },
                { "cmd": "commit_transaction" }
            ]"#,
        )
        .unwrap();

        let mut keys = Vec::new();
        for cmd in batch {
            if let CommandResult::ObjectCreated { key } = session.dispatch_command(cmd).unwrap() {
                keys.push(key);
            }
        }
        assert_eq!(keys.len(), 2);
        assert_eq!(session.document().object_count(), 2);
        assert!(session.document().object_by_key(&keys[0]).is_some());
        assert_eq!(session.history().len(), 1);
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::Transaction)
        );

        // One undo rolls back the entire transaction including document meta and key_index.
        assert!(session.undo());
        assert_eq!(session.document().object_count(), 0);
        assert!(session.document().object_by_key(&keys[0]).is_none());
        assert!(session.document().meta_get("plugin.script").is_none());

        assert!(session.redo());
        assert_eq!(session.document().object_count(), 2);
        assert!(session.document().object_by_key(&keys[0]).is_some());
        assert_eq!(
            session.document().meta_get("plugin.script"),
            Some(&serde_json::json!({ "runs": 1 }))
        );

        // Abort rolls back uncommitted edits cleanly.
        assert!(session.begin_transaction(Some("aborted".to_string())));
        session
            .dispatch_command(Command::RenameByKey {
                key: keys[0].clone(),
                name: "ShouldRevert".to_string(),
            })
            .unwrap();
        session
            .dispatch_command(Command::SetObjectMeta {
                key: keys[0].clone(),
                meta_key: "plugin.tag".to_string(),
                value: Some(serde_json::json!("temp")),
            })
            .unwrap();
        assert!(session.abort_transaction());
        let box_id = session.document().object_by_key(&keys[0]).unwrap();
        assert_eq!(session.document().object(box_id).unwrap().name(), "BoxA");
        assert!(
            session
                .document()
                .object(box_id)
                .unwrap()
                .meta_get("plugin.tag")
                .is_none()
        );

        let events = session.drain_events();
        assert!(events.iter().any(|e| matches!(
            e,
            SessionEvent::Committed {
                kind: CommittedEdit::Transaction,
                ..
            }
        )));
        assert!(events.iter().any(|e| matches!(
            e,
            SessionEvent::Undone {
                kind: CommittedEdit::Transaction,
                ..
            }
        )));
        assert!(events.iter().any(|e| matches!(
            e,
            SessionEvent::Redone {
                kind: CommittedEdit::Transaction,
                ..
            }
        )));
    }
}
