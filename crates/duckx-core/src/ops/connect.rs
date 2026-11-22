//! `node.connect` and `node.disconnect` (ROADMAP 2.7).
//!
//! History stores the wire itself. Evaluated image values are not recorded.

use crate::context::Context;
use crate::data::{Document, SocketKey};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpResult};
use crate::session::Session;
use crate::{ConnectionId, ObjectId};

/// Connects one output socket to one input socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConnectSockets {
    pub from_object: ObjectId,
    pub from_socket: SocketKey,
    pub to_object: ObjectId,
    pub to_socket: SocketKey,
}

impl OneShot for ConnectSockets {
    type Output = ConnectionId;

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        document.can_connect(
            self.from_object,
            self.from_socket,
            self.to_object,
            self.to_socket,
        )
    }

    fn execute(self, session: &mut Session) -> OpResult<ConnectionId> {
        let id = match session.document.connect(
            self.from_object,
            self.from_socket,
            self.to_object,
            self.to_socket,
        ) {
            Ok(id) => id,
            Err(_) => return OpResult::Rejected(crate::ops::OpReject::PollFailed),
        };
        let connection = session.document.connection(id).expect("connection is live");
        session.commit(
            CommittedEdit::Connect,
            vec![ObjectDelta::Connect { id, connection }],
        );
        OpResult::Done(id)
    }
}

/// Removes one connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisconnectSockets {
    pub connection: ConnectionId,
}

impl OneShot for DisconnectSockets {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        document.connection(self.connection).is_some()
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(connection) = session.document.connection(self.connection) else {
            return OpResult::Rejected(crate::ops::OpReject::PollFailed);
        };
        let id = self.connection;
        if !session.document.disconnect(id) {
            return OpResult::Rejected(crate::ops::OpReject::PollFailed);
        }
        session.commit(
            CommittedEdit::Disconnect,
            vec![ObjectDelta::Disconnect { id, connection }],
        );
        OpResult::Done(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::data::Payload;
    use crate::math::Transform2D;
    use crate::ops::{AddObject, NewObject, OpResult};
    use crate::session::Session;

    fn add_image(session: &mut Session, name: &str, bytes: &[u8]) -> ObjectId {
        match session.exec(AddObject {
            name: name.to_string(),
            object: NewObject::Image {
                width: 4.0,
                height: 4.0,
                bytes: bytes.to_vec(),
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("add image failed: {reason:?}"),
        }
    }

    fn stored(session: &Session, id: ObjectId) -> crate::AssetId {
        match session.document().object_payload(id) {
            Some(Payload::Image(image)) => image.asset,
            other => panic!("expected image, got {other:?}"),
        }
    }

    #[test]
    fn undo_connect_restores_the_same_wire_without_copying_pixels() {
        let mut session = Session::new(crate::math::Vec2::new(800.0, 600.0));
        let a = add_image(&mut session, "a", b"asset-a");
        let b = add_image(&mut session, "b", b"asset-b");
        let asset_a = stored(&session, a);
        let asset_b = stored(&session, b);
        let ptr = Arc::as_ptr(&session.document().asset_bytes(asset_a).unwrap());
        let id = match session.exec(ConnectSockets {
            from_object: a,
            from_socket: SocketKey::IMAGE,
            to_object: b,
            to_socket: SocketKey::IMAGE,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("connect failed: {reason:?}"),
        };
        let wire = session.document().connection(id).unwrap();
        assert_eq!(session.history().last_edit(), Some(CommittedEdit::Connect));
        assert_eq!(session.document_mut().evaluated_image(b), Some(asset_a));
        assert_eq!(stored(&session, b), asset_b);

        assert!(session.undo());
        assert!(session.document().connection(id).is_none());
        assert_eq!(session.document_mut().evaluated_image(b), Some(asset_b));

        assert!(session.redo());
        assert_eq!(session.document().connection(id), Some(wire));
        assert_eq!(session.document_mut().evaluated_image(b), Some(asset_a));
        assert_eq!(
            Arc::as_ptr(&session.document().asset_bytes(asset_a).unwrap()),
            ptr
        );
        assert_eq!(session.document().asset_count(), 2);
    }

    fn connect(session: &mut Session, from: ObjectId, to: ObjectId) -> ConnectionId {
        match session.exec(ConnectSockets {
            from_object: from,
            from_socket: SocketKey::IMAGE,
            to_object: to,
            to_socket: SocketKey::IMAGE,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("connect failed: {reason:?}"),
        }
    }

    #[test]
    fn undo_past_a_reused_slot_restores_the_deleted_object_and_wire() {
        let mut session = Session::new(crate::math::Vec2::new(800.0, 600.0));
        let a = add_image(&mut session, "a", b"asset-a");
        let b = add_image(&mut session, "b", b"asset-b");
        let wire = connect(&mut session, a, b);
        session.select_only(a);
        assert!(session.exec(crate::ops::DeleteObjects).is_done());

        let c = add_image(&mut session, "c", b"asset-c");
        let reused_wire = connect(&mut session, c, b);
        assert_eq!(c.index(), a.index());
        assert_eq!(reused_wire.index(), wire.index());

        assert!(session.undo());
        assert!(session.undo());
        assert!(session.undo());
        assert!(session.document().object(a).is_some());
        assert!(session.document().object(c).is_none());
        assert_eq!(
            session
                .document()
                .connection(wire)
                .map(|connection| connection.from_object),
            Some(a)
        );
        let source = stored(&session, a);
        assert_eq!(session.document_mut().evaluated_image(b), Some(source));

        assert!(session.redo());
        assert!(session.redo());
        assert!(session.redo());
        assert!(session.document().object(a).is_none());
        assert!(session.document().object(c).is_some());
        assert_eq!(
            session
                .document()
                .connection(reused_wire)
                .map(|connection| connection.from_object),
            Some(c)
        );
    }

    #[test]
    fn undo_delete_brings_the_wire_back() {
        let mut session = Session::new(crate::math::Vec2::new(800.0, 600.0));
        let a = add_image(&mut session, "a", b"asset-a");
        let b = add_image(&mut session, "b", b"asset-b");
        let wire = match session.exec(ConnectSockets {
            from_object: a,
            from_socket: SocketKey::IMAGE,
            to_object: b,
            to_socket: SocketKey::IMAGE,
        }) {
            OpResult::Done(id) => id,
            OpResult::Rejected(reason) => panic!("connect failed: {reason:?}"),
        };
        session.select_only(b);
        assert!(session.exec(crate::ops::DeleteObjects).is_done());
        assert!(session.document().connection(wire).is_none());
        assert!(session.undo());
        assert_eq!(
            session
                .document()
                .connection(wire)
                .map(|connection| connection.to_object),
            Some(b)
        );
        let source = stored(&session, a);
        assert_eq!(session.document_mut().evaluated_image(b), Some(source));
    }
}
