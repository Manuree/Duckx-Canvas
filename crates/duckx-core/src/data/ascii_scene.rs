//! Non-destructive Object & Layer scene model and compositor for [`AsciiArtboard`].

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::data::ascii_artboard::{
    AsciiArtboard, AsciiBoxStyle, draw_diamond, draw_ellipse, draw_line_styled, draw_rect,
    draw_table_sized, draw_tree_template,
};
use crate::data::ascii_convert::{
    AsciiBannerFont, find_ascii_ui_stamp, render_ascii_banner, stamp_ascii_ui,
};

/// Gradient direction for [`AsciiFill::Gradient`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AsciiGradientDirection {
    #[default]
    Horizontal,
    Vertical,
    DiagonalDown,
    DiagonalUp,
    Radial,
}

impl AsciiGradientDirection {
    pub const ALL: [Self; 5] = [
        Self::Horizontal,
        Self::Vertical,
        Self::DiagonalDown,
        Self::DiagonalUp,
        Self::Radial,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Horizontal => "Horizontal",
            Self::Vertical => "Vertical",
            Self::DiagonalDown => "Diagonal ↘",
            Self::DiagonalUp => "Diagonal ↗",
            Self::Radial => "Radial",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Horizontal => "arrow-right",
            Self::Vertical => "arrow-down",
            Self::DiagonalDown => "arrow-down-right",
            Self::DiagonalUp => "arrow-up-right",
            Self::Radial => "circle-dot",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Horizontal => "horizontal",
            Self::Vertical => "vertical",
            Self::DiagonalDown => "diagonal_down",
            Self::DiagonalUp => "diagonal_up",
            Self::Radial => "radial",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "horizontal" | "h" | "left_right" | "lr" => Some(Self::Horizontal),
            "vertical" | "v" | "top_bottom" | "tb" => Some(Self::Vertical),
            "diagonal_down" | "diag_down" | "dd" | "se" => Some(Self::DiagonalDown),
            "diagonal_up" | "diag_up" | "du" | "ne" => Some(Self::DiagonalUp),
            "radial" | "r" | "circle" => Some(Self::Radial),
            _ => None,
        }
    }
}

/// Interior fill mode for vector ASCII layers (`Rect`, `Ellipse`, `Diamond`, `Table`, `Stamp`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AsciiFill {
    #[default]
    None,
    /// Opaque space `' '` mask that occludes lower layers.
    Blank,
    Char {
        ch: char,
    },
    Gradient {
        ramp: String,
        #[serde(default)]
        direction: AsciiGradientDirection,
        #[serde(default)]
        reverse: bool,
    },
}

impl AsciiFill {
    pub fn default_gradient() -> Self {
        Self::Gradient {
            ramp: "█▓▒░ ".to_string(),
            direction: AsciiGradientDirection::Horizontal,
            reverse: false,
        }
    }

    pub fn is_gradient(&self) -> bool {
        matches!(self, Self::Gradient { .. })
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Blank => "Blank (mask)",
            Self::Char { .. } => "Character",
            Self::Gradient { .. } => "Gradient",
        }
    }

    pub fn preview(&self) -> String {
        match self {
            Self::None => "∅".to_string(),
            Self::Blank => "␠".to_string(),
            Self::Char { ch } => ch.to_string(),
            Self::Gradient { ramp, reverse, .. } => {
                let iter: Vec<char> = if *reverse {
                    ramp.chars().rev().collect()
                } else {
                    ramp.chars().collect()
                };
                iter.into_iter()
                    .map(|c| if c == ' ' { '␠' } else { c })
                    .collect()
            }
        }
    }

    /// Samples the fill character at local offset `(dx, dy)` inside a `w × h` fill region.
    pub fn sample(&self, dx: usize, dy: usize, w: usize, h: usize) -> Option<char> {
        match self {
            Self::None => None,
            Self::Blank => Some(' '),
            Self::Char { ch } => Some(*ch),
            Self::Gradient {
                ramp,
                direction,
                reverse,
            } => {
                let chars: Vec<char> = ramp.chars().collect();
                let n = chars.len();
                if n == 0 {
                    return None;
                }
                if n == 1 {
                    return Some(chars[0]);
                }
                let u = if w <= 1 {
                    0.0
                } else {
                    dx as f32 / (w - 1) as f32
                };
                let v = if h <= 1 {
                    0.0
                } else {
                    dy as f32 / (h - 1) as f32
                };
                let mut t = match direction {
                    AsciiGradientDirection::Horizontal => u,
                    AsciiGradientDirection::Vertical => v,
                    AsciiGradientDirection::DiagonalDown => (u + v) * 0.5,
                    AsciiGradientDirection::DiagonalUp => (u + (1.0 - v)) * 0.5,
                    AsciiGradientDirection::Radial => {
                        ((u - 0.5).hypot(v - 0.5) * 2.0).clamp(0.0, 1.0)
                    }
                };
                if *reverse {
                    t = 1.0 - t;
                }
                let idx = (t * n as f32).floor().clamp(0.0, (n - 1) as f32) as usize;
                chars.get(idx).copied()
            }
        }
    }

    /// Parses `"none"`, `"blank"` / `"space"`, `"gradient:<ramp>"`,
    /// `"gradient:<direction>:<ramp>"`, `"gradient:<direction>:reverse:<ramp>"`,
    /// or uses the first non-control character.
    pub fn parse_shorthand(value: &str) -> Self {
        let lower = value.to_ascii_lowercase();
        if let Some(rest_start) = lower
            .strip_prefix("gradient:")
            .map(|_| "gradient:".len())
        {
            let rest = &value[rest_start..];
            let mut direction = AsciiGradientDirection::Horizontal;
            let mut reverse = false;
            let mut ramp_part = rest;
            if let Some((first, after_first)) = rest.split_once(':')
                && let Some(dir) = AsciiGradientDirection::parse_str(first)
            {
                direction = dir;
                ramp_part = after_first;
                if let Some((second, after_second)) = after_first.split_once(':')
                    && matches!(
                        second.trim().to_ascii_lowercase().as_str(),
                        "reverse" | "rev"
                    )
                {
                    reverse = true;
                    ramp_part = after_second;
                }
            }
            let ramp: String = ramp_part.chars().filter(|c| !c.is_control()).collect();
            if ramp.is_empty() {
                return Self::default_gradient();
            }
            return Self::Gradient {
                ramp,
                direction,
                reverse,
            };
        }

        let trimmed = value.trim();
        match trimmed.to_ascii_lowercase().as_str() {
            "" | "none" | "transparent" => Self::None,
            "blank" | "space" | "mask" => Self::Blank,
            _ => trimmed
                .chars()
                .find(|c| !c.is_control())
                .map(|ch| Self::Char { ch })
                .unwrap_or(Self::None),
        }
    }
}

/// Stroke mode for vector ASCII layers (`Rect`, `Line`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AsciiStroke {
    None,
    Box { style: AsciiBoxStyle },
    Char { ch: char },
}

impl Default for AsciiStroke {
    fn default() -> Self {
        Self::Box {
            style: AsciiBoxStyle::Light,
        }
    }
}

impl AsciiStroke {
    pub fn preview(self) -> String {
        match self {
            Self::None => "∅".to_string(),
            Self::Box { style } => style.preview().to_string(),
            Self::Char { ch } => format!("{ch}{ch}{ch}"),
        }
    }

    pub fn parse_shorthand(value: &str) -> Self {
        let trimmed = value.trim();
        match trimmed.to_ascii_lowercase().as_str() {
            "" | "none" => Self::None,
            "light" => Self::Box {
                style: AsciiBoxStyle::Light,
            },
            "heavy" => Self::Box {
                style: AsciiBoxStyle::Heavy,
            },
            "double" => Self::Box {
                style: AsciiBoxStyle::Double,
            },
            "rounded" => Self::Box {
                style: AsciiBoxStyle::Rounded,
            },
            "dashed" => Self::Box {
                style: AsciiBoxStyle::Dashed,
            },
            "ascii" | "plain" => Self::Box {
                style: AsciiBoxStyle::Ascii,
            },
            _ => trimmed
                .chars()
                .find(|c| !c.is_control())
                .map(|ch| Self::Char { ch })
                .unwrap_or_default(),
        }
    }
}

/// Horizontal text alignment for [`AsciiLayerKind::Text`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AsciiTextAlign {
    #[default]
    Left,
    Center,
    Right,
}

impl AsciiTextAlign {
    pub const ALL: [Self; 3] = [Self::Left, Self::Center, Self::Right];

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Center => "Center",
            Self::Right => "Right",
        }
    }
}

/// A single layer/object inside an [`AsciiArtboard`]'s non-destructive scene.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsciiLayer {
    pub id: u32,
    pub name: String,
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default)]
    pub locked: bool,
    pub kind: AsciiLayerKind,
}

fn default_true() -> bool {
    true
}

/// Geometry and styling variants for an [`AsciiLayer`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AsciiLayerKind {
    Rect {
        x: i32,
        y: i32,
        width: usize,
        height: usize,
        #[serde(default)]
        fill: AsciiFill,
        #[serde(default)]
        stroke: AsciiStroke,
        #[serde(default)]
        border_radius: u8,
        #[serde(default)]
        shadow: bool,
        #[serde(default = "default_true")]
        merge_junctions: bool,
    },
    Ellipse {
        x: i32,
        y: i32,
        width: usize,
        height: usize,
        #[serde(default)]
        fill: AsciiFill,
        #[serde(default = "default_ellipse_stroke")]
        stroke: Option<char>,
    },
    Diamond {
        x: i32,
        y: i32,
        width: usize,
        height: usize,
        #[serde(default)]
        fill: AsciiFill,
        #[serde(default = "default_diamond_stroke")]
        stroke: Option<char>,
    },
    Line {
        x0: i32,
        y0: i32,
        x1: i32,
        y1: i32,
        #[serde(default)]
        stroke: AsciiStroke,
        #[serde(default)]
        elbow: bool,
        #[serde(default)]
        arrow_start: bool,
        #[serde(default)]
        arrow_end: bool,
        #[serde(default = "default_true")]
        merge_junctions: bool,
    },
    Text {
        x: i32,
        y: i32,
        #[serde(default)]
        width: usize,
        #[serde(default)]
        text: String,
        #[serde(default)]
        align: AsciiTextAlign,
        #[serde(default)]
        banner_font: Option<AsciiBannerFont>,
    },
    Table {
        x: i32,
        y: i32,
        width: usize,
        height: usize,
        #[serde(default)]
        cols: usize,
        #[serde(default)]
        rows: usize,
        #[serde(default)]
        style: AsciiBoxStyle,
        #[serde(default)]
        fill: AsciiFill,
    },
    Stamp {
        x: i32,
        y: i32,
        stamp_id: String,
        #[serde(default)]
        style: AsciiBoxStyle,
        #[serde(default)]
        fill: AsciiFill,
    },
    Image {
        x: i32,
        y: i32,
        width: usize,
        height: usize,
        #[serde(default)]
        source_label: String,
        content: String,
        #[serde(default)]
        transparent_spaces: bool,
    },
    Paint {
        width: usize,
        height: usize,
        content: String,
    },
}

fn default_ellipse_stroke() -> Option<char> {
    Some('o')
}

fn default_diamond_stroke() -> Option<char> {
    Some('*')
}

impl AsciiLayer {
    /// Returns the axis-aligned bounding box `(x, y, width, height)` in grid cells.
    pub fn bounds(&self) -> (i32, i32, usize, usize) {
        match &self.kind {
            AsciiLayerKind::Rect {
                x, y, width, height, ..
            }
            | AsciiLayerKind::Ellipse {
                x, y, width, height, ..
            }
            | AsciiLayerKind::Diamond {
                x, y, width, height, ..
            }
            | AsciiLayerKind::Table {
                x, y, width, height, ..
            }
            | AsciiLayerKind::Image {
                x, y, width, height, ..
            } => (*x, *y, (*width).max(1), (*height).max(1)),
            AsciiLayerKind::Line { x0, y0, x1, y1, .. } => {
                let min_x = (*x0).min(*x1);
                let min_y = (*y0).min(*y1);
                let w = ((*x0).max(*x1) - min_x + 1).max(1) as usize;
                let h = ((*y0).max(*y1) - min_y + 1).max(1) as usize;
                (min_x, min_y, w, h)
            }
            AsciiLayerKind::Text {
                x,
                y,
                width,
                text,
                banner_font,
                ..
            } => {
                let lines = text_layer_lines(text, *width, *banner_font);
                let max_line = lines.iter().map(|l| l.chars().count()).max().unwrap_or(1);
                let w = (*width).max(max_line).max(1);
                let h = lines.len().max(1);
                (*x, *y, w, h)
            }
            AsciiLayerKind::Stamp { x, y, stamp_id, .. } => {
                let lines = stamp_layer_lines(stamp_id);
                let w = lines.iter().map(|l| l.chars().count()).max().unwrap_or(4);
                let h = lines.len().max(1);
                (*x, *y, w.max(1), h)
            }
            AsciiLayerKind::Paint { width, height, .. } => {
                (0, 0, (*width).max(1), (*height).max(1))
            }
        }
    }

    /// Clamps the layer's bounding box to an inclusive cell rect inside `(grid_w, grid_h)`.
    pub fn clamped_rect(&self, grid_w: usize, grid_h: usize) -> Option<((usize, usize), (usize, usize))> {
        if grid_w == 0 || grid_h == 0 {
            return None;
        }
        let (x, y, w, h) = self.bounds();
        let x1 = x.saturating_add(w as i32 - 1);
        let y1 = y.saturating_add(h as i32 - 1);
        if x1 < 0 || y1 < 0 || x >= grid_w as i32 || y >= grid_h as i32 {
            return None;
        }
        let min_x = x.max(0) as usize;
        let min_y = y.max(0) as usize;
        let max_x = (x1 as usize).min(grid_w - 1);
        let max_y = (y1 as usize).min(grid_h - 1);
        Some(((min_x, min_y), (max_x, max_y)))
    }

    /// Returns `true` if the visible, unlocked layer's bounds intersect `(min_x..=max_x, min_y..=max_y)`.
    pub fn intersects_rect(&self, min_x: i32, min_y: i32, max_x: i32, max_y: i32) -> bool {
        if !self.visible || self.locked {
            return false;
        }
        let (x, y, w, h) = self.bounds();
        let x1 = x.saturating_add(w as i32 - 1);
        let y1 = y.saturating_add(h as i32 - 1);
        x <= max_x && x1 >= min_x && y <= max_y && y1 >= min_y
    }

    /// Returns `true` if the visible, unlocked layer covers cell `(gx, gy)`.
    pub fn hit_test(&self, gx: i32, gy: i32) -> bool {
        if !self.visible || self.locked {
            return false;
        }
        match &self.kind {
            AsciiLayerKind::Rect {
                x,
                y,
                width,
                height,
                fill,
                stroke,
                ..
            } => {
                let w = (*width).max(1) as i32;
                let h = (*height).max(1) as i32;
                if gx < *x || gy < *y || gx >= *x + w || gy >= *y + h {
                    return false;
                }
                if *fill == AsciiFill::None && *stroke != AsciiStroke::None {
                    gx == *x || gx == *x + w - 1 || gy == *y || gy == *y + h - 1
                } else {
                    true
                }
            }
            AsciiLayerKind::Line {
                x0,
                y0,
                x1,
                y1,
                elbow,
                ..
            } => {
                if *elbow && x0 != x1 && y0 != y1 {
                    let dx = (x1 - x0).abs();
                    let dy = (y1 - y0).abs();
                    if dx >= dy {
                        point_near_segment(gx, gy, *x0, *y0, *x1, *y0)
                            || point_near_segment(gx, gy, *x1, *y0, *x1, *y1)
                    } else {
                        point_near_segment(gx, gy, *x0, *y0, *x0, *y1)
                            || point_near_segment(gx, gy, *x0, *y1, *x1, *y1)
                    }
                } else {
                    point_near_segment(gx, gy, *x0, *y0, *x1, *y1)
                }
            }
            AsciiLayerKind::Paint {
                width,
                height,
                content,
            } => {
                if gx < 0 || gy < 0 || gx as usize >= *width || gy as usize >= *height {
                    return false;
                }
                let idx = gy as usize * *width + gx as usize;
                content.chars().nth(idx).is_some_and(|c| c != ' ')
            }
            _ => {
                let (x, y, w, h) = self.bounds();
                gx >= x && gy >= y && gx < x + w as i32 && gy < y + h as i32
            }
        }
    }

    /// Moves the layer by `(dx, dy)` grid cells.
    pub fn translate(&mut self, dx: i32, dy: i32) {
        if dx == 0 && dy == 0 {
            return;
        }
        match &mut self.kind {
            AsciiLayerKind::Rect { x, y, .. }
            | AsciiLayerKind::Ellipse { x, y, .. }
            | AsciiLayerKind::Diamond { x, y, .. }
            | AsciiLayerKind::Text { x, y, .. }
            | AsciiLayerKind::Table { x, y, .. }
            | AsciiLayerKind::Stamp { x, y, .. }
            | AsciiLayerKind::Image { x, y, .. } => {
                *x = x.saturating_add(dx);
                *y = y.saturating_add(dy);
            }
            AsciiLayerKind::Line { x0, y0, x1, y1, .. } => {
                *x0 = x0.saturating_add(dx);
                *y0 = y0.saturating_add(dy);
                *x1 = x1.saturating_add(dx);
                *y1 = y1.saturating_add(dy);
            }
            AsciiLayerKind::Paint {
                width,
                height,
                content,
            } => {
                let w = *width;
                let h = *height;
                let src: Vec<char> = content.chars().collect();
                let mut dst = vec![' '; w * h];
                for sy in 0..h {
                    let ny = sy as i32 + dy;
                    if ny < 0 || ny as usize >= h {
                        continue;
                    }
                    for sx in 0..w {
                        let nx = sx as i32 + dx;
                        if nx < 0 || nx as usize >= w {
                            continue;
                        }
                        if let Some(&ch) = src.get(sy * w + sx) {
                            dst[ny as usize * w + nx as usize] = ch;
                        }
                    }
                }
                *content = dst.into_iter().collect();
            }
        }
    }

    /// Sets the layer's outer bounds `(x, y, w, h)` for resize handles.
    pub fn set_bounds(&mut self, nx: i32, ny: i32, nw: usize, nh: usize) {
        let nw = nw.max(1);
        let nh = nh.max(1);
        match &mut self.kind {
            AsciiLayerKind::Rect {
                x, y, width, height, ..
            }
            | AsciiLayerKind::Ellipse {
                x, y, width, height, ..
            }
            | AsciiLayerKind::Diamond {
                x, y, width, height, ..
            }
            | AsciiLayerKind::Table {
                x, y, width, height, ..
            } => {
                *x = nx;
                *y = ny;
                *width = nw;
                *height = nh;
            }
            AsciiLayerKind::Line { x0, y0, x1, y1, .. } => {
                let flip_x = *x1 < *x0;
                let flip_y = *y1 < *y0;
                let right = nx + nw as i32 - 1;
                let bottom = ny + nh as i32 - 1;
                if flip_x {
                    *x0 = right;
                    *x1 = nx;
                } else {
                    *x0 = nx;
                    *x1 = right;
                }
                if flip_y {
                    *y0 = bottom;
                    *y1 = ny;
                } else {
                    *y0 = ny;
                    *y1 = bottom;
                }
            }
            AsciiLayerKind::Text { x, y, width, .. } => {
                *x = nx;
                *y = ny;
                *width = nw;
            }
            AsciiLayerKind::Stamp { x, y, .. } | AsciiLayerKind::Image { x, y, .. } => {
                *x = nx;
                *y = ny;
            }
            AsciiLayerKind::Paint { .. } => {}
        }
    }

    /// Returns `true` when the layer's geometry supports resizing via 8-point handles.
    pub fn is_resizable(&self) -> bool {
        matches!(
            self.kind,
            AsciiLayerKind::Rect { .. }
                | AsciiLayerKind::Ellipse { .. }
                | AsciiLayerKind::Diamond { .. }
                | AsciiLayerKind::Line { .. }
                | AsciiLayerKind::Table { .. }
                | AsciiLayerKind::Text { .. }
        )
    }

    /// Tabler outline icon name representing this layer's kind.
    pub fn kind_icon(&self) -> &'static str {
        match &self.kind {
            AsciiLayerKind::Rect { .. } => "rectangle",
            AsciiLayerKind::Ellipse { .. } => "circle",
            AsciiLayerKind::Diamond { .. } => "diamond",
            AsciiLayerKind::Line { .. } => "arrow-elbow-right",
            AsciiLayerKind::Text { .. } => "letter-t",
            AsciiLayerKind::Table { .. } => "table",
            AsciiLayerKind::Stamp { .. } => "components",
            AsciiLayerKind::Image { .. } => "photo",
            AsciiLayerKind::Paint { .. } => "brush",
        }
    }

    /// Compact summary text shown in the Layers list.
    pub fn summary(&self) -> String {
        match &self.kind {
            AsciiLayerKind::Rect {
                width,
                height,
                border_radius,
                ..
            } => {
                if *border_radius > 0 {
                    format!("{width}×{height} · r{border_radius}")
                } else {
                    format!("{width}×{height}")
                }
            }
            AsciiLayerKind::Ellipse { width, height, .. }
            | AsciiLayerKind::Diamond { width, height, .. }
            | AsciiLayerKind::Table { width, height, .. }
            | AsciiLayerKind::Image { width, height, .. } => format!("{width}×{height}"),
            AsciiLayerKind::Line { elbow, arrow_end, .. } => match (*elbow, *arrow_end) {
                (true, true) => "Elbow →".to_string(),
                (false, true) => "Line →".to_string(),
                (true, false) => "Elbow".to_string(),
                (false, false) => "Line".to_string(),
            },
            AsciiLayerKind::Text {
                banner_font: Some(font),
                ..
            } => format!("Banner · {}", font.label()),
            AsciiLayerKind::Text { text, .. } => {
                let first = text.lines().next().unwrap_or("").trim();
                if first.is_empty() {
                    "Empty text".to_string()
                } else {
                    let s: String = first.chars().take(18).collect();
                    s
                }
            }
            AsciiLayerKind::Stamp { stamp_id, .. } => stamp_id.clone(),
            AsciiLayerKind::Paint { .. } => "Paint".to_string(),
        }
    }
}

fn point_near_segment(px: i32, py: i32, x0: i32, y0: i32, x1: i32, y1: i32) -> bool {
    let (ax, ay, bx, by) = (x0 as f32, y0 as f32, x1 as f32, y1 as f32);
    let dx = bx - ax;
    let dy = by - ay;
    let len_sq = dx * dx + dy * dy;
    if len_sq < 1e-4 {
        return (px - x0).abs() <= 1 && (py - y0).abs() <= 1;
    }
    let t = (((px as f32 - ax) * dx + (py as f32 - ay) * dy) / len_sq).clamp(0.0, 1.0);
    let cx = ax + t * dx;
    let cy = ay + t * dy;
    (px as f32 - cx).hypot(py as f32 - cy) <= 1.15
}

fn stamp_layer_lines(stamp_id: &str) -> Vec<&'static str> {
    if stamp_id == "tree" {
        return vec!["├── ", "├── ", "└── "];
    }
    find_ascii_ui_stamp(stamp_id)
        .map(|s| s.lines.to_vec())
        .unwrap_or_default()
}

fn text_layer_lines(
    text: &str,
    wrap_width: usize,
    banner_font: Option<AsciiBannerFont>,
) -> Vec<String> {
    if let Some(font) = banner_font {
        return render_ascii_banner(text, font);
    }
    let mut out = Vec::new();
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if wrap_width == 0 || line.chars().count() <= wrap_width {
            out.push(line.to_string());
        } else {
            let mut cur = String::new();
            let mut count = 0usize;
            for ch in line.chars() {
                if count >= wrap_width {
                    out.push(std::mem::take(&mut cur));
                    count = 0;
                }
                cur.push(ch);
                count += 1;
            }
            if !cur.is_empty() {
                out.push(cur);
            }
        }
    }
    out
}

/// Composites all visible layers of `board` from bottom to top into `board.cells`.
pub fn composite_layers(board: &mut AsciiArtboard) {
    let w = board.grid_width;
    let h = board.grid_height;
    let mut cells = vec![' '; w * h];
    let layers = board.layers.clone();
    board.cells = Arc::new(cells);

    for layer in &layers {
        if !layer.visible {
            continue;
        }
        render_layer(board, layer);
    }
    cells = std::mem::take(Arc::make_mut(&mut board.cells));
    board.cells = Arc::new(cells);
}

fn set_signed(board: &mut AsciiArtboard, x: i32, y: i32, ch: char) {
    if x >= 0 && y >= 0 && (x as usize) < board.grid_width && (y as usize) < board.grid_height {
        board.set_char(x as usize, y as usize, ch);
    }
}

fn box_corners_and_edges(style: AsciiBoxStyle) -> (char, char, char, char, char, char) {
    match style {
        AsciiBoxStyle::Light => ('─', '│', '┌', '┐', '└', '┘'),
        AsciiBoxStyle::Heavy => ('━', '┃', '┏', '┓', '┗', '┛'),
        AsciiBoxStyle::Double => ('═', '║', '╔', '╗', '╚', '╝'),
        AsciiBoxStyle::Rounded => ('─', '│', '╭', '╮', '╰', '╯'),
        AsciiBoxStyle::Dashed => ('╌', '╎', '┌', '┐', '└', '┘'),
        AsciiBoxStyle::Ascii => ('-', '|', '+', '+', '+', '+'),
    }
}

fn inside_rounded_mask(dx: usize, dy: usize, w: usize, h: usize, r: usize) -> bool {
    if r == 0 {
        return true;
    }
    let rx = if dx < r {
        Some(r - 1 - dx)
    } else if dx >= w.saturating_sub(r) {
        Some(dx - (w - r))
    } else {
        None
    };
    let ry = if dy < r {
        Some(r - 1 - dy)
    } else if dy >= h.saturating_sub(r) {
        Some(dy - (h - r))
    } else {
        None
    };
    if let (Some(cx), Some(cy)) = (rx, ry) {
        if r == 1 {
            return true;
        }
        let dist = ((cx as f32) + 0.5).hypot((cy as f32) + 0.5);
        dist <= (r as f32) - 0.15
    } else {
        true
    }
}

#[allow(clippy::too_many_arguments)]
fn render_rect_layer(
    board: &mut AsciiArtboard,
    x: i32,
    y: i32,
    w: usize,
    h: usize,
    fill: &AsciiFill,
    stroke: AsciiStroke,
    border_radius: u8,
    shadow: bool,
    merge_junctions: bool,
) {
    let w = w.max(1);
    let h = h.max(1);
    let max_r = if w >= 2 && h >= 2 {
        (w.saturating_sub(2) / 2)
            .min(h.saturating_sub(2) / 2)
            .max(1)
    } else {
        0
    };
    let r = (border_radius as usize).min(max_r);

    // 1. Optional drop shadow
    if shadow {
        for dy in 0..h {
            for dx in 0..w {
                if inside_rounded_mask(dx, dy, w, h, r) {
                    set_signed(board, x + dx as i32 + 1, y + dy as i32 + 1, '░');
                }
            }
        }
    }

    // 2. Fill
    if *fill != AsciiFill::None {
        let inset = usize::from(stroke != AsciiStroke::None && w >= 3 && h >= 3);
        let fw = w.saturating_sub(inset * 2).max(1);
        let fh = h.saturating_sub(inset * 2).max(1);
        for dy in 0..h {
            for dx in 0..w {
                if inside_rounded_mask(dx, dy, w, h, r) {
                    let sdx = dx.saturating_sub(inset).min(fw - 1);
                    let sdy = dy.saturating_sub(inset).min(fh - 1);
                    if let Some(ch) = fill.sample(sdx, sdy, fw, fh) {
                        set_signed(board, x + dx as i32, y + dy as i32, ch);
                    }
                }
            }
        }
    }

    // 3. Stroke
    match stroke {
        AsciiStroke::None => {}
        AsciiStroke::Char { ch } => {
            for dy in 0..h {
                for dx in 0..w {
                    if !inside_rounded_mask(dx, dy, w, h, r) {
                        continue;
                    }
                    let is_edge = dx == 0
                        || dy == 0
                        || dx + 1 == w
                        || dy + 1 == h
                        || !inside_rounded_mask(dx - 1, dy, w, h, r)
                        || !inside_rounded_mask(dx + 1, dy, w, h, r)
                        || !inside_rounded_mask(dx, dy - 1, w, h, r)
                        || !inside_rounded_mask(dx, dy + 1, w, h, r);
                    if is_edge {
                        set_signed(board, x + dx as i32, y + dy as i32, ch);
                    }
                }
            }
        }
        AsciiStroke::Box { style } => {
            let (hc, vc, tl, tr, bl, br) = box_corners_and_edges(style);
            let is_ascii = style == AsciiBoxStyle::Ascii;
            let rtl = if is_ascii { '/' } else { '╭' };
            let rtr = if is_ascii { '\\' } else { '╮' };
            let rbl = if is_ascii { '\\' } else { '╰' };
            let rbr = if is_ascii { '/' } else { '╯' };

            if r == 0
                && merge_junctions
                && x >= 0
                && y >= 0
                && (x as usize) + w <= board.grid_width
                && (y as usize) + h <= board.grid_height
            {
                draw_rect(
                    board,
                    x as usize,
                    y as usize,
                    x as usize + w - 1,
                    y as usize + h - 1,
                    style,
                );
                return;
            }

            if r <= 1 {
                let (c_tl, c_tr, c_bl, c_br) = if r == 1 {
                    (rtl, rtr, rbl, rbr)
                } else {
                    (tl, tr, bl, br)
                };
                for dx in 1..w.saturating_sub(1) {
                    set_signed(board, x + dx as i32, y, hc);
                    set_signed(board, x + dx as i32, y + h as i32 - 1, hc);
                }
                for dy in 1..h.saturating_sub(1) {
                    set_signed(board, x, y + dy as i32, vc);
                    set_signed(board, x + w as i32 - 1, y + dy as i32, vc);
                }
                set_signed(board, x, y, c_tl);
                if w > 1 {
                    set_signed(board, x + w as i32 - 1, y, c_tr);
                }
                if h > 1 {
                    set_signed(board, x, y + h as i32 - 1, c_bl);
                }
                if w > 1 && h > 1 {
                    set_signed(board, x + w as i32 - 1, y + h as i32 - 1, c_br);
                }
                return;
            }

            // Rounded rectangle with r >= 2: pick crisp arc glyph for every boundary cell.
            for dy in 0..h {
                for dx in 0..w {
                    if !inside_rounded_mask(dx, dy, w, h, r) {
                        continue;
                    }
                    let n_in = dy > 0 && inside_rounded_mask(dx, dy - 1, w, h, r);
                    let s_in = dy + 1 < h && inside_rounded_mask(dx, dy + 1, w, h, r);
                    let w_in = dx > 0 && inside_rounded_mask(dx - 1, dy, w, h, r);
                    let e_in = dx + 1 < w && inside_rounded_mask(dx + 1, dy, w, h, r);
                    if n_in && s_in && w_in && e_in {
                        continue;
                    }
                    let ch = match (dx < r, dy < r, dx >= w - r, dy >= h - r) {
                        (true, true, _, _) => {
                            if !n_in && !w_in {
                                rtl
                            } else if !n_in {
                                hc
                            } else if !w_in {
                                vc
                            } else {
                                rtl
                            }
                        }
                        (_, true, true, _) => {
                            if !n_in && !e_in {
                                rtr
                            } else if !n_in {
                                hc
                            } else if !e_in {
                                vc
                            } else {
                                rtr
                            }
                        }
                        (true, _, _, true) => {
                            if !s_in && !w_in {
                                rbl
                            } else if !s_in {
                                hc
                            } else if !w_in {
                                vc
                            } else {
                                rbl
                            }
                        }
                        (_, _, true, true) => {
                            if !s_in && !e_in {
                                rbr
                            } else if !s_in {
                                hc
                            } else if !e_in {
                                vc
                            } else {
                                rbr
                            }
                        }
                        _ => {
                            if dy == 0 || dy + 1 == h {
                                hc
                            } else {
                                vc
                            }
                        }
                    };
                    set_signed(board, x + dx as i32, y + dy as i32, ch);
                }
            }
        }
    }
}

fn fill_rect_backing(
    board: &mut AsciiArtboard,
    x: i32,
    y: i32,
    w: usize,
    h: usize,
    fill: &AsciiFill,
) {
    if *fill == AsciiFill::None {
        return;
    }
    for dy in 0..h {
        for dx in 0..w {
            if let Some(ch) = fill.sample(dx, dy, w, h) {
                set_signed(board, x + dx as i32, y + dy as i32, ch);
            }
        }
    }
}

fn render_layer(board: &mut AsciiArtboard, layer: &AsciiLayer) {
    let (gw, gh) = (board.grid_width, board.grid_height);
    if gw == 0 || gh == 0 {
        return;
    }
    match &layer.kind {
        AsciiLayerKind::Rect {
            x,
            y,
            width,
            height,
            fill,
            stroke,
            border_radius,
            shadow,
            merge_junctions,
        } => render_rect_layer(
            board,
            *x,
            *y,
            *width,
            *height,
            fill,
            *stroke,
            *border_radius,
            *shadow,
            *merge_junctions,
        ),
        AsciiLayerKind::Ellipse {
            x,
            y,
            width,
            height,
            fill,
            stroke,
        } => {
            let w = (*width).max(1);
            let h = (*height).max(1);
            if *fill != AsciiFill::None {
                let cx = (w - 1) as f32 * 0.5;
                let cy = (h - 1) as f32 * 0.5;
                let rx = (w as f32 * 0.5).max(0.5);
                let ry = (h as f32 * 0.5).max(0.5);
                for dy in 0..h {
                    for dx in 0..w {
                        let nx = (dx as f32 - cx) / rx;
                        let ny = (dy as f32 - cy) / ry;
                        if nx * nx + ny * ny <= 1.05
                            && let Some(fch) = fill.sample(dx, dy, w, h)
                        {
                            set_signed(board, *x + dx as i32, *y + dy as i32, fch);
                        }
                    }
                }
            }
            if let Some(sch) = stroke {
                let x0 = (*x).clamp(0, gw as i32 - 1) as usize;
                let y0 = (*y).clamp(0, gh as i32 - 1) as usize;
                let x1 = (*x + w as i32 - 1).clamp(0, gw as i32 - 1) as usize;
                let y1 = (*y + h as i32 - 1).clamp(0, gh as i32 - 1) as usize;
                draw_ellipse(board, x0, y0, x1, y1, *sch);
            }
        }
        AsciiLayerKind::Diamond {
            x,
            y,
            width,
            height,
            fill,
            stroke,
        } => {
            let w = (*width).max(1);
            let h = (*height).max(1);
            if *fill != AsciiFill::None {
                let cx = (w - 1) as f32 * 0.5;
                let cy = (h - 1) as f32 * 0.5;
                let rx = (cx).max(0.5);
                let ry = (cy).max(0.5);
                for dy in 0..h {
                    for dx in 0..w {
                        let d = (dx as f32 - cx).abs() / rx + (dy as f32 - cy).abs() / ry;
                        if d <= 1.05
                            && let Some(fch) = fill.sample(dx, dy, w, h)
                        {
                            set_signed(board, *x + dx as i32, *y + dy as i32, fch);
                        }
                    }
                }
            }
            if let Some(sch) = stroke {
                let x0 = (*x).clamp(0, gw as i32 - 1) as usize;
                let y0 = (*y).clamp(0, gh as i32 - 1) as usize;
                let x1 = (*x + w as i32 - 1).clamp(0, gw as i32 - 1) as usize;
                let y1 = (*y + h as i32 - 1).clamp(0, gh as i32 - 1) as usize;
                draw_diamond(board, x0, y0, x1, y1, *sch);
            }
        }
        AsciiLayerKind::Line {
            x0,
            y0,
            x1,
            y1,
            stroke,
            elbow,
            arrow_start,
            arrow_end,
            merge_junctions: _,
        } => {
            let (style, glyph) = match stroke {
                AsciiStroke::None => return,
                AsciiStroke::Box { style } => (*style, '+'),
                AsciiStroke::Char { ch } => (AsciiBoxStyle::Ascii, *ch),
            };
            let cx0 = (*x0).clamp(0, gw as i32 - 1) as usize;
            let cy0 = (*y0).clamp(0, gh as i32 - 1) as usize;
            let cx1 = (*x1).clamp(0, gw as i32 - 1) as usize;
            let cy1 = (*y1).clamp(0, gh as i32 - 1) as usize;
            let is_ascii = style == AsciiBoxStyle::Ascii;
            let (ae, aw, as_, an) = if is_ascii {
                ('>', '<', 'v', '^')
            } else {
                ('▶', '◀', '▼', '▲')
            };

            if let AsciiStroke::Char { ch } = stroke {
                if *elbow && cx0 != cx1 && cy0 != cy1 {
                    let dx = (cx1 as isize - cx0 as isize).abs();
                    let dy = (cy1 as isize - cy0 as isize).abs();
                    if dx >= dy {
                        draw_line_styled(board, cx0, cy0, cx1, cy0, *ch, AsciiBoxStyle::Ascii);
                        draw_line_styled(board, cx1, cy0, cx1, cy1, *ch, AsciiBoxStyle::Ascii);
                    } else {
                        draw_line_styled(board, cx0, cy0, cx0, cy1, *ch, AsciiBoxStyle::Ascii);
                        draw_line_styled(board, cx0, cy1, cx1, cy1, *ch, AsciiBoxStyle::Ascii);
                    }
                } else {
                    draw_line_styled(board, cx0, cy0, cx1, cy1, *ch, AsciiBoxStyle::Ascii);
                }
            } else if *elbow && cx0 != cx1 && cy0 != cy1 {
                let dx = (cx1 as isize - cx0 as isize).abs();
                let dy = (cy1 as isize - cy0 as isize).abs();
                if dx >= dy {
                    draw_line_styled(board, cx0, cy0, cx1, cy0, glyph, style);
                    draw_line_styled(board, cx1, cy0, cx1, cy1, glyph, style);
                } else {
                    draw_line_styled(board, cx0, cy0, cx0, cy1, glyph, style);
                    draw_line_styled(board, cx0, cy1, cx1, cy1, glyph, style);
                }
            } else {
                draw_line_styled(board, cx0, cy0, cx1, cy1, glyph, style);
            }

            if *arrow_end && (cx0 != cx1 || cy0 != cy1) {
                let head = if *elbow && cx0 != cx1 && cy0 != cy1 {
                    let dx = (cx1 as isize - cx0 as isize).abs();
                    let dy = (cy1 as isize - cy0 as isize).abs();
                    if dx >= dy {
                        if cy1 > cy0 { as_ } else { an }
                    } else if cx1 > cx0 {
                        ae
                    } else {
                        aw
                    }
                } else if (cx1 as isize - cx0 as isize).abs() >= (cy1 as isize - cy0 as isize).abs()
                {
                    if cx1 >= cx0 { ae } else { aw }
                } else if cy1 >= cy0 {
                    as_
                } else {
                    an
                };
                board.set_char(cx1, cy1, head);
            }
            if *arrow_start && (cx0 != cx1 || cy0 != cy1) {
                let head = if (cx1 as isize - cx0 as isize).abs()
                    >= (cy1 as isize - cy0 as isize).abs()
                {
                    if cx0 < cx1 { aw } else { ae }
                } else if cy0 < cy1 {
                    an
                } else {
                    as_
                };
                board.set_char(cx0, cy0, head);
            }
        }
        AsciiLayerKind::Text {
            x,
            y,
            width,
            text,
            align,
            banner_font,
        } => {
            let lines = text_layer_lines(text, *width, *banner_font);
            let box_w = (*width)
                .max(lines.iter().map(|l| l.chars().count()).max().unwrap_or(0));
            for (row, line) in lines.iter().enumerate() {
                let len = line.chars().count();
                let pad_left = match align {
                    AsciiTextAlign::Left => 0,
                    AsciiTextAlign::Center => box_w.saturating_sub(len) / 2,
                    AsciiTextAlign::Right => box_w.saturating_sub(len),
                };
                for (col, ch) in line.chars().enumerate() {
                    if ch != ' ' {
                        set_signed(board, *x + (pad_left + col) as i32, *y + row as i32, ch);
                    }
                }
            }
        }
        AsciiLayerKind::Table {
            x,
            y,
            width,
            height,
            cols: _,
            rows: _,
            style,
            fill,
        } => {
            let w = (*width).max(1);
            let h = (*height).max(1);
            fill_rect_backing(board, *x, *y, w, h, fill);
            let raw_x1 = x.saturating_add(w as i32 - 1);
            let raw_y1 = y.saturating_add(h as i32 - 1);
            if raw_x1 < 0 || raw_y1 < 0 || *x >= gw as i32 || *y >= gh as i32 {
                return;
            }
            let x0 = (*x).clamp(0, gw as i32 - 1) as usize;
            let y0 = (*y).clamp(0, gh as i32 - 1) as usize;
            let x1 = raw_x1.clamp(0, gw as i32 - 1) as usize;
            let y1 = raw_y1.clamp(0, gh as i32 - 1) as usize;
            draw_table_sized(board, x0, y0, x1, y1, *style);
        }
        AsciiLayerKind::Stamp {
            x,
            y,
            stamp_id,
            style,
            fill,
        } => {
            let lines = stamp_layer_lines(stamp_id);
            let sw = lines.iter().map(|l| l.chars().count()).max().unwrap_or(1);
            let sh = lines.len().max(1);
            fill_rect_backing(board, *x, *y, sw, sh, fill);
            if *x >= 0 && *y >= 0 {
                if stamp_id == "tree" {
                    draw_tree_template(board, *x as usize, *y as usize, *style);
                } else if let Some(st) = find_ascii_ui_stamp(stamp_id) {
                    stamp_ascii_ui(board, *x as usize, *y as usize, st, *style);
                }
            }
        }
        AsciiLayerKind::Image {
            x,
            y,
            width,
            height,
            content,
            transparent_spaces,
            ..
        } => {
            let iw = (*width).max(1);
            let ih = (*height).max(1);
            let chars: Vec<char> = content.chars().collect();
            for dy in 0..ih {
                for dx in 0..iw {
                    let ch = chars.get(dy * iw + dx).copied().unwrap_or(' ');
                    if *transparent_spaces && ch == ' ' {
                        continue;
                    }
                    set_signed(board, *x + dx as i32, *y + dy as i32, ch);
                }
            }
        }
        AsciiLayerKind::Paint {
            width,
            height,
            content,
        } => {
            let pw = (*width).max(1);
            let ph = (*height).max(1);
            let chars: Vec<char> = content.chars().collect();
            for dy in 0..ph.min(gh) {
                for dx in 0..pw.min(gw) {
                    if let Some(&ch) = chars.get(dy * pw + dx)
                        && ch != ' '
                    {
                        board.set_char(dx, dy, ch);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_layers_render_fill_stroke_radius_and_shadow() {
        let mut board = AsciiArtboard::new();
        board.resize_grid(20, 12);
        let id = board.add_layer(
            "Card",
            AsciiLayerKind::Rect {
                x: 2,
                y: 2,
                width: 10,
                height: 6,
                fill: AsciiFill::Char { ch: '░' },
                stroke: AsciiStroke::Box {
                    style: AsciiBoxStyle::Light,
                },
                border_radius: 1,
                shadow: true,
                merge_junctions: true,
            },
        );
        assert_eq!(board.char_at(2, 2), '╭');
        assert_eq!(board.char_at(11, 2), '╮');
        assert_eq!(board.char_at(2, 7), '╰');
        assert_eq!(board.char_at(11, 7), '╯');
        assert_eq!(board.char_at(5, 4), '░');
        assert_eq!(board.char_at(12, 5), '░'); // shadow

        // Change stroke to custom ASCII char and radius to 2.
        if let Some(layer) = board.layer_mut(id)
            && let AsciiLayerKind::Rect {
                stroke,
                border_radius,
                ..
            } = &mut layer.kind
        {
            *stroke = AsciiStroke::Char { ch: '#' };
            *border_radius = 2;
        }
        board.recompute_cells();
        assert_eq!(board.char_at(2, 2), ' '); // corner clipped by radius 2
        assert_eq!(board.char_at(4, 2), '#');
        assert_eq!(board.hit_test_layer(5, 4), Some(id));
    }

    #[test]
    fn z_order_occlusion_duplicate_flatten_and_legacy_preservation() {
        let mut board = AsciiArtboard::new();
        board.resize_grid(20, 10);
        board.set_char(0, 0, 'X'); // legacy painted cell

        let back = board.add_layer(
            "Back",
            AsciiLayerKind::Rect {
                x: 1,
                y: 1,
                width: 8,
                height: 5,
                fill: AsciiFill::Char { ch: '#' },
                stroke: AsciiStroke::Box {
                    style: AsciiBoxStyle::Light,
                },
                border_radius: 0,
                shadow: false,
                merge_junctions: true,
            },
        );
        // Legacy 'X' was promoted into a Paint layer.
        assert_eq!(board.char_at(0, 0), 'X');
        let front = board.add_layer(
            "Front",
            AsciiLayerKind::Rect {
                x: 3,
                y: 2,
                width: 8,
                height: 5,
                fill: AsciiFill::Blank,
                stroke: AsciiStroke::Box {
                    style: AsciiBoxStyle::Double,
                },
                border_radius: 0,
                shadow: false,
                merge_junctions: false,
            },
        );
        // Front blank fill masks back '#' fill.
        assert_eq!(board.char_at(5, 4), ' ');
        assert_eq!(board.char_at(3, 2), '╔');
        assert_eq!(board.hit_test_layer(5, 4), Some(front));

        assert!(board.move_layer_z(front, -1));
        assert_eq!(board.hit_test_layer(5, 4), Some(back));

        let dup = board.duplicate_layer(front, 2, 1).unwrap();
        assert!(board.layer(dup).is_some());

        assert!(board.flatten_layers());
        assert!(board.layers.is_empty());
        assert_eq!(board.char_at(0, 0), 'X');
    }

    #[test]
    fn is_resizable_matches_layer_kind() {
        let mk = |kind| AsciiLayer {
            id: 1,
            name: "L".to_string(),
            visible: true,
            locked: false,
            kind,
        };
        assert!(
            mk(AsciiLayerKind::Rect {
                x: 0,
                y: 0,
                width: 4,
                height: 3,
                fill: AsciiFill::None,
                stroke: AsciiStroke::default(),
                border_radius: 0,
                shadow: false,
                merge_junctions: true,
            })
            .is_resizable()
        );
        assert!(
            !mk(AsciiLayerKind::Stamp {
                x: 0,
                y: 0,
                stamp_id: "window".to_string(),
                style: AsciiBoxStyle::Light,
                fill: AsciiFill::Blank,
            })
            .is_resizable()
        );
        assert!(
            !mk(AsciiLayerKind::Image {
                x: 0,
                y: 0,
                width: 4,
                height: 2,
                source_label: "img".to_string(),
                content: "####".to_string(),
                transparent_spaces: false,
            })
            .is_resizable()
        );
        assert!(
            !mk(AsciiLayerKind::Paint {
                width: 4,
                height: 2,
                content: "    ".to_string(),
            })
            .is_resizable()
        );
    }

    #[test]
    fn small_rect_renders_rounded_corners() {
        let mut board = AsciiArtboard::new();
        board.add_layer(
            "Small",
            AsciiLayerKind::Rect {
                x: 1,
                y: 1,
                width: 10,
                height: 3,
                fill: AsciiFill::Blank,
                stroke: AsciiStroke::Box {
                    style: AsciiBoxStyle::Light,
                },
                border_radius: 1,
                shadow: false,
                merge_junctions: true,
            },
        );
        assert_eq!(board.char_at(1, 1), '╭');
        assert_eq!(board.char_at(10, 1), '╮');
        assert_eq!(board.char_at(1, 3), '╰');
        assert_eq!(board.char_at(10, 3), '╯');

        board.add_layer(
            "Tiny",
            AsciiLayerKind::Rect {
                x: 14,
                y: 1,
                width: 2,
                height: 2,
                fill: AsciiFill::None,
                stroke: AsciiStroke::Box {
                    style: AsciiBoxStyle::Light,
                },
                border_radius: 1,
                shadow: false,
                merge_junctions: true,
            },
        );
        assert_eq!(board.char_at(14, 1), '╭');
        assert_eq!(board.char_at(15, 1), '╮');
        assert_eq!(board.char_at(14, 2), '╰');
        assert_eq!(board.char_at(15, 2), '╯');
    }

    #[test]
    fn unfilled_rect_is_transparent_and_clicks_through_interior() {
        let mut board = AsciiArtboard::new();
        let inner = board.add_layer(
            "Inner",
            AsciiLayerKind::Rect {
                x: 4,
                y: 3,
                width: 6,
                height: 3,
                fill: AsciiFill::Char { ch: '#' },
                stroke: AsciiStroke::Box {
                    style: AsciiBoxStyle::Light,
                },
                border_radius: 0,
                shadow: false,
                merge_junctions: false,
            },
        );
        let outer = board.add_layer(
            "Outer",
            AsciiLayerKind::Rect {
                x: 1,
                y: 1,
                width: 14,
                height: 8,
                fill: AsciiFill::None,
                stroke: AsciiStroke::Box {
                    style: AsciiBoxStyle::Light,
                },
                border_radius: 0,
                shadow: false,
                merge_junctions: false,
            },
        );
        // Inner '#' fill remains visible through the unfilled outer Rect.
        assert_eq!(board.char_at(6, 4), '#');
        // Clicking inside outer's hollow interior selects inner.
        assert_eq!(board.hit_test_layer(6, 4), Some(inner));
        // Clicking empty space inside outer's hollow interior hits nothing.
        assert_eq!(board.hit_test_layer(2, 2), None);
        // Clicking outer's own border selects outer.
        assert_eq!(board.hit_test_layer(1, 1), Some(outer));
        assert_eq!(board.hit_test_layer(14, 5), Some(outer));
    }

    #[test]
    fn gradient_fill_renders_directions_reverse_shorthand_and_serde() {
        let mut board = AsciiArtboard::new();
        board.add_layer(
            "GradH",
            AsciiLayerKind::Rect {
                x: 0,
                y: 0,
                width: 7,
                height: 3,
                fill: AsciiFill::Gradient {
                    ramp: "█▓▒░ ".to_string(),
                    direction: AsciiGradientDirection::Horizontal,
                    reverse: false,
                },
                stroke: AsciiStroke::Box {
                    style: AsciiBoxStyle::Light,
                },
                border_radius: 0,
                shadow: false,
                merge_junctions: false,
            },
        );
        // Interior spans x=1..=5, sampled across all 5 stops.
        assert_eq!(board.char_at(1, 1), '█');
        assert_eq!(board.char_at(2, 1), '▓');
        assert_eq!(board.char_at(3, 1), '▒');
        assert_eq!(board.char_at(4, 1), '░');
        assert_eq!(board.char_at(5, 1), ' ');

        // Vertical reversed gradient
        let grad_v = AsciiFill::parse_shorthand("gradient:vertical:reverse:@#*.");
        assert_eq!(
            grad_v,
            AsciiFill::Gradient {
                ramp: "@#*.".to_string(),
                direction: AsciiGradientDirection::Vertical,
                reverse: true,
            }
        );
        assert_eq!(grad_v.sample(0, 0, 1, 4), Some('.'));
        assert_eq!(grad_v.sample(0, 3, 1, 4), Some('@'));

        // Trailing space preserved for shorthand without direction.
        let grad_sp = AsciiFill::parse_shorthand("gradient:█▓▒░ ");
        assert_eq!(
            grad_sp,
            AsciiFill::Gradient {
                ramp: "█▓▒░ ".to_string(),
                direction: AsciiGradientDirection::Horizontal,
                reverse: false,
            }
        );
        assert_eq!(grad_sp.preview(), "█▓▒░␠");

        // All directions return valid characters and serde round-trips.
        for dir in AsciiGradientDirection::ALL {
            let f = AsciiFill::Gradient {
                ramp: "█▓▒░".to_string(),
                direction: dir,
                reverse: false,
            };
            assert!(f.sample(2, 2, 5, 5).is_some());
            let json = serde_json::to_string(&f).unwrap();
            let back: AsciiFill = serde_json::from_str(&json).unwrap();
            assert_eq!(f, back);
        }
    }

    #[test]
    fn layers_in_rect_selects_visible_unlocked_intersecting_layers() {
        let mut board = AsciiArtboard::new();
        let a = board.add_layer(
            "A",
            AsciiLayerKind::Rect {
                x: 2,
                y: 2,
                width: 6,
                height: 4,
                fill: AsciiFill::None,
                stroke: AsciiStroke::default(),
                border_radius: 0,
                shadow: false,
                merge_junctions: false,
            },
        );
        let b = board.add_layer(
            "B",
            AsciiLayerKind::Rect {
                x: 6,
                y: 4,
                width: 6,
                height: 4,
                fill: AsciiFill::None,
                stroke: AsciiStroke::default(),
                border_radius: 0,
                shadow: false,
                merge_junctions: false,
            },
        );
        let hidden = board.add_layer(
            "Hidden",
            AsciiLayerKind::Rect {
                x: 3,
                y: 3,
                width: 4,
                height: 3,
                fill: AsciiFill::None,
                stroke: AsciiStroke::default(),
                border_radius: 0,
                shadow: false,
                merge_junctions: false,
            },
        );
        board.layer_mut(hidden).unwrap().visible = false;
        let locked = board.add_layer(
            "Locked",
            AsciiLayerKind::Rect {
                x: 3,
                y: 3,
                width: 4,
                height: 3,
                fill: AsciiFill::None,
                stroke: AsciiStroke::default(),
                border_radius: 0,
                shadow: false,
                merge_junctions: false,
            },
        );
        board.layer_mut(locked).unwrap().locked = true;
        let _outside = board.add_layer(
            "Outside",
            AsciiLayerKind::Rect {
                x: 25,
                y: 15,
                width: 5,
                height: 4,
                fill: AsciiFill::None,
                stroke: AsciiStroke::default(),
                border_radius: 0,
                shadow: false,
                merge_junctions: false,
            },
        );
        assert_eq!(board.layers_in_rect(1, 1, 10, 6), vec![a, b]);
        assert_eq!(board.layers_in_rect(10, 6, 1, 1), vec![a, b]);
        assert_eq!(board.layers_in_rect(15, 1, 20, 4), Vec::<u32>::new());
    }
}
