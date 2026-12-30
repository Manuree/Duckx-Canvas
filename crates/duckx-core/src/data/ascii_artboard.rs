//! Ascii Artboard payload and grid drawing engine.
//!
//! Stores a fixed-size character grid (`grid_width * grid_height`) inside `Arc<Vec<char>>`
//! for O(1) history snapshots and O(1) cell indexing. Box-drawing glyphs merge their
//! 4-directional connectivity at intersections (`─ │ ┌ ┐ └ ┘ ├ ┤ ┬ ┴ ┼` and Heavy/Double/Rounded
//! equivalents) so overlapping lines, rectangles, tables, and trees form clean junctions.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::data::DocumentTheme;
use crate::data::ascii_scene::{AsciiLayer, AsciiLayerKind, composite_layers};
use crate::math::Vec2;

/// Box-drawing line style used by rectangle, table, tree, and line tools on an [`AsciiArtboard`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AsciiBoxStyle {
    #[default]
    Light,
    Heavy,
    Double,
    Rounded,
    Dashed,
    Ascii,
}

impl AsciiBoxStyle {
    pub const ALL: [Self; 6] = [
        Self::Light,
        Self::Heavy,
        Self::Double,
        Self::Rounded,
        Self::Dashed,
        Self::Ascii,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Heavy => "Heavy",
            Self::Double => "Double",
            Self::Rounded => "Rounded",
            Self::Dashed => "Dashed",
            Self::Ascii => "ASCII",
        }
    }

    pub fn preview(self) -> &'static str {
        match self {
            Self::Light => "┌─┐",
            Self::Heavy => "┏━┓",
            Self::Double => "╔═╗",
            Self::Rounded => "╭─╮",
            Self::Dashed => "┌╌┐",
            Self::Ascii => "+-+",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Heavy => "heavy",
            Self::Double => "double",
            Self::Rounded => "rounded",
            Self::Dashed => "dashed",
            Self::Ascii => "ascii",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "heavy" => Self::Heavy,
            "double" => Self::Double,
            "rounded" => Self::Rounded,
            "dashed" => Self::Dashed,
            "ascii" | "plain" => Self::Ascii,
            _ => Self::Light,
        }
    }
}

/// Export / copy format for an [`AsciiArtboard`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AsciiExportFormat {
    #[default]
    Raw,
    Markdown,
    PowerShell,
    Bash,
    CommentSlash,
    CommentHash,
    HtmlPre,
    ReactComponent,
}

impl AsciiExportFormat {
    pub const ALL: [Self; 8] = [
        Self::Raw,
        Self::Markdown,
        Self::PowerShell,
        Self::Bash,
        Self::CommentSlash,
        Self::CommentHash,
        Self::HtmlPre,
        Self::ReactComponent,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Raw => "Plain Text",
            Self::Markdown => "Markdown Code Block",
            Self::PowerShell => "PowerShell Snippet",
            Self::Bash => "Bash Here-Doc",
            Self::CommentSlash => "Code Comment (//)",
            Self::CommentHash => "Code Comment (#)",
            Self::HtmlPre => "HTML <pre>",
            Self::ReactComponent => "React Component",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Raw => "copy",
            Self::Markdown => "markdown",
            Self::PowerShell => "terminal",
            Self::Bash => "terminal",
            Self::CommentSlash => "code",
            Self::CommentHash => "code",
            Self::HtmlPre => "file-code",
            Self::ReactComponent => "brand-react",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Raw => "raw",
            Self::Markdown => "markdown",
            Self::PowerShell => "powershell",
            Self::Bash => "bash",
            Self::CommentSlash => "comment_slash",
            Self::CommentHash => "comment_hash",
            Self::HtmlPre => "html_pre",
            Self::ReactComponent => "react_component",
        }
    }
}

/// Self-contained monospaced character artboard card on the canvas.
#[derive(Clone, Debug, PartialEq)]
pub struct AsciiArtboard {
    pub title: Arc<str>,
    pub grid_width: usize,
    pub grid_height: usize,
    pub cell_width: f32,
    pub cell_height: f32,
    pub cells: Arc<Vec<char>>,
    pub primary_char: char,
    pub secondary_char: char,
    pub font_size: f32,
    pub header_height: f32,
    pub border_width: f32,
    pub corner_radius: f32,
    pub theme: DocumentTheme,
    pub show_grid: bool,
    pub layers: Vec<AsciiLayer>,
    pub next_layer_id: u32,
}

impl Default for AsciiArtboard {
    fn default() -> Self {
        Self::new()
    }
}

impl AsciiArtboard {
    pub const DEFAULT_TITLE: &'static str = "Ascii Artboard";
    pub const DEFAULT_GRID_WIDTH: usize = 40;
    pub const DEFAULT_GRID_HEIGHT: usize = 24;
    pub const MAX_GRID_DIM: usize = 400;
    pub const DEFAULT_CELL_W: f32 = 10.0;
    pub const DEFAULT_CELL_H: f32 = 17.0;
    pub const DEFAULT_FONT_SIZE: f32 = 17.0;
    pub const MIN_FONT_SIZE: f32 = 8.0;
    pub const MAX_FONT_SIZE: f32 = 128.0;
    pub const DEFAULT_HEADER_HEIGHT: f32 = 28.0;
    pub const DEFAULT_FRAME_PADDING: f32 = 4.0;
    pub const DEFAULT_BORDER_WIDTH: f32 = 1.0;
    pub const DEFAULT_CORNER_RADIUS: f32 = 10.0;

    /// Creates a new blank 40×24 Ascii Artboard with Light theme (matching legacy defaults).
    pub fn new() -> Self {
        let w = Self::DEFAULT_GRID_WIDTH;
        let h = Self::DEFAULT_GRID_HEIGHT;
        Self {
            title: Arc::from(Self::DEFAULT_TITLE),
            grid_width: w,
            grid_height: h,
            cell_width: Self::DEFAULT_CELL_W,
            cell_height: Self::DEFAULT_CELL_H,
            cells: Arc::new(vec![' '; w * h]),
            primary_char: '+',
            secondary_char: '.',
            font_size: Self::DEFAULT_FONT_SIZE,
            header_height: Self::DEFAULT_HEADER_HEIGHT,
            border_width: Self::DEFAULT_BORDER_WIDTH,
            corner_radius: Self::DEFAULT_CORNER_RADIUS,
            theme: DocumentTheme::Light,
            show_grid: true,
            layers: Vec::new(),
            next_layer_id: 1,
        }
    }

    /// Re-composites `cells` from `layers` when the artboard has any layers.
    pub fn recompute_cells(&mut self) {
        if !self.layers.is_empty() {
            composite_layers(self);
        }
    }

    /// Promotes existing non-empty hand-drawn `cells` into a `"Background"` Paint layer
    /// before adding the first scene layer so nothing is lost.
    pub fn ensure_legacy_paint_layer(&mut self) {
        if !self.layers.is_empty() || !self.cells.iter().any(|&c| c != ' ') {
            return;
        }
        let id = self.next_layer_id.max(1);
        self.next_layer_id = id + 1;
        self.layers.push(AsciiLayer {
            id,
            name: "Background".to_string(),
            visible: true,
            locked: false,
            kind: AsciiLayerKind::Paint {
                width: self.grid_width,
                height: self.grid_height,
                content: self.content_string(),
            },
        });
    }

    /// Adds a new scene layer on top, promoting legacy cells if needed, and re-composites.
    pub fn add_layer(&mut self, name: impl Into<String>, kind: AsciiLayerKind) -> u32 {
        self.ensure_legacy_paint_layer();
        let id = self.next_layer_id.max(1);
        self.next_layer_id = id + 1;
        self.layers.push(AsciiLayer {
            id,
            name: name.into(),
            visible: true,
            locked: false,
            kind,
        });
        self.recompute_cells();
        id
    }

    pub fn layer(&self, id: u32) -> Option<&AsciiLayer> {
        self.layers.iter().find(|l| l.id == id)
    }

    pub fn layer_mut(&mut self, id: u32) -> Option<&mut AsciiLayer> {
        self.layers.iter_mut().find(|l| l.id == id)
    }

    pub fn remove_layer(&mut self, id: u32) -> bool {
        let Some(idx) = self.layers.iter().position(|l| l.id == id) else {
            return false;
        };
        self.layers.remove(idx);
        if self.layers.is_empty() {
            self.cells = Arc::new(vec![' '; self.grid_width * self.grid_height]);
        } else {
            self.recompute_cells();
        }
        true
    }

    pub fn duplicate_layer(&mut self, id: u32, dx: i32, dy: i32) -> Option<u32> {
        let src = self.layer(id)?.clone();
        let new_id = self.next_layer_id.max(1);
        self.next_layer_id = new_id + 1;
        let mut copy = src;
        copy.id = new_id;
        copy.name = format!("{} copy", copy.name);
        copy.locked = false;
        copy.translate(dx, dy);
        self.layers.push(copy);
        self.recompute_cells();
        Some(new_id)
    }

    /// Shifts a layer's z-order by `delta` (`+1` forward, `-1` backward).
    pub fn move_layer_z(&mut self, id: u32, delta: isize) -> bool {
        let Some(idx) = self.layers.iter().position(|l| l.id == id) else {
            return false;
        };
        let target = (idx as isize + delta).clamp(0, self.layers.len().saturating_sub(1) as isize)
            as usize;
        self.reorder_layer(id, target)
    }

    pub fn reorder_layer(&mut self, id: u32, to_index: usize) -> bool {
        let Some(from) = self.layers.iter().position(|l| l.id == id) else {
            return false;
        };
        let to = to_index.min(self.layers.len().saturating_sub(1));
        if from == to {
            return false;
        }
        let layer = self.layers.remove(from);
        self.layers.insert(to, layer);
        self.recompute_cells();
        true
    }

    /// Hit-tests topmost visible, unlocked layer at grid cell `(gx, gy)`.
    pub fn hit_test_layer(&self, gx: i32, gy: i32) -> Option<u32> {
        self.layers
            .iter()
            .rev()
            .find(|l| l.hit_test(gx, gy))
            .map(|l| l.id)
    }

    /// Returns IDs of all visible, unlocked layers intersecting the inclusive cell rect.
    pub fn layers_in_rect(&self, min_x: i32, min_y: i32, max_x: i32, max_y: i32) -> Vec<u32> {
        let (x0, x1) = (min_x.min(max_x), min_x.max(max_x));
        let (y0, y1) = (min_y.min(max_y), min_y.max(max_y));
        self.layers
            .iter()
            .filter(|l| l.intersects_rect(x0, y0, x1, y1))
            .map(|l| l.id)
            .collect()
    }

    /// Flattens all visible layers into raw `cells` and clears `layers`.
    pub fn flatten_layers(&mut self) -> bool {
        if self.layers.is_empty() {
            return false;
        }
        self.recompute_cells();
        self.layers.clear();
        true
    }

    /// Ensures there is an unlocked visible `Paint` layer and returns its id.
    pub fn ensure_paint_layer_mut(&mut self, preferred_id: Option<u32>) -> u32 {
        if let Some(pid) = preferred_id
            && let Some(l) = self.layer(pid)
            && l.visible
            && !l.locked
            && matches!(l.kind, AsciiLayerKind::Paint { .. })
        {
            return pid;
        }
        if let Some(l) = self
            .layers
            .iter()
            .rev()
            .find(|l| l.visible && !l.locked && matches!(l.kind, AsciiLayerKind::Paint { .. }))
        {
            return l.id;
        }
        let content = vec![' '; self.grid_width * self.grid_height]
            .into_iter()
            .collect();
        self.add_layer(
            "Paint",
            AsciiLayerKind::Paint {
                width: self.grid_width,
                height: self.grid_height,
                content,
            },
        )
    }

    /// Sets a single character inside a `Paint` layer and re-composites.
    pub fn paint_layer_set_char(&mut self, layer_id: u32, x: usize, y: usize, ch: char) -> bool {
        let Some(layer) = self.layer_mut(layer_id) else {
            return false;
        };
        let AsciiLayerKind::Paint {
            width,
            height,
            content,
        } = &mut layer.kind
        else {
            return false;
        };
        if x >= *width || y >= *height {
            return false;
        }
        let mut chars: Vec<char> = content.chars().collect();
        let expected = *width * *height;
        if chars.len() != expected {
            chars.resize(expected, ' ');
        }
        let idx = y * *width + x;
        if chars[idx] == ch {
            return false;
        }
        chars[idx] = ch;
        *content = chars.into_iter().collect();
        self.recompute_cells();
        true
    }

    /// Creates a new Ascii Artboard sized to fit `(width, height)` in world units.
    pub fn with_frame_size(width: f32, height: f32) -> Self {
        let mut board = Self::new();
        board.set_frame_size(width, height);
        board
    }

    /// Default outer size in world units (`402 × 442` before font-metric sync).
    pub fn default_size() -> Vec2 {
        Self::new().size()
    }

    /// Frame padding around the title pill and inner grid well (`FrameTier::Medium`).
    pub fn frame_padding(&self) -> f32 {
        (Self::DEFAULT_FRAME_PADDING * (self.header_height / Self::DEFAULT_HEADER_HEIGHT))
            .clamp(1.0, 64.0)
    }

    /// Outer frame size in world units derived from grid dimensions, cell metrics, header, and border.
    pub fn size(&self) -> Vec2 {
        let border = self.border_width.max(0.5);
        let pad = self.frame_padding();
        let chrome_w = (border + pad + border) * 2.0;
        let chrome_h = self.header_height.max(1.0) + (border + pad) * 2.0 + pad + border * 2.0;
        Vec2::new(
            self.cell_width.max(1.0) * self.grid_width.max(1) as f32 + chrome_w,
            self.cell_height.max(1.0) * self.grid_height.max(1) as f32 + chrome_h,
        )
    }

    /// Builds a normalized `grid_width * grid_height` cell buffer from a flat serialized string.
    pub fn from_content(grid_width: usize, grid_height: usize, content: &str) -> Vec<char> {
        let w = grid_width.clamp(1, Self::MAX_GRID_DIM);
        let h = grid_height.clamp(1, Self::MAX_GRID_DIM);
        let expected = w * h;
        let mut chars: Vec<char> = content.chars().take(expected).collect();
        if chars.len() < expected {
            chars.resize(expected, ' ');
        }
        chars
    }

    /// Serializes the flat cell grid into a `String`.
    pub fn content_string(&self) -> String {
        self.cells.iter().collect()
    }

    fn ensure_cells_len(&mut self) {
        let expected = self.grid_width * self.grid_height;
        if self.cells.len() != expected {
            let mut next = vec![' '; expected];
            let copy_len = expected.min(self.cells.len());
            next[..copy_len].copy_from_slice(&self.cells[..copy_len]);
            self.cells = Arc::new(next);
        }
    }

    /// Returns the character at `(x, y)`, or `' '` when out of bounds.
    pub fn char_at(&self, x: usize, y: usize) -> char {
        if x >= self.grid_width || y >= self.grid_height {
            return ' ';
        }
        self.cells
            .get(y * self.grid_width + x)
            .copied()
            .unwrap_or(' ')
    }

    /// Sets a single cell `(x, y)` to `ch`. Returns `true` if the cell changed.
    pub fn set_char(&mut self, x: usize, y: usize, ch: char) -> bool {
        if x >= self.grid_width || y >= self.grid_height {
            return false;
        }
        self.ensure_cells_len();
        let idx = y * self.grid_width + x;
        if self.cells[idx] == ch {
            return false;
        }
        Arc::make_mut(&mut self.cells)[idx] = ch;
        true
    }

    /// Resizes the grid to `(new_w, new_h)` (`1..=MAX_GRID_DIM`), preserving top-left cells.
    pub fn resize_grid(&mut self, new_w: usize, new_h: usize) {
        let new_w = new_w.clamp(1, Self::MAX_GRID_DIM);
        let new_h = new_h.clamp(1, Self::MAX_GRID_DIM);
        if new_w == self.grid_width
            && new_h == self.grid_height
            && self.cells.len() == new_w * new_h
        {
            return;
        }
        if !self.layers.is_empty() {
            self.grid_width = new_w;
            self.grid_height = new_h;
            self.recompute_cells();
            return;
        }
        let old_w = self.grid_width;
        let old_h = self.grid_height;
        let mut dst = vec![' '; new_w * new_h];
        for y in 0..new_h.min(old_h) {
            for x in 0..new_w.min(old_w) {
                if let Some(&ch) = self.cells.get(y * old_w + x) {
                    dst[y * new_w + x] = ch;
                }
            }
        }
        self.grid_width = new_w;
        self.grid_height = new_h;
        self.cells = Arc::new(dst);
    }

    /// Updates grid dimensions to best fit outer world bounds `(width, height)`.
    pub fn set_frame_size(&mut self, width: f32, height: f32) {
        let border = self.border_width.max(0.5);
        let pad = self.frame_padding();
        let chrome_w = (border + pad + border) * 2.0;
        let chrome_h = self.header_height.max(1.0) + (border + pad) * 2.0 + pad + border * 2.0;
        let cw = self.cell_width.max(1.0);
        let ch = self.cell_height.max(1.0);
        let avail_w = (width - chrome_w).max(cw);
        let avail_h = (height - chrome_h).max(ch);
        let new_w = (avail_w / cw).round().clamp(1.0, Self::MAX_GRID_DIM as f32) as usize;
        let new_h = (avail_h / ch).round().clamp(1.0, Self::MAX_GRID_DIM as f32) as usize;
        self.resize_grid(new_w, new_h);
    }

    /// Proportionally scales typography, cell size, header, border, and corner radius.
    pub fn scale_metrics(&mut self, factor: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let old_font = self.font_size.max(1.0);
        let next_font = (old_font * factor).clamp(Self::MIN_FONT_SIZE, Self::MAX_FONT_SIZE);
        let font_ratio = next_font / old_font;
        self.font_size = next_font;
        self.cell_width = (self.cell_width * font_ratio).max(1.0);
        self.cell_height = (self.cell_height * font_ratio).max(1.0);
        self.header_height = (self.header_height * factor).clamp(16.0, 256.0);
        self.border_width = (self.border_width * factor).clamp(0.5, 16.0);
        self.corner_radius = (self.corner_radius * factor).clamp(0.0, 128.0);
    }

    /// Updates `font_size` (`8..=128`) and scales `cell_width` / `cell_height` proportionally.
    pub fn set_font_size(&mut self, font_size: f32) {
        if !font_size.is_finite() {
            return;
        }
        let old = self.font_size.max(1.0);
        let next = font_size.clamp(Self::MIN_FONT_SIZE, Self::MAX_FONT_SIZE);
        let ratio = next / old;
        self.font_size = next;
        self.cell_width = (self.cell_width * ratio).max(1.0);
        self.cell_height = (self.cell_height * ratio).max(1.0);
    }

    /// Syncs cell metrics to the measured monospace advance and line height.
    /// Returns `true` when the metrics changed by more than `0.05` world px.
    pub fn sync_cell_metrics(&mut self, cell_width: f32, cell_height: f32) -> bool {
        if !cell_width.is_finite() || !cell_height.is_finite() {
            return false;
        }
        let cw = cell_width.max(1.0);
        let ch = cell_height.max(1.0);
        if (self.cell_width - cw).abs() > 0.05 || (self.cell_height - ch).abs() > 0.05 {
            self.cell_width = cw;
            self.cell_height = ch;
            true
        } else {
            false
        }
    }

    pub fn set_title(&mut self, title: &str) {
        let trimmed = title.trim();
        self.title = if trimmed.is_empty() {
            Arc::from(Self::DEFAULT_TITLE)
        } else {
            Arc::from(trimmed)
        };
    }

    pub fn set_theme(&mut self, theme: DocumentTheme) {
        self.theme = theme;
    }

    pub fn toggle_theme(&mut self) {
        self.theme = self.theme.toggled();
    }

    pub fn toggle_grid(&mut self) {
        self.show_grid = !self.show_grid;
    }

    pub fn set_primary_char(&mut self, ch: char) {
        if !ch.is_control() {
            self.primary_char = ch;
        }
    }

    pub fn set_secondary_char(&mut self, ch: char) {
        if !ch.is_control() {
            self.secondary_char = ch;
        }
    }

    /// Swaps `primary_char` and `secondary_char`.
    pub fn swap_chars(&mut self) {
        std::mem::swap(&mut self.primary_char, &mut self.secondary_char);
    }

    /// Returns rows with trailing spaces trimmed per row and trailing blank rows dropped.
    pub fn clean_rows(&self) -> Vec<String> {
        let mut rows = Vec::with_capacity(self.grid_height);
        for y in 0..self.grid_height {
            let mut row = String::with_capacity(self.grid_width);
            for x in 0..self.grid_width {
                row.push(self.char_at(x, y));
            }
            rows.push(row.trim_end().to_string());
        }
        while rows.last().is_some_and(String::is_empty) {
            rows.pop();
        }
        rows
    }

    /// Plain-text copy: rows joined by `\n`.
    pub fn copy_text_raw(&self) -> String {
        self.clean_rows().join("\n")
    }

    /// PowerShell-safe terminal copy wrapped in a verbatim here-string (`Write-Host @' ... '@`).
    pub fn copy_text_terminal(&self) -> String {
        let rows = self.clean_rows();
        if rows.is_empty() {
            return "Write-Host @'\n'@\n".to_string();
        }
        format!("Write-Host @'\n{}\n'@\n", rows.join("\n"))
    }

    /// Exports the artboard formatted according to `format`.
    pub fn export_as(&self, format: AsciiExportFormat) -> String {
        match format {
            AsciiExportFormat::Raw => self.copy_text_raw(),
            AsciiExportFormat::Markdown => format!("```text\n{}\n```", self.copy_text_raw()),
            AsciiExportFormat::PowerShell => self.copy_text_terminal(),
            AsciiExportFormat::Bash => format!("cat << 'EOF'\n{}\nEOF\n", self.copy_text_raw()),
            AsciiExportFormat::CommentSlash => self
                .clean_rows()
                .into_iter()
                .map(|row| {
                    if row.is_empty() {
                        "//".to_string()
                    } else {
                        format!("// {row}")
                    }
                })
                .collect::<Vec<_>>()
                .join("\n"),
            AsciiExportFormat::CommentHash => self
                .clean_rows()
                .into_iter()
                .map(|row| {
                    if row.is_empty() {
                        "#".to_string()
                    } else {
                        format!("# {row}")
                    }
                })
                .collect::<Vec<_>>()
                .join("\n"),
            AsciiExportFormat::HtmlPre => {
                let escaped = self
                    .copy_text_raw()
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                format!("<pre class=\"ascii-art\">\n{escaped}\n</pre>")
            }
            AsciiExportFormat::ReactComponent => {
                let escaped = self
                    .copy_text_raw()
                    .replace('\\', "\\\\")
                    .replace('`', "\\`")
                    .replace("${", "\\${");
                format!(
                    "export function AsciiArt() {{\n  return (\n    <pre className=\"font-mono whitespace-pre leading-tight\">{{`{escaped}`}}</pre>\n  );\n}}"
                )
            }
        }
    }

    /// Mirrors a rectangular region horizontally while flipping directional glyphs.
    pub fn flip_region_horizontal(&mut self, a: (usize, usize), b: (usize, usize)) -> bool {
        if self.grid_width == 0 || self.grid_height == 0 {
            return false;
        }
        if !self.layers.is_empty() {
            self.flatten_layers();
        }
        let min_x = a.0.min(b.0).min(self.grid_width - 1);
        let max_x = a.0.max(b.0).min(self.grid_width - 1);
        let min_y = a.1.min(b.1).min(self.grid_height - 1);
        let max_y = a.1.max(b.1).min(self.grid_height - 1);
        let mut changed = false;
        for y in min_y..=max_y {
            let mut left = min_x;
            let mut right = max_x;
            while left < right {
                let lc = flip_char_horizontal(self.char_at(left, y));
                let rc = flip_char_horizontal(self.char_at(right, y));
                changed |= self.set_char(left, y, rc);
                changed |= self.set_char(right, y, lc);
                left += 1;
                right -= 1;
            }
            if left == right {
                let mc = flip_char_horizontal(self.char_at(left, y));
                changed |= self.set_char(left, y, mc);
            }
        }
        changed
    }

    /// Mirrors the entire artboard horizontally while flipping directional glyphs.
    pub fn flip_horizontal(&mut self) -> bool {
        if self.grid_width == 0 || self.grid_height == 0 {
            return false;
        }
        self.flip_region_horizontal((0, 0), (self.grid_width - 1, self.grid_height - 1))
    }

    /// Mirrors a rectangular region vertically while flipping directional glyphs.
    pub fn flip_region_vertical(&mut self, a: (usize, usize), b: (usize, usize)) -> bool {
        if self.grid_width == 0 || self.grid_height == 0 {
            return false;
        }
        if !self.layers.is_empty() {
            self.flatten_layers();
        }
        let min_x = a.0.min(b.0).min(self.grid_width - 1);
        let max_x = a.0.max(b.0).min(self.grid_width - 1);
        let min_y = a.1.min(b.1).min(self.grid_height - 1);
        let max_y = a.1.max(b.1).min(self.grid_height - 1);
        let mut changed = false;
        for x in min_x..=max_x {
            let mut top = min_y;
            let mut bottom = max_y;
            while top < bottom {
                let tc = flip_char_vertical(self.char_at(x, top));
                let bc = flip_char_vertical(self.char_at(x, bottom));
                changed |= self.set_char(x, top, bc);
                changed |= self.set_char(x, bottom, tc);
                top += 1;
                bottom -= 1;
            }
            if top == bottom {
                let mc = flip_char_vertical(self.char_at(x, top));
                changed |= self.set_char(x, top, mc);
            }
        }
        changed
    }

    /// Mirrors the entire artboard vertically while flipping directional glyphs.
    pub fn flip_vertical(&mut self) -> bool {
        if self.grid_width == 0 || self.grid_height == 0 {
            return false;
        }
        self.flip_region_vertical((0, 0), (self.grid_width - 1, self.grid_height - 1))
    }

    /// Nudges a rectangular region `(a, b)` by `(dx, dy)` cells, clamped to grid bounds.
    pub fn nudge_region(
        &mut self,
        a: (usize, usize),
        b: (usize, usize),
        dx: isize,
        dy: isize,
    ) -> ((usize, usize), (usize, usize)) {
        if self.grid_width == 0 || self.grid_height == 0 {
            return (a, b);
        }
        let min_x = a.0.min(b.0).min(self.grid_width - 1);
        let min_y = a.1.min(b.1).min(self.grid_height - 1);
        let baseline = self.clone();
        self.move_region_from(
            &baseline,
            a,
            b,
            min_x as isize + dx,
            min_y as isize + dy,
        )
    }

    /// Trims blank margins around non-space content, keeping `padding` cells around it.
    /// Returns `false` if the board is empty or already tightly fitted.
    pub fn trim_to_content(&mut self, padding: usize) -> bool {
        let mut min_x = self.grid_width;
        let mut min_y = self.grid_height;
        let mut max_x = 0usize;
        let mut max_y = 0usize;
        let mut found = false;
        for y in 0..self.grid_height {
            for x in 0..self.grid_width {
                if self.char_at(x, y) != ' ' {
                    found = true;
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
            }
        }
        if !found {
            return false;
        }
        let content_w = max_x - min_x + 1;
        let content_h = max_y - min_y + 1;
        let new_w = content_w
            .saturating_add(padding.saturating_mul(2))
            .clamp(4, Self::MAX_GRID_DIM);
        let new_h = content_h
            .saturating_add(padding.saturating_mul(2))
            .clamp(3, Self::MAX_GRID_DIM);
        let pad_x = padding.min(new_w.saturating_sub(content_w));
        let pad_y = padding.min(new_h.saturating_sub(content_h));
        if !self.layers.is_empty() {
            let dx = pad_x as i32 - min_x as i32;
            let dy = pad_y as i32 - min_y as i32;
            if new_w == self.grid_width && new_h == self.grid_height && dx == 0 && dy == 0 {
                return false;
            }
            for layer in &mut self.layers {
                layer.translate(dx, dy);
            }
            self.grid_width = new_w;
            self.grid_height = new_h;
            self.recompute_cells();
            return true;
        }
        let mut dst = vec![' '; new_w * new_h];
        for y in 0..content_h.min(new_h.saturating_sub(pad_y)) {
            for x in 0..content_w.min(new_w.saturating_sub(pad_x)) {
                dst[(y + pad_y) * new_w + (x + pad_x)] = self.char_at(min_x + x, min_y + y);
            }
        }
        if new_w == self.grid_width && new_h == self.grid_height && *self.cells == dst {
            return false;
        }
        self.grid_width = new_w;
        self.grid_height = new_h;
        self.cells = Arc::new(dst);
        true
    }

    /// Copies a rectangular sub-grid `(min, max)` (inclusive), trimming trailing spaces per row.
    pub fn copy_region(&self, a: (usize, usize), b: (usize, usize)) -> String {
        let (min_x, max_x) = (
            a.0.min(b.0).min(self.grid_width.saturating_sub(1)),
            a.0.max(b.0).min(self.grid_width.saturating_sub(1)),
        );
        let (min_y, max_y) = (
            a.1.min(b.1).min(self.grid_height.saturating_sub(1)),
            a.1.max(b.1).min(self.grid_height.saturating_sub(1)),
        );
        if self.grid_width == 0 || self.grid_height == 0 {
            return String::new();
        }
        let mut rows = Vec::with_capacity(max_y - min_y + 1);
        for y in min_y..=max_y {
            let mut row = String::with_capacity(max_x - min_x + 1);
            for x in min_x..=max_x {
                row.push(self.char_at(x, y));
            }
            rows.push(row.trim_end().to_string());
        }
        rows.join("\n")
    }

    /// Clears all cells inside `(a, b)` (inclusive) to `' '`. Returns `true` if any cell changed.
    pub fn clear_region(&mut self, a: (usize, usize), b: (usize, usize)) -> bool {
        if self.grid_width == 0 || self.grid_height == 0 {
            return false;
        }
        let (min_x, max_x) = (
            a.0.min(b.0).min(self.grid_width - 1),
            a.0.max(b.0).min(self.grid_width - 1),
        );
        let (min_y, max_y) = (
            a.1.min(b.1).min(self.grid_height - 1),
            a.1.max(b.1).min(self.grid_height - 1),
        );
        if !self.layers.is_empty()
            && min_x == 0
            && min_y == 0
            && max_x + 1 == self.grid_width
            && max_y + 1 == self.grid_height
        {
            self.layers.clear();
            self.cells = Arc::new(vec![' '; self.grid_width * self.grid_height]);
            return true;
        }
        let mut changed = false;
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                changed |= self.set_char(x, y, ' ');
            }
        }
        changed
    }

    /// Moves a rectangular region `(src_min, src_max)` (inclusive) from `baseline` onto `self`
    /// starting at `dst_origin` (clamped to grid), skipping transparent `' '` characters on paste.
    /// Returns the clamped destination rectangle `((dx0, dy0), (dx1, dy1))`.
    pub fn move_region_from(
        &mut self,
        baseline: &Self,
        src_a: (usize, usize),
        src_b: (usize, usize),
        dst_x: isize,
        dst_y: isize,
    ) -> ((usize, usize), (usize, usize)) {
        let min_x = src_a.0.min(src_b.0).min(self.grid_width.saturating_sub(1));
        let max_x = src_a.0.max(src_b.0).min(self.grid_width.saturating_sub(1));
        let min_y = src_a.1.min(src_b.1).min(self.grid_height.saturating_sub(1));
        let max_y = src_a.1.max(src_b.1).min(self.grid_height.saturating_sub(1));
        let region_w = max_x - min_x + 1;
        let region_h = max_y - min_y + 1;

        let new_x = (dst_x.max(0) as usize).min(self.grid_width.saturating_sub(region_w));
        let new_y = (dst_y.max(0) as usize).min(self.grid_height.saturating_sub(region_h));

        self.cells = Arc::clone(&baseline.cells);
        self.ensure_cells_len();

        let mut region = Vec::with_capacity(region_w * region_h);
        for ry in min_y..=max_y {
            for rx in min_x..=max_x {
                region.push(baseline.char_at(rx, ry));
            }
        }
        for ry in min_y..=max_y {
            for rx in min_x..=max_x {
                self.set_char(rx, ry, ' ');
            }
        }
        for ry in 0..region_h {
            for rx in 0..region_w {
                let ch = region[ry * region_w + rx];
                if ch != ' ' {
                    self.set_char(new_x + rx, new_y + ry, ch);
                }
            }
        }
        ((new_x, new_y), (new_x + region_w - 1, new_y + region_h - 1))
    }

    /// Pastes multi-line text starting at `(start_x, start_y)`, skipping control characters except `\n`.
    /// Spaces overwrite cells only when pasting non-empty lines so inline clipboard edits behave naturally.
    pub fn paste_text(&mut self, start_x: usize, start_y: usize, text: &str) -> bool {
        if start_x >= self.grid_width || start_y >= self.grid_height {
            return false;
        }
        let mut changed = false;
        for (row_offset, raw_line) in text.split('\n').enumerate() {
            let gy = start_y + row_offset;
            if gy >= self.grid_height {
                break;
            }
            let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
            for (col_offset, ch) in line.chars().enumerate() {
                if ch.is_control() {
                    continue;
                }
                let gx = start_x + col_offset;
                if gx >= self.grid_width {
                    break;
                }
                changed |= self.set_char(gx, gy, ch);
            }
        }
        changed
    }
}

// ---------------------------------------------------------------------------
// Box-drawing junction engine
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Dir {
    n: bool,
    s: bool,
    e: bool,
    w: bool,
}

fn flip_char_horizontal(ch: char) -> char {
    match ch {
        '┌' => '┐',
        '┐' => '┌',
        '└' => '┘',
        '┘' => '└',
        '┏' => '┓',
        '┓' => '┏',
        '┗' => '┛',
        '┛' => '┗',
        '╔' => '╗',
        '╗' => '╔',
        '╚' => '╝',
        '╝' => '╚',
        '╭' => '╮',
        '╮' => '╭',
        '╰' => '╯',
        '╯' => '╰',
        '├' => '┤',
        '┤' => '├',
        '┣' => '┫',
        '┫' => '┣',
        '╠' => '╣',
        '╣' => '╠',
        '/' => '\\',
        '\\' => '/',
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '◀' => '▶',
        '▶' => '◀',
        '◁' => '▷',
        '▷' => '◁',
        '←' => '→',
        '→' => '←',
        '↖' => '↗',
        '↗' => '↖',
        '↙' => '↘',
        '↘' => '↙',
        _ => ch,
    }
}

fn flip_char_vertical(ch: char) -> char {
    match ch {
        '┌' => '└',
        '└' => '┌',
        '┐' => '┘',
        '┘' => '┐',
        '┏' => '┗',
        '┗' => '┏',
        '┓' => '┛',
        '┛' => '┓',
        '╔' => '╚',
        '╚' => '╔',
        '╗' => '╝',
        '╝' => '╗',
        '╭' => '╰',
        '╰' => '╭',
        '╮' => '╯',
        '╯' => '╮',
        '┬' => '┴',
        '┴' => '┬',
        '┳' => '┻',
        '┻' => '┳',
        '╦' => '╩',
        '╩' => '╦',
        '/' => '\\',
        '\\' => '/',
        '▲' => '▼',
        '▼' => '▲',
        '△' => '▽',
        '▽' => '△',
        '↑' => '↓',
        '↓' => '↑',
        '↖' => '↙',
        '↙' => '↖',
        '↗' => '↘',
        '↘' => '↗',
        '▀' => '▄',
        '▄' => '▀',
        _ => ch,
    }
}

#[derive(Clone, Copy)]
struct BoxGlyphs {
    style: AsciiBoxStyle,
    h: char,
    v: char,
    tl: char,
    tr: char,
    bl: char,
    br: char,
    left_t: char,
    right_t: char,
    top_t: char,
    bottom_t: char,
    cross: char,
}

impl BoxGlyphs {
    fn for_style(style: AsciiBoxStyle) -> Self {
        match style {
            AsciiBoxStyle::Light => Self {
                style,
                h: '─',
                v: '│',
                tl: '┌',
                tr: '┐',
                bl: '└',
                br: '┘',
                left_t: '├',
                right_t: '┤',
                top_t: '┬',
                bottom_t: '┴',
                cross: '┼',
            },
            AsciiBoxStyle::Heavy => Self {
                style,
                h: '━',
                v: '┃',
                tl: '┏',
                tr: '┓',
                bl: '┗',
                br: '┛',
                left_t: '┣',
                right_t: '┫',
                top_t: '┳',
                bottom_t: '┻',
                cross: '╋',
            },
            AsciiBoxStyle::Double => Self {
                style,
                h: '═',
                v: '║',
                tl: '╔',
                tr: '╗',
                bl: '╚',
                br: '╝',
                left_t: '╠',
                right_t: '╣',
                top_t: '╦',
                bottom_t: '╩',
                cross: '╬',
            },
            AsciiBoxStyle::Rounded => Self {
                style,
                h: '─',
                v: '│',
                tl: '╭',
                tr: '╮',
                bl: '╰',
                br: '╯',
                left_t: '├',
                right_t: '┤',
                top_t: '┬',
                bottom_t: '┴',
                cross: '┼',
            },
            AsciiBoxStyle::Dashed => Self {
                style,
                h: '╌',
                v: '╎',
                tl: '┌',
                tr: '┐',
                bl: '└',
                br: '┘',
                left_t: '├',
                right_t: '┤',
                top_t: '┬',
                bottom_t: '┴',
                cross: '┼',
            },
            AsciiBoxStyle::Ascii => Self {
                style,
                h: '-',
                v: '|',
                tl: '+',
                tr: '+',
                bl: '+',
                br: '+',
                left_t: '+',
                right_t: '+',
                top_t: '+',
                bottom_t: '+',
                cross: '+',
            },
        }
    }

    fn dir_from_any_box_char(ch: char) -> Option<Dir> {
        let d = match ch {
            '─' | '━' | '═' | '╌' => Dir {
                e: true,
                w: true,
                ..Default::default()
            },
            '│' | '┃' | '║' | '╎' => Dir {
                n: true,
                s: true,
                ..Default::default()
            },
            '┌' | '┏' | '╔' | '╭' => Dir {
                s: true,
                e: true,
                ..Default::default()
            },
            '┐' | '┓' | '╗' | '╮' => Dir {
                s: true,
                w: true,
                ..Default::default()
            },
            '└' | '┗' | '╚' | '╰' => Dir {
                n: true,
                e: true,
                ..Default::default()
            },
            '┘' | '┛' | '╝' | '╯' => Dir {
                n: true,
                w: true,
                ..Default::default()
            },
            '├' | '┣' | '╠' => Dir {
                n: true,
                s: true,
                e: true,
                ..Default::default()
            },
            '┤' | '┫' | '╣' => Dir {
                n: true,
                s: true,
                w: true,
                ..Default::default()
            },
            // Top T-junction (`┬`): connects south, east, west (stem goes down).
            '┬' | '┳' | '╦' => Dir {
                s: true,
                e: true,
                w: true,
                ..Default::default()
            },
            // Bottom T-junction (`┴`): connects north, east, west (stem goes up).
            '┴' | '┻' | '╩' => Dir {
                n: true,
                e: true,
                w: true,
                ..Default::default()
            },
            '┼' | '╋' | '╬' => Dir {
                n: true,
                s: true,
                e: true,
                w: true,
            },
            _ => return None,
        };
        Some(d)
    }

    fn char_from_dir(self, dir: Dir) -> char {
        match (dir.n, dir.s, dir.e, dir.w) {
            (false, false, true, true) => self.h,
            (true, true, false, false) => self.v,
            (false, true, true, false) => self.tl,
            (false, true, false, true) => self.tr,
            (true, false, true, false) => self.bl,
            (true, false, false, true) => self.br,
            (true, true, true, false) => self.left_t,
            (true, true, false, true) => self.right_t,
            (false, true, true, true) => self.top_t,
            (true, false, true, true) => self.bottom_t,
            (true, true, true, true) => self.cross,
            _ => ' ',
        }
    }
}

fn dir_from_ascii_char(ch: char) -> Option<Dir> {
    match ch {
        '-' => Some(Dir {
            e: true,
            w: true,
            ..Default::default()
        }),
        '|' => Some(Dir {
            n: true,
            s: true,
            ..Default::default()
        }),
        '+' => Some(Dir {
            n: true,
            s: true,
            e: true,
            w: true,
        }),
        _ => None,
    }
}

fn put_merge_dir(
    ascii: &mut AsciiArtboard,
    x: usize,
    y: usize,
    extra: Dir,
    fallback: char,
    glyphs: BoxGlyphs,
) {
    if x >= ascii.grid_width || y >= ascii.grid_height {
        return;
    }
    let existing = ascii.char_at(x, y);
    let existing_dir = BoxGlyphs::dir_from_any_box_char(existing)
        .or_else(|| (glyphs.style == AsciiBoxStyle::Ascii).then(|| dir_from_ascii_char(existing)).flatten());
    if let Some(mut dir) = existing_dir {
        dir.n |= extra.n;
        dir.s |= extra.s;
        dir.e |= extra.e;
        dir.w |= extra.w;
        ascii.set_char(x, y, glyphs.char_from_dir(dir));
    } else {
        ascii.set_char(x, y, fallback);
    }
}

fn put_merge_styled(ascii: &mut AsciiArtboard, x: usize, y: usize, ch: char, glyphs: BoxGlyphs) {
    let extra = BoxGlyphs::dir_from_any_box_char(ch)
        .or_else(|| (glyphs.style == AsciiBoxStyle::Ascii).then(|| dir_from_ascii_char(ch)).flatten());
    if let Some(extra) = extra {
        put_merge_dir(ascii, x, y, extra, ch, glyphs);
    } else {
        ascii.set_char(x, y, ch);
    }
}

fn put_merge(ascii: &mut AsciiArtboard, x: usize, y: usize, ch: char) {
    put_merge_styled(ascii, x, y, ch, BoxGlyphs::for_style(AsciiBoxStyle::Light));
}

/// Stamps a single cell `(x, y)` with `ch`.
pub fn pen_stamp(ascii: &mut AsciiArtboard, x: usize, y: usize, ch: char) {
    ascii.set_char(x, y, ch);
}

/// Interpolates a continuous Bresenham pen stroke between `(x0, y0)` and `(x1, y1)`.
pub fn pen_stroke(ascii: &mut AsciiArtboard, x0: usize, y0: usize, x1: usize, y1: usize, ch: char) {
    bresenham(x0, y0, x1, y1, |x, y| {
        ascii.set_char(x, y, ch);
    });
}

/// Clears a single cell `(x, y)` to `' '`.
pub fn erase(ascii: &mut AsciiArtboard, x: usize, y: usize) {
    ascii.set_char(x, y, ' ');
}

/// Interpolates a continuous Bresenham eraser stroke between `(x0, y0)` and `(x1, y1)`.
pub fn erase_stroke(ascii: &mut AsciiArtboard, x0: usize, y0: usize, x1: usize, y1: usize) {
    bresenham(x0, y0, x1, y1, |x, y| {
        ascii.set_char(x, y, ' ');
    });
}

/// Reads the character at `(x, y)` for the Eyedropper tool.
pub fn pick(ascii: &AsciiArtboard, x: usize, y: usize) -> char {
    ascii.char_at(x, y)
}

fn bresenham(x0: usize, y0: usize, x1: usize, y1: usize, mut visit: impl FnMut(usize, usize)) {
    let dx = (x1 as isize - x0 as isize).abs();
    let sx = if x0 < x1 { 1isize } else { -1 };
    let dy = -(y1 as isize - y0 as isize).abs();
    let sy = if y0 < y1 { 1isize } else { -1 };
    let mut err = dx + dy;
    let (mut x, mut y) = (x0 as isize, y0 as isize);
    loop {
        if x >= 0 && y >= 0 {
            visit(x as usize, y as usize);
        }
        if x == x1 as isize && y == y1 as isize {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

/// Draws a line using box-drawing glyphs for horizontal/vertical segments (default Light style)
/// and `primary` for diagonal segments.
pub fn draw_line(
    ascii: &mut AsciiArtboard,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    primary: char,
) {
    draw_line_styled(ascii, x0, y0, x1, y1, primary, AsciiBoxStyle::Light);
}

/// Draws a line using `style` box-drawing glyphs for horizontal/vertical segments and `primary`
/// for diagonal segments.
pub fn draw_line_styled(
    ascii: &mut AsciiArtboard,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    primary: char,
    style: AsciiBoxStyle,
) {
    let (w, h) = (ascii.grid_width, ascii.grid_height);
    if x0 >= w || y0 >= h || x1 >= w || y1 >= h {
        return;
    }
    let glyphs = BoxGlyphs::for_style(style);
    if y0 == y1 {
        let (lo, hi) = (x0.min(x1), x0.max(x1));
        if lo == hi {
            put_merge_styled(ascii, lo, y0, glyphs.h, glyphs);
            return;
        }
        for x in lo..=hi {
            let extra = Dir {
                e: x < hi,
                w: x > lo,
                ..Default::default()
            };
            put_merge_dir(ascii, x, y0, extra, glyphs.h, glyphs);
        }
        return;
    }
    if x0 == x1 {
        let (lo, hi) = (y0.min(y1), y0.max(y1));
        for y in lo..=hi {
            let extra = Dir {
                s: y < hi,
                n: y > lo,
                ..Default::default()
            };
            put_merge_dir(ascii, x0, y, extra, glyphs.v, glyphs);
        }
        return;
    }
    bresenham(x0, y0, x1, y1, |x, y| {
        ascii.set_char(x, y, primary);
    });
}

/// Draws a rectangle outline using box-drawing characters with merged corners and junctions.
pub fn draw_rect(
    ascii: &mut AsciiArtboard,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    style: AsciiBoxStyle,
) {
    let (w, h) = (ascii.grid_width, ascii.grid_height);
    if x0 >= w || y0 >= h || x1 >= w || y1 >= h {
        return;
    }
    let glyphs = BoxGlyphs::for_style(style);
    let (x0, x1) = (x0.min(x1), x0.max(x1));
    let (y0, y1) = (y0.min(y1), y0.max(y1));
    if x0 == x1 || y0 == y1 {
        draw_line_styled(ascii, x0, y0, x1, y1, glyphs.h, style);
        return;
    }
    for x in (x0 + 1)..x1 {
        put_merge_styled(ascii, x, y0, glyphs.h, glyphs);
        put_merge_styled(ascii, x, y1, glyphs.h, glyphs);
    }
    for y in (y0 + 1)..y1 {
        put_merge_styled(ascii, x0, y, glyphs.v, glyphs);
        put_merge_styled(ascii, x1, y, glyphs.v, glyphs);
    }
    put_merge_styled(ascii, x0, y0, glyphs.tl, glyphs);
    put_merge_styled(ascii, x1, y0, glyphs.tr, glyphs);
    put_merge_styled(ascii, x0, y1, glyphs.bl, glyphs);
    put_merge_styled(ascii, x1, y1, glyphs.br, glyphs);
}

/// Flood-fills connected cells matching the character at `(x, y)` with `fill_char`.
pub fn flood_fill(ascii: &mut AsciiArtboard, x: usize, y: usize, fill_char: char) {
    let (w, h) = (ascii.grid_width, ascii.grid_height);
    if x >= w || y >= h {
        return;
    }
    let target = ascii.char_at(x, y);
    if target == fill_char {
        return;
    }
    let mut stack = vec![(x, y)];
    while let Some((cx, cy)) = stack.pop() {
        if cx >= w || cy >= h || ascii.char_at(cx, cy) != target {
            continue;
        }
        ascii.set_char(cx, cy, fill_char);
        if cx + 1 < w {
            stack.push((cx + 1, cy));
        }
        if cy + 1 < h {
            stack.push((cx, cy + 1));
        }
        if cx > 0 {
            stack.push((cx - 1, cy));
        }
        if cy > 0 {
            stack.push((cx, cy - 1));
        }
    }
}

/// Draws a filled rectangle: paints interior with `fill_char`, then overlays the styled box outline.
pub fn draw_filled_rect(
    ascii: &mut AsciiArtboard,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    fill_char: char,
    style: AsciiBoxStyle,
) {
    let (w, h) = (ascii.grid_width, ascii.grid_height);
    if x0 >= w || y0 >= h || x1 >= w || y1 >= h {
        return;
    }
    let (x0, x1) = (x0.min(x1), x0.max(x1));
    let (y0, y1) = (y0.min(y1), y0.max(y1));
    for y in y0..=y1 {
        for x in x0..=x1 {
            ascii.set_char(x, y, fill_char);
        }
    }
    draw_rect(ascii, x0, y0, x1, y1, style);
}

/// Stamps a multi-line template at `(x, y)`. Spaces are transparent; box glyphs merge at junctions.
pub fn stamp_template(ascii: &mut AsciiArtboard, x: usize, y: usize, lines: &[&str]) {
    for (row, line) in lines.iter().enumerate() {
        for (col, ch) in line.chars().enumerate() {
            if ch == ' ' {
                continue;
            }
            let gx = x + col;
            let gy = y + row;
            if gx < ascii.grid_width && gy < ascii.grid_height {
                put_merge(ascii, gx, gy, ch);
            }
        }
    }
}

/// Stamps a multi-line Light-glyph template translated to `style`.
pub fn stamp_template_styled(
    ascii: &mut AsciiArtboard,
    x: usize,
    y: usize,
    lines: &[&str],
    style: AsciiBoxStyle,
) {
    let light = BoxGlyphs::for_style(AsciiBoxStyle::Light);
    let target = BoxGlyphs::for_style(style);
    for (row, line) in lines.iter().enumerate() {
        for (col, raw_ch) in line.chars().enumerate() {
            if raw_ch == ' ' {
                continue;
            }
            let ch = if raw_ch == light.h {
                target.h
            } else if raw_ch == light.v {
                target.v
            } else if raw_ch == light.tl {
                target.tl
            } else if raw_ch == light.tr {
                target.tr
            } else if raw_ch == light.bl {
                target.bl
            } else if raw_ch == light.br {
                target.br
            } else if raw_ch == light.left_t {
                target.left_t
            } else if raw_ch == light.right_t {
                target.right_t
            } else if raw_ch == light.top_t {
                target.top_t
            } else if raw_ch == light.bottom_t {
                target.bottom_t
            } else if raw_ch == light.cross {
                target.cross
            } else {
                raw_ch
            };
            let gx = x + col;
            let gy = y + row;
            if gx < ascii.grid_width && gy < ascii.grid_height {
                put_merge_styled(ascii, gx, gy, ch, target);
            }
        }
    }
}

/// Density ramp used by the Shade brush tool.
pub const SHADE_RAMP: [char; 5] = [' ', '░', '▒', '▓', '█'];

/// Steps a single cell `(x, y)` up (`darken == true`) or down (`darken == false`) along [`SHADE_RAMP`].
pub fn shade_stamp(ascii: &mut AsciiArtboard, x: usize, y: usize, darken: bool) {
    if x >= ascii.grid_width || y >= ascii.grid_height {
        return;
    }
    let cur = ascii.char_at(x, y);
    let idx = SHADE_RAMP.iter().position(|&c| c == cur).unwrap_or(0);
    let next = if darken {
        (idx + 1).min(SHADE_RAMP.len() - 1)
    } else {
        idx.saturating_sub(1)
    };
    ascii.set_char(x, y, SHADE_RAMP[next]);
}

/// Interpolates a shade brush stroke from `(x0, y0)` to `(x1, y1)`, skipping `(x0, y0)` when
/// moving across cells so repeated drag updates do not double-shade the previous cell.
pub fn shade_stroke(
    ascii: &mut AsciiArtboard,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    darken: bool,
) {
    if x0 == x1 && y0 == y1 {
        shade_stamp(ascii, x0, y0, darken);
        return;
    }
    bresenham(x0, y0, x1, y1, |x, y| {
        if (x, y) != (x0, y0) {
            shade_stamp(ascii, x, y, darken);
        }
    });
}

/// Draws an orthogonal elbow connector with an arrowhead at `(x1, y1)` using `style` glyphs.
pub fn draw_arrow(
    ascii: &mut AsciiArtboard,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    style: AsciiBoxStyle,
) {
    let (w, h) = (ascii.grid_width, ascii.grid_height);
    if x0 >= w || y0 >= h || x1 >= w || y1 >= h {
        return;
    }
    let is_ascii = style == AsciiBoxStyle::Ascii;
    let arrow_e = if is_ascii { '>' } else { '▶' };
    let arrow_w = if is_ascii { '<' } else { '◀' };
    let arrow_s = if is_ascii { 'v' } else { '▼' };
    let arrow_n = if is_ascii { '^' } else { '▲' };

    if x0 == x1 && y0 == y1 {
        ascii.set_char(x1, y1, arrow_e);
        return;
    }
    let glyphs = BoxGlyphs::for_style(style);
    if y0 == y1 {
        let head = if x1 > x0 { arrow_e } else { arrow_w };
        let end_x = if x1 > x0 { x1 - 1 } else { x1 + 1 };
        draw_line_styled(ascii, x0, y0, end_x, y1, glyphs.h, style);
        ascii.set_char(x1, y1, head);
        return;
    }
    if x0 == x1 {
        let head = if y1 > y0 { arrow_s } else { arrow_n };
        let end_y = if y1 > y0 { y1 - 1 } else { y1 + 1 };
        draw_line_styled(ascii, x0, y0, x1, end_y, glyphs.v, style);
        ascii.set_char(x1, y1, head);
        return;
    }

    let dx = (x1 as isize - x0 as isize).abs();
    let dy = (y1 as isize - y0 as isize).abs();
    if dx >= dy {
        draw_line_styled(ascii, x0, y0, x1, y0, glyphs.h, style);
        let head = if y1 > y0 { arrow_s } else { arrow_n };
        let end_y = if y1 > y0 { y1 - 1 } else { y1 + 1 };
        draw_line_styled(ascii, x1, y0, x1, end_y, glyphs.v, style);
        ascii.set_char(x1, y1, head);
    } else {
        draw_line_styled(ascii, x0, y0, x0, y1, glyphs.v, style);
        let head = if x1 > x0 { arrow_e } else { arrow_w };
        let end_x = if x1 > x0 { x1 - 1 } else { x1 + 1 };
        draw_line_styled(ascii, x0, y1, end_x, y1, glyphs.h, style);
        ascii.set_char(x1, y1, head);
    }
}

/// Draws an ellipse outline inside the bounding box `(x0, y0)..=(x1, y1)` using `ch`.
pub fn draw_ellipse(
    ascii: &mut AsciiArtboard,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    ch: char,
) {
    let (w, h) = (ascii.grid_width, ascii.grid_height);
    if x0 >= w || y0 >= h || x1 >= w || y1 >= h {
        return;
    }
    let (min_x, max_x) = (x0.min(x1), x0.max(x1));
    let (min_y, max_y) = (y0.min(y1), y0.max(y1));
    if max_x - min_x <= 1 || max_y - min_y <= 1 {
        bresenham(min_x, min_y, max_x, max_y, |x, y| {
            ascii.set_char(x, y, ch);
        });
        return;
    }
    let cx = (min_x + max_x) as f32 * 0.5;
    let cy = (min_y + max_y) as f32 * 0.5;
    let rx = (max_x - min_x) as f32 * 0.5;
    let ry = (max_y - min_y) as f32 * 0.5;
    let steps = ((rx + ry) * 6.0).ceil().max(24.0) as usize;
    for i in 0..steps {
        let t = std::f32::consts::TAU * (i as f32) / (steps as f32);
        let px = (cx + rx * t.cos()).round().clamp(min_x as f32, max_x as f32) as usize;
        let py = (cy + ry * t.sin()).round().clamp(min_y as f32, max_y as f32) as usize;
        ascii.set_char(px, py, ch);
    }
}

/// Draws a diamond outline connecting the four midpoints of `(x0, y0)..=(x1, y1)` using `ch`.
pub fn draw_diamond(
    ascii: &mut AsciiArtboard,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    ch: char,
) {
    let (w, h) = (ascii.grid_width, ascii.grid_height);
    if x0 >= w || y0 >= h || x1 >= w || y1 >= h {
        return;
    }
    let (min_x, max_x) = (x0.min(x1), x0.max(x1));
    let (min_y, max_y) = (y0.min(y1), y0.max(y1));
    let mid_x = (min_x + max_x) / 2;
    let mid_y = (min_y + max_y) / 2;
    for (ax, ay, bx, by) in [
        (mid_x, min_y, max_x, mid_y),
        (max_x, mid_y, mid_x, max_y),
        (mid_x, max_y, min_x, mid_y),
        (min_x, mid_y, mid_x, min_y),
    ] {
        bresenham(ax, ay, bx, by, |x, y| {
            ascii.set_char(x, y, ch);
        });
    }
}

/// Draws a dynamically sized table strictly inside `(x0, y0)..=(x1, y1)`.
pub fn draw_table_sized(
    ascii: &mut AsciiArtboard,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    style: AsciiBoxStyle,
) {
    let (w, h) = (ascii.grid_width, ascii.grid_height);
    if x0 >= w || y0 >= h || x1 >= w || y1 >= h {
        return;
    }
    let (min_x, max_x) = (x0.min(x1), x0.max(x1));
    let (min_y, max_y) = (y0.min(y1), y0.max(y1));
    let bw = max_x - min_x + 1;
    let bh = max_y - min_y + 1;
    draw_rect(ascii, min_x, min_y, max_x, max_y, style);
    if bw >= 5 && bh >= 3 {
        let cols = ((bw - 1) / 4).clamp(2, 12);
        for c in 1..cols {
            let vx = min_x + ((bw - 1) * c) / cols;
            if vx > min_x && vx < max_x {
                draw_line_styled(ascii, vx, min_y, vx, max_y, '|', style);
            }
        }
    }
    if bh >= 5 {
        let mut hy = min_y + 2;
        while hy + 1 < max_y {
            draw_line_styled(ascii, min_x, hy, max_x, hy, '-', style);
            hy += 2;
        }
    }
}

/// Default 3-column × 2-row ASCII table template.
pub fn draw_table_template(ascii: &mut AsciiArtboard, x: usize, y: usize, style: AsciiBoxStyle) {
    const TABLE: &[&str] = &[
        "┌───┬───┬───┐",
        "│   │   │   │",
        "├───┼───┼───┤",
        "│   │   │   │",
        "└───┴───┴───┘",
    ];
    stamp_template_styled(ascii, x, y, TABLE, style);
}

/// Default ASCII directory-tree template (three branches).
pub fn draw_tree_template(ascii: &mut AsciiArtboard, x: usize, y: usize, style: AsciiBoxStyle) {
    const TREE: &[&str] = &["├── ", "├── ", "└── "];
    stamp_template_styled(ascii, x, y, TREE, style);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make(w: usize, h: usize) -> AsciiArtboard {
        let mut board = AsciiArtboard::new();
        board.resize_grid(w, h);
        board
    }

    #[test]
    fn rect_draws_all_four_styles_cleanly() {
        for (style, tl, tr, bl, br, h, v) in [
            (AsciiBoxStyle::Light, '┌', '┐', '└', '┘', '─', '│'),
            (AsciiBoxStyle::Heavy, '┏', '┓', '┗', '┛', '━', '┃'),
            (AsciiBoxStyle::Double, '╔', '╗', '╚', '╝', '═', '║'),
            (AsciiBoxStyle::Rounded, '╭', '╮', '╰', '╯', '─', '│'),
        ] {
            let mut a = make(6, 4);
            draw_rect(&mut a, 1, 1, 4, 2, style);
            assert_eq!(a.char_at(1, 1), tl);
            assert_eq!(a.char_at(4, 1), tr);
            assert_eq!(a.char_at(1, 2), bl);
            assert_eq!(a.char_at(4, 2), br);
            assert_eq!(a.char_at(2, 1), h);
            assert_eq!(a.char_at(1, 2), bl);

            let mut tall = make(6, 5);
            draw_rect(&mut tall, 1, 1, 4, 3, style);
            assert_eq!(tall.char_at(1, 2), v);
        }
    }

    #[test]
    fn degenerate_1_row_or_col_rect_uses_box_style() {
        let mut a = make(6, 4);
        draw_rect(&mut a, 1, 1, 4, 1, AsciiBoxStyle::Heavy);
        assert_eq!(a.char_at(1, 1), '━');
        assert_eq!(a.char_at(4, 1), '━');

        let mut b = make(6, 4);
        draw_rect(&mut b, 2, 0, 2, 3, AsciiBoxStyle::Double);
        assert_eq!(b.char_at(2, 0), '║');
        assert_eq!(b.char_at(2, 3), '║');
    }

    #[test]
    fn t_junctions_merge_correctly_on_all_four_sides_and_cross() {
        // Horizontal line crossed by vertical lines from above, below, and both sides.
        let mut a = make(10, 8);
        // Box on top-left to bottom-right
        draw_rect(&mut a, 1, 1, 7, 5, AsciiBoxStyle::Light);
        // Vertical line bisecting top (┬) and bottom (┴)
        draw_line(&mut a, 4, 1, 4, 5, '+');
        assert_eq!(a.char_at(4, 1), '┬');
        assert_eq!(a.char_at(4, 5), '┴');
        // Horizontal line bisecting left (├), middle (┼), and right (┤)
        draw_line(&mut a, 1, 3, 7, 3, '+');
        assert_eq!(a.char_at(1, 3), '├');
        assert_eq!(a.char_at(4, 3), '┼');
        assert_eq!(a.char_at(7, 3), '┤');
    }

    #[test]
    fn box_drawn_over_existing_top_edge_creates_top_t_not_inverted() {
        let mut a = make(10, 6);
        draw_line(&mut a, 0, 1, 9, 1, '+');
        draw_rect(&mut a, 2, 1, 6, 4, AsciiBoxStyle::Light);
        // Cell (2, 1) has W+E from the line and S+E from TL corner -> ┬
        assert_eq!(a.char_at(2, 1), '┬');
        // Cell (6, 1) has W+E from the line and S+W from TR corner -> ┬
        assert_eq!(a.char_at(6, 1), '┬');

        let mut b = make(10, 6);
        draw_line(&mut b, 0, 4, 9, 4, '+');
        draw_rect(&mut b, 2, 1, 6, 4, AsciiBoxStyle::Light);
        // Cell (2, 4) has W+E from the line and N+E from BL corner -> ┴
        assert_eq!(b.char_at(2, 4), '┴');
        assert_eq!(b.char_at(6, 4), '┴');
    }

    #[test]
    fn pen_and_erase_strokes_interpolate_without_gaps() {
        let mut a = make(8, 8);
        pen_stroke(&mut a, 0, 0, 5, 5, '*');
        for i in 0..=5 {
            assert_eq!(a.char_at(i, i), '*');
        }
        erase_stroke(&mut a, 0, 0, 5, 5);
        for i in 0..=5 {
            assert_eq!(a.char_at(i, i), ' ');
        }
    }

    #[test]
    fn flood_fill_and_filled_rect_and_templates_work() {
        let mut a = make(20, 8);
        pen_stamp(&mut a, 0, 0, 'x');
        pen_stamp(&mut a, 1, 0, 'x');
        flood_fill(&mut a, 0, 0, 'o');
        assert_eq!(a.char_at(0, 0), 'o');
        assert_eq!(a.char_at(1, 0), 'o');
        assert_eq!(a.char_at(0, 1), ' ');

        let mut b = make(6, 5);
        draw_filled_rect(&mut b, 1, 1, 4, 3, '#', AsciiBoxStyle::Light);
        assert_eq!(b.char_at(2, 2), '#');
        assert_eq!(b.char_at(1, 1), '┌');
        assert_eq!(b.char_at(4, 3), '┘');

        let mut c = make(20, 8);
        draw_table_template(&mut c, 0, 0, AsciiBoxStyle::Double);
        assert_eq!(c.char_at(0, 0), '╔');
        assert_eq!(c.char_at(4, 0), '╦');
        assert_eq!(c.char_at(4, 2), '╬');
        assert_eq!(c.char_at(4, 4), '╩');

        let mut d = make(8, 4);
        draw_tree_template(&mut d, 0, 0, AsciiBoxStyle::Light);
        assert_eq!(d.char_at(0, 0), '├');
        assert_eq!(d.char_at(1, 0), '─');
        assert_eq!(d.char_at(0, 2), '└');
    }

    #[test]
    fn copy_move_paste_and_resize_preserve_content() {
        let mut a = make(10, 6);
        draw_rect(&mut a, 1, 1, 4, 3, AsciiBoxStyle::Light);
        let raw = a.copy_text_raw();
        assert_eq!(raw, "\n ┌──┐\n │  │\n └──┘");
        let term = a.copy_text_terminal();
        assert!(term.starts_with("Write-Host @'\n"));
        assert!(term.ends_with("\n'@\n"));

        let region = a.copy_region((1, 1), (4, 3));
        assert_eq!(region, "┌──┐\n│  │\n└──┘");

        let baseline = a.clone();
        let moved = a.move_region_from(&baseline, (1, 1), (4, 3), 5, 2);
        assert_eq!(moved, ((5, 2), (8, 4)));
        assert_eq!(a.char_at(1, 1), ' ');
        assert_eq!(a.char_at(5, 2), '┌');
        assert_eq!(a.char_at(8, 4), '┘');

        assert!(a.clear_region((5, 2), (8, 4)));
        assert_eq!(a.char_at(5, 2), ' ');

        assert!(a.paste_text(0, 0, "Hi\nYo"));
        assert_eq!(a.char_at(0, 0), 'H');
        assert_eq!(a.char_at(1, 0), 'i');
        assert_eq!(a.char_at(0, 1), 'Y');
        assert_eq!(a.char_at(1, 1), 'o');

        a.resize_grid(12, 8);
        assert_eq!(a.char_at(0, 0), 'H');
        assert_eq!(a.cells.len(), 12 * 8);
    }

    #[test]
    fn frame_size_changes_grid_dims_while_scale_metrics_scales_cells() {
        let mut a = AsciiArtboard::new();
        let start_w = a.grid_width;
        let start_h = a.grid_height;
        let start_font = a.font_size;

        // Frame resize without scaling metrics changes grid dims.
        a.set_frame_size(a.size().x + 50.0, a.size().y + 34.0);
        assert_eq!(a.grid_width, start_w + 5);
        assert_eq!(a.grid_height, start_h + 2);
        assert!((a.font_size - start_font).abs() < 1e-4);

        // Scaling metrics by 2x then setting doubled frame size preserves grid dims.
        let mut b = AsciiArtboard::new();
        let orig_size = b.size();
        b.scale_metrics(2.0);
        b.set_frame_size(orig_size.x * 2.0, orig_size.y * 2.0);
        assert_eq!(b.grid_width, AsciiArtboard::DEFAULT_GRID_WIDTH);
        assert_eq!(b.grid_height, AsciiArtboard::DEFAULT_GRID_HEIGHT);
        assert!((b.font_size - AsciiArtboard::DEFAULT_FONT_SIZE * 2.0).abs() < 1e-4);
    }

    #[test]
    fn dashed_and_ascii_box_styles_merge_cleanly() {
        let mut d = make(8, 5);
        draw_rect(&mut d, 1, 1, 5, 3, AsciiBoxStyle::Dashed);
        assert_eq!(d.char_at(1, 1), '┌');
        assert_eq!(d.char_at(2, 1), '╌');
        assert_eq!(d.char_at(1, 2), '╎');

        let mut a = make(10, 6);
        draw_rect(&mut a, 1, 1, 5, 4, AsciiBoxStyle::Ascii);
        assert_eq!(a.char_at(1, 1), '+');
        assert_eq!(a.char_at(2, 1), '-');
        assert_eq!(a.char_at(1, 2), '|');
        draw_line_styled(&mut a, 3, 1, 3, 4, '|', AsciiBoxStyle::Ascii);
        assert_eq!(a.char_at(3, 1), '+');
        assert_eq!(a.char_at(3, 4), '+');

        // Plain prose '-' must not be rewritten into Unicode box glyphs under Light style.
        let mut prose = make(8, 3);
        prose.set_char(2, 1, '-');
        draw_line_styled(&mut prose, 2, 0, 2, 2, '+', AsciiBoxStyle::Light);
        assert_eq!(prose.char_at(2, 1), '│');
    }

    #[test]
    fn arrow_ellipse_diamond_table_sized_and_shade_work() {
        let mut a = make(16, 10);
        draw_arrow(&mut a, 1, 1, 6, 1, AsciiBoxStyle::Light);
        assert_eq!(a.char_at(1, 1), '─');
        assert_eq!(a.char_at(6, 1), '▶');

        draw_arrow(&mut a, 1, 3, 1, 7, AsciiBoxStyle::Ascii);
        assert_eq!(a.char_at(1, 3), '|');
        assert_eq!(a.char_at(1, 7), 'v');

        let mut e = make(14, 9);
        draw_ellipse(&mut e, 1, 1, 11, 7, 'o');
        assert_eq!(e.char_at(6, 1), 'o');
        assert_eq!(e.char_at(6, 7), 'o');

        let mut dm = make(11, 9);
        draw_diamond(&mut dm, 1, 1, 9, 7, '*');
        assert_eq!(dm.char_at(5, 1), '*');
        assert_eq!(dm.char_at(9, 4), '*');
        assert_eq!(dm.char_at(5, 7), '*');
        assert_eq!(dm.char_at(1, 4), '*');

        let mut t = make(20, 10);
        draw_table_sized(&mut t, 0, 0, 14, 6, AsciiBoxStyle::Light);
        assert_eq!(t.char_at(0, 0), '┌');
        assert_eq!(t.char_at(14, 6), '┘');
        assert_eq!(t.char_at(0, 2), '├');

        // Small table stays strictly inside its drawn rect instead of stamping at (x1, y1).
        let mut ts = make(20, 12);
        draw_table_sized(&mut ts, 2, 2, 7, 4, AsciiBoxStyle::Light);
        assert_eq!(ts.char_at(2, 2), '┌');
        assert_eq!(ts.char_at(7, 4), '┘');
        assert_eq!(ts.char_at(4, 2), '┬');
        assert_eq!(ts.char_at(8, 4), ' ');
        assert_eq!(ts.char_at(7, 5), ' ');

        let mut s = make(6, 2);
        shade_stamp(&mut s, 0, 0, true);
        assert_eq!(s.char_at(0, 0), '░');
        shade_stamp(&mut s, 0, 0, true);
        assert_eq!(s.char_at(0, 0), '▒');
        shade_stroke(&mut s, 0, 0, 2, 0, true);
        assert_eq!(s.char_at(0, 0), '▒'); // skipped start cell
        assert_eq!(s.char_at(1, 0), '░');
        assert_eq!(s.char_at(2, 0), '░');
        shade_stamp(&mut s, 0, 0, false);
        assert_eq!(s.char_at(0, 0), '░');
    }

    #[test]
    fn flip_trim_nudge_swap_and_export_formats_work() {
        let mut a = make(10, 6);
        a.swap_chars();
        assert_eq!(a.primary_char, '.');
        assert_eq!(a.secondary_char, '+');
        a.swap_chars();

        draw_rect(&mut a, 2, 1, 6, 3, AsciiBoxStyle::Light);
        a.set_char(3, 2, '>');
        assert!(a.flip_horizontal());
        assert_eq!(a.char_at(6, 2), '<');

        assert!(a.flip_vertical());
        assert_eq!(a.char_at(3, 2), '┌');
        assert_eq!(a.char_at(7, 4), '┘');

        let next_sel = a.nudge_region((3, 2), (7, 4), -2, -1);
        assert_eq!(next_sel, ((1, 1), (5, 3)));
        assert_eq!(a.char_at(1, 1), '┌');

        assert!(a.trim_to_content(1));
        assert_eq!(a.grid_width, 7);
        assert_eq!(a.grid_height, 5);
        assert_eq!(a.char_at(1, 1), '┌');

        assert!(a.export_as(AsciiExportFormat::Markdown).starts_with("```text\n"));
        assert!(a.export_as(AsciiExportFormat::Bash).starts_with("cat << 'EOF'\n"));
        assert!(a.export_as(AsciiExportFormat::CommentSlash).contains("// "));
        assert!(a.export_as(AsciiExportFormat::CommentHash).contains("# "));
        assert!(a.export_as(AsciiExportFormat::HtmlPre).starts_with("<pre class=\"ascii-art\">"));
        assert!(a.export_as(AsciiExportFormat::ReactComponent).contains("export function AsciiArt()"));
    }
}
