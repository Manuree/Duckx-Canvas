//! Scheduled Tasks payload: Gantt timeline grid with multi-granularity columns,
//! greedy bar lane packing, binary-search timestamp mapping, viewport column culling,
//! cursor-anchored timeline zooming, and FrameBounds scaling.

use std::sync::Arc;

use chrono::{Datelike, Local, NaiveDate, NaiveDateTime, TimeZone, Timelike, Weekday};
use serde::{Deserialize, Serialize};

use crate::data::Rgba;
use crate::data::payload::{MAX_FONT_SIZE, MIN_FONT_SIZE};

const SECS_PER_HOUR: i64 = 3600;
const SECS_PER_DAY: i64 = 86_400;

/// Time bucket resolution of a [`ScheduledTasks`] timeline.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TimeGranularity {
    Hour,
    #[default]
    Day,
    Week,
    Month,
    Year,
}

/// Ordered coarse-to-fine list of supported timeline granularities.
pub const ALL_TIME_GRANULARITIES: [TimeGranularity; 5] = [
    TimeGranularity::Year,
    TimeGranularity::Month,
    TimeGranularity::Week,
    TimeGranularity::Day,
    TimeGranularity::Hour,
];

impl TimeGranularity {
    pub fn label(self) -> &'static str {
        match self {
            Self::Hour => "Hour",
            Self::Day => "Day",
            Self::Week => "Week",
            Self::Month => "Month",
            Self::Year => "Year",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hour => "hour",
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Year => "year",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value.to_ascii_lowercase().as_str() {
            "hour" => Self::Hour,
            "week" => Self::Week,
            "month" => Self::Month,
            "year" => Self::Year,
            _ => Self::Day,
        }
    }

    pub fn finer(self) -> Option<Self> {
        match self {
            Self::Year => Some(Self::Month),
            Self::Month => Some(Self::Week),
            Self::Week => Some(Self::Day),
            Self::Day => Some(Self::Hour),
            Self::Hour => None,
        }
    }

    pub fn coarser(self) -> Option<Self> {
        match self {
            Self::Hour => Some(Self::Day),
            Self::Day => Some(Self::Week),
            Self::Week => Some(Self::Month),
            Self::Month => Some(Self::Year),
            Self::Year => None,
        }
    }

    pub fn col_width(self) -> f32 {
        match self {
            Self::Hour => 28.0,
            Self::Day => 48.0,
            Self::Week => 60.0,
            Self::Month => 72.0,
            Self::Year => 96.0,
        }
    }

    pub fn step_secs(self) -> i64 {
        match self {
            Self::Hour => SECS_PER_HOUR,
            Self::Day => SECS_PER_DAY,
            Self::Week => SECS_PER_DAY * 7,
            Self::Month => SECS_PER_DAY * 30,
            Self::Year => SECS_PER_DAY * 365,
        }
    }
}

/// A single Gantt bar inside a [`ScheduledTask`] row. Bars in the same row share
/// the row's color and stack into lanes when their time ranges overlap.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduledBar {
    pub id: u64,
    pub name: Arc<str>,
    pub start: i64,
    pub end: i64,
}

/// A row in a [`ScheduledTasks`] grid. The left column shows `name`/`color`,
/// while the timeline shows one or more `bars`.
#[derive(Clone, Debug, PartialEq)]
pub struct ScheduledTask {
    pub id: u64,
    pub name: Arc<str>,
    pub color: Rgba,
    pub bars: Vec<ScheduledBar>,
    pub next_bar_id: u64,
}

/// One column bucket in the timeline axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeColumn {
    pub start: i64,
    pub end: i64,
    /// Groups consecutive columns for the context tier (e.g. same calendar month).
    pub group_id: i64,
}

/// Merged context header cell in the two-tier time axis.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimeColumnGroup {
    pub group_id: i64,
    pub group_label: String,
    pub start_index: usize,
    pub count: usize,
}

/// Self-contained Scheduled Tasks (Gantt timeline) canvas object.
///
/// Surface and text colors follow the active application theme so switching themes
/// updates all Scheduled Tasks cards live, while each task row owns its bar color.
/// Geometry and font metrics scale proportionally when resized with `Ctrl` held
/// via [`Self::scale_metrics`].
#[derive(Clone, Debug, PartialEq)]
pub struct ScheduledTasks {
    pub title: Arc<str>,
    pub tasks: Vec<ScheduledTask>,
    pub granularity: TimeGranularity,
    pub view_start: i64,
    pub view_end: i64,
    pub next_task_id: u64,
    pub time_zoom: f32,
    pub scroll_x: f32,
    pub width: f32,
    pub height: f32,
    pub corner_radius: f32,
    pub header_height: f32,
    pub axis_header_height: f32,
    pub footer_height: f32,
    pub row_height: f32,
    pub label_col_width: f32,
    pub scrollbar_height: f32,
    pub title_font_size: f32,
    pub small_font_size: f32,
}

impl Default for ScheduledTasks {
    fn default() -> Self {
        Self::new()
    }
}

impl ScheduledTasks {
    pub const DEFAULT_TITLE: &'static str = "Scheduled Tasks";
    pub const DEFAULT_WIDTH: f32 = 640.0;
    pub const DEFAULT_HEADER_HEIGHT: f32 = 40.0;
    pub const DEFAULT_AXIS_HEADER_HEIGHT: f32 = 44.0;
    pub const DEFAULT_FOOTER_HEIGHT: f32 = 22.0;
    pub const DEFAULT_ROW_HEIGHT: f32 = 36.0;
    pub const DEFAULT_LABEL_COL_WIDTH: f32 = 140.0;
    pub const DEFAULT_SCROLLBAR_HEIGHT: f32 = 8.0;
    pub const DEFAULT_CORNER_RADIUS: f32 = 10.0;
    pub const DEFAULT_TITLE_FONT_SIZE: f32 = 14.0;
    pub const DEFAULT_SMALL_FONT_SIZE: f32 = 11.0;
    pub const COLLAPSED_ZOOM_THRESHOLD: f32 = 0.3;
    pub const COLLAPSED_HORIZONTAL_PADDING: f32 = 16.0;
    pub const TIME_ZOOM_MIN: f32 = 0.55;
    pub const TIME_ZOOM_MAX: f32 = 1.9;
    pub const TIME_ZOOM_STEP: f32 = 1.12;
    pub const VISIBLE_COLUMN_OVERSCAN: usize = 2;
    pub const MAX_COLUMNS: usize = 500;

    /// Six-color cycle matching legacy `ROW_PALETTE`.
    pub const ROW_PALETTE: [u32; 6] = [0xf7995e, 0xe0457b, 0x7a6ff0, 0xc23bd6, 0x9ccc3c, 0x39bdf3];

    /// Creates a new Scheduled Tasks grid with `Day` granularity and 2 starter tasks.
    pub fn new() -> Self {
        let (view_start, view_end) = default_view_range(TimeGranularity::Day);
        let mut grid = Self::empty(
            Self::DEFAULT_TITLE,
            TimeGranularity::Day,
            view_start,
            view_end,
        );
        grid.add_default_task();
        grid.add_default_task();
        grid.ensure_layout();
        grid
    }

    /// Creates an empty Scheduled Tasks grid with the given title and time range.
    pub fn empty(
        title: impl Into<Arc<str>>,
        granularity: TimeGranularity,
        view_start: i64,
        view_end: i64,
    ) -> Self {
        let title_arc = title.into();
        let normalized = if title_arc.trim().is_empty() {
            Arc::from(Self::DEFAULT_TITLE)
        } else {
            title_arc
        };
        let mut grid = Self {
            title: normalized,
            tasks: Vec::new(),
            granularity,
            view_start,
            view_end,
            next_task_id: 1,
            time_zoom: 1.0,
            scroll_x: 0.0,
            width: Self::DEFAULT_WIDTH,
            height: 0.0,
            corner_radius: Self::DEFAULT_CORNER_RADIUS,
            header_height: Self::DEFAULT_HEADER_HEIGHT,
            axis_header_height: Self::DEFAULT_AXIS_HEADER_HEIGHT,
            footer_height: Self::DEFAULT_FOOTER_HEIGHT,
            row_height: Self::DEFAULT_ROW_HEIGHT,
            label_col_width: Self::DEFAULT_LABEL_COL_WIDTH,
            scrollbar_height: Self::DEFAULT_SCROLLBAR_HEIGHT,
            title_font_size: Self::DEFAULT_TITLE_FONT_SIZE,
            small_font_size: Self::DEFAULT_SMALL_FONT_SIZE,
        };
        grid.height = grid.needed_height();
        grid
    }

    /// Creates a new Scheduled Tasks grid sized to at least `(width, height)`.
    pub fn with_size(width: f32, height: f32) -> Self {
        let mut grid = Self::new();
        grid.set_frame_size(width, height);
        grid
    }

    /// Tight height of a default 2-task Scheduled Tasks grid (`178.0`).
    pub const fn default_height() -> f32 {
        Self::DEFAULT_HEADER_HEIGHT
            + Self::DEFAULT_AXIS_HEADER_HEIGHT
            + Self::DEFAULT_ROW_HEIGHT * 2.0
            + Self::DEFAULT_FOOTER_HEIGHT
    }

    /// Returns `true` when the canvas zoom is below the fold threshold (`0.3`).
    pub fn is_zoom_collapsed(zoom: f32) -> bool {
        zoom < Self::COLLAPSED_ZOOM_THRESHOLD
    }

    pub fn row_palette_color(index: usize) -> Rgba {
        let hex = Self::ROW_PALETTE[index % Self::ROW_PALETTE.len()];
        let r = ((hex >> 16) & 0xff) as f32 / 255.0;
        let g = ((hex >> 8) & 0xff) as f32 / 255.0;
        let b = (hex & 0xff) as f32 / 255.0;
        Rgba::new(r, g, b, 1.0)
    }

    pub fn effective_col_width(&self) -> f32 {
        self.granularity.col_width()
            * self
                .time_zoom
                .clamp(Self::TIME_ZOOM_MIN, Self::TIME_ZOOM_MAX)
    }

    pub fn expand_view_for_tasks(&self) -> (i64, i64) {
        let (mut view_start, mut view_end) = (self.view_start, self.view_end);
        for task in &self.tasks {
            for bar in &task.bars {
                view_start = view_start.min(bar.start);
                view_end = view_end.max(bar.end);
            }
        }
        let pad = self.granularity.step_secs();
        (view_start - pad, view_end + pad)
    }

    pub fn columns(&self) -> Vec<TimeColumn> {
        let (view_start, view_end) = self.expand_view_for_tasks();
        compute_columns(self.granularity, view_start, view_end)
    }

    pub fn timeline_content_width(&self) -> f32 {
        let columns = self.columns();
        self.effective_col_width() * columns.len().max(1) as f32
    }

    pub fn timeline_viewport_width(&self) -> f32 {
        (self.width - self.label_col_width).max(0.0)
    }

    pub fn max_scroll_x(&self) -> f32 {
        (self.timeline_content_width() - self.timeline_viewport_width()).max(0.0)
    }

    /// Half-open index range `[start, end)` of columns that intersect the scrolled
    /// viewport, plus overscan (`±2`) to avoid popping at the edges.
    pub fn visible_column_range(&self, columns_len: usize) -> (usize, usize) {
        if columns_len == 0 {
            return (0, 0);
        }
        let col_local = self.effective_col_width().max(1.0);
        let viewport = self.timeline_viewport_width();
        let scroll = self.scroll_x.max(0.0);
        let overscan = Self::VISIBLE_COLUMN_OVERSCAN as isize;
        let first = (scroll / col_local).floor() as isize - overscan;
        let last = ((scroll + viewport) / col_local).ceil() as isize + overscan;
        let first = first.max(0) as usize;
        let last = last.min(columns_len as isize).max(first as isize) as usize;
        (first, last)
    }

    pub fn min_width(&self) -> f32 {
        self.label_col_width + 160.0
    }

    pub fn total_lanes(&self) -> usize {
        if self.tasks.is_empty() {
            1
        } else {
            self.tasks.iter().map(row_lane_count).sum::<usize>().max(1)
        }
    }

    pub fn needed_height(&self) -> f32 {
        self.header_height
            + self.axis_header_height
            + self.row_height * self.total_lanes() as f32
            + self.footer_height
    }

    /// Enforces minimum width/height and clamps `scroll_x` to `[0.0, max_scroll_x()]`.
    pub fn ensure_layout(&mut self) {
        let min_w = self.min_width();
        if !self.width.is_finite() || self.width < min_w {
            self.width = min_w;
        }
        let needed_h = self.needed_height();
        if !self.height.is_finite() || self.height < needed_h {
            self.height = needed_h;
        }
        if !self.time_zoom.is_finite() {
            self.time_zoom = 1.0;
        } else {
            self.time_zoom = self
                .time_zoom
                .clamp(Self::TIME_ZOOM_MIN, Self::TIME_ZOOM_MAX);
        }
        let max_scroll = self.max_scroll_x();
        if !self.scroll_x.is_finite() {
            self.scroll_x = 0.0;
        } else {
            self.scroll_x = self.scroll_x.clamp(0.0, max_scroll);
        }
    }

    fn adjust_height_preserving_extra(&mut self, old_needed: f32) {
        let extra = (self.height - old_needed).max(0.0);
        self.height = self.needed_height() + extra;
        self.ensure_layout();
    }

    pub fn set_frame_size(&mut self, width: f32, height: f32) {
        let min_w = self.min_width();
        let needed_h = self.needed_height();
        self.width = if width.is_finite() {
            width.max(min_w)
        } else {
            min_w
        };
        self.height = if height.is_finite() {
            height.max(needed_h)
        } else {
            needed_h
        };
        self.ensure_layout();
    }

    pub fn scale_metrics(&mut self, factor: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        self.header_height = (self.header_height * factor).clamp(20.0, 256.0);
        self.axis_header_height = (self.axis_header_height * factor).clamp(22.0, 256.0);
        self.footer_height = (self.footer_height * factor).clamp(16.0, 128.0);
        self.row_height = (self.row_height * factor).clamp(20.0, 256.0);
        self.label_col_width = (self.label_col_width * factor).clamp(72.0, 512.0);
        self.scrollbar_height = (self.scrollbar_height * factor).clamp(4.0, 32.0);
        self.corner_radius = (self.corner_radius * factor).clamp(0.0, 128.0);
        self.title_font_size =
            (self.title_font_size * factor).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE.min(128.0));
        self.small_font_size =
            (self.small_font_size * factor).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE.min(96.0));
        self.ensure_layout();
    }

    pub fn set_title(&mut self, title: &str) {
        let trimmed = title.trim();
        self.title = if trimmed.is_empty() {
            Arc::from(Self::DEFAULT_TITLE)
        } else {
            Arc::from(trimmed)
        };
    }

    pub fn add_default_task(&mut self) -> u64 {
        let old_needed = self.needed_height();
        let task_id = self.next_task_id.max(1);
        self.next_task_id = task_id + 1;
        let task_index = self.tasks.len();
        self.tasks.push(ScheduledTask {
            id: task_id,
            name: Arc::from(format!("Task {}", task_index + 1)),
            color: Self::row_palette_color(task_index),
            bars: Vec::new(),
            next_bar_id: 1,
        });
        self.adjust_height_preserving_extra(old_needed);
        task_id
    }

    pub fn remove_task(&mut self, task_id: u64) -> bool {
        let Some(pos) = self.tasks.iter().position(|task| task.id == task_id) else {
            return false;
        };
        let old_needed = self.needed_height();
        self.tasks.remove(pos);
        self.adjust_height_preserving_extra(old_needed);
        true
    }

    pub fn set_task_name(&mut self, task_id: u64, name: &str) -> bool {
        let Some(task) = self.tasks.iter_mut().find(|task| task.id == task_id) else {
            return false;
        };
        task.name = Arc::from(name);
        true
    }

    pub fn set_task_color(&mut self, task_id: u64, color: Rgba) -> bool {
        let Some(task) = self.tasks.iter_mut().find(|task| task.id == task_id) else {
            return false;
        };
        if task.color == color {
            return false;
        }
        task.color = color;
        true
    }

    pub fn add_bar(&mut self, task_id: u64, start: i64, end: i64) -> Option<u64> {
        let old_needed = self.needed_height();
        let bar_id = {
            let task = self.tasks.iter_mut().find(|task| task.id == task_id)?;
            let bar_id = task.next_bar_id.max(1);
            task.bars.push(ScheduledBar {
                id: bar_id,
                name: Arc::from("New bar"),
                start,
                end: end.max(start + 1),
            });
            task.next_bar_id = bar_id + 1;
            bar_id
        };
        self.adjust_height_preserving_extra(old_needed);
        Some(bar_id)
    }

    pub fn remove_bar(&mut self, task_id: u64, bar_id: u64) -> bool {
        let old_needed = self.needed_height();
        let removed = {
            let Some(task) = self.tasks.iter_mut().find(|task| task.id == task_id) else {
                return false;
            };
            let before = task.bars.len();
            task.bars.retain(|bar| bar.id != bar_id);
            task.bars.len() != before
        };
        if removed {
            self.adjust_height_preserving_extra(old_needed);
        }
        removed
    }

    pub fn set_bar_name(&mut self, task_id: u64, bar_id: u64, name: &str) -> bool {
        let Some(bar) = self
            .tasks
            .iter_mut()
            .find(|task| task.id == task_id)
            .and_then(|task| task.bars.iter_mut().find(|bar| bar.id == bar_id))
        else {
            return false;
        };
        bar.name = Arc::from(name);
        true
    }

    pub fn set_bar_range(&mut self, task_id: u64, bar_id: u64, start: i64, end: i64) -> bool {
        let old_needed = self.needed_height();
        let next_end = end.max(start + 1);
        let changed = {
            let Some(bar) = self
                .tasks
                .iter_mut()
                .find(|task| task.id == task_id)
                .and_then(|task| task.bars.iter_mut().find(|bar| bar.id == bar_id))
            else {
                return false;
            };
            if bar.start == start && bar.end == next_end {
                return false;
            }
            bar.start = start;
            bar.end = next_end;
            true
        };
        if changed {
            self.adjust_height_preserving_extra(old_needed);
        }
        changed
    }

    pub fn set_granularity(&mut self, granularity: TimeGranularity) -> bool {
        if self.granularity == granularity {
            return false;
        }
        self.granularity = granularity;
        // Keep each task's real start/end so bars render proportionally in the new
        // view (e.g. a multi-day task is not stretched to a full month). Only
        // reset the empty-grid default window.
        if self.tasks.is_empty() {
            let (view_start, view_end) = default_view_range(granularity);
            self.view_start = view_start;
            self.view_end = view_end;
        }
        self.ensure_layout();
        true
    }

    /// Shifts `scroll_x` by `delta_local` (clamped to `[0.0, max_scroll_x()]`).
    pub fn scroll_by_local(&mut self, delta_local: f32) -> bool {
        if !delta_local.is_finite() {
            return false;
        }
        let max_scroll = self.max_scroll_x();
        let next = (self.scroll_x + delta_local).clamp(0.0, max_scroll);
        if (next - self.scroll_x).abs() < f32::EPSILON {
            return false;
        }
        self.scroll_x = next;
        true
    }

    /// Cursor-anchored timeline zoom (matching legacy `scroll_selected_scheduled_tasks_at`):
    /// preserves the timestamp under `focus_x_local` while scaling `time_zoom` and
    /// stepping automatically across `TIME_ZOOM_MAX`/`TIME_ZOOM_MIN` into finer/coarser
    /// granularities.
    pub fn zoom_timeline_at(&mut self, focus_x_local: f32, zoom_in: bool) -> bool {
        let viewport_w = self.timeline_viewport_width();
        let focus_x = focus_x_local.clamp(0.0, viewport_w);
        let content_x = self.scroll_x + focus_x;
        let cols_before = self.columns();
        let anchor_ts =
            timeline_x_to_timestamp(&cols_before, self.effective_col_width(), content_x);

        let before_gran = self.granularity;
        let before_zoom = self.time_zoom;
        let before_scroll = self.scroll_x;

        if zoom_in {
            let new_zoom = self.time_zoom * Self::TIME_ZOOM_STEP;
            if new_zoom > Self::TIME_ZOOM_MAX {
                if let Some(finer) = self.granularity.finer() {
                    self.set_granularity(finer);
                    self.time_zoom = Self::TIME_ZOOM_MIN;
                } else {
                    self.time_zoom = Self::TIME_ZOOM_MAX;
                }
            } else {
                self.time_zoom = new_zoom;
            }
        } else {
            let new_zoom = self.time_zoom / Self::TIME_ZOOM_STEP;
            if new_zoom < Self::TIME_ZOOM_MIN {
                if let Some(coarser) = self.granularity.coarser() {
                    self.set_granularity(coarser);
                    self.time_zoom = Self::TIME_ZOOM_MAX;
                } else {
                    self.time_zoom = Self::TIME_ZOOM_MIN;
                }
            } else {
                self.time_zoom = new_zoom;
            }
        }

        self.ensure_layout();

        if let Some(anchor_ts) = anchor_ts {
            let cols_after = self.columns();
            let col_w = self.effective_col_width();
            if col_w > 0.0 && !cols_after.is_empty() {
                let desired_cx = timestamp_to_timeline_x(&cols_after, col_w, anchor_ts);
                let max_scroll = self.max_scroll_x();
                self.scroll_x = (desired_cx - focus_x).clamp(0.0, max_scroll);
            }
        }

        self.granularity != before_gran
            || (self.time_zoom - before_zoom).abs() >= f32::EPSILON
            || (self.scroll_x - before_scroll).abs() >= f32::EPSILON
    }

    pub fn task(&self, task_id: u64) -> Option<&ScheduledTask> {
        self.tasks.iter().find(|task| task.id == task_id)
    }

    pub fn bar(&self, task_id: u64, bar_id: u64) -> Option<&ScheduledBar> {
        self.task(task_id)
            .and_then(|task| task.bars.iter().find(|bar| bar.id == bar_id))
    }
}

/// Returns the current local Unix timestamp in seconds.
pub fn current_local_timestamp() -> i64 {
    Local::now().timestamp()
}

fn local_timestamp(naive: NaiveDateTime) -> i64 {
    match Local.from_local_datetime(&naive) {
        chrono::LocalResult::Single(dt) => dt.timestamp(),
        chrono::LocalResult::Ambiguous(early, _) => early.timestamp(),
        chrono::LocalResult::None => Local.from_utc_datetime(&naive).timestamp(),
    }
}

fn local_datetime(ts: i64) -> chrono::DateTime<Local> {
    match Local.timestamp_opt(ts, 0) {
        chrono::LocalResult::Single(dt) => dt,
        chrono::LocalResult::Ambiguous(early, _) => early,
        chrono::LocalResult::None => Local::now(),
    }
}

fn day_midnight(date: NaiveDate) -> i64 {
    let naive = date.and_hms_opt(0, 0, 0).expect("midnight is valid");
    local_timestamp(naive)
}

pub fn default_view_range(granularity: TimeGranularity) -> (i64, i64) {
    let now = Local::now();
    let today = now.date_naive();
    match granularity {
        TimeGranularity::Hour => {
            let start = day_midnight(today);
            (start, start + SECS_PER_HOUR * 24)
        }
        TimeGranularity::Day => {
            let start = day_midnight(today);
            (start, start + SECS_PER_DAY * 14)
        }
        TimeGranularity::Week => {
            let weekday_offset = now.weekday().num_days_from_monday() as i64;
            let start = day_midnight(today) - weekday_offset * SECS_PER_DAY;
            (start, start + SECS_PER_DAY * 7 * 8)
        }
        TimeGranularity::Month => {
            let start_date = NaiveDate::from_ymd_opt(now.year(), now.month(), 1).unwrap_or(today);
            let end_date = if now.month() == 12 {
                NaiveDate::from_ymd_opt(now.year() + 1, 12, 1).unwrap_or(today)
            } else {
                NaiveDate::from_ymd_opt(now.year() + 1, now.month(), 1).unwrap_or(today)
            };
            (day_midnight(start_date), day_midnight(end_date))
        }
        TimeGranularity::Year => {
            let start_date = NaiveDate::from_ymd_opt(now.year(), 1, 1).unwrap_or(today);
            let end_date = NaiveDate::from_ymd_opt(now.year() + 5, 1, 1).unwrap_or(today);
            (day_midnight(start_date), day_midnight(end_date))
        }
    }
}

pub fn compute_columns(
    granularity: TimeGranularity,
    view_start: i64,
    view_end: i64,
) -> Vec<TimeColumn> {
    if view_end <= view_start {
        return Vec::new();
    }
    let mut columns = Vec::new();
    let mut cursor = view_start;
    while cursor < view_end {
        let bounds = bucket_bounds(granularity, cursor);
        if bounds.start >= view_end {
            break;
        }
        let end = bounds.end.min(view_end);
        columns.push(TimeColumn {
            start: bounds.start,
            end,
            group_id: bounds.group_id,
        });
        if bounds.end <= cursor {
            break;
        }
        cursor = bounds.end;
        if columns.len() > ScheduledTasks::MAX_COLUMNS {
            break;
        }
    }
    columns
}

/// Merge consecutive columns that share the same `group_id` for the context tier.
pub fn group_time_columns(
    granularity: TimeGranularity,
    columns: &[TimeColumn],
) -> Vec<TimeColumnGroup> {
    let mut groups: Vec<TimeColumnGroup> = Vec::new();
    for (index, column) in columns.iter().enumerate() {
        if column.group_id == 0 {
            continue;
        }
        if let Some(last) = groups.last_mut()
            && last.group_id == column.group_id
            && last.start_index + last.count == index
        {
            last.count += 1;
            continue;
        }
        groups.push(TimeColumnGroup {
            group_id: column.group_id,
            group_label: column_group_label(granularity, column.start),
            start_index: index,
            count: 1,
        });
    }
    groups
}

#[derive(Clone, Copy, Debug)]
struct BucketBounds {
    start: i64,
    end: i64,
    group_id: i64,
}

/// Per-unit tick label for a column bucket (e.g. `29`, `08.00`).
pub fn column_tick_label(granularity: TimeGranularity, start: i64) -> String {
    let dt = local_datetime(start);
    match granularity {
        TimeGranularity::Hour => format!("{:02}.00", dt.hour()),
        TimeGranularity::Day => dt.date_naive().day().to_string(),
        TimeGranularity::Week => {
            let weekday_offset = dt.weekday().num_days_from_monday() as i64;
            let day_start = day_midnight(dt.date_naive());
            let week_start = day_start - weekday_offset * SECS_PER_DAY;
            let week_date = local_datetime(week_start).date_naive();
            (((week_date.day() - 1) / 7) + 1).to_string()
        }
        TimeGranularity::Month => month_name_short(dt.month()).to_string(),
        TimeGranularity::Year => dt.year().to_string(),
    }
}

/// Context label spanning a group of columns (e.g. `March 2026`, `Sat 13 Jun`).
pub fn column_group_label(granularity: TimeGranularity, start: i64) -> String {
    let dt = local_datetime(start);
    match granularity {
        TimeGranularity::Hour => {
            let date = dt.date_naive();
            format!(
                "{} {} {}",
                weekday_short(date.weekday()),
                date.day(),
                month_name_short(date.month())
            )
        }
        TimeGranularity::Day => {
            let date = dt.date_naive();
            format!("{} {}", month_name_long(date.month()), date.year())
        }
        TimeGranularity::Week => {
            let weekday_offset = dt.weekday().num_days_from_monday() as i64;
            let day_start = day_midnight(dt.date_naive());
            let week_start = day_start - weekday_offset * SECS_PER_DAY;
            let week_date = local_datetime(week_start).date_naive();
            format!(
                "{} {}",
                month_name_long(week_date.month()),
                week_date.year()
            )
        }
        TimeGranularity::Month => dt.year().to_string(),
        TimeGranularity::Year => String::new(),
    }
}

/// Compact label for the live "now" indicator pill (e.g. `Sat 13 Jun · 16:46`).
pub fn format_now_indicator_label() -> String {
    let now = Local::now();
    let date = now.date_naive();
    format!(
        "{} {} {} · {:02}:{:02}",
        weekday_short(date.weekday()),
        date.day(),
        month_name_short(date.month()),
        now.hour(),
        now.minute(),
    )
}

fn date_group_id(year: i32, month: u32, day: u32) -> i64 {
    (year as i64) * 10_000 + (month as i64) * 100 + day as i64
}

fn month_group_id(year: i32, month: u32) -> i64 {
    (year as i64) * 100 + month as i64
}

fn weekday_short(weekday: Weekday) -> &'static str {
    match weekday {
        Weekday::Mon => "Mon",
        Weekday::Tue => "Tue",
        Weekday::Wed => "Wed",
        Weekday::Thu => "Thu",
        Weekday::Fri => "Fri",
        Weekday::Sat => "Sat",
        Weekday::Sun => "Sun",
    }
}

fn month_name_long(month: u32) -> &'static str {
    match month {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "",
    }
}

fn month_name_short(month: u32) -> &'static str {
    match month {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        12 => "Dec",
        _ => "",
    }
}

fn bucket_bounds(granularity: TimeGranularity, ts: i64) -> BucketBounds {
    let dt = local_datetime(ts);
    let date = dt.date_naive();
    match granularity {
        TimeGranularity::Hour => {
            let naive = date.and_hms_opt(dt.hour(), 0, 0).expect("valid hour");
            let start = local_timestamp(naive);
            BucketBounds {
                start,
                end: start + SECS_PER_HOUR,
                group_id: date_group_id(date.year(), date.month(), date.day()),
            }
        }
        TimeGranularity::Day => {
            let start = day_midnight(date);
            BucketBounds {
                start,
                end: start + SECS_PER_DAY,
                group_id: month_group_id(date.year(), date.month()),
            }
        }
        TimeGranularity::Week => {
            let weekday_offset = dt.weekday().num_days_from_monday() as i64;
            let start = day_midnight(date) - weekday_offset * SECS_PER_DAY;
            let week_date = local_datetime(start).date_naive();
            BucketBounds {
                start,
                end: start + SECS_PER_DAY * 7,
                group_id: month_group_id(week_date.year(), week_date.month()),
            }
        }
        TimeGranularity::Month => {
            let start_date = NaiveDate::from_ymd_opt(dt.year(), dt.month(), 1).unwrap_or(date);
            let end_date = if dt.month() == 12 {
                NaiveDate::from_ymd_opt(dt.year() + 1, 1, 1)
            } else {
                NaiveDate::from_ymd_opt(dt.year(), dt.month() + 1, 1)
            }
            .unwrap_or(date);
            BucketBounds {
                start: day_midnight(start_date),
                end: day_midnight(end_date),
                group_id: dt.year() as i64,
            }
        }
        TimeGranularity::Year => {
            let start_date = NaiveDate::from_ymd_opt(dt.year(), 1, 1).unwrap_or(date);
            let end_date = NaiveDate::from_ymd_opt(dt.year() + 1, 1, 1).unwrap_or(date);
            BucketBounds {
                start: day_midnight(start_date),
                end: day_midnight(end_date),
                group_id: 0,
            }
        }
    }
}

/// Snaps `ts` to the start of its containing granularity bucket.
pub fn snap_timestamp(granularity: TimeGranularity, ts: i64) -> i64 {
    bucket_bounds(granularity, ts).start
}

/// Snaps `ts` to the closest bucket boundary (start or end).
pub fn snap_to_nearest_boundary(granularity: TimeGranularity, ts: i64) -> i64 {
    let bounds = bucket_bounds(granularity, ts);
    if ts - bounds.start <= bounds.end - ts {
        bounds.start
    } else {
        bounds.end
    }
}

/// Greedy interval packing: returns the lane index for each bar (in `task.bars`
/// order) so overlapping bars stack vertically without colliding.
pub fn assign_bar_lanes(task: &ScheduledTask) -> Vec<usize> {
    let mut order: Vec<usize> = (0..task.bars.len()).collect();
    order.sort_by_key(|&i| task.bars[i].start);
    let mut lane_ends: Vec<i64> = Vec::new();
    let mut lanes = vec![0usize; task.bars.len()];
    for &i in &order {
        let bar = &task.bars[i];
        let lane = lane_ends
            .iter()
            .position(|&end| end <= bar.start)
            .unwrap_or_else(|| {
                lane_ends.push(i64::MIN);
                lane_ends.len() - 1
            });
        lane_ends[lane] = bar.end;
        lanes[i] = lane;
    }
    lanes
}

/// Number of stacked lanes a row needs (at least 1 so empty rows stay visible).
pub fn row_lane_count(task: &ScheduledTask) -> usize {
    assign_bar_lanes(task)
        .into_iter()
        .max()
        .map(|m| m + 1)
        .unwrap_or(1)
        .max(1)
}

/// Maps a timestamp to an x offset in timeline units by binary-searching the
/// real columns so partial buckets interpolate proportionally.
pub fn timestamp_to_timeline_x(columns: &[TimeColumn], col_width: f32, ts: i64) -> f32 {
    if columns.is_empty() {
        return 0.0;
    }
    let mut lo = 0usize;
    let mut hi = columns.len();
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if ts >= columns[mid].end {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    if lo >= columns.len() {
        return col_width * columns.len() as f32;
    }
    let column = &columns[lo];
    let span = (column.end - column.start).max(1) as f64;
    let frac = ((ts - column.start) as f64 / span).clamp(0.0, 1.0);
    col_width * (lo as f32 + frac as f32)
}

/// Inverse of [`timestamp_to_timeline_x`].
pub fn timeline_x_to_timestamp(columns: &[TimeColumn], col_width: f32, x: f32) -> Option<i64> {
    if columns.is_empty() || col_width <= 0.0 {
        return None;
    }
    let col_f = x / col_width;
    if col_f <= 0.0 {
        return Some(columns[0].start);
    }
    let idx = col_f.floor() as usize;
    if idx >= columns.len() {
        return Some(columns.last()?.end);
    }
    let column = &columns[idx];
    let frac = (col_f - idx as f32).clamp(0.0, 1.0);
    let span = (column.end - column.start).max(1) as f64;
    let ts = (column.start as f64 + frac as f64 * span) as i64;
    Some(ts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_grid_has_two_tasks_and_tight_height() {
        let grid = ScheduledTasks::new();
        assert_eq!(grid.title.as_ref(), "Scheduled Tasks");
        assert_eq!(grid.granularity, TimeGranularity::Day);
        assert_eq!(grid.tasks.len(), 2);
        assert_eq!(grid.tasks[0].name.as_ref(), "Task 1");
        assert_eq!(grid.tasks[1].name.as_ref(), "Task 2");
        assert!(grid.tasks[0].bars.is_empty());
        assert!(grid.tasks[1].bars.is_empty());
        assert_eq!(grid.tasks[0].next_bar_id, 1);
        assert_eq!(grid.width, 640.0);
        assert_eq!(grid.height, ScheduledTasks::default_height());
        assert_eq!(grid.height, 178.0);
    }

    #[test]
    fn add_default_task_starts_without_bars() {
        let mut grid = ScheduledTasks::new();
        let task_id = grid.add_default_task();
        let task = grid.task(task_id).expect("new task exists");
        assert_eq!(task.name.as_ref(), "Task 3");
        assert!(task.bars.is_empty());
        assert_eq!(task.next_bar_id, 1);

        let bar_id = grid
            .add_bar(task_id, grid.view_start, grid.view_start + SECS_PER_DAY)
            .expect("add bar");
        assert_eq!(bar_id, 1);
        assert_eq!(grid.task(task_id).unwrap().bars.len(), 1);
    }

    #[test]
    fn columns_cover_range_and_respect_cap() {
        let (start, end) = default_view_range(TimeGranularity::Day);
        let cols = compute_columns(TimeGranularity::Day, start, end);
        assert_eq!(cols.len(), 14);
        assert_eq!(cols[0].start, start);
        assert_eq!(cols.last().unwrap().end, end);

        let huge_end = start + SECS_PER_DAY * 2000;
        let capped = compute_columns(TimeGranularity::Day, start, huge_end);
        assert_eq!(capped.len(), ScheduledTasks::MAX_COLUMNS + 1);
    }

    #[test]
    fn snap_and_boundary_snapping_align_accurately() {
        let (start, _) = default_view_range(TimeGranularity::Day);
        assert_eq!(snap_timestamp(TimeGranularity::Day, start + 100), start);
        assert_eq!(
            snap_to_nearest_boundary(TimeGranularity::Day, start + 100),
            start
        );
        assert_eq!(
            snap_to_nearest_boundary(TimeGranularity::Day, start + SECS_PER_DAY - 100),
            start + SECS_PER_DAY
        );
    }

    #[test]
    fn assign_bar_lanes_packs_non_overlapping_and_stacks_overlapping() {
        let task = ScheduledTask {
            id: 1,
            name: Arc::from("Row"),
            color: Rgba::BLACK,
            bars: vec![
                ScheduledBar {
                    id: 1,
                    name: Arc::from("A"),
                    start: 100,
                    end: 200,
                },
                ScheduledBar {
                    id: 2,
                    name: Arc::from("B (overlaps A)"),
                    start: 150,
                    end: 250,
                },
                ScheduledBar {
                    id: 3,
                    name: Arc::from("C (fits after A in lane 0)"),
                    start: 200,
                    end: 300,
                },
            ],
            next_bar_id: 4,
        };
        let lanes = assign_bar_lanes(&task);
        assert_eq!(lanes, vec![0, 1, 0]);
        assert_eq!(row_lane_count(&task), 2);
    }

    #[test]
    fn timestamp_binary_search_round_trips_with_x() {
        let (start, end) = default_view_range(TimeGranularity::Day);
        let cols = compute_columns(TimeGranularity::Day, start, end);
        let col_w = 48.0;
        let sample_ts = start + SECS_PER_DAY * 3 + SECS_PER_HOUR * 12;
        let x = timestamp_to_timeline_x(&cols, col_w, sample_ts);
        assert!((x - col_w * 3.5).abs() < 0.5);
        let recovered = timeline_x_to_timestamp(&cols, col_w, x).unwrap();
        assert!((recovered - sample_ts).abs() <= 2);
    }

    #[test]
    fn visible_column_range_applies_overscan_and_clamps() {
        let mut grid = ScheduledTasks::new();
        grid.scroll_x = 0.0;
        let cols = grid.columns();
        let (first, last) = grid.visible_column_range(cols.len());
        assert_eq!(first, 0);
        assert!(last <= cols.len());
        assert!(last > 0);

        grid.scroll_x = grid.effective_col_width() * 4.0;
        let (first_scrolled, _) = grid.visible_column_range(cols.len());
        assert_eq!(first_scrolled, 4 - ScheduledTasks::VISIBLE_COLUMN_OVERSCAN);
    }

    #[test]
    fn zoom_timeline_at_steps_granularity_and_preserves_anchor_timestamp() {
        let mut grid = ScheduledTasks::new();
        grid.time_zoom = ScheduledTasks::TIME_ZOOM_MAX;
        let focus = 200.0;
        let cols_before = grid.columns();
        let anchor_before = timeline_x_to_timestamp(
            &cols_before,
            grid.effective_col_width(),
            grid.scroll_x + focus,
        )
        .unwrap();

        assert!(grid.zoom_timeline_at(focus, true));
        assert_eq!(grid.granularity, TimeGranularity::Hour);
        assert!((grid.time_zoom - ScheduledTasks::TIME_ZOOM_MIN).abs() < 1e-4);

        let cols_after = grid.columns();
        let anchor_after = timeline_x_to_timestamp(
            &cols_after,
            grid.effective_col_width(),
            grid.scroll_x + focus,
        )
        .unwrap();
        // If scroll was not clamped at 0, the timestamp under `focus` stays anchored.
        if grid.scroll_x > 0.0 && grid.scroll_x < grid.max_scroll_x() {
            assert!((anchor_after - anchor_before).abs() <= SECS_PER_HOUR);
        }

        assert!(grid.zoom_timeline_at(focus, false));
        assert_eq!(grid.granularity, TimeGranularity::Day);
        assert!((grid.time_zoom - ScheduledTasks::TIME_ZOOM_MAX).abs() < 1e-4);
    }

    #[test]
    fn frame_size_and_scale_metrics_enforce_bounds_and_scroll_clamp() {
        let mut grid = ScheduledTasks::new();
        grid.scroll_x = 9999.0;
        grid.ensure_layout();
        assert!(grid.scroll_x <= grid.max_scroll_x());

        grid.set_frame_size(100.0, 50.0);
        assert!((grid.width - grid.min_width()).abs() < 1e-4);
        assert!((grid.height - grid.needed_height()).abs() < 1e-4);

        grid.scale_metrics(1.5);
        assert!((grid.header_height - 60.0).abs() < 1e-4);
        assert!((grid.row_height - 54.0).abs() < 1e-4);
        assert!(grid.height >= grid.needed_height());
    }
}
