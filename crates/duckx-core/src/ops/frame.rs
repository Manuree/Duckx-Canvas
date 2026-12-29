//! Explicit frame membership. Overlap never parents an object by itself.
//!
//! Frame sync (Append / Update From / Update To) captures a frame subtree as a
//! [`FrameSnapshot`] and replays it into another document, matching members by
//! their stable [`Object::key`](crate::data::Object::key) instead of by name.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::AssetId;
use crate::ObjectId;
use crate::context::Context;
use crate::data::{
    Document, DocumentError, FlowEnd, Frame, FrameSource, Payload, SocketKey, enclosing_frame,
    flow_can_belong_to_container, frame_members, is_frame,
};
use crate::math::{Transform2D, Vec2};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

/// How a frame merge resolves members the target already has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameSyncMode {
    /// Adopt incoming members, drop ones the source no longer has, and refresh
    /// the frame's own style and size.
    UpdateAll,
    /// Keep every existing member untouched and only append incoming ones.
    NewObjects,
}

/// One child of a captured frame, addressed by its stable key.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameMember {
    pub key: String,
    pub name: String,
    /// World transform at capture time.
    pub transform: Transform2D,
    pub payload: Payload,
}

/// A wire between two captured members, addressed by member keys.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameWire {
    pub from_key: String,
    pub from_socket: SocketKey,
    pub to_key: String,
    pub to_socket: SocketKey,
}

/// A frame plus its members, with everything needed to replay it elsewhere.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameSnapshot {
    /// Key of the frame object inside the package it was captured from.
    pub frame_key: String,
    pub frame_name: String,
    pub frame: Frame,
    /// World transform of the frame at capture time.
    pub frame_transform: Transform2D,
    /// Direct children in back-to-front order.
    pub members: Vec<FrameMember>,
    /// Wires whose endpoints are both members.
    pub wires: Vec<FrameWire>,
    /// Flow member key -> `(start_target_key, end_target_key)` for remapping on sync.
    pub flow_targets: std::collections::BTreeMap<String, (Option<String>, Option<String>)>,
    /// Deduplicated asset bytes referenced by the frame payload or a member.
    pub assets: Vec<(AssetId, Arc<[u8]>)>,
}

impl FrameSnapshot {
    /// Captures `frame_id` and its members. Returns `None` when `frame_id` is
    /// not a frame.
    pub fn capture(document: &Document, frame_id: ObjectId) -> Option<Self> {
        let object = document.object(frame_id)?;
        let frame = match document.object_payload(frame_id)? {
            Payload::Frame(frame) => frame,
            _ => return None,
        };
        let member_ids = frame_members(document, frame_id);
        let member_set: HashSet<ObjectId> = member_ids.iter().copied().collect();

        let mut assets = Vec::new();
        let mut seen_assets = HashSet::new();
        note_frame_assets(
            document,
            &Payload::Frame(frame.clone()),
            &mut seen_assets,
            &mut assets,
        );

        let mut members = Vec::with_capacity(member_ids.len());
        let mut key_of: HashMap<ObjectId, String> = HashMap::with_capacity(member_ids.len());
        let mut flow_targets = std::collections::BTreeMap::new();
        for id in member_ids {
            let member = document.object(id)?;
            let payload = document.object_payload(id)?;
            note_frame_assets(document, &payload, &mut seen_assets, &mut assets);
            let key = member.key().to_string();
            if let Payload::Flow(flow) = &payload {
                let target_key = |end: &FlowEnd| match end {
                    FlowEnd::Object { target, .. } => {
                        document.object(*target).map(|o| o.key().to_string())
                    }
                    FlowEnd::Canvas(_) => None,
                };
                flow_targets.insert(key.clone(), (target_key(&flow.start), target_key(&flow.end)));
            }
            key_of.insert(id, key.clone());
            members.push(FrameMember {
                key,
                name: member.name().to_string(),
                transform: member.transform(),
                payload,
            });
        }

        let mut wires = Vec::new();
        for (_, connection) in document.iter_connections() {
            if !member_set.contains(&connection.from_object)
                || !member_set.contains(&connection.to_object)
            {
                continue;
            }
            let (Some(from_key), Some(to_key)) = (
                key_of.get(&connection.from_object),
                key_of.get(&connection.to_object),
            ) else {
                continue;
            };
            wires.push(FrameWire {
                from_key: from_key.clone(),
                from_socket: connection.from_socket,
                to_key: to_key.clone(),
                to_socket: connection.to_socket,
            });
        }
        assets.sort_by_key(|(id, _)| id.as_bytes());

        Some(Self {
            frame_key: object.key().to_string(),
            frame_name: object.name().to_string(),
            frame,
            frame_transform: object.transform(),
            members,
            wires,
            flow_targets,
            assets,
        })
    }
}

fn note_frame_assets(
    document: &Document,
    payload: &Payload,
    seen: &mut HashSet<AssetId>,
    assets: &mut Vec<(AssetId, Arc<[u8]>)>,
) {
    payload.for_each_asset(&mut |asset_id| {
        if seen.insert(asset_id)
            && let Some(bytes) = document.asset_bytes(asset_id)
        {
            assets.push((asset_id, bytes));
        }
    });
}

/// Replays `snapshot` into the frame at `frame_id`, matching members by key.
///
/// Members are offset by the target frame's world translation so the subtree
/// lands where the frame already is. With `record`, every payload history must
/// keep is retained so the deltas are ready for [`Session::commit_held`];
/// without it the deltas can be discarded by a document that keeps no history.
pub(crate) fn merge_snapshot_into(
    document: &mut Document,
    frame_id: ObjectId,
    snapshot: &FrameSnapshot,
    mode: FrameSyncMode,
    source: Option<FrameSource>,
    record: bool,
) -> Vec<ObjectDelta> {
    let mut deltas = Vec::new();
    if !is_frame(document, frame_id) {
        return deltas;
    }
    for (_, bytes) in &snapshot.assets {
        document.stage_asset(bytes);
    }

    let frame_transform = document
        .object(frame_id)
        .map(|object| object.transform())
        .unwrap_or(Transform2D::IDENTITY);
    let shift = Vec2::new(
        frame_transform.translation.x - snapshot.frame_transform.translation.x,
        frame_transform.translation.y - snapshot.frame_transform.translation.y,
    );

    let existing = frame_members(document, frame_id);
    let existing_by_key: HashMap<String, ObjectId> = existing
        .iter()
        .filter_map(|id| Some((document.object(*id)?.key().to_string(), *id)))
        .collect();
    let incoming_keys: HashSet<&str> = snapshot
        .members
        .iter()
        .map(|member| member.key.as_str())
        .collect();

    // 1. Members the source no longer has are dropped (Update All only).
    if mode == FrameSyncMode::UpdateAll {
        let stale: Vec<ObjectId> = existing
            .iter()
            .copied()
            .filter(|id| {
                document
                    .object(*id)
                    .is_some_and(|object| !incoming_keys.contains(object.key()))
            })
            .collect();
        if !stale.is_empty() {
            let stale_set: HashSet<ObjectId> = stale.iter().copied().collect();
            for (connection_id, connection) in document.connections_touching(&stale_set) {
                deltas.push(ObjectDelta::Disconnect {
                    id: connection_id,
                    connection,
                });
            }
            for id in &stale {
                if let Some(state) = document.snapshot(*id) {
                    if record {
                        document.retain_payload(&state.payload);
                    }
                    deltas.push(ObjectDelta::Remove { id: *id, state });
                }
            }
            for id in &stale {
                document.remove_object(*id);
            }
        }
    }

    // 2. Refresh matched non-flow members first, then flows so flow targets can remap through `key_to_id`.
    let mut key_to_id: HashMap<String, ObjectId> = HashMap::with_capacity(snapshot.members.len());
    let (non_flow_members, flow_members): (Vec<&FrameMember>, Vec<&FrameMember>) = snapshot
        .members
        .iter()
        .partition(|m| !matches!(m.payload, Payload::Flow(_)));

    for member in non_flow_members {
        let mut transform = member.transform;
        transform.translation.x += shift.x;
        transform.translation.y += shift.y;
        match existing_by_key.get(&member.key).copied() {
            Some(existing_id) => {
                key_to_id.insert(member.key.clone(), existing_id);
                if mode != FrameSyncMode::UpdateAll {
                    continue;
                }
                let Some(state) = document.snapshot(existing_id) else {
                    continue;
                };
                if state.payload != member.payload {
                    let after = member.payload.clone();
                    if record {
                        document.retain_payload(&state.payload);
                        document.retain_payload(&after);
                    }
                    if document.replace_payload(existing_id, after.clone()) {
                        deltas.push(ObjectDelta::Payload {
                            id: existing_id,
                            before: state.payload.clone(),
                            after,
                        });
                    } else if record {
                        document.release_payload(&state.payload);
                        document.release_payload(&after);
                    }
                }
                if state.transform != transform {
                    document.set_transform(existing_id, transform);
                    deltas.push(ObjectDelta::Transform {
                        id: existing_id,
                        before: state.transform,
                        after: transform,
                    });
                }
            }
            None => {
                let id = match document.insert_cloned_with_payload_keyed(
                    member.name.clone(),
                    member.key.clone(),
                    member.payload.clone(),
                    transform,
                    Some(frame_id),
                ) {
                    Ok(id) => id,
                    Err(_) => continue,
                };
                if let Some(state) = document.snapshot(id) {
                    if record {
                        document.retain_payload(&state.payload);
                    }
                    deltas.push(ObjectDelta::Add { id, state });
                }
                key_to_id.insert(member.key.clone(), id);
            }
        }
    }

    for member in flow_members {
        let mut transform = member.transform;
        transform.translation.x += shift.x;
        transform.translation.y += shift.y;
        let remapped_payload = match &member.payload {
            Payload::Flow(flow) => {
                let mut next = flow.clone();
                let (start_key, end_key) = snapshot
                    .flow_targets
                    .get(&member.key)
                    .map(|(s, e)| (s.as_deref(), e.as_deref()))
                    .unwrap_or((None, None));
                next.start = remap_synced_flow_end(&next.start, start_key, shift, &key_to_id);
                next.end = remap_synced_flow_end(&next.end, end_key, shift, &key_to_id);
                Payload::Flow(next)
            }
            other => other.clone(),
        };
        match existing_by_key.get(&member.key).copied() {
            Some(existing_id) => {
                key_to_id.insert(member.key.clone(), existing_id);
                if mode != FrameSyncMode::UpdateAll {
                    continue;
                }
                let Some(state) = document.snapshot(existing_id) else {
                    continue;
                };
                if state.payload != remapped_payload {
                    if record {
                        document.retain_payload(&state.payload);
                        document.retain_payload(&remapped_payload);
                    }
                    if document.replace_payload(existing_id, remapped_payload.clone()) {
                        deltas.push(ObjectDelta::Payload {
                            id: existing_id,
                            before: state.payload.clone(),
                            after: remapped_payload,
                        });
                    } else if record {
                        document.release_payload(&state.payload);
                        document.release_payload(&remapped_payload);
                    }
                }
                if state.transform != transform {
                    document.set_transform(existing_id, transform);
                    deltas.push(ObjectDelta::Transform {
                        id: existing_id,
                        before: state.transform,
                        after: transform,
                    });
                }
            }
            None => {
                let id = match document.insert_cloned_with_payload_keyed(
                    member.name.clone(),
                    member.key.clone(),
                    remapped_payload,
                    transform,
                    Some(frame_id),
                ) {
                    Ok(id) => id,
                    Err(_) => continue,
                };
                if let Some(state) = document.snapshot(id) {
                    if record {
                        document.retain_payload(&state.payload);
                    }
                    deltas.push(ObjectDelta::Add { id, state });
                }
                key_to_id.insert(member.key.clone(), id);
            }
        }
    }

    // 3. The frame keeps its own name, position, and source link; everything
    //    else comes from the snapshot under Update All.
    if let Some(state) = document.snapshot(frame_id)
        && let Payload::Frame(current) = &state.payload
    {
        let mut after = if mode == FrameSyncMode::UpdateAll {
            snapshot.frame.clone()
        } else {
            current.clone()
        };
        after.source = source.clone().or_else(|| current.source.clone());
        if after != *current {
            let after = Payload::Frame(after);
            if record {
                document.retain_payload(&state.payload);
                document.retain_payload(&after);
            }
            if document.replace_payload(frame_id, after.clone()) {
                deltas.push(ObjectDelta::Payload {
                    id: frame_id,
                    before: state.payload.clone(),
                    after,
                });
            } else if record {
                document.release_payload(&state.payload);
                document.release_payload(&after);
            }
        }
    }

    // 4. Internal wires, skipping any the target already has.
    for wire in &snapshot.wires {
        let (Some(&from), Some(&to)) = (key_to_id.get(&wire.from_key), key_to_id.get(&wire.to_key))
        else {
            continue;
        };
        if let Ok(connection_id) = document.connect(from, wire.from_socket, to, wire.to_socket)
            && let Some(connection) = document.connection(connection_id)
        {
            deltas.push(ObjectDelta::Connect {
                id: connection_id,
                connection,
            });
        }
    }

    deltas
}

/// Replays `snapshot` into `frame_id`, matching members by key, and returns how
/// many members were added, removed, or refreshed.
///
/// The target document keeps no undo history, so nothing is retained for one.
/// `source` replaces the frame's link when given.
pub fn merge_frame_into_document(
    document: &mut Document,
    frame_id: ObjectId,
    snapshot: &FrameSnapshot,
    mode: FrameSyncMode,
    source: Option<FrameSource>,
) -> usize {
    merge_snapshot_into(document, frame_id, snapshot, mode, source, false)
        .iter()
        .filter(|delta| {
            matches!(
                delta,
                ObjectDelta::Add { .. } | ObjectDelta::Remove { .. } | ObjectDelta::Payload { .. }
            )
        })
        .count()
}

/// Inserts `snapshot` as a new frame at `position` and returns its id.
///
/// Assets are staged first, members keep their keys, and the frame records
/// `source` so a later Update From / Update To finds it again. No history is
/// recorded: the caller writes the document straight to a package.
pub fn append_frame_snapshot(
    document: &mut Document,
    snapshot: &FrameSnapshot,
    position: Vec2,
    source: Option<FrameSource>,
) -> Result<ObjectId, DocumentError> {
    let (frame_id, _) = insert_frame_snapshot(document, snapshot, position, source, false)?;
    Ok(frame_id)
}

fn insert_frame_snapshot(
    document: &mut Document,
    snapshot: &FrameSnapshot,
    position: Vec2,
    source: Option<FrameSource>,
    record: bool,
) -> Result<(ObjectId, Vec<ObjectDelta>), DocumentError> {
    for (_, bytes) in &snapshot.assets {
        document.stage_asset(bytes);
    }
    let shift = Vec2::new(
        position.x - snapshot.frame_transform.translation.x,
        position.y - snapshot.frame_transform.translation.y,
    );

    let mut frame_payload = snapshot.frame.clone();
    frame_payload.source = source;
    let mut frame_transform = snapshot.frame_transform;
    frame_transform.translation = position;

    let frame_id = document.insert_cloned_with_payload_keyed(
        snapshot.frame_name.clone(),
        snapshot.frame_key.clone(),
        Payload::Frame(frame_payload),
        frame_transform,
        None,
    )?;

    let mut deltas = Vec::new();
    if let Some(state) = document.snapshot(frame_id) {
        if record {
            document.retain_payload(&state.payload);
        }
        deltas.push(ObjectDelta::Add {
            id: frame_id,
            state,
        });
    }
    let mut key_to_id: HashMap<String, ObjectId> = HashMap::with_capacity(snapshot.members.len());
    for member in &snapshot.members {
        let mut transform = member.transform;
        transform.translation.x += shift.x;
        transform.translation.y += shift.y;
        let id = match document.insert_cloned_with_payload_keyed(
            member.name.clone(),
            member.key.clone(),
            member.payload.clone(),
            transform,
            Some(frame_id),
        ) {
            Ok(id) => id,
            Err(err) => {
                for delta in &deltas {
                    if let ObjectDelta::Add { id, state } = delta {
                        document.remove_object(*id);
                        if record {
                            document.release_payload(&state.payload);
                        }
                    }
                }
                return Err(err);
            }
        };
        if let Some(state) = document.snapshot(id) {
            if record {
                document.retain_payload(&state.payload);
            }
            deltas.push(ObjectDelta::Add { id, state });
        }
        key_to_id.insert(member.key.clone(), id);
    }

    for wire in &snapshot.wires {
        let (Some(&from), Some(&to)) = (key_to_id.get(&wire.from_key), key_to_id.get(&wire.to_key))
        else {
            continue;
        };
        if let Ok(connection_id) = document.connect(from, wire.from_socket, to, wire.to_socket)
            && let Some(connection) = document.connection(connection_id)
        {
            deltas.push(ObjectDelta::Connect {
                id: connection_id,
                connection,
            });
        }
    }

    Ok((frame_id, deltas))
}

/// One captured frame subtree to append, already positioned in world space.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameImport {
    pub snapshot: FrameSnapshot,
    /// World position for the frame's origin.
    pub position: Vec2,
}

/// Appends captured frame subtrees as new frames linked to `source_path`.
///
/// Every frame keeps the key it had in the source package, so a later
/// Update From / Update To finds it again.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportFrames {
    pub items: Vec<FrameImport>,
    pub source_path: String,
}

impl OneShot for ImportFrames {
    type Output = Vec<ObjectId>;

    fn poll(&self, _document: &Document, _context: &Context) -> bool {
        !self.items.is_empty()
    }

    fn execute(self, session: &mut Session) -> OpResult<Vec<ObjectId>> {
        let mut deltas = Vec::new();
        let mut frames = Vec::with_capacity(self.items.len());
        for item in &self.items {
            let source = Some(FrameSource {
                path: self.source_path.clone(),
                frame_key: item.snapshot.frame_key.clone(),
            });
            match insert_frame_snapshot(
                &mut session.document,
                &item.snapshot,
                item.position,
                source,
                true,
            ) {
                Ok((frame_id, added)) => {
                    frames.push(frame_id);
                    deltas.extend(added);
                }
                Err(err) => {
                    for delta in &deltas {
                        if let ObjectDelta::Add { id, state } = delta {
                            session.document.remove_object(*id);
                            session.document.release_payload(&state.payload);
                        }
                    }
                    return OpResult::Rejected(OpReject::Document(err));
                }
            }
        }

        let mut selected = Vec::new();
        for frame_id in &frames {
            selected.extend(frame_members(&session.document, *frame_id));
        }
        selected.extend(frames.iter().copied());
        session.select_set(selected);
        session.commit(CommittedEdit::ObjectAdd, deltas);
        OpResult::Done(frames)
    }
}

/// Points a frame at (or away from) a linked `.duckx` file.
#[derive(Clone, Debug, PartialEq)]
pub struct SetFrameSource {
    pub frame_id: ObjectId,
    pub source: Option<FrameSource>,
}

impl OneShot for SetFrameSource {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        is_frame(document, self.frame_id)
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(state) = session.document.snapshot(self.frame_id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let Payload::Frame(mut after) = state.payload.clone() else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        if after.source == self.source {
            return OpResult::Done(());
        }
        after.source = self.source;
        let after = Payload::Frame(after);
        session.document.retain_payload(&state.payload);
        session.document.retain_payload(&after);
        if !session
            .document
            .replace_payload(self.frame_id, after.clone())
        {
            session.document.release_payload(&state.payload);
            session.document.release_payload(&after);
            return OpResult::Rejected(OpReject::Document(DocumentError::MissingObject(
                self.frame_id,
            )));
        }
        let deltas = vec![ObjectDelta::Payload {
            id: self.frame_id,
            before: state.payload,
            after,
        }];
        session.commit_held(CommittedEdit::FrameSync, deltas);
        OpResult::Done(())
    }
}

/// Replays a source frame into a local frame as one undo step.
#[derive(Clone, Debug, PartialEq)]
pub struct MergeFrameFrom {
    pub frame_id: ObjectId,
    pub snapshot: FrameSnapshot,
    pub mode: FrameSyncMode,
    /// Link to record on the frame when the user just picked the source file.
    pub source: Option<FrameSource>,
}

impl OneShot for MergeFrameFrom {
    type Output = usize;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        is_frame(document, self.frame_id)
    }

    fn execute(self, session: &mut Session) -> OpResult<usize> {
        let deltas = merge_snapshot_into(
            &mut session.document,
            self.frame_id,
            &self.snapshot,
            self.mode,
            self.source,
            true,
        );
        let count = deltas
            .iter()
            .filter(|delta| {
                matches!(
                    delta,
                    ObjectDelta::Add { .. }
                        | ObjectDelta::Remove { .. }
                        | ObjectDelta::Payload { .. }
                )
            })
            .count();
        if count == 0 && deltas.is_empty() {
            return OpResult::Done(0);
        }
        session.sync_selection();
        session.commit_held(CommittedEdit::FrameSync, deltas);
        OpResult::Done(count)
    }
}

/// Sets the parent of each object. A parent must be a Container/Frame or Group, and Containers cannot be parented.
///
/// Flows can be parented to a Container only when all of their attached target endpoints
/// reside inside that Container after applying the batch. Any existing Flow whose target
/// leaves its Container is automatically detached back to the document root.
#[derive(Clone, Debug, PartialEq)]
pub struct SetParents {
    pub changes: Vec<(ObjectId, Option<ObjectId>)>,
}

impl OneShot for SetParents {
    type Output = usize;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        let overrides = parent_overrides(&self.changes);
        self.changes.iter().any(|(id, parent)| {
            document.object(*id).is_some()
                && document.object(*id).and_then(|object| object.parent()) != *parent
                && parent_is_allowed_with_overrides(document, *id, *parent, &overrides)
        })
    }

    fn execute(self, session: &mut Session) -> OpResult<usize> {
        let overrides = parent_overrides(&self.changes);
        let (non_flow, flow): (Vec<_>, Vec<_>) = self.changes.into_iter().partition(|(id, _)| {
            !matches!(session.document.object_payload(*id), Some(Payload::Flow(_)))
        });

        for (id, parent) in non_flow.iter().chain(flow.iter()) {
            if !parent_is_allowed_with_overrides(&session.document, *id, *parent, &overrides) {
                return OpResult::Rejected(OpReject::PollFailed);
            }
        }

        let mut deltas = Vec::new();
        for (id, parent) in non_flow.into_iter().chain(flow.into_iter()) {
            let Some(before) = session.document.object(id).map(|object| object.parent()) else {
                return OpResult::Rejected(OpReject::PollFailed);
            };
            if before == parent {
                continue;
            }
            if session.document.set_parent(id, parent).is_err() {
                return OpResult::Rejected(OpReject::PollFailed);
            }
            deltas.push(ObjectDelta::Parent {
                id,
                before,
                after: parent,
            });
        }

        // Auto-detach any Flow whose attached target no longer lives inside its Container.
        let invalid_flows: Vec<(ObjectId, ObjectId)> = session
            .document
            .iter_objects()
            .filter_map(|(id, obj)| {
                let parent = obj.parent()?;
                if !matches!(session.document.object_payload(id), Some(Payload::Flow(_))) {
                    return None;
                }
                (!flow_can_belong_to_container(&session.document, id, parent))
                    .then_some((id, parent))
            })
            .collect();
        let mut auto_detach_deltas = Vec::new();
        for (flow_id, before_parent) in invalid_flows {
            if session.document.set_parent(flow_id, None).is_ok() {
                auto_detach_deltas.push(ObjectDelta::Parent {
                    id: flow_id,
                    before: Some(before_parent),
                    after: None,
                });
            }
        }
        // Place auto-detach deltas BEFORE the object reparent deltas so that:
        // - Redo detaches the flow first, then moves the target out.
        // - Undo (reverse order) restores the target first, then re-attaches the flow.
        if !auto_detach_deltas.is_empty() {
            auto_detach_deltas.extend(deltas);
            deltas = auto_detach_deltas;
        }

        let count = deltas.len();
        if count == 0 {
            return OpResult::Done(0);
        }
        session.commit(CommittedEdit::Parent, deltas);
        OpResult::Done(count)
    }
}

fn remap_synced_flow_end(
    end: &FlowEnd,
    target_key: Option<&str>,
    shift: Vec2,
    key_to_id: &HashMap<String, ObjectId>,
) -> FlowEnd {
    match end {
        FlowEnd::Canvas(pt) => FlowEnd::Canvas(Vec2::new(pt.x + shift.x, pt.y + shift.y)),
        FlowEnd::Object {
            target,
            anchor,
            pointer,
        } => {
            let mapped = target_key
                .and_then(|key| key_to_id.get(key).copied())
                .unwrap_or(*target);
            FlowEnd::Object {
                target: mapped,
                anchor: *anchor,
                pointer: pointer.clone(),
            }
        }
    }
}

fn parent_overrides(changes: &[(ObjectId, Option<ObjectId>)]) -> HashMap<ObjectId, Option<ObjectId>> {
    changes.iter().copied().collect()
}

fn enclosing_frame_with_overrides(
    document: &Document,
    id: ObjectId,
    overrides: &HashMap<ObjectId, Option<ObjectId>>,
) -> Option<ObjectId> {
    let mut current = overrides
        .get(&id)
        .copied()
        .unwrap_or_else(|| document.object(id).and_then(|obj| obj.parent()));
    for _ in 0..64 {
        let parent = current?;
        if is_frame(document, parent) {
            return Some(parent);
        }
        current = overrides
            .get(&parent)
            .copied()
            .unwrap_or_else(|| document.object(parent).and_then(|obj| obj.parent()));
    }
    let _ = enclosing_frame;
    None
}

fn parent_is_allowed_with_overrides(
    document: &Document,
    id: ObjectId,
    parent: Option<ObjectId>,
    overrides: &HashMap<ObjectId, Option<ObjectId>>,
) -> bool {
    if document.object(id).is_none() || is_frame(document, id) {
        return false;
    }
    if let Some(Payload::Flow(flow)) = document.object_payload(id) {
        return match parent {
            None => true,
            Some(container_id) => {
                is_frame(document, container_id)
                    && flow.targets().all(|target| {
                        enclosing_frame_with_overrides(document, target, overrides)
                            == Some(container_id)
                    })
            }
        };
    }
    match parent {
        Some(parent) => {
            document.object(parent).is_some()
                && (is_frame(document, parent) || crate::data::is_group(document, parent))
        }
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{Frame, frames_fully_containing};
    use crate::math::{Transform2D, Vec2};
    use crate::ops::{AddObject, NewObject};
    use crate::session::Session;

    fn place(x: f32, y: f32) -> Transform2D {
        Transform2D {
            translation: Vec2::new(x, y),
            ..Transform2D::IDENTITY
        }
    }

    #[test]
    fn overlap_does_not_parent_until_set_parents_and_hit_prefers_the_object() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(rect) = session.exec(AddObject {
            name: "Box".into(),
            object: NewObject::Path(crate::data::VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: place(40.0, 40.0),
            parent: None,
        }) else {
            panic!("rect");
        };
        let OpResult::Done(frame) = session.exec(AddObject {
            name: "Frame 1".into(),
            object: NewObject::Frame(Frame::new(200.0, 200.0)),
            transform: place(0.0, 0.0),
            parent: None,
        }) else {
            panic!("frame");
        };
        assert_eq!(session.document().object(rect).unwrap().parent(), None);
        assert_eq!(
            frames_fully_containing(session.document(), rect),
            vec![frame]
        );
        assert_eq!(
            session.document().hit_test(Vec2::new(50.0, 50.0)),
            Some(rect)
        );
        assert_eq!(
            session.document().hit_test(Vec2::new(10.0, 10.0)),
            Some(frame)
        );

        let OpResult::Done(outside) = session.exec(AddObject {
            name: "Out".into(),
            object: NewObject::Path(crate::data::VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: place(180.0, 180.0),
            parent: None,
        }) else {
            panic!("outside");
        };
        assert!(frames_fully_containing(session.document(), outside).is_empty());

        assert!(
            session
                .exec(SetParents {
                    changes: vec![(rect, Some(frame))],
                })
                .is_done()
        );
        assert_eq!(
            session.document().object(rect).unwrap().parent(),
            Some(frame)
        );
        assert!(session.undo());
        assert_eq!(session.document().object(rect).unwrap().parent(), None);
        assert!(matches!(
            session.exec(SetParents {
                changes: vec![(frame, Some(rect))],
            }),
            OpResult::Rejected(_)
        ));
    }

    fn add_rect(session: &mut Session, name: &str, x: f32, y: f32) -> ObjectId {
        let OpResult::Done(id) = session.exec(AddObject {
            name: name.into(),
            object: NewObject::Path(crate::data::VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: place(x, y),
            parent: None,
        }) else {
            panic!("rect");
        };
        id
    }

    fn add_frame(session: &mut Session, name: &str, x: f32, y: f32) -> ObjectId {
        let OpResult::Done(id) = session.exec(AddObject {
            name: name.into(),
            object: NewObject::Frame(Frame::new(240.0, 160.0)),
            transform: place(x, y),
            parent: None,
        }) else {
            panic!("frame");
        };
        id
    }

    #[test]
    fn update_all_adopts_payloads_and_drops_stale_members() {
        let mut source = Session::new(Vec2::new(800.0, 600.0));
        let source_frame = add_frame(&mut source, "Src", 0.0, 0.0);
        let source_rect = add_rect(&mut source, "Rect", 10.0, 10.0);
        assert!(
            source
                .exec(SetParents {
                    changes: vec![(source_rect, Some(source_frame))],
                })
                .is_done()
        );
        let snapshot = FrameSnapshot::capture(source.document(), source_frame).expect("capture");

        let mut target = Session::new(Vec2::new(800.0, 600.0));
        let target_frame = add_frame(&mut target, "Tgt", 500.0, 300.0);
        let stale = add_rect(&mut target, "Stale", 10.0, 10.0);
        assert!(
            target
                .exec(SetParents {
                    changes: vec![(stale, Some(target_frame))],
                })
                .is_done()
        );
        let matched = target
            .document_mut()
            .insert_cloned_with_payload_keyed(
                "Local".into(),
                snapshot.members[0].key.clone(),
                snapshot.members[0].payload.clone(),
                place(60.0, 60.0),
                Some(target_frame),
            )
            .expect("insert matched");
        assert!(matched != source_rect);

        let OpResult::Done(count) = target.exec(MergeFrameFrom {
            frame_id: target_frame,
            snapshot: snapshot.clone(),
            mode: FrameSyncMode::UpdateAll,
            source: Some(FrameSource {
                path: "other.duckx".into(),
                frame_key: snapshot.frame_key.clone(),
            }),
        }) else {
            panic!("merge");
        };
        assert!(count >= 2);
        assert!(target.document().object(stale).is_none());
        assert!(target.document().object(matched).is_some());
        // The incoming member follows the target frame's world position.
        let landed = target.document().object(matched).unwrap().transform();
        assert_eq!(landed.translation, Vec2::new(510.0, 310.0));
        let frame_payload = target.document().object_payload(target_frame).unwrap();
        let Payload::Frame(frame) = frame_payload else {
            panic!("frame payload");
        };
        assert_eq!(
            frame.source,
            Some(FrameSource {
                path: "other.duckx".into(),
                frame_key: snapshot.frame_key,
            })
        );

        assert!(target.undo());
        assert!(target.document().object(stale).is_some());
        assert!(target.document().object(matched).is_some());
    }

    #[test]
    fn new_objects_mode_keeps_existing_members() {
        let mut source = Session::new(Vec2::new(800.0, 600.0));
        let source_frame = add_frame(&mut source, "Src", 0.0, 0.0);
        let source_rect = add_rect(&mut source, "Rect", 10.0, 10.0);
        assert!(
            source
                .exec(SetParents {
                    changes: vec![(source_rect, Some(source_frame))],
                })
                .is_done()
        );
        let snapshot = FrameSnapshot::capture(source.document(), source_frame).expect("capture");

        let mut target = Session::new(Vec2::new(800.0, 600.0));
        let target_frame = add_frame(&mut target, "Tgt", 500.0, 300.0);
        let local = add_rect(&mut target, "Local", 20.0, 20.0);
        assert!(
            target
                .exec(SetParents {
                    changes: vec![(local, Some(target_frame))],
                })
                .is_done()
        );

        let OpResult::Done(_) = target.exec(MergeFrameFrom {
            frame_id: target_frame,
            snapshot,
            mode: FrameSyncMode::NewObjects,
            source: None,
        }) else {
            panic!("merge");
        };
        assert!(target.document().object(local).is_some());
        let members = crate::data::frame_members(target.document(), target_frame);
        assert_eq!(members.len(), 2);
    }

    #[test]
    fn import_frame_appends_a_linked_copy() {
        let mut source = Session::new(Vec2::new(800.0, 600.0));
        let source_frame = add_frame(&mut source, "Src", 0.0, 0.0);
        let source_rect = add_rect(&mut source, "Rect", 10.0, 10.0);
        assert!(
            source
                .exec(SetParents {
                    changes: vec![(source_rect, Some(source_frame))],
                })
                .is_done()
        );
        let snapshot = FrameSnapshot::capture(source.document(), source_frame).expect("capture");

        let mut target = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(imported) = target.exec(ImportFrames {
            items: vec![FrameImport {
                snapshot: snapshot.clone(),
                position: Vec2::new(400.0, 200.0),
            }],
            source_path: "other.duckx".into(),
        }) else {
            panic!("import");
        };
        assert_eq!(imported.len(), 1);
        let new_frame = imported[0];
        let members = crate::data::frame_members(target.document(), new_frame);
        assert_eq!(members.len(), 1);
        assert_eq!(
            target.document().object(members[0]).unwrap().key(),
            snapshot.members[0].key
        );
        let landed = target.document().object(members[0]).unwrap().transform();
        assert_eq!(landed.translation, Vec2::new(410.0, 210.0));
        let Payload::Frame(frame) = target.document().object_payload(new_frame).unwrap() else {
            panic!("frame payload");
        };
        assert_eq!(
            frame.source,
            Some(FrameSource {
                path: "other.duckx".into(),
                frame_key: snapshot.frame_key,
            })
        );
        assert!(target.undo());
        assert!(target.document().object(new_frame).is_none());
    }

    #[test]
    fn append_and_merge_into_a_standalone_document() {
        let mut source = Session::new(Vec2::new(800.0, 600.0));
        let source_frame = add_frame(&mut source, "Src", 0.0, 0.0);
        let source_rect = add_rect(&mut source, "Rect", 10.0, 10.0);
        assert!(
            source
                .exec(SetParents {
                    changes: vec![(source_rect, Some(source_frame))],
                })
                .is_done()
        );
        let snapshot = FrameSnapshot::capture(source.document(), source_frame).expect("capture");

        let mut package = Document::new();
        let link = FrameSource {
            path: "other.duckx".into(),
            frame_key: snapshot.frame_key.clone(),
        };
        let written = append_frame_snapshot(
            &mut package,
            &snapshot,
            Vec2::new(120.0, 40.0),
            Some(link.clone()),
        )
        .expect("append");
        assert_eq!(frame_members(&package, written).len(), 1);
        assert_eq!(package.object(written).unwrap().key(), snapshot.frame_key);
        assert_eq!(
            package.object_payload(written).unwrap(),
            Payload::Frame({
                let mut frame = snapshot.frame.clone();
                frame.source = Some(link);
                frame
            })
        );

        // Growing the source frame and replaying it merges without history.
        let source_b = add_rect(&mut source, "B", 60.0, 10.0);
        assert!(
            source
                .exec(SetParents {
                    changes: vec![(source_b, Some(source_frame))],
                })
                .is_done()
        );
        let updated = FrameSnapshot::capture(source.document(), source_frame).expect("capture");
        let changed = merge_frame_into_document(
            &mut package,
            written,
            &updated,
            FrameSyncMode::UpdateAll,
            None,
        );
        assert_eq!(changed, 1, "the new member is the only change");
        assert_eq!(frame_members(&package, written).len(), 2);
        assert_eq!(
            package.object(written).unwrap().key(),
            snapshot.frame_key,
            "the frame keeps its own key and link"
        );
    }

    #[test]
    fn flow_batch_adopt_cross_reject_auto_detach_undo_and_snapshot_remap() {
        use crate::data::{Flow, FlowAnchor, FlowEnd};
        use crate::ops::AddFlow;

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(container) = session.exec(AddObject {
            name: "Container".into(),
            object: NewObject::Frame(Frame::new(400.0, 300.0)),
            transform: place(0.0, 0.0),
            parent: None,
        }) else {
            panic!("container");
        };
        let OpResult::Done(rect_a) = session.exec(AddObject {
            name: "A".into(),
            object: NewObject::Path(crate::data::VectorPath::rectangle(60.0, 40.0, 0.0)),
            transform: place(20.0, 20.0),
            parent: None,
        }) else {
            panic!("rect_a");
        };
        let OpResult::Done(rect_b) = session.exec(AddObject {
            name: "B".into(),
            object: NewObject::Path(crate::data::VectorPath::rectangle(60.0, 40.0, 0.0)),
            transform: place(200.0, 20.0),
            parent: None,
        }) else {
            panic!("rect_b");
        };
        let OpResult::Done(outside) = session.exec(AddObject {
            name: "Outside".into(),
            object: NewObject::Path(crate::data::VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: place(600.0, 400.0),
            parent: None,
        }) else {
            panic!("outside");
        };
        let OpResult::Done(internal_flow) = session.exec(AddFlow {
            name: "Internal".into(),
            flow: Flow::new(
                FlowEnd::Object {
                    target: rect_a,
                    anchor: FlowAnchor::default(),
                    pointer: None,
                },
                FlowEnd::Object {
                    target: rect_b,
                    anchor: FlowAnchor::default(),
                    pointer: None,
                },
            ),
        }) else {
            panic!("internal_flow");
        };
        let OpResult::Done(cross_flow) = session.exec(AddFlow {
            name: "Cross".into(),
            flow: Flow::new(
                FlowEnd::Object {
                    target: rect_a,
                    anchor: FlowAnchor::default(),
                    pointer: None,
                },
                FlowEnd::Object {
                    target: outside,
                    anchor: FlowAnchor::default(),
                    pointer: None,
                },
            ),
        }) else {
            panic!("cross_flow");
        };

        // Cross-boundary flow cannot be parented into container.
        assert!(matches!(
            session.exec(SetParents {
                changes: vec![(cross_flow, Some(container))],
            }),
            OpResult::Rejected(_)
        ));
        assert_eq!(
            session.document().object(cross_flow).unwrap().parent(),
            None
        );

        // Batch-adopting A, B, and their internal flow succeeds even if listed in any order.
        assert!(
            session
                .exec(SetParents {
                    changes: vec![
                        (internal_flow, Some(container)),
                        (rect_a, Some(container)),
                        (rect_b, Some(container)),
                    ],
                })
                .is_done()
        );
        assert_eq!(
            session.document().object(internal_flow).unwrap().parent(),
            Some(container)
        );

        // Capture snapshot and append into a second document; internal flow endpoints remap.
        let snapshot = FrameSnapshot::capture(session.document(), container).expect("capture");
        let mut dest = Document::new();
        let dest_container = append_frame_snapshot(&mut dest, &snapshot, Vec2::ZERO, None)
            .expect("append container");
        let dest_members = frame_members(&dest, dest_container);
        assert_eq!(dest_members.len(), 3);
        let dest_flow = dest_members
            .iter()
            .copied()
            .find(|&id| matches!(dest.object_payload(id), Some(Payload::Flow(_))))
            .expect("synced flow");
        let dest_a = dest_members
            .iter()
            .copied()
            .find(|&id| dest.object(id).unwrap().name() == "A")
            .expect("synced A");
        let dest_b = dest_members
            .iter()
            .copied()
            .find(|&id| dest.object(id).unwrap().name() == "B")
            .expect("synced B");
        let Some(Payload::Flow(df)) = dest.object_payload(dest_flow) else {
            panic!("expected flow");
        };
        assert_eq!(df.targets().collect::<Vec<_>>(), vec![dest_a, dest_b]);

        // Moving rect_a out auto-detaches internal_flow in the same undo step.
        assert!(
            session
                .exec(SetParents {
                    changes: vec![(rect_a, None)],
                })
                .is_done()
        );
        assert_eq!(session.document().object(rect_a).unwrap().parent(), None);
        assert_eq!(
            session.document().object(internal_flow).unwrap().parent(),
            None
        );

        // Undo restores both rect_a and internal_flow back inside container.
        assert!(session.undo());
        assert_eq!(
            session.document().object(rect_a).unwrap().parent(),
            Some(container)
        );
        assert_eq!(
            session.document().object(internal_flow).unwrap().parent(),
            Some(container)
        );
    }
}
