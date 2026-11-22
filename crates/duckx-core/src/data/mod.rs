//! Document data: objects, payloads, assets, and node sockets.

mod asset;
mod document;
mod graph;
mod nodes;
mod object;
mod payload;
mod spatial;
mod state;

pub use asset::{AssetStore, content_digest};
pub use document::{Document, DocumentError};
pub use nodes::{
    Connection, SocketDef, SocketDir, SocketKey, SocketType, socket_defs, types_compatible,
};
pub use object::Object;
pub use payload::{Image, PathPoint, Payload, Rgba, Text, TextAlign, VectorPath};
pub(crate) use state::ObjectState;
