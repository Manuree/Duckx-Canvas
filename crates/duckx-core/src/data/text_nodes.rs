//! Pure text node operations for [`NodeCategory::Text`](super::node_payload::NodeCategory::Text).
//!
//! Used by `NodeKind::Text`, `ToText`, `ParseText`, `JoinText`, `TextTemplate`,
//! `ReplaceText`, `TextTransform`, `SliceSplitText`, `TextInfo`, and `TextMatch`.

use regex::RegexBuilder;

use super::nodes::SocketType;

/// Maximum dynamic slot count on [`super::node_payload::NodeKind::TextTemplate`].
pub const MAX_TEMPLATE_SLOTS: usize = 8;
/// Default dynamic slot count on a new [`super::node_payload::NodeKind::TextTemplate`].
pub const DEFAULT_TEMPLATE_SLOTS: usize = 2;
/// Maximum decimal precision for [`super::node_payload::NodeKind::ToText`] numeric formatting.
pub const MAX_TEXT_DECIMALS: i32 = 8;
/// Maximum zero-padding width for [`super::node_payload::NodeKind::ToText`] numeric formatting.
pub const MAX_TEXT_PAD_WIDTH: u8 = 16;
/// Maximum line wrap column width for [`TextTransformOp::WrapLines`].
pub const MAX_TEXT_WRAP_WIDTH: u32 = 1000;
/// Default line wrap column width for [`TextTransformOp::WrapLines`].
pub const DEFAULT_TEXT_WRAP_WIDTH: u32 = 40;

/// Minimum font size for [`super::node_payload::NodeKind::TextToImage`].
pub const MIN_TEXT_IMAGE_SIZE: f32 = 4.0;
/// Maximum font size for [`super::node_payload::NodeKind::TextToImage`].
pub const MAX_TEXT_IMAGE_SIZE: f32 = 512.0;
/// Minimum pixel dimension for [`super::node_payload::NodeKind::TextToImage`].
pub const MIN_TEXT_IMAGE_DIM: u32 = 16;
/// Maximum pixel dimension for [`super::node_payload::NodeKind::TextToImage`].
pub const MAX_TEXT_IMAGE_DIM: u32 = 4096;
/// Maximum padding for [`super::node_payload::NodeKind::TextToImage`].
pub const MAX_TEXT_IMAGE_PADDING: u32 = 512;
/// Maximum corner radius for [`super::node_payload::NodeKind::TextToImage`].
pub const MAX_TEXT_IMAGE_RADIUS: u32 = 512;

/// Parameters for [`super::node_payload::NodeKind::TextToImage`].
#[derive(Clone, Debug, PartialEq)]
pub struct TextToImageParams {
    pub text: String,
    /// Optional font family name. Empty uses `"Google Sans"` with system fallback.
    pub font_family: String,
    pub font_size: f32,
    /// Font weight (`100..=900`, e.g. `400` Regular, `700` Bold).
    pub font_weight: u16,
    pub italic: bool,
    pub align: crate::TextAlign,
    /// Line-height multiplier (`0.8..=3.0`).
    pub line_height: f32,
    /// Straight RGBA text fill color (`0..=1`).
    pub color: [f32; 4],
    /// Straight RGBA background fill color (`0..=1`, alpha `0` = transparent).
    pub bg_color: [f32; 4],
    /// `0` = auto-fit text / 2× native ASCII grid; otherwise fixed pixel width (`16..=4096`).
    pub width: u32,
    /// `0` = auto-fit height from shaped text; otherwise fixed pixel height (`16..=4096`).
    pub height: u32,
    pub padding: u32,
    pub corner_radius: u32,
}

impl Default for TextToImageParams {
    fn default() -> Self {
        Self {
            text: "Hello Duckx".to_string(),
            font_family: String::new(),
            font_size: 48.0,
            font_weight: 400,
            italic: false,
            align: crate::TextAlign::Left,
            line_height: 1.25,
            color: [0.1, 0.1, 0.12, 1.0],
            bg_color: [0.0, 0.0, 0.0, 0.0],
            width: 0,
            height: 0,
            padding: 16,
            corner_radius: 0,
        }
    }
}

impl TextToImageParams {
    pub fn sanitize(&mut self) {
        self.font_size = if self.font_size.is_finite() {
            self.font_size.clamp(MIN_TEXT_IMAGE_SIZE, MAX_TEXT_IMAGE_SIZE)
        } else {
            48.0
        };
        self.font_weight = self.font_weight.clamp(100, 900);
        self.line_height = if self.line_height.is_finite() {
            self.line_height.clamp(0.8, 3.0)
        } else {
            1.25
        };
        for c in &mut self.color {
            *c = if c.is_finite() { c.clamp(0.0, 1.0) } else { 0.0 };
        }
        for c in &mut self.bg_color {
            *c = if c.is_finite() { c.clamp(0.0, 1.0) } else { 0.0 };
        }
        self.width = if self.width == 0 {
            0
        } else {
            self.width.clamp(MIN_TEXT_IMAGE_DIM, MAX_TEXT_IMAGE_DIM)
        };
        self.height = if self.height == 0 {
            0
        } else {
            self.height.clamp(MIN_TEXT_IMAGE_DIM, MAX_TEXT_IMAGE_DIM)
        };
        self.padding = self.padding.min(MAX_TEXT_IMAGE_PADDING);
        self.corner_radius = self.corner_radius.min(MAX_TEXT_IMAGE_RADIUS);
    }

    pub fn sanitized(&self) -> Self {
        let mut copy = self.clone();
        copy.sanitize();
        copy
    }

    pub fn hash_bits<H: std::hash::Hasher>(&self, state: &mut H) {
        use std::hash::Hash;
        self.text.hash(state);
        self.font_family.hash(state);
        self.font_size.to_bits().hash(state);
        self.font_weight.hash(state);
        self.italic.hash(state);
        let align_tag: u8 = match self.align {
            crate::TextAlign::Left => 0,
            crate::TextAlign::Center => 1,
            crate::TextAlign::Right => 2,
            crate::TextAlign::Justify => 3,
        };
        align_tag.hash(state);
        self.line_height.to_bits().hash(state);
        for c in &self.color {
            c.to_bits().hash(state);
        }
        for c in &self.bg_color {
            c.to_bits().hash(state);
        }
        self.width.hash(state);
        self.height.hash(state);
        self.padding.hash(state);
        self.corner_radius.hash(state);
    }

    /// Lightweight pixel-size estimate used before full `cosmic-text` shaping runs.
    pub fn estimated_dims(&self) -> (u32, u32) {
        let fs = if self.font_size.is_finite() {
            self.font_size.clamp(MIN_TEXT_IMAGE_SIZE, MAX_TEXT_IMAGE_SIZE)
        } else {
            48.0
        };
        let w = if self.width == 0 {
            let max_chars = self
                .text
                .split('\n')
                .map(|l| l.chars().count())
                .max()
                .unwrap_or(1)
                .max(1) as f32;
            (max_chars * fs * 0.6 + self.padding as f32 * 2.0)
                .ceil()
                .clamp(MIN_TEXT_IMAGE_DIM as f32, MAX_TEXT_IMAGE_DIM as f32) as u32
        } else {
            self.width.clamp(MIN_TEXT_IMAGE_DIM, MAX_TEXT_IMAGE_DIM)
        };
        if self.height > 0 {
            return (w, self.height.clamp(MIN_TEXT_IMAGE_DIM, MAX_TEXT_IMAGE_DIM));
        }
        let lh = if self.line_height.is_finite() {
            self.line_height.clamp(0.8, 3.0)
        } else {
            1.25
        };
        let lines = self.text.split('\n').count().max(1) as f32;
        let h = (lines * fs * lh + self.padding as f32 * 2.0).ceil() as u32;
        (w, h.clamp(MIN_TEXT_IMAGE_DIM, MAX_TEXT_IMAGE_DIM))
    }
}

/// Computes exact aspect-preserving output pixel dimensions for an ASCII grid
/// rendered through [`super::node_payload::NodeKind::TextToImage`].
pub fn ascii_grid_image_dims(
    grid_width: usize,
    grid_height: usize,
    cell_width: f32,
    cell_height: f32,
    padding: u32,
    target_width: Option<u32>,
) -> (u32, u32) {
    let lw = (grid_width.max(1) as f32) * cell_width.max(1.0) + (padding as f32) * 2.0;
    let lh = (grid_height.max(1) as f32) * cell_height.max(1.0) + (padding as f32) * 2.0;
    let mut scale = match target_width {
        Some(tw) if tw >= MIN_TEXT_IMAGE_DIM => (tw as f32) / lw.max(1.0),
        _ => 2.0,
    };
    let max_edge = (lw * scale).max(lh * scale);
    if max_edge > MAX_TEXT_IMAGE_DIM as f32 && max_edge.is_finite() {
        scale *= MAX_TEXT_IMAGE_DIM as f32 / max_edge;
    }
    let pw = (lw * scale)
        .round()
        .clamp(MIN_TEXT_IMAGE_DIM as f32, MAX_TEXT_IMAGE_DIM as f32) as u32;
    let ph = (lh * scale)
        .round()
        .clamp(MIN_TEXT_IMAGE_DIM as f32, MAX_TEXT_IMAGE_DIM as f32) as u32;
    (pw, ph)
}

/// Computes exact aspect-preserving output pixel dimensions for an [`crate::AsciiArtboard`]
/// rendered through [`super::node_payload::NodeKind::TextToImage`].
pub fn ascii_artboard_image_dims(
    ascii: &crate::AsciiArtboard,
    padding: u32,
    target_width: Option<u32>,
) -> (u32, u32) {
    ascii_grid_image_dims(
        ascii.grid_width,
        ascii.grid_height,
        ascii.cell_width,
        ascii.cell_height,
        padding,
        target_width,
    )
}

/// OCR engine selector for [`super::node_payload::NodeKind::ImageToText`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OcrNodeEngine {
    #[default]
    Auto,
    OpenThaiV2,
    PpOcrV6,
    Ocrs,
    AiVision,
}

impl OcrNodeEngine {
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::OpenThaiV2,
        Self::PpOcrV6,
        Self::Ocrs,
        Self::AiVision,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::OpenThaiV2 => "openthaiv2",
            Self::PpOcrV6 => "ppocrv6",
            Self::Ocrs => "ocrs",
            Self::AiVision => "ai_vision",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => Some(Self::Auto),
            "openthaiv2" | "openthai" | "thai" => Some(Self::OpenThaiV2),
            "ppocrv6" | "ppocr" | "pp-ocrv6" => Some(Self::PpOcrV6),
            "ocrs" => Some(Self::Ocrs),
            "ai_vision" | "ai" | "vision" => Some(Self::AiVision),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto (Settings)",
            Self::OpenThaiV2 => "OpenThai 2.2",
            Self::PpOcrV6 => "PP-OCRv6 Tiny",
            Self::Ocrs => "Legacy (ocrs)",
            Self::AiVision => "AI Vision",
        }
    }
}

/// Output formatting mode for [`super::node_payload::NodeKind::ImageToText`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OcrNodeOutputMode {
    #[default]
    Plain,
    Markdown,
}

impl OcrNodeOutputMode {
    pub const ALL: [Self; 2] = [Self::Plain, Self::Markdown];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Markdown => "markdown",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "" | "plain" | "text" => Some(Self::Plain),
            "markdown" | "md" => Some(Self::Markdown),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Plain => "Plain Text",
            Self::Markdown => "Markdown",
        }
    }
}

/// Parameters and cached output for [`super::node_payload::NodeKind::ImageToText`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ImageToTextParams {
    pub engine: OcrNodeEngine,
    pub output_mode: OcrNodeOutputMode,
    pub last_text: String,
}

const MAX_REGEX_SIZE: usize = 1 << 20;

fn build_regex(pattern: &str, case_sensitive: bool) -> Option<regex::Regex> {
    if pattern.is_empty() {
        return None;
    }
    RegexBuilder::new(pattern)
        .case_insensitive(!case_sensitive)
        .size_limit(MAX_REGEX_SIZE)
        .build()
        .ok()
}

/// Source value type formatted by [`super::node_payload::NodeKind::ToText`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ToTextDataType {
    #[default]
    Number,
    Bool,
    Vec2,
    Color,
}

impl ToTextDataType {
    pub const ALL: [ToTextDataType; 4] = [Self::Number, Self::Bool, Self::Vec2, Self::Color];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Number => "number",
            Self::Bool => "bool",
            Self::Vec2 => "vec2",
            Self::Color => "color",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "number" | "float" => Some(Self::Number),
            "bool" | "boolean" => Some(Self::Bool),
            "vec2" | "vector" => Some(Self::Vec2),
            "color" => Some(Self::Color),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Number => "Number",
            Self::Bool => "Boolean",
            Self::Vec2 => "Vector",
            Self::Color => "Color",
        }
    }

    pub const fn socket_type(self) -> SocketType {
        match self {
            Self::Number => SocketType::Number,
            Self::Bool => SocketType::Bool,
            Self::Vec2 => SocketType::Vec2,
            Self::Color => SocketType::Color,
        }
    }
}

/// Output color syntax for [`super::node_payload::NodeKind::ToText`] when `data_type == Color`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ToTextColorFormat {
    #[default]
    Hex,
    HexAlpha,
    Rgb,
    Rgba,
}

impl ToTextColorFormat {
    pub const ALL: [ToTextColorFormat; 4] = [Self::Hex, Self::HexAlpha, Self::Rgb, Self::Rgba];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hex => "hex",
            Self::HexAlpha => "hex_alpha",
            Self::Rgb => "rgb",
            Self::Rgba => "rgba",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "hex" => Some(Self::Hex),
            "hex_alpha" | "hexa" => Some(Self::HexAlpha),
            "rgb" => Some(Self::Rgb),
            "rgba" => Some(Self::Rgba),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Hex => "#RRGGBB",
            Self::HexAlpha => "#RRGGBBAA",
            Self::Rgb => "rgb(r, g, b)",
            Self::Rgba => "rgba(r, g, b, a)",
        }
    }
}

/// Target value type parsed by [`super::node_payload::NodeKind::ParseText`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ParseTextTarget {
    #[default]
    Number,
    Bool,
    Color,
}

impl ParseTextTarget {
    pub const ALL: [ParseTextTarget; 3] = [Self::Number, Self::Bool, Self::Color];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Number => "number",
            Self::Bool => "bool",
            Self::Color => "color",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "number" | "float" => Some(Self::Number),
            "bool" | "boolean" => Some(Self::Bool),
            "color" => Some(Self::Color),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Number => "Number",
            Self::Bool => "Boolean",
            Self::Color => "Color",
        }
    }

    pub const fn socket_type(self) -> SocketType {
        match self {
            Self::Number => SocketType::Number,
            Self::Bool => SocketType::Bool,
            Self::Color => SocketType::Color,
        }
    }
}

/// Operation for [`super::node_payload::NodeKind::TextTransform`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextTransformOp {
    // Case
    #[default]
    Uppercase,
    Lowercase,
    TitleCase,
    SentenceCase,
    SwapCase,
    CamelCase,
    SnakeCase,
    KebabCase,
    // Whitespace
    Trim,
    TrimStart,
    TrimEnd,
    CollapseSpaces,
    SingleLine,
    RemoveBlankLines,
    // Lines & Structure
    Reverse,
    SortLines,
    UniqueLines,
    WrapLines,
    // Clean & Export
    Slugify,
    StripMarkdown,
}

impl TextTransformOp {
    pub const ALL: [TextTransformOp; 20] = [
        Self::Uppercase,
        Self::Lowercase,
        Self::TitleCase,
        Self::SentenceCase,
        Self::SwapCase,
        Self::CamelCase,
        Self::SnakeCase,
        Self::KebabCase,
        Self::Trim,
        Self::TrimStart,
        Self::TrimEnd,
        Self::CollapseSpaces,
        Self::SingleLine,
        Self::RemoveBlankLines,
        Self::Reverse,
        Self::SortLines,
        Self::UniqueLines,
        Self::WrapLines,
        Self::Slugify,
        Self::StripMarkdown,
    ];

    pub const GROUPS: &'static [(&'static str, &'static [TextTransformOp])] = &[
        (
            "Case",
            &[
                Self::Uppercase,
                Self::Lowercase,
                Self::TitleCase,
                Self::SentenceCase,
                Self::SwapCase,
                Self::CamelCase,
                Self::SnakeCase,
                Self::KebabCase,
            ],
        ),
        (
            "Whitespace",
            &[
                Self::Trim,
                Self::TrimStart,
                Self::TrimEnd,
                Self::CollapseSpaces,
                Self::SingleLine,
                Self::RemoveBlankLines,
            ],
        ),
        (
            "Lines & Structure",
            &[
                Self::Reverse,
                Self::SortLines,
                Self::UniqueLines,
                Self::WrapLines,
            ],
        ),
        ("Clean & Export", &[Self::Slugify, Self::StripMarkdown]),
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Uppercase => "uppercase",
            Self::Lowercase => "lowercase",
            Self::TitleCase => "title_case",
            Self::SentenceCase => "sentence_case",
            Self::SwapCase => "swap_case",
            Self::CamelCase => "camel_case",
            Self::SnakeCase => "snake_case",
            Self::KebabCase => "kebab_case",
            Self::Trim => "trim",
            Self::TrimStart => "trim_start",
            Self::TrimEnd => "trim_end",
            Self::CollapseSpaces => "collapse_spaces",
            Self::SingleLine => "single_line",
            Self::RemoveBlankLines => "remove_blank_lines",
            Self::Reverse => "reverse",
            Self::SortLines => "sort_lines",
            Self::UniqueLines => "unique_lines",
            Self::WrapLines => "wrap_lines",
            Self::Slugify => "slugify",
            Self::StripMarkdown => "strip_markdown",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "uppercase" | "upper" => Some(Self::Uppercase),
            "lowercase" | "lower" => Some(Self::Lowercase),
            "title_case" | "title" => Some(Self::TitleCase),
            "sentence_case" | "sentence" => Some(Self::SentenceCase),
            "swap_case" | "swap" => Some(Self::SwapCase),
            "camel_case" | "camel" => Some(Self::CamelCase),
            "snake_case" | "snake" => Some(Self::SnakeCase),
            "kebab_case" | "kebab" => Some(Self::KebabCase),
            "trim" => Some(Self::Trim),
            "trim_start" => Some(Self::TrimStart),
            "trim_end" => Some(Self::TrimEnd),
            "collapse_spaces" => Some(Self::CollapseSpaces),
            "single_line" => Some(Self::SingleLine),
            "remove_blank_lines" => Some(Self::RemoveBlankLines),
            "reverse" => Some(Self::Reverse),
            "sort_lines" => Some(Self::SortLines),
            "unique_lines" => Some(Self::UniqueLines),
            "wrap_lines" | "wrap" => Some(Self::WrapLines),
            "slugify" | "slug" => Some(Self::Slugify),
            "strip_markdown" => Some(Self::StripMarkdown),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Uppercase => "Uppercase",
            Self::Lowercase => "Lowercase",
            Self::TitleCase => "Title Case",
            Self::SentenceCase => "Sentence Case",
            Self::SwapCase => "Swap Case",
            Self::CamelCase => "camelCase",
            Self::SnakeCase => "snake_case",
            Self::KebabCase => "kebab-case",
            Self::Trim => "Trim",
            Self::TrimStart => "Trim Start",
            Self::TrimEnd => "Trim End",
            Self::CollapseSpaces => "Collapse Spaces",
            Self::SingleLine => "Single Line",
            Self::RemoveBlankLines => "Remove Blank Lines",
            Self::Reverse => "Reverse",
            Self::SortLines => "Sort Lines",
            Self::UniqueLines => "Unique Lines",
            Self::WrapLines => "Wrap Lines",
            Self::Slugify => "Slugify",
            Self::StripMarkdown => "Strip Markdown",
        }
    }

    pub const fn uses_width(self) -> bool {
        matches!(self, Self::WrapLines)
    }
}

/// Mode for [`super::node_payload::NodeKind::SliceSplitText`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SliceSplitMode {
    #[default]
    Slice,
    SplitPick,
    Line,
    RegexExtract,
}

impl SliceSplitMode {
    pub const ALL: [SliceSplitMode; 4] = [Self::Slice, Self::SplitPick, Self::Line, Self::RegexExtract];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Slice => "slice",
            Self::SplitPick => "split_pick",
            Self::Line => "line",
            Self::RegexExtract => "regex_extract",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "slice" | "substring" => Some(Self::Slice),
            "split_pick" | "split" => Some(Self::SplitPick),
            "line" | "lines" => Some(Self::Line),
            "regex_extract" | "regex" => Some(Self::RegexExtract),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Slice => "Slice",
            Self::SplitPick => "Split & Pick",
            Self::Line => "Line",
            Self::RegexExtract => "Regex Extract",
        }
    }
}

/// Comparison/match operator for [`super::node_payload::NodeKind::TextMatch`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextMatchOp {
    #[default]
    Contains,
    StartsWith,
    EndsWith,
    Equals,
    RegexMatch,
    IsEmpty,
}

impl TextMatchOp {
    pub const ALL: [TextMatchOp; 6] = [
        Self::Contains,
        Self::StartsWith,
        Self::EndsWith,
        Self::Equals,
        Self::RegexMatch,
        Self::IsEmpty,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Contains => "contains",
            Self::StartsWith => "starts_with",
            Self::EndsWith => "ends_with",
            Self::Equals => "equals",
            Self::RegexMatch => "regex_match",
            Self::IsEmpty => "is_empty",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "contains" => Some(Self::Contains),
            "starts_with" => Some(Self::StartsWith),
            "ends_with" => Some(Self::EndsWith),
            "equals" | "equal" => Some(Self::Equals),
            "regex_match" | "regex" => Some(Self::RegexMatch),
            "is_empty" | "empty" => Some(Self::IsEmpty),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Contains => "Contains",
            Self::StartsWith => "Starts With",
            Self::EndsWith => "Ends With",
            Self::Equals => "Equals",
            Self::RegexMatch => "Regex Match",
            Self::IsEmpty => "Is Empty",
        }
    }

    pub const fn uses_pattern(self) -> bool {
        !matches!(self, Self::IsEmpty)
    }
}

// ---------------------------------------------------------------------------
// Formatting / parsing
// ---------------------------------------------------------------------------

pub fn eval_to_text_number(val: f32, decimals: i32, pad_width: u8) -> String {
    if !val.is_finite() {
        return "0".to_string();
    }
    let raw = if decimals < 0 {
        if (val - val.round()).abs() < 1e-4 {
            format!("{}", val.round() as i64)
        } else {
            let s = format!("{val:.3}");
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        }
    } else {
        let prec = decimals.clamp(0, MAX_TEXT_DECIMALS) as usize;
        let s = format!("{val:.prec$}");
        // Avoid "-0" / "-0.00".
        if val == 0.0 && s.starts_with('-') {
            s[1..].to_string()
        } else {
            s
        }
    };
    let target_pad = pad_width.min(MAX_TEXT_PAD_WIDTH) as usize;
    if target_pad == 0 {
        return raw;
    }
    let (neg, rest) = match raw.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, raw.as_str()),
    };
    let (int_part, frac_part) = match rest.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (rest, None),
    };
    let pad_count = target_pad.saturating_sub(int_part.len());
    if pad_count == 0 {
        return raw;
    }
    let mut out = String::with_capacity(raw.len() + pad_count);
    if neg {
        out.push('-');
    }
    for _ in 0..pad_count {
        out.push('0');
    }
    out.push_str(int_part);
    if let Some(f) = frac_part {
        out.push('.');
        out.push_str(f);
    }
    out
}

pub fn eval_to_text_bool(val: bool) -> String {
    if val { "true" } else { "false" }.to_string()
}

pub fn eval_to_text_vec2(x: f32, y: f32, decimals: i32) -> String {
    format!(
        "{}, {}",
        eval_to_text_number(x, decimals, 0),
        eval_to_text_number(y, decimals, 0)
    )
}

pub fn eval_to_text_color(rgba: [f32; 4], fmt: ToTextColorFormat) -> String {
    let to_u8 = |c: f32| (if c.is_finite() { c } else { 0.0 }.clamp(0.0, 1.0) * 255.0).round() as u8;
    let r = to_u8(rgba[0]);
    let g = to_u8(rgba[1]);
    let b = to_u8(rgba[2]);
    let a = to_u8(rgba[3]);
    let a_f = if rgba[3].is_finite() {
        rgba[3].clamp(0.0, 1.0)
    } else {
        1.0
    };
    match fmt {
        ToTextColorFormat::Hex => format!("#{r:02X}{g:02X}{b:02X}"),
        ToTextColorFormat::HexAlpha => format!("#{r:02X}{g:02X}{b:02X}{a:02X}"),
        ToTextColorFormat::Rgb => format!("rgb({r}, {g}, {b})"),
        ToTextColorFormat::Rgba => {
            let a_str = format!("{a_f:.2}");
            let a_trimmed = a_str.trim_end_matches('0').trim_end_matches('.');
            format!("rgba({r}, {g}, {b}, {a_trimmed})")
        }
    }
}

pub fn eval_parse_number(text: &str, fallback: f32) -> (f32, bool) {
    let trimmed = text.trim();
    match trimmed.parse::<f32>() {
        Ok(v) if v.is_finite() => (v, true),
        _ => (if fallback.is_finite() { fallback } else { 0.0 }, false),
    }
}

pub fn eval_parse_bool(text: &str, fallback: bool) -> (bool, bool) {
    match text.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => (true, true),
        "false" | "0" | "no" | "off" => (false, true),
        _ => (fallback, false),
    }
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn hex_byte(hi: u8, lo: u8) -> Option<u8> {
    Some((hex_nibble(hi)? << 4) | hex_nibble(lo)?)
}

pub fn eval_parse_color(text: &str, fallback: [f32; 4]) -> ([f32; 4], bool) {
    let s = text.trim();
    if let Some(hex) = s.strip_prefix('#') {
        let bytes = hex.as_bytes();
        let parsed = match bytes.len() {
            3 => hex_nibble(bytes[0])
                .zip(hex_nibble(bytes[1]))
                .zip(hex_nibble(bytes[2]))
                .map(|((r, g), b)| {
                    [
                        (r * 17) as f32 / 255.0,
                        (g * 17) as f32 / 255.0,
                        (b * 17) as f32 / 255.0,
                        1.0,
                    ]
                }),
            4 => hex_nibble(bytes[0])
                .zip(hex_nibble(bytes[1]))
                .zip(hex_nibble(bytes[2]))
                .zip(hex_nibble(bytes[3]))
                .map(|(((r, g), b), a)| {
                    [
                        (r * 17) as f32 / 255.0,
                        (g * 17) as f32 / 255.0,
                        (b * 17) as f32 / 255.0,
                        (a * 17) as f32 / 255.0,
                    ]
                }),
            6 => hex_byte(bytes[0], bytes[1])
                .zip(hex_byte(bytes[2], bytes[3]))
                .zip(hex_byte(bytes[4], bytes[5]))
                .map(|((r, g), b)| {
                    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0]
                }),
            8 => hex_byte(bytes[0], bytes[1])
                .zip(hex_byte(bytes[2], bytes[3]))
                .zip(hex_byte(bytes[4], bytes[5]))
                .zip(hex_byte(bytes[6], bytes[7]))
                .map(|(((r, g), b), a)| {
                    [
                        r as f32 / 255.0,
                        g as f32 / 255.0,
                        b as f32 / 255.0,
                        a as f32 / 255.0,
                    ]
                }),
            _ => None,
        };
        if let Some(rgba) = parsed {
            return (rgba, true);
        }
        return (fallback, false);
    }

    let lower = s.to_ascii_lowercase();
    if let Some(inner) = lower.strip_prefix("rgb(").and_then(|r| r.strip_suffix(')')) {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.len() == 3
            && let (Ok(r), Ok(g), Ok(b)) = (
                parts[0].parse::<f32>(),
                parts[1].parse::<f32>(),
                parts[2].parse::<f32>(),
            )
            && r.is_finite()
            && g.is_finite()
            && b.is_finite()
        {
            return (
                [
                    (r / 255.0).clamp(0.0, 1.0),
                    (g / 255.0).clamp(0.0, 1.0),
                    (b / 255.0).clamp(0.0, 1.0),
                    1.0,
                ],
                true,
            );
        }
        return (fallback, false);
    }

    if let Some(inner) = lower.strip_prefix("rgba(").and_then(|r| r.strip_suffix(')')) {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.len() == 4
            && let (Ok(r), Ok(g), Ok(b), Ok(a)) = (
                parts[0].parse::<f32>(),
                parts[1].parse::<f32>(),
                parts[2].parse::<f32>(),
                parts[3].parse::<f32>(),
            )
            && r.is_finite()
            && g.is_finite()
            && b.is_finite()
            && a.is_finite()
        {
            let alpha = if a > 1.0 && a <= 255.0 { a / 255.0 } else { a };
            return (
                [
                    (r / 255.0).clamp(0.0, 1.0),
                    (g / 255.0).clamp(0.0, 1.0),
                    (b / 255.0).clamp(0.0, 1.0),
                    alpha.clamp(0.0, 1.0),
                ],
                true,
            );
        }
        return (fallback, false);
    }

    (fallback, false)
}

// ---------------------------------------------------------------------------
// Compose & edit
// ---------------------------------------------------------------------------

pub fn eval_join_text(parts: &[String], delimiter: &str, skip_empty: bool) -> String {
    let mut out = String::new();
    let mut first = true;
    for part in parts {
        if skip_empty && part.is_empty() {
            continue;
        }
        if !first {
            out.push_str(delimiter);
        }
        out.push_str(part);
        first = false;
    }
    out
}

/// Single-pass template expansion supporting `{a}`..`{h}` (case-insensitive) and `{0}`..`{7}`,
/// plus `{{` -> `{` and `}}` -> `}` escapes. Unknown placeholders remain literal.
pub fn eval_template(template: &str, slots: &[String]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' => {
                if chars.peek() == Some(&'{') {
                    chars.next();
                    out.push('{');
                    continue;
                }
                let mut key = String::new();
                let mut closed = false;
                while let Some(&next) = chars.peek() {
                    if next == '}' {
                        chars.next();
                        closed = true;
                        break;
                    }
                    if next == '{' {
                        break;
                    }
                    key.push(next);
                    chars.next();
                }
                if closed && let Some(idx) = parse_template_slot_name(&key) {
                    if let Some(val) = slots.get(idx) {
                        out.push_str(val);
                    }
                } else {
                    out.push('{');
                    out.push_str(&key);
                    if closed {
                        out.push('}');
                    }
                }
            }
            '}' => {
                if chars.peek() == Some(&'}') {
                    chars.next();
                }
                out.push('}');
            }
            other => out.push(other),
        }
    }
    out
}

fn parse_template_slot_name(name: &str) -> Option<usize> {
    if name.len() != 1 {
        return None;
    }
    let b = name.as_bytes()[0];
    match b {
        b'a'..=b'h' => Some((b - b'a') as usize),
        b'A'..=b'H' => Some((b - b'A') as usize),
        b'0'..=b'7' => Some((b - b'0') as usize),
        _ => None,
    }
}

pub fn eval_replace_text(
    text: &str,
    find: &str,
    replace: &str,
    use_regex: bool,
    case_sensitive: bool,
    replace_all: bool,
) -> (String, usize) {
    if find.is_empty() {
        return (text.to_string(), 0);
    }
    if use_regex {
        let Some(re) = build_regex(find, case_sensitive) else {
            return (text.to_string(), 0);
        };
        if replace_all {
            let count = re.find_iter(text).count();
            if count == 0 {
                return (text.to_string(), 0);
            }
            (re.replace_all(text, replace).into_owned(), count)
        } else if re.is_match(text) {
            (re.replace(text, replace).into_owned(), 1)
        } else {
            (text.to_string(), 0)
        }
    } else if case_sensitive {
        if replace_all {
            let count = text.matches(find).count();
            if count == 0 {
                return (text.to_string(), 0);
            }
            (text.replace(find, replace), count)
        } else if text.contains(find) {
            (text.replacen(find, replace, 1), 1)
        } else {
            (text.to_string(), 0)
        }
    } else {
        let escaped = regex::escape(find);
        let Some(re) = build_regex(&escaped, false) else {
            return (text.to_string(), 0);
        };
        if replace_all {
            let count = re.find_iter(text).count();
            if count == 0 {
                return (text.to_string(), 0);
            }
            (re.replace_all(text, regex::NoExpand(replace)).into_owned(), count)
        } else if re.is_match(text) {
            (re.replace(text, regex::NoExpand(replace)).into_owned(), 1)
        } else {
            (text.to_string(), 0)
        }
    }
}

fn split_words_identifier(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = text.chars().collect();
    for i in 0..chars.len() {
        let c = chars[i];
        if c.is_whitespace() || c == '_' || c == '-' || c == '/' || c == '.' {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            continue;
        }
        let is_boundary = if c.is_uppercase() && !current.is_empty() {
            let prev = chars[i - 1];
            let next_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
            prev.is_lowercase() || prev.is_ascii_digit() || (prev.is_uppercase() && next_lower)
        } else {
            false
        };
        if is_boundary {
            words.push(std::mem::take(&mut current));
        }
        current.push(c);
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

fn capitalize_word(w: &str) -> String {
    let mut chars = w.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out = String::with_capacity(w.len());
    for uc in first.to_uppercase() {
        out.push(uc);
    }
    for lc in chars.as_str().to_lowercase().chars() {
        out.push(lc);
    }
    out
}

fn wrap_single_line(line: &str, max_width: usize) -> Vec<String> {
    if line.is_empty() {
        return vec![String::new()];
    }
    let mut out = Vec::new();
    let mut current = String::new();
    let mut current_len = 0usize;
    for word in line.split_whitespace() {
        let word_len = word.chars().count();
        if current.is_empty() {
            if word_len <= max_width {
                current.push_str(word);
                current_len = word_len;
            } else {
                let mut chunk = String::new();
                let mut chunk_len = 0usize;
                for ch in word.chars() {
                    if chunk_len >= max_width {
                        out.push(std::mem::take(&mut chunk));
                        chunk_len = 0;
                    }
                    chunk.push(ch);
                    chunk_len += 1;
                }
                current = chunk;
                current_len = chunk_len;
            }
        } else if current_len + 1 + word_len <= max_width {
            current.push(' ');
            current.push_str(word);
            current_len += 1 + word_len;
        } else {
            out.push(std::mem::take(&mut current));
            if word_len <= max_width {
                current.push_str(word);
                current_len = word_len;
            } else {
                let mut chunk = String::new();
                let mut chunk_len = 0usize;
                for ch in word.chars() {
                    if chunk_len >= max_width {
                        out.push(std::mem::take(&mut chunk));
                        chunk_len = 0;
                    }
                    chunk.push(ch);
                    chunk_len += 1;
                }
                current = chunk;
                current_len = chunk_len;
            }
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

fn strip_markdown_basic(text: &str) -> String {
    let mut lines = Vec::new();
    for raw_line in text.split('\n') {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim_start();
        // Strip leading heading hashes (`# `, `## `, ...).
        let after_heading = if let Some(pos) = trimmed.find(' ') {
            if pos > 0 && pos <= 6 && trimmed[..pos].bytes().all(|b| b == b'#') {
                &trimmed[pos + 1..]
            } else {
                line
            }
        } else {
            line
        };
        // Strip leading blockquote marker (`> `).
        let after_quote = after_heading
            .trim_start()
            .strip_prefix("> ")
            .unwrap_or(after_heading);
        // Strip markdown links `[label](url)` -> `label`.
        let mut s = after_quote.to_string();
        if let Some(re) = build_regex(r"\[([^\]]+)\]\([^)]*\)", true) {
            s = re.replace_all(&s, "$1").into_owned();
        }
        // Strip inline bold/italic/code markers.
        s = s.replace("**", "").replace("__", "").replace('`', "");
        if let Some(re) = build_regex(r"(\*|_)([^*_]+)(\*|_)", true) {
            s = re.replace_all(&s, "$2").into_owned();
        }
        lines.push(s);
    }
    lines.join("\n")
}

fn is_word_mark(c: char) -> bool {
    matches!(
        c,
        '\u{0E31}' | '\u{0E34}'..='\u{0E3A}' | '\u{0E47}'..='\u{0E4E}'
            | '\u{0300}'..='\u{036F}'
    )
}

pub fn eval_text_transform(op: TextTransformOp, text: &str, width: u32) -> String {
    match op {
        TextTransformOp::Uppercase => text.to_uppercase(),
        TextTransformOp::Lowercase => text.to_lowercase(),
        TextTransformOp::TitleCase => {
            let mut out = String::with_capacity(text.len());
            let mut at_word_start = true;
            for c in text.chars() {
                if c.is_alphanumeric() || is_word_mark(c) {
                    if at_word_start && c.is_alphanumeric() {
                        for uc in c.to_uppercase() {
                            out.push(uc);
                        }
                        at_word_start = false;
                    } else {
                        for lc in c.to_lowercase() {
                            out.push(lc);
                        }
                    }
                } else {
                    out.push(c);
                    at_word_start = true;
                }
            }
            out
        }
        TextTransformOp::SentenceCase => {
            let mut out = String::with_capacity(text.len());
            let mut cap_next = true;
            for c in text.chars() {
                if cap_next && c.is_alphabetic() {
                    for uc in c.to_uppercase() {
                        out.push(uc);
                    }
                    cap_next = false;
                } else {
                    for lc in c.to_lowercase() {
                        out.push(lc);
                    }
                    if matches!(c, '.' | '!' | '?' | '\n') {
                        cap_next = true;
                    }
                }
            }
            out
        }
        TextTransformOp::SwapCase => {
            let mut out = String::with_capacity(text.len());
            for c in text.chars() {
                if c.is_uppercase() {
                    for lc in c.to_lowercase() {
                        out.push(lc);
                    }
                } else if c.is_lowercase() {
                    for uc in c.to_uppercase() {
                        out.push(uc);
                    }
                } else {
                    out.push(c);
                }
            }
            out
        }
        TextTransformOp::CamelCase => {
            let words = split_words_identifier(text);
            let mut out = String::new();
            for (i, w) in words.iter().enumerate() {
                if i == 0 {
                    out.push_str(&w.to_lowercase());
                } else {
                    out.push_str(&capitalize_word(w));
                }
            }
            out
        }
        TextTransformOp::SnakeCase => split_words_identifier(text)
            .into_iter()
            .map(|w| w.to_lowercase())
            .collect::<Vec<_>>()
            .join("_"),
        TextTransformOp::KebabCase => split_words_identifier(text)
            .into_iter()
            .map(|w| w.to_lowercase())
            .collect::<Vec<_>>()
            .join("-"),
        TextTransformOp::Trim => text.trim().to_string(),
        TextTransformOp::TrimStart => text.trim_start().to_string(),
        TextTransformOp::TrimEnd => text.trim_end().to_string(),
        TextTransformOp::CollapseSpaces => text
            .split('\n')
            .map(|line| {
                line.trim_end_matches('\r')
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect::<Vec<_>>()
            .join("\n"),
        TextTransformOp::SingleLine => text.split_whitespace().collect::<Vec<_>>().join(" "),
        TextTransformOp::RemoveBlankLines => text
            .split('\n')
            .map(|line| line.trim_end_matches('\r'))
            .filter(|line| !line.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        TextTransformOp::Reverse => text.chars().rev().collect(),
        TextTransformOp::SortLines => {
            let mut lines: Vec<&str> = text.split('\n').map(|l| l.trim_end_matches('\r')).collect();
            lines.sort_unstable();
            lines.join("\n")
        }
        TextTransformOp::UniqueLines => {
            let mut seen = std::collections::HashSet::new();
            let mut out = Vec::new();
            for line in text.split('\n').map(|l| l.trim_end_matches('\r')) {
                if seen.insert(line) {
                    out.push(line);
                }
            }
            out.join("\n")
        }
        TextTransformOp::WrapLines => {
            let max_w = width.clamp(1, MAX_TEXT_WRAP_WIDTH) as usize;
            let mut out = Vec::new();
            for line in text.split('\n').map(|l| l.trim_end_matches('\r')) {
                out.extend(wrap_single_line(line, max_w));
            }
            out.join("\n")
        }
        TextTransformOp::Slugify => {
            let mut out = String::with_capacity(text.len());
            let mut pending_dash = false;
            for c in text.chars() {
                if c.is_alphanumeric() || is_word_mark(c) {
                    if pending_dash && !out.is_empty() {
                        out.push('-');
                    }
                    pending_dash = false;
                    for lc in c.to_lowercase() {
                        out.push(lc);
                    }
                } else {
                    pending_dash = true;
                }
            }
            out
        }
        TextTransformOp::StripMarkdown => strip_markdown_basic(text),
    }
}

fn pick_by_index(len: usize, index: i32) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let resolved = if index < 0 {
        len as i64 + index as i64
    } else {
        index as i64
    };
    if resolved >= 0 && (resolved as usize) < len {
        Some(resolved as usize)
    } else {
        None
    }
}

pub fn eval_slice_split(
    mode: SliceSplitMode,
    text: &str,
    start: i32,
    length: i32,
    delimiter: &str,
    index: i32,
    pattern: &str,
) -> (String, usize, bool) {
    match mode {
        SliceSplitMode::Slice => {
            let chars: Vec<char> = text.chars().collect();
            let total = chars.len();
            if total == 0 {
                return (String::new(), 0, false);
            }
            let s = if start < 0 {
                (total as i64 + start as i64).max(0) as usize
            } else {
                (start as usize).min(total)
            };
            let end = if length < 0 {
                total
            } else {
                s.saturating_add(length as usize).min(total)
            };
            if s >= end {
                return (String::new(), 0, false);
            }
            let slice: String = chars[s..end].iter().collect();
            let count = end - s;
            (slice, count, true)
        }
        SliceSplitMode::SplitPick => {
            let parts: Vec<String> = if delimiter.is_empty() {
                text.chars().map(|c| c.to_string()).collect()
            } else {
                text.split(delimiter).map(str::to_string).collect()
            };
            let count = parts.len();
            match pick_by_index(count, index) {
                Some(idx) => (parts[idx].clone(), count, true),
                None => (String::new(), count, false),
            }
        }
        SliceSplitMode::Line => {
            if text.is_empty() {
                return (String::new(), 0, false);
            }
            let lines: Vec<&str> = text.split('\n').map(|l| l.trim_end_matches('\r')).collect();
            let count = lines.len();
            match pick_by_index(count, index) {
                Some(idx) => (lines[idx].to_string(), count, true),
                None => (String::new(), count, false),
            }
        }
        SliceSplitMode::RegexExtract => {
            let Some(re) = build_regex(pattern, true) else {
                return (String::new(), 0, false);
            };
            let total_matches = re.find_iter(text).count();
            if total_matches == 0 {
                return (String::new(), 0, false);
            }
            let group = index.max(0) as usize;
            let Some(caps) = re.captures(text) else {
                return (String::new(), total_matches, false);
            };
            match caps.get(group) {
                Some(m) => (m.as_str().to_string(), total_matches, true),
                None => (String::new(), total_matches, false),
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Inspect & match
// ---------------------------------------------------------------------------

pub fn eval_text_info(text: &str) -> (usize, usize, usize, bool) {
    let chars = text.chars().count();
    let words = text.split_whitespace().count();
    let lines = if text.is_empty() {
        0
    } else {
        text.split('\n').count()
    };
    let empty = text.is_empty();
    (chars, words, lines, empty)
}

pub fn eval_text_match(
    op: TextMatchOp,
    text: &str,
    pattern: &str,
    case_sensitive: bool,
) -> (bool, i32, usize) {
    match op {
        TextMatchOp::IsEmpty => {
            let empty = text.trim().is_empty();
            (empty, if empty { 0 } else { -1 }, usize::from(empty))
        }
        TextMatchOp::RegexMatch => {
            let Some(re) = build_regex(pattern, case_sensitive) else {
                return (false, -1, 0);
            };
            let mut count = 0usize;
            let mut first_char_idx = -1i32;
            for m in re.find_iter(text) {
                if count == 0 {
                    first_char_idx = text[..m.start()].chars().count() as i32;
                }
                count += 1;
            }
            (count > 0, first_char_idx, count)
        }
        TextMatchOp::Contains => {
            if pattern.is_empty() {
                return (false, -1, 0);
            }
            if case_sensitive {
                if let Some(byte_idx) = text.find(pattern) {
                    let char_idx = text[..byte_idx].chars().count() as i32;
                    let count = text.matches(pattern).count();
                    (true, char_idx, count)
                } else {
                    (false, -1, 0)
                }
            } else {
                let escaped = regex::escape(pattern);
                eval_text_match(TextMatchOp::RegexMatch, text, &escaped, false)
            }
        }
        TextMatchOp::StartsWith => {
            if pattern.is_empty() {
                return (false, -1, 0);
            }
            let matched = if case_sensitive {
                text.starts_with(pattern)
            } else {
                text.to_lowercase().starts_with(&pattern.to_lowercase())
            };
            (matched, if matched { 0 } else { -1 }, usize::from(matched))
        }
        TextMatchOp::EndsWith => {
            if pattern.is_empty() {
                return (false, -1, 0);
            }
            if case_sensitive {
                if text.ends_with(pattern) {
                    let idx = text.chars().count().saturating_sub(pattern.chars().count()) as i32;
                    (true, idx, 1)
                } else {
                    (false, -1, 0)
                }
            } else {
                let t_low = text.to_lowercase();
                let p_low = pattern.to_lowercase();
                if t_low.ends_with(&p_low) {
                    let idx = t_low.chars().count().saturating_sub(p_low.chars().count()) as i32;
                    (true, idx, 1)
                } else {
                    (false, -1, 0)
                }
            }
        }
        TextMatchOp::Equals => {
            let matched = if case_sensitive {
                text == pattern
            } else {
                text.to_lowercase() == pattern.to_lowercase()
            };
            (matched, if matched { 0 } else { -1 }, usize::from(matched))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_text_number_and_color_formatting() {
        assert_eq!(eval_to_text_number(42.0, -1, 0), "42");
        assert_eq!(eval_to_text_number(std::f32::consts::PI, 2, 0), "3.14");
        assert_eq!(eval_to_text_number(7.0, 0, 3), "007");
        assert_eq!(eval_to_text_number(-5.0, 0, 3), "-005");
        assert_eq!(eval_to_text_number(f32::NAN, 2, 0), "0");
        assert_eq!(eval_to_text_number(-0.0, 2, 0), "0.00");
        assert_eq!(eval_to_text_vec2(10.0, 20.5, -1), "10, 20.5");
        assert_eq!(
            eval_to_text_color([1.0, 0.5, 0.0, 1.0], ToTextColorFormat::Hex),
            "#FF8000"
        );
        assert_eq!(
            eval_to_text_color([1.0, 0.0, 0.0, 0.5], ToTextColorFormat::HexAlpha),
            "#FF000080"
        );
        assert_eq!(
            eval_to_text_color([0.0, 1.0, 0.0, 1.0], ToTextColorFormat::Rgb),
            "rgb(0, 255, 0)"
        );
        assert_eq!(
            eval_to_text_color([0.0, 0.0, 1.0, 0.5], ToTextColorFormat::Rgba),
            "rgba(0, 0, 255, 0.5)"
        );
    }

    #[test]
    fn parse_text_number_bool_and_color() {
        assert_eq!(eval_parse_number(" 3.5 ", 0.0), (3.5, true));
        assert_eq!(eval_parse_number("nope", 9.0), (9.0, false));
        assert_eq!(eval_parse_bool("Yes", false), (true, true));
        assert_eq!(eval_parse_bool("OFF", true), (false, true));
        assert_eq!(eval_parse_bool("maybe", true), (true, false));

        let (c, ok) = eval_parse_color("#0f8", [0.0; 4]);
        assert!(ok);
        assert_eq!(c, [0.0, 1.0, 136.0 / 255.0, 1.0]);
        let (c2, ok2) = eval_parse_color("rgba(255, 128, 0, 0.5)", [0.0; 4]);
        assert!(ok2);
        assert!((c2[0] - 1.0).abs() < 1e-4 && (c2[3] - 0.5).abs() < 1e-4);
        assert!(!eval_parse_color("not-a-color", [0.0; 4]).1);
    }

    #[test]
    fn join_template_and_replace() {
        let parts = vec!["red".into(), "".into(), "fox".into()];
        assert_eq!(eval_join_text(&parts, "-", true), "red-fox");
        assert_eq!(eval_join_text(&parts, "-", false), "red--fox");

        // Single-pass template + escapes + unknown placeholder literal.
        let slots = vec!["{b}".into(), "1024".into()];
        assert_eq!(eval_template("A {a} x {1} {{ok}} {unknown}", &slots), "A {b} x 1024 {ok} {unknown}");

        // Replace plain & regex & malformed regex.
        assert_eq!(
            eval_replace_text("foo Foo FOO", "foo", "bar", false, false, true),
            ("bar bar bar".to_string(), 3)
        );
        assert_eq!(
            eval_replace_text("foo Foo", "foo", "bar", false, true, false),
            ("bar Foo".to_string(), 1)
        );
        assert_eq!(
            eval_replace_text("id=42 id=99", r"id=(\d+)", "#$1", true, true, true),
            ("#42 #99".to_string(), 2)
        );
        assert_eq!(
            eval_replace_text("abc", "[", "x", true, true, true),
            ("abc".to_string(), 0)
        );
    }

    #[test]
    fn transform_unicode_and_cases() {
        assert_eq!(eval_text_transform(TextTransformOp::Uppercase, "hello", 40), "HELLO");
        assert_eq!(eval_text_transform(TextTransformOp::CamelCase, "hello world-foo_bar", 40), "helloWorldFooBar");
        assert_eq!(eval_text_transform(TextTransformOp::SnakeCase, "helloWorldFoo", 40), "hello_world_foo");
        assert_eq!(eval_text_transform(TextTransformOp::KebabCase, "Hello World!", 40), "hello-world!");
        assert_eq!(eval_text_transform(TextTransformOp::Slugify, "My Photo 01 (Final)!", 40), "my-photo-01-final");
        assert_eq!(eval_text_transform(TextTransformOp::Slugify, "ภาพถ่าย 2026!", 40), "ภาพถ่าย-2026");
        assert_eq!(eval_text_transform(TextTransformOp::Reverse, "สวัสดี", 40), "ีดสัวส");
        assert_eq!(eval_text_transform(TextTransformOp::WrapLines, "one two three four", 9), "one two\nthree\nfour");
        assert_eq!(
            eval_text_transform(TextTransformOp::StripMarkdown, "## **Hi** [Duckx](https://x)", 40),
            "Hi Duckx"
        );
    }

    #[test]
    fn slice_split_info_and_match() {
        assert_eq!(
            eval_slice_split(SliceSplitMode::Slice, "สวัสดีครับ", 0, 6, "", 0, ""),
            ("สวัสดี".to_string(), 6, true)
        );
        assert_eq!(
            eval_slice_split(SliceSplitMode::Slice, "abcdef", -2, -1, "", 0, ""),
            ("ef".to_string(), 2, true)
        );
        assert_eq!(
            eval_slice_split(SliceSplitMode::SplitPick, "a,b,c", 0, -1, ",", -1, ""),
            ("c".to_string(), 3, true)
        );
        assert_eq!(
            eval_slice_split(SliceSplitMode::Line, "one\r\ntwo\nthree", 0, -1, "", 1, ""),
            ("two".to_string(), 3, true)
        );
        assert_eq!(
            eval_slice_split(SliceSplitMode::RegexExtract, "v1.2 and v3.4", 0, -1, "", 1, r"v(\d+\.\d+)"),
            ("1.2".to_string(), 2, true)
        );
        assert_eq!(eval_text_info("hi there\nsecond"), (15, 3, 2, false));
        assert_eq!(eval_text_info(""), (0, 0, 0, true));
        assert_eq!(eval_text_match(TextMatchOp::Contains, "สวัสดี Duckx", "duckx", false), (true, 7, 1));
        assert_eq!(eval_text_match(TextMatchOp::IsEmpty, "  \n ", "", true), (true, 0, 1));
        assert_eq!(eval_text_match(TextMatchOp::RegexMatch, "a1 b2", r"\d+", true), (true, 1, 2));
        assert_eq!(eval_text_match(TextMatchOp::RegexMatch, "abc", "(", true), (false, -1, 0));
    }
}
