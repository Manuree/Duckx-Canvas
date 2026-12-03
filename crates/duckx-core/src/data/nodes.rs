//! Static socket schema (ROADMAP 2.7 / Phase 4 Node System).
//!
//! Every object kind owns a fixed list of sockets. `Document::get_socket()`,
//! `object_outputs()`, and `compatible_inputs()` query this schema table.

use crate::ObjectId;
use crate::data::node_payload::{ChannelMode, MAX_CUSTOM_CHANNELS, NodeParams, VectorXyMode};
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
    pub const IMAGE_A: Self = Self("image_a");
    pub const IMAGE_B: Self = Self("image_b");
    pub const WIDTH: Self = Self("width");
    pub const HEIGHT: Self = Self("height");
    pub const NAME: Self = Self("name");
    pub const TEXT: Self = Self("text");
    pub const COLOR: Self = Self("color");
    pub const AMOUNT: Self = Self("amount");
    pub const IN_BLACK: Self = Self("in_black");
    pub const IN_WHITE: Self = Self("in_white");
    pub const GAMMA: Self = Self("gamma");
    pub const OUT_BLACK: Self = Self("out_black");
    pub const OUT_WHITE: Self = Self("out_white");
    pub const VALUE: Self = Self("value");
    pub const A: Self = Self("a");
    pub const B: Self = Self("b");
    pub const RESULT: Self = Self("result");
    pub const R: Self = Self("r");
    pub const G: Self = Self("g");
    pub const BL: Self = Self("bl");
    pub const ALPHA: Self = Self("alpha");
    pub const HUE: Self = Self("hue");
    pub const SATURATION: Self = Self("saturation");
    pub const LIGHTNESS: Self = Self("lightness");
    pub const THRESHOLD: Self = Self("threshold");
    pub const RADIUS: Self = Self("radius");
    pub const VECTOR: Self = Self("vector");
    pub const X: Self = Self("x");
    pub const Y: Self = Self("y");
    pub const OPACITY: Self = Self("opacity");
    pub const FACTOR: Self = Self("factor");
    pub const VALUES: Self = Self("values");
    pub const SUM: Self = Self("sum");
    pub const INPUT: Self = Self("input");
    pub const ROTATION: Self = Self("rotation");
    pub const SCALE: Self = Self("scale");
    pub const UNIT: Self = Self("unit");
    pub const PPI: Self = Self("ppi");
    pub const BACKGROUND: Self = Self("background");
    pub const PIXELS: Self = Self("pixels");
    pub const RGB: Self = Self("rgb");
    pub const CUSTOM_0: Self = Self("custom_0");
    pub const CUSTOM_1: Self = Self("custom_1");
    pub const CUSTOM_2: Self = Self("custom_2");
    pub const CUSTOM_3: Self = Self("custom_3");
    pub const CUSTOM_4: Self = Self("custom_4");
    pub const CUSTOM_5: Self = Self("custom_5");
    pub const CUSTOM_6: Self = Self("custom_6");
    pub const CUSTOM_7: Self = Self("custom_7");

    pub const CUSTOM_CHANNELS: [SocketKey; MAX_CUSTOM_CHANNELS] = [
        Self::CUSTOM_0,
        Self::CUSTOM_1,
        Self::CUSTOM_2,
        Self::CUSTOM_3,
        Self::CUSTOM_4,
        Self::CUSTOM_5,
        Self::CUSTOM_6,
        Self::CUSTOM_7,
    ];

    pub fn custom_channel_index(self) -> Option<usize> {
        match self.0 {
            "custom_0" => Some(0),
            "custom_1" => Some(1),
            "custom_2" => Some(2),
            "custom_3" => Some(3),
            "custom_4" => Some(4),
            "custom_5" => Some(5),
            "custom_6" => Some(6),
            "custom_7" => Some(7),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        self.0
    }

    pub fn display_label(self) -> &'static str {
        match self.0 {
            "image" => "RGBA",
            "image_a" => "Image A",
            "image_b" => "Image B",
            "width" => "Width",
            "height" => "Height",
            "name" => "Name",
            "text" => "Text",
            "color" => "Color",
            "amount" => "Amount",
            "in_black" => "In Black",
            "in_white" => "In White",
            "gamma" => "Gamma",
            "out_black" => "Out Black",
            "out_white" => "Out White",
            "value" => "Value",
            "a" => "A",
            "b" => "B",
            "result" => "Result",
            "r" => "R",
            "g" => "G",
            "bl" => "B",
            "alpha" => "A",
            "hue" => "Hue",
            "saturation" => "Saturation",
            "lightness" => "Lightness",
            "threshold" => "Threshold",
            "radius" => "Radius",
            "vector" => "Vector(x,y)",
            "x" => "X",
            "y" => "Y",
            "opacity" => "Opacity",
            "factor" => "Factor",
            "values" => "Values",
            "sum" => "Sum",
            "input" => "Input",
            "rotation" => "Rotation",
            "scale" => "Scale",
            "unit" => "Unit",
            "ppi" => "Resolution",
            "background" => "Background",
            "pixels" => "Pixels",
            "rgb" => "RGB",
            "custom_0" => "Alpha 1",
            "custom_1" => "Alpha 2",
            "custom_2" => "Alpha 3",
            "custom_3" => "Alpha 4",
            "custom_4" => "Alpha 5",
            "custom_5" => "Alpha 6",
            "custom_6" => "Alpha 7",
            "custom_7" => "Alpha 8",
            other => other,
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "image" => Some(Self::IMAGE),
            "image_a" => Some(Self::IMAGE_A),
            "image_b" => Some(Self::IMAGE_B),
            "width" => Some(Self::WIDTH),
            "height" => Some(Self::HEIGHT),
            "name" => Some(Self::NAME),
            "text" => Some(Self::TEXT),
            "color" => Some(Self::COLOR),
            "amount" => Some(Self::AMOUNT),
            "in_black" => Some(Self::IN_BLACK),
            "in_white" => Some(Self::IN_WHITE),
            "gamma" => Some(Self::GAMMA),
            "out_black" => Some(Self::OUT_BLACK),
            "out_white" => Some(Self::OUT_WHITE),
            "value" => Some(Self::VALUE),
            "a" => Some(Self::A),
            "b" => Some(Self::B),
            "result" => Some(Self::RESULT),
            "r" => Some(Self::R),
            "g" => Some(Self::G),
            "bl" => Some(Self::BL),
            "alpha" => Some(Self::ALPHA),
            "hue" => Some(Self::HUE),
            "saturation" => Some(Self::SATURATION),
            "lightness" => Some(Self::LIGHTNESS),
            "threshold" => Some(Self::THRESHOLD),
            "radius" => Some(Self::RADIUS),
            "vector" => Some(Self::VECTOR),
            "x" => Some(Self::X),
            "y" => Some(Self::Y),
            "opacity" => Some(Self::OPACITY),
            "factor" => Some(Self::FACTOR),
            "values" => Some(Self::VALUES),
            "sum" => Some(Self::SUM),
            "input" => Some(Self::INPUT),
            "rotation" => Some(Self::ROTATION),
            "scale" => Some(Self::SCALE),
            "unit" => Some(Self::UNIT),
            "ppi" => Some(Self::PPI),
            "background" => Some(Self::BACKGROUND),
            "pixels" => Some(Self::PIXELS),
            "rgb" => Some(Self::RGB),
            "custom_0" => Some(Self::CUSTOM_0),
            "custom_1" => Some(Self::CUSTOM_1),
            "custom_2" => Some(Self::CUSTOM_2),
            "custom_3" => Some(Self::CUSTOM_3),
            "custom_4" => Some(Self::CUSTOM_4),
            "custom_5" => Some(Self::CUSTOM_5),
            "custom_6" => Some(Self::CUSTOM_6),
            "custom_7" => Some(Self::CUSTOM_7),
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
    /// A number input that also accepts an image. The image replaces the
    /// number per pixel: white is full, black and transparent are zero.
    pub mask: bool,
}

const fn s_in(key: SocketKey, ty: SocketType) -> SocketDef {
    SocketDef {
        key,
        ty,
        dir: SocketDir::In,
        multi: false,
        mask: false,
    }
}

const fn s_in_mask(key: SocketKey) -> SocketDef {
    SocketDef {
        key,
        ty: SocketType::Number,
        dir: SocketDir::In,
        multi: false,
        mask: true,
    }
}

const fn s_in_multi(key: SocketKey, ty: SocketType) -> SocketDef {
    SocketDef {
        key,
        ty,
        dir: SocketDir::In,
        multi: true,
        mask: false,
    }
}

const fn s_out(key: SocketKey, ty: SocketType) -> SocketDef {
    SocketDef {
        key,
        ty,
        dir: SocketDir::Out,
        multi: false,
        mask: false,
    }
}

const PATH: &[SocketDef] = &[
    s_out(SocketKey::WIDTH, SocketType::Number),
    s_out(SocketKey::HEIGHT, SocketType::Number),
];

const TEXT: &[SocketDef] = &[
    s_in(SocketKey::TEXT, SocketType::Text),
    s_out(SocketKey::TEXT, SocketType::Text),
    s_out(SocketKey::COLOR, SocketType::Color),
];

/// Image object is source-only: exports pixels plus the file's pixel width, height, and name.
const IMAGE: &[SocketDef] = &[
    s_out(SocketKey::IMAGE, SocketType::Image),
    s_out(SocketKey::WIDTH, SocketType::Number),
    s_out(SocketKey::HEIGHT, SocketType::Number),
    s_out(SocketKey::NAME, SocketType::Text),
];

const NODE_INVERT: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::AMOUNT, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_LEVELS: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::IN_BLACK, SocketType::Number),
    s_in(SocketKey::IN_WHITE, SocketType::Number),
    s_in(SocketKey::GAMMA, SocketType::Number),
    s_in(SocketKey::OUT_BLACK, SocketType::Number),
    s_in(SocketKey::OUT_WHITE, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_IMAGE_OUTPUT: &[SocketDef] = &[s_in(SocketKey::IMAGE, SocketType::Image)];

const NODE_VALUE: &[SocketDef] = &[s_out(SocketKey::VALUE, SocketType::Number)];

const NODE_OUTPUT: &[SocketDef] = &[s_in(SocketKey::INPUT, SocketType::Number)];

const NODE_IMAGE_INPUT: &[SocketDef] = &[
    s_out(SocketKey::IMAGE, SocketType::Image),
    s_out(SocketKey::VECTOR, SocketType::Vec2),
];

const NODE_BLANK: &[SocketDef] = &[
    s_in(SocketKey::WIDTH, SocketType::Number),
    s_in(SocketKey::HEIGHT, SocketType::Number),
    s_in(SocketKey::UNIT, SocketType::Text),
    s_in(SocketKey::PPI, SocketType::Number),
    s_in(SocketKey::BACKGROUND, SocketType::Text),
    s_out(SocketKey::IMAGE, SocketType::Image),
    s_out(SocketKey::WIDTH, SocketType::Number),
    s_out(SocketKey::HEIGHT, SocketType::Number),
    s_out(SocketKey::UNIT, SocketType::Text),
    s_out(SocketKey::PPI, SocketType::Number),
    s_out(SocketKey::BACKGROUND, SocketType::Text),
    s_out(SocketKey::PIXELS, SocketType::Vec2),
];

const NODE_RGB_COLOR: &[SocketDef] = &[
    s_in(SocketKey::R, SocketType::Number),
    s_in(SocketKey::G, SocketType::Number),
    s_in(SocketKey::BL, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_CHANNELS_SEPARATE_ALL: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_out(SocketKey::R, SocketType::Image),
    s_out(SocketKey::G, SocketType::Image),
    s_out(SocketKey::BL, SocketType::Image),
    s_out(SocketKey::ALPHA, SocketType::Image),
    s_out(SocketKey::CUSTOM_0, SocketType::Image),
    s_out(SocketKey::CUSTOM_1, SocketType::Image),
    s_out(SocketKey::CUSTOM_2, SocketType::Image),
    s_out(SocketKey::CUSTOM_3, SocketType::Image),
    s_out(SocketKey::CUSTOM_4, SocketType::Image),
    s_out(SocketKey::CUSTOM_5, SocketType::Image),
    s_out(SocketKey::CUSTOM_6, SocketType::Image),
    s_out(SocketKey::CUSTOM_7, SocketType::Image),
];

const NODE_CHANNELS_COMBINE_ALL: &[SocketDef] = &[
    s_out(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::RGB, SocketType::Image),
    s_in(SocketKey::R, SocketType::Image),
    s_in(SocketKey::G, SocketType::Image),
    s_in(SocketKey::BL, SocketType::Image),
    s_in(SocketKey::ALPHA, SocketType::Image),
    s_in(SocketKey::CUSTOM_0, SocketType::Image),
    s_in(SocketKey::CUSTOM_1, SocketType::Image),
    s_in(SocketKey::CUSTOM_2, SocketType::Image),
    s_in(SocketKey::CUSTOM_3, SocketType::Image),
    s_in(SocketKey::CUSTOM_4, SocketType::Image),
    s_in(SocketKey::CUSTOM_5, SocketType::Image),
    s_in(SocketKey::CUSTOM_6, SocketType::Image),
    s_in(SocketKey::CUSTOM_7, SocketType::Image),
];

const NODE_HSL: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::HUE, SocketType::Number),
    s_in(SocketKey::SATURATION, SocketType::Number),
    s_in(SocketKey::LIGHTNESS, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_THRESHOLD: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::THRESHOLD, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_FILTERS: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::RADIUS, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_RESIZE: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::WIDTH, SocketType::Number),
    s_in(SocketKey::HEIGHT, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_BLENDING: &[SocketDef] = &[
    s_in(SocketKey::IMAGE_A, SocketType::Image),
    s_in(SocketKey::IMAGE_B, SocketType::Image),
    s_in_mask(SocketKey::OPACITY),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_MIX: &[SocketDef] = &[
    s_in(SocketKey::IMAGE_A, SocketType::Image),
    s_in(SocketKey::IMAGE_B, SocketType::Image),
    s_in_mask(SocketKey::FACTOR),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_TRANSFORM: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::X, SocketType::Number),
    s_in(SocketKey::Y, SocketType::Number),
    s_in(SocketKey::ROTATION, SocketType::Number),
    s_in(SocketKey::SCALE, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_MATH: &[SocketDef] = &[
    s_in(SocketKey::A, SocketType::Number),
    s_in(SocketKey::B, SocketType::Number),
    s_out(SocketKey::RESULT, SocketType::Number),
];

const NODE_VECTOR_SEPARATE: &[SocketDef] = &[
    s_in(SocketKey::VECTOR, SocketType::Vec2),
    s_out(SocketKey::X, SocketType::Number),
    s_out(SocketKey::Y, SocketType::Number),
];

const NODE_VECTOR_COMBINE: &[SocketDef] = &[
    s_in(SocketKey::X, SocketType::Number),
    s_in(SocketKey::Y, SocketType::Number),
    s_out(SocketKey::VECTOR, SocketType::Vec2),
];

const NODE_SUM: &[SocketDef] = &[
    s_in_multi(SocketKey::VALUES, SocketType::Number),
    s_out(SocketKey::SUM, SocketType::Number),
];

const NODE_LOGIC: &[SocketDef] = &[
    s_in(SocketKey::A, SocketType::Bool),
    s_in(SocketKey::B, SocketType::Bool),
    s_out(SocketKey::RESULT, SocketType::Bool),
];

const NODE_GROUP: &[SocketDef] = &[
    s_in(SocketKey::NAME, SocketType::Text),
    s_in(SocketKey::VALUE, SocketType::Number),
    s_out(SocketKey::NAME, SocketType::Text),
    s_out(SocketKey::VALUE, SocketType::Number),
];

/// Schema for `payload`'s kind.
pub fn socket_defs(payload: &Payload) -> &'static [SocketDef] {
    match payload {
        Payload::Path(_) | Payload::Draw(_) | Payload::Line(_) | Payload::ComicGrid(_) => PATH,
        Payload::Image(_) => IMAGE,
        Payload::Text(_)
        | Payload::CodeBlock(_)
        | Payload::Markdown(_)
        | Payload::Bookmark(_)
        | Payload::TodoList(_)
        | Payload::ScheduledTasks(_)
        | Payload::CopyFiles(_)
        | Payload::AsciiArtboard(_) => TEXT,
        Payload::Frame(_) | Payload::Group(_) | Payload::Svg(_) => &[],
        Payload::Node(node) => node_socket_defs(&node.params),
    }
}

/// Schema for a specific [`NodeParams`] configuration.
pub fn node_socket_defs(params: &NodeParams) -> &'static [SocketDef] {
    match params {
        NodeParams::Invert { .. } => NODE_INVERT,
        NodeParams::Levels { .. } => NODE_LEVELS,
        NodeParams::ImageOutput(_) => NODE_IMAGE_OUTPUT,
        NodeParams::Value { .. } => NODE_VALUE,
        NodeParams::Output => NODE_OUTPUT,
        NodeParams::ImageInput { .. } => NODE_IMAGE_INPUT,
        NodeParams::Blank { .. } => NODE_BLANK,
        NodeParams::RgbColor { .. } => NODE_RGB_COLOR,
        NodeParams::Channels {
            mode,
            custom_channels,
        } => {
            let extra = custom_channels.len().min(MAX_CUSTOM_CHANNELS);
            match mode {
                ChannelMode::Separate => &NODE_CHANNELS_SEPARATE_ALL[..5 + extra],
                ChannelMode::Combine => &NODE_CHANNELS_COMBINE_ALL[..6 + extra],
            }
        }
        NodeParams::Hsl { .. } => NODE_HSL,
        NodeParams::Threshold { .. } => NODE_THRESHOLD,
        NodeParams::Filters { .. } => NODE_FILTERS,
        NodeParams::ResizeImage { .. } => NODE_RESIZE,
        NodeParams::BlendingEffect { .. } => NODE_BLENDING,
        NodeParams::Mix { .. } => NODE_MIX,
        NodeParams::Transform { .. } => NODE_TRANSFORM,
        NodeParams::Math { .. } => NODE_MATH,
        NodeParams::VectorXy { mode, .. } => match mode {
            VectorXyMode::Separate => NODE_VECTOR_SEPARATE,
            VectorXyMode::Combine => NODE_VECTOR_COMBINE,
        },
        NodeParams::Sum => NODE_SUM,
        NodeParams::Logic { .. } => NODE_LOGIC,
        NodeParams::NodeGroup => NODE_GROUP,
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
///
/// Mask inputs are the exception: see [`input_accepts`].
pub fn types_compatible(from: SocketType, to: SocketType) -> bool {
    from == to
}

/// True when an output of type `from` may drive `to`.
///
/// A mask input stays a number for sliders and value wires, and also accepts
/// an image used as a per-pixel mask.
pub fn input_accepts(from: SocketType, to: &SocketDef) -> bool {
    if from == to.ty {
        return true;
    }
    to.mask && from == SocketType::Image && to.ty == SocketType::Number
}
