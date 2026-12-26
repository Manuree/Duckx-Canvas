//! Copy Files widget payload: persisted directory-sync configuration,
//! preview scroll/filter state, and FrameBounds scalable metrics.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::data::payload::{MAX_FONT_SIZE, MIN_FONT_SIZE};
use crate::math::Vec2;

/// Copy strategy for checked files in the FROM tree.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyFilesMode {
    /// Copy only files where FROM is newer (`Modified`) or missing in TO (`NewInFrom`).
    #[default]
    Modified,
    /// Copy every checked file in FROM.
    All,
    /// Copy only checked files that do not exist in TO (`NewInFrom`).
    NewOnly,
}

impl CopyFilesMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Modified => "modified",
            Self::All => "all",
            Self::NewOnly => "new_only",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value.to_ascii_lowercase().as_str() {
            "all" => Self::All,
            "new_only" | "newonly" => Self::NewOnly,
            _ => Self::Modified,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Modified => "Modified",
            Self::All => "All",
            Self::NewOnly => "New Only",
        }
    }
}

/// Diff status of a node in the FROM/TO tree comparison.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyFilesNodeStatus {
    Modified,
    #[serde(rename = "new")]
    NewInFrom,
    Older,
    Unchanged,
}

impl CopyFilesNodeStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Modified => "modified",
            Self::NewInFrom => "new",
            Self::Older => "older",
            Self::Unchanged => "unchanged",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "modified" => Some(Self::Modified),
            "new" | "new_in_from" => Some(Self::NewInFrom),
            "older" => Some(Self::Older),
            "unchanged" | "same" => Some(Self::Unchanged),
            _ => None,
        }
    }
}

/// Dominant FROM-side diff status across leaf files (priority: New > Modified > Older > Same).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyFilesSummaryStatus {
    New,
    Modified,
    Older,
    Same,
}

impl CopyFilesSummaryStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::New => "New",
            Self::Modified => "Modified",
            Self::Older => "Older",
            Self::Same => "Same",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Modified => "modified",
            Self::Older => "older",
            Self::Same => "same",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "new" => Some(Self::New),
            "modified" => Some(Self::Modified),
            "older" => Some(Self::Older),
            "same" | "unchanged" => Some(Self::Same),
            _ => None,
        }
    }
}

/// Self-contained Copy Files canvas card payload.
///
/// Transient scan trees and running copy jobs live in the desktop editor's
/// runtime maps; this payload holds only persisted configuration, selection/fold
/// state, summary badge state, preview scroll/filter, and FrameBounds metrics.
#[derive(Clone, Debug, PartialEq)]
pub struct CopyFiles {
    pub label: Arc<str>,
    pub width: f32,
    pub height: f32,
    pub from_path: Arc<str>,
    pub to_path: Arc<str>,
    pub mode: CopyFilesMode,
    pub from_name_column_width: f32,
    pub modal_position: Option<Vec2>,
    pub selected_paths: Vec<Arc<str>>,
    pub auto_select_new: bool,
    pub background_scan_enabled: bool,
    pub background_scan_interval_secs: u32,
    pub from_folder_expansion_overrides: Vec<Arc<str>>,
    pub to_folder_expansion_overrides: Vec<Arc<str>>,
    pub from_summary_status: Option<CopyFilesSummaryStatus>,
    pub last_scan_at: Option<u64>,
    pub scroll_y: f32,
    pub status_filter: Option<CopyFilesNodeStatus>,
    // Scalable FrameBounds metrics (AGENTS.md Rule 7)
    pub corner_radius: f32,
    pub header_height: f32,
    pub row_height: f32,
    pub row_gap: f32,
    pub body_padding: f32,
    pub filter_row_height: f32,
    pub filter_row_gap: f32,
    pub scrollbar_width: f32,
    pub scrollbar_gap: f32,
    pub open_button_size: f32,
    pub label_font_size: f32,
    pub section_font_size: f32,
    pub icon_size: f32,
}

impl Default for CopyFiles {
    fn default() -> Self {
        Self::new()
    }
}

impl CopyFiles {
    pub const DEFAULT_LABEL: &'static str = "Copy Files";
    pub const DEFAULT_WIDTH: f32 = 240.0;
    pub const DEFAULT_HEIGHT: f32 = 168.0;
    pub const MIN_WIDTH: f32 = 180.0;
    pub const MIN_HEIGHT: f32 = 120.0;
    pub const DEFAULT_NAME_COL_WIDTH: f32 = 220.0;
    pub const MIN_NAME_COL_WIDTH: f32 = 120.0;
    pub const BG_SCAN_DEFAULT_INTERVAL_SECS: u32 = 5;
    pub const BG_SCAN_MIN_INTERVAL_SECS: u32 = 1;
    pub const BG_SCAN_MAX_INTERVAL_SECS: u32 = 86_400;
    pub const COLLAPSED_ZOOM_THRESHOLD: f32 = 0.3;
    pub const DEFAULT_CORNER_RADIUS: f32 = 10.0;
    pub const DEFAULT_HEADER_HEIGHT: f32 = 36.0;
    pub const DEFAULT_ROW_HEIGHT: f32 = 22.0;
    pub const DEFAULT_ROW_GAP: f32 = 4.0;
    pub const DEFAULT_BODY_PADDING: f32 = 4.0;
    pub const DEFAULT_FILTER_ROW_HEIGHT: f32 = 24.0;
    pub const DEFAULT_FILTER_ROW_GAP: f32 = 4.0;
    pub const DEFAULT_SCROLLBAR_WIDTH: f32 = 6.0;
    pub const DEFAULT_SCROLLBAR_GAP: f32 = 4.0;
    pub const DEFAULT_OPEN_BUTTON_SIZE: f32 = 22.0;
    pub const DEFAULT_LABEL_FONT_SIZE: f32 = 13.0;
    pub const DEFAULT_SECTION_FONT_SIZE: f32 = 11.0;
    pub const DEFAULT_ICON_SIZE: f32 = 14.0;

    pub fn new() -> Self {
        Self::with_label(Self::DEFAULT_LABEL)
    }

    pub fn with_label(label: impl Into<Arc<str>>) -> Self {
        let label_arc = label.into();
        let normalized = if label_arc.trim().is_empty() {
            Arc::from(Self::DEFAULT_LABEL)
        } else {
            label_arc
        };
        Self {
            label: normalized,
            width: Self::DEFAULT_WIDTH,
            height: Self::DEFAULT_HEIGHT,
            from_path: Arc::from(""),
            to_path: Arc::from(""),
            mode: CopyFilesMode::Modified,
            from_name_column_width: Self::DEFAULT_NAME_COL_WIDTH,
            modal_position: None,
            selected_paths: Vec::new(),
            auto_select_new: false,
            background_scan_enabled: false,
            background_scan_interval_secs: Self::BG_SCAN_DEFAULT_INTERVAL_SECS,
            from_folder_expansion_overrides: Vec::new(),
            to_folder_expansion_overrides: Vec::new(),
            from_summary_status: None,
            last_scan_at: None,
            scroll_y: 0.0,
            status_filter: None,
            corner_radius: Self::DEFAULT_CORNER_RADIUS,
            header_height: Self::DEFAULT_HEADER_HEIGHT,
            row_height: Self::DEFAULT_ROW_HEIGHT,
            row_gap: Self::DEFAULT_ROW_GAP,
            body_padding: Self::DEFAULT_BODY_PADDING,
            filter_row_height: Self::DEFAULT_FILTER_ROW_HEIGHT,
            filter_row_gap: Self::DEFAULT_FILTER_ROW_GAP,
            scrollbar_width: Self::DEFAULT_SCROLLBAR_WIDTH,
            scrollbar_gap: Self::DEFAULT_SCROLLBAR_GAP,
            open_button_size: Self::DEFAULT_OPEN_BUTTON_SIZE,
            label_font_size: Self::DEFAULT_LABEL_FONT_SIZE,
            section_font_size: Self::DEFAULT_SECTION_FONT_SIZE,
            icon_size: Self::DEFAULT_ICON_SIZE,
        }
    }

    pub fn with_size(width: f32, height: f32) -> Self {
        let mut cf = Self::new();
        cf.set_frame_size(width, height);
        cf
    }

    pub fn clamp_bg_scan_interval(secs: u32) -> u32 {
        secs.clamp(
            Self::BG_SCAN_MIN_INTERVAL_SECS,
            Self::BG_SCAN_MAX_INTERVAL_SECS,
        )
    }

    pub fn is_zoom_collapsed(zoom: f32) -> bool {
        zoom < Self::COLLAPSED_ZOOM_THRESHOLD
    }

    pub fn set_label(&mut self, label: &str) {
        let trimmed = label.trim();
        self.label = if trimmed.is_empty() {
            Arc::from(Self::DEFAULT_LABEL)
        } else {
            Arc::from(trimmed)
        };
    }

    pub fn ensure_layout(&mut self) {
        if !self.width.is_finite() || self.width < Self::MIN_WIDTH {
            self.width = Self::MIN_WIDTH;
        }
        if !self.height.is_finite() || self.height < Self::MIN_HEIGHT {
            self.height = Self::MIN_HEIGHT;
        }
        if !self.from_name_column_width.is_finite()
            || self.from_name_column_width < Self::MIN_NAME_COL_WIDTH
        {
            self.from_name_column_width = Self::MIN_NAME_COL_WIDTH;
        }
        self.background_scan_interval_secs =
            Self::clamp_bg_scan_interval(self.background_scan_interval_secs);
        if !self.scroll_y.is_finite() || self.scroll_y < 0.0 {
            self.scroll_y = 0.0;
        }
    }

    pub fn set_frame_size(&mut self, width: f32, height: f32) {
        self.width = if width.is_finite() {
            width.max(Self::MIN_WIDTH)
        } else {
            Self::MIN_WIDTH
        };
        self.height = if height.is_finite() {
            height.max(Self::MIN_HEIGHT)
        } else {
            Self::MIN_HEIGHT
        };
        self.ensure_layout();
    }

    pub fn scale_metrics(&mut self, factor: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        self.corner_radius = (self.corner_radius * factor).clamp(0.0, 64.0);
        self.header_height = (self.header_height * factor).clamp(20.0, 256.0);
        self.row_height = (self.row_height * factor).clamp(14.0, 128.0);
        self.row_gap = (self.row_gap * factor).clamp(0.0, 32.0);
        self.body_padding = (self.body_padding * factor).clamp(2.0, 64.0);
        self.filter_row_height = (self.filter_row_height * factor).clamp(14.0, 96.0);
        self.filter_row_gap = (self.filter_row_gap * factor).clamp(0.0, 32.0);
        self.scrollbar_width = (self.scrollbar_width * factor).clamp(3.0, 24.0);
        self.scrollbar_gap = (self.scrollbar_gap * factor).clamp(0.0, 24.0);
        self.open_button_size = (self.open_button_size * factor).clamp(14.0, 96.0);
        self.label_font_size =
            (self.label_font_size * factor).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE.min(96.0));
        self.section_font_size =
            (self.section_font_size * factor).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE.min(72.0));
        self.icon_size = (self.icon_size * factor).clamp(8.0, 64.0);
        self.ensure_layout();
    }

    /// Unscaled height of the scrollable file-list viewport inside the card body.
    pub fn list_viewport_height(&self, has_filter_row: bool) -> f32 {
        const INNER_BORDER_V: f32 = 2.0;
        let shell_pad = (self.header_height / Self::DEFAULT_HEADER_HEIGHT).clamp(0.25, 8.0) * 4.0;
        let extra_pad = (self.body_padding - shell_pad).max(0.0);
        let mut h = self.height
            - 2.0
            - self.header_height
            - extra_pad
            - self.body_padding.max(shell_pad)
            - INNER_BORDER_V;
        if has_filter_row {
            h -= self.filter_row_height + self.filter_row_gap;
        }
        h.max(0.0)
    }

    pub fn list_content_height(&self, visible_count: usize) -> f32 {
        if visible_count == 0 {
            return 0.0;
        }
        let stride = self.row_height + self.row_gap;
        (visible_count as f32 * stride - self.row_gap).max(0.0)
    }

    pub fn max_scroll_y(&self, visible_count: usize, has_filter_row: bool) -> f32 {
        let content = self.list_content_height(visible_count);
        let viewport = self.list_viewport_height(has_filter_row);
        (content - viewport).max(0.0)
    }

    pub fn clamp_scroll_y(&mut self, visible_count: usize, has_filter_row: bool) {
        let max_scroll = self.max_scroll_y(visible_count, has_filter_row);
        if !self.scroll_y.is_finite() {
            self.scroll_y = 0.0;
        } else {
            self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_files_defaults_clamping_and_label_fallback() {
        let mut cf = CopyFiles::with_label("   ");
        assert_eq!(cf.label.as_ref(), CopyFiles::DEFAULT_LABEL);
        assert_eq!(cf.width, CopyFiles::DEFAULT_WIDTH);
        assert_eq!(cf.height, CopyFiles::DEFAULT_HEIGHT);
        assert_eq!(cf.mode, CopyFilesMode::Modified);
        assert_eq!(
            cf.background_scan_interval_secs,
            CopyFiles::BG_SCAN_DEFAULT_INTERVAL_SECS
        );

        cf.set_label("");
        assert_eq!(cf.label.as_ref(), CopyFiles::DEFAULT_LABEL);
        cf.set_label("  Build Output  ");
        assert_eq!(cf.label.as_ref(), "Build Output");

        cf.set_frame_size(40.0, 20.0);
        assert_eq!(cf.width, CopyFiles::MIN_WIDTH);
        assert_eq!(cf.height, CopyFiles::MIN_HEIGHT);

        assert_eq!(CopyFiles::clamp_bg_scan_interval(0), 1);
        assert_eq!(CopyFiles::clamp_bg_scan_interval(999_999), 86_400);
    }

    #[test]
    fn copy_files_scale_metrics_and_scroll_clamp() {
        let mut cf = CopyFiles::with_size(240.0, 168.0);
        let orig_header = cf.header_height;
        let orig_font = cf.label_font_size;
        cf.scale_metrics(1.5);
        assert!((cf.header_height - orig_header * 1.5).abs() < 0.01);
        assert!((cf.label_font_size - orig_font * 1.5).abs() < 0.01);

        cf.scroll_y = 9999.0;
        cf.clamp_scroll_y(20, true);
        let max_s = cf.max_scroll_y(20, true);
        assert!(max_s > 0.0);
        assert!((cf.scroll_y - max_s).abs() < 0.01);

        cf.clamp_scroll_y(0, false);
        assert_eq!(cf.scroll_y, 0.0);
    }
}
