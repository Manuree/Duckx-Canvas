//! Crash-recovery autosave persistence (`<config_dir>/recovery/`).

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use duckx_core::DuckxSaveSnapshot;
use gpui_duckx::AppConfig;
use serde::{Deserialize, Serialize};

const RECOVERY_DIR_NAME: &str = "recovery";
const RECOVERY_PACKAGE_FILE: &str = "autosave.duckx";
const RECOVERY_MANIFEST_FILE: &str = "manifest.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryManifest {
    pub original_path: Option<PathBuf>,
    pub display_name: String,
    pub saved_at_unix: u64,
}

fn config_dir() -> PathBuf {
    AppConfig::default_path()
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn recovery_dir() -> PathBuf {
    config_dir().join(RECOVERY_DIR_NAME)
}

pub fn recovery_package_path() -> PathBuf {
    recovery_dir().join(RECOVERY_PACKAGE_FILE)
}

pub fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn write_recovery_snapshot(
    snapshot: &DuckxSaveSnapshot,
    manifest: &RecoveryManifest,
) -> Result<(), String> {
    write_recovery_snapshot_in_dir(&recovery_dir(), snapshot, manifest)
}

pub fn check_pending_recovery() -> Option<RecoveryManifest> {
    check_pending_recovery_in_dir(&recovery_dir())
}

pub fn clear_recovery() {
    clear_recovery_in_dir(&recovery_dir());
}

fn write_recovery_snapshot_in_dir(
    dir: &Path,
    snapshot: &DuckxSaveSnapshot,
    manifest: &RecoveryManifest,
) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|err| format!("create recovery dir: {err}"))?;
    let pkg_path = dir.join(RECOVERY_PACKAGE_FILE);
    snapshot
        .write_atomic(&pkg_path)
        .map_err(|err| format!("write recovery package: {err}"))?;

    let manifest_json = serde_json::to_vec_pretty(manifest)
        .map_err(|err| format!("serialize recovery manifest: {err}"))?;
    let manifest_path = dir.join(RECOVERY_MANIFEST_FILE);
    let tmp_path = dir.join(format!(".manifest_tmp_{}.json", std::process::id()));
    let write_res = (|| -> Result<(), std::io::Error> {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp_path)?;
        file.write_all(&manifest_json)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp_path, &manifest_path)?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_res.map_err(|err| format!("write recovery manifest: {err}"))
}

fn check_pending_recovery_in_dir(dir: &Path) -> Option<RecoveryManifest> {
    let pkg_path = dir.join(RECOVERY_PACKAGE_FILE);
    let meta = fs::metadata(&pkg_path).ok()?;
    if !meta.is_file() || meta.len() == 0 {
        return None;
    }
    let manifest_path = dir.join(RECOVERY_MANIFEST_FILE);
    if let Ok(raw) = fs::read_to_string(&manifest_path)
        && let Ok(manifest) = serde_json::from_str::<RecoveryManifest>(&raw)
    {
        return Some(manifest);
    }
    Some(RecoveryManifest {
        original_path: None,
        display_name: "Untitled".to_string(),
        saved_at_unix: 0,
    })
}

fn clear_recovery_in_dir(dir: &Path) {
    for name in [RECOVERY_PACKAGE_FILE, RECOVERY_MANIFEST_FILE] {
        let path = dir.join(name);
        if let Err(err) = fs::remove_file(&path)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("failed to remove {}: {err:#}", path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::{Document, SaveOptions, Transform2D, VectorPath};

    #[test]
    fn write_check_and_clear_recovery_round_trip() {
        let dir = std::env::temp_dir().join(format!("duckx-recovery-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);

        assert!(check_pending_recovery_in_dir(&dir).is_none());

        let mut doc = Document::new();
        doc.add_path(
            "Rect",
            VectorPath::rectangle(40.0, 20.0, 0.0),
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();
        let snapshot = DuckxSaveSnapshot::capture(&doc, SaveOptions::default());
        let manifest = RecoveryManifest {
            original_path: Some(PathBuf::from("C:/boards/demo.duckx")),
            display_name: "demo.duckx".to_string(),
            saved_at_unix: 1_700_000_000,
        };

        write_recovery_snapshot_in_dir(&dir, &snapshot, &manifest).unwrap();
        let found = check_pending_recovery_in_dir(&dir).expect("recovery should be present");
        assert_eq!(found, manifest);

        // Missing/corrupt manifest still falls back cleanly when autosave.duckx is present.
        fs::write(dir.join(RECOVERY_MANIFEST_FILE), "broken json").unwrap();
        let fallback = check_pending_recovery_in_dir(&dir).expect("fallback recovery");
        assert_eq!(fallback.display_name, "Untitled");
        assert_eq!(fallback.original_path, None);

        clear_recovery_in_dir(&dir);
        assert!(check_pending_recovery_in_dir(&dir).is_none());

        let _ = fs::remove_dir_all(&dir);
    }
}
