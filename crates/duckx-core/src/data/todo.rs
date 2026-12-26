//! Todo list payload: self-contained checklist card with tasks, details, and FrameBounds scaling.

use std::ops::Range;
use std::sync::Arc;

use crate::data::payload::{MAX_FONT_SIZE, MAX_LINE_HEIGHT, MIN_FONT_SIZE, MIN_LINE_HEIGHT};

/// Single task inside a [`TodoList`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TodoTask {
    pub id: u64,
    pub label: Arc<str>,
    pub detail: Arc<str>,
    pub completed: bool,
    pub expanded: bool,
}

/// Snapshot of a task's editable content used by Copy Data / Paste Data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TodoTaskSeed {
    pub label: Arc<str>,
    pub detail: Arc<str>,
    pub completed: bool,
    pub expanded: bool,
}

/// Self-contained Todo List canvas object.
///
/// Visual colors follow the active application theme so switching themes updates
/// all Todo List cards live; geometry and typography scale proportionally when
/// resized with `Ctrl` held via [`Self::scale_metrics`].
#[derive(Clone, Debug, PartialEq)]
pub struct TodoList {
    pub title: Arc<str>,
    pub tasks: Vec<TodoTask>,
    pub next_task_id: u64,
    pub width: f32,
    pub height: f32,
    pub padding: f32,
    pub row_gap: f32,
    pub header_height: f32,
    pub footer_height: f32,
    pub corner_radius: f32,
    pub task_corner_radius: f32,
    pub font_size: f32,
    pub line_height: f32,
    pub task_collapsed_height: f32,
    pub task_detail_height: f32,
}

impl Default for TodoList {
    fn default() -> Self {
        Self::new()
    }
}

impl TodoList {
    pub const DEFAULT_TITLE: &'static str = "Todo List";
    pub const DEFAULT_WIDTH: f32 = 320.0;
    pub const DEFAULT_PADDING: f32 = 8.0;
    pub const DEFAULT_ROW_GAP: f32 = 8.0;
    pub const DEFAULT_HEADER_HEIGHT: f32 = 40.0;
    pub const DEFAULT_FOOTER_HEIGHT: f32 = 40.0;
    pub const DEFAULT_CORNER_RADIUS: f32 = 10.0;
    pub const DEFAULT_TASK_CORNER_RADIUS: f32 = 6.0;
    pub const DEFAULT_FONT_SIZE: f32 = 14.0;
    pub const DEFAULT_LINE_HEIGHT: f32 = 18.0;
    pub const DEFAULT_TASK_COLLAPSED_HEIGHT: f32 = 36.0;
    pub const DEFAULT_TASK_DETAIL_HEIGHT: f32 = 56.0;
    pub const COLLAPSED_ZOOM_THRESHOLD: f32 = 0.3;
    pub const DETAIL_PLACEHOLDER: &'static str = "Add details…";

    /// Creates a new Todo List with 2 starter tasks (`Task 1`, `Task 2`).
    pub fn new() -> Self {
        let mut list = Self::empty(Self::DEFAULT_TITLE);
        list.add_default_task();
        list.add_default_task();
        list
    }

    /// Creates an empty Todo List with the given title and tight default height.
    pub fn empty(title: impl Into<Arc<str>>) -> Self {
        let title_arc = title.into();
        let normalized = if title_arc.trim().is_empty() {
            Arc::from(Self::DEFAULT_TITLE)
        } else {
            title_arc
        };
        let mut list = Self {
            title: normalized,
            tasks: Vec::new(),
            next_task_id: 1,
            width: Self::DEFAULT_WIDTH,
            height: 0.0,
            padding: Self::DEFAULT_PADDING,
            row_gap: Self::DEFAULT_ROW_GAP,
            header_height: Self::DEFAULT_HEADER_HEIGHT,
            footer_height: Self::DEFAULT_FOOTER_HEIGHT,
            corner_radius: Self::DEFAULT_CORNER_RADIUS,
            task_corner_radius: Self::DEFAULT_TASK_CORNER_RADIUS,
            font_size: Self::DEFAULT_FONT_SIZE,
            line_height: Self::DEFAULT_LINE_HEIGHT,
            task_collapsed_height: Self::DEFAULT_TASK_COLLAPSED_HEIGHT,
            task_detail_height: Self::DEFAULT_TASK_DETAIL_HEIGHT,
        };
        list.height = list.needed_height();
        list
    }

    /// Creates a new Todo List sized to at least `(width, height)`, preserving starter tasks.
    pub fn with_size(width: f32, height: f32) -> Self {
        let mut list = Self::new();
        list.set_frame_size(width, height);
        list
    }

    /// Tight height of a default 2-task Todo List (`176.0`).
    pub const fn default_height() -> f32 {
        Self::DEFAULT_HEADER_HEIGHT
            + Self::DEFAULT_PADDING * 2.0
            + Self::DEFAULT_TASK_COLLAPSED_HEIGHT * 2.0
            + Self::DEFAULT_ROW_GAP
            + Self::DEFAULT_FOOTER_HEIGHT
    }

    /// Returns `true` when the canvas zoom is below the fold threshold (`0.3`).
    pub fn is_zoom_collapsed(zoom: f32) -> bool {
        zoom < Self::COLLAPSED_ZOOM_THRESHOLD
    }

    pub fn detail_is_placeholder(detail: &str) -> bool {
        detail.is_empty() || detail == Self::DETAIL_PLACEHOLDER
    }

    pub fn detail_for_display(detail: &str) -> &str {
        if Self::detail_is_placeholder(detail) {
            Self::DETAIL_PLACEHOLDER
        } else {
            detail
        }
    }

    pub fn detail_for_edit(detail: &str) -> &str {
        if Self::detail_is_placeholder(detail) {
            ""
        } else {
            detail
        }
    }

    pub fn min_width(&self) -> f32 {
        self.padding * 2.0 + 80.0
    }

    pub fn task_height(&self, task: &TodoTask) -> f32 {
        if task.expanded {
            self.task_collapsed_height + self.task_detail_height
        } else {
            self.task_collapsed_height
        }
    }

    pub fn needed_height(&self) -> f32 {
        let mut content_h = 0.0_f32;
        for (index, task) in self.tasks.iter().enumerate() {
            if index > 0 {
                content_h += self.row_gap;
            }
            content_h += self.task_height(task);
        }
        self.header_height + self.padding * 2.0 + content_h + self.footer_height
    }

    /// Ensures `self.height` is at least `self.needed_height()`.
    pub fn ensure_height(&mut self) {
        let min_w = self.min_width();
        if !self.width.is_finite() || self.width < min_w {
            self.width = min_w;
        }
        let needed = self.needed_height();
        if !self.height.is_finite() || self.height < needed {
            self.height = needed;
        }
    }

    fn adjust_height_preserving_extra(&mut self, old_needed: f32) {
        let extra = (self.height - old_needed).max(0.0);
        self.height = self.needed_height() + extra;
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
    }

    pub fn scale_metrics(&mut self, factor: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let line_ratio = if self.font_size > 0.0 {
            self.line_height / self.font_size
        } else {
            Self::DEFAULT_LINE_HEIGHT / Self::DEFAULT_FONT_SIZE
        };
        self.font_size = (self.font_size * factor).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE.min(128.0));
        self.line_height =
            (self.font_size * line_ratio).clamp(MIN_LINE_HEIGHT, MAX_LINE_HEIGHT.min(256.0));
        self.padding = (self.padding * factor).clamp(2.0, 64.0);
        self.row_gap = (self.row_gap * factor).clamp(2.0, 64.0);
        self.header_height = (self.header_height * factor).clamp(20.0, 256.0);
        self.footer_height = (self.footer_height * factor).clamp(20.0, 256.0);
        self.corner_radius = (self.corner_radius * factor).clamp(0.0, 128.0);
        self.task_corner_radius = (self.task_corner_radius * factor).clamp(0.0, 64.0);
        self.task_collapsed_height = (self.task_collapsed_height * factor).clamp(20.0, 256.0);
        self.task_detail_height = (self.task_detail_height * factor).clamp(24.0, 512.0);
        self.ensure_height();
    }

    pub fn set_title(&mut self, title: &str) {
        let trimmed = title.trim();
        self.title = if trimmed.is_empty() {
            Arc::from(Self::DEFAULT_TITLE)
        } else {
            Arc::from(trimmed)
        };
    }

    pub fn add_task(&mut self, label: impl Into<Arc<str>>) -> u64 {
        let old_needed = self.needed_height();
        let id = self.next_task_id.max(1);
        self.next_task_id = id + 1;
        self.tasks.push(TodoTask {
            id,
            label: label.into(),
            detail: Arc::from(""),
            completed: false,
            expanded: false,
        });
        self.adjust_height_preserving_extra(old_needed);
        id
    }

    pub fn add_default_task(&mut self) -> u64 {
        let label = format!("Task {}", self.tasks.len() + 1);
        self.add_task(label)
    }

    pub fn remove_task(&mut self, task_id: u64) -> bool {
        let Some(pos) = self.tasks.iter().position(|t| t.id == task_id) else {
            return false;
        };
        let old_needed = self.needed_height();
        self.tasks.remove(pos);
        self.adjust_height_preserving_extra(old_needed);
        true
    }

    pub fn toggle_task_completed(&mut self, task_id: u64) -> bool {
        let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) else {
            return false;
        };
        task.completed = !task.completed;
        true
    }

    pub fn toggle_task_expanded(&mut self, task_id: u64) -> bool {
        if !self.tasks.iter().any(|t| t.id == task_id) {
            return false;
        }
        let old_needed = self.needed_height();
        if let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) {
            task.expanded = !task.expanded;
        }
        self.adjust_height_preserving_extra(old_needed);
        true
    }

    pub fn set_task_label(&mut self, task_id: u64, label: &str) -> bool {
        let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) else {
            return false;
        };
        task.label = Arc::from(label);
        true
    }

    pub fn set_task_detail(&mut self, task_id: u64, detail: &str) -> bool {
        let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) else {
            return false;
        };
        let normalized = if Self::detail_is_placeholder(detail) {
            ""
        } else {
            detail
        };
        task.detail = Arc::from(normalized);
        true
    }

    pub fn splice_task_detail(
        &mut self,
        task_id: u64,
        range: Range<usize>,
        replacement: &str,
    ) -> bool {
        let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) else {
            return false;
        };
        let current = Self::detail_for_edit(&task.detail);
        let start = floor_char_boundary(current, range.start);
        let end = ceil_char_boundary(current, range.end).max(start);
        let mut next = String::with_capacity(current.len() - (end - start) + replacement.len());
        next.push_str(&current[..start]);
        next.push_str(replacement);
        next.push_str(&current[end..]);
        task.detail = Arc::from(next);
        true
    }

    pub fn move_task_to_index(&mut self, task_id: u64, to_index: usize) -> bool {
        let Some(from_index) = self.tasks.iter().position(|t| t.id == task_id) else {
            return false;
        };
        if from_index == to_index {
            return false;
        }
        let task = self.tasks.remove(from_index);
        let mut insert_at = to_index;
        if insert_at > from_index {
            insert_at -= 1;
        }
        insert_at = insert_at.min(self.tasks.len());
        self.tasks.insert(insert_at, task);
        true
    }

    pub fn export_seeds(&self) -> Vec<TodoTaskSeed> {
        self.tasks
            .iter()
            .map(|task| TodoTaskSeed {
                label: Arc::clone(&task.label),
                detail: Arc::clone(&task.detail),
                completed: task.completed,
                expanded: task.expanded,
            })
            .collect()
    }

    pub fn append_seeds(&mut self, seeds: &[TodoTaskSeed]) -> usize {
        if seeds.is_empty() {
            return 0;
        }
        let old_needed = self.needed_height();
        let mut added = 0usize;
        for seed in seeds {
            let id = self.next_task_id.max(1);
            self.next_task_id = id + 1;
            let detail = Self::detail_for_edit(&seed.detail);
            self.tasks.push(TodoTask {
                id,
                label: Arc::clone(&seed.label),
                detail: Arc::from(detail),
                completed: seed.completed,
                expanded: seed.expanded,
            });
            added += 1;
        }
        self.adjust_height_preserving_extra(old_needed);
        added
    }

    pub fn task(&self, task_id: u64) -> Option<&TodoTask> {
        self.tasks.iter().find(|t| t.id == task_id)
    }

    pub fn completed_count(&self) -> usize {
        self.tasks.iter().filter(|t| t.completed).count()
    }

    pub fn progress_label(&self) -> String {
        format!("{} of {}", self.completed_count(), self.tasks.len())
    }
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
    fn default_list_has_two_tasks_and_tight_height() {
        let list = TodoList::new();
        assert_eq!(list.title.as_ref(), "Todo List");
        assert_eq!(list.tasks.len(), 2);
        assert_eq!(list.tasks[0].label.as_ref(), "Task 1");
        assert_eq!(list.tasks[1].label.as_ref(), "Task 2");
        assert_eq!(list.width, 320.0);
        assert_eq!(list.height, TodoList::default_height());
        assert_eq!(list.height, 176.0);
    }

    #[test]
    fn add_remove_expand_preserve_extra_height() {
        let mut list = TodoList::with_size(360.0, 210.0);
        let extra = list.height - list.needed_height();
        assert!((extra - 34.0).abs() < 1e-4);

        let third_id = list.add_default_task();
        assert_eq!(list.tasks.len(), 3);
        assert!((list.height - (list.needed_height() + extra)).abs() < 1e-4);

        assert!(list.toggle_task_expanded(third_id));
        assert!(list.task(third_id).unwrap().expanded);
        assert!((list.height - (list.needed_height() + extra)).abs() < 1e-4);

        assert!(list.toggle_task_expanded(third_id));
        assert!(!list.task(third_id).unwrap().expanded);
        assert!((list.height - (list.needed_height() + extra)).abs() < 1e-4);

        assert!(list.remove_task(third_id));
        assert_eq!(list.tasks.len(), 2);
        assert!((list.height - 210.0).abs() < 1e-4);
    }

    #[test]
    fn move_task_handles_forward_and_backward_indices() {
        let mut list = TodoList::new();
        let t3 = list.add_default_task();
        let t1 = list.tasks[0].id;
        let t2 = list.tasks[1].id;

        // Move t1 (index 0) past t2 to slot before index 2 -> [t2, t1, t3]
        assert!(list.move_task_to_index(t1, 2));
        assert_eq!(
            list.tasks.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![t2, t1, t3]
        );

        // Move t3 (index 2) to index 0 -> [t3, t2, t1]
        assert!(list.move_task_to_index(t3, 0));
        assert_eq!(
            list.tasks.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![t3, t2, t1]
        );

        // No-op move
        assert!(!list.move_task_to_index(t3, 0));
    }

    #[test]
    fn scale_metrics_and_splice_utf8_and_seeds_round_trip() {
        let mut list = TodoList::new();
        let t1 = list.tasks[0].id;
        assert!(list.splice_task_detail(t1, 0..0, "สวัสดี"));
        let end = "สวัสดี".len();
        assert!(list.splice_task_detail(t1, end..end, " world"));
        assert_eq!(list.task(t1).unwrap().detail.as_ref(), "สวัสดี world");
        // Mid-codepoint range clamps safely without panicking.
        assert!(list.splice_task_detail(t1, 1..2, "ส"));
        assert!(list.toggle_task_completed(t1));

        let seeds = list.export_seeds();
        let mut other = TodoList::empty("Target");
        assert_eq!(other.append_seeds(&seeds), 2);
        assert_eq!(other.tasks[0].label.as_ref(), "Task 1");
        assert_eq!(other.tasks[0].detail.as_ref(), "สวัสดี world");
        assert!(other.tasks[0].completed);

        list.scale_metrics(1.5);
        assert!((list.font_size - 21.0).abs() < 1e-4);
        assert!((list.padding - 12.0).abs() < 1e-4);
        assert!(list.height >= list.needed_height());
    }

    #[test]
    fn progress_label_tracks_completed_and_total_tasks() {
        let empty = TodoList::empty("Empty");
        assert_eq!(empty.completed_count(), 0);
        assert_eq!(empty.progress_label(), "0 of 0");

        let mut list = TodoList::new();
        assert_eq!(list.completed_count(), 0);
        assert_eq!(list.progress_label(), "0 of 2");

        let first_id = list.tasks[0].id;
        assert!(list.toggle_task_completed(first_id));
        assert_eq!(list.completed_count(), 1);
        assert_eq!(list.progress_label(), "1 of 2");

        let second_id = list.tasks[1].id;
        assert!(list.toggle_task_completed(second_id));
        assert_eq!(list.completed_count(), 2);
        assert_eq!(list.progress_label(), "2 of 2");
    }
}
