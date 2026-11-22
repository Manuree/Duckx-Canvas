//! Node connections and image evaluation (ROADMAP 2.7).
//!
//! A [`Connection`] carries data. It is not a visual [`crate::LinkId`].
//! Driven image values are computed here and are never written back into
//! the stored [`crate::Image::asset`].

use std::collections::HashSet;

use crate::data::document::{Document, DocumentError};
use crate::data::nodes::{Connection, SocketDir, SocketKey, find_socket, types_compatible};
use crate::data::payload::Payload;
use crate::{AssetId, ConnectionId, ObjectId};

impl Document {
    pub fn connection(&self, id: ConnectionId) -> Option<Connection> {
        self.connections.get(id).copied()
    }

    pub fn connection_count(&self) -> usize {
        self.connections.len()
    }

    pub fn iter_connections(&self) -> impl Iterator<Item = (ConnectionId, Connection)> + '_ {
        self.connections
            .iter()
            .map(|(id, connection)| (id, *connection))
    }

    /// True when an input socket has at least one connection.
    pub fn is_driven(&self, id: ObjectId, socket: SocketKey) -> bool {
        self.connections
            .iter()
            .any(|(_, connection)| connection.to_object == id && connection.to_socket == socket)
    }

    pub fn can_connect(
        &self,
        from_object: ObjectId,
        from_socket: SocketKey,
        to_object: ObjectId,
        to_socket: SocketKey,
    ) -> bool {
        self.prepare_connection(&Connection {
            from_object,
            from_socket,
            to_object,
            to_socket,
        })
        .is_ok()
    }

    /// Wires `from_socket` into `to_socket`.
    ///
    /// Rejects an unknown socket, a type mismatch, a second connection into
    /// a single input, and any cycle. Chains A → B → C are allowed.
    pub fn connect(
        &mut self,
        from_object: ObjectId,
        from_socket: SocketKey,
        to_object: ObjectId,
        to_socket: SocketKey,
    ) -> Result<ConnectionId, DocumentError> {
        let connection = Connection {
            from_object,
            from_socket,
            to_object,
            to_socket,
        };
        self.prepare_connection(&connection)?;
        let id = self.connections.insert(connection);
        self.invalidate_image(to_object);
        Ok(id)
    }

    /// Removes a wire. The target's stored payload is left as-is.
    pub fn disconnect(&mut self, id: ConnectionId) -> bool {
        let Some(connection) = self.connections.remove(id) else {
            return false;
        };
        self.invalidate_image(connection.to_object);
        true
    }

    /// Replaces the stored image asset when the image input is not driven.
    ///
    /// `asset` must already live in the asset store. A driven image keeps
    /// its stored id and returns [`DocumentError::Driven`].
    pub fn set_image_asset(&mut self, id: ObjectId, asset: AssetId) -> Result<(), DocumentError> {
        if self.objects.get(id).is_none() {
            return Err(DocumentError::MissingObject(id));
        }
        if self.is_driven(id, SocketKey::IMAGE) {
            return Err(DocumentError::Driven(id));
        }
        let payload_id = self.objects.get(id).unwrap().payload();
        let current = match self.payloads.get(payload_id).cloned() {
            Some(Payload::Image(image)) => image,
            Some(_) => return Err(DocumentError::NotImage(id)),
            None => return Err(DocumentError::MissingObject(id)),
        };
        if current.asset == asset {
            return Ok(());
        }
        if !self.assets.retain(asset) {
            return Err(DocumentError::MissingAsset);
        }
        if let Some(Payload::Image(image)) = self.payloads.get_mut(payload_id) {
            image.asset = asset;
        }
        self.assets.release(current.asset);
        self.invalidate_image(id);
        Ok(())
    }

    /// Image value after walking driven inputs.
    ///
    /// The walk covers only this object's upstream chain and caches the
    /// result until a connect, disconnect, or stored-asset edit dirties it.
    pub fn evaluated_image(&mut self, id: ObjectId) -> Option<AssetId> {
        self.eval_image(id, &mut HashSet::new())
    }

    pub(crate) fn restore_connection(&mut self, id: ConnectionId, connection: Connection) -> bool {
        if !self.connections.restore(id, connection) {
            return false;
        }
        self.invalidate_image(connection.to_object);
        true
    }

    pub(crate) fn insert_connection_at(
        &mut self,
        id: ConnectionId,
        connection: Connection,
    ) -> Result<(), DocumentError> {
        self.prepare_connection(&connection)?;
        if !self.connections.insert_at(id, connection) {
            return Err(DocumentError::DuplicateConnection);
        }
        self.invalidate_image(connection.to_object);
        Ok(())
    }

    pub(crate) fn connections_touching(
        &self,
        ids: &HashSet<ObjectId>,
    ) -> Vec<(ConnectionId, Connection)> {
        let mut found: Vec<_> = self
            .connections
            .iter()
            .filter(|(_, connection)| {
                ids.contains(&connection.from_object) || ids.contains(&connection.to_object)
            })
            .map(|(id, connection)| (id, *connection))
            .collect();
        found.sort_by_key(|(id, _)| (id.index(), id.generation()));
        found
    }

    pub(in crate::data) fn detach_connections(&mut self, id: ObjectId) {
        let doomed: Vec<ConnectionId> = self
            .connections
            .iter()
            .filter(|(_, connection)| connection.from_object == id || connection.to_object == id)
            .map(|(connection_id, _)| connection_id)
            .collect();
        let mut dirty = Vec::new();
        for connection_id in doomed {
            if let Some(connection) = self.connections.remove(connection_id) {
                dirty.push(connection.to_object);
            }
        }
        for object in dirty {
            self.invalidate_image(object);
        }
        self.evaluated_images.remove(&id);
    }

    fn prepare_connection(&self, connection: &Connection) -> Result<(), DocumentError> {
        let from_payload = self
            .object_payload(connection.from_object)
            .ok_or(DocumentError::MissingObject(connection.from_object))?;
        let to_payload = self
            .object_payload(connection.to_object)
            .ok_or(DocumentError::MissingObject(connection.to_object))?;
        let from_def = find_socket(&from_payload, connection.from_socket, SocketDir::Out)
            .ok_or(DocumentError::UnknownSocket)?;
        let to_def = find_socket(&to_payload, connection.to_socket, SocketDir::In)
            .ok_or(DocumentError::UnknownSocket)?;
        if !types_compatible(from_def.ty, to_def.ty) {
            return Err(DocumentError::IncompatibleSockets);
        }
        if !to_def.multi && self.is_driven(connection.to_object, connection.to_socket) {
            return Err(DocumentError::InputOccupied);
        }
        if self.reaches(connection.to_object, connection.from_object) {
            return Err(DocumentError::ConnectionCycle);
        }
        Ok(())
    }

    /// True when following wires from `start` reaches `target`, including `start == target`.
    fn reaches(&self, start: ObjectId, target: ObjectId) -> bool {
        let mut pending = vec![start];
        let mut seen = HashSet::new();
        while let Some(id) = pending.pop() {
            if !seen.insert(id) {
                continue;
            }
            if id == target {
                return true;
            }
            for (_, connection) in self.connections.iter() {
                if connection.from_object == id {
                    pending.push(connection.to_object);
                }
            }
        }
        false
    }

    fn eval_image(&mut self, id: ObjectId, stack: &mut HashSet<ObjectId>) -> Option<AssetId> {
        if let Some(value) = self.evaluated_images.get(&id) {
            return Some(*value);
        }
        if !stack.insert(id) {
            return None;
        }
        let stored = match self.object_payload(id) {
            Some(Payload::Image(image)) => Some(image.asset),
            _ => None,
        };
        let driver = self.connections.iter().find_map(|(_, connection)| {
            (connection.to_object == id && connection.to_socket == SocketKey::IMAGE)
                .then_some(connection.from_object)
        });
        let value = if let Some(source) = driver {
            self.eval_image(source, stack)?
        } else {
            stored?
        };
        stack.remove(&id);
        self.evaluated_images.insert(id, value);
        Some(value)
    }

    fn invalidate_image(&mut self, id: ObjectId) {
        let mut pending = vec![id];
        let mut seen = HashSet::new();
        while let Some(current) = pending.pop() {
            if !seen.insert(current) {
                continue;
            }
            self.evaluated_images.remove(&current);
            let next: Vec<ObjectId> = self
                .connections
                .iter()
                .filter(|(_, connection)| connection.from_object == current)
                .map(|(_, connection)| connection.to_object)
                .collect();
            pending.extend(next);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::data::nodes::{SocketDir, SocketType, socket_defs};
    use crate::data::payload::VectorPath;
    use crate::math::Transform2D;

    fn image(doc: &mut Document, name: &str, bytes: &[u8]) -> ObjectId {
        doc.add_image(name, 4.0, 4.0, bytes, Transform2D::IDENTITY, None)
            .unwrap()
    }

    fn stored(doc: &Document, id: ObjectId) -> AssetId {
        match doc.object_payload(id) {
            Some(Payload::Image(image)) => image.asset,
            other => panic!("expected image, got {other:?}"),
        }
    }

    #[test]
    fn every_kind_has_a_fixed_schema() {
        let mut doc = Document::new();
        let rect = doc
            .add_path(
                "box",
                VectorPath::rectangle(2.0, 3.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let photo = image(&mut doc, "photo", b"pixels");
        let rect_defs = socket_defs(&doc.object_payload(rect).unwrap());
        let image_defs = socket_defs(&doc.object_payload(photo).unwrap());
        assert!(rect_defs.iter().any(|def| {
            def.key == SocketKey::WIDTH && def.dir == SocketDir::Out && def.ty == SocketType::Number
        }));
        assert!(image_defs.iter().any(|def| {
            def.key == SocketKey::IMAGE && def.dir == SocketDir::In && def.ty == SocketType::Image
        }));
        assert!(image_defs.iter().any(|def| {
            def.key == SocketKey::IMAGE && def.dir == SocketDir::Out && def.ty == SocketType::Image
        }));
        assert!(
            image_defs
                .iter()
                .any(|def| def.key == SocketKey::WIDTH && def.dir == SocketDir::Out)
        );
        assert!(
            image_defs
                .iter()
                .any(|def| def.key == SocketKey::HEIGHT && def.dir == SocketDir::Out)
        );
    }

    #[test]
    fn image_chain_evaluates_to_the_source_and_keeps_stored_assets() {
        let mut doc = Document::new();
        let a = image(&mut doc, "a", b"asset-a");
        let b = image(&mut doc, "b", b"asset-b");
        let c = image(&mut doc, "c", b"asset-c");
        let asset_a = stored(&doc, a);
        let asset_b = stored(&doc, b);
        let asset_c = stored(&doc, c);
        doc.connect(a, SocketKey::IMAGE, b, SocketKey::IMAGE)
            .unwrap();
        doc.connect(b, SocketKey::IMAGE, c, SocketKey::IMAGE)
            .unwrap();

        assert_eq!(doc.evaluated_image(a), Some(asset_a));
        assert_eq!(doc.evaluated_image(b), Some(asset_a));
        assert_eq!(doc.evaluated_image(c), Some(asset_a));
        assert_eq!(stored(&doc, b), asset_b);
        assert_eq!(stored(&doc, c), asset_c);

        let wire = doc
            .iter_connections()
            .find(|(_, connection)| connection.to_object == b)
            .unwrap()
            .0;
        assert!(doc.disconnect(wire));
        assert_eq!(doc.evaluated_image(b), Some(asset_b));
        assert_eq!(doc.evaluated_image(c), Some(asset_b));
        assert_eq!(stored(&doc, b), asset_b);
    }

    #[test]
    fn connect_rejects_a_type_mismatch_a_second_input_and_a_cycle() {
        let mut doc = Document::new();
        let rect = doc
            .add_path(
                "box",
                VectorPath::rectangle(1.0, 1.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let a = image(&mut doc, "a", b"a");
        let b = image(&mut doc, "b", b"b");
        let c = image(&mut doc, "c", b"c");
        assert_eq!(
            doc.connect(rect, SocketKey::WIDTH, a, SocketKey::IMAGE),
            Err(DocumentError::IncompatibleSockets)
        );
        assert_eq!(
            doc.connect(rect, SocketKey::IMAGE, a, SocketKey::IMAGE),
            Err(DocumentError::UnknownSocket)
        );
        doc.connect(a, SocketKey::IMAGE, b, SocketKey::IMAGE)
            .unwrap();
        assert_eq!(
            doc.connect(c, SocketKey::IMAGE, b, SocketKey::IMAGE),
            Err(DocumentError::InputOccupied)
        );
        doc.connect(b, SocketKey::IMAGE, c, SocketKey::IMAGE)
            .unwrap();
        assert_eq!(
            doc.connect(c, SocketKey::IMAGE, a, SocketKey::IMAGE),
            Err(DocumentError::ConnectionCycle)
        );
        assert_eq!(
            doc.connect(a, SocketKey::IMAGE, a, SocketKey::IMAGE),
            Err(DocumentError::ConnectionCycle)
        );
        assert_eq!(doc.connection_count(), 2);
    }

    #[test]
    fn a_driven_image_refuses_a_stored_edit_and_a_source_edit_propagates() {
        let mut doc = Document::new();
        let a = image(&mut doc, "a", b"asset-a");
        let b = image(&mut doc, "b", b"asset-b");
        let replacement = image(&mut doc, "replacement", b"asset-c");
        let asset_a = stored(&doc, a);
        let asset_b = stored(&doc, b);
        let asset_c = stored(&doc, replacement);
        let ptr = Arc::as_ptr(&doc.asset_bytes(asset_c).unwrap());
        doc.connect(a, SocketKey::IMAGE, b, SocketKey::IMAGE)
            .unwrap();
        assert_eq!(
            doc.set_image_asset(b, asset_c),
            Err(DocumentError::Driven(b))
        );
        assert_eq!(stored(&doc, b), asset_b);
        assert_eq!(doc.evaluated_image(b), Some(asset_a));

        doc.set_image_asset(a, asset_c).unwrap();
        assert_eq!(stored(&doc, a), asset_c);
        assert_eq!(doc.evaluated_image(b), Some(asset_c));
        assert_eq!(Arc::as_ptr(&doc.asset_bytes(asset_c).unwrap()), ptr);
        assert!(doc.asset_bytes(asset_a).is_none());
    }

    #[test]
    fn removing_an_object_drops_its_wires() {
        let mut doc = Document::new();
        let a = image(&mut doc, "a", b"a");
        let b = image(&mut doc, "b", b"b");
        doc.connect(a, SocketKey::IMAGE, b, SocketKey::IMAGE)
            .unwrap();
        assert!(doc.remove_object(a));
        assert_eq!(doc.connection_count(), 0);
        assert_eq!(doc.evaluated_image(b), Some(stored(&doc, b)));
    }
}
