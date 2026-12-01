//! Copy Files utility (`Utility > Copy Files`): modal state, tree diff/filtering,
//! background rescanning, OS folder integration, and chunked multi-threaded file copy.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender, TryRecvError};
use std::time::{Duration, Instant};

use crate::picker::{PickerOutcome, picker_outcome};
use duckx_core::{
    CopyFiles, CopyFilesMode, CopyFilesNodeStatus, CopyFilesSummaryStatus, ObjectId, Payload,
    SetCopyFiles, Vec2,
};
use gpui::{
    ClipboardItem, Context, PathPromptOptions, Pixels, Point, ScrollHandle, SharedString, Size,
    Window, point, px, size,
};
use gpui_duckx::{
    CanvasCopyFilesPreviewEntry, CanvasCopyFilesStatus, CanvasCopyFilesSummaryStatus,
    ModalGeometry, SnackbarKind,
};

use crate::copy_files_scan::{
    COPY_FILES_SCAN_MAX_DEPTH, COPY_FILES_SCAN_MAX_ENTRIES, ScanOutput, diff, diff_to,
    normalize_rel_key, walk,
};
use crate::editor::Editor;
use crate::tasks::TaskKind;
use crate::tortoise_svn::{TortoiseSvnCommand, is_svn_working_copy_path, spawn_tortoise_svn};

pub(crate) const COPY_FILES_DEFAULT_LABEL: &str = CopyFiles::DEFAULT_LABEL;
pub(crate) const COPY_FILES_MODAL_DEFAULT_WIDTH: f32 = 1024.0;
pub(crate) const COPY_FILES_MODAL_DEFAULT_HEIGHT: f32 = 560.0;
pub(crate) const COPY_FILES_MODAL_MIN_WIDTH: f32 = 560.0;
pub(crate) const COPY_FILES_MODAL_MIN_HEIGHT: f32 = 360.0;

pub(crate) const COPY_FILES_FROM_NAME_COL_DEFAULT: f32 = CopyFiles::DEFAULT_NAME_COL_WIDTH;
pub(crate) const COPY_FILES_FROM_NAME_COL_MIN: f32 = CopyFiles::MIN_NAME_COL_WIDTH;
pub(crate) const COPY_FILES_FROM_RIGHT_COLS_MIN: f32 = 24.0;

const COPY_FILES_BACKGROUND_SCAN_POLL_MS: u64 = 1_000;

pub(crate) fn status_to_canvas(status: CopyFilesNodeStatus) -> CanvasCopyFilesStatus {
    match status {
        CopyFilesNodeStatus::Modified => CanvasCopyFilesStatus::Modified,
        CopyFilesNodeStatus::NewInFrom => CanvasCopyFilesStatus::NewInFrom,
        CopyFilesNodeStatus::Older => CanvasCopyFilesStatus::Older,
        CopyFilesNodeStatus::Unchanged => CanvasCopyFilesStatus::Unchanged,
    }
}

pub(crate) fn canvas_status_to_core(status: CanvasCopyFilesStatus) -> CopyFilesNodeStatus {
    match status {
        CanvasCopyFilesStatus::Modified => CopyFilesNodeStatus::Modified,
        CanvasCopyFilesStatus::NewInFrom => CopyFilesNodeStatus::NewInFrom,
        CanvasCopyFilesStatus::Older => CopyFilesNodeStatus::Older,
        CanvasCopyFilesStatus::Unchanged => CopyFilesNodeStatus::Unchanged,
    }
}

pub(crate) fn summary_to_canvas(status: CopyFilesSummaryStatus) -> CanvasCopyFilesSummaryStatus {
    match status {
        CopyFilesSummaryStatus::New => CanvasCopyFilesSummaryStatus::New,
        CopyFilesSummaryStatus::Modified => CanvasCopyFilesSummaryStatus::Modified,
        CopyFilesSummaryStatus::Older => CanvasCopyFilesSummaryStatus::Older,
        CopyFilesSummaryStatus::Same => CanvasCopyFilesSummaryStatus::Same,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CopyFilesSide {
    From,
    To,
}

pub(crate) struct CopyFilesRuntime {
    pub(crate) modal: Option<CopyFilesModalState>,
    pub(crate) modal_session_size: Option<Size<Pixels>>,
    pub(crate) from_scroll_handle: ScrollHandle,
    pub(crate) to_scroll_handle: ScrollHandle,
    pub(crate) background_scan: HashMap<ObjectId, CopyFilesBackgroundScanRuntime>,
    pub(crate) background_scan_poller_armed: bool,
    pub(crate) widget_scans: HashMap<ObjectId, CopyFilesWidgetScanState>,
    pub(crate) needs_initial_scan: bool,
}

impl CopyFilesRuntime {
    pub(crate) fn new() -> Self {
        Self {
            modal: None,
            modal_session_size: None,
            from_scroll_handle: ScrollHandle::new(),
            to_scroll_handle: ScrollHandle::new(),
            background_scan: HashMap::new(),
            background_scan_poller_armed: false,
            widget_scans: HashMap::new(),
            needs_initial_scan: true,
        }
    }

    pub(crate) fn reset_document_state(&mut self) {
        self.modal = None;
        self.widget_scans.clear();
        self.background_scan.clear();
        self.background_scan_poller_armed = false;
        self.needs_initial_scan = false;
    }
}

#[derive(Clone, Debug)]
pub(crate) struct CopyFilesNode {
    pub path: SharedString,
    pub name: SharedString,
    pub depth: u32,
    pub is_dir: bool,
    pub expanded: bool,
    pub checked: bool,
    pub modified_label: SharedString,
    pub status: CopyFilesNodeStatus,
    pub progress: Option<f32>,
}

/// Per-widget runtime state for background rescans (not persisted).
#[derive(Clone, Debug, Default)]
pub(crate) struct CopyFilesBackgroundScanRuntime {
    pub scan_in_flight: bool,
    pub scan_token: u64,
    pub next_scan_at_secs: Option<u64>,
}

/// Transient per-widget scan cache used to paint the canvas card preview
/// with memoized filtered rows and counts.
#[derive(Clone, Debug, Default)]
pub(crate) struct CopyFilesWidgetScanState {
    pub scan_token: u64,
    pub scanning: bool,
    pub from_nodes: Vec<CopyFilesNode>,
    pub tree_dirty: bool,
    pub cached_filter: Option<CopyFilesNodeStatus>,
    pub cached_filtered_entries: Arc<Vec<CanvasCopyFilesPreviewEntry>>,
    pub cached_status_counts: (usize, usize, usize),
    pub cached_has_any_selected: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct CopyFilesFromNameColumnDrag {
    pub start_cursor_x: Pixels,
    pub start_width: Pixels,
}

#[derive(Clone)]
pub(crate) struct CopyFilesRowContextMenu {
    pub position: Point<Pixels>,
    pub is_dir: bool,
    pub name: SharedString,
    pub full_path: SharedString,
    pub is_svn_working_copy: bool,
    pub open_submenu: Option<SharedString>,
}

#[derive(Clone)]
pub(crate) struct CopyFilesPathContextMenu {
    pub side: CopyFilesSide,
    pub position: Point<Pixels>,
    pub root_path: SharedString,
    pub is_svn_working_copy: bool,
    pub open_submenu: Option<SharedString>,
}

#[derive(Clone, Copy)]
pub(crate) struct CopyFilesScrollDrag {
    pub widget_id: ObjectId,
    pub initial_scroll_y: f32,
    pub drag_start_y: Pixels,
}

/// Dominant FROM-side diff status across leaf files (New > Modified > Older > Same).
pub(crate) fn dominant_from_summary_status(
    nodes: &[CopyFilesNode],
) -> Option<CopyFilesSummaryStatus> {
    let mut saw_leaf = false;
    let mut has_new = false;
    let mut has_modified = false;
    let mut has_older = false;
    let mut has_same = false;

    for node in nodes {
        if node.is_dir {
            continue;
        }
        saw_leaf = true;
        match node.status {
            CopyFilesNodeStatus::NewInFrom => has_new = true,
            CopyFilesNodeStatus::Modified => has_modified = true,
            CopyFilesNodeStatus::Older => has_older = true,
            CopyFilesNodeStatus::Unchanged => has_same = true,
        }
    }

    if !saw_leaf {
        None
    } else if has_new {
        Some(CopyFilesSummaryStatus::New)
    } else if has_modified {
        Some(CopyFilesSummaryStatus::Modified)
    } else if has_older {
        Some(CopyFilesSummaryStatus::Older)
    } else if has_same {
        Some(CopyFilesSummaryStatus::Same)
    } else {
        None
    }
}

/// Aggregated state for the single active Copy Files modal.
#[derive(Clone)]
pub(crate) struct CopyFilesModalState {
    pub widget_id: Option<ObjectId>,
    pub geometry: ModalGeometry,
    pub from_path: SharedString,
    pub to_path: SharedString,
    pub mode: CopyFilesMode,
    pub from_nodes: Vec<CopyFilesNode>,
    pub to_nodes: Vec<CopyFilesNode>,
    pub from_name_column_width: Pixels,
    pub from_name_column_drag: Option<CopyFilesFromNameColumnDrag>,
    pub scan_token: u64,
    pub scanning: bool,
    pub scan_error: Option<SharedString>,
    pub to_scan_error: Option<SharedString>,
    pub from_truncated: bool,
    pub to_truncated: bool,
    pub status_legend_side: Option<CopyFilesSide>,
    pub copying: bool,
    pub copy_token: u64,
    pub copy_total: usize,
    pub copy_done: usize,
    pub copy_done_bytes: u64,
    pub copy_total_bytes: u64,
    pub copy_current_label: SharedString,
    pub copy_error: Option<SharedString>,
    pub copy_summary: Option<SharedString>,
    pub copy_cancel: Option<Arc<AtomicBool>>,
    pub last_checked_index: Option<usize>,
    pub to_match_only: bool,
    pub from_selected_only: bool,
    pub status_filter: Option<CopyFilesNodeStatus>,
    pub auto_select_new: bool,
    pub background_scan_enabled: bool,
    pub background_scan_interval_secs: u32,
    pub background_scan_interval_draft: SharedString,
    pub row_context_menu: Option<CopyFilesRowContextMenu>,
    pub path_context_menu: Option<CopyFilesPathContextMenu>,
    pub headless: bool,
    pub auto_start_pending: bool,
}

impl CopyFilesModalState {
    pub(crate) fn new(widget_id: Option<ObjectId>, viewport_size: Size<Pixels>) -> Self {
        let geometry = ModalGeometry::centered(
            viewport_size,
            size(
                px(COPY_FILES_MODAL_DEFAULT_WIDTH),
                px(COPY_FILES_MODAL_DEFAULT_HEIGHT),
            ),
            size(
                px(COPY_FILES_MODAL_MIN_WIDTH),
                px(COPY_FILES_MODAL_MIN_HEIGHT),
            ),
        );
        Self {
            widget_id,
            geometry,
            from_path: SharedString::from(""),
            to_path: SharedString::from(""),
            mode: CopyFilesMode::Modified,
            from_nodes: Vec::new(),
            to_nodes: Vec::new(),
            from_name_column_width: px(COPY_FILES_FROM_NAME_COL_DEFAULT),
            from_name_column_drag: None,
            scan_token: 0,
            scanning: false,
            scan_error: None,
            to_scan_error: None,
            from_truncated: false,
            to_truncated: false,
            status_legend_side: None,
            copying: false,
            copy_token: 0,
            copy_total: 0,
            copy_done: 0,
            copy_done_bytes: 0,
            copy_total_bytes: 0,
            copy_current_label: SharedString::from(""),
            copy_error: None,
            copy_summary: None,
            copy_cancel: None,
            last_checked_index: None,
            to_match_only: false,
            from_selected_only: false,
            status_filter: None,
            auto_select_new: false,
            background_scan_enabled: false,
            background_scan_interval_secs: CopyFiles::BG_SCAN_DEFAULT_INTERVAL_SECS,
            background_scan_interval_draft: SharedString::from(
                CopyFiles::BG_SCAN_DEFAULT_INTERVAL_SECS.to_string(),
            ),
            row_context_menu: None,
            path_context_menu: None,
            headless: false,
            auto_start_pending: false,
        }
    }

    pub(crate) fn select_all(&mut self) {
        for node in &mut self.from_nodes {
            node.checked = true;
        }
        self.last_checked_index = None;
    }

    pub(crate) fn deselect_all(&mut self) {
        for node in &mut self.from_nodes {
            node.checked = false;
        }
        self.last_checked_index = None;
    }

    pub(crate) fn toggle_check(&mut self, index: usize) {
        let Some(node) = self.from_nodes.get(index) else {
            return;
        };
        let new_state = !node.checked;
        let depth = node.depth;
        let is_dir = node.is_dir;
        self.from_nodes[index].checked = new_state;
        if is_dir {
            for child in self.from_nodes.iter_mut().skip(index + 1) {
                if child.depth <= depth {
                    break;
                }
                child.checked = new_state;
            }
        }
        self.refresh_parent_check_state(index);
        self.last_checked_index = Some(index);
    }

    pub(crate) fn shift_toggle_range(&mut self, target_idx: usize) {
        let Some(target_node) = self.from_nodes.get(target_idx) else {
            return;
        };
        if target_node.is_dir {
            self.toggle_check(target_idx);
            return;
        }
        let Some(anchor_idx) = self.last_checked_index else {
            self.toggle_check(target_idx);
            return;
        };

        let visible: Vec<(usize, bool)> = self
            .visible_nodes()
            .iter()
            .map(|(i, n)| (*i, n.is_dir))
            .collect();
        let Some(anchor_pos) = visible.iter().position(|(i, _)| *i == anchor_idx) else {
            self.toggle_check(target_idx);
            return;
        };
        let Some(target_pos) = visible.iter().position(|(i, _)| *i == target_idx) else {
            return;
        };
        let (lo, hi) = if anchor_pos <= target_pos {
            (anchor_pos, target_pos)
        } else {
            (target_pos, anchor_pos)
        };

        let new_state = !target_node.checked;
        let file_indices: Vec<usize> = visible[lo..=hi]
            .iter()
            .filter(|(_, is_dir)| !*is_dir)
            .map(|(i, _)| *i)
            .collect();
        for i in file_indices {
            self.from_nodes[i].checked = new_state;
        }

        self.refresh_folder_checked_state();
    }

    fn refresh_parent_check_state(&mut self, index: usize) {
        let Some(node) = self.from_nodes.get(index) else {
            return;
        };
        let mut child_depth = node.depth;
        if child_depth == 0 {
            return;
        }
        let mut cursor = index;
        while child_depth > 0 {
            let parent_depth = child_depth - 1;
            let Some(parent_idx) = self.from_nodes[..cursor]
                .iter()
                .rposition(|node| node.depth == parent_depth && node.is_dir)
            else {
                break;
            };
            let any_child_checked = self
                .from_nodes
                .iter()
                .skip(parent_idx + 1)
                .take_while(|child| child.depth > parent_depth)
                .any(|child| child.checked);
            self.from_nodes[parent_idx].checked = any_child_checked;
            cursor = parent_idx;
            child_depth = parent_depth;
        }
    }

    pub(crate) fn toggle_expand(&mut self, index: usize) {
        if let Some(node) = self.from_nodes.get_mut(index)
            && node.is_dir
        {
            node.expanded = !node.expanded;
        }
    }

    pub(crate) fn toggle_to_expand(&mut self, index: usize) {
        if let Some(node) = self.to_nodes.get_mut(index)
            && node.is_dir
        {
            node.expanded = !node.expanded;
        }
    }

    pub(crate) fn visible_nodes(&self) -> Vec<(usize, &CopyFilesNode)> {
        let status_indices = self
            .status_filter
            .map(|status| Self::status_filter_visible_indices(&self.from_nodes, status));
        if self.from_selected_only || status_indices.is_some() {
            Self::flatten_visible_filtered(&self.from_nodes, |idx, node| {
                let status_ok = status_indices
                    .as_ref()
                    .is_none_or(|indices| indices.contains(&idx));
                let selected_ok = !self.from_selected_only || node.checked;
                status_ok && selected_ok
            })
        } else {
            Self::flatten_visible(&self.from_nodes)
        }
    }

    pub(crate) fn visible_to_nodes(&self) -> Vec<(usize, &CopyFilesNode)> {
        if self.to_match_only {
            let from_paths: HashSet<String> = self
                .from_nodes
                .iter()
                .filter(|n| n.checked)
                .map(|n| normalize_rel_key(Path::new(n.path.as_ref())))
                .collect();
            Self::flatten_visible_filtered(&self.to_nodes, |_idx, node| {
                from_paths.contains(&normalize_rel_key(Path::new(node.path.as_ref())))
            })
        } else {
            Self::flatten_visible(&self.to_nodes)
        }
    }

    pub(crate) fn leaf_status_count(nodes: &[CopyFilesNode], status: CopyFilesNodeStatus) -> usize {
        nodes
            .iter()
            .filter(|node| !node.is_dir && node.status == status)
            .count()
    }

    /// Indices of nodes visible when filtering by diff status (O(n) stack pass).
    pub(crate) fn status_filter_visible_indices(
        nodes: &[CopyFilesNode],
        filter: CopyFilesNodeStatus,
    ) -> HashSet<usize> {
        let mut visible = HashSet::new();
        let mut chain: Vec<usize> = Vec::new();
        for (idx, node) in nodes.iter().enumerate() {
            while let Some(&top) = chain.last() {
                if nodes[top].depth >= node.depth {
                    chain.pop();
                } else {
                    break;
                }
            }
            if !node.is_dir && node.status == filter {
                visible.insert(idx);
                for &ancestor in &chain {
                    visible.insert(ancestor);
                }
            }
            if node.is_dir {
                chain.push(idx);
            }
        }
        visible
    }

    fn flatten_visible(nodes: &[CopyFilesNode]) -> Vec<(usize, &CopyFilesNode)> {
        let mut out = Vec::with_capacity(nodes.len());
        let mut skip_until_depth: Option<u32> = None;
        for (idx, node) in nodes.iter().enumerate() {
            if let Some(depth) = skip_until_depth {
                if node.depth > depth {
                    continue;
                }
                skip_until_depth = None;
            }
            out.push((idx, node));
            if node.is_dir && !node.expanded {
                skip_until_depth = Some(node.depth);
            }
        }
        out
    }

    pub(crate) fn flatten_visible_filtered<F>(
        nodes: &[CopyFilesNode],
        include: F,
    ) -> Vec<(usize, &CopyFilesNode)>
    where
        F: Fn(usize, &CopyFilesNode) -> bool,
    {
        let mut out = Vec::with_capacity(nodes.len());
        let mut skip_until_depth: Option<u32> = None;
        for (idx, node) in nodes.iter().enumerate() {
            if let Some(depth) = skip_until_depth {
                if node.depth > depth {
                    continue;
                }
                skip_until_depth = None;
            }
            if !include(idx, node) {
                if node.is_dir {
                    skip_until_depth = Some(node.depth);
                }
                continue;
            }
            out.push((idx, node));
            if node.is_dir && !node.expanded {
                skip_until_depth = Some(node.depth);
            }
        }
        out
    }

    pub(crate) fn swap_paths(&mut self) {
        std::mem::swap(&mut self.from_path, &mut self.to_path);
    }

    pub(crate) fn apply_folder_expansion_overrides(
        &mut self,
        from_overrides: &[Arc<str>],
        to_overrides: &[Arc<str>],
    ) {
        Self::apply_folder_expansion_overrides_to(&mut self.from_nodes, from_overrides);
        Self::apply_folder_expansion_overrides_to(&mut self.to_nodes, to_overrides);
    }

    fn apply_folder_expansion_overrides_to(nodes: &mut [CopyFilesNode], overrides: &[Arc<str>]) {
        if overrides.is_empty() {
            return;
        }
        let set: HashSet<String> = overrides
            .iter()
            .map(|s| normalize_rel_key(Path::new(s.as_ref())))
            .collect();
        for node in nodes {
            if node.is_dir && set.contains(&normalize_rel_key(Path::new(node.path.as_ref()))) {
                node.expanded = true;
            }
        }
    }

    pub(crate) fn apply_selection_policy(&mut self, selected: &[Arc<str>], auto_select_new: bool) {
        self.auto_select_new = auto_select_new;
        let set: HashSet<String> = selected
            .iter()
            .map(|s| normalize_rel_key(Path::new(s.as_ref())))
            .collect();
        for node in &mut self.from_nodes {
            if node.is_dir {
                continue;
            }
            let key = normalize_rel_key(Path::new(node.path.as_ref()));
            node.checked = set.contains(&key)
                || (auto_select_new && node.status == CopyFilesNodeStatus::NewInFrom);
        }
        self.refresh_folder_checked_state();
    }

    pub(crate) fn apply_auto_select_new_files(&mut self) {
        if !self.auto_select_new {
            return;
        }
        for node in &mut self.from_nodes {
            if !node.is_dir && node.status == CopyFilesNodeStatus::NewInFrom {
                node.checked = true;
            }
        }
        self.refresh_folder_checked_state();
    }

    fn refresh_folder_checked_state(&mut self) {
        for idx in (0..self.from_nodes.len()).rev() {
            if !self.from_nodes[idx].is_dir {
                continue;
            }
            let depth = self.from_nodes[idx].depth;
            let any_descendant_checked = self
                .from_nodes
                .iter()
                .skip(idx + 1)
                .take_while(|child| child.depth > depth)
                .any(|child| child.checked);
            self.from_nodes[idx].checked = any_descendant_checked;
        }
    }
}

pub(crate) fn join_root_and_relative(root: &SharedString, rel: &SharedString) -> SharedString {
    let root_str = root.as_ref();
    let rel_str = rel.as_ref();
    if root_str.is_empty() {
        return SharedString::from(rel_str.replace('\\', "/"));
    }
    if rel_str.is_empty() {
        return SharedString::from(root_str.replace('\\', "/"));
    }
    let joined = Path::new(root_str).join(rel_str);
    SharedString::from(joined.to_string_lossy().replace('\\', "/"))
}

pub(crate) fn folder_display_name(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| path.to_string_lossy().replace('\\', "/"))
}

fn compute_widget_tree_counts(nodes: &[CopyFilesNode]) -> ((usize, usize, usize), bool) {
    let mut modified = 0usize;
    let mut new = 0usize;
    let mut older = 0usize;
    let mut has_any = false;
    for node in nodes {
        if node.is_dir || !node.checked {
            continue;
        }
        has_any = true;
        match node.status {
            CopyFilesNodeStatus::Modified => modified += 1,
            CopyFilesNodeStatus::NewInFrom => new += 1,
            CopyFilesNodeStatus::Older => older += 1,
            CopyFilesNodeStatus::Unchanged => {}
        }
    }
    ((modified, new, older), has_any)
}

fn build_widget_filtered_entries(
    nodes: &[CopyFilesNode],
    status_filter: Option<CopyFilesNodeStatus>,
) -> Vec<CanvasCopyFilesPreviewEntry> {
    let visible: Vec<(usize, &CopyFilesNode)> = match status_filter {
        Some(status) => {
            let status_indices = CopyFilesModalState::status_filter_visible_indices(nodes, status);
            CopyFilesModalState::flatten_visible_filtered(nodes, |idx, node| {
                status_indices.contains(&idx) && node.checked
            })
        }
        None => CopyFilesModalState::flatten_visible_filtered(nodes, |_idx, node| node.checked),
    };
    visible
        .into_iter()
        .map(|(_idx, node)| CanvasCopyFilesPreviewEntry {
            path: node.path.clone(),
            name: node.name.clone(),
            depth: node.depth,
            is_dir: node.is_dir,
            expanded: node.expanded,
            status: status_to_canvas(node.status),
        })
        .collect()
}

pub(crate) fn open_folder_in_os(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|err| err.to_string())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|err| err.to_string())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|err| err.to_string())
    }
}

impl Editor {
    pub(crate) fn copy_files_object(&self, id: ObjectId) -> Option<CopyFiles> {
        match self.session.document().object_payload(id)? {
            Payload::CopyFiles(cf) => Some(cf),
            _ => None,
        }
    }

    pub(crate) fn next_copy_files_label(&self) -> String {
        let count = self
            .session
            .document()
            .iter_objects()
            .filter(|(id, _)| {
                matches!(
                    self.session.document().object_payload(*id),
                    Some(Payload::CopyFiles(_))
                )
            })
            .count();
        format!("{} {}", COPY_FILES_DEFAULT_LABEL, count + 1)
    }

    pub(crate) fn open_copy_files_modal(
        &mut self,
        widget_id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        self.cancel_copy_files_modal_copy();
        self.snapshot_copy_files_modal_to_widget(false);

        let viewport_size = window.viewport_size();
        let mut state = CopyFilesModalState::new(Some(widget_id), viewport_size);
        if let Some(session_size) = self.copy_files.modal_session_size {
            state.geometry = ModalGeometry::centered(
                viewport_size,
                session_size,
                size(
                    px(COPY_FILES_MODAL_MIN_WIDTH),
                    px(COPY_FILES_MODAL_MIN_HEIGHT),
                ),
            );
        }
        if let Some(cf) = self.copy_files_object(widget_id) {
            state.from_path = SharedString::from(cf.from_path.as_ref());
            state.to_path = SharedString::from(cf.to_path.as_ref());
            state.mode = cf.mode;
            state.from_name_column_width = px(cf.from_name_column_width);
            state.auto_select_new = cf.auto_select_new;
            state.background_scan_enabled = cf.background_scan_enabled;
            state.background_scan_interval_secs = cf.background_scan_interval_secs;
            state.background_scan_interval_draft =
                SharedString::from(cf.background_scan_interval_secs.to_string());
            if let Some(pos) = cf.modal_position {
                state.geometry.position = point(px(pos.x), px(pos.y));
                state.geometry.clamp_to_viewport(viewport_size);
            }
        }
        self.copy_files.modal = Some(state);
        self.refresh_copy_files_modal_scan(window, cx);
        if self.any_copy_files_background_scan_enabled() {
            self.ensure_copy_files_background_scan_poller(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn start_copy_files_widget_copy(
        &mut self,
        widget_id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_copy_files_modal(widget_id, window, cx);
        if let Some(state) = self.copy_files.modal.as_mut() {
            state.headless = true;
            state.auto_start_pending = true;
        }
    }

    pub(crate) fn close_copy_files_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_copy_files_modal_copy();
        self.snapshot_copy_files_modal_to_widget(true);
        self.copy_files.modal = None;
        if self.any_copy_files_background_scan_enabled() {
            self.ensure_copy_files_background_scan_poller(window, cx);
        }
        cx.notify();
    }

    /// Persist modal configuration onto the backing `Payload::CopyFiles`.
    /// When `record_undo` is true, records a coalescing-free `SetCopyFiles` undo
    /// step if user config changed; otherwise updates payload in place (e.g.
    /// summary/scan timestamp updates) and refreshes the card scan cache.
    pub(crate) fn snapshot_copy_files_modal_to_widget(&mut self, record_undo: bool) {
        if let Some(state) = self.copy_files.modal.as_ref() {
            self.copy_files.modal_session_size = Some(state.geometry.size);
        }
        let Some(state) = self.copy_files.modal.as_ref() else {
            return;
        };
        let Some(widget_id) = state.widget_id else {
            return;
        };
        let Some(mut cf) = self.copy_files_object(widget_id) else {
            return;
        };

        let selected_paths: Vec<Arc<str>> = state
            .from_nodes
            .iter()
            .filter(|node| !node.is_dir && node.checked)
            .map(|node| Arc::from(node.path.as_ref()))
            .collect();
        let from_folder_expansion_overrides: Vec<Arc<str>> = state
            .from_nodes
            .iter()
            .filter(|node| node.is_dir && node.expanded)
            .map(|node| Arc::from(node.path.as_ref()))
            .collect();
        let to_folder_expansion_overrides: Vec<Arc<str>> = state
            .to_nodes
            .iter()
            .filter(|node| node.is_dir && node.expanded)
            .map(|node| Arc::from(node.path.as_ref()))
            .collect();
        let from_summary_status = dominant_from_summary_status(&state.from_nodes);
        let scanned_at = Some(scan_timestamp_secs());

        let old_config = (
            cf.from_path.clone(),
            cf.to_path.clone(),
            cf.mode,
            cf.from_name_column_width,
            cf.modal_position,
            cf.selected_paths.clone(),
            cf.auto_select_new,
            cf.background_scan_enabled,
            cf.background_scan_interval_secs,
            cf.from_folder_expansion_overrides.clone(),
            cf.to_folder_expansion_overrides.clone(),
        );

        cf.from_path = Arc::from(state.from_path.as_ref());
        cf.to_path = Arc::from(state.to_path.as_ref());
        cf.mode = state.mode;
        cf.from_name_column_width = state.from_name_column_width.as_f32();
        cf.modal_position = Some(Vec2::new(
            state.geometry.position.x.as_f32(),
            state.geometry.position.y.as_f32(),
        ));
        cf.auto_select_new = state.auto_select_new;
        cf.background_scan_enabled = state.background_scan_enabled;
        cf.background_scan_interval_secs = state.background_scan_interval_secs;
        cf.selected_paths = selected_paths;
        cf.from_folder_expansion_overrides = from_folder_expansion_overrides;
        cf.to_folder_expansion_overrides = to_folder_expansion_overrides;
        cf.from_summary_status = from_summary_status;
        cf.last_scan_at = scanned_at;
        cf.ensure_layout();

        self.sync_copy_files_widget_cache_from_modal();
        let count = self.copy_files_widget_visible_preview_count(widget_id);
        let has_filter_row = self.copy_files_widget_has_preview_entries(widget_id);
        cf.clamp_scroll_y(count, has_filter_row);

        let new_config = (
            cf.from_path.clone(),
            cf.to_path.clone(),
            cf.mode,
            cf.from_name_column_width,
            cf.modal_position,
            cf.selected_paths.clone(),
            cf.auto_select_new,
            cf.background_scan_enabled,
            cf.background_scan_interval_secs,
            cf.from_folder_expansion_overrides.clone(),
            cf.to_folder_expansion_overrides.clone(),
        );

        if record_undo && old_config != new_config {
            let _ = self.session.exec(SetCopyFiles {
                id: widget_id,
                copy_files: cf,
                coalesce: false,
            });
        } else {
            self.session.sync_copy_files_runtime_state(
                widget_id,
                duckx_core::CopyFilesRuntimePatch {
                    from_summary_status: cf.from_summary_status,
                    last_scan_at: cf.last_scan_at,
                    scroll_y: cf.scroll_y,
                    from_name_column_width: cf.from_name_column_width,
                    modal_position: cf.modal_position,
                    selected_paths: cf.selected_paths,
                    from_folder_expansion_overrides: cf.from_folder_expansion_overrides,
                    to_folder_expansion_overrides: cf.to_folder_expansion_overrides,
                },
            );
        }
    }

    pub(crate) fn sync_copy_files_widget_cache_from_modal(&mut self) {
        let Some(state) = self.copy_files.modal.as_ref() else {
            return;
        };
        let Some(widget_id) = state.widget_id else {
            return;
        };
        self.copy_files.widget_scans.insert(
            widget_id,
            CopyFilesWidgetScanState {
                scan_token: state.scan_token,
                scanning: state.scanning,
                from_nodes: state.from_nodes.clone(),
                tree_dirty: true,
                cached_filter: None,
                cached_filtered_entries: Arc::new(Vec::new()),
                cached_status_counts: (0, 0, 0),
                cached_has_any_selected: false,
            },
        );
    }

    fn copy_files_widget_status_filter(&self, widget_id: ObjectId) -> Option<CopyFilesNodeStatus> {
        self.copy_files_object(widget_id)
            .and_then(|cf| cf.status_filter)
    }

    pub(crate) fn ensure_copy_files_widget_tree_cache(
        &mut self,
        widget_id: ObjectId,
        status_filter: Option<CopyFilesNodeStatus>,
    ) -> Option<&CopyFilesWidgetScanState> {
        {
            let cache = self.copy_files.widget_scans.get_mut(&widget_id)?;
            if cache.tree_dirty {
                let (counts, has_any) = compute_widget_tree_counts(&cache.from_nodes);
                let entries = build_widget_filtered_entries(&cache.from_nodes, status_filter);
                cache.cached_status_counts = counts;
                cache.cached_has_any_selected = has_any;
                cache.cached_filtered_entries = Arc::new(entries);
                cache.cached_filter = status_filter;
                cache.tree_dirty = false;
            } else if cache.cached_filter != status_filter {
                let entries = build_widget_filtered_entries(&cache.from_nodes, status_filter);
                cache.cached_filtered_entries = Arc::new(entries);
                cache.cached_filter = status_filter;
            }
        }
        self.copy_files.widget_scans.get(&widget_id)
    }

    pub(crate) fn copy_files_widget_visible_preview_count(&mut self, widget_id: ObjectId) -> usize {
        let status_filter = self.copy_files_widget_status_filter(widget_id);
        self.ensure_copy_files_widget_tree_cache(widget_id, status_filter)
            .map_or(0, |cache| cache.cached_filtered_entries.len())
    }

    pub(crate) fn copy_files_widget_has_preview_entries(&mut self, widget_id: ObjectId) -> bool {
        let status_filter = self.copy_files_widget_status_filter(widget_id);
        self.ensure_copy_files_widget_tree_cache(widget_id, status_filter)
            .is_some_and(|cache| cache.cached_has_any_selected)
    }

    fn copy_files_widget_visible_preview_count_with(
        &mut self,
        widget_id: ObjectId,
        filter: Option<CopyFilesNodeStatus>,
    ) -> usize {
        self.ensure_copy_files_widget_tree_cache(widget_id, filter)
            .map_or(0, |cache| cache.cached_filtered_entries.len())
    }

    pub(crate) fn copy_files_widget_toggle_status_filter(
        &mut self,
        widget_id: ObjectId,
        status: CopyFilesNodeStatus,
    ) {
        let Some(cf) = self.copy_files_object(widget_id) else {
            return;
        };
        let new_filter = if cf.status_filter == Some(status) {
            None
        } else {
            Some(status)
        };
        let count = self.copy_files_widget_visible_preview_count_with(widget_id, new_filter);
        let has_filter_row = self.copy_files_widget_has_preview_entries(widget_id);
        self.session
            .set_copy_files_status_filter(widget_id, new_filter, count, has_filter_row);
    }

    pub(crate) fn copy_files_widget_toggle_expand(
        &mut self,
        widget_id: ObjectId,
        path: SharedString,
    ) {
        let key = normalize_rel_key(Path::new(path.as_ref()));
        let mut now_expanded = None;
        if let Some(cache) = self.copy_files.widget_scans.get_mut(&widget_id) {
            for node in &mut cache.from_nodes {
                if node.is_dir && normalize_rel_key(Path::new(node.path.as_ref())) == key {
                    node.expanded = !node.expanded;
                    now_expanded = Some(node.expanded);
                    break;
                }
            }
            cache.tree_dirty = true;
        }
        let Some(now_expanded) = now_expanded else {
            return;
        };
        let count = self.copy_files_widget_visible_preview_count(widget_id);
        let has_filter_row = self.copy_files_widget_has_preview_entries(widget_id);
        if let Some(mut cf) = self.copy_files_object(widget_id) {
            if now_expanded {
                let already = cf
                    .from_folder_expansion_overrides
                    .iter()
                    .any(|p| normalize_rel_key(Path::new(p.as_ref())) == key);
                if !already {
                    cf.from_folder_expansion_overrides
                        .push(Arc::from(path.as_ref()));
                }
            } else {
                cf.from_folder_expansion_overrides
                    .retain(|p| normalize_rel_key(Path::new(p.as_ref())) != key);
            }
            cf.clamp_scroll_y(count, has_filter_row);
            self.session.set_copy_files_folder_expansion(
                widget_id,
                cf.from_folder_expansion_overrides,
                count,
                has_filter_row,
            );
        }
    }

    fn hydrate_widget_scan_nodes(
        from_nodes: &mut Vec<CopyFilesNode>,
        to_nodes: &mut Vec<CopyFilesNode>,
        selected: &[Arc<str>],
        from_expansion: &[Arc<str>],
        to_expansion: &[Arc<str>],
        auto_select_new: bool,
    ) {
        let mut temp = CopyFilesModalState::new(None, size(px(100.0), px(100.0)));
        temp.from_nodes = std::mem::take(from_nodes);
        temp.to_nodes = std::mem::take(to_nodes);
        temp.apply_folder_expansion_overrides(from_expansion, to_expansion);
        temp.apply_selection_policy(selected, auto_select_new);
        *from_nodes = temp.from_nodes;
        *to_nodes = temp.to_nodes;
    }

    fn apply_copy_files_widget_scan_result(
        &mut self,
        widget_id: ObjectId,
        token: u64,
        result: CopyFilesScanJobResult,
    ) {
        let (selected, from_expansion, to_expansion, auto_select_new) = self
            .copy_files_object(widget_id)
            .map(|cf| {
                (
                    cf.selected_paths,
                    cf.from_folder_expansion_overrides,
                    cf.to_folder_expansion_overrides,
                    cf.auto_select_new,
                )
            })
            .unwrap_or_default();

        let mut from_nodes = result.from_nodes;
        let mut to_nodes = result.to_nodes;
        Self::hydrate_widget_scan_nodes(
            &mut from_nodes,
            &mut to_nodes,
            &selected,
            &from_expansion,
            &to_expansion,
            auto_select_new,
        );

        let from_summary_status = if result.from_error.is_some() {
            None
        } else {
            dominant_from_summary_status(&from_nodes)
        };
        self.copy_files.widget_scans.insert(
            widget_id,
            CopyFilesWidgetScanState {
                scan_token: token,
                scanning: false,
                from_nodes,
                tree_dirty: true,
                cached_filter: None,
                cached_filtered_entries: Arc::new(Vec::new()),
                cached_status_counts: (0, 0, 0),
                cached_has_any_selected: false,
            },
        );
        self.apply_copy_files_scan_summary(Some(widget_id), from_summary_status);

        let active_filter = self.copy_files_widget_status_filter(widget_id);
        let visible_count =
            self.copy_files_widget_visible_preview_count_with(widget_id, active_filter);
        let has_filter_row = self.copy_files_widget_has_preview_entries(widget_id);
        self.session
            .clamp_copy_files_scroll_y(widget_id, visible_count, has_filter_row);
    }

    pub(crate) fn refresh_copy_files_widget_scan(
        &mut self,
        widget_id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (from_path_key, to_path_key) = {
            let Some(cf) = self.copy_files_object(widget_id) else {
                return;
            };
            if cf.from_path.is_empty() {
                return;
            }
            (
                SharedString::from(cf.from_path.as_ref()),
                SharedString::from(cf.to_path.as_ref()),
            )
        };

        let cache = self.copy_files.widget_scans.entry(widget_id).or_default();
        if cache.scanning {
            return;
        }
        cache.scanning = true;
        cache.scan_token = cache.scan_token.saturating_add(1);
        let token = cache.scan_token;

        let rx = spawn_copy_files_scan_thread(from_path_key, to_path_key, token);

        cx.spawn_in(window, async move |weak, async_cx| {
            loop {
                match rx.try_recv() {
                    Ok(result) => {
                        let _ = weak.update_in(async_cx, |this, _window, cx| {
                            let Some(cache) = this.copy_files.widget_scans.get(&widget_id) else {
                                return;
                            };
                            if cache.scan_token != result.token {
                                return;
                            }
                            this.apply_copy_files_widget_scan_result(widget_id, token, result);
                            cx.notify();
                        });
                        break;
                    }
                    Err(TryRecvError::Disconnected) => {
                        let _ = weak.update_in(async_cx, |this, _window, cx| {
                            if let Some(cache) = this.copy_files.widget_scans.get_mut(&widget_id)
                                && cache.scan_token == token
                            {
                                cache.scanning = false;
                            }
                            cx.notify();
                        });
                        break;
                    }
                    Err(TryRecvError::Empty) => {
                        async_cx
                            .background_executor()
                            .timer(Duration::from_millis(16))
                            .await;
                    }
                }
            }
        })
        .detach();

        cx.notify();
    }

    pub(crate) fn refresh_all_copy_files_widget_scans(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let widget_ids: Vec<ObjectId> = self
            .session
            .document()
            .iter_objects()
            .filter_map(|(id, _)| {
                let Payload::CopyFiles(cf) = self.session.document().object_payload(id)? else {
                    return None;
                };
                (!cf.from_path.is_empty()).then_some(id)
            })
            .collect();
        for widget_id in widget_ids {
            self.refresh_copy_files_widget_scan(widget_id, window, cx);
        }
    }

    fn apply_copy_files_scan_summary(
        &mut self,
        widget_id: Option<ObjectId>,
        from_summary_status: Option<CopyFilesSummaryStatus>,
    ) {
        let Some(widget_id) = widget_id else {
            return;
        };
        self.session.set_copy_files_scan_summary(
            widget_id,
            from_summary_status,
            Some(scan_timestamp_secs()),
        );
    }

    pub(crate) fn begin_copy_files_from_name_column_drag(&mut self, cursor_x: Pixels) {
        if let Some(state) = &mut self.copy_files.modal {
            state.from_name_column_drag = Some(CopyFilesFromNameColumnDrag {
                start_cursor_x: cursor_x,
                start_width: state.from_name_column_width,
            });
        }
    }

    pub(crate) fn update_copy_files_from_name_column_drag(&mut self, cursor_x: Pixels) {
        let Some(state) = &mut self.copy_files.modal else {
            return;
        };
        let Some(drag) = state.from_name_column_drag else {
            return;
        };
        let dx = cursor_x - drag.start_cursor_x;
        let tree_width = px(state.geometry.size.width.as_f32() / 2.0 - 24.0);
        let max_width = tree_width - px(COPY_FILES_FROM_RIGHT_COLS_MIN);
        state.from_name_column_width = (drag.start_width + dx).clamp(
            px(COPY_FILES_FROM_NAME_COL_MIN),
            max_width.max(px(COPY_FILES_FROM_NAME_COL_MIN)),
        );
    }

    pub(crate) fn end_copy_files_from_name_column_drag(&mut self) {
        if let Some(state) = &mut self.copy_files.modal {
            state.from_name_column_drag = None;
        }
    }

    pub(crate) fn copy_files_modal_swap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.copy_files.modal.as_mut() else {
            return;
        };
        state.swap_paths();
        self.refresh_copy_files_modal_scan(window, cx);
    }

    pub(crate) fn copy_files_modal_set_from_path(&mut self, path: SharedString) {
        if let Some(state) = self.copy_files.modal.as_mut() {
            state.from_path = path;
        }
    }

    pub(crate) fn copy_files_modal_set_to_path(&mut self, path: SharedString) {
        if let Some(state) = self.copy_files.modal.as_mut() {
            state.to_path = path;
        }
    }

    pub(crate) fn pick_copy_files_modal_directory(
        &mut self,
        side: CopyFilesSide,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.copy_files.modal.as_ref() else {
            return;
        };
        let expected_widget_id = state.widget_id;
        let prompt = match side {
            CopyFilesSide::From => "Select source folder",
            CopyFilesSide::To => "Select destination folder",
        };
        cx.spawn_in(window, async move |this, cx| {
            let rx = cx.update(|_window, cx| {
                cx.prompt_for_paths(PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: Some(prompt.into()),
                })
            });
            let Ok(rx) = rx else {
                return;
            };
            let path = match picker_outcome(rx.await).map_picked(|paths| paths.into_iter().next()) {
                PickerOutcome::Picked(path) => path,
                PickerOutcome::Cancelled => return,
                PickerOutcome::Failed(message) => {
                    let _ = this.update(cx, |this, cx| this.report_picker_error(message, cx));
                    return;
                }
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let modal_still_same_widget =
                    this.copy_files.modal.as_ref().and_then(|s| s.widget_id) == expected_widget_id;
                if !modal_still_same_widget {
                    return;
                }
                let path_string = SharedString::from(path.to_string_lossy().replace('\\', "/"));
                match side {
                    CopyFilesSide::From => this.copy_files_modal_set_from_path(path_string),
                    CopyFilesSide::To => this.copy_files_modal_set_to_path(path_string),
                }
                this.snapshot_copy_files_modal_to_widget(true);
                this.refresh_copy_files_modal_scan(window, cx);
            });
        })
        .detach();
    }

    pub(crate) fn open_copy_files_modal_path(
        &mut self,
        side: CopyFilesSide,
        cx: &mut Context<Self>,
    ) {
        let path = self
            .copy_files
            .modal
            .as_ref()
            .map(|state| match side {
                CopyFilesSide::From => state.from_path.clone(),
                CopyFilesSide::To => state.to_path.clone(),
            })
            .unwrap_or_default();
        if path.is_empty() {
            self.show_toast(SnackbarKind::Info, "Select a folder first", cx);
            return;
        }
        let pathbuf = PathBuf::from(path.as_ref());
        if !pathbuf.exists() {
            self.show_toast(
                SnackbarKind::Error,
                format!("Folder does not exist: {path}"),
                cx,
            );
            return;
        }
        if let Err(err) = open_folder_in_os(&pathbuf) {
            self.show_toast(
                SnackbarKind::Error,
                format!("Could not open folder: {err}"),
                cx,
            );
        }
    }

    pub(crate) fn refresh_copy_files_modal_scan(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.copy_files.modal.as_mut() else {
            return;
        };
        if state.copying {
            return;
        }
        state.scan_token = state.scan_token.saturating_add(1);
        let token = state.scan_token;
        let from_path_key = state.from_path.clone();
        let to_path_key = state.to_path.clone();
        state.scanning = true;
        state.scan_error = None;
        state.to_scan_error = None;
        state.from_nodes.clear();
        state.to_nodes.clear();
        state.from_truncated = false;
        state.to_truncated = false;
        state.row_context_menu = None;
        state.path_context_menu = None;
        self.copy_files
            .from_scroll_handle
            .set_offset(gpui::point(px(0.0), px(0.0)));
        self.copy_files
            .to_scroll_handle
            .set_offset(gpui::point(px(0.0), px(0.0)));

        let rx = spawn_copy_files_scan_thread(from_path_key, to_path_key, token);

        cx.spawn_in(window, async move |weak, async_cx| {
            loop {
                match rx.try_recv() {
                    Ok(result) => {
                        let _ = weak.update_in(async_cx, |this, window, cx| {
                            let widget_id =
                                this.copy_files.modal.as_ref().and_then(|s| s.widget_id);
                            let (
                                selected,
                                from_expansion_overrides,
                                to_expansion_overrides,
                                auto_select_new,
                            ) = widget_id
                                .and_then(|id| this.copy_files_object(id))
                                .map(|cf| {
                                    (
                                        cf.selected_paths,
                                        cf.from_folder_expansion_overrides,
                                        cf.to_folder_expansion_overrides,
                                        cf.auto_select_new,
                                    )
                                })
                                .unwrap_or_default();
                            let auto_select_new = this
                                .copy_files
                                .modal
                                .as_ref()
                                .map(|s| s.auto_select_new)
                                .unwrap_or(auto_select_new);

                            let scan_summary = {
                                let Some(state) = this.copy_files.modal.as_mut() else {
                                    return;
                                };
                                if state.scan_token != result.token
                                    || state.widget_id != widget_id
                                    || state.from_path != result.from_path
                                    || state.to_path != result.to_path
                                {
                                    return;
                                }
                                state.from_nodes = result.from_nodes;
                                state.to_nodes = result.to_nodes;
                                state.from_truncated = result.from_truncated;
                                state.to_truncated = result.to_truncated;
                                state.scan_error = result.from_error;
                                state.to_scan_error = result.to_error;
                                state.scanning = false;
                                state.last_checked_index = None;
                                state.apply_folder_expansion_overrides(
                                    &from_expansion_overrides,
                                    &to_expansion_overrides,
                                );
                                state.apply_selection_policy(&selected, auto_select_new);
                                (
                                    state.widget_id,
                                    dominant_from_summary_status(&state.from_nodes),
                                )
                            };
                            this.apply_copy_files_scan_summary(scan_summary.0, scan_summary.1);
                            this.sync_copy_files_widget_cache_from_modal();
                            cx.notify();

                            let (should_auto_copy, should_auto_close) = this
                                .copy_files
                                .modal
                                .as_ref()
                                .map(|state| {
                                    if !state.headless {
                                        (false, false)
                                    } else if state.auto_start_pending {
                                        (true, false)
                                    } else {
                                        (false, !state.copying)
                                    }
                                })
                                .unwrap_or((false, false));

                            if should_auto_copy {
                                if let Some(state) = this.copy_files.modal.as_mut() {
                                    state.auto_start_pending = false;
                                }
                                this.start_copy_files_modal_copy(window, cx);
                                let still_copying = this
                                    .copy_files
                                    .modal
                                    .as_ref()
                                    .is_some_and(|state| state.copying);
                                if !still_copying {
                                    if let Some(state) = this.copy_files.modal.as_ref() {
                                        let message = state
                                            .copy_error
                                            .clone()
                                            .or_else(|| state.copy_summary.clone());
                                        let is_error = state.copy_error.is_some();
                                        if let Some(message) = message {
                                            let kind = if is_error {
                                                SnackbarKind::Error
                                            } else {
                                                SnackbarKind::Info
                                            };
                                            this.show_toast(kind, message.to_string(), cx);
                                        }
                                    }
                                    this.close_copy_files_modal(window, cx);
                                }
                            } else if should_auto_close {
                                this.close_copy_files_modal(window, cx);
                            }
                        });
                        break;
                    }
                    Err(TryRecvError::Disconnected) => break,
                    Err(TryRecvError::Empty) => {
                        async_cx
                            .background_executor()
                            .timer(Duration::from_millis(16))
                            .await;
                    }
                }
            }
        })
        .detach();

        cx.notify();
    }

    pub(crate) fn any_copy_files_background_scan_enabled(&self) -> bool {
        self.session.document().iter_objects().any(|(id, _)| {
            matches!(
                self.session.document().object_payload(id),
                Some(Payload::CopyFiles(cf)) if cf.background_scan_enabled
            )
        })
    }

    fn copy_files_background_scan_runtime_mut(
        &mut self,
        widget_id: ObjectId,
    ) -> &mut CopyFilesBackgroundScanRuntime {
        self.copy_files
            .background_scan
            .entry(widget_id)
            .or_default()
    }

    pub(crate) fn copy_files_modal_set_background_scan_interval_secs(&mut self, secs: u32) {
        let secs = CopyFiles::clamp_bg_scan_interval(secs);
        if let Some(state) = &mut self.copy_files.modal {
            state.background_scan_interval_secs = secs;
            state.background_scan_interval_draft = SharedString::from(secs.to_string());
        }
    }

    pub(crate) fn copy_files_modal_toggle_background_scan(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.copy_files.modal.as_mut() else {
            return;
        };
        state.background_scan_enabled = !state.background_scan_enabled;
        let widget_id = state.widget_id;
        let enabled = state.background_scan_enabled;
        let interval_secs = state.background_scan_interval_secs;
        let Some(widget_id) = widget_id else {
            cx.notify();
            return;
        };
        if let Some(mut cf) = self.copy_files_object(widget_id) {
            cf.background_scan_enabled = enabled;
            cf.background_scan_interval_secs = interval_secs;
            let _ = self.session.exec(SetCopyFiles {
                id: widget_id,
                copy_files: cf,
                coalesce: false,
            });
        }
        let runtime = self.copy_files_background_scan_runtime_mut(widget_id);
        if enabled {
            runtime.next_scan_at_secs = Some(scan_timestamp_secs());
            self.ensure_copy_files_background_scan_poller(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn ensure_copy_files_background_scan_poller(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.copy_files.background_scan_poller_armed {
            return;
        }
        if !self.any_copy_files_background_scan_enabled() {
            return;
        }
        self.copy_files.background_scan_poller_armed = true;

        cx.spawn_in(window, async move |weak, async_cx| {
            loop {
                async_cx
                    .background_executor()
                    .timer(Duration::from_millis(COPY_FILES_BACKGROUND_SCAN_POLL_MS))
                    .await;

                let keep_polling = weak
                    .update_in(async_cx, |this, window, cx| {
                        if !this.any_copy_files_background_scan_enabled() {
                            this.copy_files.background_scan_poller_armed = false;
                            return false;
                        }

                        let now = scan_timestamp_secs();
                        let candidate_widget_ids: Vec<ObjectId> = this
                            .session
                            .document()
                            .iter_objects()
                            .filter_map(|(id, _)| {
                                let Payload::CopyFiles(cf) =
                                    this.session.document().object_payload(id)?
                                else {
                                    return None;
                                };
                                if !cf.background_scan_enabled
                                    || cf.from_path.is_empty()
                                    || cf.to_path.is_empty()
                                {
                                    return None;
                                }
                                if this
                                    .copy_files
                                    .modal
                                    .as_ref()
                                    .is_some_and(|modal| modal.widget_id == Some(id))
                                {
                                    return None;
                                }
                                Some(id)
                            })
                            .collect();

                        let mut due_widget_ids: Vec<ObjectId> = Vec::new();
                        for widget_id in candidate_widget_ids {
                            let runtime = this.copy_files_background_scan_runtime_mut(widget_id);
                            if runtime.scan_in_flight {
                                continue;
                            }
                            let next_at = runtime.next_scan_at_secs.unwrap_or(now);
                            if now >= next_at {
                                due_widget_ids.push(widget_id);
                            }
                        }

                        for widget_id in due_widget_ids {
                            this.start_copy_files_widget_background_scan(widget_id, window, cx);
                        }
                        true
                    })
                    .unwrap_or(false);

                if !keep_polling {
                    break;
                }
            }
        })
        .detach();
    }

    fn start_copy_files_widget_background_scan(
        &mut self,
        widget_id: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (from_path_key, to_path_key, interval_secs) = {
            let Some(cf) = self.copy_files_object(widget_id) else {
                return;
            };
            if !cf.background_scan_enabled || cf.from_path.is_empty() || cf.to_path.is_empty() {
                return;
            }
            (
                SharedString::from(cf.from_path.as_ref()),
                SharedString::from(cf.to_path.as_ref()),
                cf.background_scan_interval_secs,
            )
        };

        let runtime = self.copy_files_background_scan_runtime_mut(widget_id);
        if runtime.scan_in_flight {
            return;
        }
        runtime.scan_in_flight = true;
        runtime.scan_token = runtime.scan_token.saturating_add(1);
        let token = runtime.scan_token;
        let (scan_task_id, _) =
            self.tasks
                .start(TaskKind::CopyFiles, "Scanning folders", None, None, false);
        self.request_task_pump(cx);

        let rx = spawn_copy_files_scan_thread(from_path_key, to_path_key, token);

        cx.spawn_in(window, async move |weak, async_cx| {
            loop {
                match rx.try_recv() {
                    Ok(result) => {
                        let _ = weak.update_in(async_cx, |this, _window, cx| {
                            this.tasks.complete(scan_task_id, None);
                            this.finish_copy_files_widget_background_scan(
                                widget_id,
                                token,
                                interval_secs,
                                result,
                                cx,
                            );
                        });
                        break;
                    }
                    Err(TryRecvError::Disconnected) => {
                        let _ = weak.update_in(async_cx, |this, _window, cx| {
                            this.tasks.complete(scan_task_id, None);
                            if let Some(runtime) =
                                this.copy_files.background_scan.get_mut(&widget_id)
                                && runtime.scan_token == token
                            {
                                runtime.scan_in_flight = false;
                                runtime.next_scan_at_secs = Some(
                                    scan_timestamp_secs().saturating_add(interval_secs as u64),
                                );
                            }
                            cx.notify();
                        });
                        break;
                    }
                    Err(TryRecvError::Empty) => {
                        async_cx
                            .background_executor()
                            .timer(Duration::from_millis(16))
                            .await;
                    }
                }
            }
        })
        .detach();
    }

    fn finish_copy_files_widget_background_scan(
        &mut self,
        widget_id: ObjectId,
        token: u64,
        interval_secs: u32,
        result: CopyFilesScanJobResult,
        cx: &mut Context<Self>,
    ) {
        let Some(runtime) = self.copy_files.background_scan.get_mut(&widget_id) else {
            return;
        };
        if runtime.scan_token != token {
            return;
        }
        runtime.scan_in_flight = false;
        runtime.next_scan_at_secs =
            Some(scan_timestamp_secs().saturating_add(interval_secs as u64));

        let Some(cf) = self.copy_files_object(widget_id) else {
            cx.notify();
            return;
        };
        if !cf.background_scan_enabled
            || cf.from_path.as_ref() != result.from_path.as_ref()
            || cf.to_path.as_ref() != result.to_path.as_ref()
        {
            cx.notify();
            return;
        }

        self.apply_copy_files_widget_scan_result(widget_id, token, result);
        cx.notify();
    }

    pub(crate) fn copy_files_modal_set_mode(&mut self, mode: CopyFilesMode) {
        if let Some(state) = &mut self.copy_files.modal {
            state.mode = mode;
        }
    }

    pub(crate) fn copy_files_modal_select_all(&mut self) {
        if let Some(state) = &mut self.copy_files.modal {
            state.select_all();
        }
    }

    pub(crate) fn copy_files_modal_deselect_all(&mut self) {
        if let Some(state) = &mut self.copy_files.modal {
            state.deselect_all();
        }
    }

    pub(crate) fn copy_files_modal_toggle_check(&mut self, index: usize) {
        if let Some(state) = &mut self.copy_files.modal {
            state.toggle_check(index);
        }
    }

    pub(crate) fn copy_files_modal_shift_toggle_check(&mut self, index: usize) {
        if let Some(state) = &mut self.copy_files.modal {
            state.shift_toggle_range(index);
        }
    }

    pub(crate) fn copy_files_modal_toggle_expand(&mut self, index: usize) {
        if let Some(state) = &mut self.copy_files.modal {
            state.toggle_expand(index);
        }
    }

    pub(crate) fn copy_files_modal_toggle_to_expand(&mut self, index: usize) {
        if let Some(state) = &mut self.copy_files.modal {
            state.toggle_to_expand(index);
        }
    }

    pub(crate) fn copy_files_modal_toggle_status_legend(&mut self, side: CopyFilesSide) {
        if let Some(state) = &mut self.copy_files.modal {
            state.row_context_menu = None;
            state.path_context_menu = None;
            state.status_legend_side = if state.status_legend_side == Some(side) {
                None
            } else {
                Some(side)
            };
        }
    }

    pub(crate) fn copy_files_modal_close_overlays(&mut self) {
        if let Some(state) = &mut self.copy_files.modal {
            state.status_legend_side = None;
            state.row_context_menu = None;
            state.path_context_menu = None;
        }
    }

    pub(crate) fn copy_files_modal_toggle_to_match_only(&mut self) {
        if let Some(state) = &mut self.copy_files.modal {
            state.to_match_only = !state.to_match_only;
        }
    }

    pub(crate) fn copy_files_modal_toggle_from_selected_only(&mut self) {
        if let Some(state) = &mut self.copy_files.modal {
            state.from_selected_only = !state.from_selected_only;
        }
    }

    pub(crate) fn copy_files_modal_toggle_status_filter(&mut self, status: CopyFilesNodeStatus) {
        if let Some(state) = &mut self.copy_files.modal {
            state.status_filter = if state.status_filter == Some(status) {
                None
            } else {
                Some(status)
            };
        }
    }

    pub(crate) fn copy_files_modal_toggle_auto_select_new(&mut self) {
        if let Some(state) = &mut self.copy_files.modal {
            state.auto_select_new = !state.auto_select_new;
            if state.auto_select_new {
                state.apply_auto_select_new_files();
            }
            state.last_checked_index = None;
        }
    }

    pub(crate) fn open_copy_files_from_context_menu(
        &mut self,
        idx: usize,
        position: Point<Pixels>,
    ) {
        let Some(state) = self.copy_files.modal.as_mut() else {
            return;
        };
        let Some(node) = state.from_nodes.get(idx) else {
            return;
        };
        let full_path = join_root_and_relative(&state.from_path, &node.path);
        let is_svn_working_copy = is_svn_working_copy_path(Path::new(full_path.as_ref()));
        state.row_context_menu = Some(CopyFilesRowContextMenu {
            position,
            is_dir: node.is_dir,
            name: node.name.clone(),
            full_path,
            is_svn_working_copy,
            open_submenu: None,
        });
        state.path_context_menu = None;
        state.status_legend_side = None;
    }

    pub(crate) fn open_copy_files_to_context_menu(&mut self, idx: usize, position: Point<Pixels>) {
        let Some(state) = self.copy_files.modal.as_mut() else {
            return;
        };
        let Some(node) = state.to_nodes.get(idx) else {
            return;
        };
        let full_path = join_root_and_relative(&state.to_path, &node.path);
        let is_svn_working_copy = is_svn_working_copy_path(Path::new(full_path.as_ref()));
        state.row_context_menu = Some(CopyFilesRowContextMenu {
            position,
            is_dir: node.is_dir,
            name: node.name.clone(),
            full_path,
            is_svn_working_copy,
            open_submenu: None,
        });
        state.path_context_menu = None;
        state.status_legend_side = None;
    }

    pub(crate) fn open_copy_files_path_context_menu(
        &mut self,
        side: CopyFilesSide,
        position: Point<Pixels>,
    ) {
        let Some(state) = self.copy_files.modal.as_mut() else {
            return;
        };
        let root_path = match side {
            CopyFilesSide::From => state.from_path.clone(),
            CopyFilesSide::To => state.to_path.clone(),
        };
        let is_svn_working_copy =
            !root_path.is_empty() && is_svn_working_copy_path(Path::new(root_path.as_ref()));
        state.path_context_menu = Some(CopyFilesPathContextMenu {
            side,
            position,
            root_path,
            is_svn_working_copy,
            open_submenu: None,
        });
        state.row_context_menu = None;
        state.status_legend_side = None;
    }

    pub(crate) fn copy_files_context_menu_copy_name(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self
            .copy_files
            .modal
            .as_ref()
            .and_then(|s| s.row_context_menu.clone())
        else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(menu.name.to_string()));
        self.copy_files_modal_close_overlays();
        let kind_label = if menu.is_dir { "folder" } else { "file" };
        self.show_toast(
            SnackbarKind::Info,
            format!("Copied {kind_label} name: {}", menu.name),
            cx,
        );
    }

    pub(crate) fn copy_files_context_menu_copy_path(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self
            .copy_files
            .modal
            .as_ref()
            .and_then(|s| s.row_context_menu.clone())
        else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(menu.full_path.to_string()));
        self.copy_files_modal_close_overlays();
        let kind_label = if menu.is_dir { "folder" } else { "file" };
        self.show_toast(
            SnackbarKind::Info,
            format!("Copied {kind_label} path: {}", menu.full_path),
            cx,
        );
    }

    pub(crate) fn copy_files_context_menu_run_tortoise_svn(
        &mut self,
        command: TortoiseSvnCommand,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self
            .copy_files
            .modal
            .as_ref()
            .and_then(|s| s.row_context_menu.clone())
        else {
            return;
        };
        if !menu.is_svn_working_copy {
            return;
        }
        self.copy_files_modal_close_overlays();
        if let Err(err) = spawn_tortoise_svn(menu.full_path.as_ref(), command) {
            self.show_toast(SnackbarKind::Error, format!("TortoiseSVN: {err}"), cx);
        }
    }

    pub(crate) fn copy_files_path_menu_action(
        &mut self,
        action_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self
            .copy_files
            .modal
            .as_ref()
            .and_then(|s| s.path_context_menu.clone())
        else {
            return;
        };
        match action_id {
            "copy_path" => {
                if !menu.root_path.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(menu.root_path.to_string()));
                    self.show_toast(
                        SnackbarKind::Info,
                        format!("Copied folder path: {}", menu.root_path),
                        cx,
                    );
                }
            }
            "copy_name" => {
                if !menu.root_path.is_empty() {
                    let name = folder_display_name(Path::new(menu.root_path.as_ref()));
                    cx.write_to_clipboard(ClipboardItem::new_string(name.clone()));
                    self.show_toast(
                        SnackbarKind::Info,
                        format!("Copied folder name: {name}"),
                        cx,
                    );
                }
            }
            "paste_path" => {
                if let Some(clip) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    let clean = clip.trim().replace('\\', "/");
                    if !clean.is_empty() {
                        let shared = SharedString::from(clean);
                        match menu.side {
                            CopyFilesSide::From => self.copy_files_modal_set_from_path(shared),
                            CopyFilesSide::To => self.copy_files_modal_set_to_path(shared),
                        }
                        self.snapshot_copy_files_modal_to_widget(true);
                        self.refresh_copy_files_modal_scan(window, cx);
                    }
                }
            }
            "clear_path" => {
                match menu.side {
                    CopyFilesSide::From => self.copy_files_modal_set_from_path("".into()),
                    CopyFilesSide::To => self.copy_files_modal_set_to_path("".into()),
                }
                self.snapshot_copy_files_modal_to_widget(true);
                self.refresh_copy_files_modal_scan(window, cx);
            }
            other => {
                if let Some(cmd) = TortoiseSvnCommand::from_id(other)
                    && menu.is_svn_working_copy
                    && let Err(err) = spawn_tortoise_svn(menu.root_path.as_ref(), cmd)
                {
                    self.show_toast(SnackbarKind::Error, format!("TortoiseSVN: {err}"), cx);
                }
            }
        }
        self.copy_files_modal_close_overlays();
        cx.notify();
    }

    pub(crate) fn start_copy_files_modal_copy(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.snapshot_copy_files_modal_to_widget(false);
        let Some(state) = self.copy_files.modal.as_mut() else {
            return;
        };
        if state.copying || state.scanning {
            return;
        }

        let from_path_string = state.from_path.clone();
        let to_path_string = state.to_path.clone();
        if from_path_string.is_empty() {
            state.copy_error = Some(SharedString::from("Pick a source folder first."));
            cx.notify();
            return;
        }
        if to_path_string.is_empty() {
            state.copy_error = Some(SharedString::from("Pick a destination folder first."));
            cx.notify();
            return;
        }

        let from_root = PathBuf::from(from_path_string.as_ref());
        let to_root = PathBuf::from(to_path_string.as_ref());
        if !from_root.is_dir() {
            state.copy_error = Some(SharedString::from(format!(
                "Source folder does not exist: {}",
                from_root.display()
            )));
            cx.notify();
            return;
        }

        let mode = state.mode;
        let plan = build_copy_plan(&state.from_nodes, &from_root, &to_root, mode);
        let total_bytes: u64 = plan.iter().map(|e| e.size).sum();

        if plan.is_empty() {
            state.copy_summary = Some(SharedString::from(match mode {
                CopyFilesMode::All => "Nothing checked to copy.",
                CopyFilesMode::Modified => "No newer or new files to copy.",
                CopyFilesMode::NewOnly => "No new-only files to copy.",
            }));
            state.copy_error = None;
            if let Some(summary) = state.copy_summary.clone()
                && !state.headless
            {
                self.show_toast(SnackbarKind::Info, summary.to_string(), cx);
            }
            cx.notify();
            return;
        }

        let plan_indices: HashSet<usize> = plan.iter().map(|entry| entry.idx).collect();
        for (idx, node) in state.from_nodes.iter_mut().enumerate() {
            node.progress = plan_indices.contains(&idx).then_some(0.0);
        }

        let total_files = plan.len();
        state.copy_token = state.copy_token.saturating_add(1);
        let token = state.copy_token;
        state.copying = true;
        state.copy_total = total_files;
        state.copy_done = 0;
        state.copy_done_bytes = 0;
        state.copy_total_bytes = total_bytes;
        state.copy_current_label = SharedString::from("");
        state.copy_error = None;
        state.copy_summary = None;
        let cancel_flag = Arc::new(AtomicBool::new(false));
        state.copy_cancel = Some(cancel_flag.clone());
        let (copy_task_id, _) = self.tasks.start_with_icon(
            crate::tasks::TaskStart {
                kind: TaskKind::CopyFiles,
                icon: TaskKind::CopyFiles.default_icon(),
                title: format!("Copying {total_files} file(s)"),
                detail: Some(format!("0 / {total_files}")),
                progress: Some(0.0),
                cancellable: true,
            },
            cancel_flag.clone(),
        );
        self.request_task_pump(cx);

        let (tx, rx) = mpsc::channel::<CopyMsg>();
        let worker_cancel = cancel_flag;
        std::thread::spawn(move || {
            run_copy_plan(plan, &tx, &worker_cancel);
        });

        cx.spawn_in(window, async move |weak, async_cx| {
            loop {
                let mut drained = Vec::new();
                loop {
                    match rx.try_recv() {
                        Ok(msg) => drained.push(msg),
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => {
                            if drained.is_empty() {
                                let _ = weak.update_in(async_cx, |this, _window, cx| {
                                    this.tasks.complete(copy_task_id, None);
                                    cx.notify();
                                });
                                return;
                            }
                            break;
                        }
                    }
                }

                if drained.is_empty() {
                    async_cx
                        .background_executor()
                        .timer(Duration::from_millis(16))
                        .await;
                    continue;
                }

                let mut should_break = false;
                let mut should_refresh = false;
                let mut snackbar_payload: Option<(SharedString, SnackbarKind)> = None;
                let _ = weak.update_in(async_cx, |this, _window, cx| {
                    let Some(state) = this.copy_files.modal.as_mut() else {
                        for msg in drained {
                            if let CopyMsg::Finished {
                                copied,
                                errors,
                                cancelled,
                            } = msg
                            {
                                let summary = if cancelled {
                                    format!("Cancelled. Copied {copied} of {total_files} files.")
                                } else if errors.is_empty() {
                                    format!("Copied {copied} of {total_files} files.")
                                } else {
                                    format!(
                                        "Copied {copied} of {total_files} files ({} error(s)).",
                                        errors.len()
                                    )
                                };
                                if cancelled {
                                    this.tasks.mark_cancelled(copy_task_id, Some(summary));
                                } else if errors.is_empty() {
                                    this.tasks.complete(copy_task_id, Some(summary));
                                } else {
                                    this.tasks.fail(copy_task_id, summary);
                                }
                                should_break = true;
                            }
                        }
                        cx.notify();
                        return;
                    };
                    if state.copy_token != token {
                        this.tasks.dismiss(copy_task_id);
                        should_break = true;
                        return;
                    }
                    for msg in drained {
                        match msg {
                            CopyMsg::FileBegin { idx, label, .. } => {
                                if let Some(node) = state.from_nodes.get_mut(idx) {
                                    node.progress = Some(0.0);
                                }
                                state.copy_current_label = label;
                            }
                            CopyMsg::Progress {
                                idx,
                                fraction,
                                bytes_delta,
                            } => {
                                if let Some(node) = state.from_nodes.get_mut(idx) {
                                    node.progress = Some(fraction.clamp(0.0, 1.0));
                                }
                                state.copy_done_bytes =
                                    state.copy_done_bytes.saturating_add(bytes_delta);
                                let overall = if state.copy_total_bytes > 0 {
                                    state.copy_done_bytes as f32 / state.copy_total_bytes as f32
                                } else {
                                    state.copy_done as f32 / state.copy_total.max(1) as f32
                                };
                                this.tasks.update_progress(
                                    copy_task_id,
                                    Some(overall),
                                    Some(format!(
                                        "{} / {} · {}",
                                        state.copy_done, state.copy_total, state.copy_current_label
                                    )),
                                );
                            }
                            CopyMsg::FileDone { idx, .. } => {
                                if let Some(node) = state.from_nodes.get_mut(idx) {
                                    node.progress = Some(1.0);
                                }
                                state.copy_done = state.copy_done.saturating_add(1);
                                let overall = if state.copy_total_bytes > 0 {
                                    state.copy_done_bytes as f32 / state.copy_total_bytes as f32
                                } else {
                                    state.copy_done as f32 / state.copy_total.max(1) as f32
                                };
                                this.tasks.update_progress(
                                    copy_task_id,
                                    Some(overall),
                                    Some(format!("{} / {}", state.copy_done, state.copy_total)),
                                );
                            }
                            CopyMsg::FileError {
                                idx,
                                message,
                                bytes_skipped,
                            } => {
                                if let Some(node) = state.from_nodes.get_mut(idx) {
                                    node.progress = None;
                                }
                                state.copy_done = state.copy_done.saturating_add(1);
                                state.copy_done_bytes =
                                    state.copy_done_bytes.saturating_add(bytes_skipped);
                                state.copy_error = Some(SharedString::from(message));
                            }
                            CopyMsg::Finished {
                                copied,
                                errors,
                                cancelled,
                            } => {
                                state.copying = false;
                                state.copy_cancel = None;
                                state.copy_current_label = SharedString::from("");
                                let summary = if cancelled {
                                    format!(
                                        "Cancelled. Copied {copied} of {} files.",
                                        state.copy_total
                                    )
                                } else if errors.is_empty() {
                                    format!("Copied {copied} of {} files.", state.copy_total)
                                } else {
                                    format!(
                                        "Copied {copied} of {} files ({} error(s)).",
                                        state.copy_total,
                                        errors.len()
                                    )
                                };
                                state.copy_summary = Some(SharedString::from(summary.clone()));
                                if cancelled {
                                    this.tasks
                                        .mark_cancelled(copy_task_id, Some(summary.clone()));
                                } else if errors.is_empty() {
                                    this.tasks.complete(copy_task_id, Some(summary.clone()));
                                } else {
                                    this.tasks.fail(copy_task_id, summary.clone());
                                }
                                let kind = if cancelled {
                                    SnackbarKind::Warning
                                } else if errors.is_empty() {
                                    SnackbarKind::Success
                                } else {
                                    SnackbarKind::Error
                                };
                                snackbar_payload = Some((SharedString::from(summary), kind));
                                should_break = true;
                                should_refresh = true;
                            }
                        }
                    }
                    cx.notify();
                });
                if should_refresh {
                    let _ = weak.update_in(async_cx, |this, window, cx| {
                        if let Some((message, kind)) = snackbar_payload.take() {
                            this.show_toast(kind, message.to_string(), cx);
                        }
                        this.refresh_copy_files_modal_scan(window, cx);
                    });
                }
                if should_break {
                    break;
                }
            }
        })
        .detach();

        cx.notify();
    }

    pub(crate) fn cancel_copy_files_modal_copy(&mut self) {
        let Some(state) = self.copy_files.modal.as_mut() else {
            return;
        };
        if let Some(flag) = state.copy_cancel.as_ref() {
            flag.store(true, Ordering::Relaxed);
        }
    }
}

pub(crate) struct CopyPlanEntry {
    pub idx: usize,
    pub src: PathBuf,
    pub dst: PathBuf,
    pub size: u64,
    pub label: SharedString,
}

pub(crate) fn build_copy_plan(
    from_nodes: &[CopyFilesNode],
    from_root: &Path,
    to_root: &Path,
    mode: CopyFilesMode,
) -> Vec<CopyPlanEntry> {
    let mut plan = Vec::new();
    for (idx, node) in from_nodes.iter().enumerate() {
        if !node.checked || node.is_dir {
            continue;
        }
        let include = match mode {
            CopyFilesMode::All => true,
            CopyFilesMode::Modified => matches!(
                node.status,
                CopyFilesNodeStatus::Modified | CopyFilesNodeStatus::NewInFrom
            ),
            CopyFilesMode::NewOnly => matches!(node.status, CopyFilesNodeStatus::NewInFrom),
        };
        if !include {
            continue;
        }
        let rel = PathBuf::from(node.path.as_ref());
        let from_abs = from_root.join(&rel);
        let to_abs = to_root.join(&rel);
        let size = std::fs::metadata(&from_abs).map(|m| m.len()).unwrap_or(0);
        plan.push(CopyPlanEntry {
            idx,
            src: from_abs,
            dst: to_abs,
            size,
            label: node.path.clone(),
        });
    }
    plan
}

pub(crate) enum CopyMsg {
    FileBegin {
        idx: usize,
        label: SharedString,
        #[allow(dead_code)]
        size: u64,
    },
    Progress {
        idx: usize,
        fraction: f32,
        bytes_delta: u64,
    },
    FileDone {
        idx: usize,
        #[allow(dead_code)]
        bytes: u64,
    },
    FileError {
        idx: usize,
        message: String,
        bytes_skipped: u64,
    },
    Finished {
        copied: usize,
        errors: Vec<String>,
        cancelled: bool,
    },
}

pub(crate) fn run_copy_plan(
    plan: Vec<CopyPlanEntry>,
    tx: &Sender<CopyMsg>,
    worker_cancel: &AtomicBool,
) {
    let mut copied: usize = 0;
    let mut errors: Vec<String> = Vec::new();
    let mut cancelled = false;

    for entry in plan.into_iter() {
        if worker_cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        let _ = tx.send(CopyMsg::FileBegin {
            idx: entry.idx,
            label: entry.label.clone(),
            size: entry.size,
        });
        match copy_file_with_progress(
            &entry.src,
            &entry.dst,
            entry.size,
            entry.idx,
            tx,
            worker_cancel,
        ) {
            Ok(bytes) => {
                copied += 1;
                let _ = tx.send(CopyMsg::FileDone {
                    idx: entry.idx,
                    bytes,
                });
            }
            Err(err) => {
                if err.kind() == std::io::ErrorKind::Interrupted
                    && worker_cancel.load(Ordering::Relaxed)
                {
                    cancelled = true;
                    break;
                }
                errors.push(format!("{}: {err}", entry.src.display()));
                let _ = tx.send(CopyMsg::FileError {
                    idx: entry.idx,
                    message: err.to_string(),
                    bytes_skipped: entry.size,
                });
            }
        }
    }

    let _ = tx.send(CopyMsg::Finished {
        copied,
        errors,
        cancelled,
    });
}

fn copy_file_with_progress(
    src: &Path,
    dst: &Path,
    total_size: u64,
    idx: usize,
    tx: &Sender<CopyMsg>,
    cancel: &AtomicBool,
) -> std::io::Result<u64> {
    if let Some(parent) = dst.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }

    let mut input = std::fs::File::open(src)?;
    let mut output = std::fs::File::create(dst)?;

    let mut buf = vec![0u8; 64 * 1024];
    let mut copied: u64 = 0;
    let mut pending_bytes: u64 = 0;
    let mut last_emit = Instant::now();
    let progress_interval = Duration::from_millis(33);

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "cancelled",
            ));
        }
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        output.write_all(&buf[..n])?;
        copied += n as u64;
        pending_bytes += n as u64;

        let now = Instant::now();
        if now.duration_since(last_emit) >= progress_interval {
            let fraction = if total_size > 0 {
                (copied as f32 / total_size as f32).clamp(0.0, 0.999)
            } else {
                0.5
            };
            let _ = tx.send(CopyMsg::Progress {
                idx,
                fraction,
                bytes_delta: std::mem::take(&mut pending_bytes),
            });
            last_emit = now;
        }
    }

    if pending_bytes > 0 {
        let fraction = if total_size > 0 {
            (copied as f32 / total_size as f32).clamp(0.0, 0.999)
        } else {
            1.0
        };
        let _ = tx.send(CopyMsg::Progress {
            idx,
            fraction,
            bytes_delta: pending_bytes,
        });
    }

    output.flush()?;
    if let Ok(meta) = std::fs::metadata(src)
        && let Ok(mtime) = meta.modified()
    {
        let _ = output.set_modified(mtime);
    }
    Ok(copied)
}

struct CopyFilesScanJobResult {
    token: u64,
    from_path: SharedString,
    to_path: SharedString,
    from_nodes: Vec<CopyFilesNode>,
    to_nodes: Vec<CopyFilesNode>,
    from_truncated: bool,
    to_truncated: bool,
    from_error: Option<SharedString>,
    to_error: Option<SharedString>,
}

fn spawn_copy_files_scan_thread(
    from_path_key: SharedString,
    to_path_key: SharedString,
    token: u64,
) -> mpsc::Receiver<CopyFilesScanJobResult> {
    let from_path = PathBuf::from(from_path_key.as_ref());
    let to_path = PathBuf::from(to_path_key.as_ref());
    let (tx, rx) = mpsc::channel::<CopyFilesScanJobResult>();
    std::thread::spawn(move || {
        let from_scan = if from_path.as_os_str().is_empty() {
            ScanOutput {
                nodes: Vec::new(),
                truncated: false,
                error: None,
            }
        } else {
            walk(
                &from_path,
                COPY_FILES_SCAN_MAX_ENTRIES,
                COPY_FILES_SCAN_MAX_DEPTH,
            )
        };
        let to_scan = if to_path.as_os_str().is_empty() {
            ScanOutput {
                nodes: Vec::new(),
                truncated: false,
                error: None,
            }
        } else {
            walk(
                &to_path,
                COPY_FILES_SCAN_MAX_ENTRIES,
                COPY_FILES_SCAN_MAX_DEPTH,
            )
        };

        let from_error = from_scan
            .error
            .as_ref()
            .map(|message| SharedString::from(message.clone()));
        let to_error = to_scan
            .error
            .as_ref()
            .map(|message| SharedString::from(message.clone()));
        let from_truncated = from_scan.truncated;
        let to_truncated = to_scan.truncated;
        let from_nodes = if from_scan.error.is_some() {
            Vec::new()
        } else {
            diff(&from_scan, &to_scan)
        };
        let to_nodes = if to_scan.error.is_some() {
            Vec::new()
        } else {
            diff_to(&from_scan, &to_scan)
        };

        let _ = tx.send(CopyFilesScanJobResult {
            token,
            from_path: from_path_key,
            to_path: to_path_key,
            from_nodes,
            to_nodes,
            from_truncated,
            to_truncated,
            from_error,
            to_error,
        });
    });
    rx
}

fn scan_timestamp_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::AtomicU64;

    static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempTestDir(PathBuf);

    impl TempTestDir {
        fn new(tag: &str) -> Self {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir()
                .join(format!("duckx_copy_rt_{tag}_{}_{seq}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempTestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn make_node(
        path: &str,
        depth: u32,
        is_dir: bool,
        status: CopyFilesNodeStatus,
    ) -> CopyFilesNode {
        let name = path.rsplit('/').next().unwrap_or(path);
        CopyFilesNode {
            path: SharedString::from(path.to_string()),
            name: SharedString::from(name.to_string()),
            depth,
            is_dir,
            expanded: true,
            checked: false,
            modified_label: SharedString::from("2026-01-01 00:00"),
            status,
            progress: None,
        }
    }

    #[test]
    fn check_cascading_and_shift_range_and_filters() {
        let mut modal = CopyFilesModalState::new(None, size(px(1200.0), px(800.0)));
        modal.from_nodes = vec![
            make_node("src", 0, true, CopyFilesNodeStatus::Modified),
            make_node("src/a.rs", 1, false, CopyFilesNodeStatus::Modified),
            make_node("src/b.rs", 1, false, CopyFilesNodeStatus::NewInFrom),
            make_node("src/c.rs", 1, false, CopyFilesNodeStatus::Older),
            make_node("README.md", 0, false, CopyFilesNodeStatus::Unchanged),
        ];

        modal.toggle_check(1);
        assert!(modal.from_nodes[0].checked);
        assert!(modal.from_nodes[1].checked);
        assert!(!modal.from_nodes[2].checked);

        modal.shift_toggle_range(3);
        assert!(modal.from_nodes[1].checked);
        assert!(modal.from_nodes[2].checked);
        assert!(modal.from_nodes[3].checked);

        modal.toggle_check(0);
        assert!(!modal.from_nodes[0].checked);
        assert!(!modal.from_nodes[1].checked);
        assert!(!modal.from_nodes[2].checked);
        assert!(!modal.from_nodes[3].checked);

        modal.apply_selection_policy(&[], true);
        assert!(modal.from_nodes[0].checked);
        assert!(!modal.from_nodes[1].checked);
        assert!(modal.from_nodes[2].checked);

        modal.status_filter = Some(CopyFilesNodeStatus::NewInFrom);
        let vis: Vec<&str> = modal
            .visible_nodes()
            .into_iter()
            .map(|(_, n)| n.path.as_ref())
            .collect();
        assert_eq!(vis, vec!["src", "src/b.rs"]);

        modal.to_nodes = vec![
            make_node("src", 0, true, CopyFilesNodeStatus::Unchanged),
            make_node("src/b.rs", 1, false, CopyFilesNodeStatus::Unchanged),
            make_node("src/extra.rs", 1, false, CopyFilesNodeStatus::NewInFrom),
        ];
        modal.to_match_only = true;
        let vis_to: Vec<&str> = modal
            .visible_to_nodes()
            .into_iter()
            .map(|(_, n)| n.path.as_ref())
            .collect();
        assert_eq!(vis_to, vec!["src", "src/b.rs"]);
    }

    #[test]
    fn copy_plan_copies_files_preserves_mtime_and_supports_cancel() {
        let src_dir = TempTestDir::new("src");
        let dst_dir = TempTestDir::new("dst");
        fs::create_dir_all(src_dir.path().join("nested")).unwrap();
        let f1 = src_dir.path().join("nested/hello.txt");
        let f2 = src_dir.path().join("skip_older.txt");
        fs::write(&f1, b"hello world").unwrap();
        fs::write(&f2, b"old").unwrap();

        let nodes = vec![
            CopyFilesNode {
                checked: true,
                ..make_node("nested", 0, true, CopyFilesNodeStatus::NewInFrom)
            },
            CopyFilesNode {
                checked: true,
                ..make_node("nested/hello.txt", 1, false, CopyFilesNodeStatus::NewInFrom)
            },
            CopyFilesNode {
                checked: true,
                ..make_node("skip_older.txt", 0, false, CopyFilesNodeStatus::Older)
            },
        ];

        let plan = build_copy_plan(
            &nodes,
            src_dir.path(),
            dst_dir.path(),
            CopyFilesMode::Modified,
        );
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].label.as_ref(), "nested/hello.txt");

        let (tx, rx) = mpsc::channel();
        let cancel = AtomicBool::new(false);
        run_copy_plan(plan, &tx, &cancel);

        let msgs: Vec<CopyMsg> = rx.try_iter().collect();
        assert!(matches!(
            msgs.last(),
            Some(CopyMsg::Finished {
                copied: 1,
                cancelled: false,
                ..
            })
        ));
        let dst_file = dst_dir.path().join("nested/hello.txt");
        assert_eq!(fs::read(&dst_file).unwrap(), b"hello world");

        let src_mtime = fs::metadata(&f1).unwrap().modified().unwrap();
        let dst_mtime = fs::metadata(&dst_file).unwrap().modified().unwrap();
        let diff_secs = src_mtime
            .duration_since(dst_mtime)
            .or_else(|e| Ok::<_, std::convert::Infallible>(e.duration()))
            .unwrap()
            .as_secs();
        assert!(diff_secs <= 2);

        // Verify cancellation before execution
        let plan2 = build_copy_plan(&nodes, src_dir.path(), dst_dir.path(), CopyFilesMode::All);
        let (tx2, rx2) = mpsc::channel();
        let cancel2 = AtomicBool::new(true);
        run_copy_plan(plan2, &tx2, &cancel2);
        let msgs2: Vec<CopyMsg> = rx2.try_iter().collect();
        assert!(matches!(
            msgs2.last(),
            Some(CopyMsg::Finished {
                copied: 0,
                cancelled: true,
                ..
            })
        ));
    }
}
