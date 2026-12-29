//! Disk persistence for recently opened or saved `.duckx` files (`recent_documents.json`).

use std::fs;
use std::path::{Path, PathBuf};

use duckx_core::AppPaths;

pub const MAX_RECENT_DOCUMENTS: usize = 10;
pub const TOPBAR_RECENT_FILE_COUNT: usize = gpui_duckx::chrome_layout::TOPBAR_RECENT_FILE_COUNT;

pub fn recent_documents_path() -> PathBuf {
    AppPaths::resolve().recent_docs_path()
}

pub fn load_recent_documents() -> Vec<PathBuf> {
    let path = recent_documents_path();
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    parse_recent_documents(&raw)
}

pub fn save_recent_documents(paths: &[PathBuf]) {
    let path = recent_documents_path();
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && let Err(err) = fs::create_dir_all(parent)
    {
        log::warn!("failed to create {}: {err:#}", parent.display());
        return;
    }
    match serialize_recent_documents(paths) {
        Ok(json) => {
            let tmp_path = path
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join(format!(".recent_documents_tmp_{}.json", std::process::id()));
            let write_res = fs::write(&tmp_path, json).and_then(|()| {
                if let Err(err) = fs::rename(&tmp_path, &path) {
                    if path.exists() {
                        let _ = fs::remove_file(&path);
                        fs::rename(&tmp_path, &path)?;
                    } else {
                        return Err(err);
                    }
                }
                Ok(())
            });
            if let Err(err) = write_res {
                let _ = fs::remove_file(&tmp_path);
                log::warn!("failed to write {}: {err:#}", path.display());
            }
        }
        Err(err) => log::warn!("failed to serialize recent documents: {err:#}"),
    }
}

pub fn record_and_save_recent_path(path: &Path) -> Vec<PathBuf> {
    let mut list = load_recent_documents();
    record_recent_path(&mut list, path);
    save_recent_documents(&list);
    list
}

pub fn record_recent_path(list: &mut Vec<PathBuf>, path: &Path) {
    let entry = normalize_path(path);
    list.retain(|existing| !paths_semantically_equal(existing, &entry));
    list.insert(0, entry);
    list.truncate(MAX_RECENT_DOCUMENTS);
}

fn strip_windows_verbatim_prefix(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(rest) = raw.strip_prefix(r"\\?\") {
        let mut chars = rest.chars();
        if matches!(
            (chars.next(), chars.next()),
            (Some(drive), Some(':')) if drive.is_ascii_alphabetic()
        ) {
            return PathBuf::from(rest);
        }
    }
    path.to_path_buf()
}

fn normalize_path(path: &Path) -> PathBuf {
    if path.exists()
        && let Ok(canonical) = fs::canonicalize(path)
    {
        return strip_windows_verbatim_prefix(&canonical);
    }
    strip_windows_verbatim_prefix(path)
}

pub fn paths_semantically_equal(a: &Path, b: &Path) -> bool {
    let na = normalize_path(a);
    let nb = normalize_path(b);
    if cfg!(target_os = "windows") {
        na.to_string_lossy()
            .eq_ignore_ascii_case(&nb.to_string_lossy())
    } else {
        na == nb
    }
}

pub fn display_path(path: &Path) -> String {
    strip_windows_verbatim_prefix(path)
        .to_string_lossy()
        .into_owned()
}

pub fn recent_file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("—")
        .to_string()
}

pub fn recent_file_stem(path: &Path) -> String {
    path.file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or("—")
        .to_string()
}

fn parse_recent_documents(raw: &str) -> Vec<PathBuf> {
    match serde_json::from_str::<Vec<String>>(raw) {
        Ok(items) => {
            let mut out: Vec<PathBuf> = Vec::new();
            for item in items {
                if item.trim().is_empty() {
                    continue;
                }
                let candidate = strip_windows_verbatim_prefix(Path::new(&item));
                if !out
                    .iter()
                    .any(|existing| paths_semantically_equal(existing.as_path(), &candidate))
                {
                    out.push(candidate);
                    if out.len() >= MAX_RECENT_DOCUMENTS {
                        break;
                    }
                }
            }
            out
        }
        Err(err) => {
            log::warn!("failed to parse recent_documents.json: {err:#}");
            Vec::new()
        }
    }
}

fn serialize_recent_documents(paths: &[PathBuf]) -> serde_json::Result<String> {
    let strings: Vec<String> = paths
        .iter()
        .take(MAX_RECENT_DOCUMENTS)
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    serde_json::to_string_pretty(&strings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_recent_path_dedups_moves_to_front_and_caps_at_max() {
        let mut list = Vec::new();
        for i in 0..12 {
            record_recent_path(&mut list, Path::new(&format!("doc_{i}.duckx")));
        }
        assert_eq!(list.len(), MAX_RECENT_DOCUMENTS);
        assert_eq!(list[0], PathBuf::from("doc_11.duckx"));
        assert_eq!(list[MAX_RECENT_DOCUMENTS - 1], PathBuf::from("doc_2.duckx"));

        record_recent_path(&mut list, Path::new("doc_5.duckx"));
        assert_eq!(list.len(), MAX_RECENT_DOCUMENTS);
        assert_eq!(list[0], PathBuf::from("doc_5.duckx"));
        assert_eq!(
            list.iter()
                .filter(|p| *p == Path::new("doc_5.duckx"))
                .count(),
            1
        );
    }

    #[test]
    fn json_round_trip_preserves_order_and_drops_empty_entries() {
        let input = vec![
            PathBuf::from("C:/boards/alpha.duckx"),
            PathBuf::from("C:/boards/beta.duckx"),
        ];
        let json = serialize_recent_documents(&input).unwrap();
        let parsed = parse_recent_documents(&json);
        assert_eq!(parsed, input);

        let with_blank = parse_recent_documents(r#"["", "   ", "board.duckx"]"#);
        assert_eq!(with_blank, vec![PathBuf::from("board.duckx")]);
        assert!(parse_recent_documents("not json").is_empty());
    }

    #[test]
    #[cfg_attr(
        not(windows),
        ignore = "Windows path semantics (backslash separators, verbatim prefixes)"
    )]
    fn verbatim_prefix_and_display_helpers_work() {
        let verbatim = Path::new(r"\\?\C:\boards\alpha.duckx");
        assert_eq!(display_path(verbatim), r"C:\boards\alpha.duckx");
        assert_eq!(recent_file_name(verbatim), "alpha.duckx");
        assert_eq!(recent_file_stem(verbatim), "alpha");

        let unc = Path::new(r"\\?\UNC\server\share\board.duckx");
        assert_eq!(display_path(unc), r"\\?\UNC\server\share\board.duckx");

        let deduped = parse_recent_documents(
            r#"["\\\\?\\C:\\boards\\alpha.duckx", "C:\\boards\\alpha.duckx"]"#,
        );
        assert_eq!(deduped, vec![PathBuf::from(r"C:\boards\alpha.duckx")]);
    }
}
