//! Directory walk + FROM/TO diff for the Copy Files modal and canvas card.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use duckx_core::CopyFilesNodeStatus;
use gpui::SharedString;

use crate::copy_files::CopyFilesNode;

pub(crate) const COPY_FILES_SCAN_MAX_ENTRIES: usize = 20_000;
pub(crate) const COPY_FILES_SCAN_MAX_DEPTH: u32 = 16;

#[derive(Clone, Debug)]
pub(crate) struct ScannedNode {
    /// Path relative to the scan root.
    pub rel: PathBuf,
    pub name: String,
    pub depth: u32,
    pub is_dir: bool,
    pub modified: Option<SystemTime>,
}

#[derive(Clone, Debug)]
pub(crate) struct ScanOutput {
    pub nodes: Vec<ScannedNode>,
    pub truncated: bool,
    pub error: Option<String>,
}

struct WalkFrame {
    abs: PathBuf,
    rel: PathBuf,
    name: String,
    depth: u32,
    is_dir: bool,
    modified: Option<SystemTime>,
    is_root: bool,
}

fn should_skip_dir(name: &str) -> bool {
    matches!(
        name,
        "$Recycle.Bin" | "System Volume Information" | "$RECYCLE.BIN"
    )
}

fn entry_modified(path: &Path, metadata: &std::fs::Metadata) -> Option<SystemTime> {
    metadata.modified().ok().or_else(|| {
        if metadata.is_dir() {
            std::fs::read_dir(path)
                .ok()?
                .next()?
                .ok()?
                .metadata()
                .ok()?
                .modified()
                .ok()
        } else {
            None
        }
    })
}

/// Normalized relative-path key used for logical file matching across FROM/TO
/// and saved selection/expansion lists. Always uses `/` separators and folds
/// ASCII/Unicode case on Windows.
pub(crate) fn normalize_rel_key(rel: &Path) -> String {
    let s = rel.to_string_lossy().replace('\\', "/");
    if cfg!(windows) { s.to_lowercase() } else { s }
}

/// Pre-order DFS walk of `root`. At every directory level children are sorted
/// folders-first then alphabetically (case-insensitive), emitting each parent
/// before its descendants.
pub(crate) fn walk(root: &Path, max_entries: usize, max_depth: u32) -> ScanOutput {
    if root.as_os_str().is_empty() {
        return ScanOutput {
            nodes: Vec::new(),
            truncated: false,
            error: None,
        };
    }

    if !root.is_dir() {
        return ScanOutput {
            nodes: Vec::new(),
            truncated: false,
            error: Some(format!("Not a directory: {}", root.display())),
        };
    }

    let mut nodes = Vec::new();
    let mut truncated = false;
    let mut stack = vec![WalkFrame {
        abs: root.to_path_buf(),
        rel: PathBuf::new(),
        name: String::new(),
        depth: 0,
        is_dir: true,
        modified: None,
        is_root: true,
    }];

    while let Some(frame) = stack.pop() {
        if !frame.is_root {
            if nodes.len() >= max_entries {
                truncated = true;
                break;
            }
            nodes.push(ScannedNode {
                rel: frame.rel.clone(),
                name: frame.name.clone(),
                depth: frame.depth,
                is_dir: frame.is_dir,
                modified: frame.modified,
            });
        }

        if !frame.is_dir {
            continue;
        }

        let child_depth = if frame.is_root { 0 } else { frame.depth + 1 };
        if child_depth >= max_depth {
            continue;
        }

        let read_dir = match std::fs::read_dir(&frame.abs) {
            Ok(rd) => rd,
            Err(err) => {
                if frame.is_root {
                    return ScanOutput {
                        nodes,
                        truncated: false,
                        error: Some(format!("Cannot read {}: {err}", root.display())),
                    };
                }
                continue;
            }
        };

        let mut entries: Vec<(PathBuf, PathBuf, String, std::fs::Metadata)> = Vec::new();
        for entry in read_dir.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            if file_type.is_dir() && should_skip_dir(&name) {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            let rel = if frame.rel.as_os_str().is_empty() {
                PathBuf::from(&name)
            } else {
                frame.rel.join(&name)
            };
            entries.push((entry.path(), rel, name, metadata));
        }

        entries.sort_by(|a, b| {
            let a_dir = a.3.is_dir();
            let b_dir = b.3.is_dir();
            b_dir
                .cmp(&a_dir)
                .then_with(|| a.2.to_ascii_lowercase().cmp(&b.2.to_ascii_lowercase()))
        });

        for (abs, rel, name, metadata) in entries.into_iter().rev() {
            let is_dir = metadata.is_dir();
            let modified = entry_modified(&abs, &metadata);
            stack.push(WalkFrame {
                abs,
                rel,
                name,
                depth: child_depth,
                is_dir,
                modified,
                is_root: false,
            });
        }
    }

    ScanOutput {
        nodes,
        truncated,
        error: None,
    }
}

fn file_status(
    from: &ScannedNode,
    to_index: &HashMap<String, &ScannedNode>,
) -> CopyFilesNodeStatus {
    if from.is_dir {
        return CopyFilesNodeStatus::Unchanged;
    }
    match to_index.get(&normalize_rel_key(&from.rel)) {
        None => CopyFilesNodeStatus::NewInFrom,
        Some(to_node) => match (from.modified, to_node.modified) {
            (Some(fm), Some(tm)) if fm > tm => CopyFilesNodeStatus::Modified,
            (Some(fm), Some(tm)) if fm < tm => CopyFilesNodeStatus::Older,
            _ => CopyFilesNodeStatus::Unchanged,
        },
    }
}

fn aggregate_dir_status(nodes: &[CopyFilesNode], dir_index: usize) -> CopyFilesNodeStatus {
    let dir_depth = nodes[dir_index].depth;
    let mut saw_modified = false;
    let mut saw_new = false;
    let mut saw_older = false;
    let mut saw_any = false;

    for child in nodes.iter().skip(dir_index + 1) {
        if child.depth <= dir_depth {
            break;
        }
        if child.is_dir {
            continue;
        }
        saw_any = true;
        match child.status {
            CopyFilesNodeStatus::Modified => saw_modified = true,
            CopyFilesNodeStatus::NewInFrom => saw_new = true,
            CopyFilesNodeStatus::Older => saw_older = true,
            CopyFilesNodeStatus::Unchanged => {}
        }
    }

    if !saw_any {
        return CopyFilesNodeStatus::Unchanged;
    }
    if saw_modified {
        CopyFilesNodeStatus::Modified
    } else if saw_new {
        CopyFilesNodeStatus::NewInFrom
    } else if saw_older {
        CopyFilesNodeStatus::Older
    } else {
        CopyFilesNodeStatus::Unchanged
    }
}

/// Build UI nodes from a FROM scan, comparing against TO when available.
pub(crate) fn diff(from: &ScanOutput, to: &ScanOutput) -> Vec<CopyFilesNode> {
    if from.error.is_some() {
        return Vec::new();
    }

    let to_index: HashMap<String, &ScannedNode> = to
        .nodes
        .iter()
        .map(|node| (normalize_rel_key(&node.rel), node))
        .collect();

    let mut out: Vec<CopyFilesNode> = from
        .nodes
        .iter()
        .map(|node| {
            let status = file_status(node, &to_index);
            let rel_str = node.rel.to_string_lossy().replace('\\', "/");
            CopyFilesNode {
                path: SharedString::from(rel_str),
                name: SharedString::from(node.name.clone()),
                depth: node.depth,
                is_dir: node.is_dir,
                expanded: false,
                checked: false,
                modified_label: format_modified(node.modified),
                status,
                progress: None,
            }
        })
        .collect();

    for idx in 0..out.len() {
        if out[idx].is_dir {
            let status = aggregate_dir_status(&out, idx);
            out[idx].status = status;
        }
    }

    out
}

/// Build UI nodes for the destination (TO) tree, comparing against FROM.
pub(crate) fn diff_to(from: &ScanOutput, to: &ScanOutput) -> Vec<CopyFilesNode> {
    if to.error.is_some() {
        return Vec::new();
    }

    let from_index: HashMap<String, &ScannedNode> = from
        .nodes
        .iter()
        .map(|node| (normalize_rel_key(&node.rel), node))
        .collect();

    let mut out: Vec<CopyFilesNode> = to
        .nodes
        .iter()
        .map(|node| {
            let status = if node.is_dir {
                CopyFilesNodeStatus::Unchanged
            } else {
                match from_index.get(&normalize_rel_key(&node.rel)) {
                    Some(from_node) => match (from_node.modified, node.modified) {
                        (Some(fm), Some(tm)) if tm > fm => CopyFilesNodeStatus::Modified,
                        (Some(fm), Some(tm)) if fm > tm => CopyFilesNodeStatus::Older,
                        _ => CopyFilesNodeStatus::Unchanged,
                    },
                    None => CopyFilesNodeStatus::NewInFrom,
                }
            };
            let rel_str = node.rel.to_string_lossy().replace('\\', "/");
            CopyFilesNode {
                path: SharedString::from(rel_str),
                name: SharedString::from(node.name.clone()),
                depth: node.depth,
                is_dir: node.is_dir,
                expanded: false,
                checked: false,
                modified_label: format_modified(node.modified),
                status,
                progress: None,
            }
        })
        .collect();

    for idx in 0..out.len() {
        if out[idx].is_dir {
            let status = aggregate_dir_status(&out, idx);
            out[idx].status = status;
        }
    }

    out
}

pub(crate) fn format_modified(t: Option<SystemTime>) -> SharedString {
    let Some(t) = t else {
        return SharedString::from("");
    };
    let Ok(duration) = t.duration_since(UNIX_EPOCH) else {
        return SharedString::from("");
    };
    let total_secs = duration.as_secs();
    let days = total_secs / 86_400;
    let rem = total_secs % 86_400;
    let hours = rem / 3_600;
    let minutes = (rem % 3_600) / 60;

    let (year, month, day) = civil_from_days(days as i64);
    SharedString::from(format!(
        "{year:04}-{month:02}-{day:02} {hours:02}:{minutes:02}"
    ))
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u32;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if mp < 10 { y } else { y + 1 };
    (year, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempTestDir(PathBuf);

    impl TempTestDir {
        fn new(tag: &str) -> Self {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "duckx_copy_scan_{tag}_{}_{seq}",
                std::process::id()
            ));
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

    #[test]
    fn walk_lists_files_in_dfs_folders_first_order() {
        let tmp = TempTestDir::new("dfs");
        let root = tmp.path();
        fs::write(root.join("zeta.txt"), b"z").unwrap();
        fs::create_dir(root.join("alpha")).unwrap();
        fs::write(root.join("beta.txt"), b"b").unwrap();
        fs::create_dir(root.join("Charlie")).unwrap();
        fs::write(root.join("alpha/m.txt"), b"m").unwrap();
        fs::create_dir(root.join("alpha/zsub")).unwrap();
        fs::write(root.join("alpha/zsub/leaf.txt"), b"l").unwrap();

        let out = walk(root, COPY_FILES_SCAN_MAX_ENTRIES, COPY_FILES_SCAN_MAX_DEPTH);
        assert!(out.error.is_none());
        let names: Vec<&str> = out.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "alpha", "zsub", "leaf.txt", "m.txt", "Charlie", "beta.txt", "zeta.txt",
            ]
        );
    }

    #[test]
    fn diff_and_diff_to_compute_statuses_and_aggregate_dir_priority() {
        let t_old = Some(UNIX_EPOCH + Duration::from_secs(1_000));
        let t_new = Some(UNIX_EPOCH + Duration::from_secs(2_000));
        let from = ScanOutput {
            nodes: vec![
                ScannedNode {
                    rel: PathBuf::from("dir"),
                    name: "dir".into(),
                    depth: 0,
                    is_dir: true,
                    modified: t_old,
                },
                ScannedNode {
                    rel: PathBuf::from("dir/new.txt"),
                    name: "new.txt".into(),
                    depth: 1,
                    is_dir: false,
                    modified: t_old,
                },
                ScannedNode {
                    rel: PathBuf::from("dir/mod.txt"),
                    name: "mod.txt".into(),
                    depth: 1,
                    is_dir: false,
                    modified: t_new,
                },
                ScannedNode {
                    rel: PathBuf::from("older.txt"),
                    name: "older.txt".into(),
                    depth: 0,
                    is_dir: false,
                    modified: t_old,
                },
            ],
            truncated: false,
            error: None,
        };
        let to = ScanOutput {
            nodes: vec![
                ScannedNode {
                    rel: PathBuf::from("dir"),
                    name: "dir".into(),
                    depth: 0,
                    is_dir: true,
                    modified: t_old,
                },
                ScannedNode {
                    rel: PathBuf::from("dir/mod.txt"),
                    name: "mod.txt".into(),
                    depth: 1,
                    is_dir: false,
                    modified: t_old,
                },
                ScannedNode {
                    rel: PathBuf::from("older.txt"),
                    name: "older.txt".into(),
                    depth: 0,
                    is_dir: false,
                    modified: t_new,
                },
                ScannedNode {
                    rel: PathBuf::from("only_to.txt"),
                    name: "only_to.txt".into(),
                    depth: 0,
                    is_dir: false,
                    modified: t_old,
                },
            ],
            truncated: false,
            error: None,
        };

        let from_diff = diff(&from, &to);
        assert_eq!(from_diff[0].status, CopyFilesNodeStatus::Modified);
        assert_eq!(from_diff[1].status, CopyFilesNodeStatus::NewInFrom);
        assert_eq!(from_diff[2].status, CopyFilesNodeStatus::Modified);
        assert_eq!(from_diff[3].status, CopyFilesNodeStatus::Older);
        assert!(from_diff.iter().all(|n| !n.checked && !n.expanded));

        let to_diff = diff_to(&from, &to);
        assert_eq!(to_diff[0].status, CopyFilesNodeStatus::Older);
        assert_eq!(to_diff[1].status, CopyFilesNodeStatus::Older);
        assert_eq!(to_diff[2].status, CopyFilesNodeStatus::Modified);
        assert_eq!(to_diff[3].status, CopyFilesNodeStatus::NewInFrom);
    }

    #[test]
    fn normalize_rel_key_unifies_slashes() {
        let a = normalize_rel_key(Path::new("sub\\file.txt"));
        let b = normalize_rel_key(Path::new("sub/file.txt"));
        assert_eq!(a, b);
        assert_eq!(a, "sub/file.txt");
    }
}
