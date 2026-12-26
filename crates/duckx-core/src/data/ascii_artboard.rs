//! Ascii Artboard payload and grid drawing engine.
//!
//! Stores a fixed-size character grid (`grid_width * grid_height`) inside `Arc<Vec<char>>`
//! for O(1) history snapshots and O(1) cell indexing. Box-drawing glyphs merge their
//! 4-directional connectivity at intersections (`─ │ ┌ ┐ └ ┘ ├ ┤ ┬ ┴ ┼` and Heavy/Double/Rounded
//! equivalents) so overlapping lines, rectangles, tables, and trees form clean junctions.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::data::DocumentTheme;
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
}

impl AsciiBoxStyle {
    pub const ALL: [Self; 4] = [Self::Light, Self::Heavy, Self::Double, Self::Rounded];

    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Heavy => "Heavy",
            Self::Double => "Double",
            Self::Rounded => "Rounded",
        }
    }

    pub fn preview(self) -> &'static str {
        match self {
            Self::Light => "┌─┐",
            Self::Heavy => "┏━┓",
            Self::Double => "╔═╗",
            Self::Rounded => "╭─╮",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Heavy => "heavy",
            Self::Double => "double",
            Self::Rounded => "rounded",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "heavy" => Self::Heavy,
            "double" => Self::Double,
            "rounded" => Self::Rounded,
            _ => Self::Light,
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
        }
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

#[derive(Clone, Copy)]
struct BoxGlyphs {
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
        }
    }

    fn dir_from_any_box_char(ch: char) -> Option<Dir> {
        let d = match ch {
            '─' | '━' | '═' => Dir {
                e: true,
                w: true,
                ..Default::default()
            },
            '│' | '┃' | '║' => Dir {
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
    if let Some(mut dir) = BoxGlyphs::dir_from_any_box_char(existing) {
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
    if let Some(extra) = BoxGlyphs::dir_from_any_box_char(ch) {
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
}
