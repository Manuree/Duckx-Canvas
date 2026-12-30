//! Node payload data model for processing nodes (`Payload::Node`).
//!
//! Processing caches, preview textures, and active worker state stay out of
//! the document; only authored parameters and output preferences live here.

use std::hash::{Hash, Hasher};

use super::ascii_convert::AsciiImageOptions;
use super::bool_nodes::{
    CompareDataType, CompareOp, CompareVecMode, DEFAULT_COMPARE_EPSILON, LogicOp,
    sanitize_compare_epsilon,
};
use super::color_ramp::ColorRampParams;
pub(crate) use super::math_nodes::{ClampMode, MapRangeInterpolation, MathOp, VectorMathOp, VectorSpace};
use super::noise::NoiseParams;
use super::photo_nodes::{
    BlackAndWhiteParams, ColorCalibrationParams, ColorGradingParams, ColorMixerParams,
    CropStraightenParams, DenoiseParams, FilmGrainParams, GlowParams, LensCorrectionParams,
    LightParams, Lut3dParams, OffsetParams, PhotoMaskParams, PresenceParams, ScopesParams,
    SharpenParams, ToneCurveParams, VignetteParams, WhiteBalanceParams,
};
use super::text_nodes::{
    DEFAULT_TEMPLATE_SLOTS, DEFAULT_TEXT_WRAP_WIDTH, ImageToTextParams, MAX_TEMPLATE_SLOTS,
    MAX_TEXT_DECIMALS, MAX_TEXT_PAD_WIDTH, MAX_TEXT_WRAP_WIDTH, ParseTextTarget, SliceSplitMode,
    TextMatchOp, TextToImageParams, TextTransformOp, ToTextColorFormat, ToTextDataType,
};
use crate::data::nodes::{SocketDef, SocketDir, SocketKey, SocketType};

/// Toolbar subcategory grouping for nested flyout menus under a [`NodeCategory`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NodeSubcategory {
    ColorTone,
    DetailEffects,
    GeometryLens,
    CompositeMatte,
    MathScalar,
    Vector,
    BooleanLogic,
    TextInputConvert,
    TextComposeEdit,
    TextInspectMatch,
    TextImageBridge,
}

impl NodeSubcategory {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ColorTone => "color_tone",
            Self::DetailEffects => "detail_effects",
            Self::GeometryLens => "geometry_lens",
            Self::CompositeMatte => "composite_matte",
            Self::MathScalar => "math_scalar",
            Self::Vector => "vector",
            Self::BooleanLogic => "boolean_logic",
            Self::TextInputConvert => "text_input_convert",
            Self::TextComposeEdit => "text_compose_edit",
            Self::TextInspectMatch => "text_inspect_match",
            Self::TextImageBridge => "text_image_bridge",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::ColorTone => "Color & Tone",
            Self::DetailEffects => "Detail & Effects",
            Self::GeometryLens => "Geometry & Lens",
            Self::CompositeMatte => "Composite & Matte",
            Self::MathScalar => "Math",
            Self::Vector => "Vector",
            Self::BooleanLogic => "Boolean & Logic",
            Self::TextInputConvert => "Input & Convert",
            Self::TextComposeEdit => "Compose & Edit",
            Self::TextInspectMatch => "Inspect & Match",
            Self::TextImageBridge => "Image & Text",
        }
    }

    pub const fn icon(self) -> &'static str {
        match self {
            Self::ColorTone => "palette",
            Self::DetailEffects => "sparkles",
            Self::GeometryLens => "crop",
            Self::CompositeMatte => "stack-2",
            Self::MathScalar => "math-function",
            Self::Vector => "vector-triangle",
            Self::BooleanLogic => "git-branch",
            Self::TextInputConvert => "arrows-exchange",
            Self::TextComposeEdit => "letter-case",
            Self::TextInspectMatch => "search",
            Self::TextImageBridge => "photo-scan",
        }
    }
}

/// Toolbar category grouping for placeable nodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NodeCategory {
    InputOutput,
    ImageProcessing,
    /// Vector path geometry. Path objects on the canvas stay on the Path tool;
    /// this shelf is for nodes that read or write a path socket.
    Path,
    Text,
    Math,
    Ai,
    Utilities,
}

impl NodeCategory {
    pub const ALL: [NodeCategory; 7] = [
        NodeCategory::InputOutput,
        NodeCategory::ImageProcessing,
        NodeCategory::Path,
        NodeCategory::Text,
        NodeCategory::Math,
        NodeCategory::Ai,
        NodeCategory::Utilities,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InputOutput => "input_output",
            Self::ImageProcessing => "image_processing",
            Self::Path => "path",
            Self::Text => "text",
            Self::Math => "math",
            Self::Ai => "ai",
            Self::Utilities => "utilities",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::InputOutput => "I/O",
            Self::ImageProcessing => "Image",
            Self::Path => "Path",
            Self::Text => "Text",
            Self::Math => "Math & Logic",
            Self::Ai => "AI",
            Self::Utilities => "Utilities",
        }
    }

    pub const fn subcategories(self) -> &'static [NodeSubcategory] {
        match self {
            Self::ImageProcessing => &[
                NodeSubcategory::ColorTone,
                NodeSubcategory::DetailEffects,
                NodeSubcategory::GeometryLens,
                NodeSubcategory::CompositeMatte,
            ],
            Self::Math => &[
                NodeSubcategory::MathScalar,
                NodeSubcategory::Vector,
                NodeSubcategory::BooleanLogic,
            ],
            Self::Text => &[
                NodeSubcategory::TextInputConvert,
                NodeSubcategory::TextComposeEdit,
                NodeSubcategory::TextInspectMatch,
                NodeSubcategory::TextImageBridge,
            ],
            _ => &[],
        }
    }

    pub const fn icon(self) -> &'static str {
        match self {
            Self::InputOutput => "arrows-left-right",
            Self::ImageProcessing => "photo",
            Self::Path => "vector-spline",
            Self::Text => "typography",
            Self::Math => "calculator",
            Self::Ai => "sparkles",
            Self::Utilities => "tools",
        }
    }
}

/// Output mode for [`NodeKind::Ai`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AiOutputMode {
    #[default]
    Auto,
    Text,
    Image,
    Svg,
    Any,
}

impl AiOutputMode {
    pub const ALL: [AiOutputMode; 5] = [
        Self::Auto,
        Self::Text,
        Self::Image,
        Self::Svg,
        Self::Any,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Text => "text",
            Self::Image => "image",
            Self::Svg => "svg",
            Self::Any => "any",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Text => "Text",
            Self::Image => "Image",
            Self::Svg => "SVG",
            Self::Any => "Any",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "text" => Some(Self::Text),
            "image" => Some(Self::Image),
            "svg" => Some(Self::Svg),
            "any" => Some(Self::Any),
            _ => None,
        }
    }
}

/// A single attachment item stored on [`NodeKind::Prompt`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PromptAttachment {
    /// Live reference to an object on canvas via its persistent [`Object::key`](crate::Object::key).
    CanvasObject { key: String },
    /// Local filesystem path (lazy-read only when the AI node runs).
    File { path: String },
}

impl PromptAttachment {
    /// Trims surrounding whitespace, returning `None` if the key/path is empty.
    pub fn normalized(self) -> Option<Self> {
        match self {
            Self::CanvasObject { key } => {
                let k = key.trim();
                (!k.is_empty()).then(|| Self::CanvasObject { key: k.to_string() })
            }
            Self::File { path } => {
                let p = path.trim();
                (!p.is_empty()).then(|| Self::File { path: p.to_string() })
            }
        }
    }

    pub fn canvas_key(&self) -> Option<&str> {
        match self {
            Self::CanvasObject { key } => Some(key.as_str()),
            Self::File { .. } => None,
        }
    }

    pub fn file_path(&self) -> Option<&str> {
        match self {
            Self::File { path } => Some(path.as_str()),
            Self::CanvasObject { .. } => None,
        }
    }
}

/// Parameters and cached outputs for [`NodeKind::Ai`].
///
/// Heavy image bytes are stored in `Document`'s deduplicated `AssetStore` and
/// referenced only by `last_image_asset`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct AiNodeParams {
    pub system_prompt: String,
    pub provider_id: String,
    pub model: String,
    pub output_mode: AiOutputMode,
    pub last_text: String,
    pub last_svg: String,
    pub last_any: String,
    pub last_image_asset: Option<crate::AssetId>,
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
    HighPass,
    Maximum,
    Minimum,
}

impl FilterMode {
    pub const ALL: [FilterMode; 10] = [
        FilterMode::GaussianBlur,
        FilterMode::BoxBlur,
        FilterMode::Sharpen,
        FilterMode::Emboss,
        FilterMode::Sobel,
        FilterMode::Laplace,
        FilterMode::EdgeDetect,
        FilterMode::HighPass,
        FilterMode::Maximum,
        FilterMode::Minimum,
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
            Self::HighPass => "high_pass",
            Self::Maximum => "maximum",
            Self::Minimum => "minimum",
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
            "high_pass" => Some(Self::HighPass),
            "maximum" => Some(Self::Maximum),
            "minimum" => Some(Self::Minimum),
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
            Self::HighPass => "High Pass",
            Self::Maximum => "Maximum",
            Self::Minimum => "Minimum",
        }
    }
}

/// Aperture shape for [`NodeKind::DepthOfField`].
///
/// Circle and Disc both render as the analytic disc. Blades is a regular
/// polygon inscribed in that disc (`blades`, `bokeh_rotation`, `bokeh_roundness`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BokehShape {
    #[default]
    Circle,
    Disc,
    Blades,
}

impl BokehShape {
    pub const ALL: [BokehShape; 3] = [BokehShape::Circle, BokehShape::Disc, BokehShape::Blades];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Circle => "circle",
            Self::Disc => "disc",
            Self::Blades => "blades",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "circle" => Some(Self::Circle),
            "disc" => Some(Self::Disc),
            "blades" => Some(Self::Blades),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Circle => "Circle",
            Self::Disc => "Disc",
            Self::Blades => "Blades",
        }
    }
}

/// Color pair for axial aberration on [`LensEffects`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AxialFringe {
    #[default]
    RedBlue,
    BlueYellow,
    GreenPurple,
}

impl AxialFringe {
    pub const ALL: [AxialFringe; 3] = [
        AxialFringe::RedBlue,
        AxialFringe::BlueYellow,
        AxialFringe::GreenPurple,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RedBlue => "red-blue",
            Self::BlueYellow => "blue-yellow",
            Self::GreenPurple => "green-purple",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "red-blue" => Some(Self::RedBlue),
            "blue-yellow" => Some(Self::BlueYellow),
            "green-purple" => Some(Self::GreenPurple),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::RedBlue => "Red / Blue",
            Self::BlueYellow => "Blue / Yellow",
            Self::GreenPurple => "Green / Purple",
        }
    }
}

/// Lens artifacts for [`NodeKind::DepthOfField`]. Each amount is `0..=1`.
/// Zero leaves that artifact off. Other kernel settings stay at the library defaults.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LensEffects {
    pub catseye: f32,
    pub astigmatism: f32,
    pub barndoors: f32,
    pub axial: f32,
    pub axial_colors: AxialFringe,
    pub eclipsed: bool,
}

impl Default for LensEffects {
    fn default() -> Self {
        Self {
            catseye: 0.0,
            astigmatism: 0.0,
            barndoors: 0.0,
            axial: 0.0,
            axial_colors: AxialFringe::RedBlue,
            eclipsed: false,
        }
    }
}

impl LensEffects {
    pub fn is_off(self) -> bool {
        self.catseye == 0.0
            && self.astigmatism == 0.0
            && self.barndoors == 0.0
            && self.axial == 0.0
            && self.axial_colors == AxialFringe::RedBlue
            && !self.eclipsed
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

/// How [`NodeKind::ResizeImage`] turns the connected image's size into the output size.
///
/// The base is that image's full pixel size. [`ResizeFit::Pixels`] uses New W
/// and New H when connected, otherwise the typed width and height.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ResizeFit {
    /// Uses New W and New H when connected, otherwise the typed width and height.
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

    /// Pixel size written by a resize. `base_w` / `base_h` are the connected image's full size.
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
    // Group 1 — Normal
    #[default]
    Normal,
    Dissolve,
    // Group 2 — Darken
    Darken,
    Multiply,
    ColorBurn,
    LinearBurn,
    DarkerColor,
    // Group 3 — Lighten
    Lighten,
    Screen,
    ColorDodge,
    LinearDodge,
    LighterColor,
    // Group 4 — Contrast
    Overlay,
    SoftLight,
    HardLight,
    VividLight,
    LinearLight,
    PinLight,
    HardMix,
    // Group 5 — Comparative
    Difference,
    Exclusion,
    Subtract,
    Divide,
    // Group 6 — Component
    Hue,
    Saturation,
    Color,
    Luminosity,
    // Group 7 — Extra
    Reflect,
    Glow,
    Negation,
    Xor,
}

impl BlendMode {
    pub const ALL: [BlendMode; 31] = [
        // Normal
        BlendMode::Normal,
        BlendMode::Dissolve,
        // Darken
        BlendMode::Darken,
        BlendMode::Multiply,
        BlendMode::ColorBurn,
        BlendMode::LinearBurn,
        BlendMode::DarkerColor,
        // Lighten
        BlendMode::Lighten,
        BlendMode::Screen,
        BlendMode::ColorDodge,
        BlendMode::LinearDodge,
        BlendMode::LighterColor,
        // Contrast
        BlendMode::Overlay,
        BlendMode::SoftLight,
        BlendMode::HardLight,
        BlendMode::VividLight,
        BlendMode::LinearLight,
        BlendMode::PinLight,
        BlendMode::HardMix,
        // Comparative
        BlendMode::Difference,
        BlendMode::Exclusion,
        BlendMode::Subtract,
        BlendMode::Divide,
        // Component
        BlendMode::Hue,
        BlendMode::Saturation,
        BlendMode::Color,
        BlendMode::Luminosity,
        // Extra
        BlendMode::Reflect,
        BlendMode::Glow,
        BlendMode::Negation,
        BlendMode::Xor,
    ];

    /// Blend modes grouped by family for separated UI menus and schema listings.
    pub const GROUPS: &'static [&'static [BlendMode]] = &[
        &[BlendMode::Normal, BlendMode::Dissolve],
        &[
            BlendMode::Darken,
            BlendMode::Multiply,
            BlendMode::ColorBurn,
            BlendMode::LinearBurn,
            BlendMode::DarkerColor,
        ],
        &[
            BlendMode::Lighten,
            BlendMode::Screen,
            BlendMode::ColorDodge,
            BlendMode::LinearDodge,
            BlendMode::LighterColor,
        ],
        &[
            BlendMode::Overlay,
            BlendMode::SoftLight,
            BlendMode::HardLight,
            BlendMode::VividLight,
            BlendMode::LinearLight,
            BlendMode::PinLight,
            BlendMode::HardMix,
        ],
        &[
            BlendMode::Difference,
            BlendMode::Exclusion,
            BlendMode::Subtract,
            BlendMode::Divide,
        ],
        &[
            BlendMode::Hue,
            BlendMode::Saturation,
            BlendMode::Color,
            BlendMode::Luminosity,
        ],
        &[
            BlendMode::Reflect,
            BlendMode::Glow,
            BlendMode::Negation,
            BlendMode::Xor,
        ],
    ];

    pub const fn is_separable(self) -> bool {
        !matches!(
            self,
            Self::DarkerColor
                | Self::LighterColor
                | Self::Hue
                | Self::Saturation
                | Self::Color
                | Self::Luminosity
        )
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Dissolve => "dissolve",
            Self::Darken => "darken",
            Self::Multiply => "multiply",
            Self::ColorBurn => "color_burn",
            Self::LinearBurn => "linear_burn",
            Self::DarkerColor => "darker_color",
            Self::Lighten => "lighten",
            Self::Screen => "screen",
            Self::ColorDodge => "color_dodge",
            Self::LinearDodge => "linear_dodge",
            Self::LighterColor => "lighter_color",
            Self::Overlay => "overlay",
            Self::SoftLight => "soft_light",
            Self::HardLight => "hard_light",
            Self::VividLight => "vivid_light",
            Self::LinearLight => "linear_light",
            Self::PinLight => "pin_light",
            Self::HardMix => "hard_mix",
            Self::Difference => "difference",
            Self::Exclusion => "exclusion",
            Self::Subtract => "subtract",
            Self::Divide => "divide",
            Self::Hue => "hue",
            Self::Saturation => "saturation",
            Self::Color => "color",
            Self::Luminosity => "luminosity",
            Self::Reflect => "reflect",
            Self::Glow => "glow",
            Self::Negation => "negation",
            Self::Xor => "xor",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "normal" => return Some(Self::Normal),
            "dissolve" => return Some(Self::Dissolve),
            "darken" => return Some(Self::Darken),
            "multiply" => return Some(Self::Multiply),
            "color_burn" => return Some(Self::ColorBurn),
            "linear_burn" => return Some(Self::LinearBurn),
            "darker_color" => return Some(Self::DarkerColor),
            "lighten" => return Some(Self::Lighten),
            "screen" => return Some(Self::Screen),
            "color_dodge" => return Some(Self::ColorDodge),
            "linear_dodge" => return Some(Self::LinearDodge),
            "lighter_color" => return Some(Self::LighterColor),
            "overlay" => return Some(Self::Overlay),
            "soft_light" => return Some(Self::SoftLight),
            "hard_light" => return Some(Self::HardLight),
            "vivid_light" => return Some(Self::VividLight),
            "linear_light" => return Some(Self::LinearLight),
            "pin_light" => return Some(Self::PinLight),
            "hard_mix" => return Some(Self::HardMix),
            "difference" => return Some(Self::Difference),
            "exclusion" => return Some(Self::Exclusion),
            "subtract" => return Some(Self::Subtract),
            "divide" => return Some(Self::Divide),
            "hue" => return Some(Self::Hue),
            "saturation" => return Some(Self::Saturation),
            "color" => return Some(Self::Color),
            "luminosity" => return Some(Self::Luminosity),
            "reflect" => return Some(Self::Reflect),
            "glow" => return Some(Self::Glow),
            "negation" => return Some(Self::Negation),
            "xor" => return Some(Self::Xor),
            _ => {}
        }

        let normalized: String = name
            .chars()
            .filter(|c| !matches!(c, ' ' | '_' | '-' | '(' | ')'))
            .flat_map(|c| c.to_lowercase())
            .collect();

        match normalized.as_str() {
            "normal" => Some(Self::Normal),
            "dissolve" => Some(Self::Dissolve),
            "darken" => Some(Self::Darken),
            "multiply" => Some(Self::Multiply),
            "colorburn" => Some(Self::ColorBurn),
            "linearburn" => Some(Self::LinearBurn),
            "darkercolor" => Some(Self::DarkerColor),
            "lighten" => Some(Self::Lighten),
            "screen" => Some(Self::Screen),
            "colordodge" => Some(Self::ColorDodge),
            "lineardodge" | "lineardodgeadd" | "add" | "plus" => Some(Self::LinearDodge),
            "lightercolor" => Some(Self::LighterColor),
            "overlay" => Some(Self::Overlay),
            "softlight" => Some(Self::SoftLight),
            "hardlight" => Some(Self::HardLight),
            "vividlight" => Some(Self::VividLight),
            "linearlight" => Some(Self::LinearLight),
            "pinlight" => Some(Self::PinLight),
            "hardmix" => Some(Self::HardMix),
            "difference" => Some(Self::Difference),
            "exclusion" => Some(Self::Exclusion),
            "subtract" => Some(Self::Subtract),
            "divide" => Some(Self::Divide),
            "hue" => Some(Self::Hue),
            "saturation" => Some(Self::Saturation),
            "color" => Some(Self::Color),
            "luminosity" => Some(Self::Luminosity),
            "reflect" => Some(Self::Reflect),
            "glow" => Some(Self::Glow),
            "negation" => Some(Self::Negation),
            "xor" => Some(Self::Xor),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Dissolve => "Dissolve",
            Self::Darken => "Darken",
            Self::Multiply => "Multiply",
            Self::ColorBurn => "Color Burn",
            Self::LinearBurn => "Linear Burn",
            Self::DarkerColor => "Darker Color",
            Self::Lighten => "Lighten",
            Self::Screen => "Screen",
            Self::ColorDodge => "Color Dodge",
            Self::LinearDodge => "Linear Dodge (Add)",
            Self::LighterColor => "Lighter Color",
            Self::Overlay => "Overlay",
            Self::SoftLight => "Soft Light",
            Self::HardLight => "Hard Light",
            Self::VividLight => "Vivid Light",
            Self::LinearLight => "Linear Light",
            Self::PinLight => "Pin Light",
            Self::HardMix => "Hard Mix",
            Self::Difference => "Difference",
            Self::Exclusion => "Exclusion",
            Self::Subtract => "Subtract",
            Self::Divide => "Divide",
            Self::Hue => "Hue",
            Self::Saturation => "Saturation",
            Self::Color => "Color",
            Self::Luminosity => "Luminosity",
            Self::Reflect => "Reflect",
            Self::Glow => "Glow",
            Self::Negation => "Negation",
            Self::Xor => "XOR",
        }
    }
}

/// Maximum number of blend layers supported on a [`NodeKind::BlendingEffect`] ("Layers") node.
pub const MAX_BLEND_LAYERS: usize = 8;

/// Maximum UTF-8 character count for a blend layer name.
pub const MAX_BLEND_LAYER_NAME_LEN: usize = 64;

/// Default display name for blend layer slot `index` (`"Layer 1"`, `"Layer 2"`, ...).
pub fn default_blend_layer_name(index: usize) -> String {
    format!("Layer {}", index + 1)
}

/// Picks the smallest `"Layer N"` (`N >= 1`) not already present (case-insensitively) in `existing`.
pub fn next_blend_layer_name(existing: &[BlendLayer]) -> String {
    let mut n = 1usize;
    loop {
        let candidate = format!("Layer {n}");
        let taken = existing
            .iter()
            .any(|layer| layer.name.trim().eq_ignore_ascii_case(&candidate));
        if !taken {
            return candidate;
        }
        n += 1;
    }
}

/// Resolves a stored blend layer name to a non-empty label, falling back to [`default_blend_layer_name`].
pub fn resolved_blend_layer_name(name: &str, index: usize) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        default_blend_layer_name(index)
    } else {
        trimmed.to_string()
    }
}

/// One compositing layer inside [`NodeParams::BlendingEffect`] ("Layers").
#[derive(Clone, Debug, PartialEq)]
pub struct BlendLayer {
    pub name: String,
    pub mode: BlendMode,
    pub opacity: f32,
    pub visible: bool,
    pub collapsed: bool,
}

impl BlendLayer {
    /// Creates a visible, expanded `Normal` layer at `100%` opacity with the given `name`.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            mode: BlendMode::Normal,
            opacity: 100.0,
            visible: true,
            collapsed: false,
        }
    }
}

impl Default for BlendLayer {
    fn default() -> Self {
        Self::new(default_blend_layer_name(0))
    }
}

/// Boolean operator for [`NodeKind::Logic`] is defined in [`super::bool_nodes::LogicOp`].

/// Lowest pixels-per-canvas-unit stored on [`NodeKind::Rasterize`].
pub const RASTER_SCALE_MIN: f32 = 0.25;
/// Highest pixels-per-canvas-unit stored on [`NodeKind::Rasterize`].
pub const RASTER_SCALE_MAX: f32 = 64.0;
/// Default Rasterize multiplier. Two pixels per canvas unit.
pub const RASTER_SCALE_DEFAULT: f32 = 2.0;

/// Clamps a Rasterize multiplier into [`RASTER_SCALE_MIN`]..=[`RASTER_SCALE_MAX`].
pub fn sanitize_raster_scale(scale: f32) -> f32 {
    clamp_finite(
        scale,
        RASTER_SCALE_MIN,
        RASTER_SCALE_MAX,
        RASTER_SCALE_DEFAULT,
    )
}

/// Minimum/maximum repeat count per axis for [`NodeKind::Tile`].
pub const TILE_COUNT_MIN: u32 = 1;
pub const TILE_COUNT_MAX: u32 = 128;
/// Maximum output edge in pixels for [`NodeKind::Tile`].
pub const TILE_MAX_EDGE: u32 = 16_384;

/// Output sizing strategy for [`NodeKind::Tile`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TileSizeMode {
    /// Multiplies the input dimensions by `columns × rows`.
    #[default]
    Expand,
    /// Keeps the input dimensions and fits `columns × rows` tiles inside.
    KeepSize,
}

impl TileSizeMode {
    pub const ALL: [TileSizeMode; 2] = [TileSizeMode::Expand, TileSizeMode::KeepSize];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Expand => "expand",
            Self::KeepSize => "keep_size",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "expand" => Some(Self::Expand),
            "keep_size" => Some(Self::KeepSize),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Expand => "Expand",
            Self::KeepSize => "Keep Size",
        }
    }
}

/// Converts a scalar socket value to a sanitized tile repeat count (`1..=128`).
pub fn tile_count_from_number(value: f32) -> u32 {
    if !value.is_finite() {
        return TILE_COUNT_MIN;
    }
    value
        .round()
        .clamp(TILE_COUNT_MIN as f32, TILE_COUNT_MAX as f32) as u32
}

/// Computes the full-resolution output pixel dimensions for [`NodeKind::Tile`].
///
/// Returns an error when [`TileSizeMode::Expand`] would exceed [`TILE_MAX_EDGE`].
pub fn tile_output_size(
    src_w: u32,
    src_h: u32,
    columns: u32,
    rows: u32,
    size_mode: TileSizeMode,
) -> Result<(u32, u32), String> {
    let src_w = src_w.max(1);
    let src_h = src_h.max(1);
    let cols = columns.clamp(TILE_COUNT_MIN, TILE_COUNT_MAX);
    let rows = rows.clamp(TILE_COUNT_MIN, TILE_COUNT_MAX);
    match size_mode {
        TileSizeMode::KeepSize => Ok((src_w.min(TILE_MAX_EDGE), src_h.min(TILE_MAX_EDGE))),
        TileSizeMode::Expand => {
            let out_w = u64::from(src_w) * u64::from(cols);
            let out_h = u64::from(src_h) * u64::from(rows);
            if out_w > u64::from(TILE_MAX_EDGE) || out_h > u64::from(TILE_MAX_EDGE) {
                return Err(format!(
                    "Tile output {out_w}×{out_h} exceeds the {TILE_MAX_EDGE}px maximum edge"
                ));
            }
            Ok((out_w as u32, out_h as u32))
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
    Color,
    // Image Processing — Color & Tone
    Light,
    WhiteBalance,
    ToneCurve,
    ColorMixer,
    ColorGrading,
    ColorCalibration,
    BlackAndWhite,
    Lut3d,
    ColorRamp,
    Invert,
    Levels,
    Hsl,
    Threshold,
    // Image Processing — Detail & Effects
    Presence,
    Sharpen,
    Denoise,
    Vignette,
    FilmGrain,
    Glow,
    DepthOfField,
    Filters,
    Noise,
    ImageToAscii,
    // Image Processing — Geometry & Lens
    CropStraighten,
    LensCorrection,
    Offset,
    ResizeImage,
    Transform,
    Tile,
    // Image Processing — Composite & Matte
    BlendingEffect,
    Mix,
    ChromaKey,
    Channels,
    PhotoMask,
    Rasterize,
    Scopes,
    // Path
    CreateOutline,
    FillStroke,
    // Text
    Text,
    ToText,
    ParseText,
    JoinText,
    TextTemplate,
    ReplaceText,
    TextTransform,
    SliceSplitText,
    TextInfo,
    TextMatch,
    TextToImage,
    ImageToText,
    // Math & Logic
    Math,
    VectorMath,
    MapRange,
    Clamp,
    VectorXy,
    Sum,
    Boolean,
    Logic,
    Compare,
    IfElse,
    // AI
    Prompt,
    Ai,
    // Utilities
    NodeGroup,
    /// Compact auto-typed wire hub (1 input -> N outputs).
    Reroute,
    /// Outputs inside a node group. Sockets mirror the group's inputs.
    GroupInput,
    /// Inputs inside a node group. Sockets mirror the group's outputs.
    GroupOutput,
    /// Plugin-defined or forward-compatible custom node.
    Custom,
}

impl NodeKind {
    pub const ALL: [NodeKind; 70] = [
        NodeKind::ImageOutput,
        NodeKind::Value,
        NodeKind::Output,
        NodeKind::ImageInput,
        NodeKind::Blank,
        NodeKind::Color,
        // Color & Tone
        NodeKind::Light,
        NodeKind::WhiteBalance,
        NodeKind::ToneCurve,
        NodeKind::ColorMixer,
        NodeKind::ColorGrading,
        NodeKind::ColorCalibration,
        NodeKind::BlackAndWhite,
        NodeKind::Lut3d,
        NodeKind::ColorRamp,
        NodeKind::Invert,
        NodeKind::Levels,
        NodeKind::Hsl,
        NodeKind::Threshold,
        // Detail & Effects
        NodeKind::Presence,
        NodeKind::Sharpen,
        NodeKind::Denoise,
        NodeKind::Vignette,
        NodeKind::FilmGrain,
        NodeKind::Glow,
        NodeKind::DepthOfField,
        NodeKind::Filters,
        NodeKind::Noise,
        NodeKind::ImageToAscii,
        // Geometry & Lens
        NodeKind::CropStraighten,
        NodeKind::LensCorrection,
        NodeKind::Offset,
        NodeKind::ResizeImage,
        NodeKind::Transform,
        NodeKind::Tile,
        // Composite & Matte
        NodeKind::BlendingEffect,
        NodeKind::Mix,
        NodeKind::ChromaKey,
        NodeKind::Channels,
        NodeKind::PhotoMask,
        NodeKind::Rasterize,
        NodeKind::Scopes,
        // Path
        NodeKind::CreateOutline,
        NodeKind::FillStroke,
        // Text
        NodeKind::Text,
        NodeKind::ToText,
        NodeKind::ParseText,
        NodeKind::JoinText,
        NodeKind::TextTemplate,
        NodeKind::ReplaceText,
        NodeKind::TextTransform,
        NodeKind::SliceSplitText,
        NodeKind::TextInfo,
        NodeKind::TextMatch,
        NodeKind::TextToImage,
        NodeKind::ImageToText,
        // Math & Logic
        NodeKind::Math,
        NodeKind::VectorMath,
        NodeKind::MapRange,
        NodeKind::Clamp,
        NodeKind::VectorXy,
        NodeKind::Sum,
        NodeKind::Boolean,
        NodeKind::Logic,
        NodeKind::Compare,
        NodeKind::IfElse,
        // AI
        NodeKind::Prompt,
        NodeKind::Ai,
        // Utilities
        NodeKind::NodeGroup,
        NodeKind::Reroute,
    ];

    pub fn in_category(cat: NodeCategory) -> impl Iterator<Item = NodeKind> {
        Self::ALL.into_iter().filter(move |k| k.category() == cat)
    }

    pub fn in_subcategory(sub: NodeSubcategory) -> impl Iterator<Item = NodeKind> {
        Self::ALL
            .into_iter()
            .filter(move |k| k.subcategory() == Some(sub))
    }

    pub const fn subcategory(self) -> Option<NodeSubcategory> {
        match self {
            Self::Light
            | Self::WhiteBalance
            | Self::ToneCurve
            | Self::ColorMixer
            | Self::ColorGrading
            | Self::ColorCalibration
            | Self::BlackAndWhite
            | Self::Lut3d
            | Self::ColorRamp
            | Self::Invert
            | Self::Levels
            | Self::Hsl
            | Self::Threshold => Some(NodeSubcategory::ColorTone),
            Self::Presence
            | Self::Sharpen
            | Self::Denoise
            | Self::Vignette
            | Self::FilmGrain
            | Self::Glow
            | Self::DepthOfField
            | Self::Filters
            | Self::Noise => Some(NodeSubcategory::DetailEffects),
            Self::CropStraighten
            | Self::LensCorrection
            | Self::Offset
            | Self::ResizeImage
            | Self::Transform
            | Self::Tile => Some(NodeSubcategory::GeometryLens),
            Self::BlendingEffect
            | Self::Mix
            | Self::ChromaKey
            | Self::Channels
            | Self::PhotoMask
            | Self::Rasterize
            | Self::Scopes => Some(NodeSubcategory::CompositeMatte),
            Self::Math | Self::MapRange | Self::Clamp | Self::Sum => {
                Some(NodeSubcategory::MathScalar)
            }
            Self::VectorMath | Self::VectorXy => Some(NodeSubcategory::Vector),
            Self::Boolean | Self::Logic | Self::Compare | Self::IfElse => {
                Some(NodeSubcategory::BooleanLogic)
            }
            Self::Text | Self::ToText | Self::ParseText => Some(NodeSubcategory::TextInputConvert),
            Self::JoinText
            | Self::TextTemplate
            | Self::ReplaceText
            | Self::TextTransform
            | Self::SliceSplitText => Some(NodeSubcategory::TextComposeEdit),
            Self::TextInfo | Self::TextMatch => Some(NodeSubcategory::TextInspectMatch),
            Self::ImageToAscii | Self::TextToImage | Self::ImageToText => {
                Some(NodeSubcategory::TextImageBridge)
            }
            _ => None,
        }
    }

    pub const fn category(self) -> NodeCategory {
        match self {
            Self::ImageOutput
            | Self::Value
            | Self::Output
            | Self::ImageInput
            | Self::Blank
            | Self::Color => NodeCategory::InputOutput,
            Self::Light
            | Self::WhiteBalance
            | Self::ToneCurve
            | Self::ColorMixer
            | Self::ColorGrading
            | Self::ColorCalibration
            | Self::BlackAndWhite
            | Self::Lut3d
            | Self::ColorRamp
            | Self::Invert
            | Self::Levels
            | Self::Channels
            | Self::Hsl
            | Self::Threshold
            | Self::Presence
            | Self::Sharpen
            | Self::Denoise
            | Self::Vignette
            | Self::FilmGrain
            | Self::Glow
            | Self::ChromaKey
            | Self::Filters
            | Self::CropStraighten
            | Self::LensCorrection
            | Self::Offset
            | Self::ResizeImage
            | Self::BlendingEffect
            | Self::Mix
            | Self::Transform
            | Self::Tile
            | Self::DepthOfField
            | Self::Noise
            | Self::PhotoMask
            | Self::Rasterize
            | Self::Scopes => NodeCategory::ImageProcessing,
            Self::CreateOutline | Self::FillStroke => NodeCategory::Path,
            Self::ImageToAscii
            | Self::Text
            | Self::ToText
            | Self::ParseText
            | Self::JoinText
            | Self::TextTemplate
            | Self::ReplaceText
            | Self::TextTransform
            | Self::SliceSplitText
            | Self::TextInfo
            | Self::TextMatch
            | Self::TextToImage
            | Self::ImageToText => NodeCategory::Text,
            Self::Math
            | Self::VectorMath
            | Self::MapRange
            | Self::Clamp
            | Self::VectorXy
            | Self::Sum
            | Self::Boolean
            | Self::Logic
            | Self::Compare
            | Self::IfElse => NodeCategory::Math,
            Self::Prompt | Self::Ai => NodeCategory::Ai,
            Self::NodeGroup | Self::Reroute | Self::Custom => NodeCategory::Utilities,
            Self::GroupInput | Self::GroupOutput => NodeCategory::InputOutput,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ImageOutput => "image_output",
            Self::Value => "value",
            Self::Output => "output",
            Self::ImageInput => "image_input",
            Self::Blank => "blank",
            Self::Color => "color",
            Self::Light => "light",
            Self::WhiteBalance => "white_balance",
            Self::ToneCurve => "tone_curve",
            Self::ColorMixer => "color_mixer",
            Self::ColorGrading => "color_grading",
            Self::ColorCalibration => "color_calibration",
            Self::BlackAndWhite => "black_and_white",
            Self::Lut3d => "lut_3d",
            Self::ColorRamp => "color_ramp",
            Self::Invert => "invert",
            Self::Levels => "levels",
            Self::Channels => "channels",
            Self::Hsl => "hsl",
            Self::Threshold => "threshold",
            Self::Presence => "presence",
            Self::Sharpen => "sharpen",
            Self::Denoise => "denoise",
            Self::Vignette => "vignette",
            Self::FilmGrain => "film_grain",
            Self::Glow => "glow",
            Self::ChromaKey => "chroma_key",
            Self::Filters => "filters",
            Self::CropStraighten => "crop_straighten",
            Self::LensCorrection => "lens_correction",
            Self::Offset => "offset",
            Self::ResizeImage => "resize_image",
            Self::BlendingEffect => "blending_effect",
            Self::Mix => "mix",
            Self::Transform => "transform",
            Self::Tile => "tile",
            Self::DepthOfField => "depth_of_field",
            Self::Noise => "noise",
            Self::ImageToAscii => "image_to_ascii",
            Self::PhotoMask => "photo_mask",
            Self::Rasterize => "rasterize",
            Self::Scopes => "scopes",
            Self::Math => "math",
            Self::VectorMath => "vector_math",
            Self::MapRange => "map_range",
            Self::Clamp => "clamp",
            Self::VectorXy => "vector_xy",
            Self::Sum => "sum",
            Self::Boolean => "boolean",
            Self::Logic => "logic",
            Self::Compare => "compare",
            Self::IfElse => "if_else",
            Self::Prompt => "prompt",
            Self::Ai => "ai",
            Self::NodeGroup => "node_group",
            Self::Reroute => "reroute",
            Self::GroupInput => "group_input",
            Self::GroupOutput => "group_output",
            Self::CreateOutline => "create_outline",
            Self::FillStroke => "fill_stroke",
            Self::Text => "text",
            Self::ToText => "to_text",
            Self::ParseText => "parse_text",
            Self::JoinText => "join_text",
            Self::TextTemplate => "text_template",
            Self::ReplaceText => "replace_text",
            Self::TextTransform => "text_transform",
            Self::SliceSplitText => "slice_split_text",
            Self::TextInfo => "text_info",
            Self::TextMatch => "text_match",
            Self::TextToImage => "text_to_image",
            Self::ImageToText => "image_to_text",
            Self::Custom => "custom",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "image_output" => Some(Self::ImageOutput),
            "value" => Some(Self::Value),
            "output" => Some(Self::Output),
            "image_input" => Some(Self::ImageInput),
            "blank" => Some(Self::Blank),
            "color" => Some(Self::Color),
            "light" | "exposure" => Some(Self::Light),
            "white_balance" | "wb" => Some(Self::WhiteBalance),
            "tone_curve" | "curves" | "curve" => Some(Self::ToneCurve),
            "color_mixer" | "selective_hsl" => Some(Self::ColorMixer),
            "color_grading" => Some(Self::ColorGrading),
            "color_calibration" | "calibration" => Some(Self::ColorCalibration),
            "black_and_white" | "bw" | "bw_mix" => Some(Self::BlackAndWhite),
            "lut_3d" | "lut" | "3d_lut" => Some(Self::Lut3d),
            "color_ramp" => Some(Self::ColorRamp),
            "invert" => Some(Self::Invert),
            "levels" => Some(Self::Levels),
            "channels" => Some(Self::Channels),
            "hsl" => Some(Self::Hsl),
            "threshold" => Some(Self::Threshold),
            "presence" => Some(Self::Presence),
            "sharpen" => Some(Self::Sharpen),
            "denoise" | "noise_reduction" => Some(Self::Denoise),
            "vignette" => Some(Self::Vignette),
            "film_grain" => Some(Self::FilmGrain),
            "glow" | "bloom" => Some(Self::Glow),
            "chroma_key" => Some(Self::ChromaKey),
            "filters" => Some(Self::Filters),
            "crop_straighten" | "crop" => Some(Self::CropStraighten),
            "lens_correction" => Some(Self::LensCorrection),
            "offset" => Some(Self::Offset),
            "resize_image" => Some(Self::ResizeImage),
            "blending_effect" => Some(Self::BlendingEffect),
            "mix" => Some(Self::Mix),
            "transform" => Some(Self::Transform),
            "tile" => Some(Self::Tile),
            "depth_of_field" => Some(Self::DepthOfField),
            "noise" => Some(Self::Noise),
            "image_to_ascii" | "ascii" => Some(Self::ImageToAscii),
            "photo_mask" => Some(Self::PhotoMask),
            "rasterize" => Some(Self::Rasterize),
            "scopes" | "histogram" => Some(Self::Scopes),
            "math" => Some(Self::Math),
            "vector_math" => Some(Self::VectorMath),
            "map_range" => Some(Self::MapRange),
            "clamp" => Some(Self::Clamp),
            "vector_xy" => Some(Self::VectorXy),
            "sum" => Some(Self::Sum),
            "boolean" => Some(Self::Boolean),
            "logic" | "boolean_math" => Some(Self::Logic),
            "compare" => Some(Self::Compare),
            "if_else" => Some(Self::IfElse),
            "prompt" | "ai_prompt" => Some(Self::Prompt),
            "ai" | "llm" | "ai_agent" => Some(Self::Ai),
            "node_group" => Some(Self::NodeGroup),
            "reroute" | "junction" | "hub" => Some(Self::Reroute),
            "group_input" => Some(Self::GroupInput),
            "group_output" => Some(Self::GroupOutput),
            "create_outline" => Some(Self::CreateOutline),
            "fill_stroke" => Some(Self::FillStroke),
            "text" | "string" | "text_input" => Some(Self::Text),
            "to_text" | "to_string" | "format_value" => Some(Self::ToText),
            "parse_text" | "text_to_value" | "parse_number" => Some(Self::ParseText),
            "join_text" | "join_strings" | "concat" => Some(Self::JoinText),
            "text_template" | "template" | "format_text" => Some(Self::TextTemplate),
            "replace_text" | "replace" | "string_replace" => Some(Self::ReplaceText),
            "text_transform" | "string_ops" | "case" => Some(Self::TextTransform),
            "slice_split_text" | "slice_text" | "split_text" | "substring" => {
                Some(Self::SliceSplitText)
            }
            "text_info" | "string_length" | "text_stats" => Some(Self::TextInfo),
            "text_match" | "string_match" | "contains" | "regex_match" => Some(Self::TextMatch),
            "text_to_image" | "render_text" | "text_image" => Some(Self::TextToImage),
            "image_to_text" | "ocr" | "ocr_node" | "extract_text" => Some(Self::ImageToText),
            "custom" => Some(Self::Custom),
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
            Self::Color => "Color",
            Self::Light => "Light",
            Self::WhiteBalance => "White Balance",
            Self::ToneCurve => "Curve",
            Self::ColorMixer => "Color Mixer",
            Self::ColorGrading => "Color Grading",
            Self::ColorCalibration => "Color Calibration",
            Self::BlackAndWhite => "B&W Mix",
            Self::Lut3d => "3D LUT",
            Self::ColorRamp => "Color Ramp",
            Self::Invert => "Invert",
            Self::Levels => "Levels",
            Self::Channels => "Channels",
            Self::Hsl => "HSL",
            Self::Threshold => "Threshold",
            Self::Presence => "Presence",
            Self::Sharpen => "Sharpen",
            Self::Denoise => "Denoise",
            Self::Vignette => "Vignette",
            Self::FilmGrain => "Film Grain",
            Self::Glow => "Glow",
            Self::ChromaKey => "Chroma Key",
            Self::Filters => "Filters",
            Self::CropStraighten => "Crop & Straighten",
            Self::LensCorrection => "Lens Correction",
            Self::Offset => "Offset",
            Self::ResizeImage => "Resize Image",
            Self::BlendingEffect => "Layers",
            Self::Mix => "Mix",
            Self::Transform => "Transform",
            Self::Tile => "Tile",
            Self::DepthOfField => "Depth of Field",
            Self::Noise => "Noise",
            Self::ImageToAscii => "Image to ASCII",
            Self::PhotoMask => "Photo Mask",
            Self::Rasterize => "Rasterize",
            Self::Scopes => "Scopes",
            Self::Math => "Math",
            Self::VectorMath => "Vector Math",
            Self::MapRange => "Map Range",
            Self::Clamp => "Clamp",
            Self::VectorXy => "VectorXY",
            Self::Sum => "Sum",
            Self::Boolean => "Boolean",
            Self::Logic => "Boolean Math",
            Self::Compare => "Compare",
            Self::IfElse => "If...Else",
            Self::Prompt => "Prompt",
            Self::Ai => "AI",
            Self::NodeGroup => "Node Group",
            Self::Reroute => "Reroute",
            Self::GroupInput => "Group Input",
            Self::GroupOutput => "Group Output",
            Self::CreateOutline => "Create Outline",
            Self::FillStroke => "Fill & Stroke",
            Self::Text => "Text",
            Self::ToText => "To Text",
            Self::ParseText => "Parse Text",
            Self::JoinText => "Join Text",
            Self::TextTemplate => "Template",
            Self::ReplaceText => "Replace Text",
            Self::TextTransform => "Text Transform",
            Self::SliceSplitText => "Slice & Split",
            Self::TextInfo => "Text Info",
            Self::TextMatch => "Text Match",
            Self::TextToImage => "Text to Image",
            Self::ImageToText => "Image to Text (OCR)",
            Self::Custom => "Plugin Node",
        }
    }

    pub const fn icon(self) -> &'static str {
        match self {
            Self::ImageOutput => "photo-scan",
            Self::Value => "number-123",
            Self::Output => "logout-2",
            Self::ImageInput => "file-import",
            Self::Blank => "file",
            Self::Color => "palette",
            Self::Light => "exposure",
            Self::WhiteBalance => "temperature",
            Self::ToneCurve => "chart-line",
            Self::ColorMixer => "color-swatch",
            Self::ColorGrading => "color-filter",
            Self::ColorCalibration => "adjustments-horizontal",
            Self::BlackAndWhite => "contrast-2",
            Self::Lut3d => "cube",
            Self::ColorRamp => "rainbow",
            Self::Invert => "contrast-2",
            Self::Levels => "adjustments",
            Self::Channels => "color-filter",
            Self::Hsl => "palette",
            Self::Threshold => "contrast",
            Self::Presence => "contrast",
            Self::Sharpen => "focus-2",
            Self::Denoise => "droplet-half-2",
            Self::Vignette => "circle-dashed",
            Self::FilmGrain => "grain",
            Self::Glow => "sun-high",
            Self::ChromaKey => "color-picker",
            Self::Filters => "grid-dots",
            Self::CropStraighten => "crop",
            Self::LensCorrection => "lens-convex",
            Self::Offset => "arrows-move",
            Self::ResizeImage => "resize",
            Self::BlendingEffect => "stack-2",
            Self::Mix => "stack",
            Self::Transform => "transform-point",
            Self::Tile => "grid-pattern",
            Self::DepthOfField => "aperture",
            Self::Noise => "grain",
            Self::ImageToAscii => "photo-scan",
            Self::PhotoMask => "mask",
            Self::Rasterize => "photo",
            Self::Scopes => "chart-histogram",
            Self::Math => "math-function",
            Self::VectorMath => "vector-triangle",
            Self::MapRange => "arrows-diff",
            Self::Clamp => "brackets-contain",
            Self::VectorXy => "vector-bezier",
            Self::Sum => "sum",
            Self::Boolean => "toggle-left",
            Self::Logic => "logic-and",
            Self::Compare => "scale",
            Self::IfElse => "git-branch",
            Self::Prompt => "prompt",
            Self::Ai => "sparkles",
            Self::NodeGroup => "box",
            Self::Reroute => "circle-dot",
            Self::GroupInput => "login-2",
            Self::GroupOutput => "logout-2",
            Self::CreateOutline => "vector-bezier",
            Self::FillStroke => "brush",
            Self::Text => "letter-t",
            Self::ToText => "arrows-exchange",
            Self::ParseText => "number-123",
            Self::JoinText => "arrows-join-2",
            Self::TextTemplate => "braces",
            Self::ReplaceText => "replace",
            Self::TextTransform => "letter-case",
            Self::SliceSplitText => "scissors",
            Self::TextInfo => "info-circle",
            Self::TextMatch => "search",
            Self::TextToImage => "text-caption",
            Self::ImageToText => "text-recognition",
            Self::Custom => "plug",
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
                "Loads an image file and outputs its pixels, pixel width, pixel height, and name. Canvas Images already expose sockets directly."
            }
            Self::Blank => {
                "Blank page. Width, height, unit, resolution, and background can be driven and read back. Background is a flat color or a linear gradient. Pixels outputs the bitmap size. Inches and centimeters become pixels through PPI."
            }
            Self::Color => "Solid color or linear gradient fill. Outputs a Color value and an RGBA image that automatically matches the target canvas size.",
            Self::Light => "Linear exposure (EV), perceptual contrast, and edge-preserving highlights, shadows, whites, and blacks recovery.",
            Self::WhiteBalance => "Adjust color temperature, tint, skin-aware vibrance, and saturation.",
            Self::ToneCurve => "Interactive monotone cubic spline curves for RGB, R, G, B, and Luma channels.",
            Self::ColorMixer => "Selective 8-band HSL mixer for hue, saturation, and luminance adjustments.",
            Self::ColorGrading => "3-way Shadows, Midtones, Highlights, and Global color grading wheels with blending and balance.",
            Self::ColorCalibration => "Shadow tint and RGB primary hue/saturation calibration matrix.",
            Self::BlackAndWhite => "Monochrome conversion with 8-band color filter weights and optional split tint.",
            Self::Lut3d => "Apply an Adobe/Resolve .cube 3D LUT using tetrahedral or trilinear interpolation.",
            Self::ColorRamp => {
                "Maps scalar or image luminance values to colors and alpha along a multi-stop gradient (RGB, HSV, or HSL)."
            }
            Self::Invert => "Invert RGB channels by 0–100%.",
            Self::Levels => "Adjust black/white input, gamma, and output tonal range.",
            Self::Channels => {
                "Split RGBA + custom channels or pack RGB, R/G/B/A, and custom channels (TIFF/EXR)."
            }
            Self::Hsl => "Adjust Hue, Saturation, and Lightness.",
            Self::Threshold => "Convert image to binary black/white by luminance cutoff.",
            Self::Presence => "Micro-texture, midtone clarity, and atmospheric dehaze adjustments.",
            Self::Sharpen => "Luminance unsharp mask with radius, detail emphasis, and edge masking.",
            Self::Denoise => "Edge-preserving luminance and chroma noise reduction.",
            Self::Vignette => "Radial edge darkening or brightening with midpoint, roundness, feather, and highlight protection.",
            Self::FilmGrain => "Deterministic halide film grain with size, roughness, chromatic toggle, and tonal weighting.",
            Self::Glow => "Linear-light highlight bloom with threshold, radius, spread, and warm film halation.",
            Self::ChromaKey => {
                "Keys out a target color in YCbCr space with generalized despill and matte refinement. Outputs straight RGBA and a BW matte."
            }
            Self::Filters => "Apply blur, sharpen, emboss, edge, high pass, maximum, or minimum kernels.",
            Self::CropStraighten => "Crop with aspect presets, straighten horizon with auto-inscribed bounds, and flip H/V.",
            Self::LensCorrection => "Correct barrel/pincushion distortion, chromatic aberration, purple fringing, and keystone perspective.",
            Self::Offset => "Shift image horizontally and vertically with wrap-around, repeat edge, or transparent fill.",
            Self::ResizeImage => {
                "Resize an image. The connected image supplies the size. New W and New H set the Pixels output and can be wired from another image. Scale and Long edge use that image size."
            }
            Self::BlendingEffect => {
                "Composites dynamic layers bottom-to-top, with per-layer blend mode, opacity/mask, visibility, naming, and ordering. The bottom-most visible layer acts as the base canvas and defines output size."
            }
            Self::Mix => {
                "Places Image B at its own pixel size on Image A's canvas. Output size follows Image A."
            }
            Self::Transform => {
                "Moves, rotates, and scales an image around its center. Translation keeps the original top-left as the origin."
            }
            Self::Tile => {
                "Repeats an image in a grid. Expand multiplies dimensions by Columns × Rows; Keep Size fits all tiles inside the original size. Supports mirroring and brick/stagger offsets."
            }
            Self::DepthOfField => {
                "Blurs an image by a depth map, in linear light. Range widens the sharp band around Focus. Max caps the blur and follows Size until set. With no depth map, Size is a uniform blur radius."
            }
            Self::Noise => {
                "Procedural noise image. Kind, fractal, and color stay on the node. Number sockets drive scale, seed, and the rest. A wired image sets the size and can warp the field."
            }
            Self::ImageToAscii => {
                "Converts a connected RGBA image into ASCII art and drives connected Ascii Artboard or Text objects."
            }
            Self::PhotoMask => "Generates linear gradient, radial gradient, luminosity range, or color range grayscale masks.",
            Self::Rasterize => {
                "Bakes one connected canvas object into an RGBA image. Scale is pixels per canvas unit, from 0.25 to 64. The long edge still stops at 4096. This does not use the context menu's automatic photo density."
            }
            Self::Scopes => "Pass-through image monitor displaying Histogram, Waveform, RGB Parade, or Vectorscope.",
            Self::Math => {
                "Blender-style scalar math (41 ops). Accepts Numbers or Images per pixel (optional 0–1 clamp)."
            }
            Self::VectorMath => {
                "3D vector math (27 ops: dot, cross, normalize, reflect, refract, etc.). Signed -1..1 mode supports normal maps."
            }
            Self::MapRange => {
                "Remaps a value or image from [From Min, From Max] to [To Min, To Max] with linear, stepped, or smooth interpolation."
            }
            Self::Clamp => {
                "Constrains a value or image between Min and Max (Min Max or Range mode)."
            }
            Self::VectorXy => "Split a vector into X/Y, or combine X/Y into a vector.",
            Self::Sum => "Sum every number wired into Values.",
            Self::Boolean => "Constant boolean (true/false) value.",
            Self::Logic => {
                "Blender-style boolean math (AND, OR, NOT, NAND, NOR, XNOR, XOR, IMPLY, NIMPLY)."
            }
            Self::Compare => "Compares two Numbers, Vectors, Colors, or Texts and outputs a Boolean.",
            Self::IfElse => {
                "Switches between True and False branches based on Condition. Evaluates only the active branch."
            }
            Self::Prompt => "Multimodal prompt with text and attachments (canvas objects or local files). Wire into an AI node's Prompt socket.",
            Self::Ai => "Runs a configured AI provider manually when triggered. Wire a Prompt node into its Prompt socket (or wire Text, Image, SVG, or File inputs directly). Outputs Text, Image, Path, and Any.",
            Self::NodeGroup => {
                "Groups inner nodes. Pin a parameter to expose an input. Publish an output for a socket that leaves the group."
            }
            Self::Reroute => {
                "Compact wire hub that auto-adapts to any socket type. Swap its single input wire to redirect all downstream connections."
            }
            Self::GroupInput => "Outputs of this node are the inputs of the group.",
            Self::GroupOutput => "Inputs of this node are the outputs of the group.",
            Self::CreateOutline => {
                "Converts a connected Text object into editable vector glyph outlines."
            }
            Self::FillStroke => {
                "Paints fill and stroke onto a vector path and writes that path to connected path objects."
            }
            Self::Text => "Constant text string value (single-line or multi-line).",
            Self::ToText => "Formats a Number, Boolean, Vector, or Color into a Text string.",
            Self::ParseText => "Parses a Text string into a Number, Boolean, or Color with a fallback and Valid flag.",
            Self::JoinText => "Joins multiple wired Text inputs together with a delimiter.",
            Self::TextTemplate => "Fills placeholders like {a}, {b} (or {0}, {1}) with wired values of any lightweight type.",
            Self::ReplaceText => "Finds and replaces plain text or regular expressions ($1 captures supported).",
            Self::TextTransform => "Transforms text case, whitespace, lines, slugify, or strips basic Markdown.",
            Self::SliceSplitText => "Slices characters, splits and picks by index, selects a line, or extracts via regex.",
            Self::TextInfo => "Measures character, word, and line counts plus empty status.",
            Self::TextMatch => "Tests Contains, Starts With, Ends With, Equals, Regex Match, or Is Empty.",
            Self::TextToImage => "Renders inline or wired text directly to an RGBA image with font, alignment, color, background, and padding.",
            Self::ImageToText => "Extracts text from a connected image using OpenThai 2.2, PP-OCRv6, ocrs, or AI Vision when triggered.",
            Self::Custom => "Plugin-defined processing node.",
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
                | Self::Output
                | Self::VectorXy
                | Self::Sum
                | Self::Boolean
                | Self::Logic
                | Self::Compare
                | Self::IfElse
                | Self::Text
                | Self::ToText
                | Self::ParseText
                | Self::JoinText
                | Self::TextTemplate
                | Self::ReplaceText
                | Self::TextTransform
                | Self::SliceSplitText
                | Self::TextInfo
                | Self::TextMatch
                | Self::Prompt
                | Self::NodeGroup
                | Self::Reroute
                | Self::GroupInput
                | Self::GroupOutput
        )
    }

    /// True for terminal sink nodes that trigger upstream image evaluation.
    pub const fn is_sink(self) -> bool {
        matches!(self, Self::ImageOutput | Self::ImageToAscii)
    }

    pub const fn default_width(self) -> f32 {
        match self {
            Self::Reroute => 24.0,
            Self::Value
            | Self::Output
            | Self::Sum
            | Self::Boolean
            | Self::GroupInput
            | Self::GroupOutput => 200.0,
            Self::MapRange
            | Self::Compare
            | Self::IfElse
            | Self::Text
            | Self::TextTemplate
            | Self::ReplaceText
            | Self::SliceSplitText
            | Self::TextMatch => 248.0,
            Self::ChromaKey
            | Self::VectorMath
            | Self::Light
            | Self::WhiteBalance
            | Self::Presence
            | Self::Vignette
            | Self::FilmGrain
            | Self::Glow
            | Self::Sharpen
            | Self::Denoise
            | Self::Lut3d
            | Self::BlackAndWhite
            | Self::ColorCalibration
            | Self::Offset => 260.0,
            Self::ImageOutput
            | Self::ImageToAscii
            | Self::TextToImage
            | Self::ImageToText
            | Self::CropStraighten
            | Self::LensCorrection
            | Self::PhotoMask => 264.0,
            Self::Blank | Self::BlendingEffect | Self::ToneCurve | Self::ColorMixer | Self::Scopes | Self::Prompt => 280.0,
            Self::ColorRamp => 288.0,
            Self::ColorGrading => 292.0,
            Self::Tile => 300.0,
            Self::DepthOfField | Self::Ai => 320.0,
            _ => 240.0,
        }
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

/// Output file format for [`NodeKind::ImageOutput`] and headless export.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OutputImageFormat {
    #[default]
    Png,
    Jpeg,
    Tiff,
    Exr,
    WebP,
    Bmp,
    Tga,
    Qoi,
    Hdr,
    Pnm,
}

impl OutputImageFormat {
    pub const ALL: [OutputImageFormat; 10] = [
        OutputImageFormat::Png,
        OutputImageFormat::Jpeg,
        OutputImageFormat::Tiff,
        OutputImageFormat::Exr,
        OutputImageFormat::WebP,
        OutputImageFormat::Bmp,
        OutputImageFormat::Tga,
        OutputImageFormat::Qoi,
        OutputImageFormat::Hdr,
        OutputImageFormat::Pnm,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Tiff => "tiff",
            Self::Exr => "exr",
            Self::WebP => "webp",
            Self::Bmp => "bmp",
            Self::Tga => "tga",
            Self::Qoi => "qoi",
            Self::Hdr => "hdr",
            Self::Pnm => "pnm",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        let norm = raw.trim().trim_start_matches('.').to_ascii_lowercase();
        match norm.as_str() {
            "png" => Some(Self::Png),
            "jpg" | "jpeg" => Some(Self::Jpeg),
            "tif" | "tiff" => Some(Self::Tiff),
            "exr" => Some(Self::Exr),
            "webp" => Some(Self::WebP),
            "bmp" => Some(Self::Bmp),
            "tga" | "targa" => Some(Self::Tga),
            "qoi" => Some(Self::Qoi),
            "hdr" | "pic" | "rgbe" => Some(Self::Hdr),
            "pnm" | "ppm" | "pgm" | "pbm" | "pam" => Some(Self::Pnm),
            _ => None,
        }
    }

    pub fn from_extension(ext: &str) -> Option<Self> {
        Self::parse(ext)
    }

    pub fn from_path(path: &std::path::Path) -> Option<Self> {
        path.extension()
            .and_then(|e| e.to_str())
            .and_then(Self::from_extension)
    }

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Tiff => "tif",
            Self::Exr => "exr",
            Self::WebP => "webp",
            Self::Bmp => "bmp",
            Self::Tga => "tga",
            Self::Qoi => "qoi",
            Self::Hdr => "hdr",
            Self::Pnm => "pnm",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::Tiff => "TIFF",
            Self::Exr => "EXR",
            Self::WebP => "WebP",
            Self::Bmp => "BMP",
            Self::Tga => "TGA",
            Self::Qoi => "QOI",
            Self::Hdr => "HDR",
            Self::Pnm => "PNM",
        }
    }

    pub const fn mime_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Tiff => "image/tiff",
            Self::Exr => "image/x-exr",
            Self::WebP => "image/webp",
            Self::Bmp => "image/bmp",
            Self::Tga => "image/x-targa",
            Self::Qoi => "image/qoi",
            Self::Hdr => "image/vnd.radiance",
            Self::Pnm => "image/x-portable-anymap",
        }
    }

    pub const fn icon(self) -> &'static str {
        match self {
            Self::Png => "file-type-png",
            Self::Jpeg => "file-type-jpg",
            Self::Tiff => "layers-subtract",
            Self::Exr => "hdr",
            Self::WebP => "photo",
            Self::Bmp => "file-type-bmp",
            Self::Tga => "photo",
            Self::Qoi => "photo",
            Self::Hdr => "hdr",
            Self::Pnm => "photo",
        }
    }

    pub const fn supports_alpha(self) -> bool {
        !matches!(self, Self::Jpeg | Self::Hdr)
    }

    pub const fn supports_custom_channels(self) -> bool {
        matches!(self, Self::Tiff | Self::Exr)
    }

    pub const fn is_web_previewable(self) -> bool {
        matches!(self, Self::Png | Self::Jpeg | Self::WebP)
    }

    /// Updates `raw` so its file extension matches `self.extension()`, preserving path separators
    /// and dotted non-image stems (e.g. `renders/my.v2` -> `renders/my.v2.jpg`).
    pub fn apply_to_path_str(self, raw: &str) -> String {
        let trimmed = raw.trim();
        let ext = self.extension();
        if trimmed.is_empty() {
            return format!("output.{ext}");
        }
        let split_at = trimmed.rfind(['/', '\\']).map(|idx| idx + 1).unwrap_or(0);
        let (dir_prefix, file_name) = trimmed.split_at(split_at);
        if file_name.is_empty() {
            return format!("{trimmed}output.{ext}");
        }
        if let Some(dot_idx) = file_name.rfind('.')
            && dot_idx > 0
        {
            let existing_ext = &file_name[dot_idx + 1..];
            if Self::from_extension(existing_ext).is_some() {
                let stem = &file_name[..dot_idx];
                return format!("{dir_prefix}{stem}.{ext}");
            }
        }
        format!("{trimmed}.{ext}")
    }
}

/// Output Image sink evaluation & auto-save settings.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct OutputSettings {
    pub auto_enabled: bool,
    pub auto_delay_ms: u32,
    pub preview: PreviewResolution,
    pub format: OutputImageFormat,
    pub auto_save_enabled: bool,
    pub auto_save_path: Option<String>,
    /// Base file name (no extension) used when saving. Overridden by a wired name input.
    pub file_name: String,
}

impl Default for OutputSettings {
    fn default() -> Self {
        Self {
            auto_enabled: true,
            auto_delay_ms: Self::DEFAULT_DELAY_MS,
            preview: PreviewResolution::Percent(50),
            format: OutputImageFormat::Png,
            auto_save_enabled: false,
            auto_save_path: None,
            file_name: String::new(),
        }
    }
}

impl OutputSettings {
    /// Makes aw safe as a single file-name stem: drops path separators, reserved
    /// characters, control characters, and trailing dots/spaces. None when nothing is left.
    pub fn sanitize_file_stem(raw: &str) -> Option<String> {
        let cleaned: String = raw
            .chars()
            .filter(|c| !c.is_control() && !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
            .collect();
        let cleaned = cleaned.trim().trim_end_matches('.').trim().to_string();
        (!cleaned.is_empty()).then_some(cleaned)
    }

    /// Replaces the file stem of path with name, keeping directory and extension.
    pub fn path_with_file_name(path: &std::path::Path, name: &str) -> std::path::PathBuf {
        let Some(stem) = Self::sanitize_file_stem(name) else {
            return path.to_path_buf();
        };
        let mut file = stem;
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            file.push('.');
            file.push_str(ext);
        }
        path.with_file_name(file)
    }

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

/// Page fill for [`NodeKind::Blank`].
///
/// Custom RGB and the linear gradient are both stored beside the mode, so switching away keeps each one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlankBackground {
    White,
    Black,
    Custom,
    Gradient,
    Transparent,
}

impl BlankBackground {
    pub const ALL: [BlankBackground; 5] = [
        Self::White,
        Self::Black,
        Self::Custom,
        Self::Gradient,
        Self::Transparent,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::White => "white",
            Self::Black => "black",
            Self::Custom => "custom",
            Self::Gradient => "gradient",
            Self::Transparent => "transparent",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "white" => Some(Self::White),
            "black" => Some(Self::Black),
            "custom" => Some(Self::Custom),
            "gradient" => Some(Self::Gradient),
            "transparent" => Some(Self::Transparent),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::White => "White",
            Self::Black => "Black",
            Self::Custom => "Custom",
            Self::Gradient => "Gradient",
            Self::Transparent => "Transparent",
        }
    }

    /// Flat RGBA fill. [`BlankBackground::Gradient`] has no single color.
    pub fn fill(self, r: f32, g: f32, b: f32) -> Option<[u8; 4]> {
        Some(match self {
            Self::White => [255, 255, 255, 255],
            Self::Black => [0, 0, 0, 255],
            Self::Custom => [channel_u8(r), channel_u8(g), channel_u8(b), 255],
            Self::Transparent => [0, 0, 0, 0],
            Self::Gradient => return None,
        })
    }
}

pub const MIN_BLANK_GRADIENT_STOPS: usize = 2;
pub const MAX_BLANK_GRADIENT_STOPS: usize = 8;

/// One color stop on a [`BlankGradient`]. RGB is `0..=255`. Alpha is `0..=1`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlankGradientStop {
    pub position: f32,
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl BlankGradientStop {
    pub fn new(position: f32, r: f32, g: f32, b: f32, a: f32) -> Self {
        Self {
            position,
            r,
            g,
            b,
            a,
        }
        .sanitized()
    }

    fn sanitized(self) -> Self {
        Self {
            position: finite_unit(self.position, 0.0),
            r: clamp_finite(self.r, 0.0, 255.0, 255.0),
            g: clamp_finite(self.g, 0.0, 255.0, 255.0),
            b: clamp_finite(self.b, 0.0, 255.0, 255.0),
            a: finite_unit(self.a, 1.0),
        }
    }

    fn approx_eq(self, other: Self) -> bool {
        f32_eq(self.position, other.position)
            && f32_eq(self.r, other.r)
            && f32_eq(self.g, other.g)
            && f32_eq(self.b, other.b)
            && f32_eq(self.a, other.a)
    }

    fn to_rgba(self) -> [u8; 4] {
        [
            channel_u8(self.r),
            channel_u8(self.g),
            channel_u8(self.b),
            channel_u8(self.a * 255.0),
        ]
    }
}

/// Linear page fill for [`BlankBackground::Gradient`].
///
/// Angle follows CSS: `0` points up and `90` points right. Stops are kept when the background mode changes.
#[derive(Clone, Debug, PartialEq)]
pub struct BlankGradient {
    pub angle: f32,
    pub stops: Vec<BlankGradientStop>,
}

impl Default for BlankGradient {
    fn default() -> Self {
        Self {
            angle: 180.0,
            stops: vec![
                BlankGradientStop::new(0.0, 255.0, 255.0, 255.0, 1.0),
                BlankGradientStop::new(1.0, 0.0, 0.0, 0.0, 1.0),
            ],
        }
    }
}

impl BlankGradient {
    pub fn sanitize(&mut self) {
        self.angle = normalize_blank_angle(self.angle);
        let mut stops: Vec<BlankGradientStop> = self
            .stops
            .iter()
            .take(MAX_BLANK_GRADIENT_STOPS)
            .copied()
            .map(BlankGradientStop::sanitized)
            .collect();
        stops.sort_by(|a, b| a.position.total_cmp(&b.position));
        if stops.len() >= MIN_BLANK_GRADIENT_STOPS {
            self.stops = stops;
            return;
        }
        match stops.len() {
            0 => *self = Self::default(),
            _ => {
                let color = stops[0];
                self.stops = vec![
                    BlankGradientStop {
                        position: 0.0,
                        ..color
                    },
                    BlankGradientStop {
                        position: 1.0,
                        ..color
                    },
                ];
            }
        }
    }

    pub fn approx_eq(&self, other: &Self) -> bool {
        f32_eq(self.angle, other.angle)
            && self.stops.len() == other.stops.len()
            && self
                .stops
                .iter()
                .zip(&other.stops)
                .all(|(a, b)| a.approx_eq(*b))
    }

    pub fn hash_bits<H: Hasher>(&self, state: &mut H) {
        self.angle.to_bits().hash(state);
        self.stops.len().hash(state);
        for stop in &self.stops {
            stop.position.to_bits().hash(state);
            stop.r.to_bits().hash(state);
            stop.g.to_bits().hash(state);
            stop.b.to_bits().hash(state);
            stop.a.to_bits().hash(state);
        }
    }

    /// Interpolated straight RGBA at `t` (`0..=1`), matching sRGB mixing in the color picker.
    pub fn sample(&self, t: f32) -> [u8; 4] {
        if self.stops.is_empty() {
            return [0, 0, 0, 0];
        }
        let t = finite_unit(t, 0.0);
        if self.stops.len() == 1 || t <= self.stops[0].position {
            return self.stops[0].to_rgba();
        }
        let last = self.stops.len() - 1;
        if t >= self.stops[last].position {
            return self.stops[last].to_rgba();
        }
        for pair in self.stops.windows(2) {
            let (s0, s1) = (pair[0], pair[1]);
            if t <= s1.position {
                let span = s1.position - s0.position;
                if span < 1e-6 {
                    return s1.to_rgba();
                }
                let local = ((t - s0.position) / span).clamp(0.0, 1.0);
                return mix_stop(s0, s1, local);
            }
        }
        self.stops[last].to_rgba()
    }

    pub fn pixel(&self, x: u32, y: u32, width: u32, height: u32) -> [u8; 4] {
        self.sample(BlankGradientAxis::new(width, height, self.angle).t(x, y))
    }
}

/// Precomputed CSS gradient axis for one bitmap. `t == 0.5` at the center.
#[derive(Clone, Copy, Debug)]
pub struct BlankGradientAxis {
    dx: f32,
    dy: f32,
    inv_len: f32,
    half_w: f32,
    half_h: f32,
    width: f32,
    height: f32,
    horizontal: bool,
}

impl BlankGradientAxis {
    pub fn new(width: u32, height: u32, angle: f32) -> Self {
        let width = (width.max(1) as f32).max(1e-4);
        let height = (height.max(1) as f32).max(1e-4);
        let radians = (normalize_blank_angle(angle) - 90.0).to_radians();
        let mut dx = radians.cos();
        let mut dy = radians.sin();
        if width > height {
            dy *= height / width;
        } else {
            dx *= width / height;
        }
        let len = (dx * dx + dy * dy).sqrt().max(1e-6);
        Self {
            dx,
            dy,
            inv_len: 1.0 / len,
            half_w: width * 0.5,
            half_h: height * 0.5,
            width,
            height,
            horizontal: dx.abs() > dy.abs(),
        }
    }

    pub fn t(self, x: u32, y: u32) -> f32 {
        let px = x as f32 + 0.5;
        let py = y as f32 + 0.5;
        let along = ((px - self.half_w) * self.dx + (py - self.half_h) * self.dy) * self.inv_len;
        if self.horizontal {
            (along + self.half_w) / self.width
        } else {
            (along + self.half_h) / self.height
        }
    }
}

fn normalize_blank_angle(angle: f32) -> f32 {
    if !angle.is_finite() {
        return 0.0;
    }
    let wrapped = angle.rem_euclid(360.0);
    if wrapped >= 360.0 || wrapped.abs() < 1e-6 {
        0.0
    } else {
        wrapped
    }
}

fn finite_unit(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        fallback
    }
}

fn mix_stop(a: BlankGradientStop, b: BlankGradientStop, t: f32) -> [u8; 4] {
    let mix = |from: f32, to: f32| {
        let from = from / 255.0;
        let to = to / 255.0;
        channel_u8((from + (to - from) * t) * 255.0)
    };
    let mix_a = |from: f32, to: f32| channel_u8((from + (to - from) * t) * 255.0);
    [mix(a.r, b.r), mix(a.g, b.g), mix(a.b, b.b), mix_a(a.a, b.a)]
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

fn default_schema_version() -> u32 {
    1
}

/// UI and validation type for a schema-driven custom node parameter.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CustomParamKind {
    Float { min: f32, max: f32, step: f32 },
    Int { min: i64, max: i64 },
    Bool,
    String,
    Enum { options: Vec<String> },
    Color,
    /// Local model weight selector resolved against `AppPaths::models_dir()`
    /// (plus `extra_model_paths`) for `category` (e.g. `"ocr"`, `"checkpoints"`,
    /// `"diffusion_models"`, `"vae"`, `"upscale"`).
    ModelFile {
        category: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        extensions: Vec<String>,
        /// Optional URL where the user can download the model weights manually.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source_url: Option<String>,
        /// Optional example weight filename(s) (e.g. `["lotus-depth-d-v1-1.safetensors"]`).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        example_files: Vec<String>,
        /// Optional short guidance note for this model slot.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hint: Option<String>,
    },
}

/// Declarative parameter definition for a [`NodeParams::Custom`] node.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CustomNodeParamDef {
    pub key: String,
    pub label: String,
    pub kind: CustomParamKind,
    #[serde(default)]
    pub default: serde_json::Value,
}

/// Payload for plugin-defined or forward-compatible custom nodes.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CustomNodeData {
    pub type_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plugin_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plugin_name: String,
    #[serde(default)]
    pub title: String,
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub sockets: Vec<crate::data::nodes::SocketDef>,
    #[serde(default)]
    pub param_defs: Vec<CustomNodeParamDef>,
    #[serde(default)]
    pub params: serde_json::Value,
}

impl Default for CustomNodeData {
    fn default() -> Self {
        Self {
            type_id: "custom.node".to_string(),
            plugin_id: String::new(),
            plugin_name: String::new(),
            title: "Plugin Node".to_string(),
            schema_version: 1,
            sockets: Vec::new(),
            param_defs: Vec::new(),
            params: serde_json::Value::Object(serde_json::Map::new()),
        }
    }
}

/// Default or inline parameter value stored on an input [`GroupPort`].
#[derive(Clone, Debug, Default, PartialEq)]
pub enum GroupPortValue {
    #[default]
    None,
    Number(f32),
    Bool(bool),
    Text(String),
    Color([f32; 4]),
    Vec2([f32; 2]),
}

impl GroupPortValue {
    pub fn default_for(ty: SocketType) -> Self {
        match ty {
            SocketType::Number => Self::Number(0.0),
            SocketType::Bool => Self::Bool(false),
            SocketType::Text => Self::Text(String::new()),
            SocketType::Color => Self::Color([1.0, 1.0, 1.0, 1.0]),
            SocketType::Vec2 => Self::Vec2([0.0, 0.0]),
            SocketType::Image
            | SocketType::Path
            | SocketType::Style
            | SocketType::Object
            | SocketType::Handle
            | SocketType::Any => Self::None,
        }
    }

    pub fn hash_bits<H: Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        match self {
            Self::None => {}
            Self::Number(v) => v.to_bits().hash(state),
            Self::Bool(b) => b.hash(state),
            Self::Text(s) => s.hash(state),
            Self::Color(rgba) => {
                for c in rgba {
                    c.to_bits().hash(state);
                }
            }
            Self::Vec2(v) => {
                v[0].to_bits().hash(state);
                v[1].to_bits().hash(state);
            }
        }
    }
}

pub(crate) fn sanitize_group_port_value_for_type(ty: SocketType, value: &mut GroupPortValue) {
    match ty {
        SocketType::Number => {
            let v = match value {
                GroupPortValue::Number(v) if v.is_finite() => *v,
                _ => 0.0,
            };
            *value = GroupPortValue::Number(v);
        }
        SocketType::Bool => {
            let b = matches!(value, GroupPortValue::Bool(true));
            *value = GroupPortValue::Bool(b);
        }
        SocketType::Text => {
            let s = match value {
                GroupPortValue::Text(s) => s.chars().filter(|c| !c.is_control()).collect(),
                _ => String::new(),
            };
            *value = GroupPortValue::Text(s);
        }
        SocketType::Color => {
            let [r, g, b, a] = match *value {
                GroupPortValue::Color(rgba) => rgba,
                _ => [1.0, 1.0, 1.0, 1.0],
            };
            *value = GroupPortValue::Color([
                clamp_finite(r, 0.0, 1.0, 1.0),
                clamp_finite(g, 0.0, 1.0, 1.0),
                clamp_finite(b, 0.0, 1.0, 1.0),
                clamp_finite(a, 0.0, 1.0, 1.0),
            ]);
        }
        SocketType::Vec2 => {
            let [x, y] = match *value {
                GroupPortValue::Vec2(v) => v,
                _ => [0.0, 0.0],
            };
            *value = GroupPortValue::Vec2([
                if x.is_finite() { x } else { 0.0 },
                if y.is_finite() { y } else { 0.0 },
            ]);
        }
        SocketType::Image
        | SocketType::Path
        | SocketType::Style
        | SocketType::Object
        | SocketType::Handle
        | SocketType::Any => {
            *value = GroupPortValue::None;
        }
    }
}

/// Numeric / slider / mask settings for a [`GroupPort`].
#[derive(Clone, Debug, PartialEq)]
pub struct GroupPortNumberConfig {
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub precision: u8,
    pub unit: String,
    pub slider: bool,
    pub integer: bool,
    pub mask: bool,
}

impl Default for GroupPortNumberConfig {
    fn default() -> Self {
        Self {
            min: -10_000.0,
            max: 10_000.0,
            step: 0.1,
            precision: 2,
            unit: String::new(),
            slider: false,
            integer: false,
            mask: false,
        }
    }
}

impl GroupPortNumberConfig {
    pub fn sanitize(&mut self, dir: SocketDir, ty: SocketType) {
        if !self.min.is_finite() {
            self.min = -10_000.0;
        }
        if !self.max.is_finite() {
            self.max = 10_000.0;
        }
        if self.min > self.max {
            std::mem::swap(&mut self.min, &mut self.max);
        }
        if (self.max - self.min).abs() < 1e-6 {
            self.max = self.min + 1.0;
        }
        if !self.step.is_finite() || self.step <= 0.0 {
            self.step = if self.integer { 1.0 } else { 0.1 };
        }
        self.precision = self.precision.min(6);
        let cleaned_unit: String = self
            .unit
            .chars()
            .filter(|c| !c.is_control())
            .take(16)
            .collect();
        self.unit = cleaned_unit;
        if self.integer {
            self.precision = 0;
            self.step = self.step.round().max(1.0);
        }
        if dir != SocketDir::In || ty != SocketType::Number {
            self.mask = false;
        }
    }

    pub fn hash_bits<H: Hasher>(&self, state: &mut H) {
        self.min.to_bits().hash(state);
        self.max.to_bits().hash(state);
        self.step.to_bits().hash(state);
        self.precision.hash(state);
        self.unit.hash(state);
        self.slider.hash(state);
        self.integer.hash(state);
        self.mask.hash(state);
    }
}

/// One exposed or custom socket on a [`NodeKind::NodeGroup`].
///
/// `member_key` is empty for custom/standalone group interface ports, or the member
/// object's persistent key when originally pinned/published from a member.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupPort {
    pub key: SocketKey,
    pub label: String,
    pub ty: SocketType,
    pub dir: SocketDir,
    pub member_key: String,
    pub socket: SocketKey,
    pub description: String,
    pub default_value: GroupPortValue,
    pub number: GroupPortNumberConfig,
}

impl GroupPort {
    pub fn new_custom(
        key: SocketKey,
        label: impl Into<String>,
        ty: SocketType,
        dir: SocketDir,
    ) -> Self {
        Self {
            key,
            label: label.into(),
            ty,
            dir,
            member_key: String::new(),
            socket: SocketKey::VALUE,
            description: String::new(),
            default_value: GroupPortValue::default_for(ty),
            number: GroupPortNumberConfig::default(),
        }
    }

    pub fn display_label(&self) -> &str {
        let trimmed = self.label.trim();
        if trimmed.is_empty() {
            self.key.display_label()
        } else {
            trimmed
        }
    }

    pub fn has_inline_value(&self) -> bool {
        self.dir == SocketDir::In
            && matches!(
                self.ty,
                SocketType::Number
                    | SocketType::Bool
                    | SocketType::Text
                    | SocketType::Color
                    | SocketType::Vec2
            )
    }

    pub fn set_type(&mut self, next_ty: SocketType) {
        if self.ty == next_ty {
            return;
        }
        self.ty = next_ty;
        self.default_value = GroupPortValue::default_for(next_ty);
        self.number.sanitize(self.dir, self.ty);
        self.sanitize_default_value();
    }

    pub fn socket_def(&self) -> SocketDef {
        SocketDef {
            key: self.key,
            ty: self.ty,
            dir: self.dir,
            multi: false,
            mask: self.dir == SocketDir::In
                && matches!(self.ty, SocketType::Number | SocketType::Vec2)
                && self.number.mask,
            handle_tag: None,
        }
    }

    pub fn default_scalar_value(&self) -> Option<crate::ScalarValue> {
        if !self.has_inline_value() {
            return None;
        }
        match (&self.ty, &self.default_value) {
            (SocketType::Number, GroupPortValue::Number(v)) => Some(crate::ScalarValue::Number(*v)),
            (SocketType::Number, _) => Some(crate::ScalarValue::Number(0.0)),
            (SocketType::Bool, GroupPortValue::Bool(b)) => Some(crate::ScalarValue::Bool(*b)),
            (SocketType::Bool, _) => Some(crate::ScalarValue::Bool(false)),
            (SocketType::Text, GroupPortValue::Text(s)) => {
                Some(crate::ScalarValue::Text(s.clone()))
            }
            (SocketType::Text, _) => Some(crate::ScalarValue::Text(String::new())),
            (SocketType::Vec2, GroupPortValue::Vec2([x, y])) => {
                Some(crate::ScalarValue::Vec2(*x, *y))
            }
            (SocketType::Vec2, _) => Some(crate::ScalarValue::Vec2(0.0, 0.0)),
            _ => None,
        }
    }

    pub fn default_rgba(&self) -> Option<crate::Rgba> {
        if self.dir != SocketDir::In || self.ty != SocketType::Color {
            return None;
        }
        match self.default_value {
            GroupPortValue::Color([r, g, b, a]) => Some(crate::Rgba::new(
                clamp_finite(r, 0.0, 1.0, 1.0),
                clamp_finite(g, 0.0, 1.0, 1.0),
                clamp_finite(b, 0.0, 1.0, 1.0),
                clamp_finite(a, 0.0, 1.0, 1.0),
            )),
            _ => Some(crate::Rgba::new(1.0, 1.0, 1.0, 1.0)),
        }
    }

    pub fn sanitize_default_value(&mut self) {
        self.number.sanitize(self.dir, self.ty);
        if self.dir != SocketDir::In {
            self.default_value = GroupPortValue::None;
            return;
        }
        match self.ty {
            SocketType::Number => {
                let raw = match self.default_value {
                    GroupPortValue::Number(v) => v,
                    _ => 0.0,
                };
                let mut v = clamp_finite(
                    raw,
                    self.number.min,
                    self.number.max,
                    0.0f32.clamp(self.number.min, self.number.max),
                );
                if self.number.integer {
                    v = v.round().clamp(self.number.min, self.number.max);
                }
                self.default_value = GroupPortValue::Number(v);
            }
            SocketType::Bool => {
                let b = matches!(self.default_value, GroupPortValue::Bool(true));
                self.default_value = GroupPortValue::Bool(b);
            }
            SocketType::Text => {
                let s = match &self.default_value {
                    GroupPortValue::Text(s) => s.chars().filter(|c| !c.is_control()).collect(),
                    _ => String::new(),
                };
                self.default_value = GroupPortValue::Text(s);
            }
            SocketType::Color => {
                let [r, g, b, a] = match self.default_value {
                    GroupPortValue::Color(rgba) => rgba,
                    _ => [1.0, 1.0, 1.0, 1.0],
                };
                self.default_value = GroupPortValue::Color([
                    clamp_finite(r, 0.0, 1.0, 1.0),
                    clamp_finite(g, 0.0, 1.0, 1.0),
                    clamp_finite(b, 0.0, 1.0, 1.0),
                    clamp_finite(a, 0.0, 1.0, 1.0),
                ]);
            }
            SocketType::Vec2 => {
                let [x, y] = match self.default_value {
                    GroupPortValue::Vec2(v) => v,
                    _ => [0.0, 0.0],
                };
                self.default_value = GroupPortValue::Vec2([
                    clamp_finite(x, self.number.min, self.number.max, 0.0),
                    clamp_finite(y, self.number.min, self.number.max, 0.0),
                ]);
            }
            SocketType::Image
            | SocketType::Path
            | SocketType::Style
            | SocketType::Object
            | SocketType::Handle
            | SocketType::Any => {
                self.default_value = GroupPortValue::None;
            }
        }
    }
}

/// Exposed inputs and outputs of a node group.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeGroupData {
    pub next_index: u32,
    pub ports: Vec<GroupPort>,
}

impl Default for NodeGroupData {
    fn default() -> Self {
        Self {
            next_index: 0,
            ports: Vec::new(),
        }
    }
}

impl NodeGroupData {
    pub fn port(&self, key: SocketKey) -> Option<&GroupPort> {
        self.ports.iter().find(|port| port.key == key)
    }

    pub fn port_mut(&mut self, key: SocketKey) -> Option<&mut GroupPort> {
        self.ports.iter_mut().find(|port| port.key == key)
    }

    pub fn binding(
        &self,
        member_key: &str,
        socket: SocketKey,
        dir: SocketDir,
    ) -> Option<&GroupPort> {
        if member_key.is_empty() {
            return None;
        }
        self.ports
            .iter()
            .find(|port| port.member_key == member_key && port.socket == socket && port.dir == dir)
    }

    pub fn alloc_key(&mut self) -> Option<SocketKey> {
        loop {
            let candidate = format!("g{}", self.next_index);
            self.next_index = self.next_index.saturating_add(1);
            let key = SocketKey::intern(&candidate)?;
            if !self.ports.iter().any(|p| p.key == key) {
                return Some(key);
            }
        }
    }

    pub fn next_default_label(&self, dir: SocketDir, ty: SocketType) -> String {
        let base = if dir == SocketDir::Out && ty == SocketType::Number {
            "Output"
        } else {
            ty.label()
        };
        let taken = |name: &str| {
            self.ports
                .iter()
                .any(|p| p.dir == dir && p.label.trim().eq_ignore_ascii_case(name))
        };
        if !taken(base) {
            return base.to_string();
        }
        let mut idx = 2usize;
        loop {
            let candidate = format!("{base} {idx}");
            if !taken(&candidate) {
                return candidate;
            }
            idx += 1;
        }
    }

    pub fn add_custom_port(
        &mut self,
        dir: SocketDir,
        ty: SocketType,
        label: impl Into<String>,
    ) -> Option<SocketKey> {
        let key = self.alloc_key()?;
        let label_str = label.into();
        let resolved_label = if label_str.trim().is_empty() {
            self.next_default_label(dir, ty)
        } else {
            label_str
        };
        let mut port = GroupPort::new_custom(key, resolved_label, ty, dir);
        port.sanitize_default_value();
        self.ports.push(port);
        Some(key)
    }

    pub fn remove_port(&mut self, key: SocketKey) -> bool {
        let before = self.ports.len();
        self.ports.retain(|p| p.key != key);
        self.ports.len() != before
    }

    /// Moves `key` by `delta` (`-1` = up, `+1` = down) within ports of the same direction.
    pub fn move_port(&mut self, key: SocketKey, delta: isize) -> bool {
        let Some(pos) = self.ports.iter().position(|p| p.key == key) else {
            return false;
        };
        let dir = self.ports[pos].dir;
        let same_dir_indices: Vec<usize> = self
            .ports
            .iter()
            .enumerate()
            .filter_map(|(i, p)| (p.dir == dir).then_some(i))
            .collect();
        let Some(dir_pos) = same_dir_indices.iter().position(|&i| i == pos) else {
            return false;
        };
        let target_dir_pos = dir_pos as isize + delta;
        if target_dir_pos < 0 || target_dir_pos >= same_dir_indices.len() as isize {
            return false;
        }
        let target_pos = same_dir_indices[target_dir_pos as usize];
        self.ports.swap(pos, target_pos);
        true
    }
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
        c: f32,
        clamp: bool,
    },
    VectorMath {
        op: VectorMathOp,
        space: VectorSpace,
        a: [f32; 3],
        b: [f32; 3],
        c: [f32; 3],
        scale: f32,
    },
    MapRange {
        interpolation: MapRangeInterpolation,
        clamp: bool,
        value: f32,
        from_min: f32,
        from_max: f32,
        to_min: f32,
        to_max: f32,
        steps: f32,
    },
    Clamp {
        mode: ClampMode,
        value: f32,
        min: f32,
        max: f32,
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
        /// Linear gradient, kept when the background is not [`BlankBackground::Gradient`].
        gradient: BlankGradient,
    },
    Color {
        r: f32,
        g: f32,
        b: f32,
        a: f32,
        is_gradient: bool,
        gradient: BlankGradient,
    },
    ColorRamp(ColorRampParams),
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
    ChromaKey {
        key_r: f32,
        key_g: f32,
        key_b: f32,
        similarity: f32,
        smoothness: f32,
        spill: f32,
        clip_black: f32,
        clip_white: f32,
        choke: f32,
        feather: f32,
        invert_matte: bool,
    },
    Filters {
        filter: FilterMode,
        radius: f32,
    },
    ImageToAscii(AsciiImageOptions),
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
        /// Stored bottom-to-top: index `0` sits directly over `Base` (`IMAGE_A`),
        /// and `layers.len() - 1` is the topmost foreground layer.
        layers: Vec<BlendLayer>,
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
    Tile {
        size_mode: TileSizeMode,
        columns: u32,
        rows: u32,
        mirror_x: bool,
        mirror_y: bool,
        offset_x: f32,
        offset_y: f32,
    },
    DepthOfField {
        bokeh: BokehShape,
        /// Blade count for [`BokehShape::Blades`]. Sanitized to `3..=8`.
        blades: u8,
        /// Blade rotation in degrees.
        bokeh_rotation: f32,
        /// `0` is the polygon, `1` is the analytic disc.
        bokeh_roundness: f32,
        focus: f32,
        /// Width of the sharp band around `focus`, from `0` to `1`. Zero keeps only the focus value sharp.
        range: f32,
        size: f32,
        /// Blur-radius cap. `None` uses `size`.
        max_size: Option<f32>,
        lens: LensEffects,
    },
    Noise(NoiseParams),
    VectorXy {
        mode: VectorXyMode,
        x: f32,
        y: f32,
    },
    Sum,
    Boolean {
        value: bool,
    },
    Logic {
        op: LogicOp,
        a: bool,
        b: bool,
    },
    Compare {
        data_type: CompareDataType,
        op: CompareOp,
        vec_mode: CompareVecMode,
        epsilon: f32,
        a_num: f32,
        b_num: f32,
        a_vec: [f32; 2],
        b_vec: [f32; 2],
        a_color: [f32; 4],
        b_color: [f32; 4],
        a_text: String,
        b_text: String,
    },
    IfElse {
        data_type: SocketType,
        condition: bool,
        true_value: GroupPortValue,
        false_value: GroupPortValue,
    },
    NodeGroup(NodeGroupData),
    Reroute,
    GroupInput,
    GroupOutput,
    CreateOutline {
        split_by_color: bool,
    },
    FillStroke {
        fill_r: f32,
        fill_g: f32,
        fill_b: f32,
        fill_a: f32,
        /// When false, the painted path has a transparent fill.
        fill_on: bool,
        stroke_r: f32,
        stroke_g: f32,
        stroke_b: f32,
        stroke_a: f32,
        stroke_width: f32,
    },
    Rasterize {
        /// Pixels per canvas unit of the source bounds.
        scale: f32,
    },
    Light(LightParams),
    WhiteBalance(WhiteBalanceParams),
    Presence(PresenceParams),
    Vignette(VignetteParams),
    FilmGrain(FilmGrainParams),
    Glow(GlowParams),
    ToneCurve(ToneCurveParams),
    ColorMixer(ColorMixerParams),
    ColorGrading(ColorGradingParams),
    Sharpen(SharpenParams),
    Denoise(DenoiseParams),
    Lut3d(Lut3dParams),
    CropStraighten(CropStraightenParams),
    LensCorrection(LensCorrectionParams),
    Offset(OffsetParams),
    PhotoMask(PhotoMaskParams),
    BlackAndWhite(BlackAndWhiteParams),
    ColorCalibration(ColorCalibrationParams),
    Scopes(ScopesParams),
    Prompt {
        text: String,
        attachments: Vec<PromptAttachment>,
    },
    Ai(AiNodeParams),
    Text {
        value: String,
    },
    ToText {
        data_type: ToTextDataType,
        number: f32,
        bool_val: bool,
        vec2: [f32; 2],
        color: [f32; 4],
        decimals: i32,
        pad_width: u8,
        color_format: ToTextColorFormat,
    },
    ParseText {
        target: ParseTextTarget,
        text: String,
        fallback_num: f32,
        fallback_bool: bool,
        fallback_color: [f32; 4],
    },
    JoinText {
        delimiter: String,
        skip_empty: bool,
    },
    TextTemplate {
        template: String,
        slot_count: usize,
        slot_defaults: Vec<String>,
    },
    ReplaceText {
        text: String,
        find: String,
        replace: String,
        use_regex: bool,
        case_sensitive: bool,
        replace_all: bool,
    },
    TextTransform {
        op: TextTransformOp,
        text: String,
        width: u32,
    },
    SliceSplitText {
        mode: SliceSplitMode,
        text: String,
        start: i32,
        length: i32,
        delimiter: String,
        index: i32,
        pattern: String,
    },
    TextInfo {
        text: String,
    },
    TextMatch {
        op: TextMatchOp,
        text: String,
        pattern: String,
        case_sensitive: bool,
    },
    TextToImage(TextToImageParams),
    ImageToText(ImageToTextParams),
    Custom(CustomNodeData),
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
                c: 0.0,
                clamp: false,
            },
            NodeKind::VectorMath => Self::VectorMath {
                op: VectorMathOp::Add,
                space: VectorSpace::Unit,
                a: [0.0, 0.0, 0.0],
                b: [0.0, 0.0, 0.0],
                c: [0.0, 0.0, 0.0],
                scale: 1.0,
            },
            NodeKind::MapRange => Self::MapRange {
                interpolation: MapRangeInterpolation::Linear,
                clamp: true,
                value: 0.5,
                from_min: 0.0,
                from_max: 1.0,
                to_min: 0.0,
                to_max: 1.0,
                steps: 4.0,
            },
            NodeKind::Clamp => Self::Clamp {
                mode: ClampMode::MinMax,
                value: 0.5,
                min: 0.0,
                max: 1.0,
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
                gradient: BlankGradient::default(),
            },
            NodeKind::Color => Self::Color {
                r: 0.5,
                g: 0.5,
                b: 0.5,
                a: 1.0,
                is_gradient: false,
                gradient: BlankGradient::default(),
            },
            NodeKind::ColorRamp => Self::ColorRamp(ColorRampParams::default()),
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
            NodeKind::ChromaKey => Self::ChromaKey {
                key_r: 0.0,
                key_g: 177.0,
                key_b: 64.0,
                similarity: 25.0,
                smoothness: 12.0,
                spill: 50.0,
                clip_black: 0.0,
                clip_white: 100.0,
                choke: 0.0,
                feather: 0.0,
                invert_matte: false,
            },
            NodeKind::Filters => Self::Filters {
                filter: FilterMode::GaussianBlur,
                radius: 2.0,
            },
            NodeKind::ImageToAscii => Self::ImageToAscii(AsciiImageOptions::default()),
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
                layers: vec![
                    BlendLayer::new(default_blend_layer_name(0)),
                    BlendLayer::new(default_blend_layer_name(1)),
                ],
            },
            NodeKind::Mix => Self::Mix { factor: 50.0 },
            NodeKind::Transform => Self::Transform {
                x: 0.0,
                y: 0.0,
                rotation: 0.0,
                scale: 1.0,
            },
            NodeKind::Tile => Self::Tile {
                size_mode: TileSizeMode::Expand,
                columns: 3,
                rows: 3,
                mirror_x: false,
                mirror_y: false,
                offset_x: 0.0,
                offset_y: 0.0,
            },
            NodeKind::DepthOfField => Self::DepthOfField {
                bokeh: BokehShape::Circle,
                blades: 5,
                bokeh_rotation: 0.0,
                bokeh_roundness: 0.0,
                focus: 0.5,
                range: 0.0,
                size: 16.0,
                max_size: None,
                lens: LensEffects::default(),
            },
            NodeKind::Noise => Self::Noise(NoiseParams::default()),
            NodeKind::VectorXy => Self::VectorXy {
                mode: VectorXyMode::Separate,
                x: 0.0,
                y: 0.0,
            },
            NodeKind::Sum => Self::Sum,
            NodeKind::Boolean => Self::Boolean { value: false },
            NodeKind::Logic => Self::Logic {
                op: LogicOp::And,
                a: false,
                b: false,
            },
            NodeKind::Compare => Self::Compare {
                data_type: CompareDataType::Number,
                op: CompareOp::GreaterThan,
                vec_mode: CompareVecMode::ElementWise,
                epsilon: DEFAULT_COMPARE_EPSILON,
                a_num: 0.0,
                b_num: 0.0,
                a_vec: [0.0, 0.0],
                b_vec: [0.0, 0.0],
                a_color: [1.0, 1.0, 1.0, 1.0],
                b_color: [0.0, 0.0, 0.0, 1.0],
                a_text: String::new(),
                b_text: String::new(),
            },
            NodeKind::IfElse => Self::IfElse {
                data_type: SocketType::Image,
                condition: false,
                true_value: GroupPortValue::default_for(SocketType::Image),
                false_value: GroupPortValue::default_for(SocketType::Image),
            },
            NodeKind::Text => Self::Text {
                value: String::new(),
            },
            NodeKind::ToText => Self::ToText {
                data_type: ToTextDataType::Number,
                number: 0.0,
                bool_val: false,
                vec2: [0.0, 0.0],
                color: [1.0, 1.0, 1.0, 1.0],
                decimals: -1,
                pad_width: 0,
                color_format: ToTextColorFormat::Hex,
            },
            NodeKind::ParseText => Self::ParseText {
                target: ParseTextTarget::Number,
                text: String::new(),
                fallback_num: 0.0,
                fallback_bool: false,
                fallback_color: [1.0, 1.0, 1.0, 1.0],
            },
            NodeKind::JoinText => Self::JoinText {
                delimiter: " ".to_string(),
                skip_empty: true,
            },
            NodeKind::TextTemplate => Self::TextTemplate {
                template: "{a} {b}".to_string(),
                slot_count: DEFAULT_TEMPLATE_SLOTS,
                slot_defaults: vec![String::new(); DEFAULT_TEMPLATE_SLOTS],
            },
            NodeKind::ReplaceText => Self::ReplaceText {
                text: String::new(),
                find: String::new(),
                replace: String::new(),
                use_regex: false,
                case_sensitive: true,
                replace_all: true,
            },
            NodeKind::TextTransform => Self::TextTransform {
                op: TextTransformOp::Uppercase,
                text: String::new(),
                width: DEFAULT_TEXT_WRAP_WIDTH,
            },
            NodeKind::SliceSplitText => Self::SliceSplitText {
                mode: SliceSplitMode::Slice,
                text: String::new(),
                start: 0,
                length: -1,
                delimiter: ",".to_string(),
                index: 0,
                pattern: String::new(),
            },
            NodeKind::TextInfo => Self::TextInfo {
                text: String::new(),
            },
            NodeKind::TextMatch => Self::TextMatch {
                op: TextMatchOp::Contains,
                text: String::new(),
                pattern: String::new(),
                case_sensitive: false,
            },
            NodeKind::TextToImage => Self::TextToImage(TextToImageParams::default()),
            NodeKind::ImageToText => Self::ImageToText(ImageToTextParams::default()),
            NodeKind::NodeGroup => Self::NodeGroup(NodeGroupData::default()),
            NodeKind::Reroute => Self::Reroute,
            NodeKind::GroupInput => Self::GroupInput,
            NodeKind::GroupOutput => Self::GroupOutput,
            NodeKind::CreateOutline => Self::CreateOutline {
                split_by_color: true,
            },
            NodeKind::FillStroke => Self::FillStroke {
                fill_r: 0.0,
                fill_g: 0.0,
                fill_b: 0.0,
                fill_a: 1.0,
                fill_on: true,
                stroke_r: 0.0,
                stroke_g: 0.0,
                stroke_b: 0.0,
                stroke_a: 1.0,
                stroke_width: 2.0,
            },
            NodeKind::Rasterize => Self::Rasterize {
                scale: RASTER_SCALE_DEFAULT,
            },
            NodeKind::Light => Self::Light(LightParams::default()),
            NodeKind::WhiteBalance => Self::WhiteBalance(WhiteBalanceParams::default()),
            NodeKind::Presence => Self::Presence(PresenceParams::default()),
            NodeKind::Vignette => Self::Vignette(VignetteParams::default()),
            NodeKind::FilmGrain => Self::FilmGrain(FilmGrainParams::default()),
            NodeKind::Glow => Self::Glow(GlowParams::default()),
            NodeKind::ToneCurve => Self::ToneCurve(ToneCurveParams::default()),
            NodeKind::ColorMixer => Self::ColorMixer(ColorMixerParams::default()),
            NodeKind::ColorGrading => Self::ColorGrading(ColorGradingParams::default()),
            NodeKind::Sharpen => Self::Sharpen(SharpenParams::default()),
            NodeKind::Denoise => Self::Denoise(DenoiseParams::default()),
            NodeKind::Lut3d => Self::Lut3d(Lut3dParams::default()),
            NodeKind::CropStraighten => Self::CropStraighten(CropStraightenParams::default()),
            NodeKind::LensCorrection => Self::LensCorrection(LensCorrectionParams::default()),
            NodeKind::Offset => Self::Offset(OffsetParams::default()),
            NodeKind::PhotoMask => Self::PhotoMask(PhotoMaskParams::default()),
            NodeKind::BlackAndWhite => Self::BlackAndWhite(BlackAndWhiteParams::default()),
            NodeKind::ColorCalibration => Self::ColorCalibration(ColorCalibrationParams::default()),
            NodeKind::Scopes => Self::Scopes(ScopesParams::default()),
            NodeKind::Prompt => Self::Prompt {
                text: String::new(),
                attachments: Vec::new(),
            },
            NodeKind::Ai => Self::Ai(AiNodeParams::default()),
            NodeKind::Custom => Self::Custom(CustomNodeData::default()),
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
            Self::VectorMath { .. } => NodeKind::VectorMath,
            Self::MapRange { .. } => NodeKind::MapRange,
            Self::Clamp { .. } => NodeKind::Clamp,
            Self::Output => NodeKind::Output,
            Self::ImageInput { .. } => NodeKind::ImageInput,
            Self::Blank { .. } => NodeKind::Blank,
            Self::Color { .. } => NodeKind::Color,
            Self::ColorRamp(_) => NodeKind::ColorRamp,
            Self::Channels { .. } => NodeKind::Channels,
            Self::Hsl { .. } => NodeKind::Hsl,
            Self::Threshold { .. } => NodeKind::Threshold,
            Self::ChromaKey { .. } => NodeKind::ChromaKey,
            Self::Filters { .. } => NodeKind::Filters,
            Self::ImageToAscii(_) => NodeKind::ImageToAscii,
            Self::ResizeImage { .. } => NodeKind::ResizeImage,
            Self::BlendingEffect { .. } => NodeKind::BlendingEffect,
            Self::Mix { .. } => NodeKind::Mix,
            Self::Transform { .. } => NodeKind::Transform,
            Self::Tile { .. } => NodeKind::Tile,
            Self::DepthOfField { .. } => NodeKind::DepthOfField,
            Self::Noise(_) => NodeKind::Noise,
            Self::VectorXy { .. } => NodeKind::VectorXy,
            Self::Sum => NodeKind::Sum,
            Self::Boolean { .. } => NodeKind::Boolean,
            Self::Logic { .. } => NodeKind::Logic,
            Self::Compare { .. } => NodeKind::Compare,
            Self::IfElse { .. } => NodeKind::IfElse,
            Self::NodeGroup(_) => NodeKind::NodeGroup,
            Self::Reroute => NodeKind::Reroute,
            Self::GroupInput => NodeKind::GroupInput,
            Self::GroupOutput => NodeKind::GroupOutput,
            Self::CreateOutline { .. } => NodeKind::CreateOutline,
            Self::FillStroke { .. } => NodeKind::FillStroke,
            Self::Rasterize { .. } => NodeKind::Rasterize,
            Self::Light(_) => NodeKind::Light,
            Self::WhiteBalance(_) => NodeKind::WhiteBalance,
            Self::Presence(_) => NodeKind::Presence,
            Self::Vignette(_) => NodeKind::Vignette,
            Self::FilmGrain(_) => NodeKind::FilmGrain,
            Self::Glow(_) => NodeKind::Glow,
            Self::ToneCurve(_) => NodeKind::ToneCurve,
            Self::ColorMixer(_) => NodeKind::ColorMixer,
            Self::ColorGrading(_) => NodeKind::ColorGrading,
            Self::Sharpen(_) => NodeKind::Sharpen,
            Self::Denoise(_) => NodeKind::Denoise,
            Self::Lut3d(_) => NodeKind::Lut3d,
            Self::CropStraighten(_) => NodeKind::CropStraighten,
            Self::LensCorrection(_) => NodeKind::LensCorrection,
            Self::Offset(_) => NodeKind::Offset,
            Self::PhotoMask(_) => NodeKind::PhotoMask,
            Self::BlackAndWhite(_) => NodeKind::BlackAndWhite,
            Self::ColorCalibration(_) => NodeKind::ColorCalibration,
            Self::Scopes(_) => NodeKind::Scopes,
            Self::Prompt { .. } => NodeKind::Prompt,
            Self::Ai(_) => NodeKind::Ai,
            Self::Text { .. } => NodeKind::Text,
            Self::ToText { .. } => NodeKind::ToText,
            Self::ParseText { .. } => NodeKind::ParseText,
            Self::JoinText { .. } => NodeKind::JoinText,
            Self::TextTemplate { .. } => NodeKind::TextTemplate,
            Self::ReplaceText { .. } => NodeKind::ReplaceText,
            Self::TextTransform { .. } => NodeKind::TextTransform,
            Self::SliceSplitText { .. } => NodeKind::SliceSplitText,
            Self::TextInfo { .. } => NodeKind::TextInfo,
            Self::TextMatch { .. } => NodeKind::TextMatch,
            Self::TextToImage(_) => NodeKind::TextToImage,
            Self::ImageToText(_) => NodeKind::ImageToText,
            Self::Custom(_) => NodeKind::Custom,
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

    /// Straight RGBA fill of a Blank page. `None` for other kinds and for a gradient page.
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
        background.fill(*r, *g, *b)
    }

    /// Linear gradient of a Blank page when that mode is selected.
    pub fn blank_gradient(&self) -> Option<&BlankGradient> {
        match self {
            Self::Blank {
                background: BlankBackground::Gradient,
                gradient,
                ..
            } => Some(gradient),
            _ => None,
        }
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
            Self::Math { a, b, c, .. } => {
                if !a.is_finite() {
                    *a = 0.0;
                }
                if !b.is_finite() {
                    *b = 0.0;
                }
                if !c.is_finite() {
                    *c = 0.0;
                }
            }
            Self::VectorMath { a, b, c, scale, .. } => {
                for v in a.iter_mut().chain(b.iter_mut()).chain(c.iter_mut()) {
                    if !v.is_finite() {
                        *v = 0.0;
                    }
                }
                if !scale.is_finite() {
                    *scale = 1.0;
                }
            }
            Self::MapRange {
                value,
                from_min,
                from_max,
                to_min,
                to_max,
                steps,
                ..
            } => {
                if !value.is_finite() {
                    *value = 0.0;
                }
                if !from_min.is_finite() {
                    *from_min = 0.0;
                }
                if !from_max.is_finite() {
                    *from_max = 1.0;
                }
                if !to_min.is_finite() {
                    *to_min = 0.0;
                }
                if !to_max.is_finite() {
                    *to_max = 1.0;
                }
                *steps = clamp_finite(*steps, 0.0, 1024.0, 4.0);
            }
            Self::Clamp {
                value, min, max, ..
            } => {
                if !value.is_finite() {
                    *value = 0.0;
                }
                if !min.is_finite() {
                    *min = 0.0;
                }
                if !max.is_finite() {
                    *max = 1.0;
                }
            }
            Self::VectorXy { x: a, y: b, .. } => {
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
                gradient,
                ..
            } => {
                *ppi = BlankUnit::sanitized_ppi(*ppi);
                *width = sanitize_blank_length(*width, *unit, *ppi, 1920.0);
                *height = sanitize_blank_length(*height, *unit, *ppi, 1080.0);
                *r = clamp_finite(*r, 0.0, 255.0, 255.0);
                *g = clamp_finite(*g, 0.0, 255.0, 255.0);
                *b = clamp_finite(*b, 0.0, 255.0, 255.0);
                gradient.sanitize();
            }
            Self::Color {
                r,
                g,
                b,
                a,
                gradient,
                ..
            } => {
                *r = clamp_finite(*r, 0.0, 1.0, 0.5);
                *g = clamp_finite(*g, 0.0, 1.0, 0.5);
                *b = clamp_finite(*b, 0.0, 1.0, 0.5);
                *a = clamp_finite(*a, 0.0, 1.0, 1.0);
                gradient.sanitize();
            }
            Self::ColorRamp(ramp) => ramp.sanitize(),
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
            Self::ImageToAscii(opts) => {
                opts.width = opts.width.clamp(4, crate::data::AsciiArtboard::MAX_GRID_DIM);
                opts.height = opts
                    .height
                    .map(|h| h.clamp(3, crate::data::AsciiArtboard::MAX_GRID_DIM));
                opts.brightness = clamp_finite(opts.brightness, -1.0, 1.0, 0.0);
                opts.contrast = clamp_finite(opts.contrast, -1.0, 1.0, 0.0);
                opts.threshold = clamp_finite(opts.threshold, 0.0, 1.0, 0.5);
                opts.cell_aspect = clamp_finite(
                    opts.cell_aspect,
                    0.2,
                    2.0,
                    crate::data::AsciiArtboard::DEFAULT_CELL_W
                        / crate::data::AsciiArtboard::DEFAULT_CELL_H,
                );
            }
            Self::ChromaKey {
                key_r,
                key_g,
                key_b,
                similarity,
                smoothness,
                spill,
                clip_black,
                clip_white,
                choke,
                feather,
                ..
            } => {
                *key_r = clamp_finite(*key_r, 0.0, 255.0, 0.0);
                *key_g = clamp_finite(*key_g, 0.0, 255.0, 177.0);
                *key_b = clamp_finite(*key_b, 0.0, 255.0, 64.0);
                *similarity = clamp_finite(*similarity, 0.0, 100.0, 25.0);
                *smoothness = clamp_finite(*smoothness, 0.0, 100.0, 12.0);
                *spill = clamp_finite(*spill, 0.0, 100.0, 50.0);
                *clip_black = clamp_finite(*clip_black, 0.0, 100.0, 0.0);
                *clip_white = clamp_finite(*clip_white, 0.0, 100.0, 100.0);
                *choke = clamp_finite(*choke, -16.0, 16.0, 0.0);
                *feather = clamp_finite(*feather, 0.0, 32.0, 0.0);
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
            Self::BlendingEffect { layers } => {
                if layers.len() > MAX_BLEND_LAYERS {
                    layers.truncate(MAX_BLEND_LAYERS);
                }
                if layers.is_empty() {
                    layers.push(BlendLayer::default());
                }
                for layer in layers.iter_mut() {
                    if layer.name.chars().count() > MAX_BLEND_LAYER_NAME_LEN {
                        layer.name = layer.name.chars().take(MAX_BLEND_LAYER_NAME_LEN).collect();
                    }
                    layer.opacity = clamp_finite(layer.opacity, 0.0, 100.0, 100.0);
                }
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
            Self::DepthOfField {
                blades,
                bokeh_rotation,
                bokeh_roundness,
                focus,
                range,
                size,
                max_size,
                lens,
                ..
            } => {
                *blades = (*blades).clamp(3, 8);
                *bokeh_rotation = if bokeh_rotation.is_finite() {
                    let mut wrapped = *bokeh_rotation % 360.0;
                    if wrapped < 0.0 {
                        wrapped += 360.0;
                    }
                    wrapped
                } else {
                    0.0
                };
                *bokeh_roundness = clamp_finite(*bokeh_roundness, 0.0, 1.0, 0.0);
                *focus = clamp_finite(*focus, 0.0, 1.0, 0.5);
                *range = clamp_finite(*range, 0.0, 1.0, 0.0);
                *size = clamp_finite(*size, 0.0, 128.0, 16.0);
                *max_size = max_size.map(|cap| clamp_finite(cap, 0.0, 128.0, *size));
                lens.catseye = clamp_finite(lens.catseye, 0.0, 1.0, 0.0);
                lens.astigmatism = clamp_finite(lens.astigmatism, 0.0, 1.0, 0.0);
                lens.barndoors = clamp_finite(lens.barndoors, 0.0, 1.0, 0.0);
                lens.axial = clamp_finite(lens.axial, 0.0, 1.0, 0.0);
            }
            Self::Tile {
                columns,
                rows,
                offset_x,
                offset_y,
                ..
            } => {
                *columns = (*columns).clamp(TILE_COUNT_MIN, TILE_COUNT_MAX);
                *rows = (*rows).clamp(TILE_COUNT_MIN, TILE_COUNT_MAX);
                *offset_x = clamp_finite(*offset_x, -1.0, 1.0, 0.0);
                *offset_y = clamp_finite(*offset_y, -1.0, 1.0, 0.0);
            }
            Self::Noise(noise) => {
                *noise = noise.sanitized();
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
            Self::Custom(custom) => {
                if custom.schema_version == 0 {
                    custom.schema_version = 1;
                }
                if !custom.params.is_object() {
                    custom.params = serde_json::Value::Object(serde_json::Map::new());
                }
            }
            Self::Output
            | Self::GroupInput
            | Self::GroupOutput
            | Self::ImageInput { .. }
            | Self::Sum
            | Self::Reroute
            | Self::Logic { .. }
            | Self::CreateOutline { .. }
            | Self::Ai(_) => {}
            Self::Prompt { attachments, .. } => {
                let mut deduped = Vec::with_capacity(attachments.len());
                for item in attachments.drain(..) {
                    if let Some(norm) = item.normalized()
                        && !deduped.contains(&norm)
                    {
                        deduped.push(norm);
                    }
                }
                *attachments = deduped;
            }
            Self::NodeGroup(data) => {
                for port in &mut data.ports {
                    let cleaned: String = port
                        .label
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(64)
                        .collect();
                    port.label = cleaned;
                    let cleaned_desc: String = port
                        .description
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(256)
                        .collect();
                    port.description = cleaned_desc;
                    port.sanitize_default_value();
                }
            }
            Self::FillStroke {
                fill_r,
                fill_g,
                fill_b,
                fill_a,
                stroke_r,
                stroke_g,
                stroke_b,
                stroke_a,
                stroke_width,
                ..
            } => {
                *fill_r = clamp_finite(*fill_r, 0.0, 1.0, 0.0);
                *fill_g = clamp_finite(*fill_g, 0.0, 1.0, 0.0);
                *fill_b = clamp_finite(*fill_b, 0.0, 1.0, 0.0);
                *fill_a = clamp_finite(*fill_a, 0.0, 1.0, 1.0);
                *stroke_r = clamp_finite(*stroke_r, 0.0, 1.0, 0.0);
                *stroke_g = clamp_finite(*stroke_g, 0.0, 1.0, 0.0);
                *stroke_b = clamp_finite(*stroke_b, 0.0, 1.0, 0.0);
                *stroke_a = clamp_finite(*stroke_a, 0.0, 1.0, 1.0);
                *stroke_width = clamp_finite(*stroke_width, 0.0, 255.0, 2.0);
            }
            Self::Rasterize { scale } => {
                *scale = sanitize_raster_scale(*scale);
            }
            Self::Light(p) => p.sanitize(),
            Self::WhiteBalance(p) => p.sanitize(),
            Self::Presence(p) => p.sanitize(),
            Self::Vignette(p) => p.sanitize(),
            Self::FilmGrain(p) => p.sanitize(),
            Self::Glow(p) => p.sanitize(),
            Self::ToneCurve(p) => p.sanitize(),
            Self::ColorMixer(p) => p.sanitize(),
            Self::ColorGrading(p) => p.sanitize(),
            Self::Sharpen(p) => p.sanitize(),
            Self::Denoise(p) => p.sanitize(),
            Self::Lut3d(p) => p.sanitize(),
            Self::CropStraighten(p) => p.sanitize(),
            Self::LensCorrection(p) => p.sanitize(),
            Self::Offset(p) => p.sanitize(),
            Self::PhotoMask(p) => p.sanitize(),
            Self::BlackAndWhite(p) => p.sanitize(),
            Self::ColorCalibration(p) => p.sanitize(),
            Self::Scopes(p) => p.sanitize(),
            Self::Boolean { .. } => {}
            Self::Compare {
                epsilon,
                a_num,
                b_num,
                a_vec,
                b_vec,
                a_color,
                b_color,
                ..
            } => {
                *epsilon = sanitize_compare_epsilon(*epsilon);
                *a_num = if a_num.is_finite() { *a_num } else { 0.0 };
                *b_num = if b_num.is_finite() { *b_num } else { 0.0 };
                for v in a_vec.iter_mut().chain(b_vec.iter_mut()) {
                    if !v.is_finite() {
                        *v = 0.0;
                    }
                }
                for c in a_color.iter_mut().chain(b_color.iter_mut()) {
                    *c = clamp_finite(*c, 0.0, 1.0, 1.0);
                }
            }
            Self::IfElse {
                data_type,
                true_value,
                false_value,
                ..
            } => {
                if !SocketType::ALL_USER_TYPES.contains(data_type) {
                    *data_type = SocketType::Image;
                }
                sanitize_group_port_value_for_type(*data_type, true_value);
                sanitize_group_port_value_for_type(*data_type, false_value);
            }
            Self::ToText {
                number,
                vec2,
                color,
                decimals,
                pad_width,
                ..
            } => {
                *number = if number.is_finite() { *number } else { 0.0 };
                for v in vec2 {
                    *v = if v.is_finite() { *v } else { 0.0 };
                }
                for c in color {
                    *c = clamp_finite(*c, 0.0, 1.0, 1.0);
                }
                *decimals = (*decimals).clamp(-1, MAX_TEXT_DECIMALS);
                *pad_width = (*pad_width).min(MAX_TEXT_PAD_WIDTH);
            }
            Self::ParseText {
                fallback_num,
                fallback_color,
                ..
            } => {
                *fallback_num = if fallback_num.is_finite() {
                    *fallback_num
                } else {
                    0.0
                };
                for c in fallback_color {
                    *c = clamp_finite(*c, 0.0, 1.0, 1.0);
                }
            }
            Self::TextTemplate {
                slot_count,
                slot_defaults,
                ..
            } => {
                *slot_count = (*slot_count).clamp(1, MAX_TEMPLATE_SLOTS);
                slot_defaults.resize(*slot_count, String::new());
            }
            Self::TextTransform { width, .. } => {
                *width = (*width).clamp(1, MAX_TEXT_WRAP_WIDTH);
            }
            Self::Text { .. }
            | Self::JoinText { .. }
            | Self::ReplaceText { .. }
            | Self::SliceSplitText { .. }
            | Self::TextInfo { .. }
            | Self::TextMatch { .. }
            | Self::ImageToText(_) => {}
            Self::TextToImage(params) => params.sanitize(),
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
            Self::Math { op, a, b, c, clamp } => {
                op.hash(state);
                a.to_bits().hash(state);
                b.to_bits().hash(state);
                c.to_bits().hash(state);
                clamp.hash(state);
            }
            Self::VectorMath {
                op,
                space,
                a,
                b,
                c,
                scale,
            } => {
                op.hash(state);
                space.hash(state);
                for v in a.iter().chain(b.iter()).chain(c.iter()) {
                    v.to_bits().hash(state);
                }
                scale.to_bits().hash(state);
            }
            Self::MapRange {
                interpolation,
                clamp,
                value,
                from_min,
                from_max,
                to_min,
                to_max,
                steps,
            } => {
                interpolation.hash(state);
                clamp.hash(state);
                value.to_bits().hash(state);
                from_min.to_bits().hash(state);
                from_max.to_bits().hash(state);
                to_min.to_bits().hash(state);
                to_max.to_bits().hash(state);
                steps.to_bits().hash(state);
            }
            Self::Clamp {
                mode,
                value,
                min,
                max,
            } => {
                mode.hash(state);
                value.to_bits().hash(state);
                min.to_bits().hash(state);
                max.to_bits().hash(state);
            }
            Self::Output
            | Self::Sum
            | Self::Reroute
            | Self::GroupInput
            | Self::GroupOutput => {}
            Self::Boolean { value } => value.hash(state),
            Self::Prompt { text, attachments } => {
                text.hash(state);
                attachments.hash(state);
            }
            Self::Ai(ai) => ai.hash(state),
            Self::Text { value } => value.hash(state),
            Self::ToText {
                data_type,
                number,
                bool_val,
                vec2,
                color,
                decimals,
                pad_width,
                color_format,
            } => {
                data_type.hash(state);
                number.to_bits().hash(state);
                bool_val.hash(state);
                for v in vec2 {
                    v.to_bits().hash(state);
                }
                for c in color {
                    c.to_bits().hash(state);
                }
                decimals.hash(state);
                pad_width.hash(state);
                color_format.hash(state);
            }
            Self::ParseText {
                target,
                text,
                fallback_num,
                fallback_bool,
                fallback_color,
            } => {
                target.hash(state);
                text.hash(state);
                fallback_num.to_bits().hash(state);
                fallback_bool.hash(state);
                for c in fallback_color {
                    c.to_bits().hash(state);
                }
            }
            Self::JoinText {
                delimiter,
                skip_empty,
            } => {
                delimiter.hash(state);
                skip_empty.hash(state);
            }
            Self::TextTemplate {
                template,
                slot_count,
                slot_defaults,
            } => {
                template.hash(state);
                slot_count.hash(state);
                slot_defaults.hash(state);
            }
            Self::ReplaceText {
                text,
                find,
                replace,
                use_regex,
                case_sensitive,
                replace_all,
            } => {
                text.hash(state);
                find.hash(state);
                replace.hash(state);
                use_regex.hash(state);
                case_sensitive.hash(state);
                replace_all.hash(state);
            }
            Self::TextTransform { op, text, width } => {
                op.hash(state);
                text.hash(state);
                width.hash(state);
            }
            Self::SliceSplitText {
                mode,
                text,
                start,
                length,
                delimiter,
                index,
                pattern,
            } => {
                mode.hash(state);
                text.hash(state);
                start.hash(state);
                length.hash(state);
                delimiter.hash(state);
                index.hash(state);
                pattern.hash(state);
            }
            Self::TextInfo { text } => text.hash(state),
            Self::TextMatch {
                op,
                text,
                pattern,
                case_sensitive,
            } => {
                op.hash(state);
                text.hash(state);
                pattern.hash(state);
                case_sensitive.hash(state);
            }
            Self::TextToImage(params) => params.hash_bits(state),
            Self::ImageToText(params) => params.hash(state),
            Self::Compare {
                data_type,
                op,
                vec_mode,
                epsilon,
                a_num,
                b_num,
                a_vec,
                b_vec,
                a_color,
                b_color,
                a_text,
                b_text,
            } => {
                data_type.hash(state);
                op.hash(state);
                vec_mode.hash(state);
                epsilon.to_bits().hash(state);
                a_num.to_bits().hash(state);
                b_num.to_bits().hash(state);
                for v in a_vec.iter().chain(b_vec.iter()) {
                    v.to_bits().hash(state);
                }
                for c in a_color.iter().chain(b_color.iter()) {
                    c.to_bits().hash(state);
                }
                a_text.hash(state);
                b_text.hash(state);
            }
            Self::IfElse {
                data_type,
                condition,
                true_value,
                false_value,
            } => {
                data_type.hash(state);
                condition.hash(state);
                true_value.hash_bits(state);
                false_value.hash_bits(state);
            }
            Self::NodeGroup(data) => {
                data.next_index.hash(state);
                for port in &data.ports {
                    port.key.hash(state);
                    port.label.hash(state);
                    port.ty.hash(state);
                    port.dir.hash(state);
                    port.member_key.hash(state);
                    port.socket.hash(state);
                    port.description.hash(state);
                    port.default_value.hash_bits(state);
                    port.number.hash_bits(state);
                }
            }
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
                gradient,
            } => {
                width.to_bits().hash(state);
                height.to_bits().hash(state);
                unit.hash(state);
                ppi.to_bits().hash(state);
                background.hash(state);
                r.to_bits().hash(state);
                g.to_bits().hash(state);
                b.to_bits().hash(state);
                gradient.hash_bits(state);
            }
            Self::Color {
                r,
                g,
                b,
                a,
                is_gradient,
                gradient,
            } => {
                r.to_bits().hash(state);
                g.to_bits().hash(state);
                b.to_bits().hash(state);
                a.to_bits().hash(state);
                is_gradient.hash(state);
                gradient.hash_bits(state);
            }
            Self::ColorRamp(ramp) => ramp.hash_bits(state),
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
            Self::ImageToAscii(opts) => {
                opts.charset.hash(state);
                opts.custom_chars.hash(state);
                opts.dither.hash(state);
                opts.width.hash(state);
                opts.height.hash(state);
                opts.brightness.to_bits().hash(state);
                opts.contrast.to_bits().hash(state);
                opts.invert.hash(state);
                opts.threshold.to_bits().hash(state);
                opts.cell_aspect.to_bits().hash(state);
                opts.resize_board.hash(state);
            }
            Self::ChromaKey {
                key_r,
                key_g,
                key_b,
                similarity,
                smoothness,
                spill,
                clip_black,
                clip_white,
                choke,
                feather,
                invert_matte,
            } => {
                key_r.to_bits().hash(state);
                key_g.to_bits().hash(state);
                key_b.to_bits().hash(state);
                similarity.to_bits().hash(state);
                smoothness.to_bits().hash(state);
                spill.to_bits().hash(state);
                clip_black.to_bits().hash(state);
                clip_white.to_bits().hash(state);
                choke.to_bits().hash(state);
                feather.to_bits().hash(state);
                invert_matte.hash(state);
            }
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
            Self::BlendingEffect { layers } => {
                layers.len().hash(state);
                for layer in layers.iter().take(MAX_BLEND_LAYERS) {
                    layer.mode.hash(state);
                    layer.opacity.to_bits().hash(state);
                    layer.visible.hash(state);
                }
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
            Self::Tile {
                size_mode,
                columns,
                rows,
                mirror_x,
                mirror_y,
                offset_x,
                offset_y,
            } => {
                size_mode.hash(state);
                columns.hash(state);
                rows.hash(state);
                mirror_x.hash(state);
                mirror_y.hash(state);
                offset_x.to_bits().hash(state);
                offset_y.to_bits().hash(state);
            }
            Self::DepthOfField {
                bokeh,
                blades,
                bokeh_rotation,
                bokeh_roundness,
                focus,
                range,
                size,
                max_size,
                lens,
            } => {
                bokeh.hash(state);
                blades.hash(state);
                bokeh_rotation.to_bits().hash(state);
                bokeh_roundness.to_bits().hash(state);
                focus.to_bits().hash(state);
                range.to_bits().hash(state);
                size.to_bits().hash(state);
                max_size.is_some().hash(state);
                if let Some(cap) = max_size {
                    cap.to_bits().hash(state);
                }
                lens.catseye.to_bits().hash(state);
                lens.astigmatism.to_bits().hash(state);
                lens.barndoors.to_bits().hash(state);
                lens.axial.to_bits().hash(state);
                lens.axial_colors.hash(state);
                lens.eclipsed.hash(state);
            }
            Self::Noise(noise) => noise.hash_bits(state),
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
            Self::CreateOutline { split_by_color } => {
                split_by_color.hash(state);
            }
            Self::FillStroke {
                fill_r,
                fill_g,
                fill_b,
                fill_a,
                fill_on,
                stroke_r,
                stroke_g,
                stroke_b,
                stroke_a,
                stroke_width,
            } => {
                fill_r.to_bits().hash(state);
                fill_g.to_bits().hash(state);
                fill_b.to_bits().hash(state);
                fill_a.to_bits().hash(state);
                fill_on.hash(state);
                stroke_r.to_bits().hash(state);
                stroke_g.to_bits().hash(state);
                stroke_b.to_bits().hash(state);
                stroke_a.to_bits().hash(state);
                stroke_width.to_bits().hash(state);
            }
            Self::Rasterize { scale } => {
                scale.to_bits().hash(state);
            }
            Self::Light(p) => p.hash_eval(state),
            Self::WhiteBalance(p) => p.hash_eval(state),
            Self::Presence(p) => p.hash_eval(state),
            Self::Vignette(p) => p.hash_eval(state),
            Self::FilmGrain(p) => p.hash_eval(state),
            Self::Glow(p) => p.hash_eval(state),
            Self::ToneCurve(p) => p.hash_eval(state),
            Self::ColorMixer(p) => p.hash_eval(state),
            Self::ColorGrading(p) => p.hash_eval(state),
            Self::Sharpen(p) => p.hash_eval(state),
            Self::Denoise(p) => p.hash_eval(state),
            Self::Lut3d(p) => p.hash_eval(state),
            Self::CropStraighten(p) => p.hash_eval(state),
            Self::LensCorrection(p) => p.hash_eval(state),
            Self::Offset(p) => p.hash_eval(state),
            Self::PhotoMask(p) => p.hash_eval(state),
            Self::BlackAndWhite(p) => p.hash_eval(state),
            Self::ColorCalibration(p) => p.hash_eval(state),
            Self::Scopes(p) => p.hash_eval(state),
            Self::Custom(custom) => {
                custom.type_id.hash(state);
                custom.schema_version.hash(state);
                if let Ok(canonical) = serde_json::to_string(&custom.params) {
                    canonical.hash(state);
                }
            }
        }
    }

    pub fn has_resettable_params(&self) -> bool {
        match self {
            Self::Output
            | Self::Sum
            | Self::Reroute
            | Self::NodeGroup(_)
            | Self::GroupInput
            | Self::GroupOutput
            | Self::ImageOutput(_) => false,
            Self::Custom(custom) => !custom.param_defs.is_empty(),
            _ => true,
        }
    }

    pub fn can_reset_param(&self, key: &str) -> bool {
        match self {
            Self::Value { .. } => key == "value",
            Self::Math { .. } => matches!(key, "op" | "a" | "b" | "c" | "clamp"),
            Self::VectorMath { .. } => {
                matches!(key, "op" | "space" | "vec_a" | "vec_b" | "vec_c" | "scale")
            }
            Self::MapRange { .. } => matches!(
                key,
                "interpolation"
                    | "clamp"
                    | "value"
                    | "from_min"
                    | "from_max"
                    | "to_min"
                    | "to_max"
                    | "steps"
            ),
            Self::Clamp { .. } => matches!(key, "mode" | "value" | "min" | "max"),
            Self::Invert { .. } => key == "amount",
            Self::Levels { .. } => matches!(
                key,
                "in_black" | "in_white" | "gamma" | "out_black" | "out_white"
            ),
            Self::ImageInput { .. } => key == "source",
            Self::Blank { .. } => {
                matches!(
                    key,
                    "width" | "height" | "unit" | "ppi" | "background" | "color" | "gradient"
                )
            }
            Self::Color { .. } => matches!(key, "color" | "gradient" | "r" | "g" | "b" | "a"),
            Self::ColorRamp(_) => matches!(
                key,
                "factor" | "color_mode" | "interpolation" | "hue_interpolation" | "stops" | "ramp"
            ),
            Self::Channels {
                custom_channels, ..
            } => key == "mode" || parse_custom_channel_index(key, custom_channels.len()).is_some(),
            Self::Hsl { .. } => matches!(key, "hue" | "saturation" | "lightness"),
            Self::Threshold { .. } => key == "threshold",
            Self::ImageToAscii(_) => matches!(
                key,
                "charset"
                    | "custom_chars"
                    | "dither"
                    | "width"
                    | "height"
                    | "brightness"
                    | "contrast"
                    | "invert"
                    | "threshold"
                    | "cell_aspect"
                    | "resize_board"
            ),
            Self::ChromaKey { .. } => matches!(
                key,
                "key_color"
                    | "similarity"
                    | "smoothness"
                    | "spill"
                    | "clip_black"
                    | "clip_white"
                    | "choke"
                    | "feather"
                    | "invert_matte"
            ),
            Self::Filters { .. } => matches!(key, "filter" | "radius"),
            Self::ResizeImage { .. } => {
                matches!(
                    key,
                    "filter" | "fit" | "out-w" | "out-h" | "scale" | "long-edge"
                )
            }
            Self::BlendingEffect { layers } => parse_blend_layer_param(key, layers.len()).is_some(),
            Self::Mix { .. } => key == "factor",
            Self::Transform { .. } => matches!(key, "x" | "y" | "rotation" | "scale"),
            Self::DepthOfField { .. } => matches!(
                key,
                "bokeh"
                    | "blades"
                    | "bokeh-rotation"
                    | "bokeh-roundness"
                    | "focus"
                    | "range"
                    | "size"
                    | "max"
                    | "catseye"
                    | "astigmatism"
                    | "barndoors"
                    | "axial"
                    | "axial-colors"
                    | "eclipsed"
            ),
            Self::Tile { .. } => matches!(
                key,
                "size_mode" | "columns" | "rows" | "mirror_x" | "mirror_y" | "offset_x" | "offset_y"
            ),
            Self::Noise(_) => NoiseParams::is_param_key(key),
            Self::VectorXy { .. } => matches!(key, "mode" | "x" | "y"),
            Self::Boolean { .. } => key == "value",
            Self::Logic { op, .. } => {
                if op.arity() == 1 {
                    matches!(key, "op" | "a")
                } else {
                    matches!(key, "op" | "a" | "b")
                }
            }
            Self::Compare { data_type, op, .. } => match key {
                "data_type" | "op" | "a" | "b" => true,
                "vec_mode" => *data_type == CompareDataType::Vec2,
                "epsilon" => op.uses_epsilon(*data_type),
                _ => false,
            },
            Self::IfElse { data_type, .. } => match key {
                "data_type" | "condition" => true,
                "true" | "false" => matches!(
                    data_type,
                    SocketType::Number
                        | SocketType::Bool
                        | SocketType::Text
                        | SocketType::Color
                        | SocketType::Vec2
                ),
                _ => false,
            },
            Self::Text { .. }
            | Self::ToText { .. }
            | Self::ParseText { .. }
            | Self::JoinText { .. }
            | Self::TextTemplate { .. }
            | Self::ReplaceText { .. }
            | Self::TextTransform { .. }
            | Self::SliceSplitText { .. }
            | Self::TextInfo { .. }
            | Self::TextMatch { .. }
            | Self::TextToImage(_)
            | Self::ImageToText(_) => false,
            Self::CreateOutline { .. } => key == "split_by_color",
            Self::FillStroke { .. } => matches!(key, "fill" | "fill_on" | "stroke" | "width"),
            Self::Rasterize { .. } => key == "scale",
            Self::Light(_) => matches!(
                key,
                "exposure" | "contrast" | "highlights" | "shadows" | "whites" | "blacks" | "strength"
            ),
            Self::WhiteBalance(_) => {
                matches!(key, "temperature" | "tint" | "vibrance" | "saturation" | "strength")
            }
            Self::Presence(_) => matches!(key, "texture" | "clarity" | "dehaze" | "strength"),
            Self::Vignette(_) => matches!(
                key,
                "amount"
                    | "midpoint"
                    | "roundness"
                    | "feather"
                    | "highlights"
                    | "center_x"
                    | "center_y"
                    | "strength"
            ),
            Self::FilmGrain(_) => matches!(
                key,
                "amount" | "size" | "roughness" | "chromatic" | "shadow_weight" | "seed" | "strength"
            ),
            Self::Glow(_) => {
                matches!(key, "amount" | "threshold" | "radius" | "spread" | "halation" | "strength")
            }
            Self::ToneCurve(_) => matches!(key, "master" | "red" | "green" | "blue" | "luma" | "strength"),
            Self::ColorMixer(_) => matches!(key, "hue" | "saturation" | "luminance" | "strength"),
            Self::ColorGrading(_) => matches!(key, "blending" | "balance" | "strength"),
            Self::Sharpen(_) => matches!(key, "amount" | "radius" | "detail" | "masking" | "strength"),
            Self::Denoise(_) => matches!(key, "luminance_nr" | "color_nr" | "detail" | "strength"),
            Self::Lut3d(_) => matches!(key, "path" | "intensity" | "interpolation" | "strength"),
            Self::CropStraighten(_) => matches!(
                key,
                "aspect" | "left" | "top" | "right" | "bottom" | "straighten" | "flip_h" | "flip_v"
            ),
            Self::LensCorrection(_) => matches!(
                key,
                "distortion"
                    | "chromatic_aberration"
                    | "defringe_purple"
                    | "vertical"
                    | "horizontal"
                    | "auto_crop"
            ),
            Self::Offset(_) => matches!(key, "offset_x" | "offset_y" | "wrap_mode"),
            Self::PhotoMask(_) => matches!(
                key,
                "mode"
                    | "feather"
                    | "range_min"
                    | "range_max"
                    | "falloff"
                    | "tolerance"
                    | "softness"
                    | "invert"
            ),
            Self::BlackAndWhite(_) => matches!(
                key,
                "red"
                    | "orange"
                    | "yellow"
                    | "green"
                    | "aqua"
                    | "blue"
                    | "purple"
                    | "magenta"
                    | "tint_amount"
                    | "tint_hue"
                    | "strength"
            ),
            Self::ColorCalibration(_) => matches!(
                key,
                "shadow_tint"
                    | "red_hue"
                    | "red_sat"
                    | "green_hue"
                    | "green_sat"
                    | "blue_hue"
                    | "blue_sat"
                    | "strength"
            ),
            Self::Scopes(_) => key == "mode",
            Self::Custom(custom) => custom.param_defs.iter().any(|d| d.key == key),
            Self::Prompt { .. } => matches!(key, "text" | "attachments"),
            Self::Ai(_) => matches!(
                key,
                "system_prompt" | "provider_id" | "model" | "output_mode"
            ),
            Self::Output
            | Self::Sum
            | Self::Reroute
            | Self::NodeGroup(_)
            | Self::GroupInput
            | Self::GroupOutput
            | Self::ImageOutput(_) => false,
        }
    }

    pub fn is_param_default(&self, key: &str) -> bool {
        let def = Self::default_for(self.kind());
        match (self, &def) {
            (Self::Value { value }, Self::Value { value: d_val }) => {
                if key == "value" {
                    f32_eq(*value, *d_val)
                } else {
                    true
                }
            }
            (
                Self::Math { op, a, b, c, clamp },
                Self::Math {
                    op: d_op,
                    a: d_a,
                    b: d_b,
                    c: d_c,
                    clamp: d_clamp,
                },
            ) => match key {
                "op" => op == d_op,
                "a" => f32_eq(*a, *d_a),
                "b" => f32_eq(*b, *d_b),
                "c" => f32_eq(*c, *d_c),
                "clamp" => clamp == d_clamp,
                _ => true,
            },
            (
                Self::VectorMath {
                    op,
                    space,
                    a,
                    b,
                    c,
                    scale,
                },
                Self::VectorMath {
                    op: d_op,
                    space: d_space,
                    a: d_a,
                    b: d_b,
                    c: d_c,
                    scale: d_scale,
                },
            ) => match key {
                "op" => op == d_op,
                "space" => space == d_space,
                "vec_a" => f32_eq(a[0], d_a[0]) && f32_eq(a[1], d_a[1]) && f32_eq(a[2], d_a[2]),
                "vec_b" => f32_eq(b[0], d_b[0]) && f32_eq(b[1], d_b[1]) && f32_eq(b[2], d_b[2]),
                "vec_c" => f32_eq(c[0], d_c[0]) && f32_eq(c[1], d_c[1]) && f32_eq(c[2], d_c[2]),
                "scale" => f32_eq(*scale, *d_scale),
                _ => true,
            },
            (
                Self::MapRange {
                    interpolation,
                    clamp,
                    value,
                    from_min,
                    from_max,
                    to_min,
                    to_max,
                    steps,
                },
                Self::MapRange {
                    interpolation: d_i,
                    clamp: d_c,
                    value: d_v,
                    from_min: d_fn,
                    from_max: d_fx,
                    to_min: d_tn,
                    to_max: d_tx,
                    steps: d_s,
                },
            ) => match key {
                "interpolation" => interpolation == d_i,
                "clamp" => clamp == d_c,
                "value" => f32_eq(*value, *d_v),
                "from_min" => f32_eq(*from_min, *d_fn),
                "from_max" => f32_eq(*from_max, *d_fx),
                "to_min" => f32_eq(*to_min, *d_tn),
                "to_max" => f32_eq(*to_max, *d_tx),
                "steps" => f32_eq(*steps, *d_s),
                _ => true,
            },
            (
                Self::Clamp {
                    mode,
                    value,
                    min,
                    max,
                },
                Self::Clamp {
                    mode: d_m,
                    value: d_v,
                    min: d_min,
                    max: d_max,
                },
            ) => match key {
                "mode" => mode == d_m,
                "value" => f32_eq(*value, *d_v),
                "min" => f32_eq(*min, *d_min),
                "max" => f32_eq(*max, *d_max),
                _ => true,
            },
            (Self::Invert { amount }, Self::Invert { amount: d_amt }) => {
                if key == "amount" {
                    f32_eq(*amount, *d_amt)
                } else {
                    true
                }
            }
            (
                Self::Levels {
                    in_black,
                    in_white,
                    gamma,
                    out_black,
                    out_white,
                },
                Self::Levels {
                    in_black: d_ib,
                    in_white: d_iw,
                    gamma: d_gm,
                    out_black: d_ob,
                    out_white: d_ow,
                },
            ) => match key {
                "in_black" => f32_eq(*in_black, *d_ib),
                "in_white" => f32_eq(*in_white, *d_iw),
                "gamma" => f32_eq(*gamma, *d_gm),
                "out_black" => f32_eq(*out_black, *d_ob),
                "out_white" => f32_eq(*out_white, *d_ow),
                _ => true,
            },
            (Self::ImageInput { source }, Self::ImageInput { source: d_src }) => {
                if key == "source" {
                    source == d_src
                } else {
                    true
                }
            }
            (
                Self::Blank {
                    width,
                    height,
                    unit,
                    ppi,
                    background,
                    r,
                    g,
                    b,
                    gradient,
                },
                Self::Blank {
                    width: d_w,
                    height: d_h,
                    unit: d_unit,
                    ppi: d_ppi,
                    background: d_bg,
                    r: d_r,
                    g: d_g,
                    b: d_b,
                    gradient: d_gradient,
                },
            ) => match key {
                "width" => f32_eq(*width, unit.from_pixels(*d_w, *ppi)),
                "height" => f32_eq(*height, unit.from_pixels(*d_h, *ppi)),
                "unit" => unit == d_unit,
                "ppi" => f32_eq(*ppi, *d_ppi),
                "background" => background == d_bg,
                "color" => f32_eq(*r, *d_r) && f32_eq(*g, *d_g) && f32_eq(*b, *d_b),
                "gradient" => gradient.approx_eq(d_gradient),
                _ => true,
            },
            (
                Self::Color {
                    r,
                    g,
                    b,
                    a,
                    is_gradient,
                    gradient,
                },
                Self::Color {
                    r: d_r,
                    g: d_g,
                    b: d_b,
                    a: d_a,
                    is_gradient: d_is_grad,
                    gradient: d_grad,
                },
            ) => match key {
                "color" => {
                    *is_gradient == *d_is_grad
                        && f32_eq(*r, *d_r)
                        && f32_eq(*g, *d_g)
                        && f32_eq(*b, *d_b)
                        && f32_eq(*a, *d_a)
                }
                "gradient" => *is_gradient == *d_is_grad && gradient.approx_eq(d_grad),
                "r" => f32_eq(*r, *d_r),
                "g" => f32_eq(*g, *d_g),
                "b" => f32_eq(*b, *d_b),
                "a" => f32_eq(*a, *d_a),
                _ => true,
            },
            (Self::ColorRamp(ramp), Self::ColorRamp(d_ramp)) => match key {
                "factor" => f32_eq(ramp.factor, d_ramp.factor),
                "color_mode" => ramp.color_mode == d_ramp.color_mode,
                "interpolation" => ramp.interpolation == d_ramp.interpolation,
                "hue_interpolation" => ramp.hue_interpolation == d_ramp.hue_interpolation,
                "stops" => ramp.stops.len() == d_ramp.stops.len()
                    && ramp
                        .stops
                        .iter()
                        .zip(&d_ramp.stops)
                        .all(|(a, b)| a.approx_eq(*b)),
                "ramp" => ramp.approx_eq(d_ramp),
                _ => true,
            },
            (
                Self::Channels {
                    mode,
                    custom_channels,
                },
                Self::Channels { mode: d_mode, .. },
            ) => {
                if key == "mode" {
                    mode == d_mode
                } else if let Some(idx) = parse_custom_channel_index(key, custom_channels.len()) {
                    custom_channels[idx] == default_custom_channel_name(idx)
                } else {
                    true
                }
            }
            (
                Self::Hsl {
                    hue,
                    saturation,
                    lightness,
                },
                Self::Hsl {
                    hue: d_h,
                    saturation: d_s,
                    lightness: d_l,
                },
            ) => match key {
                "hue" => f32_eq(*hue, *d_h),
                "saturation" => f32_eq(*saturation, *d_s),
                "lightness" => f32_eq(*lightness, *d_l),
                _ => true,
            },
            (Self::Threshold { threshold }, Self::Threshold { threshold: d_t }) => {
                if key == "threshold" {
                    f32_eq(*threshold, *d_t)
                } else {
                    true
                }
            }
            (Self::ImageToAscii(a), Self::ImageToAscii(d)) => match key {
                "charset" => a.charset == d.charset,
                "custom_chars" => a.custom_chars == d.custom_chars,
                "dither" => a.dither == d.dither,
                "width" => a.width == d.width,
                "height" => a.height == d.height,
                "brightness" => f32_eq(a.brightness, d.brightness),
                "contrast" => f32_eq(a.contrast, d.contrast),
                "invert" => a.invert == d.invert,
                "threshold" => f32_eq(a.threshold, d.threshold),
                "cell_aspect" => f32_eq(a.cell_aspect, d.cell_aspect),
                "resize_board" => a.resize_board == d.resize_board,
                _ => true,
            },
            (
                Self::ChromaKey {
                    key_r,
                    key_g,
                    key_b,
                    similarity,
                    smoothness,
                    spill,
                    clip_black,
                    clip_white,
                    choke,
                    feather,
                    invert_matte,
                },
                Self::ChromaKey {
                    key_r: d_kr,
                    key_g: d_kg,
                    key_b: d_kb,
                    similarity: d_sim,
                    smoothness: d_smo,
                    spill: d_sp,
                    clip_black: d_cb,
                    clip_white: d_cw,
                    choke: d_ch,
                    feather: d_fe,
                    invert_matte: d_inv,
                },
            ) => match key {
                "key_color" => {
                    f32_eq(*key_r, *d_kr) && f32_eq(*key_g, *d_kg) && f32_eq(*key_b, *d_kb)
                }
                "similarity" => f32_eq(*similarity, *d_sim),
                "smoothness" => f32_eq(*smoothness, *d_smo),
                "spill" => f32_eq(*spill, *d_sp),
                "clip_black" => f32_eq(*clip_black, *d_cb),
                "clip_white" => f32_eq(*clip_white, *d_cw),
                "choke" => f32_eq(*choke, *d_ch),
                "feather" => f32_eq(*feather, *d_fe),
                "invert_matte" => invert_matte == d_inv,
                _ => true,
            },
            (
                Self::Filters { filter, radius },
                Self::Filters {
                    filter: d_f,
                    radius: d_r,
                },
            ) => match key {
                "filter" => filter == d_f,
                "radius" => f32_eq(*radius, *d_r),
                _ => true,
            },
            (
                Self::ResizeImage {
                    filter,
                    fit,
                    width,
                    height,
                    scale,
                    long_edge,
                    ..
                },
                Self::ResizeImage {
                    filter: d_f,
                    fit: d_fit,
                    width: d_w,
                    height: d_h,
                    scale: d_sc,
                    long_edge: d_le,
                    ..
                },
            ) => match key {
                "filter" => filter == d_f,
                "fit" => fit == d_fit,
                "out-w" => width == d_w,
                "out-h" => height == d_h,
                "scale" => f32_eq(*scale, *d_sc),
                "long-edge" => long_edge == d_le,
                _ => true,
            },
            (Self::BlendingEffect { layers }, Self::BlendingEffect { .. }) => {
                match parse_blend_layer_param(key, layers.len()) {
                    Some((idx, BlendLayerParam::Mode)) => layers[idx].mode == BlendMode::Normal,
                    Some((idx, BlendLayerParam::Opacity)) => f32_eq(layers[idx].opacity, 100.0),
                    Some((idx, BlendLayerParam::Name)) => {
                        layers[idx].name == default_blend_layer_name(idx)
                    }
                    Some((idx, BlendLayerParam::Visible)) => layers[idx].visible,
                    None => true,
                }
            }
            (
                Self::Tile {
                    size_mode,
                    columns,
                    rows,
                    mirror_x,
                    mirror_y,
                    offset_x,
                    offset_y,
                },
                Self::Tile {
                    size_mode: d_mode,
                    columns: d_cols,
                    rows: d_rows,
                    mirror_x: d_mx,
                    mirror_y: d_my,
                    offset_x: d_ox,
                    offset_y: d_oy,
                },
            ) => match key {
                "size_mode" => size_mode == d_mode,
                "columns" => columns == d_cols,
                "rows" => rows == d_rows,
                "mirror_x" => mirror_x == d_mx,
                "mirror_y" => mirror_y == d_my,
                "offset_x" => f32_eq(*offset_x, *d_ox),
                "offset_y" => f32_eq(*offset_y, *d_oy),
                _ => true,
            },
            (Self::Mix { factor }, Self::Mix { factor: d_f }) => {
                if key == "factor" {
                    f32_eq(*factor, *d_f)
                } else {
                    true
                }
            }
            (
                Self::DepthOfField {
                    bokeh,
                    blades,
                    bokeh_rotation,
                    bokeh_roundness,
                    focus,
                    range,
                    size,
                    max_size,
                    lens,
                },
                Self::DepthOfField {
                    bokeh: d_bokeh,
                    blades: d_blades,
                    bokeh_rotation: d_rotation,
                    bokeh_roundness: d_roundness,
                    focus: d_focus,
                    range: d_range,
                    size: d_size,
                    max_size: d_max,
                    lens: d_lens,
                },
            ) => match key {
                "bokeh" => bokeh == d_bokeh,
                "blades" => blades == d_blades,
                "bokeh-rotation" => f32_eq(*bokeh_rotation, *d_rotation),
                "bokeh-roundness" => f32_eq(*bokeh_roundness, *d_roundness),
                "focus" => f32_eq(*focus, *d_focus),
                "range" => f32_eq(*range, *d_range),
                "size" => f32_eq(*size, *d_size),
                "max" => match (max_size, d_max) {
                    (None, None) => true,
                    (Some(cap), Some(d_cap)) => f32_eq(*cap, *d_cap),
                    _ => false,
                },
                "catseye" => f32_eq(lens.catseye, d_lens.catseye),
                "astigmatism" => f32_eq(lens.astigmatism, d_lens.astigmatism),
                "barndoors" => f32_eq(lens.barndoors, d_lens.barndoors),
                "axial" => f32_eq(lens.axial, d_lens.axial),
                "axial-colors" => lens.axial_colors == d_lens.axial_colors,
                "eclipsed" => lens.eclipsed == d_lens.eclipsed,
                _ => true,
            },
            (
                Self::Transform {
                    x,
                    y,
                    rotation,
                    scale,
                },
                Self::Transform {
                    x: d_x,
                    y: d_y,
                    rotation: d_rot,
                    scale: d_sc,
                },
            ) => match key {
                "x" => f32_eq(*x, *d_x),
                "y" => f32_eq(*y, *d_y),
                "rotation" => f32_eq(*rotation, *d_rot),
                "scale" => f32_eq(*scale, *d_sc),
                _ => true,
            },
            (
                Self::VectorXy { mode, x, y },
                Self::VectorXy {
                    mode: d_m,
                    x: d_x,
                    y: d_y,
                },
            ) => match key {
                "mode" => mode == d_m,
                "x" => f32_eq(*x, *d_x),
                "y" => f32_eq(*y, *d_y),
                _ => true,
            },
            (
                Self::Boolean { value },
                Self::Boolean { value: d_value },
            ) => key == "value" && value == d_value,
            (
                Self::Logic { op, a, b },
                Self::Logic {
                    op: d_op,
                    a: d_a,
                    b: d_b,
                },
            ) => match key {
                "op" => op == d_op,
                "a" => a == d_a,
                "b" => b == d_b,
                _ => true,
            },
            (
                Self::Compare {
                    data_type,
                    op,
                    vec_mode,
                    epsilon,
                    a_num,
                    b_num,
                    a_vec,
                    b_vec,
                    a_color,
                    b_color,
                    a_text,
                    b_text,
                },
                Self::Compare {
                    data_type: d_ty,
                    op: d_op,
                    vec_mode: d_vm,
                    epsilon: d_eps,
                    a_num: d_an,
                    b_num: d_bn,
                    a_vec: d_av,
                    b_vec: d_bv,
                    a_color: d_ac,
                    b_color: d_bc,
                    a_text: d_at,
                    b_text: d_bt,
                },
            ) => match key {
                "data_type" => data_type == d_ty,
                "op" => op == d_op,
                "vec_mode" => vec_mode == d_vm,
                "epsilon" => (*epsilon - *d_eps).abs() <= 1e-6,
                "a" => match data_type {
                    CompareDataType::Number => (*a_num - *d_an).abs() <= 1e-6,
                    CompareDataType::Vec2 => {
                        (a_vec[0] - d_av[0]).abs() <= 1e-6 && (a_vec[1] - d_av[1]).abs() <= 1e-6
                    }
                    CompareDataType::Color => a_color
                        .iter()
                        .zip(d_ac.iter())
                        .all(|(x, y)| (*x - *y).abs() <= 1e-6),
                    CompareDataType::Text => a_text == d_at,
                },
                "b" => match data_type {
                    CompareDataType::Number => (*b_num - *d_bn).abs() <= 1e-6,
                    CompareDataType::Vec2 => {
                        (b_vec[0] - d_bv[0]).abs() <= 1e-6 && (b_vec[1] - d_bv[1]).abs() <= 1e-6
                    }
                    CompareDataType::Color => b_color
                        .iter()
                        .zip(d_bc.iter())
                        .all(|(x, y)| (*x - *y).abs() <= 1e-6),
                    CompareDataType::Text => b_text == d_bt,
                },
                _ => true,
            },
            (
                Self::IfElse {
                    data_type,
                    condition,
                    true_value,
                    false_value,
                },
                Self::IfElse {
                    data_type: d_ty,
                    condition: d_cond,
                    ..
                },
            ) => match key {
                "data_type" => data_type == d_ty,
                "condition" => condition == d_cond,
                "true" => *true_value == GroupPortValue::default_for(*data_type),
                "false" => *false_value == GroupPortValue::default_for(*data_type),
                _ => true,
            },
            (
                Self::CreateOutline { split_by_color },
                Self::CreateOutline {
                    split_by_color: d_split,
                },
            ) => {
                if key == "split_by_color" {
                    split_by_color == d_split
                } else {
                    true
                }
            }
            (
                Self::FillStroke {
                    fill_r,
                    fill_g,
                    fill_b,
                    fill_a,
                    fill_on,
                    stroke_r,
                    stroke_g,
                    stroke_b,
                    stroke_a,
                    stroke_width,
                },
                Self::FillStroke {
                    fill_r: d_fr,
                    fill_g: d_fg,
                    fill_b: d_fb,
                    fill_a: d_fa,
                    fill_on: d_on,
                    stroke_r: d_sr,
                    stroke_g: d_sg,
                    stroke_b: d_sb,
                    stroke_a: d_sa,
                    stroke_width: d_width,
                },
            ) => match key {
                "fill" => {
                    f32_eq(*fill_r, *d_fr)
                        && f32_eq(*fill_g, *d_fg)
                        && f32_eq(*fill_b, *d_fb)
                        && f32_eq(*fill_a, *d_fa)
                }
                "fill_on" => fill_on == d_on,
                "stroke" => {
                    f32_eq(*stroke_r, *d_sr)
                        && f32_eq(*stroke_g, *d_sg)
                        && f32_eq(*stroke_b, *d_sb)
                        && f32_eq(*stroke_a, *d_sa)
                }
                "width" => f32_eq(*stroke_width, *d_width),
                _ => true,
            },
            (Self::Rasterize { scale }, Self::Rasterize { scale: d_scale }) => {
                if key == "scale" {
                    f32_eq(*scale, *d_scale)
                } else {
                    true
                }
            }
            (Self::Custom(custom), _) => custom
                .param_defs
                .iter()
                .find(|d| d.key == key)
                .is_none_or(|d| custom.params.get(&d.key).is_none_or(|v| v == &d.default)),
            (Self::Noise(noise), Self::Noise(_)) => noise.is_key_default(key),
            (Self::Light(p), Self::Light(d)) => match key {
                "exposure" => f32_eq(p.exposure, d.exposure),
                "contrast" => f32_eq(p.contrast, d.contrast),
                "highlights" => f32_eq(p.highlights, d.highlights),
                "shadows" => f32_eq(p.shadows, d.shadows),
                "whites" => f32_eq(p.whites, d.whites),
                "blacks" => f32_eq(p.blacks, d.blacks),
                "strength" => f32_eq(p.strength, d.strength),
                _ => true,
            },
            (Self::WhiteBalance(p), Self::WhiteBalance(d)) => match key {
                "temperature" => f32_eq(p.temperature, d.temperature),
                "tint" => f32_eq(p.tint, d.tint),
                "vibrance" => f32_eq(p.vibrance, d.vibrance),
                "saturation" => f32_eq(p.saturation, d.saturation),
                "strength" => f32_eq(p.strength, d.strength),
                _ => true,
            },
            (Self::Presence(p), Self::Presence(d)) => match key {
                "texture" => f32_eq(p.texture, d.texture),
                "clarity" => f32_eq(p.clarity, d.clarity),
                "dehaze" => f32_eq(p.dehaze, d.dehaze),
                "strength" => f32_eq(p.strength, d.strength),
                _ => true,
            },
            (Self::Vignette(p), Self::Vignette(d)) => match key {
                "amount" => f32_eq(p.amount, d.amount),
                "midpoint" => f32_eq(p.midpoint, d.midpoint),
                "roundness" => f32_eq(p.roundness, d.roundness),
                "feather" => f32_eq(p.feather, d.feather),
                "highlights" => f32_eq(p.highlights, d.highlights),
                "center_x" => f32_eq(p.center_x, d.center_x),
                "center_y" => f32_eq(p.center_y, d.center_y),
                "strength" => f32_eq(p.strength, d.strength),
                _ => true,
            },
            (Self::FilmGrain(p), Self::FilmGrain(d)) => match key {
                "amount" => f32_eq(p.amount, d.amount),
                "size" => f32_eq(p.size, d.size),
                "roughness" => f32_eq(p.roughness, d.roughness),
                "chromatic" => p.chromatic == d.chromatic,
                "shadow_weight" => f32_eq(p.shadow_weight, d.shadow_weight),
                "seed" => p.seed == d.seed,
                "strength" => f32_eq(p.strength, d.strength),
                _ => true,
            },
            (Self::Glow(p), Self::Glow(d)) => match key {
                "amount" => f32_eq(p.amount, d.amount),
                "threshold" => f32_eq(p.threshold, d.threshold),
                "radius" => f32_eq(p.radius, d.radius),
                "spread" => f32_eq(p.spread, d.spread),
                "halation" => f32_eq(p.halation, d.halation),
                "strength" => f32_eq(p.strength, d.strength),
                _ => true,
            },
            (Self::ToneCurve(p), Self::ToneCurve(d)) => match key {
                "master" => p.master == d.master,
                "red" => p.red == d.red,
                "green" => p.green == d.green,
                "blue" => p.blue == d.blue,
                "luma" => p.luma == d.luma,
                "strength" => f32_eq(p.strength, d.strength),
                _ => true,
            },
            (Self::ColorMixer(p), Self::ColorMixer(d)) => match key {
                "hue" => f32_eq(p.bands[p.active_band.index()].hue, 0.0),
                "saturation" => f32_eq(p.bands[p.active_band.index()].saturation, 0.0),
                "luminance" => f32_eq(p.bands[p.active_band.index()].luminance, 0.0),
                "strength" => f32_eq(p.strength, d.strength),
                _ => true,
            },
            (Self::ColorGrading(p), Self::ColorGrading(d)) => match key {
                "blending" => f32_eq(p.blending, d.blending),
                "balance" => f32_eq(p.balance, d.balance),
                "strength" => f32_eq(p.strength, d.strength),
                _ => true,
            },
            (Self::Sharpen(p), Self::Sharpen(d)) => match key {
                "amount" => f32_eq(p.amount, d.amount),
                "radius" => f32_eq(p.radius, d.radius),
                "detail" => f32_eq(p.detail, d.detail),
                "masking" => f32_eq(p.masking, d.masking),
                "strength" => f32_eq(p.strength, d.strength),
                _ => true,
            },
            (Self::Denoise(p), Self::Denoise(d)) => match key {
                "luminance_nr" => f32_eq(p.luminance, d.luminance),
                "color_nr" => f32_eq(p.color, d.color),
                "detail" => f32_eq(p.detail, d.detail),
                "strength" => f32_eq(p.strength, d.strength),
                _ => true,
            },
            (Self::Lut3d(p), Self::Lut3d(d)) => match key {
                "path" => p.path == d.path,
                "intensity" => f32_eq(p.intensity, d.intensity),
                "interpolation" => p.interpolation == d.interpolation,
                "strength" => f32_eq(p.strength, d.strength),
                _ => true,
            },
            (Self::CropStraighten(p), Self::CropStraighten(d)) => match key {
                "aspect" => p.aspect == d.aspect,
                "left" => f32_eq(p.left, d.left),
                "top" => f32_eq(p.top, d.top),
                "right" => f32_eq(p.right, d.right),
                "bottom" => f32_eq(p.bottom, d.bottom),
                "straighten" => f32_eq(p.straighten, d.straighten),
                "flip_h" => p.flip_h == d.flip_h,
                "flip_v" => p.flip_v == d.flip_v,
                _ => true,
            },
            (Self::LensCorrection(p), Self::LensCorrection(d)) => match key {
                "distortion" => f32_eq(p.distortion, d.distortion),
                "chromatic_aberration" => f32_eq(p.chromatic_aberration, d.chromatic_aberration),
                "defringe_purple" => f32_eq(p.defringe_purple, d.defringe_purple),
                "vertical" => f32_eq(p.vertical, d.vertical),
                "horizontal" => f32_eq(p.horizontal, d.horizontal),
                "auto_crop" => p.auto_crop == d.auto_crop,
                _ => true,
            },
            (Self::Offset(p), Self::Offset(d)) => match key {
                "offset_x" => f32_eq(p.offset_x, d.offset_x),
                "offset_y" => f32_eq(p.offset_y, d.offset_y),
                "wrap_mode" => p.wrap_mode == d.wrap_mode,
                _ => true,
            },
            (Self::PhotoMask(p), Self::PhotoMask(d)) => match key {
                "mode" => p.mode == d.mode,
                "feather" => f32_eq(p.feather, d.feather),
                "range_min" => f32_eq(p.range_min, d.range_min),
                "range_max" => f32_eq(p.range_max, d.range_max),
                "falloff" => f32_eq(p.falloff, d.falloff),
                "tolerance" => f32_eq(p.tolerance, d.tolerance),
                "softness" => f32_eq(p.softness, d.softness),
                "invert" => p.invert == d.invert,
                _ => true,
            },
            (Self::BlackAndWhite(p), Self::BlackAndWhite(d)) => match key {
                "red" => f32_eq(p.red, d.red),
                "orange" => f32_eq(p.orange, d.orange),
                "yellow" => f32_eq(p.yellow, d.yellow),
                "green" => f32_eq(p.green, d.green),
                "aqua" => f32_eq(p.aqua, d.aqua),
                "blue" => f32_eq(p.blue, d.blue),
                "purple" => f32_eq(p.purple, d.purple),
                "magenta" => f32_eq(p.magenta, d.magenta),
                "tint_amount" => f32_eq(p.tint_amount, d.tint_amount),
                "tint_hue" => f32_eq(p.tint_hue, d.tint_hue),
                "strength" => f32_eq(p.strength, d.strength),
                _ => true,
            },
            (Self::ColorCalibration(p), Self::ColorCalibration(d)) => match key {
                "shadow_tint" => f32_eq(p.shadow_tint, d.shadow_tint),
                "red_hue" => f32_eq(p.red_hue, d.red_hue),
                "red_sat" => f32_eq(p.red_sat, d.red_sat),
                "green_hue" => f32_eq(p.green_hue, d.green_hue),
                "green_sat" => f32_eq(p.green_sat, d.green_sat),
                "blue_hue" => f32_eq(p.blue_hue, d.blue_hue),
                "blue_sat" => f32_eq(p.blue_sat, d.blue_sat),
                "strength" => f32_eq(p.strength, d.strength),
                _ => true,
            },
            (Self::Scopes(p), Self::Scopes(d)) => key != "mode" || p.mode == d.mode,
            _ => true,
        }
    }

    pub fn reset_param(&mut self, key: &str) -> bool {
        let before = self.clone();
        let def = Self::default_for(self.kind());
        match (&mut *self, &def) {
            (Self::Value { value }, Self::Value { value: d_val }) => {
                if key == "value" {
                    *value = *d_val;
                }
            }
            (
                Self::Math { op, a, b, c, clamp },
                Self::Math {
                    op: d_op,
                    a: d_a,
                    b: d_b,
                    c: d_c,
                    clamp: d_clamp,
                },
            ) => match key {
                "op" => *op = *d_op,
                "a" => *a = *d_a,
                "b" => *b = *d_b,
                "c" => *c = *d_c,
                "clamp" => *clamp = *d_clamp,
                _ => {}
            },
            (
                Self::VectorMath {
                    op,
                    space,
                    a,
                    b,
                    c,
                    scale,
                },
                Self::VectorMath {
                    op: d_op,
                    space: d_space,
                    a: d_a,
                    b: d_b,
                    c: d_c,
                    scale: d_scale,
                },
            ) => match key {
                "op" => *op = *d_op,
                "space" => *space = *d_space,
                "vec_a" => *a = *d_a,
                "vec_b" => *b = *d_b,
                "vec_c" => *c = *d_c,
                "scale" => *scale = *d_scale,
                _ => {}
            },
            (
                Self::MapRange {
                    interpolation,
                    clamp,
                    value,
                    from_min,
                    from_max,
                    to_min,
                    to_max,
                    steps,
                },
                Self::MapRange {
                    interpolation: d_i,
                    clamp: d_c,
                    value: d_v,
                    from_min: d_fn,
                    from_max: d_fx,
                    to_min: d_tn,
                    to_max: d_tx,
                    steps: d_s,
                },
            ) => match key {
                "interpolation" => *interpolation = *d_i,
                "clamp" => *clamp = *d_c,
                "value" => *value = *d_v,
                "from_min" => *from_min = *d_fn,
                "from_max" => *from_max = *d_fx,
                "to_min" => *to_min = *d_tn,
                "to_max" => *to_max = *d_tx,
                "steps" => *steps = *d_s,
                _ => {}
            },
            (
                Self::Clamp {
                    mode,
                    value,
                    min,
                    max,
                },
                Self::Clamp {
                    mode: d_m,
                    value: d_v,
                    min: d_min,
                    max: d_max,
                },
            ) => match key {
                "mode" => *mode = *d_m,
                "value" => *value = *d_v,
                "min" => *min = *d_min,
                "max" => *max = *d_max,
                _ => {}
            },
            (Self::Invert { amount }, Self::Invert { amount: d_amt }) => {
                if key == "amount" {
                    *amount = *d_amt;
                }
            }
            (
                Self::Levels {
                    in_black,
                    in_white,
                    gamma,
                    out_black,
                    out_white,
                },
                Self::Levels {
                    in_black: d_ib,
                    in_white: d_iw,
                    gamma: d_gm,
                    out_black: d_ob,
                    out_white: d_ow,
                },
            ) => match key {
                "in_black" => *in_black = *d_ib,
                "in_white" => *in_white = *d_iw,
                "gamma" => *gamma = *d_gm,
                "out_black" => *out_black = *d_ob,
                "out_white" => *out_white = *d_ow,
                _ => {}
            },
            (Self::ImageInput { source }, Self::ImageInput { source: d_src }) => {
                if key == "source" {
                    *source = d_src.clone();
                }
            }
            (
                Self::Blank {
                    width,
                    height,
                    unit,
                    ppi,
                    background,
                    r,
                    g,
                    b,
                    gradient,
                },
                Self::Blank {
                    width: d_w,
                    height: d_h,
                    unit: d_unit,
                    ppi: d_ppi,
                    background: d_bg,
                    r: d_r,
                    g: d_g,
                    b: d_b,
                    gradient: d_gradient,
                },
            ) => match key {
                "width" => *width = unit.from_pixels(*d_w, *ppi),
                "height" => *height = unit.from_pixels(*d_h, *ppi),
                "unit" => {
                    if *unit != *d_unit {
                        *width = BlankUnit::convert(*width, *unit, *d_unit, *ppi);
                        *height = BlankUnit::convert(*height, *unit, *d_unit, *ppi);
                        *unit = *d_unit;
                    }
                }
                "ppi" => *ppi = *d_ppi,
                "background" => *background = *d_bg,
                "color" => {
                    *r = *d_r;
                    *g = *d_g;
                    *b = *d_b;
                }
                "gradient" => *gradient = d_gradient.clone(),
                _ => {}
            },
            (
                Self::Color {
                    r,
                    g,
                    b,
                    a,
                    is_gradient,
                    gradient,
                },
                Self::Color {
                    r: d_r,
                    g: d_g,
                    b: d_b,
                    a: d_a,
                    is_gradient: d_is_grad,
                    gradient: d_grad,
                },
            ) => match key {
                "color" => {
                    *r = *d_r;
                    *g = *d_g;
                    *b = *d_b;
                    *a = *d_a;
                    *is_gradient = *d_is_grad;
                }
                "gradient" => {
                    *is_gradient = *d_is_grad;
                    *gradient = d_grad.clone();
                }
                "r" => *r = *d_r,
                "g" => *g = *d_g,
                "b" => *b = *d_b,
                "a" => *a = *d_a,
                _ => {}
            },
            (Self::ColorRamp(ramp), Self::ColorRamp(d_ramp)) => match key {
                "factor" => ramp.factor = d_ramp.factor,
                "color_mode" => ramp.color_mode = d_ramp.color_mode,
                "interpolation" => ramp.interpolation = d_ramp.interpolation,
                "hue_interpolation" => ramp.hue_interpolation = d_ramp.hue_interpolation,
                "stops" => ramp.stops = d_ramp.stops.clone(),
                "ramp" => *ramp = d_ramp.clone(),
                _ => {}
            },
            (
                Self::Channels {
                    mode,
                    custom_channels,
                },
                Self::Channels { mode: d_mode, .. },
            ) => {
                if key == "mode" {
                    *mode = *d_mode;
                } else if let Some(idx) = parse_custom_channel_index(key, custom_channels.len()) {
                    custom_channels[idx] = default_custom_channel_name(idx);
                }
            }
            (
                Self::Hsl {
                    hue,
                    saturation,
                    lightness,
                },
                Self::Hsl {
                    hue: d_h,
                    saturation: d_s,
                    lightness: d_l,
                },
            ) => match key {
                "hue" => *hue = *d_h,
                "saturation" => *saturation = *d_s,
                "lightness" => *lightness = *d_l,
                _ => {}
            },
            (Self::Threshold { threshold }, Self::Threshold { threshold: d_t }) => {
                if key == "threshold" {
                    *threshold = *d_t;
                }
            }
            (Self::ImageToAscii(a), Self::ImageToAscii(d)) => match key {
                "charset" => a.charset = d.charset,
                "custom_chars" => a.custom_chars = d.custom_chars.clone(),
                "dither" => a.dither = d.dither,
                "width" => a.width = d.width,
                "height" => a.height = d.height,
                "brightness" => a.brightness = d.brightness,
                "contrast" => a.contrast = d.contrast,
                "invert" => a.invert = d.invert,
                "threshold" => a.threshold = d.threshold,
                "cell_aspect" => a.cell_aspect = d.cell_aspect,
                "resize_board" => a.resize_board = d.resize_board,
                _ => {}
            },
            (
                Self::ChromaKey {
                    key_r,
                    key_g,
                    key_b,
                    similarity,
                    smoothness,
                    spill,
                    clip_black,
                    clip_white,
                    choke,
                    feather,
                    invert_matte,
                },
                Self::ChromaKey {
                    key_r: d_kr,
                    key_g: d_kg,
                    key_b: d_kb,
                    similarity: d_sim,
                    smoothness: d_smo,
                    spill: d_sp,
                    clip_black: d_cb,
                    clip_white: d_cw,
                    choke: d_ch,
                    feather: d_fe,
                    invert_matte: d_inv,
                },
            ) => match key {
                "key_color" => {
                    *key_r = *d_kr;
                    *key_g = *d_kg;
                    *key_b = *d_kb;
                }
                "similarity" => *similarity = *d_sim,
                "smoothness" => *smoothness = *d_smo,
                "spill" => *spill = *d_sp,
                "clip_black" => *clip_black = *d_cb,
                "clip_white" => *clip_white = *d_cw,
                "choke" => *choke = *d_ch,
                "feather" => *feather = *d_fe,
                "invert_matte" => *invert_matte = *d_inv,
                _ => {}
            },
            (
                Self::Filters { filter, radius },
                Self::Filters {
                    filter: d_f,
                    radius: d_r,
                },
            ) => match key {
                "filter" => *filter = *d_f,
                "radius" => *radius = *d_r,
                _ => {}
            },
            (
                Self::ResizeImage {
                    filter,
                    fit,
                    width,
                    height,
                    scale,
                    long_edge,
                    ..
                },
                Self::ResizeImage {
                    filter: d_f,
                    fit: d_fit,
                    width: d_w,
                    height: d_h,
                    scale: d_sc,
                    long_edge: d_le,
                    ..
                },
            ) => match key {
                "filter" => *filter = *d_f,
                "fit" => *fit = *d_fit,
                "out-w" => *width = *d_w,
                "out-h" => *height = *d_h,
                "scale" => *scale = *d_sc,
                "long-edge" => *long_edge = *d_le,
                _ => {}
            },
            (Self::BlendingEffect { layers }, Self::BlendingEffect { .. }) => {
                match parse_blend_layer_param(key, layers.len()) {
                    Some((idx, BlendLayerParam::Mode)) => layers[idx].mode = BlendMode::Normal,
                    Some((idx, BlendLayerParam::Opacity)) => layers[idx].opacity = 100.0,
                    Some((idx, BlendLayerParam::Name)) => {
                        layers[idx].name = default_blend_layer_name(idx);
                    }
                    Some((idx, BlendLayerParam::Visible)) => layers[idx].visible = true,
                    None => {}
                }
            }
            (
                Self::Tile {
                    size_mode,
                    columns,
                    rows,
                    mirror_x,
                    mirror_y,
                    offset_x,
                    offset_y,
                },
                Self::Tile {
                    size_mode: d_mode,
                    columns: d_cols,
                    rows: d_rows,
                    mirror_x: d_mx,
                    mirror_y: d_my,
                    offset_x: d_ox,
                    offset_y: d_oy,
                },
            ) => match key {
                "size_mode" => *size_mode = *d_mode,
                "columns" => *columns = *d_cols,
                "rows" => *rows = *d_rows,
                "mirror_x" => *mirror_x = *d_mx,
                "mirror_y" => *mirror_y = *d_my,
                "offset_x" => *offset_x = *d_ox,
                "offset_y" => *offset_y = *d_oy,
                _ => {}
            },
            (Self::Mix { factor }, Self::Mix { factor: d_f }) => {
                if key == "factor" {
                    *factor = *d_f;
                }
            }
            (
                Self::DepthOfField {
                    bokeh,
                    blades,
                    bokeh_rotation,
                    bokeh_roundness,
                    focus,
                    range,
                    size,
                    max_size,
                    lens,
                },
                Self::DepthOfField {
                    bokeh: d_bokeh,
                    blades: d_blades,
                    bokeh_rotation: d_rotation,
                    bokeh_roundness: d_roundness,
                    focus: d_focus,
                    range: d_range,
                    size: d_size,
                    max_size: d_max,
                    lens: d_lens,
                },
            ) => match key {
                "bokeh" => *bokeh = *d_bokeh,
                "blades" => *blades = *d_blades,
                "bokeh-rotation" => *bokeh_rotation = *d_rotation,
                "bokeh-roundness" => *bokeh_roundness = *d_roundness,
                "focus" => *focus = *d_focus,
                "range" => *range = *d_range,
                "size" => *size = *d_size,
                "max" => *max_size = *d_max,
                "catseye" => lens.catseye = d_lens.catseye,
                "astigmatism" => lens.astigmatism = d_lens.astigmatism,
                "barndoors" => lens.barndoors = d_lens.barndoors,
                "axial" => lens.axial = d_lens.axial,
                "axial-colors" => lens.axial_colors = d_lens.axial_colors,
                "eclipsed" => lens.eclipsed = d_lens.eclipsed,
                _ => {}
            },
            (
                Self::Transform {
                    x,
                    y,
                    rotation,
                    scale,
                },
                Self::Transform {
                    x: d_x,
                    y: d_y,
                    rotation: d_rot,
                    scale: d_sc,
                },
            ) => match key {
                "x" => *x = *d_x,
                "y" => *y = *d_y,
                "rotation" => *rotation = *d_rot,
                "scale" => *scale = *d_sc,
                _ => {}
            },
            (
                Self::VectorXy { mode, x, y },
                Self::VectorXy {
                    mode: d_m,
                    x: d_x,
                    y: d_y,
                },
            ) => match key {
                "mode" => *mode = *d_m,
                "x" => *x = *d_x,
                "y" => *y = *d_y,
                _ => {}
            },
            (Self::Boolean { value }, Self::Boolean { value: d_value }) => {
                if key == "value" {
                    *value = *d_value;
                }
            }
            (
                Self::Logic { op, a, b },
                Self::Logic {
                    op: d_op,
                    a: d_a,
                    b: d_b,
                },
            ) => match key {
                "op" => *op = *d_op,
                "a" => *a = *d_a,
                "b" => *b = *d_b,
                _ => {}
            },
            (
                Self::Compare {
                    data_type,
                    op,
                    vec_mode,
                    epsilon,
                    a_num,
                    b_num,
                    a_vec,
                    b_vec,
                    a_color,
                    b_color,
                    a_text,
                    b_text,
                },
                Self::Compare {
                    data_type: d_ty,
                    op: d_op,
                    vec_mode: d_vm,
                    epsilon: d_eps,
                    a_num: d_an,
                    b_num: d_bn,
                    a_vec: d_av,
                    b_vec: d_bv,
                    a_color: d_ac,
                    b_color: d_bc,
                    a_text: d_at,
                    b_text: d_bt,
                },
            ) => match key {
                "data_type" => *data_type = *d_ty,
                "op" => *op = *d_op,
                "vec_mode" => *vec_mode = *d_vm,
                "epsilon" => *epsilon = *d_eps,
                "a" => match data_type {
                    CompareDataType::Number => *a_num = *d_an,
                    CompareDataType::Vec2 => *a_vec = *d_av,
                    CompareDataType::Color => *a_color = *d_ac,
                    CompareDataType::Text => *a_text = d_at.clone(),
                },
                "b" => match data_type {
                    CompareDataType::Number => *b_num = *d_bn,
                    CompareDataType::Vec2 => *b_vec = *d_bv,
                    CompareDataType::Color => *b_color = *d_bc,
                    CompareDataType::Text => *b_text = d_bt.clone(),
                },
                _ => {}
            },
            (
                Self::IfElse {
                    data_type,
                    condition,
                    true_value,
                    false_value,
                },
                Self::IfElse {
                    data_type: d_ty,
                    condition: d_cond,
                    ..
                },
            ) => match key {
                "data_type" => {
                    *data_type = *d_ty;
                    *true_value = GroupPortValue::default_for(*data_type);
                    *false_value = GroupPortValue::default_for(*data_type);
                }
                "condition" => *condition = *d_cond,
                "true" => *true_value = GroupPortValue::default_for(*data_type),
                "false" => *false_value = GroupPortValue::default_for(*data_type),
                _ => {}
            },
            (
                Self::CreateOutline { split_by_color },
                Self::CreateOutline {
                    split_by_color: d_split,
                },
            ) => {
                if key == "split_by_color" {
                    *split_by_color = *d_split;
                }
            }
            (
                Self::FillStroke {
                    fill_r,
                    fill_g,
                    fill_b,
                    fill_a,
                    fill_on,
                    stroke_r,
                    stroke_g,
                    stroke_b,
                    stroke_a,
                    stroke_width,
                },
                Self::FillStroke {
                    fill_r: d_fr,
                    fill_g: d_fg,
                    fill_b: d_fb,
                    fill_a: d_fa,
                    fill_on: d_on,
                    stroke_r: d_sr,
                    stroke_g: d_sg,
                    stroke_b: d_sb,
                    stroke_a: d_sa,
                    stroke_width: d_width,
                },
            ) => match key {
                "fill" => {
                    *fill_r = *d_fr;
                    *fill_g = *d_fg;
                    *fill_b = *d_fb;
                    *fill_a = *d_fa;
                }
                "fill_on" => *fill_on = *d_on,
                "stroke" => {
                    *stroke_r = *d_sr;
                    *stroke_g = *d_sg;
                    *stroke_b = *d_sb;
                    *stroke_a = *d_sa;
                }
                "width" => *stroke_width = *d_width,
                _ => {}
            },
            (Self::Rasterize { scale }, Self::Rasterize { scale: d_scale }) => {
                if key == "scale" {
                    *scale = *d_scale;
                }
            }
            (Self::Custom(custom), _) => {
                if let Some(default_val) = custom
                    .param_defs
                    .iter()
                    .find(|d| d.key == key)
                    .map(|d| d.default.clone())
                    && custom.params.get(key).is_some_and(|v| v != &default_val)
                {
                    if !custom.params.is_object() {
                        custom.params = serde_json::Value::Object(serde_json::Map::new());
                    }
                    if let Some(map) = custom.params.as_object_mut() {
                        map.insert(key.to_string(), default_val);
                    }
                }
            }
            (Self::Noise(noise), Self::Noise(_)) => noise.reset_key(key),
            (Self::Light(p), Self::Light(d)) => match key {
                "exposure" => p.exposure = d.exposure,
                "contrast" => p.contrast = d.contrast,
                "highlights" => p.highlights = d.highlights,
                "shadows" => p.shadows = d.shadows,
                "whites" => p.whites = d.whites,
                "blacks" => p.blacks = d.blacks,
                "strength" => p.strength = d.strength,
                _ => {}
            },
            (Self::WhiteBalance(p), Self::WhiteBalance(d)) => match key {
                "temperature" => p.temperature = d.temperature,
                "tint" => p.tint = d.tint,
                "vibrance" => p.vibrance = d.vibrance,
                "saturation" => p.saturation = d.saturation,
                "strength" => p.strength = d.strength,
                _ => {}
            },
            (Self::Presence(p), Self::Presence(d)) => match key {
                "texture" => p.texture = d.texture,
                "clarity" => p.clarity = d.clarity,
                "dehaze" => p.dehaze = d.dehaze,
                "strength" => p.strength = d.strength,
                _ => {}
            },
            (Self::Vignette(p), Self::Vignette(d)) => match key {
                "amount" => p.amount = d.amount,
                "midpoint" => p.midpoint = d.midpoint,
                "roundness" => p.roundness = d.roundness,
                "feather" => p.feather = d.feather,
                "highlights" => p.highlights = d.highlights,
                "center_x" => p.center_x = d.center_x,
                "center_y" => p.center_y = d.center_y,
                "strength" => p.strength = d.strength,
                _ => {}
            },
            (Self::FilmGrain(p), Self::FilmGrain(d)) => match key {
                "amount" => p.amount = d.amount,
                "size" => p.size = d.size,
                "roughness" => p.roughness = d.roughness,
                "chromatic" => p.chromatic = d.chromatic,
                "shadow_weight" => p.shadow_weight = d.shadow_weight,
                "seed" => p.seed = d.seed,
                "strength" => p.strength = d.strength,
                _ => {}
            },
            (Self::Glow(p), Self::Glow(d)) => match key {
                "amount" => p.amount = d.amount,
                "threshold" => p.threshold = d.threshold,
                "radius" => p.radius = d.radius,
                "spread" => p.spread = d.spread,
                "halation" => p.halation = d.halation,
                "strength" => p.strength = d.strength,
                _ => {}
            },
            (Self::ToneCurve(p), Self::ToneCurve(d)) => match key {
                "master" => p.master = d.master.clone(),
                "red" => p.red = d.red.clone(),
                "green" => p.green = d.green.clone(),
                "blue" => p.blue = d.blue.clone(),
                "luma" => p.luma = d.luma.clone(),
                "strength" => p.strength = d.strength,
                _ => {}
            },
            (Self::ColorMixer(p), Self::ColorMixer(d)) => match key {
                "hue" => p.bands[p.active_band.index()].hue = 0.0,
                "saturation" => p.bands[p.active_band.index()].saturation = 0.0,
                "luminance" => p.bands[p.active_band.index()].luminance = 0.0,
                "strength" => p.strength = d.strength,
                _ => {}
            },
            (Self::ColorGrading(p), Self::ColorGrading(d)) => match key {
                "blending" => p.blending = d.blending,
                "balance" => p.balance = d.balance,
                "strength" => p.strength = d.strength,
                _ => {}
            },
            (Self::Sharpen(p), Self::Sharpen(d)) => match key {
                "amount" => p.amount = d.amount,
                "radius" => p.radius = d.radius,
                "detail" => p.detail = d.detail,
                "masking" => p.masking = d.masking,
                "strength" => p.strength = d.strength,
                _ => {}
            },
            (Self::Denoise(p), Self::Denoise(d)) => match key {
                "luminance_nr" => p.luminance = d.luminance,
                "color_nr" => p.color = d.color,
                "detail" => p.detail = d.detail,
                "strength" => p.strength = d.strength,
                _ => {}
            },
            (Self::Lut3d(p), Self::Lut3d(d)) => match key {
                "path" => p.path = d.path.clone(),
                "intensity" => p.intensity = d.intensity,
                "interpolation" => p.interpolation = d.interpolation,
                "strength" => p.strength = d.strength,
                _ => {}
            },
            (Self::CropStraighten(p), Self::CropStraighten(d)) => match key {
                "aspect" => p.aspect = d.aspect,
                "left" => p.left = d.left,
                "top" => p.top = d.top,
                "right" => p.right = d.right,
                "bottom" => p.bottom = d.bottom,
                "straighten" => p.straighten = d.straighten,
                "flip_h" => p.flip_h = d.flip_h,
                "flip_v" => p.flip_v = d.flip_v,
                _ => {}
            },
            (Self::LensCorrection(p), Self::LensCorrection(d)) => match key {
                "distortion" => p.distortion = d.distortion,
                "chromatic_aberration" => p.chromatic_aberration = d.chromatic_aberration,
                "defringe_purple" => p.defringe_purple = d.defringe_purple,
                "vertical" => p.vertical = d.vertical,
                "horizontal" => p.horizontal = d.horizontal,
                "auto_crop" => p.auto_crop = d.auto_crop,
                _ => {}
            },
            (Self::Offset(p), Self::Offset(d)) => match key {
                "offset_x" => p.offset_x = d.offset_x,
                "offset_y" => p.offset_y = d.offset_y,
                "wrap_mode" => p.wrap_mode = d.wrap_mode,
                _ => {}
            },
            (Self::PhotoMask(p), Self::PhotoMask(d)) => match key {
                "mode" => p.mode = d.mode,
                "feather" => p.feather = d.feather,
                "range_min" => p.range_min = d.range_min,
                "range_max" => p.range_max = d.range_max,
                "falloff" => p.falloff = d.falloff,
                "tolerance" => p.tolerance = d.tolerance,
                "softness" => p.softness = d.softness,
                "invert" => p.invert = d.invert,
                _ => {}
            },
            (Self::BlackAndWhite(p), Self::BlackAndWhite(d)) => match key {
                "red" => p.red = d.red,
                "orange" => p.orange = d.orange,
                "yellow" => p.yellow = d.yellow,
                "green" => p.green = d.green,
                "aqua" => p.aqua = d.aqua,
                "blue" => p.blue = d.blue,
                "purple" => p.purple = d.purple,
                "magenta" => p.magenta = d.magenta,
                "tint_amount" => p.tint_amount = d.tint_amount,
                "tint_hue" => p.tint_hue = d.tint_hue,
                "strength" => p.strength = d.strength,
                _ => {}
            },
            (Self::ColorCalibration(p), Self::ColorCalibration(d)) => match key {
                "shadow_tint" => p.shadow_tint = d.shadow_tint,
                "red_hue" => p.red_hue = d.red_hue,
                "red_sat" => p.red_sat = d.red_sat,
                "green_hue" => p.green_hue = d.green_hue,
                "green_sat" => p.green_sat = d.green_sat,
                "blue_hue" => p.blue_hue = d.blue_hue,
                "blue_sat" => p.blue_sat = d.blue_sat,
                "strength" => p.strength = d.strength,
                _ => {}
            },
            (Self::Scopes(p), Self::Scopes(d)) => {
                if key == "mode" {
                    p.mode = d.mode;
                }
            }
            _ => {}
        }
        &before != self
    }

    pub fn reset_undriven_params(&mut self, is_driven: impl Fn(SocketKey) -> bool) -> bool {
        let before = self.clone();
        let def = Self::default_for(self.kind());
        match (&mut *self, &def) {
            (Self::Value { value }, Self::Value { value: d_val }) => {
                *value = *d_val;
            }
            (
                Self::Math { op, a, b, c, clamp },
                Self::Math {
                    op: d_op,
                    a: d_a,
                    b: d_b,
                    c: d_c,
                    clamp: d_clamp,
                },
            ) => {
                *op = *d_op;
                *clamp = *d_clamp;
                if !is_driven(SocketKey::A) {
                    *a = *d_a;
                }
                if !is_driven(SocketKey::B) {
                    *b = *d_b;
                }
                if !is_driven(SocketKey::C) {
                    *c = *d_c;
                }
            }
            (
                Self::VectorMath {
                    op,
                    space,
                    a,
                    b,
                    c,
                    scale,
                },
                Self::VectorMath {
                    op: d_op,
                    space: d_space,
                    a: d_a,
                    b: d_b,
                    c: d_c,
                    scale: d_scale,
                },
            ) => {
                *op = *d_op;
                *space = *d_space;
                if !is_driven(SocketKey::VECTOR_A) {
                    *a = *d_a;
                }
                if !is_driven(SocketKey::VECTOR_B) {
                    *b = *d_b;
                }
                if !is_driven(SocketKey::VECTOR_C) {
                    *c = *d_c;
                }
                if !is_driven(SocketKey::SCALE) {
                    *scale = *d_scale;
                }
            }
            (
                Self::MapRange {
                    interpolation,
                    clamp,
                    value,
                    from_min,
                    from_max,
                    to_min,
                    to_max,
                    steps,
                },
                Self::MapRange {
                    interpolation: d_i,
                    clamp: d_c,
                    value: d_v,
                    from_min: d_fn,
                    from_max: d_fx,
                    to_min: d_tn,
                    to_max: d_tx,
                    steps: d_s,
                },
            ) => {
                *interpolation = *d_i;
                *clamp = *d_c;
                if !is_driven(SocketKey::VALUE) {
                    *value = *d_v;
                }
                if !is_driven(SocketKey::FROM_MIN) {
                    *from_min = *d_fn;
                }
                if !is_driven(SocketKey::FROM_MAX) {
                    *from_max = *d_fx;
                }
                if !is_driven(SocketKey::TO_MIN) {
                    *to_min = *d_tn;
                }
                if !is_driven(SocketKey::TO_MAX) {
                    *to_max = *d_tx;
                }
                if !is_driven(SocketKey::STEPS) {
                    *steps = *d_s;
                }
            }
            (
                Self::Clamp {
                    mode,
                    value,
                    min,
                    max,
                },
                Self::Clamp {
                    mode: d_m,
                    value: d_v,
                    min: d_min,
                    max: d_max,
                },
            ) => {
                *mode = *d_m;
                if !is_driven(SocketKey::VALUE) {
                    *value = *d_v;
                }
                if !is_driven(SocketKey::MIN) {
                    *min = *d_min;
                }
                if !is_driven(SocketKey::MAX) {
                    *max = *d_max;
                }
            }
            (Self::Invert { amount }, Self::Invert { amount: d_amt }) => {
                if !is_driven(SocketKey::AMOUNT) {
                    *amount = *d_amt;
                }
            }
            (
                Self::Levels {
                    in_black,
                    in_white,
                    gamma,
                    out_black,
                    out_white,
                },
                Self::Levels {
                    in_black: d_ib,
                    in_white: d_iw,
                    gamma: d_gm,
                    out_black: d_ob,
                    out_white: d_ow,
                },
            ) => {
                if !is_driven(SocketKey::IN_BLACK) {
                    *in_black = *d_ib;
                }
                if !is_driven(SocketKey::IN_WHITE) {
                    *in_white = *d_iw;
                }
                if !is_driven(SocketKey::GAMMA) {
                    *gamma = *d_gm;
                }
                if !is_driven(SocketKey::OUT_BLACK) {
                    *out_black = *d_ob;
                }
                if !is_driven(SocketKey::OUT_WHITE) {
                    *out_white = *d_ow;
                }
            }
            (Self::ImageInput { source }, Self::ImageInput { source: d_src }) => {
                *source = d_src.clone();
            }
            (
                Self::Blank {
                    width,
                    height,
                    unit,
                    ppi,
                    background,
                    r,
                    g,
                    b,
                    gradient,
                },
                Self::Blank {
                    width: d_w,
                    height: d_h,
                    unit: d_unit,
                    ppi: d_ppi,
                    background: d_bg,
                    r: d_r,
                    g: d_g,
                    b: d_b,
                    gradient: d_gradient,
                },
            ) => {
                if !is_driven(SocketKey::PPI) {
                    *ppi = *d_ppi;
                }
                if !is_driven(SocketKey::UNIT) && *unit != *d_unit {
                    *unit = *d_unit;
                }
                if !is_driven(SocketKey::WIDTH) {
                    *width = unit.from_pixels(*d_w, *ppi);
                }
                if !is_driven(SocketKey::HEIGHT) {
                    *height = unit.from_pixels(*d_h, *ppi);
                }
                if !is_driven(SocketKey::BACKGROUND) {
                    *background = *d_bg;
                }
                *r = *d_r;
                *g = *d_g;
                *b = *d_b;
                *gradient = d_gradient.clone();
            }
            (
                Self::Color {
                    r,
                    g,
                    b,
                    a,
                    is_gradient,
                    gradient,
                },
                Self::Color {
                    r: d_r,
                    g: d_g,
                    b: d_b,
                    a: d_a,
                    is_gradient: d_is_grad,
                    gradient: d_grad,
                },
            ) => {
                *r = *d_r;
                *g = *d_g;
                *b = *d_b;
                *a = *d_a;
                *is_gradient = *d_is_grad;
                *gradient = d_grad.clone();
            }
            (Self::ColorRamp(ramp), Self::ColorRamp(d_ramp)) => {
                let keep_factor = is_driven(SocketKey::FACTOR).then_some(ramp.factor);
                *ramp = d_ramp.clone();
                if let Some(fac) = keep_factor {
                    ramp.factor = fac;
                }
            }
            (Self::Channels { mode, .. }, Self::Channels { mode: d_mode, .. }) => {
                *mode = *d_mode;
            }
            (
                Self::Hsl {
                    hue,
                    saturation,
                    lightness,
                },
                Self::Hsl {
                    hue: d_h,
                    saturation: d_s,
                    lightness: d_l,
                },
            ) => {
                if !is_driven(SocketKey::HUE) {
                    *hue = *d_h;
                }
                if !is_driven(SocketKey::SATURATION) {
                    *saturation = *d_s;
                }
                if !is_driven(SocketKey::LIGHTNESS) {
                    *lightness = *d_l;
                }
            }
            (Self::Threshold { threshold }, Self::Threshold { threshold: d_t }) => {
                if !is_driven(SocketKey::THRESHOLD) {
                    *threshold = *d_t;
                }
            }
            (Self::ImageToAscii(a), Self::ImageToAscii(d)) => {
                a.charset = d.charset;
                a.custom_chars = d.custom_chars.clone();
                a.dither = d.dither;
                if !is_driven(SocketKey::WIDTH) {
                    a.width = d.width;
                }
                a.height = d.height;
                if !is_driven(SocketKey::BRIGHTNESS) {
                    a.brightness = d.brightness;
                }
                if !is_driven(SocketKey::CONTRAST) {
                    a.contrast = d.contrast;
                }
                a.invert = d.invert;
                if !is_driven(SocketKey::THRESHOLD) {
                    a.threshold = d.threshold;
                }
                a.cell_aspect = d.cell_aspect;
                a.resize_board = d.resize_board;
            }
            (
                Self::ChromaKey {
                    key_r,
                    key_g,
                    key_b,
                    similarity,
                    smoothness,
                    spill,
                    clip_black,
                    clip_white,
                    choke,
                    feather,
                    invert_matte,
                },
                Self::ChromaKey {
                    key_r: d_kr,
                    key_g: d_kg,
                    key_b: d_kb,
                    similarity: d_sim,
                    smoothness: d_smo,
                    spill: d_sp,
                    clip_black: d_cb,
                    clip_white: d_cw,
                    choke: d_ch,
                    feather: d_fe,
                    invert_matte: d_inv,
                },
            ) => {
                *key_r = *d_kr;
                *key_g = *d_kg;
                *key_b = *d_kb;
                if !is_driven(SocketKey::SIMILARITY) {
                    *similarity = *d_sim;
                }
                if !is_driven(SocketKey::SMOOTHNESS) {
                    *smoothness = *d_smo;
                }
                if !is_driven(SocketKey::SPILL) {
                    *spill = *d_sp;
                }
                if !is_driven(SocketKey::CLIP_BLACK) {
                    *clip_black = *d_cb;
                }
                if !is_driven(SocketKey::CLIP_WHITE) {
                    *clip_white = *d_cw;
                }
                if !is_driven(SocketKey::CHOKE) {
                    *choke = *d_ch;
                }
                if !is_driven(SocketKey::FEATHER) {
                    *feather = *d_fe;
                }
                if !is_driven(SocketKey::INVERT_MATTE) {
                    *invert_matte = *d_inv;
                }
            }
            (
                Self::Filters { filter, radius },
                Self::Filters {
                    filter: d_f,
                    radius: d_r,
                },
            ) => {
                *filter = *d_f;
                if !is_driven(SocketKey::RADIUS) {
                    *radius = *d_r;
                }
            }
            (this @ Self::ResizeImage { .. }, Self::ResizeImage { .. }) => {
                *this = def;
            }
            (Self::BlendingEffect { layers }, Self::BlendingEffect { .. }) => {
                for (idx, layer) in layers.iter_mut().take(MAX_BLEND_LAYERS).enumerate() {
                    layer.mode = BlendMode::Normal;
                    layer.visible = true;
                    if !is_driven(SocketKey::BLEND_LAYER_OPACITIES[idx]) {
                        layer.opacity = 100.0;
                    }
                }
            }
            (
                Self::Tile {
                    size_mode,
                    columns,
                    rows,
                    mirror_x,
                    mirror_y,
                    offset_x,
                    offset_y,
                },
                Self::Tile {
                    size_mode: d_mode,
                    columns: d_cols,
                    rows: d_rows,
                    mirror_x: d_mx,
                    mirror_y: d_my,
                    offset_x: d_ox,
                    offset_y: d_oy,
                },
            ) => {
                *size_mode = *d_mode;
                if !is_driven(SocketKey::COLUMNS) {
                    *columns = *d_cols;
                }
                if !is_driven(SocketKey::ROWS) {
                    *rows = *d_rows;
                }
                *mirror_x = *d_mx;
                *mirror_y = *d_my;
                if !is_driven(SocketKey::OFFSET_X) {
                    *offset_x = *d_ox;
                }
                if !is_driven(SocketKey::OFFSET_Y) {
                    *offset_y = *d_oy;
                }
            }
            (Self::Mix { factor }, Self::Mix { factor: d_f }) => {
                if !is_driven(SocketKey::FACTOR) {
                    *factor = *d_f;
                }
            }
            (
                Self::DepthOfField {
                    bokeh,
                    blades,
                    bokeh_rotation,
                    bokeh_roundness,
                    focus,
                    range,
                    size,
                    max_size,
                    lens,
                },
                Self::DepthOfField {
                    bokeh: d_bokeh,
                    blades: d_blades,
                    bokeh_rotation: d_rotation,
                    bokeh_roundness: d_roundness,
                    focus: d_focus,
                    range: d_range,
                    size: d_size,
                    max_size: d_max,
                    lens: d_lens,
                },
            ) => {
                *bokeh = *d_bokeh;
                *blades = *d_blades;
                *bokeh_rotation = *d_rotation;
                *bokeh_roundness = *d_roundness;
                *range = *d_range;
                *max_size = *d_max;
                *lens = *d_lens;
                if !is_driven(SocketKey::FOCUS) {
                    *focus = *d_focus;
                }
                if !is_driven(SocketKey::SIZE) {
                    *size = *d_size;
                }
            }
            (
                Self::Transform {
                    x,
                    y,
                    rotation,
                    scale,
                },
                Self::Transform {
                    x: d_x,
                    y: d_y,
                    rotation: d_rot,
                    scale: d_sc,
                },
            ) => {
                if !is_driven(SocketKey::X) {
                    *x = *d_x;
                }
                if !is_driven(SocketKey::Y) {
                    *y = *d_y;
                }
                if !is_driven(SocketKey::ROTATION) {
                    *rotation = *d_rot;
                }
                if !is_driven(SocketKey::SCALE) {
                    *scale = *d_sc;
                }
            }
            (
                Self::VectorXy { mode, x, y },
                Self::VectorXy {
                    mode: d_m,
                    x: d_x,
                    y: d_y,
                },
            ) => {
                *mode = *d_m;
                if !is_driven(SocketKey::X) {
                    *x = *d_x;
                }
                if !is_driven(SocketKey::Y) {
                    *y = *d_y;
                }
            }
            (Self::Boolean { value }, Self::Boolean { value: d_value }) => {
                *value = *d_value;
            }
            (
                Self::Logic { op, a, b },
                Self::Logic {
                    op: d_op,
                    a: d_a,
                    b: d_b,
                },
            ) => {
                *op = *d_op;
                if !is_driven(SocketKey::A) {
                    *a = *d_a;
                }
                if !is_driven(SocketKey::B) {
                    *b = *d_b;
                }
            }
            (
                Self::Compare {
                    data_type,
                    op,
                    vec_mode,
                    epsilon,
                    a_num,
                    b_num,
                    a_vec,
                    b_vec,
                    a_color,
                    b_color,
                    a_text,
                    b_text,
                },
                Self::Compare {
                    data_type: d_ty,
                    op: d_op,
                    vec_mode: d_vm,
                    epsilon: d_eps,
                    a_num: d_an,
                    b_num: d_bn,
                    a_vec: d_av,
                    b_vec: d_bv,
                    a_color: d_ac,
                    b_color: d_bc,
                    a_text: d_at,
                    b_text: d_bt,
                },
            ) => {
                *data_type = *d_ty;
                *op = *d_op;
                *vec_mode = *d_vm;
                if !is_driven(SocketKey::EPSILON) {
                    *epsilon = *d_eps;
                }
                if !is_driven(SocketKey::A) {
                    *a_num = *d_an;
                    *a_vec = *d_av;
                    *a_color = *d_ac;
                    *a_text = d_at.clone();
                }
                if !is_driven(SocketKey::B) {
                    *b_num = *d_bn;
                    *b_vec = *d_bv;
                    *b_color = *d_bc;
                    *b_text = d_bt.clone();
                }
            }
            (
                Self::IfElse {
                    condition,
                    true_value,
                    false_value,
                    data_type,
                },
                Self::IfElse {
                    condition: d_cond, ..
                },
            ) => {
                if !is_driven(SocketKey::CONDITION) {
                    *condition = *d_cond;
                }
                if !is_driven(SocketKey::TRUE) {
                    *true_value = GroupPortValue::default_for(*data_type);
                }
                if !is_driven(SocketKey::FALSE) {
                    *false_value = GroupPortValue::default_for(*data_type);
                }
            }
            (
                Self::CreateOutline { split_by_color },
                Self::CreateOutline {
                    split_by_color: d_split,
                },
            ) => {
                *split_by_color = *d_split;
            }
            (
                Self::FillStroke {
                    fill_r,
                    fill_g,
                    fill_b,
                    fill_a,
                    fill_on,
                    stroke_r,
                    stroke_g,
                    stroke_b,
                    stroke_a,
                    stroke_width,
                },
                Self::FillStroke {
                    fill_r: d_fr,
                    fill_g: d_fg,
                    fill_b: d_fb,
                    fill_a: d_fa,
                    fill_on: d_on,
                    stroke_r: d_sr,
                    stroke_g: d_sg,
                    stroke_b: d_sb,
                    stroke_a: d_sa,
                    stroke_width: d_width,
                },
            ) => {
                let fill_driven = is_driven(SocketKey::FILL);
                let stroke_driven = is_driven(SocketKey::STROKE);
                if !fill_driven {
                    *fill_r = *d_fr;
                    *fill_g = *d_fg;
                    *fill_b = *d_fb;
                    *fill_a = *d_fa;
                    *fill_on = *d_on;
                }
                if !stroke_driven {
                    *stroke_r = *d_sr;
                    *stroke_g = *d_sg;
                    *stroke_b = *d_sb;
                    *stroke_a = *d_sa;
                }
                if !is_driven(SocketKey::WIDTH) {
                    *stroke_width = *d_width;
                }
            }
            (Self::Rasterize { scale }, Self::Rasterize { scale: d_scale }) => {
                *scale = *d_scale;
            }
            (Self::Custom(custom), _) => {
                let updates: Vec<(String, serde_json::Value)> = custom
                    .param_defs
                    .iter()
                    .filter(|d| !SocketKey::intern(&d.key).is_some_and(&is_driven))
                    .filter(|d| custom.params.get(&d.key).is_some_and(|v| v != &d.default))
                    .map(|d| (d.key.clone(), d.default.clone()))
                    .collect();
                if !updates.is_empty() {
                    if !custom.params.is_object() {
                        custom.params = serde_json::Value::Object(serde_json::Map::new());
                    }
                    if let Some(map) = custom.params.as_object_mut() {
                        for (k, v) in updates {
                            map.insert(k, v);
                        }
                    }
                }
            }
            (
                Self::Output
                | Self::Sum
                | Self::Reroute
                | Self::NodeGroup(_)
                | Self::GroupInput
                | Self::GroupOutput
                | Self::ImageOutput(_),
                _,
            ) => {
                return false;
            }
            (Self::Noise(noise), Self::Noise(_)) => noise.reset_undriven(&is_driven),
            (Self::Light(p), Self::Light(d)) => {
                if !is_driven(SocketKey::EXPOSURE) {
                    p.exposure = d.exposure;
                }
                if !is_driven(SocketKey::CONTRAST) {
                    p.contrast = d.contrast;
                }
                if !is_driven(SocketKey::HIGHLIGHTS) {
                    p.highlights = d.highlights;
                }
                if !is_driven(SocketKey::SHADOWS) {
                    p.shadows = d.shadows;
                }
                if !is_driven(SocketKey::WHITES) {
                    p.whites = d.whites;
                }
                if !is_driven(SocketKey::BLACKS) {
                    p.blacks = d.blacks;
                }
                if !is_driven(SocketKey::STRENGTH) {
                    p.strength = d.strength;
                }
            }
            (Self::WhiteBalance(p), Self::WhiteBalance(d)) => {
                if !is_driven(SocketKey::TEMPERATURE) {
                    p.temperature = d.temperature;
                }
                if !is_driven(SocketKey::TINT) {
                    p.tint = d.tint;
                }
                if !is_driven(SocketKey::VIBRANCE) {
                    p.vibrance = d.vibrance;
                }
                if !is_driven(SocketKey::SATURATION) {
                    p.saturation = d.saturation;
                }
                if !is_driven(SocketKey::STRENGTH) {
                    p.strength = d.strength;
                }
            }
            (Self::Presence(p), Self::Presence(d)) => {
                if !is_driven(SocketKey::TEXTURE) {
                    p.texture = d.texture;
                }
                if !is_driven(SocketKey::CLARITY) {
                    p.clarity = d.clarity;
                }
                if !is_driven(SocketKey::DEHAZE) {
                    p.dehaze = d.dehaze;
                }
                if !is_driven(SocketKey::STRENGTH) {
                    p.strength = d.strength;
                }
            }
            (Self::Vignette(p), Self::Vignette(d)) => {
                if !is_driven(SocketKey::AMOUNT) {
                    p.amount = d.amount;
                }
                if !is_driven(SocketKey::MIDPOINT) {
                    p.midpoint = d.midpoint;
                }
                if !is_driven(SocketKey::ROUNDNESS) {
                    p.roundness = d.roundness;
                }
                if !is_driven(SocketKey::FEATHER) {
                    p.feather = d.feather;
                }
                if !is_driven(SocketKey::HIGHLIGHTS) {
                    p.highlights = d.highlights;
                }
                if !is_driven(SocketKey::CENTER_X) {
                    p.center_x = d.center_x;
                }
                if !is_driven(SocketKey::CENTER_Y) {
                    p.center_y = d.center_y;
                }
                if !is_driven(SocketKey::STRENGTH) {
                    p.strength = d.strength;
                }
            }
            (Self::FilmGrain(p), Self::FilmGrain(d)) => {
                if !is_driven(SocketKey::AMOUNT) {
                    p.amount = d.amount;
                }
                if !is_driven(SocketKey::SIZE) {
                    p.size = d.size;
                }
                if !is_driven(SocketKey::ROUGHNESS) {
                    p.roughness = d.roughness;
                }
                p.chromatic = d.chromatic;
                p.shadow_weight = d.shadow_weight;
                if !is_driven(SocketKey::SEED) {
                    p.seed = d.seed;
                }
                if !is_driven(SocketKey::STRENGTH) {
                    p.strength = d.strength;
                }
            }
            (Self::Glow(p), Self::Glow(d)) => {
                if !is_driven(SocketKey::AMOUNT) {
                    p.amount = d.amount;
                }
                if !is_driven(SocketKey::THRESHOLD) {
                    p.threshold = d.threshold;
                }
                if !is_driven(SocketKey::RADIUS) {
                    p.radius = d.radius;
                }
                if !is_driven(SocketKey::SPREAD) {
                    p.spread = d.spread;
                }
                if !is_driven(SocketKey::HALATION) {
                    p.halation = d.halation;
                }
                if !is_driven(SocketKey::STRENGTH) {
                    p.strength = d.strength;
                }
            }
            (Self::ToneCurve(p), Self::ToneCurve(d)) => {
                // Preserve UI-only active_channel tab.
                p.master = d.master.clone();
                p.red = d.red.clone();
                p.green = d.green.clone();
                p.blue = d.blue.clone();
                p.luma = d.luma.clone();
                if !is_driven(SocketKey::STRENGTH) {
                    p.strength = d.strength;
                }
            }
            (Self::ColorMixer(p), Self::ColorMixer(d)) => {
                // Preserve UI-only active_band tab.
                p.bands = d.bands;
                if !is_driven(SocketKey::STRENGTH) {
                    p.strength = d.strength;
                }
            }
            (Self::ColorGrading(p), Self::ColorGrading(d)) => {
                // Preserve UI-only view_mode tab.
                p.shadows = d.shadows;
                p.midtones = d.midtones;
                p.highlights = d.highlights;
                p.global = d.global;
                if !is_driven(SocketKey::BLENDING) {
                    p.blending = d.blending;
                }
                if !is_driven(SocketKey::BALANCE) {
                    p.balance = d.balance;
                }
                if !is_driven(SocketKey::STRENGTH) {
                    p.strength = d.strength;
                }
            }
            (Self::Sharpen(p), Self::Sharpen(d)) => {
                if !is_driven(SocketKey::AMOUNT) {
                    p.amount = d.amount;
                }
                if !is_driven(SocketKey::RADIUS) {
                    p.radius = d.radius;
                }
                if !is_driven(SocketKey::DETAIL) {
                    p.detail = d.detail;
                }
                if !is_driven(SocketKey::MASKING) {
                    p.masking = d.masking;
                }
                if !is_driven(SocketKey::STRENGTH) {
                    p.strength = d.strength;
                }
            }
            (Self::Denoise(p), Self::Denoise(d)) => {
                if !is_driven(SocketKey::LUMINANCE_NR) {
                    p.luminance = d.luminance;
                }
                if !is_driven(SocketKey::COLOR_NR) {
                    p.color = d.color;
                }
                if !is_driven(SocketKey::DETAIL) {
                    p.detail = d.detail;
                }
                if !is_driven(SocketKey::STRENGTH) {
                    p.strength = d.strength;
                }
            }
            (Self::Lut3d(p), Self::Lut3d(d)) => {
                p.path = d.path.clone();
                p.interpolation = d.interpolation;
                if !is_driven(SocketKey::INTENSITY) {
                    p.intensity = d.intensity;
                }
                if !is_driven(SocketKey::STRENGTH) {
                    p.strength = d.strength;
                }
            }
            (Self::CropStraighten(p), Self::CropStraighten(d)) => {
                p.aspect = d.aspect;
                p.left = d.left;
                p.top = d.top;
                p.right = d.right;
                p.bottom = d.bottom;
                p.flip_h = d.flip_h;
                p.flip_v = d.flip_v;
                if !is_driven(SocketKey::STRAIGHTEN) {
                    p.straighten = d.straighten;
                }
            }
            (Self::LensCorrection(p), Self::LensCorrection(d)) => {
                p.defringe_purple = d.defringe_purple;
                p.auto_crop = d.auto_crop;
                if !is_driven(SocketKey::DISTORTION) {
                    p.distortion = d.distortion;
                }
                if !is_driven(SocketKey::CHROMATIC_ABERRATION) {
                    p.chromatic_aberration = d.chromatic_aberration;
                }
                if !is_driven(SocketKey::VERTICAL) {
                    p.vertical = d.vertical;
                }
                if !is_driven(SocketKey::HORIZONTAL) {
                    p.horizontal = d.horizontal;
                }
            }
            (Self::Offset(p), Self::Offset(d)) => {
                p.wrap_mode = d.wrap_mode;
                if !is_driven(SocketKey::OFFSET_X) {
                    p.offset_x = d.offset_x;
                }
                if !is_driven(SocketKey::OFFSET_Y) {
                    p.offset_y = d.offset_y;
                }
            }
            (Self::PhotoMask(p), Self::PhotoMask(d)) => {
                p.mode = d.mode;
                p.start_x = d.start_x;
                p.start_y = d.start_y;
                p.end_x = d.end_x;
                p.end_y = d.end_y;
                p.center_x = d.center_x;
                p.center_y = d.center_y;
                p.radius_x = d.radius_x;
                p.radius_y = d.radius_y;
                p.range_min = d.range_min;
                p.range_max = d.range_max;
                p.falloff = d.falloff;
                p.target_r = d.target_r;
                p.target_g = d.target_g;
                p.target_b = d.target_b;
                p.invert = d.invert;
                if !is_driven(SocketKey::FEATHER) {
                    p.feather = d.feather;
                }
                if !is_driven(SocketKey::TOLERANCE) {
                    p.tolerance = d.tolerance;
                }
                if !is_driven(SocketKey::SOFTNESS) {
                    p.softness = d.softness;
                }
            }
            (Self::BlackAndWhite(p), Self::BlackAndWhite(d)) => {
                p.red = d.red;
                p.orange = d.orange;
                p.yellow = d.yellow;
                p.green = d.green;
                p.aqua = d.aqua;
                p.blue = d.blue;
                p.purple = d.purple;
                p.magenta = d.magenta;
                p.tint_amount = d.tint_amount;
                p.tint_hue = d.tint_hue;
                if !is_driven(SocketKey::STRENGTH) {
                    p.strength = d.strength;
                }
            }
            (Self::ColorCalibration(p), Self::ColorCalibration(d)) => {
                p.shadow_tint = d.shadow_tint;
                p.red_hue = d.red_hue;
                p.red_sat = d.red_sat;
                p.green_hue = d.green_hue;
                p.green_sat = d.green_sat;
                p.blue_hue = d.blue_hue;
                p.blue_sat = d.blue_sat;
                if !is_driven(SocketKey::STRENGTH) {
                    p.strength = d.strength;
                }
            }
            (Self::Scopes(p), Self::Scopes(d)) => {
                p.mode = d.mode;
            }
            _ => {}
        }
        &before != self
    }

    pub fn has_non_default_undriven_params(&self, is_driven: impl Fn(SocketKey) -> bool) -> bool {
        let mut copy = self.clone();
        copy.reset_undriven_params(is_driven)
    }
}

fn f32_eq(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-4
}

fn parse_custom_channel_index(key: &str, len: usize) -> Option<usize> {
    key.strip_prefix("ch-name-")?
        .parse::<usize>()
        .ok()
        .filter(|&idx| idx < len)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlendLayerParam {
    Mode,
    Opacity,
    Name,
    Visible,
}

fn parse_blend_layer_param(key: &str, len: usize) -> Option<(usize, BlendLayerParam)> {
    let limit = len.min(MAX_BLEND_LAYERS);
    if key == "blend" {
        return (limit > 0).then(|| (usize::from(limit > 1), BlendLayerParam::Mode));
    }
    if let Some(sk) = SocketKey::parse(key)
        && let Some(idx) = sk.blend_layer_opacity_index()
        && idx < limit
    {
        return Some((idx, BlendLayerParam::Opacity));
    }
    let parse_idx = |prefix: &str| -> Option<usize> {
        key.strip_prefix(prefix)?
            .parse::<usize>()
            .ok()
            .filter(|&idx| idx < limit)
    };
    if let Some(idx) = parse_idx("layer-mode-") {
        return Some((idx, BlendLayerParam::Mode));
    }
    if let Some(idx) = parse_idx("layer-name-") {
        return Some((idx, BlendLayerParam::Name));
    }
    if let Some(idx) = parse_idx("layer-visible-") {
        return Some((idx, BlendLayerParam::Visible));
    }
    None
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
        if params.kind() == NodeKind::Reroute {
            return 24.0;
        }
        if collapsed {
            return 38.0;
        }
        match params.kind() {
            NodeKind::Reroute => 24.0,
            NodeKind::Value
            | NodeKind::Output
            | NodeKind::Sum
            | NodeKind::Boolean
            | NodeKind::GroupInput
            | NodeKind::GroupOutput => 76.0,
            NodeKind::Invert | NodeKind::Threshold | NodeKind::Mix | NodeKind::Rasterize => 104.0,
            NodeKind::NodeGroup => match params {
                NodeParams::NodeGroup(data) => 76.0 + (data.ports.len() as f32) * 28.0,
                _ => 104.0,
            },
            NodeKind::Channels => match params {
                NodeParams::Channels {
                    custom_channels, ..
                } => 136.0 + (custom_channels.len().min(MAX_CUSTOM_CHANNELS) as f32) * 32.0,
                _ => 136.0,
            },
            NodeKind::Transform => 184.0,
            NodeKind::BlendingEffect => match params {
                NodeParams::BlendingEffect { layers } => {
                    76.0 + (layers.len().clamp(1, MAX_BLEND_LAYERS) as f32) * 68.0
                }
                _ => 212.0,
            },
            NodeKind::ImageInput | NodeKind::Filters | NodeKind::CreateOutline => 124.0,
            NodeKind::ImageToAscii => 260.0,
            NodeKind::Prompt => match params {
                NodeParams::Prompt { attachments, .. } => {
                    136.0 + if attachments.is_empty() { 0.0 } else { 28.0 }
                }
                _ => 136.0,
            },
            NodeKind::Ai => 168.0,
            NodeKind::FillStroke => 196.0,
            NodeKind::DepthOfField => match params {
                NodeParams::DepthOfField {
                    bokeh: BokehShape::Blades,
                    ..
                } => 472.0,
                _ => 352.0,
            },
            NodeKind::Noise => match params {
                NodeParams::Noise(noise) => {
                    let mut rows = 12usize;
                    if noise.dimension == super::noise::NoiseDimension::D3 {
                        rows += 1;
                    }
                    if matches!(
                        noise.kind,
                        super::noise::NoiseKind::Worley | super::noise::NoiseKind::Grunge
                    ) {
                        rows += 3;
                    }
                    if noise.fractal != super::noise::NoiseFractal::Single {
                        rows += 3;
                    }
                    if noise.warp_strength != 0.0 {
                        rows += 1;
                    }
                    if noise.color_mode == super::noise::NoiseColorMode::ColorRamp {
                        rows += 1;
                    }
                    58.0 + (rows as f32) * 30.0 + (rows.saturating_sub(1) as f32) * 4.0
                }
                _ => 564.0,
            },
            NodeKind::Blank => match params {
                NodeParams::Blank {
                    background: BlankBackground::Custom | BlankBackground::Gradient,
                    ..
                } => 268.0,
                _ => 236.0,
            },
            NodeKind::Color => 76.0,
            NodeKind::ColorRamp => 256.0,
            NodeKind::Hsl | NodeKind::VectorXy => 156.0,
            NodeKind::Logic => match params {
                NodeParams::Logic {
                    op: LogicOp::Not, ..
                } => 148.0,
                _ => 176.0,
            },
            NodeKind::Compare => match params {
                NodeParams::Compare { data_type, op, .. } => {
                    let mut rows = 5usize; // type, op, a, b, result
                    if *data_type == CompareDataType::Vec2 {
                        rows += 1;
                    }
                    if op.uses_epsilon(*data_type) {
                        rows += 1;
                    }
                    58.0 + (rows as f32) * 30.0
                }
                _ => 208.0,
            },
            NodeKind::IfElse => match params {
                NodeParams::IfElse { data_type, .. } => match data_type {
                    SocketType::Vec2 => 260.0,
                    _ => 208.0,
                },
                _ => 208.0,
            },
            NodeKind::Text => 112.0,
            NodeKind::ToText => 220.0,
            NodeKind::ParseText => 220.0,
            NodeKind::JoinText => 176.0,
            NodeKind::TextTemplate => match params {
                NodeParams::TextTemplate { slot_count, .. } => {
                    156.0 + ((*slot_count).clamp(1, MAX_TEMPLATE_SLOTS) as f32) * 30.0
                }
                _ => 216.0,
            },
            NodeKind::ReplaceText => 260.0,
            NodeKind::TextTransform => 188.0,
            NodeKind::SliceSplitText => 240.0,
            NodeKind::TextInfo => 188.0,
            NodeKind::TextMatch => 240.0,
            NodeKind::TextToImage => 340.0,
            NodeKind::ImageToText => 210.0,
            NodeKind::Math | NodeKind::Clamp => 196.0,
            NodeKind::VectorMath => 220.0,
            NodeKind::MapRange => 268.0,
            NodeKind::ResizeImage => 188.0,
            NodeKind::Tile => 196.0,
            NodeKind::Levels => 206.0,
            NodeKind::ChromaKey => 508.0,
            NodeKind::ImageOutput => 196.0,
            NodeKind::Light => 286.0,
            NodeKind::WhiteBalance => 218.0,
            NodeKind::Presence => 186.0,
            NodeKind::Vignette => 236.0,
            NodeKind::FilmGrain => 236.0,
            NodeKind::Glow => 256.0,
            NodeKind::ToneCurve => 300.0,
            NodeKind::ColorMixer => 256.0,
            NodeKind::ColorGrading => 332.0,
            NodeKind::Sharpen => 218.0,
            NodeKind::Denoise => 186.0,
            NodeKind::Lut3d => 192.0,
            NodeKind::CropStraighten => 296.0,
            NodeKind::LensCorrection => 256.0,
            NodeKind::Offset => 168.0,
            NodeKind::PhotoMask => 226.0,
            NodeKind::BlackAndWhite => 356.0,
            NodeKind::ColorCalibration => 308.0,
            NodeKind::Scopes => 240.0,
            NodeKind::Custom => match params {
                NodeParams::Custom(custom) => {
                    let rows = custom.param_defs.len().max(custom.sockets.len());
                    (64.0 + (rows as f32) * 28.0).clamp(88.0, 640.0)
                }
                _ => 104.0,
            },
        }
    }

    /// Clamps width to `[default_width, MAX_WIDTH]` and locks width.
    /// Image Output also clamps and locks height. Other kinds ignore `height`.
    /// Does not change `content_scale` or `params`.
    pub fn set_frame_size(&mut self, width: f32, height: f32) {
        if self.kind() == NodeKind::Reroute {
            self.width = 24.0;
            self.height = 24.0;
            return;
        }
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

    /// Sanitizes params and updates layout dimensions relative to `previous`
    /// without clobbering a runtime-measured height when the row layout did not change.
    pub fn sync_after_edit(&mut self, previous: &Self) {
        self.params.sanitize();
        if !self.width_locked {
            self.width = self.kind().default_width();
        }
        if self.height_locked {
            return;
        }
        let prev_est = Self::computed_height(&previous.params, previous.collapsed);
        let next_est = Self::computed_height(&self.params, self.collapsed);
        if self.collapsed != previous.collapsed {
            self.height = (next_est * self.content_scale).clamp(24.0, Self::MAX_HEIGHT);
        } else if (next_est - prev_est).abs() > 1e-3 {
            let base = if previous.height.is_finite() && previous.height >= 24.0 {
                previous.height
            } else {
                prev_est
            };
            self.height =
                (base + (next_est - prev_est) * self.content_scale).clamp(24.0, Self::MAX_HEIGHT);
        } else if !self.height.is_finite() || self.height < 24.0 {
            self.height = if previous.height.is_finite() && previous.height >= 24.0 {
                previous.height
            } else {
                next_est
            };
        }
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
            format: OutputImageFormat::Tiff,
            auto_save_enabled: true,
            auto_save_path: Some("   ".to_string()),
            file_name: String::new(),
        };
        settings.sanitize();
        assert_eq!(settings.auto_delay_ms, OutputSettings::MAX_DELAY_MS);
        assert_eq!(
            settings.preview,
            PreviewResolution::LongEdge(PreviewResolution::MIN_LONG_EDGE)
        );
        assert_eq!(settings.format, OutputImageFormat::Tiff);
        assert_eq!(settings.auto_save_path, None);
        assert!(!settings.auto_save_enabled);
    }

    #[test]
    fn output_image_format_parsing_and_path_swapping() {
        assert_eq!(
            OutputImageFormat::parse("png"),
            Some(OutputImageFormat::Png)
        );
        assert_eq!(
            OutputImageFormat::parse(".JPG"),
            Some(OutputImageFormat::Jpeg)
        );
        assert_eq!(
            OutputImageFormat::parse("jpeg"),
            Some(OutputImageFormat::Jpeg)
        );
        assert_eq!(
            OutputImageFormat::parse("tif"),
            Some(OutputImageFormat::Tiff)
        );
        assert_eq!(
            OutputImageFormat::parse("TIFF"),
            Some(OutputImageFormat::Tiff)
        );
        assert_eq!(
            OutputImageFormat::parse("exr"),
            Some(OutputImageFormat::Exr)
        );
        assert_eq!(
            OutputImageFormat::parse("webp"),
            Some(OutputImageFormat::WebP)
        );
        assert_eq!(
            OutputImageFormat::parse("bmp"),
            Some(OutputImageFormat::Bmp)
        );
        assert_eq!(OutputImageFormat::parse("xyz"), None);

        assert_eq!(
            OutputImageFormat::from_path(std::path::Path::new("exports/render.TIFF")),
            Some(OutputImageFormat::Tiff)
        );
        assert_eq!(
            OutputImageFormat::Jpeg.apply_to_path_str("renders/hero.tif"),
            "renders/hero.jpg"
        );
        assert_eq!(
            OutputImageFormat::Jpeg.apply_to_path_str("renders\\my.v2.tiff"),
            "renders\\my.v2.jpg"
        );
        assert_eq!(
            OutputImageFormat::Tiff.apply_to_path_str("renders/my.v2"),
            "renders/my.v2.tif"
        );
        assert_eq!(OutputImageFormat::Exr.apply_to_path_str("hero"), "hero.exr");
        assert!(OutputImageFormat::Tiff.supports_custom_channels());
        assert!(OutputImageFormat::Exr.supports_custom_channels());
        assert!(!OutputImageFormat::Jpeg.supports_custom_channels());
        assert!(!OutputImageFormat::Jpeg.supports_alpha());
        assert!(OutputImageFormat::Png.is_web_previewable());
        assert!(!OutputImageFormat::Tiff.is_web_previewable());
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
            gradient: BlankGradient::default(),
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
            gradient: BlankGradient::default(),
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
            gradient: BlankGradient::default(),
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
    fn blank_gradient_samples_top_to_bottom_and_survives_sanitize() {
        assert_eq!(
            BlankBackground::parse("gradient"),
            Some(BlankBackground::Gradient)
        );
        let gradient = BlankGradient::default();
        assert_eq!(gradient.sample(0.0), [255, 255, 255, 255]);
        assert_eq!(gradient.sample(1.0), [0, 0, 0, 255]);
        assert_eq!(gradient.sample(0.5), [128, 128, 128, 255]);
        let top = gradient.pixel(0, 0, 8, 8);
        let bottom = gradient.pixel(0, 7, 8, 8);
        assert!(top[0] > bottom[0]);

        let mut fade = BlankGradient {
            angle: 720.0,
            stops: vec![BlankGradientStop::new(0.25, 10.0, 20.0, 30.0, 0.0)],
        };
        fade.sanitize();
        assert_eq!(fade.angle, 0.0);
        assert_eq!(fade.stops.len(), 2);
        assert_eq!(fade.sample(0.0)[3], 0);

        let mut page = NodeParams::Blank {
            width: 8.0,
            height: 8.0,
            unit: BlankUnit::Pixels,
            ppi: 72.0,
            background: BlankBackground::Gradient,
            r: 1.0,
            g: 2.0,
            b: 3.0,
            gradient: BlankGradient::default(),
        };
        assert_eq!(page.blank_fill(), None);
        assert!(page.blank_gradient().is_some());
        page.sanitize();
        let NodeParams::Blank {
            background,
            r,
            gradient,
            ..
        } = &page
        else {
            panic!("blank");
        };
        assert_eq!(*background, BlankBackground::Gradient);
        assert_eq!(*r, 1.0);
        assert!(gradient.approx_eq(&BlankGradient::default()));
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

    #[test]
    fn chroma_key_defaults_and_sanitize() {
        let defaults = NodeParams::default_for(NodeKind::ChromaKey);
        assert_eq!(defaults.kind(), NodeKind::ChromaKey);
        let NodeParams::ChromaKey {
            key_r,
            key_g,
            key_b,
            similarity,
            smoothness,
            spill,
            clip_black,
            clip_white,
            choke,
            feather,
            invert_matte,
        } = defaults
        else {
            panic!("chroma_key");
        };
        assert_eq!((key_r, key_g, key_b), (0.0, 177.0, 64.0));
        assert_eq!((similarity, smoothness, spill), (25.0, 12.0, 50.0));
        assert_eq!((clip_black, clip_white), (0.0, 100.0));
        assert_eq!((choke, feather), (0.0, 0.0));
        assert!(!invert_matte);

        let mut dirty = NodeParams::ChromaKey {
            key_r: f32::NAN,
            key_g: 999.0,
            key_b: -20.0,
            similarity: -5.0,
            smoothness: 200.0,
            spill: f32::INFINITY,
            clip_black: -10.0,
            clip_white: 150.0,
            choke: -99.0,
            feather: 64.0,
            invert_matte: true,
        };
        dirty.sanitize();
        let NodeParams::ChromaKey {
            key_r,
            key_g,
            key_b,
            similarity,
            smoothness,
            spill,
            clip_black,
            clip_white,
            choke,
            feather,
            invert_matte,
        } = dirty
        else {
            panic!("chroma_key");
        };
        assert_eq!((key_r, key_g, key_b), (0.0, 255.0, 0.0));
        assert_eq!((similarity, smoothness, spill), (0.0, 100.0, 50.0));
        assert_eq!((clip_black, clip_white), (0.0, 100.0));
        assert_eq!((choke, feather), (-16.0, 32.0));
        assert!(invert_matte);
    }

    #[test]
    fn sync_after_edit_preserves_measured_height_on_param_edits() {
        let mut prev = NodePayload::new(NodeKind::ChromaKey);
        prev.height = 520.0;
        let mut next = prev.clone();
        if let NodeParams::ChromaKey {
            ref mut similarity, ..
        } = next.params
        {
            *similarity = 57.7;
        }
        next.sync_after_edit(&prev);
        assert!((next.height - 520.0).abs() < 1e-4);

        let mut ch_prev = NodePayload::new(NodeKind::Channels);
        ch_prev.height = 150.0;
        ch_prev.content_scale = 1.5;
        let mut ch_next = ch_prev.clone();
        if let NodeParams::Channels {
            ref mut custom_channels,
            ..
        } = ch_next.params
        {
            custom_channels.push("Alpha 1".to_string());
        }
        ch_next.sync_after_edit(&ch_prev);
        assert!((ch_next.height - (150.0 + 32.0 * 1.5)).abs() < 1e-4);

        let mut collapsed = prev.clone();
        collapsed.collapsed = true;
        collapsed.sync_after_edit(&prev);
        assert!((collapsed.height - 38.0).abs() < 1e-4);

        let mut expanded = collapsed.clone();
        expanded.collapsed = false;
        expanded.sync_after_edit(&collapsed);
        assert!((expanded.height - 508.0).abs() < 1e-4);
    }

    #[test]
    fn node_params_reset_param_and_is_default() {
        let mut inv = NodeParams::Invert { amount: 40.0 };
        assert!(inv.has_resettable_params());
        assert!(inv.can_reset_param("amount"));
        assert!(!inv.can_reset_param("missing"));
        assert!(!inv.is_param_default("amount"));
        assert!(inv.reset_param("amount"));
        assert!(inv.is_param_default("amount"));
        assert!(!inv.reset_param("amount"));

        let mut levels = NodeParams::Levels {
            in_black: 15.0,
            in_white: 220.0,
            gamma: 1.5,
            out_black: 0.0,
            out_white: 255.0,
        };
        assert!(!levels.is_param_default("gamma"));
        assert!(levels.is_param_default("out_black"));
        assert!(levels.reset_param("gamma"));
        assert!(levels.is_param_default("gamma"));
        assert!(!levels.is_param_default("in_black"));

        let mut blank = NodeParams::Blank {
            width: 10.0,
            height: 15.0,
            unit: BlankUnit::Inches,
            ppi: 300.0,
            background: BlankBackground::Custom,
            r: 10.0,
            g: 20.0,
            b: 30.0,
            gradient: BlankGradient::default(),
        };
        assert!(!blank.is_param_default("width"));
        assert!(!blank.is_param_default("color"));
        assert!(blank.reset_param("width"));
        assert!(blank.is_param_default("width"));
        assert!(blank.reset_param("color"));
        assert!(blank.is_param_default("color"));
        assert!(blank.is_param_default("gradient"));
        if let NodeParams::Blank { gradient, .. } = &mut blank {
            gradient.angle = 90.0;
            gradient.stops[1].r = 20.0;
        }
        assert!(!blank.is_param_default("gradient"));
        assert!(blank.reset_param("gradient"));
        assert!(blank.is_param_default("gradient"));
        assert!(blank.reset_param("unit"));
        assert!(blank.is_param_default("unit"));
        if let NodeParams::Blank { width, height, .. } = blank {
            assert!((width - 1920.0).abs() < 1e-1);
            assert!((height - (15.0 * 300.0)).abs() < 1e-1);
        } else {
            panic!("blank");
        }

        let mut ck = NodeParams::ChromaKey {
            key_r: 1.0,
            key_g: 2.0,
            key_b: 3.0,
            similarity: 50.0,
            smoothness: 12.0,
            spill: 50.0,
            clip_black: 0.0,
            clip_white: 100.0,
            choke: 0.0,
            feather: 0.0,
            invert_matte: true,
        };
        assert!(!ck.is_param_default("key_color"));
        assert!(!ck.is_param_default("invert_matte"));
        assert!(ck.reset_param("key_color"));
        assert!(ck.is_param_default("key_color"));
        assert!(ck.reset_param("invert_matte"));
        assert!(ck.is_param_default("invert_matte"));

        let mut resize = NodeParams::ResizeImage {
            filter: ResizeFilter::Nearest,
            fit: ResizeFit::Scale,
            width: 800,
            height: 600,
            scale: 200.0,
            long_edge: 1024,
            lock_ratio: true,
        };
        assert!(resize.reset_param("out-w"));
        assert!(resize.is_param_default("out-w"));
        assert!(!resize.is_param_default("out-h"));

        let mut channels = NodeParams::Channels {
            mode: ChannelMode::Combine,
            custom_channels: vec!["Specular".into()],
        };
        assert!(channels.can_reset_param("mode"));
        assert!(channels.can_reset_param("ch-name-0"));
        assert!(!channels.can_reset_param("ch-name-1"));
        assert!(!channels.is_param_default("ch-name-0"));
        assert!(channels.reset_param("ch-name-0"));
        assert!(channels.is_param_default("ch-name-0"));

        let mut custom = NodeParams::Custom(CustomNodeData {
            type_id: "test.node".into(),
            plugin_id: String::new(),
            plugin_name: String::new(),
            title: "Test".into(),
            schema_version: 1,
            sockets: Vec::new(),
            param_defs: vec![CustomNodeParamDef {
                key: "gain".into(),
                label: "Gain".into(),
                kind: CustomParamKind::Float {
                    min: 0.0,
                    max: 10.0,
                    step: 0.1,
                },
                default: serde_json::json!(1.0),
            }],
            params: serde_json::json!({ "gain": 3.5 }),
        });
        assert!(custom.has_resettable_params());
        assert!(custom.can_reset_param("gain"));
        assert!(!custom.is_param_default("gain"));
        assert!(custom.reset_param("gain"));
        assert!(custom.is_param_default("gain"));
        assert!(!custom.reset_param("gain"));

        assert!(!NodeParams::Output.has_resettable_params());
        assert!(!NodeParams::Sum.has_resettable_params());
        assert!(!NodeParams::NodeGroup(NodeGroupData::default()).has_resettable_params());
        assert!(!NodeParams::ImageOutput(OutputSettings::default()).has_resettable_params());
    }

    #[test]
    fn node_params_reset_undriven_preserves_driven_fields() {
        let mut levels = NodeParams::Levels {
            in_black: 20.0,
            in_white: 200.0,
            gamma: 2.2,
            out_black: 10.0,
            out_white: 240.0,
        };
        let driven = |sk: SocketKey| sk == SocketKey::GAMMA || sk == SocketKey::IN_BLACK;
        assert!(levels.has_non_default_undriven_params(driven));
        assert!(levels.reset_undriven_params(driven));
        assert_eq!(
            levels,
            NodeParams::Levels {
                in_black: 20.0,
                in_white: 255.0,
                gamma: 2.2,
                out_black: 0.0,
                out_white: 255.0,
            }
        );
        // Only driven fields remain non-default, so nothing more to reset.
        assert!(!levels.has_non_default_undriven_params(driven));
        assert!(!levels.reset_undriven_params(driven));

        let mut custom = NodeParams::Custom(CustomNodeData {
            type_id: "test.node".into(),
            plugin_id: String::new(),
            plugin_name: String::new(),
            title: "Test".into(),
            schema_version: 1,
            sockets: Vec::new(),
            param_defs: vec![
                CustomNodeParamDef {
                    key: "gain".into(),
                    label: "Gain".into(),
                    kind: CustomParamKind::Float {
                        min: 0.0,
                        max: 10.0,
                        step: 0.1,
                    },
                    default: serde_json::json!(1.0),
                },
                CustomNodeParamDef {
                    key: "bias".into(),
                    label: "Bias".into(),
                    kind: CustomParamKind::Float {
                        min: -1.0,
                        max: 1.0,
                        step: 0.1,
                    },
                    default: serde_json::json!(0.0),
                },
            ],
            params: serde_json::json!({ "gain": 4.0, "bias": 0.5 }),
        });
        let custom_driven = |sk: SocketKey| sk.as_str() == "gain";
        assert!(custom.reset_undriven_params(custom_driven));
        if let NodeParams::Custom(data) = &custom {
            assert_eq!(data.params.get("gain"), Some(&serde_json::json!(4.0)));
            assert_eq!(data.params.get("bias"), Some(&serde_json::json!(0.0)));
        } else {
            panic!("custom");
        }
        assert!(!custom.has_non_default_undriven_params(custom_driven));
    }

    #[test]
    fn noise_default_for_uses_perlin_fbm_and_a_512_tile() {
        let NodeParams::Noise(params) = NodeParams::default_for(NodeKind::Noise) else {
            panic!("expected noise params");
        };
        assert_eq!(params, NoiseParams::default());
        assert_eq!(params.dimension, super::super::noise::NoiseDimension::D2);
        assert_eq!(params.z, 0.0);
        assert_eq!(params.kind, super::super::noise::NoiseKind::Perlin);
        assert_eq!(params.fractal, super::super::noise::NoiseFractal::Fbm);
        assert_eq!(params.seed, 0);
        assert_eq!(params.scale, 4.0);
        assert_eq!(params.offset_x, 0.0);
        assert_eq!(params.offset_y, 0.0);
        assert!(!params.tileable);
        assert_eq!(params.octaves, 4);
        assert_eq!(params.lacunarity, 2.0);
        assert_eq!(params.persistence, 0.5);
        assert_eq!(params.metric, super::super::noise::NoiseMetric::Euclidean);
        assert_eq!(
            params.worley_feature,
            super::super::noise::WorleyFeature::F1
        );
        assert_eq!(params.jitter, 1.0);
        assert_eq!(params.warp_strength, 0.0);
        assert_eq!(params.warp_scale, 2.0);
        assert_eq!(params.contrast, 1.0);
        assert_eq!(params.brightness, 0.0);
        assert!(!params.invert);
        assert_eq!(
            params.color_mode,
            super::super::noise::NoiseColorMode::Grayscale
        );
        assert_eq!(params.color_a, [0, 0, 0, 255]);
        assert_eq!(params.color_b, [255, 255, 255, 255]);
        assert_eq!(params.width, 512);
        assert_eq!(params.height, 512);
        assert_eq!(
            NodePayload::computed_height(&NodeParams::Noise(params), false),
            564.0
        );
        let tall = NoiseParams {
            dimension: super::super::noise::NoiseDimension::D3,
            kind: super::super::noise::NoiseKind::Worley,
            fractal: super::super::noise::NoiseFractal::Fbm,
            warp_strength: 0.5,
            color_mode: super::super::noise::NoiseColorMode::ColorRamp,
            ..params
        };
        assert_eq!(
            NodePayload::computed_height(&NodeParams::Noise(tall), false),
            768.0
        );
        assert_eq!(NodeKind::Noise.icon(), "grain");
        assert_eq!(NodeKind::Noise.as_str(), "noise");
        assert_eq!(NodeKind::Noise.default_title(), "Noise");
        assert_eq!(NodeKind::Noise.category(), NodeCategory::ImageProcessing);
    }

    #[test]
    fn blend_mode_groups_round_trip_and_aliases() {
        let grouped: Vec<BlendMode> = BlendMode::GROUPS
            .iter()
            .flat_map(|g| g.iter().copied())
            .collect();
        assert_eq!(grouped.as_slice(), &BlendMode::ALL);
        assert_eq!(BlendMode::ALL.len(), 31);

        let unique: std::collections::HashSet<BlendMode> = BlendMode::ALL.into_iter().collect();
        assert_eq!(unique.len(), BlendMode::ALL.len());

        for mode in BlendMode::ALL {
            assert_eq!(
                BlendMode::parse(mode.as_str()),
                Some(mode),
                "as_str {:?}",
                mode
            );
            assert_eq!(
                BlendMode::parse(mode.label()),
                Some(mode),
                "label {:?}",
                mode
            );
        }

        assert_eq!(BlendMode::parse("add"), Some(BlendMode::LinearDodge));
        assert_eq!(BlendMode::parse("plus"), Some(BlendMode::LinearDodge));
        assert_eq!(
            BlendMode::parse("Linear Dodge (Add)"),
            Some(BlendMode::LinearDodge)
        );
        assert_eq!(
            BlendMode::parse("lineardodgeadd"),
            Some(BlendMode::LinearDodge)
        );
        assert_eq!(BlendMode::parse("Color Burn"), Some(BlendMode::ColorBurn));
        assert_eq!(BlendMode::parse("colorburn"), Some(BlendMode::ColorBurn));
        assert_eq!(BlendMode::parse("XOR"), Some(BlendMode::Xor));
        assert_eq!(BlendMode::parse(""), None);
        assert_eq!(BlendMode::parse("unknown_mode"), None);

        assert!(!BlendMode::DarkerColor.is_separable());
        assert!(!BlendMode::LighterColor.is_separable());
        assert!(!BlendMode::Hue.is_separable());
        assert!(!BlendMode::Saturation.is_separable());
        assert!(!BlendMode::Color.is_separable());
        assert!(!BlendMode::Luminosity.is_separable());
        assert!(BlendMode::Normal.is_separable());
        assert!(BlendMode::HardMix.is_separable());
        assert!(BlendMode::Xor.is_separable());
    }

    #[test]
    fn tile_output_size_and_sanitize_cover_expand_keep_size_and_limit() {
        assert_eq!(
            tile_output_size(128, 128, 5, 5, TileSizeMode::Expand).unwrap(),
            (640, 640)
        );
        assert_eq!(
            tile_output_size(128, 128, 5, 5, TileSizeMode::KeepSize).unwrap(),
            (128, 128)
        );
        assert!(tile_output_size(4096, 4096, 5, 1, TileSizeMode::Expand).is_err());

        assert_eq!(tile_count_from_number(f32::NAN), 1);
        assert_eq!(tile_count_from_number(0.0), 1);
        assert_eq!(tile_count_from_number(5.4), 5);
        assert_eq!(tile_count_from_number(999.0), TILE_COUNT_MAX);

        let mut params = NodeParams::Tile {
            size_mode: TileSizeMode::Expand,
            columns: 0,
            rows: 500,
            mirror_x: true,
            mirror_y: false,
            offset_x: 3.0,
            offset_y: f32::NAN,
        };
        params.sanitize();
        assert_eq!(
            params,
            NodeParams::Tile {
                size_mode: TileSizeMode::Expand,
                columns: 1,
                rows: TILE_COUNT_MAX,
                mirror_x: true,
                mirror_y: false,
                offset_x: 1.0,
                offset_y: 0.0,
            }
        );
    }

    #[test]
    fn photo_nodes_reset_undriven_params_and_preserve_ui_tabs() {
        let mut wb = NodeParams::WhiteBalance(WhiteBalanceParams {
            temperature: 45.0,
            tint: -20.0,
            vibrance: 10.0,
            saturation: -15.0,
            strength: 80.0,
        });
        assert!(wb.has_non_default_undriven_params(|_| false));
        // Driven temperature stays untouched while other fields reset.
        assert!(wb.reset_undriven_params(|sk| sk == SocketKey::TEMPERATURE));
        assert_eq!(
            wb,
            NodeParams::WhiteBalance(WhiteBalanceParams {
                temperature: 45.0,
                ..Default::default()
            })
        );
        assert!(!wb.has_non_default_undriven_params(|sk| sk == SocketKey::TEMPERATURE));

        // Switching UI-only tab does not count as non-default and is preserved on reset.
        let mut tc = NodeParams::ToneCurve(ToneCurveParams {
            active_channel: crate::CurveChannel::Red,
            ..Default::default()
        });
        assert!(!tc.has_non_default_undriven_params(|_| false));
        if let NodeParams::ToneCurve(ref mut p) = tc {
            p.master = vec![[0.0, 0.1], [1.0, 0.9]];
        }
        assert!(tc.has_non_default_undriven_params(|_| false));
        assert!(tc.reset_undriven_params(|_| false));
        if let NodeParams::ToneCurve(ref p) = tc {
            assert_eq!(p.active_channel, crate::CurveChannel::Red);
            assert!(crate::is_identity_curve(&p.master));
        }

        // All 19 photo kinds report resettable params.
        for kind in [
            NodeKind::Light,
            NodeKind::WhiteBalance,
            NodeKind::Presence,
            NodeKind::Vignette,
            NodeKind::FilmGrain,
            NodeKind::Glow,
            NodeKind::ToneCurve,
            NodeKind::ColorMixer,
            NodeKind::ColorGrading,
            NodeKind::Sharpen,
            NodeKind::Denoise,
            NodeKind::Lut3d,
            NodeKind::CropStraighten,
            NodeKind::LensCorrection,
            NodeKind::Offset,
            NodeKind::PhotoMask,
            NodeKind::BlackAndWhite,
            NodeKind::ColorCalibration,
            NodeKind::Scopes,
        ] {
            assert!(NodeParams::default_for(kind).has_resettable_params(), "{kind:?}");
        }
    }
}
