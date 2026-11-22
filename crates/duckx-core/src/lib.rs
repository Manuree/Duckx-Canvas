//! Headless canvas engine for Duckx Canvas.
//!
//! No GPUI, window, or input-device dependency. UI crates dispatch operators
//! and read this data; they do not mutate a document directly.
//!
//! Slices land in `ROADMAP.md` Phase 2. This crate currently contains slices
//! 2.1 (generational ids), 2.2 (document, payloads, asset store), 2.3
//! (editing context and session), 2.4 (one-shot and modal operators), 2.5
//! (per-object undo/redo), 2.6 (spatial index), 2.7 (socket schema and
//! connections), 2.8 (`.duckx` package), and 2.9 (legacy v4 import).

pub mod context;
pub mod data;
pub mod id;
pub mod io;
pub mod legacy;
pub mod math;
pub mod ops;
pub mod session;

pub use context::{Context, EditorMode, Selection, ToolKind, Viewport};
pub use data::{
    AssetStore, Connection, Document, DocumentError, Image, Object, PathPoint, Payload, Rgba,
    SocketDef, SocketDir, SocketKey, SocketType, Text, TextAlign, VectorPath, content_digest,
    socket_defs, types_compatible,
};
pub use id::{Arena, AssetId, ConnectionId, GenerationalId, LinkId, ObjectId, PayloadId};
pub use io::{IoError, load_duckx, save_duckx};
pub use legacy::{LegacyImport, SkipReason, SkippedObject, load_legacy_v4};
pub use math::{Aabb, Affine2, Transform2D, Vec2};
pub use ops::{
    AddObject, CommittedEdit, ConnectSockets, DeleteObjects, DisconnectSockets, DuplicateObjects,
    HandleKeys, History, ModalKind, NewObject, OneShot, OpReject, OpResult, ReorderSelection,
    ResizeHandle, SetPath, SetText, StackMove,
};
pub use session::Session;
