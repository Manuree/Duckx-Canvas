//! Node payload data model for processing nodes (`Payload::Node`).
//!
//! Processing caches, preview textures, and active worker state stay out of
//! the document; only authored parameters and output preferences live here.

use std::hash::{Hash, Hasher};

/// Toolbar category grouping for placeable nodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NodeCategory {
    InputOutput,
    ImageProcessing,
    Math,
    Utilities,
}

impl NodeCategory {
    pub const ALL: [NodeCategory; 4] = [
        NodeCategory::InputOutput,
        NodeCategory::ImageProcessing,
        NodeCategory::Math,
        NodeCategory::Utilities,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InputOutput => "input_output",
            Self::ImageProcessing => "image_processing",
            Self::Math => "math",
            Self::Utilities => "utilities",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::InputOutput => "Input / Output",
            Self::ImageProcessing => "Image Processing",
            Self::Math => "Math",
            Self::Utilities => "Utilities",
        }
    }

    pub const fn icon(self) -> &'static str {
        match self {
            Self::InputOutput => "arrows-left-right",
            Self::ImageProcessing => "photo",
            Self::Math => "calculator",
            Self::Utilities => "tools",
        }
    }
}

/// Maximum number of custom channels supported on a [`NodeKind::Channels`] node.
pub const MAX_CUSTOM_CHANNELS: usize = 8;

/// Maximum UTF-8 character count for a custom channel name.
pub const MAX_CUSTOM_CHANNEL_NAME_LEN: usize = 64;

/// Default display name for custom channel slot `index` (`"Alpha 1"`, `"Alpha 2"`, ...).
pub fn default_custom_channel_name(index: usize) -> String {
    format!("Alpha {}", index + 1)
}

/// Picks the smallest `"Alpha N"` (`N >= 1`) not already present (case-insensitively) in `existing`.
pub fn next_custom_channel_name(existing: &[String]) -> String {
    let mut n = 1usize;
    loop {
        let candidate = format!("Alpha {n}");
        let taken = existing
            .iter()
            .any(|name| name.trim().eq_ignore_ascii_case(&candidate));
        if !taken {
            return candidate;
        }
        n += 1;
    }
}

/// Resolves a stored custom channel name to a non-empty label, falling back to [`default_custom_channel_name`].
pub fn resolved_custom_channel_name(name: &str, index: usize) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        default_custom_channel_name(index)
    } else {
        trimmed.to_string()
    }
}

/// Mode for [`NodeKind::Channels`] (split RGBA or combine channels).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ChannelMode {
    #[default]
    Separate,
    Combine,
}

impl ChannelMode {
    pub const ALL: [ChannelMode; 2] = [ChannelMode::Separate, ChannelMode::Combine];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Separate => "separate",
            Self::Combine => "combine",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "separate" => Some(Self::Separate),
            "combine" => Some(Self::Combine),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Separate => "Separate",
            Self::Combine => "Combine",
        }
    }
}

/// Mode for [`NodeKind::VectorXy`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VectorXyMode {
    #[default]
    Separate,
    Combine,
}

impl VectorXyMode {
    pub const ALL: [VectorXyMode; 2] = [VectorXyMode::Separate, VectorXyMode::Combine];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Separate => "separate",
            Self::Combine => "combine",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "separate" => Some(Self::Separate),
            "combine" => Some(Self::Combine),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Separate => "Separate",
            Self::Combine => "Combine",
        }
    }
}

/// Convolution / kernel mode for [`NodeKind::Filters`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FilterMode {
    #[default]
    GaussianBlur,
    BoxBlur,
    Sharpen,
    Emboss,
    Sobel,
    Laplace,
    EdgeDetect,
}

impl FilterMode {
    pub const ALL: [FilterMode; 7] = [
        FilterMode::GaussianBlur,
        FilterMode::BoxBlur,
        FilterMode::Sharpen,
        FilterMode::Emboss,
        FilterMode::Sobel,
        FilterMode::Laplace,
        FilterMode::EdgeDetect,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GaussianBlur => "gaussian_blur",
            Self::BoxBlur => "box_blur",
            Self::Sharpen => "sharpen",
            Self::Emboss => "emboss",
            Self::Sobel => "sobel",
            Self::Laplace => "laplace",
            Self::EdgeDetect => "edge_detect",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "gaussian_blur" => Some(Self::GaussianBlur),
            "box_blur" => Some(Self::BoxBlur),
            "sharpen" => Some(Self::Sharpen),
            "emboss" => Some(Self::Emboss),
            "sobel" => Some(Self::Sobel),
            "laplace" => Some(Self::Laplace),
            "edge_detect" => Some(Self::EdgeDetect),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::GaussianBlur => "Gaussian Blur",
            Self::BoxBlur => "Box Blur",
            Self::Sharpen => "Sharpen",
            Self::Emboss => "Emboss",
            Self::Sobel => "Sobel",
            Self::Laplace => "Laplace",
            Self::EdgeDetect => "Edge Detect",
        }
    }
}

/// Resampling filter for [`NodeKind::ResizeImage`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ResizeFilter {
    Nearest,
    Triangle,
    CatmullRom,
    Gaussian,
    #[default]
    Lanczos3,
}

impl ResizeFilter {
    pub const ALL: [ResizeFilter; 5] = [
        ResizeFilter::Nearest,
        ResizeFilter::Triangle,
        ResizeFilter::CatmullRom,
        ResizeFilter::Gaussian,
        ResizeFilter::Lanczos3,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Nearest => "nearest",
            Self::Triangle => "triangle",
            Self::CatmullRom => "catmull_rom",
            Self::Gaussian => "gaussian",
            Self::Lanczos3 => "lanczos3",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "nearest" => Some(Self::Nearest),
            "triangle" => Some(Self::Triangle),
            "catmull_rom" => Some(Self::CatmullRom),
            "gaussian" => Some(Self::Gaussian),
            "lanczos3" => Some(Self::Lanczos3),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Nearest => "Nearest",
            Self::Triangle => "Triangle",
            Self::CatmullRom => "CatmullRom",
            Self::Gaussian => "Gaussian",
            Self::Lanczos3 => "Lanczos3",
        }
    }
}

/// How [`NodeKind::ResizeImage`] turns a base size into the output size.
///
/// The base is the wired width and height. An axis with no wire uses the
/// incoming image's pixel size. [`ResizeFit::Pixels`] ignores that base and
/// uses the typed width and height.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ResizeFit {
    /// Output is the typed width and height.
    #[default]
    Pixels,
    /// Output is the base multiplied by [`NodeParams`]'s scale percent.
    Scale,
    /// Output keeps the base aspect and sets the long side to `long_edge`.
    LongEdge,
}

impl ResizeFit {
    pub const ALL: [ResizeFit; 3] = [ResizeFit::Pixels, ResizeFit::Scale, ResizeFit::LongEdge];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pixels => "pixels",
            Self::Scale => "scale",
            Self::LongEdge => "long_edge",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "" | "pixels" => Some(Self::Pixels),
            "scale" => Some(Self::Scale),
            "long_edge" => Some(Self::LongEdge),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Pixels => "Pixels",
            Self::Scale => "Scale",
            Self::LongEdge => "Long edge",
        }
    }

    /// Pixel size written by a resize. `base_w` / `base_h` come from wires or the source image.
    pub fn output_size(
        self,
        width: u32,
        height: u32,
        scale: f32,
        long_edge: u32,
        base_w: u32,
        base_h: u32,
    ) -> (u32, u32) {
        let width = width.clamp(1, 16_384);
        let height = height.clamp(1, 16_384);
        let base_w = base_w.clamp(1, 16_384);
        let base_h = base_h.clamp(1, 16_384);
        match self {
            Self::Pixels => (width, height),
            Self::Scale => {
                let factor = if scale.is_finite() {
                    scale.clamp(1.0, 1_000.0)
                } else {
                    100.0
                } / 100.0;
                (
                    clamp_resize_dim(base_w as f32 * factor),
                    clamp_resize_dim(base_h as f32 * factor),
                )
            }
            Self::LongEdge => long_edge_size(base_w, base_h, long_edge),
        }
    }
}

fn clamp_resize_dim(value: f32) -> u32 {
    if !value.is_finite() {
        return 1;
    }
    value.round().clamp(1.0, 16_384.0) as u32
}

fn long_edge_size(base_w: u32, base_h: u32, edge: u32) -> (u32, u32) {
    let edge = edge.clamp(1, 16_384);
    if base_w >= base_h {
        let height = clamp_resize_dim(edge as f32 * base_h as f32 / base_w as f32);
        (edge, height)
    } else {
        let width = clamp_resize_dim(edge as f32 * base_w as f32 / base_h as f32);
        (width, edge)
    }
}

/// Blend mode for [`NodeKind::BlendingEffect`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BlendMode {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
}

impl BlendMode {
    pub const ALL: [BlendMode; 6] = [
        BlendMode::Normal,
        BlendMode::Multiply,
        BlendMode::Screen,
        BlendMode::Overlay,
        BlendMode::Darken,
        BlendMode::Lighten,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Multiply => "multiply",
            Self::Screen => "screen",
            Self::Overlay => "overlay",
            Self::Darken => "darken",
            Self::Lighten => "lighten",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "normal" => Some(Self::Normal),
            "multiply" => Some(Self::Multiply),
            "screen" => Some(Self::Screen),
            "overlay" => Some(Self::Overlay),
            "darken" => Some(Self::Darken),
            "lighten" => Some(Self::Lighten),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Multiply => "Multiply",
            Self::Screen => "Screen",
            Self::Overlay => "Overlay",
            Self::Darken => "Darken",
            Self::Lighten => "Lighten",
        }
    }
}

/// Boolean operator for [`NodeKind::Logic`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LogicOp {
    #[default]
    And,
    Or,
    Xor,
    Nand,
}

impl LogicOp {
    pub const ALL: [LogicOp; 4] = [LogicOp::And, LogicOp::Or, LogicOp::Xor, LogicOp::Nand];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::And => "and",
            Self::Or => "or",
            Self::Xor => "xor",
            Self::Nand => "nand",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "and" => Some(Self::And),
            "or" => Some(Self::Or),
            "xor" => Some(Self::Xor),
            "nand" => Some(Self::Nand),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::And => "AND",
            Self::Or => "OR",
            Self::Xor => "XOR",
            Self::Nand => "NAND",
        }
    }

    pub const fn eval(self, a: bool, b: bool) -> bool {
        match self {
            Self::And => a && b,
            Self::Or => a || b,
            Self::Xor => a ^ b,
            Self::Nand => !(a && b),
        }
    }
}

/// Supported processing, sink, and legacy-placeholder node kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NodeKind {
    // Input / Output
    ImageOutput,
    Value,
    Output,
    ImageInput,
    Blank,
    RgbColor,
    // Image Processing
    Invert,
    Levels,
    Channels,
    Hsl,
    Threshold,
    Filters,
    ResizeImage,
    BlendingEffect,
    Mix,
    Transform,
    // Math
    Math,
    VectorXy,
    Sum,
    // Utilities
    Logic,
    NodeGroup,
}

impl NodeKind {
    pub const ALL: [NodeKind; 21] = [
        NodeKind::ImageOutput,
        NodeKind::Value,
        NodeKind::Output,
        NodeKind::ImageInput,
        NodeKind::Blank,
        NodeKind::RgbColor,
        NodeKind::Invert,
        NodeKind::Levels,
        NodeKind::Channels,
        NodeKind::Hsl,
        NodeKind::Threshold,
        NodeKind::Filters,
        NodeKind::ResizeImage,
        NodeKind::BlendingEffect,
        NodeKind::Mix,
        NodeKind::Transform,
        NodeKind::Math,
        NodeKind::VectorXy,
        NodeKind::Sum,
        NodeKind::Logic,
        NodeKind::NodeGroup,
    ];

    pub fn in_category(cat: NodeCategory) -> impl Iterator<Item = NodeKind> {
        Self::ALL.into_iter().filter(move |k| k.category() == cat)
    }

    pub const fn category(self) -> NodeCategory {
        match self {
            Self::ImageOutput
            | Self::Value
            | Self::Output
            | Self::ImageInput
            | Self::Blank
            | Self::RgbColor => NodeCategory::InputOutput,
            Self::Invert
            | Self::Levels
            | Self::Channels
            | Self::Hsl
            | Self::Threshold
            | Self::Filters
            | Self::ResizeImage
            | Self::BlendingEffect
            | Self::Mix
            | Self::Transform => NodeCategory::ImageProcessing,
            Self::Math | Self::VectorXy | Self::Sum => NodeCategory::Math,
            Self::Logic | Self::NodeGroup => NodeCategory::Utilities,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ImageOutput => "image_output",
            Self::Value => "value",
            Self::Output => "output",
            Self::ImageInput => "image_input",
            Self::Blank => "blank",
            Self::RgbColor => "rgb_color",
            Self::Invert => "invert",
            Self::Levels => "levels",
            Self::Channels => "channels",
            Self::Hsl => "hsl",
            Self::Threshold => "threshold",
            Self::Filters => "filters",
            Self::ResizeImage => "resize_image",
            Self::BlendingEffect => "blending_effect",
            Self::Mix => "mix",
            Self::Transform => "transform",
            Self::Math => "math",
            Self::VectorXy => "vector_xy",
            Self::Sum => "sum",
            Self::Logic => "logic",
            Self::NodeGroup => "node_group",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "image_output" => Some(Self::ImageOutput),
            "value" => Some(Self::Value),
            "output" => Some(Self::Output),
            "image_input" => Some(Self::ImageInput),
            "blank" => Some(Self::Blank),
            "rgb_color" => Some(Self::RgbColor),
            "invert" => Some(Self::Invert),
            "levels" => Some(Self::Levels),
            "channels" => Some(Self::Channels),
            "hsl" => Some(Self::Hsl),
            "threshold" => Some(Self::Threshold),
            "filters" => Some(Self::Filters),
            "resize_image" => Some(Self::ResizeImage),
            "blending_effect" => Some(Self::BlendingEffect),
            "mix" => Some(Self::Mix),
            "transform" => Some(Self::Transform),
            "math" => Some(Self::Math),
            "vector_xy" => Some(Self::VectorXy),
            "sum" => Some(Self::Sum),
            "logic" => Some(Self::Logic),
            "node_group" => Some(Self::NodeGroup),
            _ => None,
        }
    }

    pub const fn default_title(self) -> &'static str {
        match self {
            Self::ImageOutput => "Output Image",
            Self::Value => "Value",
            Self::Output => "Output",
            Self::ImageInput => "Image Input",
            Self::Blank => "Blank",
            Self::RgbColor => "RGB",
            Self::Invert => "Invert",
            Self::Levels => "Levels",
            Self::Channels => "Channels",
            Self::Hsl => "HSL",
            Self::Threshold => "Threshold",
            Self::Filters => "Filters",
            Self::ResizeImage => "Resize Image",
            Self::BlendingEffect => "Blending Effect",
            Self::Mix => "Mix",
            Self::Transform => "Transform",
            Self::Math => "Math",
            Self::VectorXy => "VectorXY",
            Self::Sum => "Sum",
            Self::Logic => "Logic",
            Self::NodeGroup => "Node Group",
        }
    }

    pub const fn icon(self) -> &'static str {
        match self {
            Self::ImageOutput => "photo-scan",
            Self::Value => "circle-dot",
            Self::Output => "logout-2",
            Self::ImageInput => "file-import",
            Self::Blank => "file",
            Self::RgbColor => "color-swatch",
            Self::Invert => "contrast-2",
            Self::Levels => "adjustments",
            Self::Channels => "adjustments-horizontal",
            Self::Hsl => "palette",
            Self::Threshold => "contrast",
            Self::Filters => "grid-dots",
            Self::ResizeImage => "resize",
            Self::BlendingEffect => "layers-intersect",
            Self::Mix => "droplets",
            Self::Transform => "transform",
            Self::Math => "cpu",
            Self::VectorXy => "vector-bezier",
            Self::Sum => "sum",
            Self::Logic => "git-fork",
            Self::NodeGroup => "box",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::ImageOutput => {
                "Pulls upstream image graph, previews at chosen scale, and auto-saves full-res."
            }
            Self::Value => "Constant numeric scalar value.",
            Self::Output => "Displays the incoming number, text, or boolean.",
            Self::ImageInput => {
                "Loads an image file and outputs its pixels plus native size. Canvas Images already expose sockets directly."
            }
            Self::Blank => {
                "Blank page. Width, height, unit, resolution, and background can be driven and read back. Pixels outputs the bitmap size. Inches and centimeters become pixels through PPI."
            }
            Self::RgbColor => "Constant R/G/B color image generator.",
            Self::Invert => "Invert RGB channels by 0–100%.",
            Self::Levels => "Adjust black/white input, gamma, and output tonal range.",
            Self::Channels => {
                "Split RGBA + custom channels or pack RGB, R/G/B/A, and custom channels (TIFF/EXR)."
            }
            Self::Hsl => "Adjust Hue, Saturation, and Lightness.",
            Self::Threshold => "Convert image to binary black/white by luminance cutoff.",
            Self::Filters => "Apply blur, sharpen, emboss, or edge kernels.",
            Self::ResizeImage => {
                "Resize an image. W and H set the output size and stay editable when those sockets are connected. Connected sockets are the base size for Scale, Long edge, and the ratio lock."
            }
            Self::BlendingEffect => {
                "Places Image B at its own pixel size on Image A's canvas, then blends with Photoshop-style modes. Output size follows Image A."
            }
            Self::Mix => {
                "Places Image B at its own pixel size on Image A's canvas. Output size follows Image A."
            }
            Self::Transform => {
                "Moves, rotates, and scales an image around its center. Translation keeps the original top-left as the origin."
            }
            Self::Math => "Arithmetic (+, -, ×, ÷) on two inputs.",
            Self::VectorXy => "Split a vector into X/Y, or combine X/Y into a vector.",
            Self::Sum => "Sum every number wired into Values.",
            Self::Logic => "Boolean logic gate (AND, OR, XOR, NAND).",
            Self::NodeGroup => "Passes a name and a number through one reusable port pair.",
        }
    }

    /// True when this kind has no evaluator yet.
    pub const fn is_placeholder(self) -> bool {
        false
    }

    /// True for fast scalar/utility nodes that evaluate synchronously without waiting for an Output sink.
    pub const fn is_lightweight(self) -> bool {
        matches!(
            self,
            Self::Value
                | Self::Math
                | Self::Output
                | Self::VectorXy
                | Self::Sum
                | Self::Logic
                | Self::NodeGroup
        )
    }

    /// True for terminal sink nodes that trigger upstream image evaluation.
    pub const fn is_sink(self) -> bool {
        matches!(self, Self::ImageOutput)
    }

    pub const fn default_width(self) -> f32 {
        match self {
            Self::Value | Self::Output | Self::Sum => 200.0,
            Self::ImageOutput => 264.0,
            Self::Blank => 280.0,
            _ => 240.0,
        }
    }
}

/// Arithmetic operation for [`NodeKind::Math`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MathOp {
    #[default]
    Add,
    Sub,
    Mul,
    Div,
}

impl MathOp {
    pub const ALL: [MathOp; 4] = [MathOp::Add, MathOp::Sub, MathOp::Mul, MathOp::Div];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Sub => "sub",
            Self::Mul => "mul",
            Self::Div => "div",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "add" => Some(Self::Add),
            "sub" => Some(Self::Sub),
            "mul" => Some(Self::Mul),
            "div" => Some(Self::Div),
            _ => None,
        }
    }

    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "×",
            Self::Div => "÷",
        }
    }

    pub fn eval(self, a: f32, b: f32) -> f32 {
        let out = match self {
            Self::Add => a + b,
            Self::Sub => a - b,
            Self::Mul => a * b,
            Self::Div => {
                if b.abs() <= 1e-6 {
                    0.0
                } else {
                    a / b
                }
            }
        };
        if out.is_finite() { out } else { 0.0 }
    }
}

/// Preview downscale policy for [`NodeKind::ImageOutput`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PreviewResolution {
    /// Percentage of full resolution (presets: 100%, 75%, 50%, 25%).
    Percent(u8),
    /// Longest edge capped at `px` while preserving aspect ratio (e.g., 128px).
    LongEdge(u32),
}

impl Default for PreviewResolution {
    fn default() -> Self {
        Self::Percent(50)
    }
}

impl PreviewResolution {
    pub const PERCENT_PRESETS: [u8; 4] = [100, 75, 50, 25];
    pub const MIN_LONG_EDGE: u32 = 16;
    pub const MAX_LONG_EDGE: u32 = 8192;

    pub fn sanitized(self) -> Self {
        match self {
            Self::Percent(p) => Self::Percent(p.clamp(1, 100)),
            Self::LongEdge(px) => {
                Self::LongEdge(px.clamp(Self::MIN_LONG_EDGE, Self::MAX_LONG_EDGE))
            }
        }
    }

    /// Computes output `(width, height)` from source dimensions `(src_w, src_h)`.
    pub fn target_dimensions(self, src_w: u32, src_h: u32) -> (u32, u32) {
        let w = src_w.max(1);
        let h = src_h.max(1);
        match self.sanitized() {
            Self::Percent(100) => (w, h),
            Self::Percent(p) => {
                let scale = p as f32 / 100.0;
                (
                    ((w as f32 * scale).round() as u32).max(1),
                    ((h as f32 * scale).round() as u32).max(1),
                )
            }
            Self::LongEdge(limit) => {
                let max_side = w.max(h);
                if max_side <= limit {
                    (w, h)
                } else {
                    let scale = limit as f32 / max_side as f32;
                    (
                        ((w as f32 * scale).round() as u32).max(1),
                        ((h as f32 * scale).round() as u32).max(1),
                    )
                }
            }
        }
    }

    pub const fn is_full_res(self) -> bool {
        matches!(self, Self::Percent(100))
    }

    pub fn label(self) -> String {
        match self.sanitized() {
            Self::Percent(p) => format!("{p}%"),
            Self::LongEdge(px) => format!("{px}px"),
        }
    }
}

/// Output Image sink evaluation & auto-save settings.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct OutputSettings {
    pub auto_enabled: bool,
    pub auto_delay_ms: u32,
    pub preview: PreviewResolution,
    pub auto_save_enabled: bool,
    pub auto_save_path: Option<String>,
}

impl Default for OutputSettings {
    fn default() -> Self {
        Self {
            auto_enabled: true,
            auto_delay_ms: Self::DEFAULT_DELAY_MS,
            preview: PreviewResolution::Percent(50),
            auto_save_enabled: false,
            auto_save_path: None,
        }
    }
}

impl OutputSettings {
    pub const DEFAULT_DELAY_MS: u32 = 150;
    pub const MAX_DELAY_MS: u32 = 5000;

    pub fn sanitize(&mut self) {
        self.auto_delay_ms = self.auto_delay_ms.min(Self::MAX_DELAY_MS);
        self.preview = self.preview.sanitized();
        if self
            .auto_save_path
            .as_deref()
            .is_none_or(|p| p.trim().is_empty())
        {
            self.auto_save_path = None;
            self.auto_save_enabled = false;
        }
    }
}

/// Where an Image Input node reads pixels from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImageInputSource {
    Empty,
    /// Canvas image object addressed by its generational id (`canvas:<index>:<generation>`).
    Canvas {
        index: u32,
        generation: u32,
    },
    Path(String),
}

impl ImageInputSource {
    pub fn parse(source: &str) -> Self {
        let trimmed = source.trim();
        if trimmed.is_empty() {
            return Self::Empty;
        }
        if let Some(rest) = trimmed.strip_prefix("canvas:") {
            let mut parts = rest.split(':');
            if let (Some(index), Some(generation), None) =
                (parts.next(), parts.next(), parts.next())
                && let (Ok(index), Ok(generation)) =
                    (index.parse::<u32>(), generation.parse::<u32>())
            {
                return Self::Canvas { index, generation };
            }
        }
        Self::Path(trimmed.to_string())
    }

    pub fn format_canvas(index: u32, generation: u32) -> String {
        format!("canvas:{index}:{generation}")
    }
}

/// Length unit for a [`NodeKind::Blank`] page.
///
/// Pixels are the bitmap size. Inches and centimeters convert through PPI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlankUnit {
    Pixels,
    Inches,
    Centimeters,
}

impl BlankUnit {
    pub const ALL: [BlankUnit; 3] = [Self::Pixels, Self::Inches, Self::Centimeters];
    pub const MIN_PPI: f32 = 1.0;
    pub const MAX_PPI: f32 = 9999.0;
    pub const DEFAULT_PPI: f32 = 72.0;
    pub const MAX_EDGE: f32 = 16_384.0;
    pub const CM_PER_INCH: f32 = 2.54;

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pixels => "px",
            Self::Inches => "in",
            Self::Centimeters => "cm",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "px" => Some(Self::Pixels),
            "in" => Some(Self::Inches),
            "cm" => Some(Self::Centimeters),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Pixels => "Pixels",
            Self::Inches => "Inches",
            Self::Centimeters => "Centimeters",
        }
    }

    pub fn sanitized_ppi(ppi: f32) -> f32 {
        if ppi.is_finite() {
            ppi.clamp(Self::MIN_PPI, Self::MAX_PPI)
        } else {
            Self::DEFAULT_PPI
        }
    }

    /// Converts an authored length into pixels. Does not round or clamp.
    pub fn to_pixels(self, length: f32, ppi: f32) -> f32 {
        let ppi = Self::sanitized_ppi(ppi);
        match self {
            Self::Pixels => length,
            Self::Inches => length * ppi,
            Self::Centimeters => length * ppi / Self::CM_PER_INCH,
        }
    }

    pub fn from_pixels(self, px: f32, ppi: f32) -> f32 {
        let ppi = Self::sanitized_ppi(ppi);
        match self {
            Self::Pixels => px,
            Self::Inches => px / ppi,
            Self::Centimeters => px * Self::CM_PER_INCH / ppi,
        }
    }

    /// Converts `length` between units while keeping the rounded pixel count.
    pub fn convert(length: f32, from: Self, to: Self, ppi: f32) -> f32 {
        let px = from
            .to_pixels(length, ppi)
            .round()
            .clamp(1.0, Self::MAX_EDGE);
        to.from_pixels(px, ppi)
    }

    pub fn pixel_edge(self, length: f32, ppi: f32) -> u32 {
        let px = self.to_pixels(length, ppi);
        if !px.is_finite() {
            return 1;
        }
        px.round().clamp(1.0, Self::MAX_EDGE) as u32
    }

    /// Inclusive range of authored lengths that land on 1..=16384 pixels.
    pub fn length_bounds(self, ppi: f32) -> (f32, f32) {
        (
            self.from_pixels(1.0, ppi),
            self.from_pixels(Self::MAX_EDGE, ppi),
        )
    }
}

/// Page fill for [`NodeKind::Blank`]. Custom RGB is stored beside the mode so it survives switching away.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlankBackground {
    White,
    Black,
    Custom,
    Transparent,
}

impl BlankBackground {
    pub const ALL: [BlankBackground; 4] =
        [Self::White, Self::Black, Self::Custom, Self::Transparent];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::White => "white",
            Self::Black => "black",
            Self::Custom => "custom",
            Self::Transparent => "transparent",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "white" => Some(Self::White),
            "black" => Some(Self::Black),
            "custom" => Some(Self::Custom),
            "transparent" => Some(Self::Transparent),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::White => "White",
            Self::Black => "Black",
            Self::Custom => "Custom",
            Self::Transparent => "Transparent",
        }
    }

    pub fn fill(self, r: f32, g: f32, b: f32) -> [u8; 4] {
        match self {
            Self::White => [255, 255, 255, 255],
            Self::Black => [0, 0, 0, 255],
            Self::Custom => [channel_u8(r), channel_u8(g), channel_u8(b), 255],
            Self::Transparent => [0, 0, 0, 0],
        }
    }
}

fn channel_u8(value: f32) -> u8 {
    if value.is_finite() {
        value.round().clamp(0.0, 255.0) as u8
    } else {
        0
    }
}

fn sanitize_blank_length(length: f32, unit: BlankUnit, ppi: f32, fallback_px: f32) -> f32 {
    let raw = if length.is_finite() {
        length
    } else {
        unit.from_pixels(fallback_px, ppi)
    };
    let px = unit.to_pixels(raw, ppi);
    if !px.is_finite() {
        return unit.from_pixels(fallback_px, ppi);
    }
    let rounded = px.round();
    if (1.0..=BlankUnit::MAX_EDGE).contains(&rounded) {
        return if unit == BlankUnit::Pixels {
            rounded
        } else {
            raw
        };
    }
    unit.from_pixels(rounded.clamp(1.0, BlankUnit::MAX_EDGE), ppi)
}

/// Kind-specific node parameters.
#[derive(Clone, Debug, PartialEq)]
pub enum NodeParams {
    Invert {
        amount: f32,
    },
    Levels {
        in_black: f32,
        in_white: f32,
        gamma: f32,
        out_black: f32,
        out_white: f32,
    },
    ImageOutput(OutputSettings),
    Value {
        value: f32,
    },
    Math {
        op: MathOp,
        a: f32,
        b: f32,
    },
    Output,
    ImageInput {
        source: String,
    },
    Blank {
        width: f32,
        height: f32,
        unit: BlankUnit,
        ppi: f32,
        background: BlankBackground,
        /// Custom color, kept when the background is not [`BlankBackground::Custom`].
        r: f32,
        g: f32,
        b: f32,
    },
    RgbColor {
        r: f32,
        g: f32,
        b: f32,
    },
    Channels {
        mode: ChannelMode,
        custom_channels: Vec<String>,
    },
    Hsl {
        hue: f32,
        saturation: f32,
        lightness: f32,
    },
    Threshold {
        threshold: f32,
    },
    Filters {
        filter: FilterMode,
        radius: f32,
    },
    ResizeImage {
        filter: ResizeFilter,
        fit: ResizeFit,
        width: u32,
        height: u32,
        /// Percent of the base size. `100` keeps the base. Used by [`ResizeFit::Scale`].
        scale: f32,
        /// Target long side in pixels. Used by [`ResizeFit::LongEdge`].
        long_edge: u32,
        /// When set, editing width or height scales the other side to keep the proportion.
        lock_ratio: bool,
    },
    BlendingEffect {
        mode: BlendMode,
        opacity: f32,
    },
    Mix {
        factor: f32,
    },
    Transform {
        x: f32,
        y: f32,
        rotation: f32,
        scale: f32,
    },
    VectorXy {
        mode: VectorXyMode,
        x: f32,
        y: f32,
    },
    Sum,
    Logic {
        op: LogicOp,
        a: bool,
        b: bool,
    },
    NodeGroup,
}

impl NodeParams {
    pub fn default_for(kind: NodeKind) -> Self {
        match kind {
            NodeKind::Invert => Self::Invert { amount: 100.0 },
            NodeKind::Levels => Self::Levels {
                in_black: 0.0,
                in_white: 255.0,
                gamma: 1.0,
                out_black: 0.0,
                out_white: 255.0,
            },
            NodeKind::ImageOutput => Self::ImageOutput(OutputSettings::default()),
            NodeKind::Value => Self::Value { value: 0.0 },
            NodeKind::Math => Self::Math {
                op: MathOp::Add,
                a: 0.0,
                b: 0.0,
            },
            NodeKind::Output => Self::Output,
            NodeKind::ImageInput => Self::ImageInput {
                source: String::new(),
            },
            NodeKind::Blank => Self::Blank {
                width: 1920.0,
                height: 1080.0,
                unit: BlankUnit::Pixels,
                ppi: BlankUnit::DEFAULT_PPI,
                background: BlankBackground::White,
                r: 255.0,
                g: 255.0,
                b: 255.0,
            },
            NodeKind::RgbColor => Self::RgbColor {
                r: 255.0,
                g: 255.0,
                b: 255.0,
            },
            NodeKind::Channels => Self::Channels {
                mode: ChannelMode::Separate,
                custom_channels: Vec::new(),
            },
            NodeKind::Hsl => Self::Hsl {
                hue: 0.0,
                saturation: 0.0,
                lightness: 0.0,
            },
            NodeKind::Threshold => Self::Threshold { threshold: 128.0 },
            NodeKind::Filters => Self::Filters {
                filter: FilterMode::GaussianBlur,
                radius: 2.0,
            },
            NodeKind::ResizeImage => Self::ResizeImage {
                filter: ResizeFilter::Lanczos3,
                fit: ResizeFit::Pixels,
                width: 512,
                height: 512,
                scale: 100.0,
                long_edge: 1920,
                lock_ratio: false,
            },
            NodeKind::BlendingEffect => Self::BlendingEffect {
                mode: BlendMode::Normal,
                opacity: 100.0,
            },
            NodeKind::Mix => Self::Mix { factor: 50.0 },
            NodeKind::Transform => Self::Transform {
                x: 0.0,
                y: 0.0,
                rotation: 0.0,
                scale: 1.0,
            },
            NodeKind::VectorXy => Self::VectorXy {
                mode: VectorXyMode::Separate,
                x: 0.0,
                y: 0.0,
            },
            NodeKind::Sum => Self::Sum,
            NodeKind::Logic => Self::Logic {
                op: LogicOp::And,
                a: false,
                b: false,
            },
            NodeKind::NodeGroup => Self::NodeGroup,
        }
    }

    /// Applies one side of a resize. A locked ratio scales the other side and clamps both to `1..=16384`.
    pub fn apply_locked_resize(
        width: u32,
        height: u32,
        lock_ratio: bool,
        edit_width: bool,
        next: u32,
    ) -> (u32, u32) {
        const MIN: u32 = 1;
        const MAX: u32 = 16_384;
        let width = width.clamp(MIN, MAX);
        let height = height.clamp(MIN, MAX);
        let next = next.clamp(MIN, MAX);
        if !lock_ratio {
            return if edit_width {
                (next, height)
            } else {
                (width, next)
            };
        }
        let (base, other) = if edit_width {
            (width, height)
        } else {
            (height, width)
        };
        let scaled = ((next as f32) * (other as f32) / (base as f32))
            .round()
            .clamp(MIN as f32, MAX as f32) as u32;
        if edit_width {
            (next, scaled)
        } else {
            (scaled, next)
        }
    }

    pub const fn kind(&self) -> NodeKind {
        match self {
            Self::Invert { .. } => NodeKind::Invert,
            Self::Levels { .. } => NodeKind::Levels,
            Self::ImageOutput(_) => NodeKind::ImageOutput,
            Self::Value { .. } => NodeKind::Value,
            Self::Math { .. } => NodeKind::Math,
            Self::Output => NodeKind::Output,
            Self::ImageInput { .. } => NodeKind::ImageInput,
            Self::Blank { .. } => NodeKind::Blank,
            Self::RgbColor { .. } => NodeKind::RgbColor,
            Self::Channels { .. } => NodeKind::Channels,
            Self::Hsl { .. } => NodeKind::Hsl,
            Self::Threshold { .. } => NodeKind::Threshold,
            Self::Filters { .. } => NodeKind::Filters,
            Self::ResizeImage { .. } => NodeKind::ResizeImage,
            Self::BlendingEffect { .. } => NodeKind::BlendingEffect,
            Self::Mix { .. } => NodeKind::Mix,
            Self::Transform { .. } => NodeKind::Transform,
            Self::VectorXy { .. } => NodeKind::VectorXy,
            Self::Sum => NodeKind::Sum,
            Self::Logic { .. } => NodeKind::Logic,
            Self::NodeGroup => NodeKind::NodeGroup,
        }
    }

    /// Bitmap size of a Blank page. `None` for every other kind.
    pub fn blank_pixel_size(&self) -> Option<(u32, u32)> {
        let Self::Blank {
            width,
            height,
            unit,
            ppi,
            ..
        } = self
        else {
            return None;
        };
        Some((
            unit.pixel_edge(*width, *ppi),
            unit.pixel_edge(*height, *ppi),
        ))
    }

    /// Straight RGBA fill of a Blank page. `None` for every other kind.
    pub fn blank_fill(&self) -> Option<[u8; 4]> {
        let Self::Blank {
            background,
            r,
            g,
            b,
            ..
        } = self
        else {
            return None;
        };
        Some(background.fill(*r, *g, *b))
    }

    pub fn sanitize(&mut self) {
        match self {
            Self::Invert { amount } => {
                *amount = clamp_finite(*amount, 0.0, 100.0, 100.0);
            }
            Self::Levels {
                in_black,
                in_white,
                gamma,
                out_black,
                out_white,
            } => {
                *in_black = clamp_finite(*in_black, 0.0, 255.0, 0.0);
                *in_white = clamp_finite(*in_white, 0.0, 255.0, 255.0);
                *gamma = clamp_finite(*gamma, 0.01, 10.0, 1.0);
                *out_black = clamp_finite(*out_black, 0.0, 255.0, 0.0);
                *out_white = clamp_finite(*out_white, 0.0, 255.0, 255.0);
            }
            Self::ImageOutput(output) => output.sanitize(),
            Self::Value { value } => {
                if !value.is_finite() {
                    *value = 0.0;
                }
            }
            Self::Math { a, b, .. } | Self::VectorXy { x: a, y: b, .. } => {
                if !a.is_finite() {
                    *a = 0.0;
                }
                if !b.is_finite() {
                    *b = 0.0;
                }
            }
            Self::Blank {
                width,
                height,
                unit,
                ppi,
                r,
                g,
                b,
                ..
            } => {
                *ppi = BlankUnit::sanitized_ppi(*ppi);
                *width = sanitize_blank_length(*width, *unit, *ppi, 1920.0);
                *height = sanitize_blank_length(*height, *unit, *ppi, 1080.0);
                *r = clamp_finite(*r, 0.0, 255.0, 255.0);
                *g = clamp_finite(*g, 0.0, 255.0, 255.0);
                *b = clamp_finite(*b, 0.0, 255.0, 255.0);
            }
            Self::RgbColor { r, g, b } => {
                *r = clamp_finite(*r, 0.0, 255.0, 255.0);
                *g = clamp_finite(*g, 0.0, 255.0, 255.0);
                *b = clamp_finite(*b, 0.0, 255.0, 255.0);
            }
            Self::Hsl {
                hue,
                saturation,
                lightness,
            } => {
                *hue = clamp_finite(*hue, -180.0, 180.0, 0.0);
                *saturation = clamp_finite(*saturation, -100.0, 100.0, 0.0);
                *lightness = clamp_finite(*lightness, -100.0, 100.0, 0.0);
            }
            Self::Threshold { threshold } => {
                *threshold = clamp_finite(*threshold, 0.0, 255.0, 128.0);
            }
            Self::Filters { radius, .. } => {
                *radius = clamp_finite(*radius, 0.0, 64.0, 2.0);
            }
            Self::ResizeImage {
                width,
                height,
                scale,
                long_edge,
                ..
            } => {
                *width = (*width).clamp(1, 16384);
                *height = (*height).clamp(1, 16384);
                *scale = clamp_finite(*scale, 1.0, 1_000.0, 100.0);
                *long_edge = (*long_edge).clamp(1, 16384);
            }
            Self::BlendingEffect { opacity, .. } => {
                *opacity = clamp_finite(*opacity, 0.0, 100.0, 100.0);
            }
            Self::Mix { factor } => {
                *factor = clamp_finite(*factor, 0.0, 100.0, 50.0);
            }
            Self::Transform {
                x,
                y,
                rotation,
                scale,
            } => {
                *x = clamp_finite(*x, -16_384.0, 16_384.0, 0.0);
                *y = clamp_finite(*y, -16_384.0, 16_384.0, 0.0);
                *rotation = clamp_finite(*rotation, -3_600.0, 3_600.0, 0.0);
                *scale = clamp_finite(*scale, 0.01, 64.0, 1.0);
            }
            Self::Channels {
                custom_channels, ..
            } => {
                custom_channels.truncate(MAX_CUSTOM_CHANNELS);
                for name in custom_channels.iter_mut() {
                    let cleaned: String = name
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(MAX_CUSTOM_CHANNEL_NAME_LEN)
                        .collect();
                    *name = cleaned;
                }
            }
            Self::Output
            | Self::ImageInput { .. }
            | Self::Sum
            | Self::Logic { .. }
            | Self::NodeGroup => {}
        }
    }

    /// Stable hash of computation-affecting fields (excludes `auto_enabled` / `auto_delay_ms` / `auto_save`).
    pub fn eval_hash<H: Hasher>(&self, state: &mut H) {
        self.kind().hash(state);
        match self {
            Self::Invert { amount } => amount.to_bits().hash(state),
            Self::Levels {
                in_black,
                in_white,
                gamma,
                out_black,
                out_white,
            } => {
                in_black.to_bits().hash(state);
                in_white.to_bits().hash(state);
                gamma.to_bits().hash(state);
                out_black.to_bits().hash(state);
                out_white.to_bits().hash(state);
            }
            Self::ImageOutput(output) => {
                output.preview.hash(state);
            }
            Self::Value { value } => value.to_bits().hash(state),
            Self::Math { op, a, b } => {
                op.hash(state);
                a.to_bits().hash(state);
                b.to_bits().hash(state);
            }
            Self::Output | Self::Sum | Self::NodeGroup => {}
            Self::ImageInput { source } => source.hash(state),
            Self::Blank {
                width,
                height,
                unit,
                ppi,
                background,
                r,
                g,
                b,
            } => {
                width.to_bits().hash(state);
                height.to_bits().hash(state);
                unit.hash(state);
                ppi.to_bits().hash(state);
                background.hash(state);
                r.to_bits().hash(state);
                g.to_bits().hash(state);
                b.to_bits().hash(state);
            }
            Self::RgbColor { r, g, b } => {
                r.to_bits().hash(state);
                g.to_bits().hash(state);
                b.to_bits().hash(state);
            }
            Self::Channels {
                mode,
                custom_channels,
            } => {
                mode.hash(state);
                custom_channels.hash(state);
            }
            Self::Hsl {
                hue,
                saturation,
                lightness,
            } => {
                hue.to_bits().hash(state);
                saturation.to_bits().hash(state);
                lightness.to_bits().hash(state);
            }
            Self::Threshold { threshold } => threshold.to_bits().hash(state),
            Self::Filters { filter, radius } => {
                filter.hash(state);
                radius.to_bits().hash(state);
            }
            Self::ResizeImage {
                filter,
                fit,
                width,
                height,
                scale,
                long_edge,
                ..
            } => {
                filter.hash(state);
                fit.hash(state);
                width.hash(state);
                height.hash(state);
                scale.to_bits().hash(state);
                long_edge.hash(state);
            }
            Self::BlendingEffect { mode, opacity } => {
                mode.hash(state);
                opacity.to_bits().hash(state);
            }
            Self::Mix { factor } => factor.to_bits().hash(state),
            Self::Transform {
                x,
                y,
                rotation,
                scale,
            } => {
                x.to_bits().hash(state);
                y.to_bits().hash(state);
                rotation.to_bits().hash(state);
                scale.to_bits().hash(state);
            }
            Self::VectorXy { mode, x, y } => {
                mode.hash(state);
                x.to_bits().hash(state);
                y.to_bits().hash(state);
            }
            Self::Logic { op, a, b } => {
                op.hash(state);
                a.hash(state);
                b.hash(state);
            }
        }
    }
}

fn clamp_finite(value: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

/// Canvas node object payload stored inside `Payload::Node`.
#[derive(Clone, Debug, PartialEq)]
pub struct NodePayload {
    pub params: NodeParams,
    pub width: f32,
    pub height: f32,
    pub collapsed: bool,
    /// Multiplier for authored node UI metrics. Independent of the outer frame.
    pub content_scale: f32,
    /// When set, `sync_height` keeps `width`.
    pub width_locked: bool,
    /// When set, `sync_height` and measured-height writes leave `height` alone.
    pub height_locked: bool,
}

impl NodePayload {
    pub const MAX_WIDTH: f32 = 960.0;
    pub const MAX_HEIGHT: f32 = 2000.0;
    pub const MIN_CONTENT_SCALE: f32 = 0.25;
    pub const MAX_CONTENT_SCALE: f32 = 4.0;

    pub fn new(kind: NodeKind) -> Self {
        let params = NodeParams::default_for(kind);
        let height = Self::computed_height(&params, false);
        Self {
            params,
            width: kind.default_width(),
            height,
            collapsed: false,
            content_scale: 1.0,
            width_locked: true,
            height_locked: false,
        }
    }

    pub fn from_params(mut params: NodeParams, collapsed: bool) -> Self {
        params.sanitize();
        let kind = params.kind();
        let height = Self::computed_height(&params, collapsed);
        Self {
            params,
            width: kind.default_width(),
            height,
            collapsed,
            content_scale: 1.0,
            width_locked: true,
            height_locked: false,
        }
    }

    pub fn kind(&self) -> NodeKind {
        self.params.kind()
    }

    /// Initial world-unit card height matching `NodeCard` content layout at `1.0x`.
    /// Refined at runtime via `Session::set_node_measured_height`.
    pub fn computed_height(params: &NodeParams, collapsed: bool) -> f32 {
        if collapsed {
            return 38.0;
        }
        match params.kind() {
            NodeKind::Value | NodeKind::Output | NodeKind::Sum => 76.0,
            NodeKind::Invert
            | NodeKind::Threshold
            | NodeKind::Mix
            | NodeKind::NodeGroup => 104.0,
            NodeKind::Channels => match params {
                NodeParams::Channels {
                    custom_channels, ..
                } => 136.0 + (custom_channels.len().min(MAX_CUSTOM_CHANNELS) as f32) * 32.0,
                _ => 136.0,
            },
            NodeKind::Transform => 184.0,
            NodeKind::ImageInput | NodeKind::Filters | NodeKind::BlendingEffect => 124.0,
            NodeKind::Blank => match params {
                NodeParams::Blank {
                    background: BlankBackground::Custom,
                    ..
                } => 268.0,
                _ => 236.0,
            },
            NodeKind::RgbColor
            | NodeKind::Hsl
            | NodeKind::Math
            | NodeKind::VectorXy
            | NodeKind::Logic => 156.0,
            NodeKind::ResizeImage => 188.0,
            NodeKind::Levels => 206.0,
            NodeKind::ImageOutput => 196.0,
        }
    }

    /// Clamps width to `[default_width, MAX_WIDTH]` and locks width.
    /// Image Output also clamps and locks height. Other kinds ignore `height`.
    /// Does not change `content_scale` or `params`.
    pub fn set_frame_size(&mut self, width: f32, height: f32) {
        let min_width = self.kind().default_width();
        self.width = clamp_finite(width, min_width, Self::MAX_WIDTH, min_width);
        self.width_locked = true;
        if self.kind() == NodeKind::ImageOutput {
            let min_height = Self::computed_height(&self.params, self.collapsed);
            self.height = clamp_finite(height, min_height, Self::MAX_HEIGHT, min_height);
            self.height_locked = true;
        }
    }

    /// Scales `content_scale` by `factor`. Ignores non-finite or non-positive factors.
    pub fn scale_metrics(&mut self, factor: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        self.content_scale =
            (self.content_scale * factor).clamp(Self::MIN_CONTENT_SCALE, Self::MAX_CONTENT_SCALE);
    }

    pub fn sync_height(&mut self) {
        self.params.sanitize();
        if !self.width_locked {
            self.width = self.kind().default_width();
        }
        if self.height_locked {
            return;
        }
        self.height = Self::computed_height(&self.params, self.collapsed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locked_resize_scales_the_other_side_and_clamps() {
        assert_eq!(
            NodeParams::apply_locked_resize(1920, 1080, true, true, 1280),
            (1280, 720)
        );
        assert_eq!(
            NodeParams::apply_locked_resize(100, 50, true, false, 25),
            (50, 25)
        );
        assert_eq!(
            NodeParams::apply_locked_resize(100, 50, false, true, 80),
            (80, 50)
        );
        assert_eq!(
            NodeParams::apply_locked_resize(100, 50, true, true, 100_000),
            (16_384, 8192)
        );
        assert_eq!(
            NodeParams::apply_locked_resize(10, 10, true, false, 0),
            (1, 1)
        );
    }

    #[test]
    fn resize_fit_keeps_typed_size_and_scales_from_the_base() {
        assert_eq!(
            ResizeFit::Pixels.output_size(1920, 1080, 40.0, 1920, 5000, 2810),
            (1920, 1080)
        );
        assert_eq!(
            ResizeFit::Scale.output_size(1920, 1080, 40.0, 1920, 5000, 2810),
            (2000, 1124)
        );
        assert_eq!(
            ResizeFit::LongEdge.output_size(1920, 1080, 100.0, 1920, 5000, 2810),
            (1920, 1079)
        );
        assert_eq!(
            ResizeFit::parse("")
                .unwrap()
                .output_size(8, 4, 100.0, 1920, 6, 3),
            (8, 4)
        );
    }

    #[test]
    fn preview_resolution_scales_percent_and_long_edge_with_aspect_ratio() {
        assert_eq!(
            PreviewResolution::Percent(100).target_dimensions(3840, 2160),
            (3840, 2160)
        );
        assert_eq!(
            PreviewResolution::Percent(50).target_dimensions(3840, 2160),
            (1920, 1080)
        );
        assert_eq!(
            PreviewResolution::Percent(25).target_dimensions(3840, 2160),
            (960, 540)
        );
        assert_eq!(
            PreviewResolution::LongEdge(128).target_dimensions(3840, 2160),
            (128, 72)
        );
        // Never upscales smaller images
        assert_eq!(
            PreviewResolution::LongEdge(512).target_dimensions(200, 100),
            (200, 100)
        );
    }

    #[test]
    fn output_settings_sanitize_clears_auto_save_without_path() {
        let mut settings = OutputSettings {
            auto_enabled: true,
            auto_delay_ms: 99_999,
            preview: PreviewResolution::LongEdge(4),
            auto_save_enabled: true,
            auto_save_path: Some("   ".to_string()),
        };
        settings.sanitize();
        assert_eq!(settings.auto_delay_ms, OutputSettings::MAX_DELAY_MS);
        assert_eq!(
            settings.preview,
            PreviewResolution::LongEdge(PreviewResolution::MIN_LONG_EDGE)
        );
        assert_eq!(settings.auto_save_path, None);
        assert!(!settings.auto_save_enabled);
    }

    #[test]
    fn set_frame_size_clamps_and_locks() {
        let mut node = NodePayload::new(NodeKind::Invert);
        let params = node.params.clone();
        let creation_height = node.height;
        assert!((creation_height - 104.0).abs() < 1e-4);
        node.scale_metrics(1.5);
        node.set_frame_size(320.0, 180.0);
        assert!((node.width - 320.0).abs() < 1e-4);
        assert!((node.height - creation_height).abs() < 1e-4);
        assert!(node.width_locked);
        assert!(!node.height_locked);
        assert!((node.content_scale - 1.5).abs() < 1e-4);
        assert_eq!(node.params, params);

        node.set_frame_size(10.0, 50_000.0);
        assert!((node.width - NodeKind::Invert.default_width()).abs() < 1e-4);
        assert!((node.height - creation_height).abs() < 1e-4);
        assert!(node.width_locked);
        assert!(!node.height_locked);
        assert!((node.content_scale - 1.5).abs() < 1e-4);
        assert_eq!(node.params, params);

        node.set_frame_size(f32::NAN, f32::NEG_INFINITY);
        assert!((node.width - NodeKind::Invert.default_width()).abs() < 1e-4);
        assert!((node.height - creation_height).abs() < 1e-4);
        assert!(node.width_locked);
        assert!(!node.height_locked);
        assert_eq!(node.params, params);

        let mut image_output = NodePayload::new(NodeKind::ImageOutput);
        image_output.set_frame_size(10.0, 10.0);
        assert!((NodeKind::ImageOutput.default_width() - 264.0).abs() < 1e-4);
        assert!((image_output.width - 264.0).abs() < 1e-4);
        assert!((image_output.height - 196.0).abs() < 1e-4);
        assert!(image_output.width_locked);
        assert!(image_output.height_locked);

        let mut value = NodePayload::new(NodeKind::Value);
        assert!(value.width_locked);
        assert!(!value.height_locked);
        value.set_frame_size(10.0, 10.0);
        assert!((value.width - 200.0).abs() < 1e-4);
        assert!(
            (value.height - NodePayload::computed_height(&value.params, value.collapsed)).abs()
                < 1e-4
        );
        assert!(value.width_locked);
        assert!(!value.height_locked);
    }

    #[test]
    fn sync_height_preserves_locked_frame_and_content_scale() {
        let mut image = NodePayload::new(NodeKind::ImageOutput);
        image.set_frame_size(320.0, 280.0);
        image.scale_metrics(1.5);
        image.sync_height();
        assert!((image.width - 320.0).abs() < 1e-4);
        assert!((image.height - 280.0).abs() < 1e-4);
        assert!((image.content_scale - 1.5).abs() < 1e-4);
        assert!(image.width_locked);
        assert!(image.height_locked);

        let mut invert = NodePayload::new(NodeKind::Invert);
        invert.set_frame_size(320.0, 180.0);
        invert.height = 50.0;
        assert!(invert.width_locked);
        assert!(!invert.height_locked);
        invert.sync_height();
        assert!((invert.width - 320.0).abs() < 1e-4);
        assert!(
            (invert.height - NodePayload::computed_height(&invert.params, invert.collapsed)).abs()
                < 1e-4
        );
        assert!(invert.width_locked);
        assert!(!invert.height_locked);
    }

    #[test]
    fn sync_height_resets_unlocked_node() {
        let mut node = NodePayload::new(NodeKind::Invert);
        node.width = 400.0;
        node.width_locked = false;
        node.height = 50.0;
        node.content_scale = 2.0;
        assert!(!node.width_locked);
        assert!(!node.height_locked);
        node.sync_height();
        assert!((node.width - NodeKind::Invert.default_width()).abs() < 1e-4);
        assert!(
            (node.height - NodePayload::computed_height(&node.params, node.collapsed)).abs() < 1e-4
        );
        assert!((node.content_scale - 2.0).abs() < 1e-4);
        assert!(!node.width_locked);
        assert!(!node.height_locked);
        assert_eq!(node.params, NodeParams::Invert { amount: 100.0 });
    }

    #[test]
    fn scale_metrics_clamps_and_ignores_bad_factor() {
        let mut node = NodePayload::new(NodeKind::Invert);
        let width = node.width;
        let height = node.height;
        let params = node.params.clone();
        node.scale_metrics(1.5);
        assert!((node.content_scale - 1.5).abs() < 1e-4);
        node.scale_metrics(10.0);
        assert!((node.content_scale - NodePayload::MAX_CONTENT_SCALE).abs() < 1e-4);
        node.scale_metrics(0.0);
        node.scale_metrics(-2.0);
        node.scale_metrics(f32::NAN);
        node.scale_metrics(f32::INFINITY);
        assert!((node.content_scale - NodePayload::MAX_CONTENT_SCALE).abs() < 1e-4);
        node.content_scale = 1.0;
        node.scale_metrics(0.1);
        assert!((node.content_scale - NodePayload::MIN_CONTENT_SCALE).abs() < 1e-4);
        assert!((node.width - width).abs() < 1e-4);
        assert!((node.height - height).abs() < 1e-4);
        assert!(node.width_locked);
        assert!(!node.height_locked);
        assert_eq!(node.params, params);
    }

    #[test]
    fn node_registry_covers_all_categories_and_round_trips_kind() {
        let mut count = 0usize;
        for cat in NodeCategory::ALL {
            let kinds: Vec<_> = NodeKind::in_category(cat).collect();
            assert!(!kinds.is_empty());
            count += kinds.len();
        }
        assert_eq!(count, NodeKind::ALL.len());
        for kind in NodeKind::ALL {
            assert_eq!(NodeKind::parse(kind.as_str()), Some(kind));
            let params = NodeParams::default_for(kind);
            assert_eq!(params.kind(), kind);
        }
    }

    #[test]
    fn blank_page_defaults_to_hd_white_and_converts_units_through_ppi() {
        let params = NodeParams::default_for(NodeKind::Blank);
        assert_eq!(params.blank_pixel_size(), Some((1920, 1080)));
        assert_eq!(params.blank_fill(), Some([255, 255, 255, 255]));

        let mut inches = NodeParams::Blank {
            width: 8.5,
            height: 11.0,
            unit: BlankUnit::Inches,
            ppi: 300.0,
            background: BlankBackground::Black,
            r: 12.0,
            g: 34.0,
            b: 56.0,
        };
        assert_eq!(inches.blank_pixel_size(), Some((2550, 3300)));
        assert_eq!(inches.blank_fill(), Some([0, 0, 0, 255]));

        let mut a4 = NodeParams::Blank {
            width: 21.0,
            height: 29.7,
            unit: BlankUnit::Centimeters,
            ppi: 300.0,
            background: BlankBackground::Transparent,
            r: 12.0,
            g: 34.0,
            b: 56.0,
        };
        assert_eq!(a4.blank_pixel_size(), Some((2480, 3508)));
        assert_eq!(a4.blank_fill(), Some([0, 0, 0, 0]));

        let mut pixels = NodeParams::Blank {
            width: 100.0,
            height: 40.0,
            unit: BlankUnit::Pixels,
            ppi: 300.0,
            background: BlankBackground::Custom,
            r: 10.0,
            g: 20.0,
            b: 30.0,
        };
        assert_eq!(pixels.blank_pixel_size(), Some((100, 40)));
        assert_eq!(pixels.blank_fill(), Some([10, 20, 30, 255]));

        let inches_w = BlankUnit::convert(1920.0, BlankUnit::Pixels, BlankUnit::Inches, 72.0);
        assert!((inches_w - (1920.0 / 72.0)).abs() < 1e-3);
        assert_eq!(
            BlankUnit::convert(inches_w, BlankUnit::Inches, BlankUnit::Pixels, 72.0),
            1920.0
        );
        let cm = BlankUnit::convert(8.5, BlankUnit::Inches, BlankUnit::Centimeters, 72.0);
        assert!((cm - 21.59).abs() < 1e-2);

        if let NodeParams::Blank {
            width,
            height,
            ppi,
            r,
            ..
        } = &mut inches
        {
            *width = 1_000.0;
            *height = f32::NAN;
            *ppi = f32::NAN;
            *r = 999.0;
        }
        inches.sanitize();
        let NodeParams::Blank {
            width,
            height,
            ppi,
            r,
            g,
            b,
            background,
            ..
        } = inches
        else {
            panic!("blank");
        };
        assert_eq!(ppi, 72.0);
        assert_eq!(BlankUnit::Inches.pixel_edge(width, ppi), 16_384);
        assert_eq!(BlankUnit::Inches.pixel_edge(height, ppi), 1080);
        assert_eq!(background, BlankBackground::Black);
        assert_eq!((r, g, b), (255.0, 34.0, 56.0));

        if let NodeParams::Blank {
            width,
            unit,
            ppi,
            background,
            ..
        } = &mut a4
        {
            *width = 0.0;
            *unit = BlankUnit::Pixels;
            *ppi = 9_999.0;
            *background = BlankBackground::Custom;
        }
        a4.sanitize();
        assert_eq!(a4.blank_pixel_size().map(|s| s.0), Some(1));
        assert_eq!(a4.blank_fill(), Some([12, 34, 56, 255]));

        pixels.sanitize();
        assert_eq!(pixels.blank_pixel_size(), Some((100, 40)));
    }

    #[test]
    fn channels_custom_names_helpers_and_sanitize() {
        assert_eq!(default_custom_channel_name(0), "Alpha 1");
        assert_eq!(default_custom_channel_name(2), "Alpha 3");
        assert_eq!(next_custom_channel_name(&[]), "Alpha 1");
        assert_eq!(
            next_custom_channel_name(&["alpha 1".to_string(), "Roughness".to_string()]),
            "Alpha 2"
        );
        assert_eq!(resolved_custom_channel_name("  ", 1), "Alpha 2");
        assert_eq!(resolved_custom_channel_name(" Roughness ", 1), "Roughness");

        let mut params = NodeParams::Channels {
            mode: ChannelMode::Combine,
            custom_channels: (0..12)
                .map(|i| {
                    if i == 0 {
                        "\n\t".to_string()
                    } else {
                        format!("Ch{i}\x07")
                    }
                })
                .collect(),
        };
        params.sanitize();
        let NodeParams::Channels {
            custom_channels, ..
        } = &params
        else {
            panic!("channels");
        };
        assert_eq!(custom_channels.len(), MAX_CUSTOM_CHANNELS);
        // Empty names are preserved during sanitize so users can clear & retype.
        assert_eq!(custom_channels[0], "");
        assert_eq!(custom_channels[1], "Ch1");
    }
}
