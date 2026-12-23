//! Captured fields of one object (ROADMAP 2.5).
//!
//! A history step stores these records only for objects it changed.

use std::collections::BTreeMap;

use crate::math::Transform2D;
use crate::{ObjectId, PayloadId};

use super::payload::Payload;

/// Enough state to restore one object without cloning the document.
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectState {
    pub name: String,
    pub parent: Option<ObjectId>,
    pub transform: Transform2D,
    pub z_index: i32,
    pub generation: u64,
    pub payload_id: PayloadId,
    pub payload: Payload,
    /// Stable identity restored with the object so frame sync keys survive undo.
    pub key: String,
    pub meta: BTreeMap<String, serde_json::Value>,
    /// Original imported filename restored with the object.
    pub original_name: String,
}
