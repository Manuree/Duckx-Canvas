//! `node.import_share` — inserts a decoded [`SharedNodeGraph`] centered at a world anchor in one undo step.

use crate::ObjectId;
use crate::context::Context;
use crate::data::{Document, NodeParams, Payload};
use crate::math::{Transform2D, Vec2};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;
use crate::share::SharedNodeGraph;

/// Imports decoded shared nodes, internal parent-child links, group port bindings, and wires
/// centered around `anchor_center` as a single undoable step.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportSharedNodes {
    pub graph: SharedNodeGraph,
    pub anchor_center: Vec2,
}

impl OneShot for ImportSharedNodes {
    type Output = Vec<ObjectId>;

    fn poll(&self, _document: &Document, _context: &Context) -> bool {
        !self.graph.nodes.is_empty()
            && self.anchor_center.x.is_finite()
            && self.anchor_center.y.is_finite()
    }

    fn execute(self, session: &mut Session) -> OpResult<Vec<ObjectId>> {
        let nodes = self.graph.nodes;
        if nodes.is_empty() {
            return OpResult::Rejected(OpReject::PollFailed);
        }

        // Compute visual bounding box over top-level nodes (or all nodes if none are top-level).
        let has_top_level = nodes.iter().any(|n| n.parent.is_none());
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for node in &nodes {
            if has_top_level && node.parent.is_some() {
                continue;
            }
            let x0 = node.position.x;
            let y0 = node.position.y;
            let x1 = x0 + node.payload.width.max(1.0);
            let y1 = y0 + node.payload.height.max(1.0);
            min_x = min_x.min(x0);
            min_y = min_y.min(y0);
            max_x = max_x.max(x1);
            max_y = max_y.max(y1);
        }
        let center = if min_x.is_finite() && max_x.is_finite() && min_y.is_finite() && max_y.is_finite()
        {
            Vec2::new((min_x + max_x) * 0.5, (min_y + max_y) * 0.5)
        } else {
            Vec2::ZERO
        };
        let shift = Vec2::new(
            self.anchor_center.x - center.x,
            self.anchor_center.y - center.y,
        );

        let target_parent = session.isolated_group().filter(|&gid| {
            crate::data::is_group(&session.document, gid)
                || crate::data::is_node_group(&session.document, gid)
        });

        // Pass 1: insert every node with shifted world translation.
        let mut inserted_ids = Vec::with_capacity(nodes.len());
        for node in &nodes {
            let transform = Transform2D {
                translation: Vec2::new(node.position.x + shift.x, node.position.y + shift.y),
                ..Transform2D::IDENTITY
            };
            let parent = if node.parent.is_none() {
                target_parent
            } else {
                None
            };
            match session.document.insert_cloned_with_payload(
                node.name.clone(),
                Payload::Node(node.payload.clone()),
                transform,
                parent,
            ) {
                Ok(id) => inserted_ids.push(id),
                Err(err) => {
                    for id in inserted_ids {
                        session.document.remove_object(id);
                    }
                    return OpResult::Rejected(OpReject::Document(err));
                }
            }
        }

        // Pass 2: apply internal parent-child relationships (e.g. NodeGroup -> members).
        for (idx, node) in nodes.iter().enumerate() {
            if let Some(parent_idx) = node.parent
                && let (Some(&child_id), Some(&parent_id)) =
                    (inserted_ids.get(idx), inserted_ids.get(parent_idx))
            {
                let _ = session.document.set_parent(child_id, Some(parent_id));
            }
        }

        // Pass 3: remap NodeGroup port `member_key` bindings to newly assigned persistent keys.
        for (idx, node) in nodes.iter().enumerate() {
            if node.group_port_members.is_empty() {
                continue;
            }
            let Some(&group_id) = inserted_ids.get(idx) else {
                continue;
            };
            let Some(Payload::Node(mut np)) = session.document.object_payload(group_id) else {
                continue;
            };
            if let NodeParams::NodeGroup(ref mut data) = np.params {
                for &(port_idx, member_idx) in &node.group_port_members {
                    if let Some(port) = data.ports.get_mut(port_idx)
                        && let Some(&member_id) = inserted_ids.get(member_idx)
                        && let Some(member_obj) = session.document.object(member_id)
                    {
                        port.member_key = member_obj.key().to_string();
                    }
                }
            }
            let _ = session
                .document
                .replace_payload(group_id, Payload::Node(np));
        }

        // Pass 4: snapshot final object state (including parent + remapped group port keys) for undo/redo.
        let mut deltas: Vec<ObjectDelta> = inserted_ids
            .iter()
            .filter_map(|&id| {
                let state = session.document.snapshot(id)?;
                Some(ObjectDelta::Add { id, state })
            })
            .collect();

        // Pass 5: connect internal wires and record Connect deltas.
        for conn in &self.graph.connections {
            let (Some(&from_id), Some(&to_id)) = (
                inserted_ids.get(conn.from_node),
                inserted_ids.get(conn.to_node),
            ) else {
                continue;
            };
            if let Ok(conn_id) =
                session
                    .document
                    .connect(from_id, conn.from_socket, to_id, conn.to_socket)
                && let Some(connection) = session.document.connection(conn_id)
            {
                deltas.push(ObjectDelta::Connect {
                    id: conn_id,
                    connection,
                });
            }
        }

        let top_level_ids: Vec<ObjectId> = nodes
            .iter()
            .enumerate()
            .filter_map(|(idx, node)| node.parent.is_none().then_some(inserted_ids[idx]))
            .collect();
        if top_level_ids.is_empty() {
            session.select_set(inserted_ids.iter().copied());
        } else {
            session.select_set(top_level_ids);
        }

        session.commit(CommittedEdit::ObjectPaste, deltas);
        OpResult::Done(inserted_ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{NodeKind, NodePayload, SocketKey};
    use crate::ops::{AddObject, ConnectSockets, GroupNodes, NewObject};
    use crate::share::{ShareEncodeOptions, decode_node_share_code, encode_nodes_share_code};

    #[test]
    fn import_shared_nodes_into_isolated_node_group() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(g1) = session.exec(AddObject {
            name: "G1".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Value)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add g1");
        };
        let OpResult::Done(g2) = session.exec(AddObject {
            name: "G2".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Math)),
            transform: Transform2D {
                translation: Vec2::new(220.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add g2");
        };
        let OpResult::Done(node_group) = session.exec(GroupNodes { ids: vec![g1, g2] }) else {
            panic!("group nodes");
        };

        let OpResult::Done(sa) = session.exec(AddObject {
            name: "SA".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Value)),
            transform: Transform2D {
                translation: Vec2::new(0.0, 200.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add sa");
        };
        let OpResult::Done(sb) = session.exec(AddObject {
            name: "SB".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Math)),
            transform: Transform2D {
                translation: Vec2::new(220.0, 200.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add sb");
        };
        assert!(
            session
                .exec(ConnectSockets {
                    from_object: sa,
                    from_socket: SocketKey::VALUE,
                    to_object: sb,
                    to_socket: SocketKey::A,
                })
                .is_done()
        );
        let encoded = encode_nodes_share_code(
            session.document(),
            &[sa, sb],
            ShareEncodeOptions::default(),
        )
        .unwrap();
        let graph = decode_node_share_code(&encoded.code).unwrap();

        assert!(session.enter_group(node_group));
        let wires_before = session.document().iter_connections().count();
        let OpResult::Done(inserted) = session.exec(ImportSharedNodes {
            graph,
            anchor_center: Vec2::new(110.0, 220.0),
        }) else {
            panic!("import shared nodes");
        };
        assert_eq!(inserted.len(), 2);
        for &id in &inserted {
            assert_eq!(
                session.document().object(id).unwrap().parent(),
                Some(node_group)
            );
        }
        assert_eq!(session.document().iter_connections().count(), wires_before + 1);
        assert!(session.undo());
        assert_eq!(session.document().iter_connections().count(), wires_before);
        assert!(session.document().object(inserted[0]).is_none());
        assert!(session.redo());
        assert_eq!(
            session.document().object(inserted[0]).unwrap().parent(),
            Some(node_group)
        );
        assert_eq!(session.document().iter_connections().count(), wires_before + 1);
    }
}
