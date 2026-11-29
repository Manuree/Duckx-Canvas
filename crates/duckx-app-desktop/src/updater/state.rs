//! Small persisted updater state (`update_state.json` next to `config.json`).

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

const STATE_FILE: &str = "update_state.json";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateState {
    /// Unix seconds of the last successful release check.
    #[serde(default)]
    pub last_checked_unix: Option<u64>,
}

impl UpdateState {
    /// Local-time label such as `2026-11-30 14:05`, or `None` before the first check.
    pub fn last_checked_label(&self) -> Option<String> {
        let secs = i64::try_from(self.last_checked_unix?).ok()?;
        let utc = chrono::DateTime::<chrono::Utc>::from_timestamp(secs, 0)?;
        Some(
            utc.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string(),
        )
    }
}

fn state_path() -> PathBuf {
    crate::style_store::config_dir().join(STATE_FILE)
}

pub fn load_state() -> UpdateState {
    fs::read_to_string(state_path())
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn save_state(state: &UpdateState) {
    let path = state_path();
    if let Some(parent) = path.parent()
        && let Err(err) = fs::create_dir_all(parent)
    {
        log::warn!("failed to create {}: {err:#}", parent.display());
        return;
    }
    match serde_json::to_string_pretty(state) {
        Ok(json) => {
            if let Err(err) = fs::write(&path, json) {
                log::warn!("failed to write {}: {err:#}", path.display());
            }
        }
        Err(err) => log::warn!("failed to encode update state: {err:#}"),
    }
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_round_trips_and_labels() {
        let state = UpdateState {
            last_checked_unix: Some(1_700_000_000),
        };
        let json = serde_json::to_string(&state).unwrap();
        assert_eq!(serde_json::from_str::<UpdateState>(&json).unwrap(), state);
        assert!(state.last_checked_label().is_some());
        assert!(UpdateState::default().last_checked_label().is_none());
        assert_eq!(
            serde_json::from_str::<UpdateState>("{}").unwrap(),
            UpdateState::default()
        );
    }
}
