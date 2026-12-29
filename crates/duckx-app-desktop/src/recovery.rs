//! Crash-recovery autosave persistence (`<config_dir>/recovery/`).

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use duckx_core::{AppPaths, DuckxSaveSnapshot};
use serde::{Deserialize, Serialize};

const RECOVERY_PACKAGE_FILE: &str = "autosave.duckx";
const RECOVERY_MANIFEST_FILE: &str = "manifest.json";
const LEGACY_SLOT_ID: &str = "legacy";

static CLAIM_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryManifest {
    pub original_path: Option<PathBuf>,
    pub display_name: String,
    pub saved_at_unix: u64,
    #[serde(default)]
    pub pid: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingRecovery {
    pub slot_id: String,
    pub manifest: RecoveryManifest,
    pub package_path: PathBuf,
    pub slot_dir: PathBuf,
}

pub fn recovery_dir() -> PathBuf {
    AppPaths::resolve().recovery_dir()
}

pub fn current_slot_dir() -> PathBuf {
    current_slot_dir_in(&recovery_dir(), std::process::id())
}

fn current_slot_dir_in(root: &Path, pid: u32) -> PathBuf {
    root.join(format!("pid-{pid}"))
}

pub fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(target_os = "windows")]
pub fn is_process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    if pid == std::process::id() {
        return true;
    }
    windows::is_process_alive(pid)
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod windows {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, GetLastError};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    const STILL_ACTIVE_CODE: u32 = 259;

    pub(super) fn is_process_alive(pid: u32) -> bool {
        // SAFETY: Standard Win32 query of process exit status; handle is closed before returning.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return GetLastError() == ERROR_ACCESS_DENIED;
            }
            let mut exit_code: u32 = 0;
            let ok = GetExitCodeProcess(handle, &mut exit_code);
            CloseHandle(handle);
            ok != 0 && exit_code == STILL_ACTIVE_CODE
        }
    }
}

#[cfg(target_os = "linux")]
pub fn is_process_alive(pid: u32) -> bool {
    pid != 0 && (pid == std::process::id() || Path::new(&format!("/proc/{pid}")).exists())
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub fn is_process_alive(pid: u32) -> bool {
    pid == std::process::id()
}

pub fn write_recovery_snapshot(
    snapshot: &DuckxSaveSnapshot,
    manifest: &RecoveryManifest,
) -> Result<(), String> {
    let mut stamped = manifest.clone();
    if stamped.pid.is_none() {
        stamped.pid = Some(std::process::id());
    }
    write_recovery_snapshot_in_dir(&current_slot_dir(), snapshot, &stamped)
}

pub fn list_pending_recoveries() -> Vec<PendingRecovery> {
    list_pending_recoveries_in_root(&recovery_dir(), is_process_alive)
}

pub fn load_recovery_slot(slot_dir: &Path) -> Option<PendingRecovery> {
    let manifest = check_pending_recovery_in_dir(slot_dir)?;
    let slot_id = if slot_dir == recovery_dir() {
        LEGACY_SLOT_ID.to_string()
    } else {
        slot_dir
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(LEGACY_SLOT_ID)
            .to_string()
    };
    Some(PendingRecovery {
        slot_id,
        manifest,
        package_path: slot_dir.join(RECOVERY_PACKAGE_FILE),
        slot_dir: slot_dir.to_path_buf(),
    })
}

pub fn claim_recovery_slot(pending: &PendingRecovery) -> Result<PendingRecovery, String> {
    claim_recovery_slot_in_root(&recovery_dir(), pending, std::process::id())
}

fn claim_recovery_slot_in_root(
    root: &Path,
    pending: &PendingRecovery,
    pid: u32,
) -> Result<PendingRecovery, String> {
    let seq = CLAIM_SEQ.fetch_add(1, Ordering::Relaxed);
    let dest_name = format!("claiming-{pid}-{seq}");
    let dest_dir = root.join(&dest_name);

    if pending.slot_dir != root {
        fs::rename(&pending.slot_dir, &dest_dir)
            .map_err(|err| format!("claim recovery slot: {err}"))?;
    } else {
        fs::create_dir_all(&dest_dir)
            .map_err(|err| format!("create claim recovery dir: {err}"))?;
        let src_pkg = root.join(RECOVERY_PACKAGE_FILE);
        let dst_pkg = dest_dir.join(RECOVERY_PACKAGE_FILE);
        if let Err(err) = fs::copy(&src_pkg, &dst_pkg) {
            let _ = fs::remove_dir_all(&dest_dir);
            return Err(format!("copy legacy recovery package: {err}"));
        }
        let src_manifest = root.join(RECOVERY_MANIFEST_FILE);
        if src_manifest.is_file() {
            let _ = fs::copy(&src_manifest, dest_dir.join(RECOVERY_MANIFEST_FILE));
        }
        clear_recovery_in_dir(root);
    }

    Ok(PendingRecovery {
        slot_id: dest_name,
        manifest: pending.manifest.clone(),
        package_path: dest_dir.join(RECOVERY_PACKAGE_FILE),
        slot_dir: dest_dir,
    })
}

pub fn clear_recovery() {
    clear_recovery_slot(&current_slot_dir());
}

pub fn clear_recovery_slot(slot_dir: &Path) {
    clear_recovery_in_dir(slot_dir);
    if slot_dir != recovery_dir() {
        let _ = fs::remove_dir(slot_dir);
    }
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
        if let Err(err) = fs::rename(&tmp_path, &manifest_path) {
            if manifest_path.exists() {
                let _ = fs::remove_file(&manifest_path);
                fs::rename(&tmp_path, &manifest_path)?;
            } else {
                return Err(err);
            }
        }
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
        pid: None,
    })
}

fn file_modified_key(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn parse_claiming_pid(name: &str) -> Option<u32> {
    let rest = name.strip_prefix("claiming-")?;
    let pid_part = rest.split('-').next()?;
    pid_part.parse::<u32>().ok()
}

fn list_pending_recoveries_in_root(
    root: &Path,
    is_alive: impl Fn(u32) -> bool,
) -> Vec<PendingRecovery> {
    let mut found: Vec<((u64, u64), PendingRecovery)> = Vec::new();
    let mut push_candidate = |slot_id: String, slot_dir: PathBuf, manifest: RecoveryManifest| {
        let package_path = slot_dir.join(RECOVERY_PACKAGE_FILE);
        let key = (manifest.saved_at_unix, file_modified_key(&package_path));
        found.push((
            key,
            PendingRecovery {
                slot_id,
                manifest,
                package_path,
                slot_dir,
            },
        ));
    };

    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let owner_pid = if let Some(pid_str) = name.strip_prefix("pid-") {
                let Ok(pid) = pid_str.parse::<u32>() else {
                    continue;
                };
                pid
            } else if let Some(pid) = parse_claiming_pid(name) {
                pid
            } else {
                continue;
            };
            if is_alive(owner_pid) {
                continue;
            }
            if let Some(manifest) = check_pending_recovery_in_dir(&path) {
                push_candidate(name.to_string(), path, manifest);
            }
        }
    }

    // Legacy root-level autosave compatibility.
    if let Some(manifest) = check_pending_recovery_in_dir(root)
        && !manifest.pid.is_some_and(&is_alive)
    {
        push_candidate(LEGACY_SLOT_ID.to_string(), root.to_path_buf(), manifest);
    }

    found.sort_by(|(ka, pa), (kb, pb)| kb.cmp(ka).then_with(|| pb.slot_id.cmp(&pa.slot_id)));
    found.into_iter().map(|(_, pending)| pending).collect()
}

#[cfg(test)]
fn check_pending_recovery_in_root(
    root: &Path,
    is_alive: impl Fn(u32) -> bool,
) -> Option<PendingRecovery> {
    list_pending_recoveries_in_root(root, is_alive)
        .into_iter()
        .next()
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

    fn sample_snapshot() -> DuckxSaveSnapshot {
        let mut doc = Document::new();
        doc.add_path(
            "Rect",
            VectorPath::rectangle(40.0, 20.0, 0.0),
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();
        DuckxSaveSnapshot::capture(&doc, SaveOptions::default())
    }

    #[test]
    fn write_check_and_clear_recovery_round_trip() {
        let dir = std::env::temp_dir().join(format!(
            "duckx-recovery-test-{}-rt",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);

        assert!(check_pending_recovery_in_dir(&dir).is_none());

        let snapshot = sample_snapshot();
        let manifest = RecoveryManifest {
            original_path: Some(PathBuf::from("C:/boards/demo.duckx")),
            display_name: "demo.duckx".to_string(),
            saved_at_unix: 1_700_000_000,
            pid: Some(12345),
        };

        write_recovery_snapshot_in_dir(&dir, &snapshot, &manifest).unwrap();
        let found = check_pending_recovery_in_dir(&dir).expect("recovery should be present");
        assert_eq!(found, manifest);

        // Missing/corrupt manifest still falls back cleanly when autosave.duckx is present.
        fs::write(dir.join(RECOVERY_MANIFEST_FILE), "broken json").unwrap();
        let fallback = check_pending_recovery_in_dir(&dir).expect("fallback recovery");
        assert_eq!(fallback.display_name, "Untitled");
        assert_eq!(fallback.original_path, None);
        assert_eq!(fallback.pid, None);

        clear_recovery_in_dir(&dir);
        assert!(check_pending_recovery_in_dir(&dir).is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn per_pid_slots_write_and_clear_independently() {
        let root = std::env::temp_dir().join(format!(
            "duckx-recovery-test-{}-slots",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let snapshot = sample_snapshot();

        let slot_a = current_slot_dir_in(&root, 1001);
        let slot_b = current_slot_dir_in(&root, 1002);
        let manifest_a = RecoveryManifest {
            original_path: None,
            display_name: "A.duckx".to_string(),
            saved_at_unix: 10,
            pid: Some(1001),
        };
        let manifest_b = RecoveryManifest {
            original_path: None,
            display_name: "B.duckx".to_string(),
            saved_at_unix: 20,
            pid: Some(1002),
        };

        write_recovery_snapshot_in_dir(&slot_a, &snapshot, &manifest_a).unwrap();
        write_recovery_snapshot_in_dir(&slot_b, &snapshot, &manifest_b).unwrap();

        clear_recovery_in_dir(&slot_a);
        let _ = fs::remove_dir(&slot_a);

        assert!(check_pending_recovery_in_dir(&slot_a).is_none());
        assert_eq!(
            check_pending_recovery_in_dir(&slot_b),
            Some(manifest_b.clone())
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn check_pending_recovery_skips_alive_and_picks_newest_dead() {
        let root = std::env::temp_dir().join(format!(
            "duckx-recovery-test-{}-alive",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let snapshot = sample_snapshot();

        let slot_alive = current_slot_dir_in(&root, 2001);
        let slot_dead_old = current_slot_dir_in(&root, 2002);
        let slot_dead_new = current_slot_dir_in(&root, 2003);

        write_recovery_snapshot_in_dir(
            &slot_alive,
            &snapshot,
            &RecoveryManifest {
                original_path: None,
                display_name: "Alive.duckx".to_string(),
                saved_at_unix: 999,
                pid: Some(2001),
            },
        )
        .unwrap();
        write_recovery_snapshot_in_dir(
            &slot_dead_old,
            &snapshot,
            &RecoveryManifest {
                original_path: None,
                display_name: "DeadOld.duckx".to_string(),
                saved_at_unix: 100,
                pid: Some(2002),
            },
        )
        .unwrap();
        write_recovery_snapshot_in_dir(
            &slot_dead_new,
            &snapshot,
            &RecoveryManifest {
                original_path: None,
                display_name: "DeadNew.duckx".to_string(),
                saved_at_unix: 200,
                pid: Some(2003),
            },
        )
        .unwrap();

        let picked = check_pending_recovery_in_root(&root, |pid| pid == 2001)
            .expect("should pick newest dead PID");
        assert_eq!(picked.manifest.display_name, "DeadNew.duckx");
        assert_eq!(picked.slot_dir, slot_dead_new);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn check_pending_recovery_discovers_legacy_root_autosave() {
        let root = std::env::temp_dir().join(format!(
            "duckx-recovery-test-{}-legacy",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let snapshot = sample_snapshot();
        write_recovery_snapshot_in_dir(
            &root,
            &snapshot,
            &RecoveryManifest {
                original_path: None,
                display_name: "Legacy.duckx".to_string(),
                saved_at_unix: 50,
                pid: None,
            },
        )
        .unwrap();

        let found = check_pending_recovery_in_root(&root, |_| true)
            .expect("legacy root autosave should be found");
        assert_eq!(found.manifest.display_name, "Legacy.duckx");
        assert_eq!(found.slot_dir, root);
        assert_eq!(found.package_path, root.join(RECOVERY_PACKAGE_FILE));

        clear_recovery_in_dir(&found.slot_dir);
        assert!(check_pending_recovery_in_root(&root, |_| false).is_none());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn list_pending_recoveries_handles_multiple_dead_and_claiming_slots() {
        let root = std::env::temp_dir().join(format!(
            "duckx-recovery-test-{}-multi",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let snapshot = sample_snapshot();

        let slot_dead_1 = current_slot_dir_in(&root, 3001);
        let slot_dead_2 = current_slot_dir_in(&root, 3002);
        let slot_alive = current_slot_dir_in(&root, 3003);
        let slot_claiming_alive = root.join("claiming-3004-1");
        let slot_claiming_dead = root.join("claiming-3005-2");

        for (dir, name, ts, pid) in [
            (&slot_dead_1, "Dead1.duckx", 10, Some(3001)),
            (&slot_dead_2, "Dead2.duckx", 30, Some(3002)),
            (&slot_alive, "Alive.duckx", 99, Some(3003)),
            (&slot_claiming_alive, "ClaimAlive.duckx", 50, Some(3004)),
            (&slot_claiming_dead, "ClaimDead.duckx", 20, Some(3005)),
        ] {
            write_recovery_snapshot_in_dir(
                dir,
                &snapshot,
                &RecoveryManifest {
                    original_path: None,
                    display_name: name.to_string(),
                    saved_at_unix: ts,
                    pid,
                },
            )
            .unwrap();
        }

        let list = list_pending_recoveries_in_root(&root, |pid| pid == 3003 || pid == 3004);
        let names: Vec<&str> = list.iter().map(|p| p.manifest.display_name.as_str()).collect();
        assert_eq!(names, vec!["Dead2.duckx", "ClaimDead.duckx", "Dead1.duckx"]);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn claim_recovery_slot_moves_pid_and_migrates_legacy_slots() {
        let root = std::env::temp_dir().join(format!(
            "duckx-recovery-test-{}-claim",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let snapshot = sample_snapshot();

        // 1. PID slot rename
        let pid_dir = current_slot_dir_in(&root, 4001);
        write_recovery_snapshot_in_dir(
            &pid_dir,
            &snapshot,
            &RecoveryManifest {
                original_path: None,
                display_name: "PidSlot.duckx".to_string(),
                saved_at_unix: 100,
                pid: Some(4001),
            },
        )
        .unwrap();
        let listed = list_pending_recoveries_in_root(&root, |pid| pid == 4999);
        assert_eq!(listed.len(), 1);
        let claimed = claim_recovery_slot_in_root(&root, &listed[0], 4999).unwrap();
        assert!(claimed.slot_id.starts_with("claiming-4999-"));
        assert!(!pid_dir.exists());
        assert!(claimed.package_path.is_file());
        // Hidden from scans while claimer PID is alive.
        assert!(list_pending_recoveries_in_root(&root, |pid| pid == 4999).is_empty());
        // Still loadable directly by the spawned recovery window.
        let loaded = load_recovery_slot(&claimed.slot_dir).expect("claimed slot loadable");
        assert_eq!(loaded.manifest.display_name, "PidSlot.duckx");
        clear_recovery_in_dir(&claimed.slot_dir);
        let _ = fs::remove_dir(&claimed.slot_dir);

        // 2. Legacy root slot migration
        write_recovery_snapshot_in_dir(
            &root,
            &snapshot,
            &RecoveryManifest {
                original_path: None,
                display_name: "LegacyClaim.duckx".to_string(),
                saved_at_unix: 200,
                pid: None,
            },
        )
        .unwrap();
        let legacy = list_pending_recoveries_in_root(&root, |pid| pid == 4999);
        assert_eq!(legacy.len(), 1);
        assert_eq!(legacy[0].slot_id, LEGACY_SLOT_ID);
        let claimed_legacy = claim_recovery_slot_in_root(&root, &legacy[0], 4999).unwrap();
        assert!(claimed_legacy.slot_id.starts_with("claiming-4999-"));
        assert!(claimed_legacy.package_path.is_file());
        assert!(!root.join(RECOVERY_PACKAGE_FILE).exists());
        assert!(list_pending_recoveries_in_root(&root, |pid| pid == 4999).is_empty());

        let _ = fs::remove_dir_all(&root);
    }
}
