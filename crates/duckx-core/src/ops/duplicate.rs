//! `object.duplicate` and `node.duplicate_with_wires`.

use std::collections::{HashMap, HashSet};

use crate::ObjectId;
use crate::context::Context;
use crate::data::{
    Document, DocumentError, Payload, expand_frame_members, frames_fully_containing,
};
use crate::math::Vec2;
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

const OFFSET: Vec2 = Vec2::new(24.0, 24.0);

/// Clones every live selected object, offset by 24 units, and selects the copies.
#[derive(Clone, Copy, Debug, Default)]
pub struct DuplicateObjects;

/// Clones the specified objects with `offset` without reading or disturbing selection.
#[derive(Clone, Debug, PartialEq)]
pub struct DuplicateObjectIds {
    pub ids: Vec<ObjectId>,
    pub offset: Vec2,
}

impl DuplicateObjectIds {
    pub fn with_default_offset(ids: Vec<ObjectId>) -> Self {
        Self {
            ids,
            offset: OFFSET,
        }
    }
}

fn duplicate_ids_with_offset(
    session: &mut Session,
    ids: &[ObjectId],
    offset: Vec2,
    select_clones: bool,
) -> OpResult<Vec<ObjectId>> {
    let mut expanded = expand_frame_members(&session.document, ids);
    let mut cursor = 0;
    while cursor < expanded.len() {
        let id = expanded[cursor];
        if crate::data::is_node_group(&session.document, id) {
            for child in session.document.children(id) {
                if !expanded.contains(&child) {
                    expanded.push(child);
                }
            }
        }
        cursor += 1;
    }
    let mut expanded_set: HashSet<ObjectId> = expanded.iter().copied().collect();
    expanded_set.extend(session.document.flows_between(&expanded_set));
    let sources: Vec<ObjectId> = session
        .document
        .stack_order()
        .into_iter()
        .filter(|id| expanded_set.contains(id))
        .collect();
    if sources.is_empty() {
        return OpResult::Rejected(OpReject::PollFailed);
    }
    let (clones, _, internal_conns) = match clone_sources(session, &sources, offset) {
        Ok(cloned) => cloned,
        Err(err) => return OpResult::Rejected(OpReject::Document(err)),
    };
    let mut deltas = add_deltas(session, &clones);
    for cid in internal_conns {
        if let Some(connection) = session.document.connection(cid) {
            deltas.push(ObjectDelta::Connect {
                id: cid,
                connection,
            });
        }
    }
    if select_clones {
        session.select_set(clones.iter().copied());
    }
    session.commit(CommittedEdit::ObjectDuplicate, deltas);
    OpResult::Done(clones)
}

impl OneShot for DuplicateObjects {
    type Output = Vec<ObjectId>;

    fn poll(&self, document: &Document, context: &Context) -> bool {
        context
            .selection()
            .iter()
            .any(|id| document.object(id).is_some())
    }

    fn execute(self, session: &mut Session) -> OpResult<Vec<ObjectId>> {
        let selected: Vec<ObjectId> = session.selection().iter().collect();
        duplicate_ids_with_offset(session, &selected, OFFSET, true)
    }
}

impl OneShot for DuplicateObjectIds {
    type Output = Vec<ObjectId>;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        self.offset.x.is_finite()
            && self.offset.y.is_finite()
            && self.ids.iter().any(|id| document.object(*id).is_some())
    }

    fn execute(self, session: &mut Session) -> OpResult<Vec<ObjectId>> {
        duplicate_ids_with_offset(session, &self.ids, self.offset, false)
    }
}

/// Clones one node at `translation` and reconnects every incoming wire from the
/// same sources. Upstream objects are not copied. Outgoing wires stay on the
/// original. One undo step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DuplicateNodeWithWires {
    pub source: ObjectId,
    pub translation: Vec2,
}

impl OneShot for DuplicateNodeWithWires {
    type Output = ObjectId;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        matches!(document.object_payload(self.source), Some(Payload::Node(_)))
    }

    fn execute(self, session: &mut Session) -> OpResult<ObjectId> {
        let (clones, clone, internal_conns) =
            if crate::data::is_node_group(&session.document, self.source) {
                let Some(source_pos) = session
                    .document
                    .object(self.source)
                    .map(|o| o.transform().translation)
                else {
                    return OpResult::Rejected(OpReject::Document(DocumentError::MissingObject(
                        self.source,
                    )));
                };
                let delta = Vec2::new(
                    self.translation.x - source_pos.x,
                    self.translation.y - source_pos.y,
                );
                let mut sources = vec![self.source];
                let mut cursor = 0;
                while cursor < sources.len() {
                    let id = sources[cursor];
                    for child in session.document.children(id) {
                        if !sources.contains(&child) {
                            sources.push(child);
                        }
                    }
                    cursor += 1;
                }
                let (clones, map, internal_conns) = match clone_sources(session, &sources, delta) {
                    Ok(res) => res,
                    Err(err) => return OpResult::Rejected(OpReject::Document(err)),
                };
                let Some(&clone) = map.get(&self.source) else {
                    return OpResult::Rejected(OpReject::PollFailed);
                };
                (clones, clone, internal_conns)
            } else {
                let Some(clone) = session.document.clone_object(self.source) else {
                    return OpResult::Rejected(OpReject::Document(DocumentError::MissingObject(
                        self.source,
                    )));
                };
                if let Some(mut transform) = session
                    .document
                    .object(clone)
                    .map(|object| object.transform())
                {
                    transform.translation = self.translation;
                    session.document.set_transform(clone, transform);
                }
                let parent = session
                    .document
                    .object(clone)
                    .and_then(|object| object.parent());
                if let Some(parent) = parent
                    && !crate::data::is_node_group(&session.document, parent)
                    && !frames_fully_containing(&session.document, clone).contains(&parent)
                {
                    let _ = session.document.set_parent(clone, None);
                }
                let mut cloned = std::collections::HashMap::new();
                cloned.insert(self.source, clone);
                session.document.retarget_cloned_group_ports(&cloned);
                (vec![clone], clone, Vec::new())
            };
        let incoming: Vec<_> = session
            .document
            .connections_to(self.source)
            .into_iter()
            .map(|(_, connection)| {
                (
                    connection.from_object,
                    connection.from_socket,
                    connection.to_socket,
                )
            })
            .collect();
        let mut connected = Vec::with_capacity(incoming.len());
        for (from_object, from_socket, to_socket) in incoming {
            match session
                .document
                .connect(from_object, from_socket, clone, to_socket)
            {
                Ok(id) => connected.push(id),
                Err(_) => {
                    for id in clones {
                        session.document.remove_object(id);
                    }
                    return OpResult::Rejected(OpReject::PollFailed);
                }
            }
        }
        let mut deltas = add_deltas(session, &clones);
        for id in internal_conns.into_iter().chain(connected) {
            if let Some(connection) = session.document.connection(id) {
                deltas.push(ObjectDelta::Connect { id, connection });
            }
        }
        session.select_only(clone);
        session.commit(CommittedEdit::ObjectDuplicate, deltas);
        OpResult::Done(clone)
    }
}

fn clone_sources(
    session: &mut Session,
    sources: &[ObjectId],
    offset: Vec2,
) -> Result<
    (
        Vec<ObjectId>,
        HashMap<ObjectId, ObjectId>,
        Vec<crate::ConnectionId>,
    ),
    DocumentError,
> {
    let mut clones = Vec::with_capacity(sources.len());
    let mut source_to_clone = HashMap::with_capacity(sources.len());
    for &source in sources {
        let Some(clone) = session.document.clone_object(source) else {
            for clone in clones {
                session.document.remove_object(clone);
            }
            return Err(DocumentError::MissingObject(source));
        };
        source_to_clone.insert(source, clone);
        clones.push(clone);
    }
    for (&source, &clone) in &source_to_clone {
        if let Some(Payload::Flow(mut flow)) = session.document.object_payload(clone) {
            flow.remap_targets(None, Vec2::ZERO, |target| {
                Some(source_to_clone.get(&target).copied().unwrap_or(target))
            });
            session.document.replace_payload(clone, Payload::Flow(flow));
        }
        let parent = session
            .document
            .object(source)
            .and_then(|object| object.parent());
        if let Some(parent) = parent
            && let Some(&mapped) = source_to_clone.get(&parent)
        {
            let _ = session.document.set_parent(clone, Some(mapped));
        }
        if let Some(mut transform) = session
            .document
            .object(clone)
            .map(|object| object.transform())
        {
            transform.translation.x += offset.x;
            transform.translation.y += offset.y;
            session.document.set_transform(clone, transform);
        }
        let parent = session
            .document
            .object(clone)
            .and_then(|object| object.parent());
        if let Some(parent) = parent
            && !crate::data::is_node_group(&session.document, parent)
            && !frames_fully_containing(&session.document, clone).contains(&parent)
        {
            let _ = session.document.set_parent(clone, None);
        }
    }
    session
        .document
        .retarget_cloned_group_ports(&source_to_clone);

    let source_set: HashSet<ObjectId> = source_to_clone.keys().copied().collect();
    let internal_specs: Vec<_> = session
        .document
        .connections_touching(&source_set)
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
    let mut internal_conns = Vec::with_capacity(internal_specs.len());
    for (from_obj, from_sock, to_obj, to_sock) in internal_specs {
        if let Ok(cid) = session
            .document
            .connect(from_obj, from_sock, to_obj, to_sock)
        {
            internal_conns.push(cid);
        }
    }
    Ok((clones, source_to_clone, internal_conns))
}

fn add_deltas(session: &Session, clones: &[ObjectId]) -> Vec<ObjectDelta> {
    clones
        .iter()
        .filter_map(|id| {
            let state = session.document.snapshot(*id)?;
            Some(ObjectDelta::Add { id: *id, state })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{NodeKind, NodePayload, SocketKey};
    use crate::math::Transform2D;
    use crate::ops::{AddObject, ConnectSockets, NewObject};

    fn session() -> Session {
        Session::new(Vec2::new(800.0, 600.0))
    }

    fn add_image(session: &mut Session, name: &str, at: Vec2) -> ObjectId {
        match session.exec(AddObject {
            name: name.to_string(),
            object: NewObject::Image {
                width: 8.0,
                height: 8.0,
                bytes: name.as_bytes().to_vec(),
            },
            transform: Transform2D {
                translation: at,
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("add image failed: {reason:?}"),
        }
    }

    fn add_node(session: &mut Session, kind: NodeKind, at: Vec2) -> ObjectId {
        match session.exec(AddObject {
            name: kind.default_title().to_string(),
            object: NewObject::Node(NodePayload::new(kind)),
            transform: Transform2D {
                translation: at,
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("add node failed: {reason:?}"),
        }
    }

    fn connect(
        session: &mut Session,
        from: ObjectId,
        from_socket: SocketKey,
        to: ObjectId,
        to_socket: SocketKey,
    ) {
        assert!(
            session
                .exec(ConnectSockets {
                    from_object: from,
                    from_socket,
                    to_object: to,
                    to_socket,
                })
                .is_done(),
            "connect failed"
        );
    }

    fn translation(session: &Session, id: ObjectId) -> Vec2 {
        session
            .document()
            .object(id)
            .unwrap()
            .transform()
            .translation
    }

    fn has_wire(
        session: &Session,
        from: ObjectId,
        from_socket: SocketKey,
        to: ObjectId,
        to_socket: SocketKey,
    ) -> bool {
        session
            .document()
            .connections_from(from)
            .iter()
            .any(|(_, c)| {
                c.from_socket == from_socket && c.to_object == to && c.to_socket == to_socket
            })
    }

    #[test]
    fn duplicate_with_wires_copies_only_the_node_and_replays_incoming_wires() {
        let mut session = session();
        let image = add_image(&mut session, "plate", Vec2::new(0.0, 0.0));
        let invert = add_node(&mut session, NodeKind::Invert, Vec2::new(40.0, 0.0));
        let output = add_node(&mut session, NodeKind::ImageOutput, Vec2::new(80.0, 0.0));
        let downstream = add_node(&mut session, NodeKind::Filters, Vec2::new(400.0, 0.0));
        connect(
            &mut session,
            image,
            SocketKey::IMAGE,
            invert,
            SocketKey::IMAGE,
        );
        connect(
            &mut session,
            invert,
            SocketKey::IMAGE,
            output,
            SocketKey::IMAGE,
        );
        connect(
            &mut session,
            output,
            SocketKey::IMAGE,
            downstream,
            SocketKey::IMAGE,
        );
        let before_objects = session.document().object_count();
        let before_wires = session.document().iter_connections().count();
        let edits = session.history().len();
        let placed = Vec2::new(300.0, 40.0);

        let clone = match session.exec(DuplicateNodeWithWires {
            source: output,
            translation: placed,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("duplicate with wires failed: {reason:?}"),
        };

        assert_eq!(session.document().object_count(), before_objects + 1);
        assert_eq!(
            session.document().iter_connections().count(),
            before_wires + 1
        );
        assert_eq!(translation(&session, clone), placed);
        assert_eq!(session.selection().active(), Some(clone));
        assert_eq!(session.history().len(), edits + 1);
        assert_eq!(
            session.history().last_edit(),
            Some(CommittedEdit::ObjectDuplicate)
        );
        assert!(has_wire(
            &session,
            invert,
            SocketKey::IMAGE,
            output,
            SocketKey::IMAGE
        ));
        assert!(has_wire(
            &session,
            invert,
            SocketKey::IMAGE,
            clone,
            SocketKey::IMAGE
        ));
        assert!(has_wire(
            &session,
            output,
            SocketKey::IMAGE,
            downstream,
            SocketKey::IMAGE
        ));
        assert!(!has_wire(
            &session,
            clone,
            SocketKey::IMAGE,
            downstream,
            SocketKey::IMAGE
        ));
        assert!(session.document().object(image).is_some());
        assert!(session.document().object(invert).is_some());

        assert!(session.undo());
        assert_eq!(session.document().object_count(), before_objects);
        assert_eq!(session.document().iter_connections().count(), before_wires);
        assert!(session.document().object(clone).is_none());
        assert!(has_wire(
            &session,
            output,
            SocketKey::IMAGE,
            downstream,
            SocketKey::IMAGE
        ));

        assert!(session.redo());
        assert_eq!(session.document().object_count(), before_objects + 1);
        assert!(has_wire(
            &session,
            invert,
            SocketKey::IMAGE,
            clone,
            SocketKey::IMAGE
        ));
    }

    #[test]
    fn duplicate_with_wires_replays_every_incoming_socket() {
        let mut session = session();
        let value = add_node(&mut session, NodeKind::Value, Vec2::ZERO);
        let math = add_node(&mut session, NodeKind::Math, Vec2::new(80.0, 0.0));
        let other = add_node(&mut session, NodeKind::Value, Vec2::new(0.0, 80.0));
        connect(&mut session, value, SocketKey::VALUE, math, SocketKey::A);
        connect(&mut session, other, SocketKey::VALUE, math, SocketKey::B);

        let clone = match session.exec(DuplicateNodeWithWires {
            source: math,
            translation: Vec2::new(200.0, 10.0),
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("duplicate with wires failed: {reason:?}"),
        };

        assert_eq!(session.document().object_count(), 4);
        assert_eq!(session.document().connections_to(clone).len(), 2);
        assert_eq!(session.document().connections_to(math).len(), 2);
        assert_eq!(session.document().connections_from(value).len(), 2);
        assert!(has_wire(
            &session,
            value,
            SocketKey::VALUE,
            clone,
            SocketKey::A
        ));
        assert!(has_wire(
            &session,
            other,
            SocketKey::VALUE,
            clone,
            SocketKey::B
        ));
    }

    #[test]
    fn duplicate_with_wires_rejects_a_non_node() {
        let mut session = session();
        let image = add_image(&mut session, "only", Vec2::ZERO);
        let objects = session.document().object_count();
        let edits = session.history().len();
        assert!(matches!(
            session.exec(DuplicateNodeWithWires {
                source: image,
                translation: Vec2::new(10.0, 10.0),
            }),
            OpResult::Rejected(OpReject::PollFailed)
        ));
        assert_eq!(session.document().object_count(), objects);
        assert_eq!(session.history().len(), edits);
    }

    #[test]
    fn duplicate_object_ids_leaves_selection_untouched_and_undoes() {
        let mut session = session();
        let img = add_image(&mut session, "orig", Vec2::new(10.0, 20.0));
        session.clear_selection();

        let OpResult::Done(clones) = session.exec(DuplicateObjectIds {
            ids: vec![img],
            offset: Vec2::new(100.0, 50.0),
        }) else {
            panic!("duplicate ids failed");
        };
        assert_eq!(clones.len(), 1);
        assert!(session.selection().is_empty());
        assert_eq!(
            session
                .document()
                .object(clones[0])
                .unwrap()
                .transform()
                .translation,
            Vec2::new(110.0, 70.0)
        );
        assert!(session.undo());
        assert_eq!(session.document().object_count(), 1);
    }
}
