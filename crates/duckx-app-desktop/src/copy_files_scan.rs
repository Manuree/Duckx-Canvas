//! GPUI adapter over [`duckx_services::copy_files_scan`].

use gpui::SharedString;

use crate::copy_files::CopyFilesNode;

pub(crate) use duckx_services::copy_files_scan::{
    COPY_FILES_SCAN_MAX_DEPTH, COPY_FILES_SCAN_MAX_ENTRIES, CopyFilesDiffNode, ScanOutput,
    normalize_rel_key, walk,
};

fn to_ui_nodes(nodes: Vec<CopyFilesDiffNode>) -> Vec<CopyFilesNode> {
    nodes
        .into_iter()
        .map(|node| CopyFilesNode {
            path: SharedString::from(node.path),
            name: SharedString::from(node.name),
            depth: node.depth,
            is_dir: node.is_dir,
            expanded: false,
            checked: false,
            modified_label: SharedString::from(node.modified_label),
            status: node.status,
            progress: None,
        })
        .collect()
}

/// Build UI nodes from a FROM scan, comparing against TO when available.
pub(crate) fn diff(from: &ScanOutput, to: &ScanOutput) -> Vec<CopyFilesNode> {
    to_ui_nodes(duckx_services::copy_files_scan::diff(from, to))
}

/// Build UI nodes for the destination (TO) tree, comparing against FROM.
pub(crate) fn diff_to(from: &ScanOutput, to: &ScanOutput) -> Vec<CopyFilesNode> {
    to_ui_nodes(duckx_services::copy_files_scan::diff_to(from, to))
}
