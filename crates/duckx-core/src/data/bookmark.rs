//! Bookmark payload: labeled canvas anchor card with auto-sizing metrics.

use std::ops::Range;
use std::sync::Arc;

use crate::data::payload::{
    MAX_CORNER_RADIUS, MAX_FONT_SIZE, MAX_LINE_HEIGHT, MIN_FONT_SIZE, MIN_LINE_HEIGHT, Rgba,
};
use crate::math::Vec2;

const LABEL_DEFAULT_CHAR_WIDTH_RATIO: f32 = 0.56;

/// Labeled canvas bookmark marker that resizes to fit its label and lets users jump between sections.
#[derive(Clone, Debug, PartialEq)]
pub struct Bookmark {
    pub label: Arc<str>,
    pub width: f32,
    pub height: f32,
    pub font_size: f32,
    pub line_height: f32,
    pub padding: f32,
    pub fill: Rgba,
    pub stroke: Rgba,
    pub corner_radius: f32,
    pub text_color: Rgba,
}

impl Bookmark {
    pub const DEFAULT_FONT_SIZE: f32 = 14.0;
    pub const DEFAULT_LINE_HEIGHT: f32 = 20.0;
    pub const DEFAULT_PADDING: f32 = 10.0;
    pub const DEFAULT_CORNER_RADIUS: f32 = 6.0;
    pub const MIN_WIDTH: f32 = 64.0;
    pub const MIN_HEIGHT: f32 = 24.0;
    /// Legacy default accent fill (`#e5252a`).
    pub const DEFAULT_FILL: Rgba = Rgba::new(229.0 / 255.0, 37.0 / 255.0, 42.0 / 255.0, 1.0);
    /// Legacy subtle border stroke (`0x0000001f`).
    pub const DEFAULT_STROKE: Rgba = Rgba::new(0.0, 0.0, 0.0, 31.0 / 255.0);
    /// Legacy white label color (`#ffffff`).
    pub const DEFAULT_TEXT_COLOR: Rgba = Rgba::new(1.0, 1.0, 1.0, 1.0);

    pub fn new(label: impl Into<Arc<str>>, fill: Rgba, text_color: Rgba) -> Self {
        let label = label.into();
        let size = Self::size_for_label(
            label.as_ref(),
            Self::DEFAULT_FONT_SIZE,
            Self::DEFAULT_LINE_HEIGHT,
            Self::DEFAULT_PADDING,
        );
        Self {
            label,
            width: size.x,
            height: size.y,
            font_size: Self::DEFAULT_FONT_SIZE,
            line_height: Self::DEFAULT_LINE_HEIGHT,
            padding: Self::DEFAULT_PADDING,
            fill,
            stroke: Self::DEFAULT_STROKE,
            corner_radius: Self::DEFAULT_CORNER_RADIUS,
            text_color,
        }
    }

    /// Estimates card dimensions in world units from character metrics before glyph shaping is available.
    pub fn size_for_label(label: &str, font_size: f32, line_height: f32, padding: f32) -> Vec2 {
        let mut line_count = 0usize;
        let mut longest_line_width = 0.0_f32;
        for line in label.split('\n') {
            line_count += 1;
            longest_line_width = longest_line_width.max(estimate_line_width(line));
        }
        let line_count = line_count.max(1) as f32;
        let longest_line_width = longest_line_width.max(LABEL_DEFAULT_CHAR_WIDTH_RATIO);
        let horizontal_padding = padding.max(0.0) * 2.0;
        let vertical_padding = padding.max(0.0) * 1.2;
        let width =
            (longest_line_width * font_size.max(1.0) + horizontal_padding).max(Self::MIN_WIDTH);
        let height = (line_count * line_height.max(1.0) + vertical_padding).max(Self::MIN_HEIGHT);
        Vec2::new(width, height)
    }

    /// Computes card dimensions from a shaped maximum line width (in unzoomed world units).
    pub fn size_for_measured_width(
        label: &str,
        max_line_width: f32,
        line_height: f32,
        padding: f32,
    ) -> Vec2 {
        let line_count = label.split('\n').count().max(1) as f32;
        let horizontal_padding = padding.max(0.0) * 2.0;
        let vertical_padding = padding.max(0.0) * 1.2;
        // +2.0 slack after ceil avoids spurious soft-wrapping under fractional zoom.
        let width =
            (max_line_width.max(0.0).ceil() + 2.0 + horizontal_padding).max(Self::MIN_WIDTH);
        let height = (line_count * line_height.max(1.0) + vertical_padding).max(Self::MIN_HEIGHT);
        Vec2::new(width, height)
    }

    pub fn recompute_estimated_size(&mut self) {
        let size = Self::size_for_label(
            self.label.as_ref(),
            self.font_size,
            self.line_height,
            self.padding,
        );
        self.width = size.x;
        self.height = size.y;
    }

    pub fn apply_measured_width(&mut self, max_line_width: f32) {
        let size = Self::size_for_measured_width(
            self.label.as_ref(),
            max_line_width,
            self.line_height,
            self.padding,
        );
        self.width = size.x;
        self.height = size.y;
    }

    /// Measures `self.label` via `measurer` and updates `width`/`height` in place.
    pub fn measure_and_apply_width(&mut self, measurer: &mut impl crate::host::TextMeasurer) {
        let measured = measurer.measure_bookmark_max_line_width(self.font_size, &self.label);
        self.apply_measured_width(measured);
    }

    pub fn set_label(&mut self, label: impl Into<Arc<str>>) {
        self.label = label.into();
        self.recompute_estimated_size();
    }

    /// Splices `replacement` into `self.label` at `range`, clamping safely to UTF-8 char boundaries.
    pub fn splice_label(&mut self, range: Range<usize>, replacement: &str) {
        let start = floor_char_boundary(&self.label, range.start);
        let end = ceil_char_boundary(&self.label, range.end).max(start);
        let mut next = String::with_capacity(self.label.len() - (end - start) + replacement.len());
        next.push_str(&self.label[..start]);
        next.push_str(replacement);
        next.push_str(&self.label[end..]);
        self.label = Arc::from(next);
        self.recompute_estimated_size();
    }

    pub fn set_font_size(&mut self, font_size: f32) {
        let ratio = if self.font_size > 0.0 {
            self.line_height / self.font_size
        } else {
            Self::DEFAULT_LINE_HEIGHT / Self::DEFAULT_FONT_SIZE
        };
        let fs = if font_size.is_finite() {
            font_size.clamp(MIN_FONT_SIZE, 512.0)
        } else {
            Self::DEFAULT_FONT_SIZE
        };
        self.font_size = fs;
        self.line_height = (fs * ratio).clamp(10.0, 1024.0);
        self.recompute_estimated_size();
    }

    pub fn set_padding(&mut self, padding: f32) {
        self.padding = if padding.is_finite() {
            padding.clamp(0.0, 255.0)
        } else {
            Self::DEFAULT_PADDING
        };
        self.recompute_estimated_size();
    }

    pub fn set_corner_radius(&mut self, radius: f32) {
        self.corner_radius = if radius.is_finite() {
            radius.clamp(0.0, 255.0)
        } else {
            Self::DEFAULT_CORNER_RADIUS
        };
    }

    pub fn scale_metrics(&mut self, factor: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let ratio = if self.font_size > 0.0 {
            self.line_height / self.font_size
        } else {
            Self::DEFAULT_LINE_HEIGHT / Self::DEFAULT_FONT_SIZE
        };
        self.font_size = (self.font_size * factor).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        self.line_height = (self.font_size * ratio).clamp(MIN_LINE_HEIGHT, MAX_LINE_HEIGHT);
        self.padding = (self.padding * factor).clamp(0.0, 255.0);
        self.corner_radius = (self.corner_radius * factor).clamp(0.0, MAX_CORNER_RADIUS.min(255.0));
        self.recompute_estimated_size();
    }
}

fn estimate_line_width(line: &str) -> f32 {
    line.chars()
        .map(|ch| match ch {
            ' ' | '\t' => 0.33,
            'i' | 'l' | 'I' | '!' | '|' | '.' | ',' | ':' | ';' | '\'' => 0.28,
            'f' | 'j' | 'r' | 't' => 0.40,
            'm' | 'w' | 'M' | 'W' => 0.82,
            ch if ch.is_ascii_uppercase() => 0.64,
            ch if ch.is_ascii_digit() => 0.56,
            ch if ch.is_ascii() => LABEL_DEFAULT_CHAR_WIDTH_RATIO,
            _ => 0.90,
        })
        .sum()
}

fn floor_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn ceil_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_for_label_respects_minimums_and_multiline_growth() {
        let empty = Bookmark::size_for_label("", 14.0, 20.0, 10.0);
        assert_eq!(empty, Vec2::new(64.0, 32.0));

        let single = Bookmark::size_for_label("Bookmark 1", 14.0, 20.0, 10.0);
        assert!(single.x > 64.0);
        assert_eq!(single.y, 32.0);

        let multi = Bookmark::size_for_label("Line 1\nLonger Second Line", 14.0, 20.0, 10.0);
        assert!(multi.x > single.x);
        assert_eq!(multi.y, 52.0);
    }

    #[test]
    fn size_for_measured_width_adds_slack_and_counts_lines() {
        let sized = Bookmark::size_for_measured_width("A\nB\nC", 112.2, 20.0, 10.0);
        assert_eq!(sized.x, 113.0 + 2.0 + 20.0);
        assert_eq!(sized.y, 3.0 * 20.0 + 12.0);
    }

    #[test]
    fn splice_font_size_padding_and_scale_metrics_update_dimensions() {
        let mut bm = Bookmark::new("Hi", Bookmark::DEFAULT_FILL, Bookmark::DEFAULT_TEXT_COLOR);
        bm.splice_label(2..2, " there\nNext");
        assert_eq!(bm.label.as_ref(), "Hi there\nNext");
        assert!(bm.height > 40.0);

        let initial_w = bm.width;
        bm.set_font_size(28.0);
        assert_eq!(bm.font_size, 28.0);
        assert_eq!(bm.line_height, 40.0);
        assert!(bm.width > initial_w);

        let after_fs_w = bm.width;
        bm.set_padding(20.0);
        assert!(bm.width > after_fs_w);

        bm.scale_metrics(0.5);
        assert_eq!(bm.font_size, 14.0);
        assert_eq!(bm.line_height, 20.0);
        assert_eq!(bm.padding, 10.0);
        assert_eq!(bm.corner_radius, 3.0);
    }
}
