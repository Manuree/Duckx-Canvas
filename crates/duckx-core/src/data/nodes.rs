//! Static socket schema (ROADMAP 2.7 / Phase 4 Node System).
//!
//! Every object kind owns a fixed list of sockets. `Document::get_socket()`,
//! `object_outputs()`, and `compatible_inputs()` query this schema table.

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use crate::ObjectId;
use crate::data::math_nodes::MapRangeInterpolation;
use crate::data::node_payload::{
    ChannelMode, MAX_BLEND_LAYERS, MAX_CUSTOM_CHANNELS, NodeParams, VectorXyMode,
};
use crate::data::payload::Payload;
use crate::data::text_nodes::MAX_TEMPLATE_SLOTS;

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
    pub const OUT_W: Self = Self("out_w");
    pub const OUT_H: Self = Self("out_h");
    pub const NAME: Self = Self("name");
    pub const TEXT: Self = Self("text");
    pub const PATH: Self = Self("path");
    pub const COLOR: Self = Self("color");
    pub const FILL: Self = Self("fill");
    pub const STROKE: Self = Self("stroke");
    pub const AMOUNT: Self = Self("amount");
    pub const IN_BLACK: Self = Self("in_black");
    pub const IN_WHITE: Self = Self("in_white");
    pub const GAMMA: Self = Self("gamma");
    pub const OUT_BLACK: Self = Self("out_black");
    pub const OUT_WHITE: Self = Self("out_white");
    pub const VALUE: Self = Self("value");
    pub const A: Self = Self("a");
    pub const B: Self = Self("b");
    pub const C: Self = Self("c");
    pub const D: Self = Self("d");
    pub const E: Self = Self("e");
    pub const F: Self = Self("f");
    pub const H: Self = Self("h");
    pub const VECTOR_A: Self = Self("vec_a");
    pub const VECTOR_B: Self = Self("vec_b");
    pub const VECTOR_C: Self = Self("vec_c");
    pub const FROM_MIN: Self = Self("from_min");
    pub const FROM_MAX: Self = Self("from_max");
    pub const TO_MIN: Self = Self("to_min");
    pub const TO_MAX: Self = Self("to_max");
    pub const STEPS: Self = Self("steps");
    pub const MIN: Self = Self("min");
    pub const MAX: Self = Self("max");
    pub const RESULT: Self = Self("result");
    pub const CONDITION: Self = Self("condition");
    pub const TRUE: Self = Self("true");
    pub const FALSE: Self = Self("false");
    pub const EPSILON: Self = Self("epsilon");
    pub const R: Self = Self("r");
    pub const G: Self = Self("g");
    pub const BL: Self = Self("bl");
    pub const ALPHA: Self = Self("alpha");
    pub const HUE: Self = Self("hue");
    pub const SATURATION: Self = Self("saturation");
    pub const LIGHTNESS: Self = Self("lightness");
    pub const THRESHOLD: Self = Self("threshold");
    pub const RADIUS: Self = Self("radius");
    pub const DEPTH: Self = Self("depth");
    pub const FOCUS: Self = Self("focus");
    pub const SIZE: Self = Self("size");
    pub const VECTOR: Self = Self("vector");
    pub const X: Self = Self("x");
    pub const Y: Self = Self("y");
    pub const OPACITY: Self = Self("opacity");
    pub const FACTOR: Self = Self("factor");
    pub const VALUES: Self = Self("values");
    pub const SUM: Self = Self("sum");
    pub const INPUT: Self = Self("input");
    pub const OUTPUT: Self = Self("output");
    pub const PROMPT: Self = Self("prompt");
    pub const SYSTEM: Self = Self("system");
    pub const SVG: Self = Self("svg");
    pub const FILE: Self = Self("file");
    pub const ANY: Self = Self("any");
    // Text node sockets
    pub const DECIMALS: Self = Self("decimals");
    pub const FALLBACK: Self = Self("fallback");
    pub const VALID: Self = Self("valid");
    pub const TEXTS: Self = Self("texts");
    pub const DELIMITER: Self = Self("delimiter");
    pub const TEMPLATE: Self = Self("template");
    pub const FIND: Self = Self("find");
    pub const REPLACE: Self = Self("replace");
    pub const COUNT: Self = Self("count");
    pub const START: Self = Self("start");
    pub const LENGTH: Self = Self("length");
    pub const INDEX: Self = Self("index");
    pub const PATTERN: Self = Self("pattern");
    pub const FOUND: Self = Self("found");
    pub const CHARS: Self = Self("chars");
    pub const WORDS: Self = Self("words");
    pub const LINES: Self = Self("lines");
    pub const EMPTY: Self = Self("empty");
    pub const ARTBOARD: Self = Self("artboard");
    pub const ROTATION: Self = Self("rotation");
    pub const SCALE: Self = Self("scale");
    pub const COLUMNS: Self = Self("columns");
    pub const ROWS: Self = Self("rows");
    pub const OFFSET_X: Self = Self("offset_x");
    pub const OFFSET_Y: Self = Self("offset_y");
    pub const SEED: Self = Self("seed");
    pub const Z: Self = Self("z");
    pub const OCTAVES: Self = Self("octaves");
    pub const PERSISTENCE: Self = Self("persistence");
    pub const LACUNARITY: Self = Self("lacunarity");
    pub const WARP_STRENGTH: Self = Self("warp_strength");
    pub const CONTRAST: Self = Self("contrast");
    pub const BRIGHTNESS: Self = Self("brightness");
    pub const UNIT: Self = Self("unit");
    pub const PPI: Self = Self("ppi");
    pub const BACKGROUND: Self = Self("background");
    pub const PIXELS: Self = Self("pixels");
    pub const RGB: Self = Self("rgb");
    pub const BW: Self = Self("bw");
    pub const SIMILARITY: Self = Self("similarity");
    pub const SMOOTHNESS: Self = Self("smoothness");
    pub const SPILL: Self = Self("spill");
    pub const CLIP_BLACK: Self = Self("clip_black");
    pub const CLIP_WHITE: Self = Self("clip_white");
    pub const CHOKE: Self = Self("choke");
    pub const FEATHER: Self = Self("feather");
    pub const INVERT_MATTE: Self = Self("invert_matte");
    pub const OBJECT: Self = Self("object");
    // Photo editing sockets
    pub const STRENGTH: Self = Self("strength");
    pub const EXPOSURE: Self = Self("exposure");
    pub const HIGHLIGHTS: Self = Self("highlights");
    pub const SHADOWS: Self = Self("shadows");
    pub const WHITES: Self = Self("whites");
    pub const BLACKS: Self = Self("blacks");
    pub const TEMPERATURE: Self = Self("temperature");
    pub const TINT: Self = Self("tint");
    pub const VIBRANCE: Self = Self("vibrance");
    pub const TEXTURE: Self = Self("texture");
    pub const CLARITY: Self = Self("clarity");
    pub const DEHAZE: Self = Self("dehaze");
    pub const MIDPOINT: Self = Self("midpoint");
    pub const ROUNDNESS: Self = Self("roundness");
    pub const CENTER_X: Self = Self("center_x");
    pub const CENTER_Y: Self = Self("center_y");
    pub const ROUGHNESS: Self = Self("roughness");
    pub const SPREAD: Self = Self("spread");
    pub const HALATION: Self = Self("halation");
    pub const DETAIL: Self = Self("detail");
    pub const MASKING: Self = Self("masking");
    pub const LUMINANCE_NR: Self = Self("luminance_nr");
    pub const COLOR_NR: Self = Self("color_nr");
    pub const INTENSITY: Self = Self("intensity");
    pub const STRAIGHTEN: Self = Self("straighten");
    pub const DISTORTION: Self = Self("distortion");
    pub const CHROMATIC_ABERRATION: Self = Self("chromatic_aberration");
    pub const VERTICAL: Self = Self("vertical");
    pub const HORIZONTAL: Self = Self("horizontal");
    pub const TOLERANCE: Self = Self("tolerance");
    pub const SOFTNESS: Self = Self("softness");
    pub const BLENDING: Self = Self("blending");
    pub const BALANCE: Self = Self("balance");
    pub const CUSTOM_0: Self = Self("custom_0");
    pub const CUSTOM_1: Self = Self("custom_1");
    pub const CUSTOM_2: Self = Self("custom_2");
    pub const CUSTOM_3: Self = Self("custom_3");
    pub const CUSTOM_4: Self = Self("custom_4");
    pub const CUSTOM_5: Self = Self("custom_5");
    pub const CUSTOM_6: Self = Self("custom_6");
    pub const CUSTOM_7: Self = Self("custom_7");
    pub const LAYER_1: Self = Self("layer_1");
    pub const LAYER_2: Self = Self("layer_2");
    pub const LAYER_3: Self = Self("layer_3");
    pub const LAYER_4: Self = Self("layer_4");
    pub const LAYER_5: Self = Self("layer_5");
    pub const LAYER_6: Self = Self("layer_6");
    pub const LAYER_7: Self = Self("layer_7");
    pub const OPACITY_0: Self = Self("opacity_0");
    pub const OPACITY_1: Self = Self("opacity_1");
    pub const OPACITY_2: Self = Self("opacity_2");
    pub const OPACITY_3: Self = Self("opacity_3");
    pub const OPACITY_4: Self = Self("opacity_4");
    pub const OPACITY_5: Self = Self("opacity_5");
    pub const OPACITY_6: Self = Self("opacity_6");
    pub const OPACITY_7: Self = Self("opacity_7");
    pub const COLOR_1: Self = Self("color_1");
    pub const COLOR_2: Self = Self("color_2");
    pub const COLOR_3: Self = Self("color_3");
    pub const COLOR_4: Self = Self("color_4");
    pub const COLOR_5: Self = Self("color_5");
    pub const COLOR_6: Self = Self("color_6");
    pub const COLOR_7: Self = Self("color_7");
    pub const COLOR_8: Self = Self("color_8");
    pub const COLOR_9: Self = Self("color_9");
    pub const COLOR_10: Self = Self("color_10");
    pub const COLOR_11: Self = Self("color_11");
    pub const COLOR_12: Self = Self("color_12");
    pub const COLOR_13: Self = Self("color_13");
    pub const COLOR_14: Self = Self("color_14");
    pub const COLOR_15: Self = Self("color_15");
    pub const COLOR_16: Self = Self("color_16");

    pub const PALETTE_COLORS: [SocketKey; 16] = [
        Self::COLOR_1,
        Self::COLOR_2,
        Self::COLOR_3,
        Self::COLOR_4,
        Self::COLOR_5,
        Self::COLOR_6,
        Self::COLOR_7,
        Self::COLOR_8,
        Self::COLOR_9,
        Self::COLOR_10,
        Self::COLOR_11,
        Self::COLOR_12,
        Self::COLOR_13,
        Self::COLOR_14,
        Self::COLOR_15,
        Self::COLOR_16,
    ];

    pub const TEMPLATE_SLOTS: [SocketKey; MAX_TEMPLATE_SLOTS] = [
        Self::A,
        Self::B,
        Self::C,
        Self::D,
        Self::E,
        Self::F,
        Self::G,
        Self::H,
    ];

    pub fn template_slot_index(self) -> Option<usize> {
        match self.0 {
            "a" => Some(0),
            "b" => Some(1),
            "c" => Some(2),
            "d" => Some(3),
            "e" => Some(4),
            "f" => Some(5),
            "g" => Some(6),
            "h" => Some(7),
            _ => None,
        }
    }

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

    pub const BLEND_LAYER_IMAGES: [SocketKey; MAX_BLEND_LAYERS] = [
        Self::IMAGE_A,
        Self::IMAGE_B,
        Self::LAYER_2,
        Self::LAYER_3,
        Self::LAYER_4,
        Self::LAYER_5,
        Self::LAYER_6,
        Self::LAYER_7,
    ];

    pub const BLEND_LAYER_OPACITIES: [SocketKey; MAX_BLEND_LAYERS] = [
        Self::OPACITY_0,
        Self::OPACITY,
        Self::OPACITY_2,
        Self::OPACITY_3,
        Self::OPACITY_4,
        Self::OPACITY_5,
        Self::OPACITY_6,
        Self::OPACITY_7,
    ];

    pub fn blend_layer_image_index(self) -> Option<usize> {
        match self.0 {
            "image_a" => Some(0),
            "image_b" => Some(1),
            "layer_2" => Some(2),
            "layer_3" => Some(3),
            "layer_4" => Some(4),
            "layer_5" => Some(5),
            "layer_6" => Some(6),
            "layer_7" => Some(7),
            _ => None,
        }
    }

    pub fn blend_layer_opacity_index(self) -> Option<usize> {
        match self.0 {
            "opacity_0" => Some(0),
            "opacity" => Some(1),
            "opacity_2" => Some(2),
            "opacity_3" => Some(3),
            "opacity_4" => Some(4),
            "opacity_5" => Some(5),
            "opacity_6" => Some(6),
            "opacity_7" => Some(7),
            _ => None,
        }
    }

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

    pub fn palette_color_index(self) -> Option<usize> {
        match self.0 {
            "color_1" => Some(0),
            "color_2" => Some(1),
            "color_3" => Some(2),
            "color_4" => Some(3),
            "color_5" => Some(4),
            "color_6" => Some(5),
            "color_7" => Some(6),
            "color_8" => Some(7),
            "color_9" => Some(8),
            "color_10" => Some(9),
            "color_11" => Some(10),
            "color_12" => Some(11),
            "color_13" => Some(12),
            "color_14" => Some(13),
            "color_15" => Some(14),
            "color_16" => Some(15),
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
            "out_w" => "New W",
            "out_h" => "New H",
            "name" => "Name",
            "text" => "Text",
            "path" => "Path",
            "color" => "Color",
            "fill" => "Fill",
            "stroke" => "Stroke",
            "amount" => "Amount",
            "in_black" => "In Black",
            "in_white" => "In White",
            "gamma" => "Gamma",
            "out_black" => "Out Black",
            "out_white" => "Out White",
            "value" => "Value",
            "a" => "A",
            "b" => "B",
            "c" => "C",
            "d" => "D",
            "e" => "E",
            "f" => "F",
            "h" => "H",
            "vec_a" => "Vector A",
            "vec_b" => "Vector B",
            "vec_c" => "Vector C",
            "from_min" => "From Min",
            "from_max" => "From Max",
            "to_min" => "To Min",
            "to_max" => "To Max",
            "steps" => "Steps",
            "min" => "Min",
            "max" => "Max",
            "result" => "Result",
            "condition" => "Condition",
            "true" => "True",
            "false" => "False",
            "epsilon" => "Epsilon",
            "r" => "R",
            "g" => "G",
            "bl" => "B",
            "alpha" => "A",
            "hue" => "Hue",
            "saturation" => "Saturation",
            "lightness" => "Lightness",
            "threshold" => "Threshold",
            "radius" => "Radius",
            "depth" => "Depth",
            "focus" => "Focus",
            "size" => "Size",
            "vector" => "Vector(x,y)",
            "x" => "X",
            "y" => "Y",
            "opacity" => "Opacity",
            "factor" => "Factor",
            "values" => "Values",
            "sum" => "Sum",
            "input" => "Input",
            "output" => "Output",
            "rotation" => "Rotation",
            "scale" => "Scale",
            "columns" => "Columns",
            "rows" => "Rows",
            "offset_x" => "Offset X",
            "offset_y" => "Offset Y",
            "seed" => "Seed",
            "z" => "Z",
            "octaves" => "Octaves",
            "persistence" => "Persistence",
            "lacunarity" => "Lacunarity",
            "warp_strength" => "Warp Strength",
            "contrast" => "Contrast",
            "brightness" => "Brightness",
            "unit" => "Unit",
            "ppi" => "Resolution",
            "background" => "Background",
            "pixels" => "Pixels",
            "rgb" => "RGB",
            "bw" => "BW",
            "similarity" => "Similarity",
            "smoothness" => "Smoothness",
            "spill" => "Spill",
            "clip_black" => "Clip Black",
            "clip_white" => "Clip White",
            "choke" => "Choke",
            "feather" => "Feather",
            "invert_matte" => "Invert",
            "object" => "Object",
            "strength" => "Strength",
            "exposure" => "Exposure",
            "highlights" => "Highlights",
            "shadows" => "Shadows",
            "whites" => "Whites",
            "blacks" => "Blacks",
            "temperature" => "Temp",
            "tint" => "Tint",
            "vibrance" => "Vibrance",
            "texture" => "Texture",
            "clarity" => "Clarity",
            "dehaze" => "Dehaze",
            "midpoint" => "Midpoint",
            "roundness" => "Roundness",
            "center_x" => "Center X",
            "center_y" => "Center Y",
            "roughness" => "Roughness",
            "spread" => "Spread",
            "halation" => "Halation",
            "detail" => "Detail",
            "masking" => "Masking",
            "luminance_nr" => "Luminance",
            "color_nr" => "Color",
            "intensity" => "Intensity",
            "straighten" => "Straighten",
            "distortion" => "Distortion",
            "chromatic_aberration" => "CA",
            "vertical" => "Vertical",
            "horizontal" => "Horizontal",
            "tolerance" => "Tolerance",
            "softness" => "Softness",
            "blending" => "Blending",
            "balance" => "Balance",
            "custom_0" => "Alpha 1",
            "custom_1" => "Alpha 2",
            "custom_2" => "Alpha 3",
            "custom_3" => "Alpha 4",
            "custom_4" => "Alpha 5",
            "custom_5" => "Alpha 6",
            "custom_6" => "Alpha 7",
            "custom_7" => "Alpha 8",
            "layer_1" => "Layer 2",
            "layer_2" => "Layer 3",
            "layer_3" => "Layer 4",
            "layer_4" => "Layer 5",
            "layer_5" => "Layer 6",
            "layer_6" => "Layer 7",
            "layer_7" => "Layer 8",
            "opacity_0" => "Layer 1 Opacity",
            "opacity_1" => "Layer 2 Opacity",
            "opacity_2" => "Layer 3 Opacity",
            "opacity_3" => "Layer 4 Opacity",
            "opacity_4" => "Layer 5 Opacity",
            "opacity_5" => "Layer 6 Opacity",
            "opacity_6" => "Layer 7 Opacity",
            "opacity_7" => "Layer 8 Opacity",
            "color_1" => "Color 1",
            "color_2" => "Color 2",
            "color_3" => "Color 3",
            "color_4" => "Color 4",
            "color_5" => "Color 5",
            "color_6" => "Color 6",
            "color_7" => "Color 7",
            "color_8" => "Color 8",
            "color_9" => "Color 9",
            "color_10" => "Color 10",
            "color_11" => "Color 11",
            "color_12" => "Color 12",
            "color_13" => "Color 13",
            "color_14" => "Color 14",
            "color_15" => "Color 15",
            "prompt" => "Prompt",
            "system" => "System",
            "svg" => "SVG",
            "file" => "File",
            "any" => "Any",
            "decimals" => "Decimals",
            "fallback" => "Fallback",
            "valid" => "Valid",
            "texts" => "Texts",
            "delimiter" => "Delimiter",
            "template" => "Template",
            "find" => "Find",
            "replace" => "Replace",
            "count" => "Count",
            "start" => "Start",
            "length" => "Length",
            "index" => "Index",
            "pattern" => "Pattern",
            "found" => "Found",
            "chars" => "Chars",
            "words" => "Words",
            "lines" => "Lines",
            "empty" => "Empty",
            "artboard" => "Artboard",
            "color_16" => "Color 16",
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
            "out_w" => Some(Self::OUT_W),
            "out_h" => Some(Self::OUT_H),
            "name" => Some(Self::NAME),
            "text" => Some(Self::TEXT),
            "path" => Some(Self::PATH),
            "color" => Some(Self::COLOR),
            "fill" => Some(Self::FILL),
            "stroke" => Some(Self::STROKE),
            "amount" => Some(Self::AMOUNT),
            "in_black" => Some(Self::IN_BLACK),
            "in_white" => Some(Self::IN_WHITE),
            "gamma" => Some(Self::GAMMA),
            "out_black" => Some(Self::OUT_BLACK),
            "out_white" => Some(Self::OUT_WHITE),
            "value" => Some(Self::VALUE),
            "a" => Some(Self::A),
            "b" => Some(Self::B),
            "c" => Some(Self::C),
            "d" => Some(Self::D),
            "e" => Some(Self::E),
            "f" => Some(Self::F),
            "h" => Some(Self::H),
            "vec_a" => Some(Self::VECTOR_A),
            "vec_b" => Some(Self::VECTOR_B),
            "vec_c" => Some(Self::VECTOR_C),
            "from_min" => Some(Self::FROM_MIN),
            "from_max" => Some(Self::FROM_MAX),
            "to_min" => Some(Self::TO_MIN),
            "to_max" => Some(Self::TO_MAX),
            "steps" => Some(Self::STEPS),
            "min" => Some(Self::MIN),
            "max" => Some(Self::MAX),
            "result" => Some(Self::RESULT),
            "condition" => Some(Self::CONDITION),
            "true" => Some(Self::TRUE),
            "false" => Some(Self::FALSE),
            "epsilon" => Some(Self::EPSILON),
            "r" => Some(Self::R),
            "g" => Some(Self::G),
            "bl" => Some(Self::BL),
            "alpha" => Some(Self::ALPHA),
            "hue" => Some(Self::HUE),
            "saturation" => Some(Self::SATURATION),
            "lightness" => Some(Self::LIGHTNESS),
            "threshold" => Some(Self::THRESHOLD),
            "radius" => Some(Self::RADIUS),
            "depth" => Some(Self::DEPTH),
            "focus" => Some(Self::FOCUS),
            "size" => Some(Self::SIZE),
            "vector" => Some(Self::VECTOR),
            "x" => Some(Self::X),
            "y" => Some(Self::Y),
            "opacity" => Some(Self::OPACITY),
            "factor" => Some(Self::FACTOR),
            "values" => Some(Self::VALUES),
            "sum" => Some(Self::SUM),
            "input" => Some(Self::INPUT),
            "output" => Some(Self::OUTPUT),
            "rotation" => Some(Self::ROTATION),
            "scale" => Some(Self::SCALE),
            "columns" => Some(Self::COLUMNS),
            "rows" => Some(Self::ROWS),
            "offset_x" => Some(Self::OFFSET_X),
            "offset_y" => Some(Self::OFFSET_Y),
            "seed" => Some(Self::SEED),
            "z" => Some(Self::Z),
            "octaves" => Some(Self::OCTAVES),
            "persistence" => Some(Self::PERSISTENCE),
            "lacunarity" => Some(Self::LACUNARITY),
            "warp_strength" => Some(Self::WARP_STRENGTH),
            "contrast" => Some(Self::CONTRAST),
            "brightness" => Some(Self::BRIGHTNESS),
            "unit" => Some(Self::UNIT),
            "ppi" => Some(Self::PPI),
            "background" => Some(Self::BACKGROUND),
            "pixels" => Some(Self::PIXELS),
            "rgb" => Some(Self::RGB),
            "bw" => Some(Self::BW),
            "similarity" => Some(Self::SIMILARITY),
            "smoothness" => Some(Self::SMOOTHNESS),
            "spill" => Some(Self::SPILL),
            "clip_black" => Some(Self::CLIP_BLACK),
            "clip_white" => Some(Self::CLIP_WHITE),
            "choke" => Some(Self::CHOKE),
            "feather" => Some(Self::FEATHER),
            "invert_matte" => Some(Self::INVERT_MATTE),
            "object" => Some(Self::OBJECT),
            "strength" => Some(Self::STRENGTH),
            "exposure" => Some(Self::EXPOSURE),
            "highlights" => Some(Self::HIGHLIGHTS),
            "shadows" => Some(Self::SHADOWS),
            "whites" => Some(Self::WHITES),
            "blacks" => Some(Self::BLACKS),
            "temperature" => Some(Self::TEMPERATURE),
            "tint" => Some(Self::TINT),
            "vibrance" => Some(Self::VIBRANCE),
            "texture" => Some(Self::TEXTURE),
            "clarity" => Some(Self::CLARITY),
            "dehaze" => Some(Self::DEHAZE),
            "midpoint" => Some(Self::MIDPOINT),
            "roundness" => Some(Self::ROUNDNESS),
            "center_x" => Some(Self::CENTER_X),
            "center_y" => Some(Self::CENTER_Y),
            "roughness" => Some(Self::ROUGHNESS),
            "spread" => Some(Self::SPREAD),
            "halation" => Some(Self::HALATION),
            "detail" => Some(Self::DETAIL),
            "masking" => Some(Self::MASKING),
            "luminance_nr" => Some(Self::LUMINANCE_NR),
            "color_nr" => Some(Self::COLOR_NR),
            "intensity" => Some(Self::INTENSITY),
            "straighten" => Some(Self::STRAIGHTEN),
            "distortion" => Some(Self::DISTORTION),
            "chromatic_aberration" => Some(Self::CHROMATIC_ABERRATION),
            "vertical" => Some(Self::VERTICAL),
            "horizontal" => Some(Self::HORIZONTAL),
            "tolerance" => Some(Self::TOLERANCE),
            "softness" => Some(Self::SOFTNESS),
            "blending" => Some(Self::BLENDING),
            "balance" => Some(Self::BALANCE),
            "custom_0" => Some(Self::CUSTOM_0),
            "custom_1" => Some(Self::CUSTOM_1),
            "custom_2" => Some(Self::CUSTOM_2),
            "custom_3" => Some(Self::CUSTOM_3),
            "custom_4" => Some(Self::CUSTOM_4),
            "custom_5" => Some(Self::CUSTOM_5),
            "custom_6" => Some(Self::CUSTOM_6),
            "custom_7" => Some(Self::CUSTOM_7),
            "layer_1" => Some(Self::LAYER_1),
            "layer_2" => Some(Self::LAYER_2),
            "layer_3" => Some(Self::LAYER_3),
            "layer_4" => Some(Self::LAYER_4),
            "layer_5" => Some(Self::LAYER_5),
            "layer_6" => Some(Self::LAYER_6),
            "layer_7" => Some(Self::LAYER_7),
            "opacity_0" => Some(Self::OPACITY_0),
            "opacity_1" => Some(Self::OPACITY_1),
            "opacity_2" => Some(Self::OPACITY_2),
            "opacity_3" => Some(Self::OPACITY_3),
            "opacity_4" => Some(Self::OPACITY_4),
            "opacity_5" => Some(Self::OPACITY_5),
            "opacity_6" => Some(Self::OPACITY_6),
            "opacity_7" => Some(Self::OPACITY_7),
            "color_1" => Some(Self::COLOR_1),
            "color_2" => Some(Self::COLOR_2),
            "color_3" => Some(Self::COLOR_3),
            "color_4" => Some(Self::COLOR_4),
            "color_5" => Some(Self::COLOR_5),
            "color_6" => Some(Self::COLOR_6),
            "color_7" => Some(Self::COLOR_7),
            "color_8" => Some(Self::COLOR_8),
            "color_9" => Some(Self::COLOR_9),
            "color_10" => Some(Self::COLOR_10),
            "color_11" => Some(Self::COLOR_11),
            "color_12" => Some(Self::COLOR_12),
            "color_13" => Some(Self::COLOR_13),
            "color_14" => Some(Self::COLOR_14),
            "color_15" => Some(Self::COLOR_15),
            "prompt" => Some(Self::PROMPT),
            "system" => Some(Self::SYSTEM),
            "svg" => Some(Self::SVG),
            "file" => Some(Self::FILE),
            "any" => Some(Self::ANY),
            "decimals" => Some(Self::DECIMALS),
            "fallback" => Some(Self::FALLBACK),
            "valid" => Some(Self::VALID),
            "texts" => Some(Self::TEXTS),
            "delimiter" => Some(Self::DELIMITER),
            "template" => Some(Self::TEMPLATE),
            "find" => Some(Self::FIND),
            "replace" => Some(Self::REPLACE),
            "count" => Some(Self::COUNT),
            "start" => Some(Self::START),
            "length" => Some(Self::LENGTH),
            "index" => Some(Self::INDEX),
            "pattern" => Some(Self::PATTERN),
            "found" => Some(Self::FOUND),
            "chars" => Some(Self::CHARS),
            "words" => Some(Self::WORDS),
            "lines" => Some(Self::LINES),
            "empty" => Some(Self::EMPTY),
            "artboard" => Some(Self::ARTBOARD),
            "color_16" => Some(Self::COLOR_16),
            _ => None,
        }
    }

    /// Resolves a built-in socket key or interns a validated dynamic plugin socket name.
    ///
    /// Rejects empty strings, names longer than 128 bytes, whitespace, `.` (reserved as the
    /// `node.socket` wire delimiter), and control characters.
    pub fn intern(name: &str) -> Option<Self> {
        let trimmed = name.trim();
        if trimmed.is_empty()
            || trimmed.len() > 128
            || trimmed
                .chars()
                .any(|c| c == '.' || c.is_whitespace() || c.is_control())
        {
            return None;
        }
        if let Some(builtin) = Self::parse(trimmed) {
            return Some(builtin);
        }
        static INTERNED: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
        let set = INTERNED.get_or_init(|| Mutex::new(HashSet::new()));
        let mut guard = set.lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(&existing) = guard.get(trimmed) {
            return Some(Self(existing));
        }
        let leaked: &'static str = Box::leak(trimmed.to_string().into_boxed_str());
        guard.insert(leaked);
        Some(Self(leaked))
    }
}

impl serde::Serialize for SocketKey {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0)
    }
}

impl<'de> serde::Deserialize<'de> for SocketKey {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::intern(&s)
            .ok_or_else(|| serde::de::Error::custom(format!("invalid socket key `{s}`")))
    }
}

/// Semantic tag for an opaque runtime [`SocketType::Handle`] socket (e.g., `MODEL`,
/// `CLIP`, `VAE`, `CONDITIONING`, `LATENT`, `OCR_ENGINE`).
///
/// Stored as a stable uppercase string in `.duckx` v3 packages so `duckx-core`
/// validates handle compatibility without holding weights or tensors in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HandleTag(&'static str);

impl HandleTag {
    pub const MODEL: Self = Self("MODEL");
    pub const CLIP: Self = Self("CLIP");
    pub const VAE: Self = Self("VAE");
    pub const CONDITIONING: Self = Self("CONDITIONING");
    pub const LATENT: Self = Self("LATENT");
    pub const CONTROL_NET: Self = Self("CONTROL_NET");
    pub const OCR_ENGINE: Self = Self("OCR_ENGINE");

    pub const fn as_str(self) -> &'static str {
        self.0
    }

    pub fn parse_builtin(name: &str) -> Option<Self> {
        match name {
            "MODEL" => Some(Self::MODEL),
            "CLIP" => Some(Self::CLIP),
            "VAE" => Some(Self::VAE),
            "CONDITIONING" => Some(Self::CONDITIONING),
            "LATENT" => Some(Self::LATENT),
            "CONTROL_NET" => Some(Self::CONTROL_NET),
            "OCR_ENGINE" => Some(Self::OCR_ENGINE),
            _ => None,
        }
    }

    /// Normalizes (ASCII uppercase) and interns a validated handle tag.
    ///
    /// Accepts non-empty ASCII `[A-Za-z0-9_-]` tags up to 64 bytes.
    pub fn intern(name: &str) -> Option<Self> {
        let trimmed = name.trim();
        if trimmed.is_empty()
            || trimmed.len() > 64
            || !trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return None;
        }
        let upper = trimmed.to_ascii_uppercase();
        if let Some(builtin) = Self::parse_builtin(&upper) {
            return Some(builtin);
        }
        static INTERNED: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
        let set = INTERNED.get_or_init(|| Mutex::new(HashSet::new()));
        let mut guard = set.lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(&existing) = guard.get(upper.as_str()) {
            return Some(Self(existing));
        }
        let leaked: &'static str = Box::leak(upper.into_boxed_str());
        guard.insert(leaked);
        Some(Self(leaked))
    }
}

impl serde::Serialize for HandleTag {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0)
    }
}

impl<'de> serde::Deserialize<'de> for HandleTag {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::intern(&s)
            .ok_or_else(|| serde::de::Error::custom(format!("invalid handle tag `{s}`")))
    }
}

/// Value kinds a socket can carry. Compatibility is identity for now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SocketType {
    Number,
    Text,
    Color,
    Image,
    Vec2,
    Bool,
    Path,
    Style,
    /// A canvas object. Accepts only another Object socket. Image stays pixels.
    Object,
    /// Opaque runtime handle (e.g. loaded AI `MODEL`, `CLIP`, `VAE`, `LATENT`)
    /// carrying only a handle ID in `duckx-core` while weights live in a worker.
    Handle,
    /// Dynamic untyped socket (used by unwired [`NodeKind::Reroute`] hubs).
    Any,
}

impl SocketType {
    pub const ALL_USER_TYPES: [SocketType; 8] = [
        Self::Number,
        Self::Bool,
        Self::Text,
        Self::Color,
        Self::Vec2,
        Self::Image,
        Self::Path,
        Self::Object,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Number => "number",
            Self::Text => "text",
            Self::Color => "color",
            Self::Image => "image",
            Self::Vec2 => "vec2",
            Self::Bool => "bool",
            Self::Path => "path",
            Self::Style => "style",
            Self::Object => "object",
            Self::Handle => "handle",
            Self::Any => "any",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Number => "Number",
            Self::Text => "Text",
            Self::Color => "Color",
            Self::Image => "Image",
            Self::Vec2 => "Vector",
            Self::Bool => "Boolean",
            Self::Path => "Path",
            Self::Style => "Style",
            Self::Object => "Object",
            Self::Handle => "Handle",
            Self::Any => "Any",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "number" => Some(Self::Number),
            "text" => Some(Self::Text),
            "color" => Some(Self::Color),
            "image" => Some(Self::Image),
            "vec2" => Some(Self::Vec2),
            "bool" => Some(Self::Bool),
            "path" => Some(Self::Path),
            "style" => Some(Self::Style),
            "object" => Some(Self::Object),
            "handle" => Some(Self::Handle),
            "any" => Some(Self::Any),
            _ => None,
        }
    }
}

/// Which way data moves through a socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SocketDir {
    In,
    Out,
}

impl SocketDir {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::In => "in",
            Self::Out => "out",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "in" => Some(Self::In),
            "out" => Some(Self::Out),
            _ => None,
        }
    }
}

/// One socket declared by an object kind or custom node schema.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SocketDef {
    pub key: SocketKey,
    pub ty: SocketType,
    pub dir: SocketDir,
    /// When false, a second connection into this input is rejected.
    #[serde(default)]
    pub multi: bool,
    /// A number or vector input that also accepts an image. For numbers, the
    /// image replaces the value per pixel (white is full, black/transparent is zero).
    /// For vectors, the image RGB channels supply the per-pixel vector.
    #[serde(default)]
    pub mask: bool,
    /// Semantic handle tag when `ty == SocketType::Handle` (e.g., `MODEL`, `CLIP`, `VAE`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle_tag: Option<HandleTag>,
}

impl SocketDef {
    pub const fn handle_in(key: SocketKey, tag: Option<HandleTag>) -> Self {
        Self {
            key,
            ty: SocketType::Handle,
            dir: SocketDir::In,
            multi: false,
            mask: false,
            handle_tag: tag,
        }
    }

    pub const fn handle_out(key: SocketKey, tag: Option<HandleTag>) -> Self {
        Self {
            key,
            ty: SocketType::Handle,
            dir: SocketDir::Out,
            multi: false,
            mask: false,
            handle_tag: tag,
        }
    }
}

const fn s_in(key: SocketKey, ty: SocketType) -> SocketDef {
    SocketDef {
        key,
        ty,
        dir: SocketDir::In,
        multi: false,
        mask: false,
        handle_tag: None,
    }
}

const fn s_in_mask(key: SocketKey) -> SocketDef {
    SocketDef {
        key,
        ty: SocketType::Number,
        dir: SocketDir::In,
        multi: false,
        mask: true,
        handle_tag: None,
    }
}

const fn s_in_vec_mask(key: SocketKey) -> SocketDef {
    SocketDef {
        key,
        ty: SocketType::Vec2,
        dir: SocketDir::In,
        multi: false,
        mask: true,
        handle_tag: None,
    }
}

const fn s_in_multi(key: SocketKey, ty: SocketType) -> SocketDef {
    SocketDef {
        key,
        ty,
        dir: SocketDir::In,
        multi: true,
        mask: false,
        handle_tag: None,
    }
}

const fn s_out(key: SocketKey, ty: SocketType) -> SocketDef {
    SocketDef {
        key,
        ty,
        dir: SocketDir::Out,
        multi: false,
        mask: false,
        handle_tag: None,
    }
}

const PATH: &[SocketDef] = &[
    s_in(SocketKey::PATH, SocketType::Path),
    s_out(SocketKey::PATH, SocketType::Path),
    s_out(SocketKey::WIDTH, SocketType::Number),
    s_out(SocketKey::HEIGHT, SocketType::Number),
    s_out(SocketKey::OBJECT, SocketType::Object),
];

const PATH_DIMS: &[SocketDef] = &[
    s_out(SocketKey::WIDTH, SocketType::Number),
    s_out(SocketKey::HEIGHT, SocketType::Number),
    s_out(SocketKey::OBJECT, SocketType::Object),
];

const TEXT: &[SocketDef] = &[
    s_in(SocketKey::TEXT, SocketType::Text),
    s_out(SocketKey::TEXT, SocketType::Text),
    s_out(SocketKey::COLOR, SocketType::Color),
];

/// Text objects are rasterizable. The shared [`TEXT`] table is also used by
/// Code, Markdown, Bookmark, and the other text-like payloads, which are not.
const TEXT_OBJECT: &[SocketDef] = &[
    s_in(SocketKey::TEXT, SocketType::Text),
    s_out(SocketKey::TEXT, SocketType::Text),
    s_out(SocketKey::COLOR, SocketType::Color),
    s_out(SocketKey::OBJECT, SocketType::Object),
];

/// Image object: accepts an RGBA input wire and exports pixels plus the file's pixel width, height, and name.
const IMAGE: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_out(SocketKey::IMAGE, SocketType::Image),
    s_out(SocketKey::WIDTH, SocketType::Number),
    s_out(SocketKey::HEIGHT, SocketType::Number),
    s_out(SocketKey::NAME, SocketType::Text),
    s_out(SocketKey::OBJECT, SocketType::Object),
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

const ASCII_ARTBOARD: &[SocketDef] = &[
    s_in(SocketKey::TEXT, SocketType::Text),
    s_out(SocketKey::TEXT, SocketType::Text),
    s_out(SocketKey::WIDTH, SocketType::Number),
    s_out(SocketKey::HEIGHT, SocketType::Number),
    s_out(SocketKey::OBJECT, SocketType::Object),
];

const NODE_IMAGE_TO_ASCII: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::WIDTH, SocketType::Number),
    s_in(SocketKey::BRIGHTNESS, SocketType::Number),
    s_in(SocketKey::CONTRAST, SocketType::Number),
    s_in(SocketKey::THRESHOLD, SocketType::Number),
    s_out(SocketKey::TEXT, SocketType::Text),
    s_out(SocketKey::WIDTH, SocketType::Number),
    s_out(SocketKey::HEIGHT, SocketType::Number),
];

const NODE_IMAGE_OUTPUT: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::NAME, SocketType::Text),
    s_out(SocketKey::IMAGE, SocketType::Image),
    s_out(SocketKey::WIDTH, SocketType::Number),
    s_out(SocketKey::HEIGHT, SocketType::Number),
    s_out(SocketKey::VECTOR, SocketType::Vec2),
];

const NODE_VALUE: &[SocketDef] = &[s_out(SocketKey::VALUE, SocketType::Number)];

const NODE_OUTPUT: &[SocketDef] = &[s_in(SocketKey::INPUT, SocketType::Any)];

const NODE_TEXT: &[SocketDef] = &[s_out(SocketKey::TEXT, SocketType::Text)];

const NODE_JOIN_TEXT: &[SocketDef] = &[
    s_in_multi(SocketKey::TEXTS, SocketType::Text),
    s_in(SocketKey::DELIMITER, SocketType::Text),
    s_out(SocketKey::TEXT, SocketType::Text),
];

const NODE_REPLACE_TEXT: &[SocketDef] = &[
    s_in(SocketKey::TEXT, SocketType::Text),
    s_in(SocketKey::FIND, SocketType::Text),
    s_in(SocketKey::REPLACE, SocketType::Text),
    s_out(SocketKey::TEXT, SocketType::Text),
    s_out(SocketKey::COUNT, SocketType::Number),
];

const NODE_TEXT_TRANSFORM: &[SocketDef] = &[
    s_in(SocketKey::TEXT, SocketType::Text),
    s_out(SocketKey::TEXT, SocketType::Text),
];

const NODE_TEXT_TRANSFORM_WIDTH: &[SocketDef] = &[
    s_in(SocketKey::TEXT, SocketType::Text),
    s_in(SocketKey::WIDTH, SocketType::Number),
    s_out(SocketKey::TEXT, SocketType::Text),
];

const NODE_SLICE_TEXT: &[SocketDef] = &[
    s_in(SocketKey::TEXT, SocketType::Text),
    s_in(SocketKey::START, SocketType::Number),
    s_in(SocketKey::LENGTH, SocketType::Number),
    s_out(SocketKey::TEXT, SocketType::Text),
    s_out(SocketKey::COUNT, SocketType::Number),
    s_out(SocketKey::FOUND, SocketType::Bool),
];

const NODE_SPLIT_PICK_TEXT: &[SocketDef] = &[
    s_in(SocketKey::TEXT, SocketType::Text),
    s_in(SocketKey::DELIMITER, SocketType::Text),
    s_in(SocketKey::INDEX, SocketType::Number),
    s_out(SocketKey::TEXT, SocketType::Text),
    s_out(SocketKey::COUNT, SocketType::Number),
    s_out(SocketKey::FOUND, SocketType::Bool),
];

const NODE_LINE_TEXT: &[SocketDef] = &[
    s_in(SocketKey::TEXT, SocketType::Text),
    s_in(SocketKey::INDEX, SocketType::Number),
    s_out(SocketKey::TEXT, SocketType::Text),
    s_out(SocketKey::COUNT, SocketType::Number),
    s_out(SocketKey::FOUND, SocketType::Bool),
];

const NODE_REGEX_EXTRACT_TEXT: &[SocketDef] = &[
    s_in(SocketKey::TEXT, SocketType::Text),
    s_in(SocketKey::PATTERN, SocketType::Text),
    s_in(SocketKey::INDEX, SocketType::Number),
    s_out(SocketKey::TEXT, SocketType::Text),
    s_out(SocketKey::COUNT, SocketType::Number),
    s_out(SocketKey::FOUND, SocketType::Bool),
];

const NODE_TEXT_INFO: &[SocketDef] = &[
    s_in(SocketKey::TEXT, SocketType::Text),
    s_out(SocketKey::CHARS, SocketType::Number),
    s_out(SocketKey::WORDS, SocketType::Number),
    s_out(SocketKey::LINES, SocketType::Number),
    s_out(SocketKey::EMPTY, SocketType::Bool),
];

const NODE_TEXT_MATCH_PATTERN: &[SocketDef] = &[
    s_in(SocketKey::TEXT, SocketType::Text),
    s_in(SocketKey::PATTERN, SocketType::Text),
    s_out(SocketKey::RESULT, SocketType::Bool),
    s_out(SocketKey::INDEX, SocketType::Number),
    s_out(SocketKey::COUNT, SocketType::Number),
];

const NODE_TEXT_MATCH_EMPTY: &[SocketDef] = &[
    s_in(SocketKey::TEXT, SocketType::Text),
    s_out(SocketKey::RESULT, SocketType::Bool),
    s_out(SocketKey::INDEX, SocketType::Number),
    s_out(SocketKey::COUNT, SocketType::Number),
];

const NODE_TEXT_TO_IMAGE: &[SocketDef] = &[
    s_in(SocketKey::TEXT, SocketType::Text),
    s_in(SocketKey::ARTBOARD, SocketType::Object),
    s_in(SocketKey::COLOR, SocketType::Color),
    s_in(SocketKey::BACKGROUND, SocketType::Color),
    s_in(SocketKey::SIZE, SocketType::Number),
    s_in(SocketKey::WIDTH, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
    s_out(SocketKey::WIDTH, SocketType::Number),
    s_out(SocketKey::HEIGHT, SocketType::Number),
];

const NODE_IMAGE_TO_TEXT: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_out(SocketKey::TEXT, SocketType::Text),
];

const NODE_IMAGE_INPUT: &[SocketDef] = &[
    s_out(SocketKey::IMAGE, SocketType::Image),
    s_out(SocketKey::WIDTH, SocketType::Number),
    s_out(SocketKey::HEIGHT, SocketType::Number),
    s_out(SocketKey::NAME, SocketType::Text),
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

const NODE_COLOR: &[SocketDef] = &[
    s_out(SocketKey::COLOR, SocketType::Color),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_COLOR_RAMP: &[SocketDef] = &[
    s_in_mask(SocketKey::FACTOR),
    s_out(SocketKey::IMAGE, SocketType::Image),
    s_out(SocketKey::COLOR, SocketType::Color),
    s_out(SocketKey::ALPHA, SocketType::Image),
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

const NODE_CHROMA_KEY: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::SIMILARITY, SocketType::Number),
    s_in(SocketKey::SMOOTHNESS, SocketType::Number),
    s_in(SocketKey::SPILL, SocketType::Number),
    s_in(SocketKey::CLIP_BLACK, SocketType::Number),
    s_in(SocketKey::CLIP_WHITE, SocketType::Number),
    s_in(SocketKey::CHOKE, SocketType::Number),
    s_in(SocketKey::FEATHER, SocketType::Number),
    s_in(SocketKey::INVERT_MATTE, SocketType::Bool),
    s_out(SocketKey::IMAGE, SocketType::Image),
    s_out(SocketKey::BW, SocketType::Image),
];

const NODE_FILTERS: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::RADIUS, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_RESIZE: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::OUT_W, SocketType::Number),
    s_in(SocketKey::OUT_H, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_MIX: &[SocketDef] = &[
    s_in(SocketKey::IMAGE_A, SocketType::Image),
    s_in(SocketKey::IMAGE_B, SocketType::Image),
    s_in_mask(SocketKey::FACTOR),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_DEPTH_OF_FIELD: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::DEPTH, SocketType::Image),
    s_in(SocketKey::FOCUS, SocketType::Number),
    s_in(SocketKey::SIZE, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

/// Image is optional. With no image, width and height size the bitmap.
/// A wired image sets the size and, when warp strength is above zero, warps the field.
const NODE_NOISE: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::WIDTH, SocketType::Number),
    s_in(SocketKey::HEIGHT, SocketType::Number),
    s_in(SocketKey::SCALE, SocketType::Number),
    s_in(SocketKey::SEED, SocketType::Number),
    s_in(SocketKey::Z, SocketType::Number),
    s_in(SocketKey::OCTAVES, SocketType::Number),
    s_in(SocketKey::PERSISTENCE, SocketType::Number),
    s_in(SocketKey::LACUNARITY, SocketType::Number),
    s_in(SocketKey::WARP_STRENGTH, SocketType::Number),
    s_in(SocketKey::CONTRAST, SocketType::Number),
    s_in(SocketKey::BRIGHTNESS, SocketType::Number),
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

const NODE_TILE: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::COLUMNS, SocketType::Number),
    s_in(SocketKey::ROWS, SocketType::Number),
    s_in(SocketKey::OFFSET_X, SocketType::Number),
    s_in(SocketKey::OFFSET_Y, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_MATH_1: &[SocketDef] = &[
    s_in_mask(SocketKey::A),
    s_out(SocketKey::RESULT, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_MATH_2: &[SocketDef] = &[
    s_in_mask(SocketKey::A),
    s_in_mask(SocketKey::B),
    s_out(SocketKey::RESULT, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_MATH_3: &[SocketDef] = &[
    s_in_mask(SocketKey::A),
    s_in_mask(SocketKey::B),
    s_in_mask(SocketKey::C),
    s_out(SocketKey::RESULT, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_VMATH_1_IMG: &[SocketDef] = &[
    s_in_vec_mask(SocketKey::VECTOR_A),
    s_out(SocketKey::VECTOR, SocketType::Vec2),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_VMATH_1_SCALAR_OUT: &[SocketDef] = &[
    s_in_vec_mask(SocketKey::VECTOR_A),
    s_out(SocketKey::RESULT, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_VMATH_1_SCALE: &[SocketDef] = &[
    s_in_vec_mask(SocketKey::VECTOR_A),
    s_in_mask(SocketKey::SCALE),
    s_out(SocketKey::VECTOR, SocketType::Vec2),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_VMATH_2_IMG: &[SocketDef] = &[
    s_in_vec_mask(SocketKey::VECTOR_A),
    s_in_vec_mask(SocketKey::VECTOR_B),
    s_out(SocketKey::VECTOR, SocketType::Vec2),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_VMATH_2_SCALAR_OUT: &[SocketDef] = &[
    s_in_vec_mask(SocketKey::VECTOR_A),
    s_in_vec_mask(SocketKey::VECTOR_B),
    s_out(SocketKey::RESULT, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_VMATH_2_SCALE: &[SocketDef] = &[
    s_in_vec_mask(SocketKey::VECTOR_A),
    s_in_vec_mask(SocketKey::VECTOR_B),
    s_in_mask(SocketKey::SCALE),
    s_out(SocketKey::VECTOR, SocketType::Vec2),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_VMATH_3_IMG: &[SocketDef] = &[
    s_in_vec_mask(SocketKey::VECTOR_A),
    s_in_vec_mask(SocketKey::VECTOR_B),
    s_in_vec_mask(SocketKey::VECTOR_C),
    s_out(SocketKey::VECTOR, SocketType::Vec2),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_MAP_RANGE: &[SocketDef] = &[
    s_in_mask(SocketKey::VALUE),
    s_in_mask(SocketKey::FROM_MIN),
    s_in_mask(SocketKey::FROM_MAX),
    s_in_mask(SocketKey::TO_MIN),
    s_in_mask(SocketKey::TO_MAX),
    s_out(SocketKey::RESULT, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_MAP_RANGE_STEPPED: &[SocketDef] = &[
    s_in_mask(SocketKey::VALUE),
    s_in_mask(SocketKey::FROM_MIN),
    s_in_mask(SocketKey::FROM_MAX),
    s_in_mask(SocketKey::TO_MIN),
    s_in_mask(SocketKey::TO_MAX),
    s_in_mask(SocketKey::STEPS),
    s_out(SocketKey::RESULT, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_CLAMP: &[SocketDef] = &[
    s_in_mask(SocketKey::VALUE),
    s_in_mask(SocketKey::MIN),
    s_in_mask(SocketKey::MAX),
    s_out(SocketKey::RESULT, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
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

const NODE_REROUTE: &[SocketDef] = &[
    s_in(SocketKey::INPUT, SocketType::Any),
    s_out(SocketKey::OUTPUT, SocketType::Any),
];

const NODE_PROMPT: &[SocketDef] = &[s_out(SocketKey::TEXT, SocketType::Text)];

const NODE_AI: &[SocketDef] = &[
    s_in(SocketKey::PROMPT, SocketType::Text),
    s_in(SocketKey::TEXT, SocketType::Text),
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::SVG, SocketType::Object),
    s_in_multi(SocketKey::FILE, SocketType::Any),
    s_out(SocketKey::TEXT, SocketType::Text),
    s_out(SocketKey::IMAGE, SocketType::Image),
    s_out(SocketKey::PATH, SocketType::Path),
    s_out(SocketKey::ANY, SocketType::Any),
];

const NODE_BOOLEAN: &[SocketDef] = &[s_out(SocketKey::VALUE, SocketType::Bool)];

const NODE_LOGIC: &[SocketDef] = &[
    s_in(SocketKey::A, SocketType::Bool),
    s_in(SocketKey::B, SocketType::Bool),
    s_out(SocketKey::RESULT, SocketType::Bool),
];

const NODE_LOGIC_UNARY: &[SocketDef] = &[
    s_in(SocketKey::A, SocketType::Bool),
    s_out(SocketKey::RESULT, SocketType::Bool),
];

const NODE_CREATE_OUTLINE: &[SocketDef] = &[
    s_in(SocketKey::TEXT, SocketType::Text),
    s_out(SocketKey::PATH, SocketType::Path),
    s_out(SocketKey::TEXT, SocketType::Path),
    s_out(SocketKey::BACKGROUND, SocketType::Path),
];

const NODE_FILL_STROKE: &[SocketDef] = &[
    s_in(SocketKey::PATH, SocketType::Path),
    s_in(SocketKey::FILL, SocketType::Color),
    s_in(SocketKey::STROKE, SocketType::Color),
    s_in(SocketKey::WIDTH, SocketType::Number),
    s_out(SocketKey::PATH, SocketType::Path),
];

const NODE_RASTERIZE: &[SocketDef] = &[
    s_in(SocketKey::OBJECT, SocketType::Object),
    s_in(SocketKey::PATH, SocketType::Path),
    s_out(SocketKey::IMAGE, SocketType::Image),
    s_out(SocketKey::WIDTH, SocketType::Number),
    s_out(SocketKey::HEIGHT, SocketType::Number),
];

const NODE_LIGHT: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::EXPOSURE, SocketType::Number),
    s_in(SocketKey::CONTRAST, SocketType::Number),
    s_in(SocketKey::HIGHLIGHTS, SocketType::Number),
    s_in(SocketKey::SHADOWS, SocketType::Number),
    s_in(SocketKey::WHITES, SocketType::Number),
    s_in(SocketKey::BLACKS, SocketType::Number),
    s_in_mask(SocketKey::STRENGTH),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_WHITE_BALANCE: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::TEMPERATURE, SocketType::Number),
    s_in(SocketKey::TINT, SocketType::Number),
    s_in(SocketKey::VIBRANCE, SocketType::Number),
    s_in(SocketKey::SATURATION, SocketType::Number),
    s_in_mask(SocketKey::STRENGTH),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_PRESENCE: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::TEXTURE, SocketType::Number),
    s_in(SocketKey::CLARITY, SocketType::Number),
    s_in(SocketKey::DEHAZE, SocketType::Number),
    s_in_mask(SocketKey::STRENGTH),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_VIGNETTE: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::AMOUNT, SocketType::Number),
    s_in(SocketKey::MIDPOINT, SocketType::Number),
    s_in(SocketKey::ROUNDNESS, SocketType::Number),
    s_in(SocketKey::FEATHER, SocketType::Number),
    s_in(SocketKey::HIGHLIGHTS, SocketType::Number),
    s_in(SocketKey::CENTER_X, SocketType::Number),
    s_in(SocketKey::CENTER_Y, SocketType::Number),
    s_in_mask(SocketKey::STRENGTH),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_FILM_GRAIN: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::AMOUNT, SocketType::Number),
    s_in(SocketKey::SIZE, SocketType::Number),
    s_in(SocketKey::ROUGHNESS, SocketType::Number),
    s_in(SocketKey::SEED, SocketType::Number),
    s_in_mask(SocketKey::STRENGTH),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_GLOW: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::AMOUNT, SocketType::Number),
    s_in(SocketKey::THRESHOLD, SocketType::Number),
    s_in(SocketKey::RADIUS, SocketType::Number),
    s_in(SocketKey::SPREAD, SocketType::Number),
    s_in(SocketKey::HALATION, SocketType::Number),
    s_in_mask(SocketKey::STRENGTH),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_PHOTO_STRENGTH_ONLY: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in_mask(SocketKey::STRENGTH),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_COLOR_GRADING: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::BLENDING, SocketType::Number),
    s_in(SocketKey::BALANCE, SocketType::Number),
    s_in_mask(SocketKey::STRENGTH),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_SHARPEN: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::AMOUNT, SocketType::Number),
    s_in(SocketKey::RADIUS, SocketType::Number),
    s_in(SocketKey::DETAIL, SocketType::Number),
    s_in(SocketKey::MASKING, SocketType::Number),
    s_in_mask(SocketKey::STRENGTH),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_DENOISE: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::LUMINANCE_NR, SocketType::Number),
    s_in(SocketKey::COLOR_NR, SocketType::Number),
    s_in(SocketKey::DETAIL, SocketType::Number),
    s_in_mask(SocketKey::STRENGTH),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_LUT_3D: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::INTENSITY, SocketType::Number),
    s_in_mask(SocketKey::STRENGTH),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_CROP_STRAIGHTEN: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::STRAIGHTEN, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
    s_out(SocketKey::WIDTH, SocketType::Number),
    s_out(SocketKey::HEIGHT, SocketType::Number),
];

const NODE_LENS_CORRECTION: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::DISTORTION, SocketType::Number),
    s_in(SocketKey::CHROMATIC_ABERRATION, SocketType::Number),
    s_in(SocketKey::VERTICAL, SocketType::Number),
    s_in(SocketKey::HORIZONTAL, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_OFFSET: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::OFFSET_X, SocketType::Number),
    s_in(SocketKey::OFFSET_Y, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_PHOTO_MASK: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_in(SocketKey::FEATHER, SocketType::Number),
    s_in(SocketKey::TOLERANCE, SocketType::Number),
    s_in(SocketKey::SOFTNESS, SocketType::Number),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const NODE_SCOPES: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Image),
    s_out(SocketKey::IMAGE, SocketType::Image),
];

const OBJECT_OUT: &[SocketDef] = &[s_out(SocketKey::OBJECT, SocketType::Object)];
const SVG_SOCKETS: &[SocketDef] = &[
    s_in(SocketKey::PATH, SocketType::Path),
    s_out(SocketKey::OBJECT, SocketType::Object),
];

/// Schema for `payload`'s kind.
pub fn socket_defs(payload: &Payload) -> Cow<'static, [SocketDef]> {
    match payload {
        Payload::Path(_) => Cow::Borrowed(PATH),
        Payload::Draw(_) | Payload::Line(_) | Payload::ComicGrid(_) => Cow::Borrowed(PATH_DIMS),
        Payload::Image(_) => Cow::Borrowed(IMAGE),
        Payload::Text(_) => Cow::Borrowed(TEXT_OBJECT),
        Payload::CodeBlock(_)
        | Payload::Markdown(_)
        | Payload::Bookmark(_)
        | Payload::TodoList(_)
        | Payload::ScheduledTasks(_)
        | Payload::CopyFiles(_) => Cow::Borrowed(TEXT),
        Payload::AsciiArtboard(_) => Cow::Borrowed(ASCII_ARTBOARD),
        Payload::ColorPalette(pal) => {
            let count = pal.swatches.len().min(SocketKey::PALETTE_COLORS.len());
            let defs = (0..count)
                .map(|i| s_out(SocketKey::PALETTE_COLORS[i], SocketType::Color))
                .collect();
            Cow::Owned(defs)
        }
        Payload::Svg(_) => Cow::Borrowed(SVG_SOCKETS),
        Payload::Group(_) | Payload::PluginObject(_) => Cow::Borrowed(OBJECT_OUT),
        Payload::AnimatedImage(_) | Payload::Frame(_) | Payload::Flow(_) => Cow::Borrowed(&[]),
        Payload::Node(node) => node_socket_defs(&node.params),
        Payload::Placeholder(_) => Cow::Borrowed(PLACEHOLDER_SOCKETS),
    }
}

const PLACEHOLDER_SOCKETS: &[SocketDef] = &[
    s_in(SocketKey::IMAGE, SocketType::Any),
    s_out(SocketKey::IMAGE, SocketType::Any),
    s_out(SocketKey::WIDTH, SocketType::Number),
    s_out(SocketKey::HEIGHT, SocketType::Number),
    s_out(SocketKey::NAME, SocketType::Text),
    s_out(SocketKey::OBJECT, SocketType::Object),
    s_in(SocketKey::INPUT, SocketType::Any),
    s_out(SocketKey::OUTPUT, SocketType::Any),
    s_in(SocketKey::A, SocketType::Any),
    s_in(SocketKey::B, SocketType::Any),
    s_out(SocketKey::RESULT, SocketType::Any),
    s_in(SocketKey::VALUE, SocketType::Any),
];

/// Schema for a specific [`NodeParams`] configuration.
pub fn node_socket_defs(params: &NodeParams) -> Cow<'static, [SocketDef]> {
    match params {
        NodeParams::Invert { .. } => Cow::Borrowed(NODE_INVERT),
        NodeParams::Levels { .. } => Cow::Borrowed(NODE_LEVELS),
        NodeParams::ImageOutput(_) => Cow::Borrowed(NODE_IMAGE_OUTPUT),
        NodeParams::Value { .. } => Cow::Borrowed(NODE_VALUE),
        NodeParams::Output => Cow::Borrowed(NODE_OUTPUT),
        NodeParams::ImageInput { .. } => Cow::Borrowed(NODE_IMAGE_INPUT),
        NodeParams::Blank { .. } => Cow::Borrowed(NODE_BLANK),
        NodeParams::Color { .. } => Cow::Borrowed(NODE_COLOR),
        NodeParams::ColorRamp(_) => Cow::Borrowed(NODE_COLOR_RAMP),
        NodeParams::Channels {
            mode,
            custom_channels,
        } => {
            let extra = custom_channels.len().min(MAX_CUSTOM_CHANNELS);
            Cow::Borrowed(match mode {
                ChannelMode::Separate => &NODE_CHANNELS_SEPARATE_ALL[..5 + extra],
                ChannelMode::Combine => &NODE_CHANNELS_COMBINE_ALL[..6 + extra],
            })
        }
        NodeParams::Hsl { .. } => Cow::Borrowed(NODE_HSL),
        NodeParams::Threshold { .. } => Cow::Borrowed(NODE_THRESHOLD),
        NodeParams::ImageToAscii(_) => Cow::Borrowed(NODE_IMAGE_TO_ASCII),
        NodeParams::ChromaKey { .. } => Cow::Borrowed(NODE_CHROMA_KEY),
        NodeParams::Filters { .. } => Cow::Borrowed(NODE_FILTERS),
        NodeParams::ResizeImage { .. } => Cow::Borrowed(NODE_RESIZE),
        NodeParams::BlendingEffect { layers } => {
            let count = layers.len().clamp(1, MAX_BLEND_LAYERS);
            let mut defs = Vec::with_capacity(count * 2 + 1);
            for idx in (0..count).rev() {
                defs.push(s_in(SocketKey::BLEND_LAYER_IMAGES[idx], SocketType::Image));
                defs.push(s_in_mask(SocketKey::BLEND_LAYER_OPACITIES[idx]));
            }
            defs.push(s_out(SocketKey::IMAGE, SocketType::Image));
            Cow::Owned(defs)
        }
        NodeParams::Mix { .. } => Cow::Borrowed(NODE_MIX),
        NodeParams::Transform { .. } => Cow::Borrowed(NODE_TRANSFORM),
        NodeParams::Tile { .. } => Cow::Borrowed(NODE_TILE),
        NodeParams::DepthOfField { .. } => Cow::Borrowed(NODE_DEPTH_OF_FIELD),
        NodeParams::Noise(_) => Cow::Borrowed(NODE_NOISE),
        NodeParams::Math { op, .. } => Cow::Borrowed(match op.arity() {
            1 => NODE_MATH_1,
            3 => NODE_MATH_3,
            _ => NODE_MATH_2,
        }),
        NodeParams::VectorMath { op, .. } => Cow::Borrowed(match (op.vector_arity(), op.uses_scale(), op.is_scalar_output()) {
            (1, true, _) => NODE_VMATH_1_SCALE,
            (1, false, true) => NODE_VMATH_1_SCALAR_OUT,
            (1, false, false) => NODE_VMATH_1_IMG,
            (3, _, _) => NODE_VMATH_3_IMG,
            (_, true, _) => NODE_VMATH_2_SCALE,
            (_, false, true) => NODE_VMATH_2_SCALAR_OUT,
            _ => NODE_VMATH_2_IMG,
        }),
        NodeParams::MapRange { interpolation, .. } => Cow::Borrowed(match interpolation {
            MapRangeInterpolation::Stepped => NODE_MAP_RANGE_STEPPED,
            _ => NODE_MAP_RANGE,
        }),
        NodeParams::Clamp { .. } => Cow::Borrowed(NODE_CLAMP),
        NodeParams::VectorXy { mode, .. } => Cow::Borrowed(match mode {
            VectorXyMode::Separate => NODE_VECTOR_SEPARATE,
            VectorXyMode::Combine => NODE_VECTOR_COMBINE,
        }),
        NodeParams::Sum => Cow::Borrowed(NODE_SUM),
        NodeParams::Reroute => Cow::Borrowed(NODE_REROUTE),
        NodeParams::Prompt { .. } => Cow::Borrowed(NODE_PROMPT),
        NodeParams::Ai(_) => Cow::Borrowed(NODE_AI),
        NodeParams::Boolean { .. } => Cow::Borrowed(NODE_BOOLEAN),
        NodeParams::Logic { op, .. } => Cow::Borrowed(if op.arity() == 1 {
            NODE_LOGIC_UNARY
        } else {
            NODE_LOGIC
        }),
        NodeParams::Compare { data_type, op, .. } => {
            let ty = data_type.socket_type();
            if op.uses_epsilon(*data_type) {
                Cow::Owned(vec![
                    s_in(SocketKey::A, ty),
                    s_in(SocketKey::B, ty),
                    s_in(SocketKey::EPSILON, SocketType::Number),
                    s_out(SocketKey::RESULT, SocketType::Bool),
                ])
            } else {
                Cow::Owned(vec![
                    s_in(SocketKey::A, ty),
                    s_in(SocketKey::B, ty),
                    s_out(SocketKey::RESULT, SocketType::Bool),
                ])
            }
        }
        NodeParams::IfElse { data_type, .. } => Cow::Owned(vec![
            s_in(SocketKey::CONDITION, SocketType::Bool),
            s_in(SocketKey::TRUE, *data_type),
            s_in(SocketKey::FALSE, *data_type),
            s_out(SocketKey::RESULT, *data_type),
        ]),
        NodeParams::GroupInput | NodeParams::GroupOutput => Cow::Borrowed(&[]),
        NodeParams::NodeGroup(group) => {
            let defs = group
                .ports
                .iter()
                .map(crate::GroupPort::socket_def)
                .collect();
            Cow::Owned(defs)
        }
        NodeParams::CreateOutline { .. } => Cow::Borrowed(NODE_CREATE_OUTLINE),
        NodeParams::FillStroke { .. } => Cow::Borrowed(NODE_FILL_STROKE),
        NodeParams::Rasterize { .. } => Cow::Borrowed(NODE_RASTERIZE),
        NodeParams::Light(_) => Cow::Borrowed(NODE_LIGHT),
        NodeParams::WhiteBalance(_) => Cow::Borrowed(NODE_WHITE_BALANCE),
        NodeParams::Presence(_) => Cow::Borrowed(NODE_PRESENCE),
        NodeParams::Vignette(_) => Cow::Borrowed(NODE_VIGNETTE),
        NodeParams::FilmGrain(_) => Cow::Borrowed(NODE_FILM_GRAIN),
        NodeParams::Glow(_) => Cow::Borrowed(NODE_GLOW),
        NodeParams::ToneCurve(_)
        | NodeParams::ColorMixer(_)
        | NodeParams::BlackAndWhite(_)
        | NodeParams::ColorCalibration(_) => Cow::Borrowed(NODE_PHOTO_STRENGTH_ONLY),
        NodeParams::ColorGrading(_) => Cow::Borrowed(NODE_COLOR_GRADING),
        NodeParams::Sharpen(_) => Cow::Borrowed(NODE_SHARPEN),
        NodeParams::Denoise(_) => Cow::Borrowed(NODE_DENOISE),
        NodeParams::Lut3d(_) => Cow::Borrowed(NODE_LUT_3D),
        NodeParams::CropStraighten(_) => Cow::Borrowed(NODE_CROP_STRAIGHTEN),
        NodeParams::LensCorrection(_) => Cow::Borrowed(NODE_LENS_CORRECTION),
        NodeParams::Offset(_) => Cow::Borrowed(NODE_OFFSET),
        NodeParams::PhotoMask(_) => Cow::Borrowed(NODE_PHOTO_MASK),
        NodeParams::Scopes(_) => Cow::Borrowed(NODE_SCOPES),
        NodeParams::Custom(custom) => Cow::Owned(custom.sockets.clone()),
        NodeParams::Text { .. } => Cow::Borrowed(NODE_TEXT),
        NodeParams::ToText { data_type, .. } => {
            let ty = data_type.socket_type();
            if matches!(
                data_type,
                crate::ToTextDataType::Number | crate::ToTextDataType::Vec2
            ) {
                Cow::Owned(vec![
                    s_in(SocketKey::VALUE, ty),
                    s_in(SocketKey::DECIMALS, SocketType::Number),
                    s_out(SocketKey::TEXT, SocketType::Text),
                ])
            } else {
                Cow::Owned(vec![
                    s_in(SocketKey::VALUE, ty),
                    s_out(SocketKey::TEXT, SocketType::Text),
                ])
            }
        }
        NodeParams::ParseText { target, .. } => {
            let ty = target.socket_type();
            Cow::Owned(vec![
                s_in(SocketKey::TEXT, SocketType::Text),
                s_in(SocketKey::FALLBACK, ty),
                s_out(SocketKey::VALUE, ty),
                s_out(SocketKey::VALID, SocketType::Bool),
            ])
        }
        NodeParams::JoinText { .. } => Cow::Borrowed(NODE_JOIN_TEXT),
        NodeParams::TextTemplate { slot_count, .. } => {
            let count = (*slot_count).clamp(1, MAX_TEMPLATE_SLOTS);
            let mut defs = Vec::with_capacity(count + 2);
            defs.push(s_in(SocketKey::TEMPLATE, SocketType::Text));
            for slot in &SocketKey::TEMPLATE_SLOTS[..count] {
                defs.push(s_in(*slot, SocketType::Any));
            }
            defs.push(s_out(SocketKey::TEXT, SocketType::Text));
            Cow::Owned(defs)
        }
        NodeParams::ReplaceText { .. } => Cow::Borrowed(NODE_REPLACE_TEXT),
        NodeParams::TextTransform { op, .. } => Cow::Borrowed(if op.uses_width() {
            NODE_TEXT_TRANSFORM_WIDTH
        } else {
            NODE_TEXT_TRANSFORM
        }),
        NodeParams::SliceSplitText { mode, .. } => Cow::Borrowed(match mode {
            crate::SliceSplitMode::Slice => NODE_SLICE_TEXT,
            crate::SliceSplitMode::SplitPick => NODE_SPLIT_PICK_TEXT,
            crate::SliceSplitMode::Line => NODE_LINE_TEXT,
            crate::SliceSplitMode::RegexExtract => NODE_REGEX_EXTRACT_TEXT,
        }),
        NodeParams::TextInfo { .. } => Cow::Borrowed(NODE_TEXT_INFO),
        NodeParams::TextMatch { op, .. } => Cow::Borrowed(if op.uses_pattern() {
            NODE_TEXT_MATCH_PATTERN
        } else {
            NODE_TEXT_MATCH_EMPTY
        }),
        NodeParams::TextToImage(_) => Cow::Borrowed(NODE_TEXT_TO_IMAGE),
        NodeParams::ImageToText(_) => Cow::Borrowed(NODE_IMAGE_TO_TEXT),
    }
}

pub(crate) fn find_socket(payload: &Payload, key: SocketKey, dir: SocketDir) -> Option<SocketDef> {
    if matches!(payload, Payload::Placeholder(_)) {
        return Some(SocketDef {
            key,
            ty: SocketType::Any,
            dir,
            multi: dir == SocketDir::Out,
            mask: false,
            handle_tag: None,
        });
    }
    socket_defs(payload)
        .iter()
        .copied()
        .find(|def| def.key == key && def.dir == dir)
}

/// Two sockets can be wired when their types are the same.
///
/// Mask inputs are the exception: see [`input_accepts`].
pub fn types_compatible(from: SocketType, to: SocketType) -> bool {
    from == to || from == SocketType::Any || to == SocketType::Any
}

/// True when two optional [`HandleTag`] constraints are compatible.
///
/// An untagged handle (`None`) acts as a generic wildcard handle; two tagged
/// handles must match identically (e.g. `MODEL` == `MODEL`, `MODEL` != `VAE`).
pub fn handle_tags_compatible(from: Option<HandleTag>, to: Option<HandleTag>) -> bool {
    match (from, to) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    }
}

/// True when an output of type `from` may drive `to`.
///
/// A mask input stays a number for sliders and value wires, and also accepts
/// an image used as a per-pixel mask.
pub fn input_accepts(from: SocketType, to: &SocketDef) -> bool {
    if from == SocketType::Any || to.ty == SocketType::Any || from == to.ty {
        return true;
    }
    to.mask && from == SocketType::Image && matches!(to.ty, SocketType::Number | SocketType::Vec2)
}

/// Full socket-definition compatibility check, including [`HandleTag`] matching
/// when both endpoints carry [`SocketType::Handle`].
pub fn socket_defs_compatible(from: &SocketDef, to: &SocketDef) -> bool {
    if !input_accepts(from.ty, to) {
        return false;
    }
    if from.ty == SocketType::Handle && to.ty == SocketType::Handle {
        return handle_tags_compatible(from.handle_tag, to.handle_tag);
    }
    true
}
