//! Style systems: Recent Style, Style Presets, Copy/Paste Style, and Same-Style selection.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::data::{
    ComicGrid, Document, Draw, Flow, GradientSpread, Line, Paint, Payload, Rgba, Text, TextAlign,
    VectorPath,
};
use crate::{ObjectId, StrokeAlign};

fn default_dash_value() -> f32 {
    6.0
}

fn default_true() -> bool {
    true
}

/// Last-used style for closed/open vector shapes (rectangle, ellipse, polygon, path).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecentShapesStyle {
    pub fill: Paint,
    pub stroke: Paint,
    pub border_width: f32,
    #[serde(default)]
    pub stroke_align: StrokeAlign,
    #[serde(default)]
    pub border_dashed: bool,
    #[serde(default = "default_dash_value")]
    pub border_dash_length: f32,
    #[serde(default = "default_dash_value")]
    pub border_dash_gap: f32,
    pub radius: f32,
    pub polygon_sides: u32,
}

impl Default for RecentShapesStyle {
    fn default() -> Self {
        Self {
            fill: Paint::Solid(Rgba::new(0.969, 0.6, 0.369, 0.24)),
            stroke: Paint::Solid(Rgba::new(0.251, 0.263, 0.298, 1.0)),
            border_width: 2.0,
            stroke_align: StrokeAlign::Center,
            border_dashed: false,
            border_dash_length: 6.0,
            border_dash_gap: 6.0,
            radius: 0.0,
            polygon_sides: 6,
        }
    }
}

/// Last-used style for freehand draw and plain line (no arrowheads).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecentDrawLineStyle {
    pub stroke: Rgba,
    pub stroke_width: f32,
    #[serde(default)]
    pub stroke_dashed: bool,
    #[serde(default = "default_dash_value")]
    pub stroke_dash_length: f32,
    #[serde(default = "default_dash_value")]
    pub stroke_dash_gap: f32,
}

impl Default for RecentDrawLineStyle {
    fn default() -> Self {
        Self {
            stroke: Rgba::new(0.251, 0.263, 0.298, 1.0),
            stroke_width: 2.0,
            stroke_dashed: false,
            stroke_dash_length: 6.0,
            stroke_dash_gap: 6.0,
        }
    }
}

/// Last-used style for lines with arrowheads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecentArrowStyle {
    pub stroke: Rgba,
    pub stroke_width: f32,
    pub arrow_start: bool,
    pub arrow_end: bool,
    pub arrow_size_ratio: f32,
    #[serde(default)]
    pub stroke_dashed: bool,
    #[serde(default = "default_dash_value")]
    pub stroke_dash_length: f32,
    #[serde(default = "default_dash_value")]
    pub stroke_dash_gap: f32,
}

impl Default for RecentArrowStyle {
    fn default() -> Self {
        Self {
            stroke: Rgba::new(0.251, 0.263, 0.298, 1.0),
            stroke_width: 2.0,
            arrow_start: false,
            arrow_end: true,
            arrow_size_ratio: 6.0,
            stroke_dashed: false,
            stroke_dash_length: 6.0,
            stroke_dash_gap: 6.0,
        }
    }
}

/// Last-used style for Text objects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecentTextStyle {
    pub color: Rgba,
    pub fill: Rgba,
    pub stroke: Rgba,
    pub stroke_width: f32,
    #[serde(default)]
    pub border_dashed: bool,
    #[serde(default = "default_dash_value")]
    pub border_dash_length: f32,
    #[serde(default = "default_dash_value")]
    pub border_dash_gap: f32,
    pub radius: f32,
    pub padding: f32,
    pub font_size: f32,
    pub line_height: f32,
    #[serde(default)]
    pub letter_spacing: f32,
    #[serde(default = "default_true")]
    pub kerning: bool,
    pub font_family: Option<String>,
    pub font_weight: f32,
    pub italic: bool,
    pub strikethrough: bool,
    #[serde(default)]
    pub align: TextAlign,
}

impl Default for RecentTextStyle {
    fn default() -> Self {
        Self {
            color: Rgba::new(0.114, 0.153, 0.2, 1.0),
            fill: Rgba::TRANSPARENT,
            stroke: Rgba::TRANSPARENT,
            stroke_width: 0.0,
            border_dashed: false,
            border_dash_length: 6.0,
            border_dash_gap: 6.0,
            radius: 0.0,
            padding: 2.0,
            font_size: Text::DEFAULT_FONT_SIZE,
            line_height: Text::DEFAULT_LINE_HEIGHT,
            letter_spacing: 0.0,
            kerning: true,
            font_family: None,
            font_weight: 500.0,
            italic: false,
            strikethrough: false,
            align: TextAlign::Left,
        }
    }
}

/// Last-used style for Comic Grid objects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecentComicGridStyle {
    pub fill: Rgba,
    pub stroke: Rgba,
    pub border_width: f32,
    pub radius: f32,
    pub gap: f32,
}

impl Default for RecentComicGridStyle {
    fn default() -> Self {
        Self {
            fill: ComicGrid::DEFAULT_FILL,
            stroke: ComicGrid::DEFAULT_STROKE,
            border_width: ComicGrid::DEFAULT_BORDER_WIDTH,
            radius: ComicGrid::DEFAULT_CORNER_RADIUS,
            gap: ComicGrid::DEFAULT_GAP,
        }
    }
}

/// Last-used style for Flow connectors.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecentFlowStyle {
    pub stroke: Rgba,
    pub stroke_width: f32,
    pub arrow_start: bool,
    pub arrow_end: bool,
    pub arrow_size_ratio: f32,
    #[serde(default)]
    pub stroke_dashed: bool,
    #[serde(default = "default_dash_value")]
    pub stroke_dash_length: f32,
    #[serde(default = "default_dash_value")]
    pub stroke_dash_gap: f32,
}

impl Default for RecentFlowStyle {
    fn default() -> Self {
        Self {
            stroke: Flow::DEFAULT_STROKE,
            stroke_width: Flow::DEFAULT_STROKE_WIDTH,
            arrow_start: false,
            arrow_end: true,
            arrow_size_ratio: Flow::DEFAULT_ARROW_SIZE_RATIO,
            stroke_dashed: false,
            stroke_dash_length: 6.0,
            stroke_dash_gap: 6.0,
        }
    }
}

/// Last-used object styles per tool family, persisted across sessions.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RecentStyles {
    #[serde(default)]
    pub shapes: RecentShapesStyle,
    #[serde(default)]
    pub draw_line: RecentDrawLineStyle,
    #[serde(default)]
    pub arrow: RecentArrowStyle,
    #[serde(default)]
    pub text: RecentTextStyle,
    #[serde(default)]
    pub comic_grid: RecentComicGridStyle,
    #[serde(default)]
    pub flow: RecentFlowStyle,
}

impl RecentStyles {
    /// Captures the style of `payload` into its corresponding tool family slot.
    pub fn capture_from_payload(&mut self, payload: &Payload, fallback_path_fill: Rgba) {
        match payload {
            Payload::Path(path) => {
                self.shapes.fill = path
                    .fill
                    .clone()
                    .unwrap_or(Paint::Solid(fallback_path_fill));
                self.shapes.stroke = path.stroke.clone();
                self.shapes.border_width = path.stroke_width;
                self.shapes.stroke_align = path.stroke_align;
                self.shapes.border_dashed = path.border_dashed;
                self.shapes.border_dash_length = path.border_dash_length;
                self.shapes.border_dash_gap = path.border_dash_gap;
                if path.has_roundable_corners() {
                    self.shapes.radius = path.corner_radius;
                }
            }
            Payload::Text(text) => {
                self.text.color = text.color;
                self.text.fill = text.fill;
                self.text.stroke = text.stroke;
                self.text.stroke_width = text.stroke_width;
                self.text.border_dashed = text.border_dashed;
                self.text.border_dash_length = text.border_dash_length;
                self.text.border_dash_gap = text.border_dash_gap;
                self.text.radius = text.corner_radius;
                self.text.padding = text.padding;
                self.text.font_size = text.font_size;
                self.text.line_height = text.line_height;
                self.text.letter_spacing = text.letter_spacing;
                self.text.kerning = text.kerning;
                self.text.font_family = text.font_family.as_deref().map(str::to_owned);
                self.text.font_weight = text.weight;
                self.text.italic = text.italic;
                self.text.strikethrough = text.strikethrough;
                self.text.align = text.align;
            }
            Payload::Draw(draw) => {
                self.draw_line.stroke = draw.default_stroke;
                self.draw_line.stroke_width = draw.default_width;
                self.draw_line.stroke_dashed = draw.default_dashed;
                self.draw_line.stroke_dash_length = draw.default_dash_length;
                self.draw_line.stroke_dash_gap = draw.default_dash_gap;
            }
            Payload::Line(line) => {
                if line.arrow_start || line.arrow_end {
                    self.arrow.stroke = line.stroke;
                    self.arrow.stroke_width = line.stroke_width;
                    self.arrow.arrow_start = line.arrow_start;
                    self.arrow.arrow_end = line.arrow_end;
                    self.arrow.arrow_size_ratio = line.arrow_size_ratio;
                    self.arrow.stroke_dashed = line.stroke_dashed;
                    self.arrow.stroke_dash_length = line.stroke_dash_length;
                    self.arrow.stroke_dash_gap = line.stroke_dash_gap;
                } else {
                    self.draw_line.stroke = line.stroke;
                    self.draw_line.stroke_width = line.stroke_width;
                    self.draw_line.stroke_dashed = line.stroke_dashed;
                    self.draw_line.stroke_dash_length = line.stroke_dash_length;
                    self.draw_line.stroke_dash_gap = line.stroke_dash_gap;
                }
            }
            Payload::ComicGrid(grid) => {
                self.comic_grid.fill = grid.fill;
                self.comic_grid.stroke = grid.stroke;
                self.comic_grid.border_width = grid.border_width;
                self.comic_grid.radius = grid.corner_radius;
                self.comic_grid.gap = grid.gap;
            }
            Payload::Flow(flow) => {
                self.flow.stroke = flow.stroke;
                self.flow.stroke_width = flow.stroke_width;
                self.flow.arrow_start = flow.arrow_start;
                self.flow.arrow_end = flow.arrow_end;
                self.flow.arrow_size_ratio = flow.arrow_size_ratio;
                self.flow.stroke_dashed = flow.stroke_dashed;
                self.flow.stroke_dash_length = flow.stroke_dash_length;
                self.flow.stroke_dash_gap = flow.stroke_dash_gap;
            }
            Payload::Image(_)
            | Payload::AnimatedImage(_)
            | Payload::Svg(_)
            | Payload::CodeBlock(_)
            | Payload::Markdown(_)
            | Payload::Bookmark(_)
            | Payload::ColorPalette(_)
            | Payload::TodoList(_)
            | Payload::ScheduledTasks(_)
            | Payload::CopyFiles(_)
            | Payload::AsciiArtboard(_)
            | Payload::Frame(_)
            | Payload::Group(_)
            | Payload::Node(_)
            | Payload::PluginObject(_)
            | Payload::Placeholder(_) => {}
        }
    }

    /// Applies the recent Comic Grid style to a newly created [`ComicGrid`].
    pub fn apply_to_comic_grid(&self, grid: &mut ComicGrid) {
        let c = &self.comic_grid;
        grid.fill = c.fill;
        grid.stroke = c.stroke;
        grid.set_border_width(c.border_width);
        grid.set_corner_radius(c.radius);
        grid.set_gap(c.gap);
    }

    /// Applies the recent line or arrow style to a newly created [`Line`].
    pub fn apply_to_line(&self, line: &mut Line, as_arrow: bool) {
        if as_arrow {
            let a = &self.arrow;
            line.stroke = a.stroke;
            line.set_stroke_width(a.stroke_width);
            line.stroke_dashed = a.stroke_dashed;
            line.set_dash_length(a.stroke_dash_length);
            line.set_dash_gap(a.stroke_dash_gap);
            line.arrow_start = a.arrow_start;
            line.arrow_end = a.arrow_end;
            line.set_arrow_size_ratio(a.arrow_size_ratio);
        } else {
            let d = &self.draw_line;
            line.stroke = d.stroke;
            line.set_stroke_width(d.stroke_width);
            line.stroke_dashed = d.stroke_dashed;
            line.set_dash_length(d.stroke_dash_length);
            line.set_dash_gap(d.stroke_dash_gap);
            line.arrow_start = false;
            line.arrow_end = false;
            line.arrow_size_ratio = Line::DEFAULT_ARROW_SIZE_RATIO;
        }
    }

    /// Applies the recent flow style to a newly created [`Flow`].
    pub fn apply_to_flow(&self, flow: &mut Flow) {
        let f = &self.flow;
        flow.stroke = f.stroke;
        flow.set_stroke_width(f.stroke_width);
        flow.arrow_start = f.arrow_start;
        flow.arrow_end = f.arrow_end;
        flow.set_arrow_size_ratio(f.arrow_size_ratio);
        flow.stroke_dashed = f.stroke_dashed;
        flow.stroke_dash_length = f.stroke_dash_length.clamp(1.0, 256.0);
        flow.stroke_dash_gap = f.stroke_dash_gap.clamp(1.0, 256.0);
    }

    /// Applies the recent shape style to a newly created `VectorPath`.
    pub fn apply_to_path(&self, path: &mut VectorPath) {
        let s = &self.shapes;
        if path.primary_closed() {
            path.fill = Some(s.fill.clone());
            path.stroke = s.stroke.clone();
            path.stroke_width = s.border_width;
            path.stroke_align = s.stroke_align;
            path.border_dashed = s.border_dashed;
            path.border_dash_length = s.border_dash_length;
            path.border_dash_gap = s.border_dash_gap;
            if path.has_roundable_corners() {
                path.corner_radius = s.radius.max(0.0);
            }
        } else {
            path.fill = Some(Paint::TRANSPARENT);
            path.stroke = if s.stroke.is_visible() {
                s.stroke.clone()
            } else {
                RecentShapesStyle::default().stroke
            };
            path.stroke_width = if s.border_width > 0.001 {
                s.border_width
            } else {
                2.0
            };
            path.stroke_align = StrokeAlign::Center;
            path.border_dashed = s.border_dashed;
            path.border_dash_length = s.border_dash_length;
            path.border_dash_gap = s.border_dash_gap;
        }
    }

    /// Applies the recent text style to a newly created `Text` object.
    pub fn apply_to_text(&self, text: &mut Text) {
        let t = &self.text;
        text.set_all_color(t.color);
        text.fill = t.fill;
        text.stroke = t.stroke;
        text.stroke_width = t.stroke_width;
        text.border_dashed = t.border_dashed;
        text.border_dash_length = t.border_dash_length;
        text.border_dash_gap = t.border_dash_gap;
        text.corner_radius = t.radius.max(0.0);
        text.padding = t.padding.max(0.0);
        text.font_size = t.font_size.clamp(6.0, 1024.0);
        text.line_height = t.line_height.clamp(1.0, 2048.0);
        text.letter_spacing = if t.letter_spacing.is_finite() {
            t.letter_spacing.clamp(-64.0, 256.0)
        } else {
            0.0
        };
        text.kerning = t.kerning;
        text.font_family = t.font_family.as_deref().map(Arc::from);
        text.set_all_weight(t.font_weight);
        text.set_all_italic(t.italic);
        text.set_all_strikethrough(t.strikethrough);
        text.align = t.align;
        text.ensure_height_for_content();
    }

    pub fn from_json(raw: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(raw)
    }

    pub fn to_json_pretty(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }
}

/// Which object family a Style Preset can be applied to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StylePresetFamily {
    Shape,
    Line,
    Text,
}

/// Serialized style payload stored inside a [`StylePreset`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StylePresetPayload {
    Shape(RecentShapesStyle),
    DrawLine(RecentDrawLineStyle),
    Arrow(RecentArrowStyle),
    Text(RecentTextStyle),
}

impl StylePresetPayload {
    pub fn family(&self) -> StylePresetFamily {
        match self {
            StylePresetPayload::Shape(_) => StylePresetFamily::Shape,
            StylePresetPayload::DrawLine(_) | StylePresetPayload::Arrow(_) => {
                StylePresetFamily::Line
            }
            StylePresetPayload::Text(_) => StylePresetFamily::Text,
        }
    }
}

/// One user-saved Style Preset entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StylePreset {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    pub payload: StylePresetPayload,
}

/// Persistent user palette of saved Style Presets (newest first).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StylePresets {
    #[serde(default)]
    pub items: Vec<StylePreset>,
}

static PRESET_ID_COUNTER: AtomicU64 = AtomicU64::new(1);

fn next_preset_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let seq = PRESET_ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("sp-{nanos:x}-{seq:x}")
}

impl StylePresets {
    /// Inserts a newly saved preset at the front (most recent first) and returns its id.
    pub fn add(&mut self, payload: StylePresetPayload) -> String {
        let id = next_preset_id();
        self.items.insert(
            0,
            StylePreset {
                id: id.clone(),
                name: None,
                payload,
            },
        );
        id
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|preset| preset.id != id);
        self.items.len() != before
    }

    pub fn find(&self, id: &str) -> Option<&StylePreset> {
        self.items.iter().find(|preset| preset.id == id)
    }

    pub fn from_json(raw: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(raw)
    }

    pub fn to_json_pretty(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }
}

/// Captures a style preset payload from `payload`, if its kind supports presets.
pub fn capture_preset_from_payload(
    payload: &Payload,
    fallback_path_fill: Rgba,
) -> Option<StylePresetPayload> {
    match payload {
        Payload::Path(path) => Some(StylePresetPayload::Shape(RecentShapesStyle {
            fill: path
                .fill
                .clone()
                .unwrap_or(Paint::Solid(fallback_path_fill)),
            stroke: path.stroke.clone(),
            border_width: path.stroke_width,
            stroke_align: path.stroke_align,
            border_dashed: path.border_dashed,
            border_dash_length: path.border_dash_length,
            border_dash_gap: path.border_dash_gap,
            radius: if path.has_roundable_corners() {
                path.corner_radius
            } else {
                0.0
            },
            polygon_sides: 6,
        })),
        Payload::Text(text) => Some(StylePresetPayload::Text(RecentTextStyle {
            color: text.color,
            fill: text.fill,
            stroke: text.stroke,
            stroke_width: text.stroke_width,
            border_dashed: text.border_dashed,
            border_dash_length: text.border_dash_length,
            border_dash_gap: text.border_dash_gap,
            radius: text.corner_radius,
            padding: text.padding,
            font_size: text.font_size,
            line_height: text.line_height,
            letter_spacing: text.letter_spacing,
            kerning: text.kerning,
            font_family: text.font_family.as_deref().map(str::to_owned),
            font_weight: text.weight,
            italic: text.italic,
            strikethrough: text.strikethrough,
            align: text.align,
        })),
        Payload::Draw(draw) => Some(StylePresetPayload::DrawLine(RecentDrawLineStyle {
            stroke: draw.default_stroke,
            stroke_width: draw.default_width,
            stroke_dashed: draw.default_dashed,
            stroke_dash_length: draw.default_dash_length,
            stroke_dash_gap: draw.default_dash_gap,
        })),
        Payload::Line(line) => {
            if line.arrow_start || line.arrow_end {
                Some(StylePresetPayload::Arrow(RecentArrowStyle {
                    stroke: line.stroke,
                    stroke_width: line.stroke_width,
                    arrow_start: line.arrow_start,
                    arrow_end: line.arrow_end,
                    arrow_size_ratio: line.arrow_size_ratio,
                    stroke_dashed: line.stroke_dashed,
                    stroke_dash_length: line.stroke_dash_length,
                    stroke_dash_gap: line.stroke_dash_gap,
                }))
            } else {
                Some(StylePresetPayload::DrawLine(RecentDrawLineStyle {
                    stroke: line.stroke,
                    stroke_width: line.stroke_width,
                    stroke_dashed: line.stroke_dashed,
                    stroke_dash_length: line.stroke_dash_length,
                    stroke_dash_gap: line.stroke_dash_gap,
                }))
            }
        }
        Payload::Flow(flow) => {
            if flow.arrow_start || flow.arrow_end {
                Some(StylePresetPayload::Arrow(RecentArrowStyle {
                    stroke: flow.stroke,
                    stroke_width: flow.stroke_width,
                    arrow_start: flow.arrow_start,
                    arrow_end: flow.arrow_end,
                    arrow_size_ratio: flow.arrow_size_ratio,
                    stroke_dashed: flow.stroke_dashed,
                    stroke_dash_length: flow.stroke_dash_length,
                    stroke_dash_gap: flow.stroke_dash_gap,
                }))
            } else {
                Some(StylePresetPayload::DrawLine(RecentDrawLineStyle {
                    stroke: flow.stroke,
                    stroke_width: flow.stroke_width,
                    stroke_dashed: flow.stroke_dashed,
                    stroke_dash_length: flow.stroke_dash_length,
                    stroke_dash_gap: flow.stroke_dash_gap,
                }))
            }
        }
        Payload::Image(_)
        | Payload::AnimatedImage(_)
        | Payload::Svg(_)
        | Payload::CodeBlock(_)
        | Payload::Markdown(_)
        | Payload::Bookmark(_)
        | Payload::ColorPalette(_)
        | Payload::TodoList(_)
        | Payload::ScheduledTasks(_)
        | Payload::CopyFiles(_)
        | Payload::AsciiArtboard(_)
        | Payload::ComicGrid(_)
        | Payload::Frame(_)
        | Payload::Group(_)
        | Payload::Node(_)
        | Payload::PluginObject(_)
        | Payload::Placeholder(_) => None,
    }
}

/// Returns the preset family matching `payload`, or `None` for unsupported kinds.
pub fn preset_family_for_payload(payload: &Payload) -> Option<StylePresetFamily> {
    match payload {
        Payload::Path(_) => Some(StylePresetFamily::Shape),
        Payload::Draw(_) | Payload::Line(_) | Payload::Flow(_) => Some(StylePresetFamily::Line),
        Payload::Text(_) => Some(StylePresetFamily::Text),
        Payload::Image(_)
        | Payload::AnimatedImage(_)
        | Payload::Svg(_)
        | Payload::CodeBlock(_)
        | Payload::Markdown(_)
        | Payload::Bookmark(_)
        | Payload::ColorPalette(_)
        | Payload::TodoList(_)
        | Payload::ScheduledTasks(_)
        | Payload::CopyFiles(_)
        | Payload::AsciiArtboard(_)
        | Payload::ComicGrid(_)
        | Payload::Frame(_)
        | Payload::Group(_)
        | Payload::Node(_)
        | Payload::PluginObject(_)
        | Payload::Placeholder(_) => None,
    }
}

fn apply_stroke_to_draw(
    draw: &mut Draw,
    stroke: Rgba,
    width: f32,
    dashed: bool,
    dash_length: f32,
    dash_gap: f32,
) {
    draw.set_stroke_color(stroke);
    let width = width.clamp(0.0, 255.0);
    draw.default_width = width;
    for s in &mut draw.strokes {
        s.width = width;
    }
    draw.set_dashed(dashed);
    draw.set_dash_length(dash_length);
    draw.set_dash_gap(dash_gap);
    let _ = draw.normalize();
}

/// Applies `preset` onto `target`. Returns `true` if the target's family matched.
pub fn apply_preset_to_payload(target: &mut Payload, preset: &StylePresetPayload) -> bool {
    match (target, preset) {
        (Payload::Path(path), StylePresetPayload::Shape(s)) => {
            path.fill = Some(s.fill.clone());
            path.stroke = s.stroke.clone();
            path.stroke_width = s.border_width;
            path.stroke_align = s.stroke_align;
            path.border_dashed = s.border_dashed;
            path.border_dash_length = s.border_dash_length;
            path.border_dash_gap = s.border_dash_gap;
            if path.has_roundable_corners() {
                path.corner_radius = s.radius.max(0.0);
            }
            true
        }
        (Payload::Draw(draw), StylePresetPayload::DrawLine(d)) => {
            apply_stroke_to_draw(
                draw,
                d.stroke,
                d.stroke_width,
                d.stroke_dashed,
                d.stroke_dash_length,
                d.stroke_dash_gap,
            );
            true
        }
        (Payload::Draw(draw), StylePresetPayload::Arrow(a)) => {
            apply_stroke_to_draw(
                draw,
                a.stroke,
                a.stroke_width,
                a.stroke_dashed,
                a.stroke_dash_length,
                a.stroke_dash_gap,
            );
            true
        }
        (Payload::Line(line), StylePresetPayload::DrawLine(d)) => {
            line.stroke = d.stroke;
            line.set_stroke_width(d.stroke_width);
            line.stroke_dashed = d.stroke_dashed;
            line.set_dash_length(d.stroke_dash_length);
            line.set_dash_gap(d.stroke_dash_gap);
            line.arrow_start = false;
            line.arrow_end = false;
            true
        }
        (Payload::Line(line), StylePresetPayload::Arrow(a)) => {
            line.stroke = a.stroke;
            line.set_stroke_width(a.stroke_width);
            line.stroke_dashed = a.stroke_dashed;
            line.set_dash_length(a.stroke_dash_length);
            line.set_dash_gap(a.stroke_dash_gap);
            line.arrow_start = a.arrow_start;
            line.arrow_end = a.arrow_end;
            line.set_arrow_size_ratio(a.arrow_size_ratio);
            true
        }
        (Payload::Flow(flow), StylePresetPayload::DrawLine(d)) => {
            flow.stroke = d.stroke;
            flow.set_stroke_width(d.stroke_width);
            flow.stroke_dashed = d.stroke_dashed;
            flow.stroke_dash_length = d.stroke_dash_length.clamp(1.0, 256.0);
            flow.stroke_dash_gap = d.stroke_dash_gap.clamp(1.0, 256.0);
            flow.arrow_start = false;
            flow.arrow_end = false;
            true
        }
        (Payload::Flow(flow), StylePresetPayload::Arrow(a)) => {
            flow.stroke = a.stroke;
            flow.set_stroke_width(a.stroke_width);
            flow.stroke_dashed = a.stroke_dashed;
            flow.stroke_dash_length = a.stroke_dash_length.clamp(1.0, 256.0);
            flow.stroke_dash_gap = a.stroke_dash_gap.clamp(1.0, 256.0);
            flow.arrow_start = a.arrow_start;
            flow.arrow_end = a.arrow_end;
            flow.set_arrow_size_ratio(a.arrow_size_ratio);
            true
        }
        (Payload::Text(text), StylePresetPayload::Text(t)) => {
            text.set_all_color(t.color);
            text.fill = t.fill;
            text.stroke = t.stroke;
            text.stroke_width = t.stroke_width;
            text.border_dashed = t.border_dashed;
            text.border_dash_length = t.border_dash_length;
            text.border_dash_gap = t.border_dash_gap;
            text.corner_radius = t.radius.max(0.0);
            text.padding = t.padding.max(0.0);
            text.font_size = t.font_size.clamp(6.0, 1024.0);
            text.line_height = t.line_height.clamp(1.0, 2048.0);
            text.font_family = t.font_family.as_deref().map(Arc::from);
            text.set_all_weight(t.font_weight);
            text.set_all_italic(t.italic);
            text.set_all_strikethrough(t.strikethrough);
            text.align = t.align;
            text.ensure_height_for_content();
            true
        }
        _ => false,
    }
}

/// Visual attributes for rendering a 42×42 Style Preset thumbnail swatch.
#[derive(Debug, Clone, PartialEq)]
pub struct PresetSwatchLook {
    pub fill: Paint,
    pub stroke: Paint,
    pub border_width: f32,
    pub radius: f32,
    pub text_color: Option<Rgba>,
}

/// Computes the thumbnail preview look for a [`StylePresetPayload`].
pub fn preset_swatch_look(payload: &StylePresetPayload) -> PresetSwatchLook {
    match payload {
        StylePresetPayload::Shape(s) => PresetSwatchLook {
            fill: s.fill.clone(),
            stroke: s.stroke.clone(),
            border_width: s.border_width.clamp(0.0, 4.0),
            radius: s.radius.clamp(0.0, 21.0),
            text_color: None,
        },
        StylePresetPayload::DrawLine(d) => PresetSwatchLook {
            fill: Paint::TRANSPARENT,
            stroke: Paint::Solid(d.stroke),
            border_width: d.stroke_width.clamp(2.0, 4.0),
            radius: 8.0,
            text_color: None,
        },
        StylePresetPayload::Arrow(a) => PresetSwatchLook {
            fill: Paint::TRANSPARENT,
            stroke: Paint::Solid(a.stroke),
            border_width: a.stroke_width.clamp(2.0, 4.0),
            radius: 8.0,
            text_color: None,
        },
        StylePresetPayload::Text(t) => PresetSwatchLook {
            fill: Paint::Solid(t.fill),
            stroke: Paint::Solid(t.stroke),
            border_width: t.stroke_width.clamp(0.0, 4.0),
            radius: t.radius.clamp(0.0, 21.0),
            text_color: Some(t.color),
        },
    }
}

/// Clipboard snapshot for Copy Style / Paste Style.
#[derive(Debug, Clone, PartialEq)]
pub struct StyleClipboard {
    source: Payload,
}

impl StyleClipboard {
    pub fn source(&self) -> &Payload {
        &self.source
    }

    /// Serializes this style snapshot as self-contained JSON for cross-process sharing.
    pub fn encode_json(&self) -> Result<String, crate::io::IoError> {
        let mut payload = self.source.clone();
        if let Payload::ComicGrid(grid) = &mut payload {
            strip_comic_assets(&mut grid.root);
        }
        let file_payload = crate::io::FilePayload::from(payload);
        Ok(serde_json::to_string(&file_payload)?)
    }

    /// Deserializes a style snapshot produced by [`Self::encode_json`].
    pub fn decode_json(json: &str) -> Result<Self, crate::io::IoError> {
        let file_payload: crate::io::FilePayload = serde_json::from_str(json)?;
        let blobs = std::collections::HashMap::new();
        let mut used = std::collections::HashSet::new();
        let source = crate::io::file_payload_into_payload(file_payload, &blobs, &mut used)?;
        Ok(Self { source })
    }
}

fn strip_comic_assets(node: &mut crate::data::ComicNode) {
    match node {
        crate::data::ComicNode::Leaf { image_asset, .. } => {
            *image_asset = None;
        }
        crate::data::ComicNode::Cut { left, right, .. } => {
            strip_comic_assets(left);
            strip_comic_assets(right);
        }
    }
}

/// Captures a style clipboard snapshot from `payload`, resolving implicit path fills.
pub fn copy_style_from(payload: &Payload, fallback_path_fill: Rgba) -> Option<StyleClipboard> {
    match payload {
        Payload::Path(path) => {
            let mut snapshot = path.clone();
            if snapshot.fill.is_none() {
                snapshot.fill = Some(Paint::Solid(fallback_path_fill));
            }
            Some(StyleClipboard {
                source: Payload::Path(snapshot),
            })
        }
        Payload::Text(text) => Some(StyleClipboard {
            source: Payload::Text(text.clone()),
        }),
        Payload::Draw(draw) => Some(StyleClipboard {
            source: Payload::Draw(draw.clone()),
        }),
        Payload::Line(line) => Some(StyleClipboard {
            source: Payload::Line(line.clone()),
        }),
        Payload::CodeBlock(code) => Some(StyleClipboard {
            source: Payload::CodeBlock(code.clone()),
        }),
        Payload::Markdown(md) => Some(StyleClipboard {
            source: Payload::Markdown(md.clone()),
        }),
        Payload::Bookmark(bm) => Some(StyleClipboard {
            source: Payload::Bookmark(bm.clone()),
        }),
        Payload::ComicGrid(grid) => Some(StyleClipboard {
            source: Payload::ComicGrid(grid.clone()),
        }),
        Payload::Frame(frame) => Some(StyleClipboard {
            source: Payload::Frame(frame.clone()),
        }),
        Payload::Svg(svg) => Some(StyleClipboard {
            source: Payload::Svg(svg.clone()),
        }),
        Payload::Flow(flow) => Some(StyleClipboard {
            source: Payload::Flow(flow.clone()),
        }),
        Payload::Image(_)
        | Payload::AnimatedImage(_)
        | Payload::ColorPalette(_)
        | Payload::TodoList(_)
        | Payload::ScheduledTasks(_)
        | Payload::CopyFiles(_)
        | Payload::AsciiArtboard(_)
        | Payload::Group(_)
        | Payload::Node(_)
        | Payload::PluginObject(_)
        | Payload::Placeholder(_) => None,
    }
}

/// Transfers style fields from `source` onto `target` (same-kind or overlapping box chrome).
/// Returns `true` when `target` is a styleable payload kind and style fields were applied.
pub fn apply_style_from_payload(target: &mut Payload, source: &Payload) -> bool {
    match (source, target) {
        (Payload::Path(src), Payload::Path(dst)) => {
            if let Some(fill) = src.fill.clone() {
                dst.fill = Some(fill);
            }
            dst.stroke = src.stroke.clone();
            dst.stroke_width = src.stroke_width;
            dst.stroke_align = src.stroke_align;
            dst.border_dashed = src.border_dashed;
            dst.border_dash_length = src.border_dash_length;
            dst.border_dash_gap = src.border_dash_gap;
            if dst.has_roundable_corners() {
                dst.corner_radius = src.corner_radius.max(0.0);
            }
            true
        }
        (Payload::Text(src), Payload::Text(dst)) => {
            dst.set_all_color(src.color);
            dst.fill = src.fill;
            dst.stroke = src.stroke;
            dst.stroke_width = src.stroke_width;
            dst.border_dashed = src.border_dashed;
            dst.border_dash_length = src.border_dash_length;
            dst.border_dash_gap = src.border_dash_gap;
            dst.corner_radius = src.corner_radius.max(0.0);
            dst.padding = src.padding.max(0.0);
            dst.font_size = src.font_size.clamp(6.0, 1024.0);
            dst.line_height = src.line_height.clamp(1.0, 2048.0);
            dst.letter_spacing = src.letter_spacing.clamp(-64.0, 256.0);
            dst.kerning = src.kerning;
            dst.font_family = src.font_family.clone();
            dst.set_all_weight(src.weight);
            dst.set_all_italic(src.italic);
            dst.set_all_strikethrough(src.strikethrough);
            dst.align = src.align;
            dst.ensure_height_for_content();
            true
        }
        (Payload::Draw(src), Payload::Draw(dst)) => {
            apply_stroke_to_draw(
                dst,
                src.default_stroke,
                src.default_width,
                src.default_dashed,
                src.default_dash_length,
                src.default_dash_gap,
            );
            true
        }
        (Payload::Path(src), Payload::Draw(dst)) => {
            apply_stroke_to_draw(
                dst,
                src.stroke.representative_rgba(),
                src.stroke_width,
                src.border_dashed,
                src.border_dash_length,
                src.border_dash_gap,
            );
            true
        }
        (Payload::Text(src), Payload::Draw(dst)) => {
            apply_stroke_to_draw(
                dst,
                src.stroke,
                src.stroke_width,
                src.border_dashed,
                src.border_dash_length,
                src.border_dash_gap,
            );
            true
        }
        (Payload::Draw(src), Payload::Path(dst)) => {
            dst.stroke = Paint::Solid(src.default_stroke);
            dst.stroke_width = src.default_width;
            dst.border_dashed = src.default_dashed;
            dst.border_dash_length = src.default_dash_length;
            dst.border_dash_gap = src.default_dash_gap;
            true
        }
        (Payload::Draw(src), Payload::Text(dst)) => {
            dst.stroke = src.default_stroke;
            dst.stroke_width = src.default_width;
            dst.border_dashed = src.default_dashed;
            dst.border_dash_length = src.default_dash_length;
            dst.border_dash_gap = src.default_dash_gap;
            true
        }
        (Payload::Text(src), Payload::Path(dst)) => {
            dst.fill = Some(Paint::Solid(src.fill));
            dst.stroke = Paint::Solid(src.stroke);
            dst.stroke_width = src.stroke_width;
            dst.border_dashed = src.border_dashed;
            dst.border_dash_length = src.border_dash_length;
            dst.border_dash_gap = src.border_dash_gap;
            if dst.has_roundable_corners() {
                dst.corner_radius = src.corner_radius.max(0.0);
            }
            true
        }
        (Payload::Path(src), Payload::Text(dst)) => {
            if let Some(fill) = &src.fill {
                dst.fill = fill.representative_rgba();
            }
            dst.stroke = src.stroke.representative_rgba();
            dst.stroke_width = src.stroke_width;
            dst.border_dashed = src.border_dashed;
            dst.border_dash_length = src.border_dash_length;
            dst.border_dash_gap = src.border_dash_gap;
            dst.corner_radius = src.corner_radius.max(0.0);
            true
        }
        (Payload::Flow(src), Payload::Flow(dst)) => {
            dst.stroke = src.stroke;
            dst.set_stroke_width(src.stroke_width);
            dst.stroke_dashed = src.stroke_dashed;
            dst.stroke_dash_length = src.stroke_dash_length.clamp(1.0, 256.0);
            dst.stroke_dash_gap = src.stroke_dash_gap.clamp(1.0, 256.0);
            dst.arrow_start = src.arrow_start;
            dst.arrow_end = src.arrow_end;
            dst.set_arrow_size_ratio(src.arrow_size_ratio);
            true
        }
        (Payload::Line(src), Payload::Flow(dst)) => {
            dst.stroke = src.stroke;
            dst.set_stroke_width(src.stroke_width);
            dst.stroke_dashed = src.stroke_dashed;
            dst.stroke_dash_length = src.stroke_dash_length.clamp(1.0, 256.0);
            dst.stroke_dash_gap = src.stroke_dash_gap.clamp(1.0, 256.0);
            dst.arrow_start = src.arrow_start;
            dst.arrow_end = src.arrow_end;
            dst.set_arrow_size_ratio(src.arrow_size_ratio);
            true
        }
        (Payload::Flow(src), Payload::Line(dst)) => {
            dst.stroke = src.stroke;
            dst.set_stroke_width(src.stroke_width);
            dst.stroke_dashed = src.stroke_dashed;
            dst.set_dash_length(src.stroke_dash_length);
            dst.set_dash_gap(src.stroke_dash_gap);
            dst.arrow_start = src.arrow_start;
            dst.arrow_end = src.arrow_end;
            dst.set_arrow_size_ratio(src.arrow_size_ratio);
            true
        }
        (Payload::Line(src), Payload::Line(dst)) => {
            dst.stroke = src.stroke;
            dst.set_stroke_width(src.stroke_width);
            dst.stroke_dashed = src.stroke_dashed;
            dst.set_dash_length(src.stroke_dash_length);
            dst.set_dash_gap(src.stroke_dash_gap);
            dst.arrow_start = src.arrow_start;
            dst.arrow_end = src.arrow_end;
            dst.set_arrow_size_ratio(src.arrow_size_ratio);
            true
        }
        (Payload::Line(src), Payload::Draw(dst)) => {
            apply_stroke_to_draw(
                dst,
                src.stroke,
                src.stroke_width,
                src.stroke_dashed,
                src.stroke_dash_length,
                src.stroke_dash_gap,
            );
            true
        }
        (Payload::Draw(src), Payload::Line(dst)) => {
            dst.stroke = src.default_stroke;
            dst.set_stroke_width(src.default_width);
            dst.stroke_dashed = src.default_dashed;
            dst.set_dash_length(src.default_dash_length);
            dst.set_dash_gap(src.default_dash_gap);
            true
        }
        (Payload::Line(src), Payload::Path(dst)) => {
            dst.stroke = Paint::Solid(src.stroke);
            dst.stroke_width = src.stroke_width;
            dst.border_dashed = src.stroke_dashed;
            dst.border_dash_length = src.stroke_dash_length;
            dst.border_dash_gap = src.stroke_dash_gap;
            true
        }
        (Payload::Path(src), Payload::Line(dst)) => {
            dst.stroke = src.stroke.representative_rgba();
            dst.set_stroke_width(src.stroke_width);
            dst.stroke_dashed = src.border_dashed;
            dst.set_dash_length(src.border_dash_length);
            dst.set_dash_gap(src.border_dash_gap);
            true
        }
        (Payload::Line(src), Payload::Text(dst)) => {
            dst.stroke = src.stroke;
            dst.stroke_width = src.stroke_width;
            dst.border_dashed = src.stroke_dashed;
            dst.border_dash_length = src.stroke_dash_length;
            dst.border_dash_gap = src.stroke_dash_gap;
            true
        }
        (Payload::Text(src), Payload::Line(dst)) => {
            dst.stroke = src.stroke;
            dst.set_stroke_width(src.stroke_width);
            dst.stroke_dashed = src.border_dashed;
            dst.set_dash_length(src.border_dash_length);
            dst.set_dash_gap(src.border_dash_gap);
            true
        }
        (Payload::CodeBlock(src), Payload::CodeBlock(dst)) => {
            dst.theme = src.theme;
            dst.font_family = src.font_family.clone();
            dst.font_size = src.font_size.clamp(6.0, 1024.0);
            dst.line_height = src.line_height.clamp(1.0, 2048.0);
            dst.padding = src.padding.max(0.0);
            dst.fill = src.fill;
            dst.stroke = src.stroke;
            dst.corner_radius = src.corner_radius.max(0.0);
            true
        }
        (Payload::Markdown(src), Payload::Markdown(dst)) => {
            dst.theme = src.theme;
            dst.font_family = src.font_family.clone();
            dst.font_size = src.font_size.clamp(6.0, 1024.0);
            dst.line_height = src.line_height.clamp(1.0, 2048.0);
            dst.padding = src.padding.max(0.0);
            dst.fill = src.fill;
            dst.stroke = src.stroke;
            dst.corner_radius = src.corner_radius.max(0.0);
            dst.text_color = src.text_color;
            dst.muted_color = src.muted_color;
            dst.accent_color = src.accent_color;
            true
        }
        (Payload::Bookmark(src), Payload::Bookmark(dst)) => {
            dst.fill = src.fill;
            dst.stroke = src.stroke;
            dst.corner_radius = src.corner_radius.clamp(0.0, 255.0);
            dst.padding = src.padding.clamp(0.0, 255.0);
            dst.font_size = src.font_size.clamp(6.0, 512.0);
            dst.line_height = src.line_height.clamp(10.0, 1024.0);
            dst.text_color = src.text_color;
            dst.recompute_estimated_size();
            true
        }
        (Payload::Bookmark(src), Payload::Path(dst)) => {
            dst.fill = Some(Paint::Solid(src.fill));
            dst.stroke = Paint::Solid(src.stroke);
            if dst.has_roundable_corners() {
                dst.corner_radius = src.corner_radius.max(0.0);
            }
            true
        }
        (Payload::Path(src), Payload::Bookmark(dst)) => {
            if let Some(fill) = &src.fill {
                dst.fill = fill.representative_rgba();
            }
            dst.stroke = src.stroke.representative_rgba();
            dst.corner_radius = src.corner_radius.clamp(0.0, 255.0);
            true
        }
        (Payload::Bookmark(src), Payload::Text(dst)) => {
            dst.set_all_color(src.text_color);
            dst.fill = src.fill;
            dst.stroke = src.stroke;
            dst.corner_radius = src.corner_radius.max(0.0);
            true
        }
        (Payload::Text(src), Payload::Bookmark(dst)) => {
            dst.text_color = src.color;
            dst.fill = src.fill;
            dst.stroke = src.stroke;
            dst.corner_radius = src.corner_radius.clamp(0.0, 255.0);
            true
        }
        (Payload::ComicGrid(src), Payload::ComicGrid(dst)) => {
            dst.fill = src.fill;
            dst.clear_leaf_fills();
            dst.stroke = src.stroke;
            dst.set_border_width(src.border_width);
            dst.set_corner_radius(src.corner_radius);
            dst.set_gap(src.gap);
            true
        }
        (Payload::ComicGrid(src), Payload::Path(dst)) => {
            dst.fill = Some(Paint::Solid(src.fill));
            dst.stroke = Paint::Solid(src.stroke);
            dst.stroke_width = src.border_width;
            if dst.has_roundable_corners() {
                dst.corner_radius = src.corner_radius.max(0.0);
            }
            true
        }
        (Payload::Path(src), Payload::ComicGrid(dst)) => {
            if let Some(fill) = &src.fill {
                dst.fill = fill.representative_rgba();
                dst.clear_leaf_fills();
            }
            dst.stroke = src.stroke.representative_rgba();
            dst.set_border_width(src.stroke_width);
            if src.has_roundable_corners() {
                dst.set_corner_radius(src.corner_radius);
            }
            true
        }
        (Payload::ComicGrid(src), Payload::Text(dst)) => {
            dst.fill = src.fill;
            dst.stroke = src.stroke;
            dst.stroke_width = src.border_width;
            dst.corner_radius = src.corner_radius.max(0.0);
            true
        }
        (Payload::Text(src), Payload::ComicGrid(dst)) => {
            dst.fill = src.fill;
            dst.clear_leaf_fills();
            dst.stroke = src.stroke;
            dst.set_border_width(src.stroke_width);
            dst.set_corner_radius(src.corner_radius);
            true
        }
        (Payload::Frame(src), Payload::Frame(dst)) => {
            dst.fill = src.fill;
            dst.stroke = src.stroke;
            dst.stroke_width = src.stroke_width.clamp(0.0, 255.0);
            dst.corner_radius = src.corner_radius.clamp(0.0, 512.0);
            dst.border_dashed = src.border_dashed;
            dst.border_dash_length = src.border_dash_length.clamp(1.0, 256.0);
            dst.border_dash_gap = src.border_dash_gap.clamp(1.0, 256.0);
            true
        }
        (Payload::Svg(src), Payload::Svg(dst)) => {
            dst.color = src.color;
            dst.preserve_colors = src.preserve_colors;
            true
        }
        _ => false,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum StyleFamily {
    Path,
    Text,
    Draw,
    Line,
    CodeBlock,
    Markdown,
    Bookmark,
    ComicGrid,
    Frame,
    Svg,
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum StyleValue {
    Rgba([i32; 4]),
    LinearGradient {
        start: [i32; 2],
        end: [i32; 2],
        stops: Vec<(i32, [i32; 4])>,
        spread: GradientSpread,
        transform: Option<[i32; 6]>,
    },
    RadialGradient {
        center: [i32; 2],
        radius: i32,
        focal: [i32; 2],
        focal_radius: i32,
        stops: Vec<(i32, [i32; 4])>,
        spread: GradientSpread,
        transform: Option<[i32; 6]>,
    },
    ConicGradient {
        center: [i32; 2],
        angle: i32,
        stops: Vec<(i32, [i32; 4])>,
        spread: GradientSpread,
        transform: Option<[i32; 6]>,
    },
    DiamondGradient {
        center: [i32; 2],
        radius: i32,
        angle: i32,
        stops: Vec<(i32, [i32; 4])>,
        spread: GradientSpread,
        transform: Option<[i32; 6]>,
    },
    FreeformGradient {
        points: Vec<([i32; 2], [i32; 4], i32)>,
        falloff: i32,
        transform: Option<[i32; 6]>,
    },
    F32(i32),
    Bool(bool),
    StrokeAlign(StrokeAlign),
    TextAlign(TextAlign),
    DocumentTheme(crate::data::DocumentTheme),
    OptionalFontFamily(Option<String>),
}

fn q_f32(value: f32) -> i32 {
    if value.is_finite() {
        (value * 1000.0).round() as i32
    } else {
        0
    }
}

fn q_rgba(c: Rgba) -> StyleValue {
    StyleValue::Rgba([q_f32(c.r), q_f32(c.g), q_f32(c.b), q_f32(c.a)])
}

fn q_stops(stops: &[crate::data::GradientStop]) -> Vec<(i32, [i32; 4])> {
    stops
        .iter()
        .map(|s| (q_f32(s.offset), [q_f32(s.color.r), q_f32(s.color.g), q_f32(s.color.b), q_f32(s.color.a)]))
        .collect()
}

fn q_paint(paint: &Paint) -> StyleValue {
    match paint {
        Paint::Solid(c) => q_rgba(*c),
        Paint::Linear(g) => StyleValue::LinearGradient {
            start: [q_f32(g.start.x), q_f32(g.start.y)],
            end: [q_f32(g.end.x), q_f32(g.end.y)],
            stops: q_stops(&g.stops),
            spread: g.spread,
            transform: g.transform.map(|t| t.map(q_f32)),
        },
        Paint::Radial(g) => StyleValue::RadialGradient {
            center: [q_f32(g.center.x), q_f32(g.center.y)],
            radius: q_f32(g.radius),
            focal: [q_f32(g.focal.x), q_f32(g.focal.y)],
            focal_radius: q_f32(g.focal_radius),
            stops: q_stops(&g.stops),
            spread: g.spread,
            transform: g.transform.map(|t| t.map(q_f32)),
        },
        Paint::Conic(g) => StyleValue::ConicGradient {
            center: [q_f32(g.center.x), q_f32(g.center.y)],
            angle: q_f32(g.angle),
            stops: q_stops(&g.stops),
            spread: g.spread,
            transform: g.transform.map(|t| t.map(q_f32)),
        },
        Paint::Diamond(g) => StyleValue::DiamondGradient {
            center: [q_f32(g.center.x), q_f32(g.center.y)],
            radius: q_f32(g.radius),
            angle: q_f32(g.angle),
            stops: q_stops(&g.stops),
            spread: g.spread,
            transform: g.transform.map(|t| t.map(q_f32)),
        },
        Paint::Freeform(g) => StyleValue::FreeformGradient {
            points: g
                .points
                .iter()
                .map(|p| {
                    (
                        [q_f32(p.pos.x), q_f32(p.pos.y)],
                        [
                            q_f32(p.color.r),
                            q_f32(p.color.g),
                            q_f32(p.color.b),
                            q_f32(p.color.a),
                        ],
                        q_f32(p.spread),
                    )
                })
                .collect(),
            falloff: q_f32(g.falloff),
            transform: g.transform.map(|t| t.map(q_f32)),
        },
    }
}

type StyleEntry = (&'static str, StyleValue);

/// Normalized style fingerprint for matching objects with the same style.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct StyleSignature {
    family: StyleFamily,
    fields: Vec<StyleEntry>,
}

/// Computes the normalized [`StyleSignature`] for `payload`, or `None` if unstyleable (e.g. `Image`).
pub fn style_signature(payload: &Payload, fallback_path_fill: Rgba) -> Option<StyleSignature> {
    match payload {
        Payload::Path(path) => {
            let radius = if path.has_roundable_corners() {
                path.corner_radius
            } else {
                0.0
            };
            Some(StyleSignature {
                family: StyleFamily::Path,
                fields: vec![
                    (
                        "fill",
                        path.fill
                            .as_ref()
                            .map(q_paint)
                            .unwrap_or_else(|| q_rgba(fallback_path_fill)),
                    ),
                    ("stroke", q_paint(&path.stroke)),
                    ("stroke_width", StyleValue::F32(q_f32(path.stroke_width))),
                    ("stroke_align", StyleValue::StrokeAlign(path.stroke_align)),
                    ("border_dashed", StyleValue::Bool(path.border_dashed)),
                    (
                        "border_dash_length",
                        StyleValue::F32(q_f32(path.border_dash_length)),
                    ),
                    (
                        "border_dash_gap",
                        StyleValue::F32(q_f32(path.border_dash_gap)),
                    ),
                    ("corner_radius", StyleValue::F32(q_f32(radius))),
                ],
            })
        }
        Payload::Text(text) => Some(StyleSignature {
            family: StyleFamily::Text,
            fields: vec![
                ("color", q_rgba(text.color)),
                ("fill", q_rgba(text.fill)),
                ("stroke", q_rgba(text.stroke)),
                ("stroke_width", StyleValue::F32(q_f32(text.stroke_width))),
                ("border_dashed", StyleValue::Bool(text.border_dashed)),
                (
                    "border_dash_length",
                    StyleValue::F32(q_f32(text.border_dash_length)),
                ),
                (
                    "border_dash_gap",
                    StyleValue::F32(q_f32(text.border_dash_gap)),
                ),
                ("corner_radius", StyleValue::F32(q_f32(text.corner_radius))),
                ("padding", StyleValue::F32(q_f32(text.padding))),
                ("font_size", StyleValue::F32(q_f32(text.font_size))),
                ("line_height", StyleValue::F32(q_f32(text.line_height))),
                (
                    "letter_spacing",
                    StyleValue::F32(q_f32(text.letter_spacing)),
                ),
                ("kerning", StyleValue::Bool(text.kerning)),
                (
                    "font_family",
                    StyleValue::OptionalFontFamily(text.font_family.as_deref().map(str::to_owned)),
                ),
                ("weight", StyleValue::F32(q_f32(text.weight))),
                ("italic", StyleValue::Bool(text.italic)),
                ("strikethrough", StyleValue::Bool(text.strikethrough)),
                ("align", StyleValue::TextAlign(text.align)),
            ],
        }),
        Payload::Draw(draw) => Some(StyleSignature {
            family: StyleFamily::Draw,
            fields: vec![
                ("default_stroke", q_rgba(draw.default_stroke)),
                ("default_width", StyleValue::F32(q_f32(draw.default_width))),
                ("default_dashed", StyleValue::Bool(draw.default_dashed)),
                (
                    "default_dash_length",
                    StyleValue::F32(q_f32(draw.default_dash_length)),
                ),
                (
                    "default_dash_gap",
                    StyleValue::F32(q_f32(draw.default_dash_gap)),
                ),
            ],
        }),
        Payload::Line(line) => Some(StyleSignature {
            family: StyleFamily::Line,
            fields: vec![
                ("stroke", q_rgba(line.stroke)),
                ("stroke_width", StyleValue::F32(q_f32(line.stroke_width))),
                ("stroke_dashed", StyleValue::Bool(line.stroke_dashed)),
                (
                    "stroke_dash_length",
                    StyleValue::F32(q_f32(line.stroke_dash_length)),
                ),
                (
                    "stroke_dash_gap",
                    StyleValue::F32(q_f32(line.stroke_dash_gap)),
                ),
                ("arrow_start", StyleValue::Bool(line.arrow_start)),
                ("arrow_end", StyleValue::Bool(line.arrow_end)),
                (
                    "arrow_size_ratio",
                    StyleValue::F32(q_f32(line.arrow_size_ratio)),
                ),
            ],
        }),
        Payload::CodeBlock(code) => Some(StyleSignature {
            family: StyleFamily::CodeBlock,
            fields: vec![
                ("theme", StyleValue::DocumentTheme(code.theme)),
                (
                    "font_family",
                    StyleValue::OptionalFontFamily(code.font_family.as_deref().map(str::to_owned)),
                ),
                ("font_size", StyleValue::F32(q_f32(code.font_size))),
                ("line_height", StyleValue::F32(q_f32(code.line_height))),
                ("padding", StyleValue::F32(q_f32(code.padding))),
                ("fill", q_rgba(code.fill)),
                ("stroke", q_rgba(code.stroke)),
                ("corner_radius", StyleValue::F32(q_f32(code.corner_radius))),
            ],
        }),
        Payload::Markdown(md) => Some(StyleSignature {
            family: StyleFamily::Markdown,
            fields: vec![
                ("theme", StyleValue::DocumentTheme(md.theme)),
                (
                    "font_family",
                    StyleValue::OptionalFontFamily(md.font_family.as_deref().map(str::to_owned)),
                ),
                ("font_size", StyleValue::F32(q_f32(md.font_size))),
                ("line_height", StyleValue::F32(q_f32(md.line_height))),
                ("padding", StyleValue::F32(q_f32(md.padding))),
                ("fill", q_rgba(md.fill)),
                ("stroke", q_rgba(md.stroke)),
                ("corner_radius", StyleValue::F32(q_f32(md.corner_radius))),
                ("text_color", q_rgba(md.text_color)),
            ],
        }),
        Payload::Bookmark(bm) => Some(StyleSignature {
            family: StyleFamily::Bookmark,
            fields: vec![
                ("fill", q_rgba(bm.fill)),
                ("stroke", q_rgba(bm.stroke)),
                ("corner_radius", StyleValue::F32(q_f32(bm.corner_radius))),
                ("padding", StyleValue::F32(q_f32(bm.padding))),
                ("font_size", StyleValue::F32(q_f32(bm.font_size))),
                ("line_height", StyleValue::F32(q_f32(bm.line_height))),
                ("text_color", q_rgba(bm.text_color)),
            ],
        }),
        Payload::ComicGrid(grid) => Some(StyleSignature {
            family: StyleFamily::ComicGrid,
            fields: vec![
                ("fill", q_rgba(grid.fill)),
                ("stroke", q_rgba(grid.stroke)),
                ("border_width", StyleValue::F32(q_f32(grid.border_width))),
                ("corner_radius", StyleValue::F32(q_f32(grid.corner_radius))),
                ("gap", StyleValue::F32(q_f32(grid.gap))),
            ],
        }),
        Payload::Frame(frame) => Some(StyleSignature {
            family: StyleFamily::Frame,
            fields: vec![
                ("fill", q_rgba(frame.fill)),
                ("stroke", q_rgba(frame.stroke)),
                ("stroke_width", StyleValue::F32(q_f32(frame.stroke_width))),
                ("corner_radius", StyleValue::F32(q_f32(frame.corner_radius))),
                ("border_dashed", StyleValue::Bool(frame.border_dashed)),
                (
                    "dash_length",
                    StyleValue::F32(q_f32(frame.border_dash_length)),
                ),
                ("dash_gap", StyleValue::F32(q_f32(frame.border_dash_gap))),
            ],
        }),
        Payload::Svg(svg) => Some(StyleSignature {
            family: StyleFamily::Svg,
            fields: vec![
                ("preserve_colors", StyleValue::Bool(svg.preserve_colors)),
                ("color", q_rgba(svg.color)),
            ],
        }),
        Payload::Image(_)
        | Payload::AnimatedImage(_)
        | Payload::ColorPalette(_)
        | Payload::TodoList(_)
        | Payload::ScheduledTasks(_)
        | Payload::CopyFiles(_)
        | Payload::AsciiArtboard(_)
        | Payload::Group(_)
        | Payload::Node(_)
        | Payload::Flow(_)
        | Payload::PluginObject(_)
        | Payload::Placeholder(_) => None,
    }
}

/// Returns all object ids in `document` (in stack order, excluding `source_id`) whose style
/// signature matches `source_id`.
pub fn objects_sharing_style(
    document: &Document,
    source_id: ObjectId,
    fallback_path_fill: Rgba,
) -> Vec<ObjectId> {
    let Some(source_payload) = document.object_payload(source_id) else {
        return Vec::new();
    };
    let Some(source_sig) = style_signature(&source_payload, fallback_path_fill) else {
        return Vec::new();
    };
    document
        .stack_order()
        .into_iter()
        .filter(|id| *id != source_id)
        .filter(|id| {
            document
                .object_payload(*id)
                .and_then(|payload| style_signature(&payload, fallback_path_fill))
                .as_ref()
                == Some(&source_sig)
        })
        .collect()
}

/// Representative swatch color for an object in the "Select Same Style" submenu.
pub fn primary_style_fill(payload: &Payload, fallback_path_fill: Rgba) -> Rgba {
    match payload {
        Payload::Path(path) => {
            let fill = path
                .fill
                .as_ref()
                .map(Paint::representative_rgba)
                .unwrap_or(fallback_path_fill);
            let stroke = path.stroke.representative_rgba();
            if fill.a > 0.001 {
                fill
            } else if stroke.a > 0.001 {
                stroke
            } else {
                fill
            }
        }
        Payload::Text(text) => {
            if text.fill.a > 0.001 {
                text.fill
            } else {
                text.color
            }
        }
        Payload::CodeBlock(code) => code.fill,
        Payload::Markdown(md) => md.fill,
        Payload::Bookmark(bm) => {
            if bm.fill.a > 0.001 {
                bm.fill
            } else {
                bm.text_color
            }
        }
        Payload::Draw(draw) => draw.default_stroke,
        Payload::Line(line) => line.stroke,
        Payload::Flow(flow) => flow.stroke,
        Payload::ComicGrid(grid) => {
            if grid.fill.a > 0.001 {
                grid.fill
            } else {
                grid.stroke
            }
        }
        Payload::Frame(frame) => {
            if frame.fill.a > 0.001 {
                frame.fill
            } else {
                frame.stroke
            }
        }
        Payload::Svg(svg) => {
            if !svg.preserve_colors && svg.color.a > 0.001 {
                svg.color
            } else {
                Rgba::new(0.5, 0.5, 0.5, 1.0)
            }
        }
        Payload::Image(_)
        | Payload::AnimatedImage(_)
        | Payload::ColorPalette(_)
        | Payload::TodoList(_)
        | Payload::ScheduledTasks(_)
        | Payload::CopyFiles(_)
        | Payload::AsciiArtboard(_)
        | Payload::Group(_)
        | Payload::Node(_)
        | Payload::PluginObject(_)
        | Payload::Placeholder(_) => Rgba::new(0.5, 0.5, 0.5, 1.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::PathPoint;
    use crate::math::{Transform2D, Vec2};

    const FALLBACK_ACCENT: Rgba = Rgba::new(0.2, 0.5, 0.9, 1.0);
    const RED: Rgba = Rgba::new(1.0, 0.0, 0.0, 1.0);
    const GREEN: Rgba = Rgba::new(0.0, 1.0, 0.0, 1.0);
    const BLUE: Rgba = Rgba::new(0.0, 0.0, 1.0, 1.0);

    #[test]
    fn recent_styles_capture_and_apply_shapes_preserving_radius_across_ellipses() {
        let mut recent = RecentStyles::default();
        let mut rect = VectorPath::rectangle(100.0, 80.0, 14.0);
        rect.fill = Some(Paint::Solid(RED));
        rect.stroke = Paint::Solid(GREEN);
        rect.stroke_width = 3.0;
        rect.border_dashed = true;
        rect.border_dash_length = 9.0;
        rect.border_dash_gap = 5.0;

        recent.capture_from_payload(&Payload::Path(rect), FALLBACK_ACCENT);
        assert_eq!(recent.shapes.fill, Paint::Solid(RED));
        assert_eq!(recent.shapes.stroke, Paint::Solid(GREEN));
        assert_eq!(recent.shapes.border_width, 3.0);
        assert!(recent.shapes.border_dashed);
        assert_eq!(recent.shapes.border_dash_length, 9.0);
        assert_eq!(recent.shapes.border_dash_gap, 5.0);
        assert_eq!(recent.shapes.radius, 14.0);

        // Capturing an ellipse (no roundable corners) preserves the saved corner radius.
        let mut ellipse = VectorPath::ellipse(60.0, 60.0);
        ellipse.fill = Some(Paint::Solid(BLUE));
        recent.capture_from_payload(&Payload::Path(ellipse), FALLBACK_ACCENT);
        assert_eq!(recent.shapes.fill, Paint::Solid(BLUE));
        assert_eq!(recent.shapes.radius, 14.0);

        let mut next_rect = VectorPath::rectangle(40.0, 40.0, 0.0);
        recent.apply_to_path(&mut next_rect);
        assert_eq!(next_rect.fill, Some(Paint::Solid(BLUE)));
        assert_eq!(next_rect.corner_radius, 14.0);
        assert!(!next_rect.border_dashed);
    }

    #[test]
    fn recent_styles_open_path_keeps_transparent_fill_and_visible_stroke() {
        let mut recent = RecentStyles::default();
        recent.shapes.stroke = Paint::TRANSPARENT;
        recent.shapes.border_width = 0.0;

        let mut open = VectorPath::try_new(
            vec![
                PathPoint::corner(Vec2::ZERO),
                PathPoint::corner(Vec2::new(50.0, 0.0)),
            ],
            false,
        )
        .unwrap();
        recent.apply_to_path(&mut open);
        assert_eq!(open.fill, Some(Paint::TRANSPARENT));
        assert!(open.stroke_width >= 2.0);
        assert!(open.stroke.is_visible());
    }

    #[test]
    fn recent_styles_text_and_json_round_trip() {
        let mut recent = RecentStyles::default();
        let mut text = Text::new("Hi");
        text.set_all_color(RED);
        text.fill = GREEN;
        text.font_size = 36.0;
        text.line_height = 44.0;
        text.align = TextAlign::Center;
        text.set_all_weight(700.0);
        text.set_all_italic(true);
        text.set_all_strikethrough(true);
        recent.capture_from_payload(&Payload::Text(text), FALLBACK_ACCENT);

        let json = recent.to_json_pretty().unwrap();
        let decoded = RecentStyles::from_json(&json).unwrap();
        assert_eq!(decoded, recent);

        let mut target = Text::new("New");
        decoded.apply_to_text(&mut target);
        assert_eq!(target.color, RED);
        assert_eq!(target.fill, GREEN);
        assert_eq!(target.font_size, 36.0);
        assert_eq!(target.align, TextAlign::Center);
        assert_eq!(target.weight, 700.0);
        assert!(target.italic);
        assert!(target.strikethrough);
    }

    #[test]
    fn style_presets_add_newest_first_remove_and_round_trip() {
        let mut rect = VectorPath::rectangle(100.0, 80.0, 12.0);
        rect.fill = Some(Paint::Solid(RED));
        rect.stroke = Paint::Solid(GREEN);
        rect.stroke_width = 4.0;
        let payload = capture_preset_from_payload(&Payload::Path(rect), FALLBACK_ACCENT).unwrap();
        assert_eq!(payload.family(), StylePresetFamily::Shape);

        let mut presets = StylePresets::default();
        let id1 = presets.add(payload.clone());
        let id2 = presets.add(
            capture_preset_from_payload(&Payload::Text(Text::new("A")), FALLBACK_ACCENT).unwrap(),
        );
        assert_ne!(id1, id2);
        assert_eq!(presets.items[0].id, id2);
        assert_eq!(presets.items[1].id, id1);

        let json = presets.to_json_pretty().unwrap();
        let decoded = StylePresets::from_json(&json).unwrap();
        assert_eq!(decoded, presets);

        let mut target_path = Payload::Path(VectorPath::rectangle(50.0, 50.0, 0.0));
        assert!(apply_preset_to_payload(&mut target_path, &payload));
        let Payload::Path(applied) = target_path else {
            panic!("expected path");
        };
        assert_eq!(applied.fill, Some(Paint::Solid(RED)));
        assert_eq!(applied.stroke, Paint::Solid(GREEN));
        assert_eq!(applied.stroke_width, 4.0);
        assert_eq!(applied.corner_radius, 12.0);

        let mut target_text = Payload::Text(Text::new("Hello"));
        assert!(!apply_preset_to_payload(&mut target_text, &payload));

        assert!(presets.remove(&id1));
        assert!(!presets.remove(&id1));
        assert_eq!(presets.items.len(), 1);
    }

    #[test]
    fn swatch_look_matches_legacy_clamping_and_text_preview() {
        let mut rect = VectorPath::rectangle(40.0, 40.0, 50.0);
        rect.fill = Some(Paint::Solid(RED));
        rect.stroke = Paint::Solid(BLUE);
        rect.stroke_width = 12.0;
        let shape_preset =
            capture_preset_from_payload(&Payload::Path(rect), FALLBACK_ACCENT).unwrap();
        let look = preset_swatch_look(&shape_preset);
        assert_eq!(look.border_width, 4.0);
        assert_eq!(look.radius, 21.0);
        assert_eq!(look.text_color, None);

        let mut text = Text::new("Aa");
        text.color = GREEN;
        let text_preset =
            capture_preset_from_payload(&Payload::Text(text), FALLBACK_ACCENT).unwrap();
        let text_look = preset_swatch_look(&text_preset);
        assert_eq!(text_look.text_color, Some(GREEN));
    }

    #[test]
    fn copy_paste_style_same_and_cross_kind() {
        let mut text = Text::new("Title");
        text.fill = RED;
        text.stroke = GREEN;
        text.stroke_width = 3.0;
        text.corner_radius = 6.0;
        text.font_size = 32.0;
        text.set_all_color(BLUE);

        let clip = copy_style_from(&Payload::Text(text), FALLBACK_ACCENT).unwrap();
        let mut rect_target = Payload::Path(VectorPath::rectangle(80.0, 80.0, 0.0));
        assert!(apply_style_from_payload(&mut rect_target, clip.source()));
        let Payload::Path(rect) = rect_target else {
            panic!("expected path");
        };
        assert_eq!(rect.fill, Some(Paint::Solid(RED)));
        assert_eq!(rect.stroke, Paint::Solid(GREEN));
        assert_eq!(rect.stroke_width, 3.0);
        assert_eq!(rect.corner_radius, 6.0);

        let mut inner_text = Text::new("Other");
        inner_text.set_range_color(0..5, RED);
        let mut text_target = Payload::Text(inner_text);
        assert!(apply_style_from_payload(&mut text_target, clip.source()));
        let Payload::Text(applied_text) = text_target else {
            panic!("expected text");
        };
        assert_eq!(applied_text.color, BLUE);
        assert!(applied_text.spans.is_empty());
        assert_eq!(applied_text.font_size, 32.0);
    }

    #[test]
    fn style_signature_and_objects_sharing_style_match_accurately() {
        let mut doc = Document::new();
        let mut a = VectorPath::rectangle(100.0, 80.0, 8.0);
        a.fill = Some(Paint::Solid(RED));
        let mut b = VectorPath::rectangle(200.0, 120.0, 8.0);
        b.fill = Some(Paint::Solid(RED));
        let mut c = VectorPath::rectangle(50.0, 50.0, 12.0);
        c.fill = Some(Paint::Solid(RED));
        let d = VectorPath::rectangle(40.0, 40.0, 0.0); // implicit fallback fill

        let id_a = doc.add_path("A", a, Transform2D::IDENTITY, None).unwrap();
        let id_b = doc.add_path("B", b, Transform2D::IDENTITY, None).unwrap();
        let _id_c = doc.add_path("C", c, Transform2D::IDENTITY, None).unwrap();
        let _id_d = doc.add_path("D", d, Transform2D::IDENTITY, None).unwrap();

        let matches = objects_sharing_style(&doc, id_a, FALLBACK_ACCENT);
        assert_eq!(matches, vec![id_b]);
    }

    #[test]
    fn draw_supports_recent_style_presets_copy_paste_and_same_style() {
        use crate::data::DrawStroke;

        let (mut draw_a, t_a) = Draw::from_stroke(DrawStroke {
            points: vec![Vec2::new(0.0, 0.0), Vec2::new(30.0, 15.0)],
            color: RED,
            width: 5.0,
            dashed: true,
            dash_length: 9.0,
            dash_gap: 4.0,
        })
        .unwrap();
        let (draw_b, t_b) = Draw::from_stroke(DrawStroke {
            points: vec![Vec2::new(10.0, 10.0), Vec2::new(40.0, 20.0)],
            color: BLUE,
            width: 2.0,
            dashed: false,
            dash_length: 6.0,
            dash_gap: 6.0,
        })
        .unwrap();

        let mut recent = RecentStyles::default();
        recent.capture_from_payload(&Payload::Draw(draw_a.clone()), FALLBACK_ACCENT);
        assert_eq!(recent.draw_line.stroke, RED);
        assert_eq!(recent.draw_line.stroke_width, 5.0);
        assert!(recent.draw_line.stroke_dashed);
        assert_eq!(recent.draw_line.stroke_dash_length, 9.0);
        assert_eq!(recent.draw_line.stroke_dash_gap, 4.0);

        let preset =
            capture_preset_from_payload(&Payload::Draw(draw_a.clone()), FALLBACK_ACCENT).unwrap();
        assert_eq!(preset.family(), StylePresetFamily::Line);
        let mut target_b = Payload::Draw(draw_b.clone());
        assert!(apply_preset_to_payload(&mut target_b, &preset));
        let Payload::Draw(applied_b) = target_b else {
            panic!("expected draw");
        };
        assert_eq!(applied_b.default_stroke, RED);
        assert_eq!(applied_b.strokes[0].color, RED);
        assert_eq!(applied_b.strokes[0].width, 5.0);
        assert!(applied_b.strokes[0].dashed);

        let clip = copy_style_from(&Payload::Draw(draw_a.clone()), FALLBACK_ACCENT).unwrap();
        let mut target_rect = Payload::Path(VectorPath::rectangle(40.0, 40.0, 0.0));
        assert!(apply_style_from_payload(&mut target_rect, clip.source()));
        let Payload::Path(rect) = target_rect else {
            panic!("expected path");
        };
        assert_eq!(rect.stroke, Paint::Solid(RED));
        assert_eq!(rect.stroke_width, 5.0);
        assert!(rect.border_dashed);

        draw_a.set_stroke_color(GREEN);
        let mut draw_a2 = draw_a.clone();
        draw_a2.strokes[0].points.push(Vec2::new(50.0, 50.0));
        let mut doc = Document::new();
        let id_a = doc
            .add_draw(
                "Draw A",
                draw_a,
                Transform2D {
                    translation: t_a,
                    ..Transform2D::IDENTITY
                },
                None,
            )
            .unwrap();
        let id_a2 = doc
            .add_draw(
                "Draw A2",
                draw_a2,
                Transform2D {
                    translation: t_a,
                    ..Transform2D::IDENTITY
                },
                None,
            )
            .unwrap();
        let _id_b = doc
            .add_draw(
                "Draw B",
                draw_b,
                Transform2D {
                    translation: t_b,
                    ..Transform2D::IDENTITY
                },
                None,
            )
            .unwrap();
        assert_eq!(
            objects_sharing_style(&doc, id_a, FALLBACK_ACCENT),
            vec![id_a2]
        );
    }

    #[test]
    fn line_and_arrow_support_recent_styles_unified_presets_clipboard_and_same_style() {
        let (mut plain_a, t_a) = Line::from_endpoints(Vec2::ZERO, Vec2::new(100.0, 0.0), RED, 3.0);
        plain_a.stroke_dashed = true;
        plain_a.stroke_dash_length = 10.0;
        plain_a.stroke_dash_gap = 4.0;

        let (mut arrow_a, t_b) = Line::from_endpoints(Vec2::ZERO, Vec2::new(0.0, 80.0), BLUE, 4.0);
        arrow_a.arrow_end = true;
        arrow_a.arrow_size_ratio = 8.0;

        // RecentStyles separates plain Line (draw_line) from Arrow (arrow).
        let mut recent = RecentStyles::default();
        recent.capture_from_payload(&Payload::Line(plain_a.clone()), FALLBACK_ACCENT);
        assert_eq!(recent.draw_line.stroke, RED);
        assert_eq!(recent.draw_line.stroke_width, 3.0);
        assert!(recent.draw_line.stroke_dashed);
        recent.capture_from_payload(&Payload::Line(arrow_a.clone()), FALLBACK_ACCENT);
        assert_eq!(recent.arrow.stroke, BLUE);
        assert_eq!(recent.arrow.arrow_size_ratio, 8.0);
        assert!(recent.arrow.arrow_end);

        let (mut fresh_plain, _) =
            Line::from_endpoints(Vec2::ZERO, Vec2::new(50.0, 0.0), Rgba::BLACK, 1.0);
        recent.apply_to_line(&mut fresh_plain, false);
        assert_eq!(fresh_plain.stroke, RED);
        assert!(!fresh_plain.arrow_start && !fresh_plain.arrow_end);

        let (mut fresh_arrow, _) =
            Line::from_endpoints(Vec2::ZERO, Vec2::new(50.0, 0.0), Rgba::BLACK, 1.0);
        recent.apply_to_line(&mut fresh_arrow, true);
        assert_eq!(fresh_arrow.stroke, BLUE);
        assert!(fresh_arrow.arrow_end);
        assert_eq!(fresh_arrow.arrow_size_ratio, 8.0);

        // Unified StylePresetFamily::Line: plain Line preset clears arrowheads on an Arrow,
        // and Arrow preset sets arrowheads on a plain Line.
        let plain_preset =
            capture_preset_from_payload(&Payload::Line(plain_a.clone()), FALLBACK_ACCENT).unwrap();
        let arrow_preset =
            capture_preset_from_payload(&Payload::Line(arrow_a.clone()), FALLBACK_ACCENT).unwrap();
        assert_eq!(plain_preset.family(), StylePresetFamily::Line);
        assert_eq!(arrow_preset.family(), StylePresetFamily::Line);

        let mut target = Payload::Line(arrow_a.clone());
        assert!(apply_preset_to_payload(&mut target, &plain_preset));
        let Payload::Line(after_plain) = target else {
            panic!("expected line");
        };
        assert_eq!(after_plain.stroke, RED);
        assert!(!after_plain.arrow_start && !after_plain.arrow_end);

        let mut target2 = Payload::Line(plain_a.clone());
        assert!(apply_preset_to_payload(&mut target2, &arrow_preset));
        let Payload::Line(after_arrow) = target2 else {
            panic!("expected line");
        };
        assert_eq!(after_arrow.stroke, BLUE);
        assert!(after_arrow.arrow_end);
        assert_eq!(after_arrow.arrow_size_ratio, 8.0);

        // Copy/paste style works across Line and Draw.
        let clip = copy_style_from(&Payload::Line(plain_a.clone()), FALLBACK_ACCENT).unwrap();
        let (draw_target_init, _) = Draw::from_stroke(crate::data::DrawStroke {
            points: vec![Vec2::ZERO, Vec2::new(20.0, 20.0)],
            color: GREEN,
            width: 1.0,
            dashed: false,
            dash_length: 6.0,
            dash_gap: 6.0,
        })
        .unwrap();
        let mut draw_target = Payload::Draw(draw_target_init);
        assert!(apply_style_from_payload(&mut draw_target, clip.source()));
        let Payload::Draw(applied_draw) = draw_target else {
            panic!("expected draw");
        };
        assert_eq!(applied_draw.default_stroke, RED);
        assert!(applied_draw.default_dashed);

        // Same-style matching distinguishes plain Line vs Arrow.
        let mut doc = Document::new();
        let id_a = doc
            .add_line(
                "Line A",
                plain_a.clone(),
                Transform2D {
                    translation: t_a,
                    ..Transform2D::IDENTITY
                },
                None,
            )
            .unwrap();
        let id_a2 = doc
            .add_line("Line A2", plain_a, Transform2D::IDENTITY, None)
            .unwrap();
        let _id_b = doc
            .add_line(
                "Arrow B",
                arrow_a,
                Transform2D {
                    translation: t_b,
                    ..Transform2D::IDENTITY
                },
                None,
            )
            .unwrap();
        assert_eq!(
            objects_sharing_style(&doc, id_a, FALLBACK_ACCENT),
            vec![id_a2]
        );
    }

    #[test]
    fn bookmark_supports_copy_paste_style_and_same_style_matching() {
        use crate::data::Bookmark;

        let mut bm_a = Bookmark::new("A", RED, BLUE);
        bm_a.stroke = GREEN;
        bm_a.corner_radius = 12.0;
        bm_a.padding = 14.0;
        bm_a.set_font_size(18.0);

        let bm_b = Bookmark::new("Different Label", GREEN, RED);
        let bm_c = Bookmark::new("Matching Style", RED, BLUE);
        let mut bm_c_styled = bm_c.clone();
        bm_c_styled.stroke = GREEN;
        bm_c_styled.corner_radius = 12.0;
        bm_c_styled.padding = 14.0;
        bm_c_styled.set_font_size(18.0);

        let clip = copy_style_from(&Payload::Bookmark(bm_a.clone()), FALLBACK_ACCENT).unwrap();
        let mut target = Payload::Bookmark(bm_b);
        assert!(apply_style_from_payload(&mut target, clip.source()));
        let Payload::Bookmark(applied) = target else {
            panic!("expected bookmark");
        };
        assert_eq!(applied.fill, RED);
        assert_eq!(applied.stroke, GREEN);
        assert_eq!(applied.text_color, BLUE);
        assert_eq!(applied.corner_radius, 12.0);
        assert_eq!(applied.padding, 14.0);
        assert_eq!(applied.font_size, 18.0);

        let mut doc = Document::new();
        let id_a = doc
            .add_bookmark("A", bm_a, Transform2D::IDENTITY, None)
            .unwrap();
        let id_c = doc
            .add_bookmark("C", bm_c_styled, Transform2D::IDENTITY, None)
            .unwrap();
        let _id_other = doc
            .add_bookmark(
                "Other",
                Bookmark::new("Other", BLUE, RED),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        assert_eq!(
            objects_sharing_style(&doc, id_a, FALLBACK_ACCENT),
            vec![id_c]
        );
    }

    #[test]
    fn flow_supports_recent_style_and_line_presets() {
        use crate::data::{Flow, FlowEnd};

        let mut flow_a = Flow::new(
            FlowEnd::Canvas(Vec2::ZERO),
            FlowEnd::Canvas(Vec2::new(100.0, 0.0)),
        );
        flow_a.stroke = RED;
        flow_a.set_stroke_width(4.0);
        flow_a.stroke_dashed = true;
        flow_a.stroke_dash_length = 9.0;
        flow_a.stroke_dash_gap = 5.0;
        flow_a.arrow_start = true;
        flow_a.arrow_end = false;
        flow_a.set_arrow_size_ratio(7.5);

        let mut recent = RecentStyles::default();
        recent.capture_from_payload(&Payload::Flow(flow_a.clone()), FALLBACK_ACCENT);
        assert_eq!(recent.flow.stroke, RED);
        assert_eq!(recent.flow.stroke_width, 4.0);
        assert!(recent.flow.arrow_start);
        assert!(!recent.flow.arrow_end);

        let mut fresh = Flow::new(
            FlowEnd::Canvas(Vec2::ZERO),
            FlowEnd::Canvas(Vec2::new(50.0, 50.0)),
        );
        recent.apply_to_flow(&mut fresh);
        assert_eq!(fresh.stroke, RED);
        assert_eq!(fresh.stroke_width, 4.0);
        assert!(fresh.stroke_dashed);
        assert_eq!(fresh.stroke_dash_length, 9.0);
        assert_eq!(fresh.stroke_dash_gap, 5.0);
        assert!(fresh.arrow_start);
        assert!(!fresh.arrow_end);
        assert_eq!(fresh.arrow_size_ratio, 7.5);

        assert_eq!(
            preset_family_for_payload(&Payload::Flow(flow_a.clone())),
            Some(StylePresetFamily::Line)
        );
        let preset =
            capture_preset_from_payload(&Payload::Flow(flow_a.clone()), FALLBACK_ACCENT).unwrap();
        let mut target = Payload::Flow(Flow::new(
            FlowEnd::Canvas(Vec2::ZERO),
            FlowEnd::Canvas(Vec2::new(20.0, 0.0)),
        ));
        assert!(apply_preset_to_payload(&mut target, &preset));
        let Payload::Flow(applied) = target else {
            panic!("expected flow");
        };
        assert_eq!(applied.stroke, RED);
        assert_eq!(applied.stroke_width, 4.0);
        assert!(applied.arrow_start);
        assert!(!applied.arrow_end);
        assert_eq!(applied.arrow_size_ratio, 7.5);
    }

    #[test]
    fn gradient_styles_round_trip_legacy_compat_and_signature_matching() {
        let lin_a = Paint::Linear(crate::LinearGradient::from_angle(
            45.0,
            vec![
                crate::GradientStop::new(0.0, RED),
                crate::GradientStop::new(1.0, BLUE),
            ],
        ));
        let lin_b = Paint::Linear(crate::LinearGradient::from_angle(
            135.0,
            vec![
                crate::GradientStop::new(0.0, RED),
                crate::GradientStop::new(1.0, BLUE),
            ],
        ));

        // Legacy solid RecentStyles JSON loads cleanly into Paint::Solid.
        let legacy_recent = r#"{
            "shapes": {
                "fill": { "r": 0.9, "g": 0.3, "b": 0.2, "a": 1.0 },
                "stroke": { "r": 0.1, "g": 0.1, "b": 0.1, "a": 1.0 },
                "border_width": 2.0,
                "radius": 6.0,
                "polygon_sides": 6
            }
        }"#;
        let parsed = RecentStyles::from_json(legacy_recent).unwrap();
        assert_eq!(
            parsed.shapes.fill,
            Paint::Solid(Rgba::new(0.9, 0.3, 0.2, 1.0))
        );

        // Gradient RecentStyles + StylePresets JSON round-trip.
        let mut rect = VectorPath::rectangle(100.0, 60.0, 8.0);
        rect.fill = Some(lin_a.clone());
        rect.stroke = lin_b.clone();
        rect.stroke_width = 3.0;
        let mut recent = RecentStyles::default();
        recent.capture_from_payload(&Payload::Path(rect.clone()), FALLBACK_ACCENT);
        let decoded_recent = RecentStyles::from_json(&recent.to_json_pretty().unwrap()).unwrap();
        assert_eq!(decoded_recent.shapes.fill, lin_a);
        assert_eq!(decoded_recent.shapes.stroke, lin_b);

        // StyleClipboard encodes/decodes gradient path and falls back to solid on Text target.
        let clip = copy_style_from(&Payload::Path(rect.clone()), FALLBACK_ACCENT).unwrap();
        let clip_json = clip.encode_json().unwrap();
        let clip2 = StyleClipboard::decode_json(&clip_json).unwrap();
        let mut dst_path = Payload::Path(VectorPath::rectangle(40.0, 40.0, 0.0));
        assert!(apply_style_from_payload(&mut dst_path, clip2.source()));
        let Payload::Path(applied_path) = dst_path else {
            panic!("expected path");
        };
        assert_eq!(applied_path.fill, Some(lin_a.clone()));
        assert_eq!(applied_path.stroke, lin_b.clone());

        let mut dst_text = Payload::Text(Text::new("Hi"));
        assert!(apply_style_from_payload(&mut dst_text, clip2.source()));
        let Payload::Text(applied_text) = dst_text else {
            panic!("expected text");
        };
        assert_eq!(applied_text.fill, RED);

        // style_signature distinguishes different gradients and matches identical ones.
        let mut doc = Document::new();
        let mut p1 = VectorPath::rectangle(50.0, 50.0, 0.0);
        p1.fill = Some(lin_a.clone());
        let mut p2 = VectorPath::rectangle(80.0, 40.0, 0.0);
        p2.fill = Some(lin_a);
        let mut p3 = VectorPath::rectangle(50.0, 50.0, 0.0);
        p3.fill = Some(lin_b);
        let mut p4 = VectorPath::rectangle(50.0, 50.0, 0.0);
        p4.fill = Some(Paint::Solid(RED));
        let id1 = doc.add_path("P1", p1, Transform2D::IDENTITY, None).unwrap();
        let id2 = doc.add_path("P2", p2, Transform2D::IDENTITY, None).unwrap();
        let _id3 = doc.add_path("P3", p3, Transform2D::IDENTITY, None).unwrap();
        let _id4 = doc.add_path("P4", p4, Transform2D::IDENTITY, None).unwrap();
        assert_eq!(objects_sharing_style(&doc, id1, FALLBACK_ACCENT), vec![id2]);
    }
}
