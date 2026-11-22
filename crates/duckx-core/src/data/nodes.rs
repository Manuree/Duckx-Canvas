//! Static socket schema (ROADMAP 2.7).
//!
//! Every object kind owns a fixed list of sockets. Nothing here draws a
//! socket or answers a UI query; a later `get_socket()` reads this table.

use crate::ObjectId;
use crate::data::payload::Payload;

/// One data wire from an output socket to an input socket.
///
/// The [`crate::ConnectionId`] lives in the document arena, not in this record.
/// This is not a visual [`crate::LinkId`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Connection {
    pub from_object: ObjectId,
    pub from_socket: SocketKey,
    pub to_object: ObjectId,
    pub to_socket: SocketKey,
}

/// Stable socket name. Stored in files as this string, never as an index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SocketKey(&'static str);

impl SocketKey {
    pub const IMAGE: Self = Self("image");
    pub const WIDTH: Self = Self("width");
    pub const HEIGHT: Self = Self("height");
    pub const TEXT: Self = Self("text");
    pub const COLOR: Self = Self("color");

    pub fn as_str(self) -> &'static str {
        self.0
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "image" => Some(Self::IMAGE),
            "width" => Some(Self::WIDTH),
            "height" => Some(Self::HEIGHT),
            "text" => Some(Self::TEXT),
            "color" => Some(Self::COLOR),
            _ => None,
        }
    }
}

/// Value kinds a socket can carry. Compatibility is identity for now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SocketType {
    Number,
    Text,
    Color,
    Image,
    Vec2,
    Bool,
    Path,
    Style,
}

/// Which way data moves through a socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SocketDir {
    In,
    Out,
}

/// One socket declared by an object kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SocketDef {
    pub key: SocketKey,
    pub ty: SocketType,
    pub dir: SocketDir,
    /// When false, a second connection into this input is rejected.
    pub multi: bool,
}

const PATH: &[SocketDef] = &[
    SocketDef {
        key: SocketKey::WIDTH,
        ty: SocketType::Number,
        dir: SocketDir::Out,
        multi: false,
    },
    SocketDef {
        key: SocketKey::HEIGHT,
        ty: SocketType::Number,
        dir: SocketDir::Out,
        multi: false,
    },
];

const TEXT: &[SocketDef] = &[
    SocketDef {
        key: SocketKey::TEXT,
        ty: SocketType::Text,
        dir: SocketDir::In,
        multi: false,
    },
    SocketDef {
        key: SocketKey::TEXT,
        ty: SocketType::Text,
        dir: SocketDir::Out,
        multi: false,
    },
    SocketDef {
        key: SocketKey::COLOR,
        ty: SocketType::Color,
        dir: SocketDir::Out,
        multi: false,
    },
];

const IMAGE: &[SocketDef] = &[
    SocketDef {
        key: SocketKey::IMAGE,
        ty: SocketType::Image,
        dir: SocketDir::In,
        multi: false,
    },
    SocketDef {
        key: SocketKey::IMAGE,
        ty: SocketType::Image,
        dir: SocketDir::Out,
        multi: false,
    },
    SocketDef {
        key: SocketKey::WIDTH,
        ty: SocketType::Number,
        dir: SocketDir::Out,
        multi: false,
    },
    SocketDef {
        key: SocketKey::HEIGHT,
        ty: SocketType::Number,
        dir: SocketDir::Out,
        multi: false,
    },
];

/// Schema for `payload`'s kind. The same for every instance of that kind.
pub fn socket_defs(payload: &Payload) -> &'static [SocketDef] {
    match payload {
        Payload::Path(_) => PATH,
        Payload::Image(_) => IMAGE,
        Payload::Text(_) => TEXT,
    }
}

pub(crate) fn find_socket(
    payload: &Payload,
    key: SocketKey,
    dir: SocketDir,
) -> Option<&'static SocketDef> {
    socket_defs(payload)
        .iter()
        .find(|def| def.key == key && def.dir == dir)
}

/// Two sockets can be wired when their types are the same.
pub fn types_compatible(from: SocketType, to: SocketType) -> bool {
    from == to
}
