//! Central background task registry driving the bottom-right Process Manager.
//!
//! Tracks concurrent and sequential jobs across Image Import, Image Decode,
//! Copy Files, Document I/O, and future Output Nodes / AI Requests.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui_duckx::{ProcessItem, ProcessStatus};

const FINISHED_RETENTION: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TaskId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskKind {
    ImageImport,
    ImageDecode,
    CopyFiles,
    DocumentIo,
    AssetDownload,
    #[allow(dead_code)]
    NodeCompute,
    #[allow(dead_code)]
    AiRequest,
}

impl TaskKind {
    pub const fn default_icon(self) -> &'static str {
        match self {
            Self::ImageImport | Self::ImageDecode => "photo",
            Self::CopyFiles => "copy",
            Self::DocumentIo => "device-floppy",
            Self::AssetDownload => "download",
            Self::NodeCompute => "cpu",
            Self::AiRequest => "sparkles",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskStatus {
    Running,
    Completed,
    Cancelled,
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct ManagedTask {
    pub id: TaskId,
    pub kind: TaskKind,
    pub icon: &'static str,
    pub title: String,
    pub detail: Option<String>,
    pub progress: Option<f32>,
    pub status: TaskStatus,
    pub cancellable: bool,
    pub cancel_flag: Arc<AtomicBool>,
    pub finished_at: Option<Instant>,
}

impl ManagedTask {
    fn to_process_item(&self) -> ProcessItem {
        let status = match &self.status {
            TaskStatus::Running => ProcessStatus::Running,
            TaskStatus::Completed => ProcessStatus::Completed,
            TaskStatus::Cancelled => ProcessStatus::Cancelled,
            TaskStatus::Failed(_) => ProcessStatus::Failed,
        };
        let detail = match &self.status {
            TaskStatus::Failed(err) => Some(err.clone()),
            _ => self.detail.clone(),
        };
        let mut item = ProcessItem::new(format!("task-{}", self.id.0), self.title.clone())
            .icon(self.icon)
            .progress(self.progress)
            .status(status)
            .cancellable(self.cancellable);
        if let Some(detail) = detail {
            item = item.detail(detail);
        }
        item
    }
}

#[derive(Default)]
pub struct TaskManager {
    next_id: u64,
    tasks: Vec<ManagedTask>,
}

impl TaskManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn start(
        &mut self,
        kind: TaskKind,
        title: impl Into<String>,
        detail: Option<String>,
        progress: Option<f32>,
        cancellable: bool,
    ) -> (TaskId, Arc<AtomicBool>) {
        self.start_with_icon(
            TaskStart {
                kind,
                icon: kind.default_icon(),
                title: title.into(),
                detail,
                progress,
                cancellable,
            },
            Arc::new(AtomicBool::new(false)),
        )
    }

    pub fn start_with_icon(
        &mut self,
        spec: TaskStart,
        cancel_flag: Arc<AtomicBool>,
    ) -> (TaskId, Arc<AtomicBool>) {
        self.next_id = self.next_id.saturating_add(1);
        let id = TaskId(self.next_id);
        self.tasks.push(ManagedTask {
            id,
            kind: spec.kind,
            icon: spec.icon,
            title: spec.title,
            detail: spec.detail,
            progress: spec.progress.map(|p| p.clamp(0.0, 1.0)),
            status: TaskStatus::Running,
            cancellable: spec.cancellable,
            cancel_flag: Arc::clone(&cancel_flag),
            finished_at: None,
        });
        (id, cancel_flag)
    }
}

pub struct TaskStart {
    pub kind: TaskKind,
    pub icon: &'static str,
    pub title: String,
    pub detail: Option<String>,
    pub progress: Option<f32>,
    pub cancellable: bool,
}

impl TaskManager {
    pub fn parse_process_id(process_id: &str) -> Option<TaskId> {
        process_id
            .strip_prefix("task-")
            .and_then(|num| num.parse::<u64>().ok())
            .map(TaskId)
    }

    #[cfg(test)]
    pub fn get(&self, id: TaskId) -> Option<&ManagedTask> {
        self.tasks.iter().find(|task| task.id == id)
    }

    pub fn update_progress(&mut self, id: TaskId, progress: Option<f32>, detail: Option<String>) {
        if let Some(task) = self.tasks.iter_mut().find(|task| task.id == id)
            && matches!(task.status, TaskStatus::Running)
        {
            task.progress = progress.map(|p| p.clamp(0.0, 1.0));
            if detail.is_some() {
                task.detail = detail;
            }
        }
    }

    pub fn set_title(&mut self, id: TaskId, title: impl Into<String>) {
        if let Some(task) = self.tasks.iter_mut().find(|task| task.id == id) {
            task.title = title.into();
        }
    }

    pub fn complete(&mut self, id: TaskId, detail: Option<String>) {
        if let Some(task) = self.tasks.iter_mut().find(|task| task.id == id) {
            task.status = TaskStatus::Completed;
            task.progress = Some(1.0);
            if detail.is_some() {
                task.detail = detail;
            }
            task.finished_at = Some(Instant::now());
        }
    }

    pub fn cancel(&mut self, id: TaskId) -> Option<TaskKind> {
        let task = self.tasks.iter_mut().find(|task| task.id == id)?;
        task.cancel_flag.store(true, Ordering::Relaxed);
        if matches!(task.status, TaskStatus::Running) {
            task.status = TaskStatus::Cancelled;
            task.finished_at = Some(Instant::now());
        }
        Some(task.kind)
    }

    pub fn mark_cancelled(&mut self, id: TaskId, detail: Option<String>) {
        if let Some(task) = self.tasks.iter_mut().find(|task| task.id == id) {
            task.cancel_flag.store(true, Ordering::Relaxed);
            task.status = TaskStatus::Cancelled;
            if detail.is_some() {
                task.detail = detail;
            }
            task.finished_at = Some(Instant::now());
        }
    }

    pub fn fail(&mut self, id: TaskId, error: impl Into<String>) {
        if let Some(task) = self.tasks.iter_mut().find(|task| task.id == id)
            && matches!(task.status, TaskStatus::Running)
        {
            task.status = TaskStatus::Failed(error.into());
            task.finished_at = None;
        }
    }

    pub fn dismiss(&mut self, id: TaskId) {
        self.tasks.retain(|task| task.id != id);
    }

    pub fn clear_finished(&mut self) {
        self.tasks
            .retain(|task| matches!(task.status, TaskStatus::Running));
    }

    pub fn cancellable_running_ids(&self) -> Vec<TaskId> {
        self.tasks
            .iter()
            .filter(|task| matches!(task.status, TaskStatus::Running) && task.cancellable)
            .map(|task| task.id)
            .collect()
    }

    /// Expires completed and cancelled tasks after a brief visibility window, while keeping
    /// failed tasks until the user dismisses them. Returns true if any task was removed.
    pub fn prune_expired(&mut self, now: Instant) -> bool {
        let before = self.tasks.len();
        self.tasks.retain(|task| match task.status {
            TaskStatus::Running | TaskStatus::Failed(_) => true,
            TaskStatus::Completed | TaskStatus::Cancelled => task
                .finished_at
                .is_none_or(|done| now.saturating_duration_since(done) < FINISHED_RETENTION),
        });
        self.tasks.len() != before
    }

    pub fn has_running(&self) -> bool {
        self.tasks
            .iter()
            .any(|task| matches!(task.status, TaskStatus::Running))
    }

    pub fn has_expiring(&self) -> bool {
        self.tasks.iter().any(|task| {
            matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled)
                && task.finished_at.is_some()
        })
    }

    pub fn has_visible(&self) -> bool {
        !self.tasks.is_empty()
    }

    pub fn to_process_items(&self) -> Vec<ProcessItem> {
        self.tasks
            .iter()
            .map(ManagedTask::to_process_item)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_lifecycle_progress_cancel_and_prune() {
        let mut mgr = TaskManager::new();
        assert!(!mgr.has_visible());

        let (id_a, flag_a) = mgr.start(
            TaskKind::ImageImport,
            "Importing 10 images",
            None,
            Some(0.0),
            true,
        );
        let (id_b, _) = mgr.start(TaskKind::AiRequest, "AI layout", None, None, true);
        assert!(mgr.has_running());
        assert!(mgr.has_visible());

        mgr.update_progress(id_a, Some(0.5), Some("5 / 10".to_string()));
        assert_eq!(mgr.get(id_a).unwrap().progress, Some(0.5));

        assert_eq!(mgr.cancel(id_a), Some(TaskKind::ImageImport));
        assert!(flag_a.load(Ordering::Relaxed));
        assert!(matches!(
            mgr.get(id_a).unwrap().status,
            TaskStatus::Cancelled
        ));

        mgr.fail(id_b, "Network timeout");
        assert!(!mgr.has_running());
        // A stop that already landed must not be rewritten when a late error arrives.
        mgr.fail(id_a, "No image connected");
        assert!(matches!(
            mgr.get(id_a).unwrap().status,
            TaskStatus::Cancelled
        ));

        let future = Instant::now() + FINISHED_RETENTION + Duration::from_millis(50);
        assert!(mgr.prune_expired(future));
        // Cancelled task pruned after retention; failed task persists until dismissed.
        assert!(mgr.get(id_a).is_none());
        assert!(mgr.get(id_b).is_some());

        mgr.dismiss(id_b);
        assert!(!mgr.has_visible());
    }
}
