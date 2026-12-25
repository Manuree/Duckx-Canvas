//! Thread-safe lazy manager (`SharedPythonWorker`) for the Python Add-on Sidecar Worker.
//!
//! Designed to be held behind an `Arc<SharedPythonWorker>` by both `duckx-app-desktop` and
//! `duckx-cli`:
//! - **Zero startup cost** until a Python addon node/tool is actually invoked or inspected.
//! - **Auto-restart on crash** if the worker process exits unexpectedly.
//! - **Hot-reload (`sync_now`)** when addons are installed, enabled, or disabled.
//! - **Model file fingerprinting** (`(size, mtime_nanos)`) for content-addressed node caching.

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use duckx_core::AppPaths;

use crate::models::{ModelCategory, ModelRegistry};

use super::manifest::{PluginConfig, PluginError, discover_plugins};
use super::worker::{
    LoadedModelsResponse, PythonWorker, SyncPluginsResponse, UnloadModelsResponse, WorkerEvent,
    WorkerHealth, detect_python,
};

#[derive(Clone, Debug)]
struct WorkerPathsConfig {
    plugins_dir: PathBuf,
    config_path: PathBuf,
    runtime_dir: PathBuf,
    models_dir: PathBuf,
    extra_model_paths: BTreeMap<String, Vec<String>>,
}

struct InnerState {
    paths: WorkerPathsConfig,
    worker: Option<PythonWorker>,
    last_sync: Option<SyncPluginsResponse>,
    needs_sync: bool,
}

/// Persistent, lazy, crash-recovering handle to the Python Add-on Sidecar Worker.
pub struct SharedPythonWorker {
    inner: Mutex<InnerState>,
}

impl SharedPythonWorker {
    /// Creates a manager bound to standard `AppPaths::resolve()`.
    pub fn from_default_paths(extra_model_paths: BTreeMap<String, Vec<String>>) -> Self {
        let paths = AppPaths::resolve();
        Self::new(
            paths.plugins_dir(),
            paths.plugins_config_path(),
            paths.python_runtime_dir(),
            paths.models_dir(),
            extra_model_paths,
        )
    }

    /// Creates a manager with explicit directories (ideal for CLI overrides and isolated tests).
    pub fn new(
        plugins_dir: PathBuf,
        config_path: PathBuf,
        runtime_dir: PathBuf,
        models_dir: PathBuf,
        extra_model_paths: BTreeMap<String, Vec<String>>,
    ) -> Self {
        Self {
            inner: Mutex::new(InnerState {
                paths: WorkerPathsConfig {
                    plugins_dir,
                    config_path,
                    runtime_dir,
                    models_dir,
                    extra_model_paths,
                },
                worker: None,
                last_sync: None,
                needs_sync: true,
            }),
        }
    }

    /// Updates `extra_model_paths` (e.g. after editing Settings) and marks the worker for re-sync.
    pub fn set_extra_model_paths(&self, extra_model_paths: BTreeMap<String, Vec<String>>) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.paths.extra_model_paths = extra_model_paths;
            guard.needs_sync = true;
        }
    }

    /// Marks plugins dirty so the next operation hot-reloads enabled addons in the worker.
    pub fn mark_plugins_dirty(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.needs_sync = true;
        }
    }

    /// Returns whether the sidecar process is currently running (without starting it).
    pub fn is_running(&self) -> bool {
        self.inner
            .lock()
            .ok()
            .is_some_and(|guard| guard.worker.is_some())
    }

    /// Returns the last synced plugin schema snapshot if available.
    pub fn last_sync(&self) -> Option<SyncPluginsResponse> {
        self.inner.lock().ok().and_then(|g| g.last_sync.clone())
    }

    /// Ensures the worker is running and hot-reloads all enabled addons right now.
    pub fn sync_now(&self) -> Result<SyncPluginsResponse, PluginError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| PluginError::Worker("Worker mutex poisoned".to_string()))?;
        guard.needs_sync = true;
        ensure_ready_locked(&mut guard)?;
        guard
            .last_sync
            .clone()
            .ok_or_else(|| PluginError::Worker("Worker sync produced no snapshot".to_string()))
    }

    /// Executes a registered `duckx.Node` subclass inside the persistent sidecar worker.
    ///
    /// If the worker crashed before this call, it is transparently restarted and re-synced once.
    pub fn execute_node<F>(
        &self,
        type_id: &str,
        inputs: serde_json::Value,
        params: serde_json::Value,
        cancel_flag: Option<Arc<AtomicBool>>,
        mut on_event: F,
    ) -> Result<serde_json::Value, PluginError>
    where
        F: FnMut(WorkerEvent),
    {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| PluginError::Worker("Worker mutex poisoned".to_string()))?;
        ensure_ready_locked(&mut guard)?;
        let res = {
            let worker = guard
                .worker
                .as_ref()
                .ok_or_else(|| PluginError::Worker("Worker unavailable".to_string()))?;
            worker.execute_node(type_id, inputs.clone(), params.clone(), cancel_flag.clone(), &mut on_event)
        };
        match res {
            Ok(out) => Ok(out),
            Err(PluginError::Cancelled) => Err(PluginError::Cancelled),
            Err(err) => {
                // If the worker died mid-flight, restart cleanly once and retry.
                let alive = guard
                    .worker
                    .as_ref()
                    .is_some_and(|w| w.health().is_ok());
                if alive {
                    return Err(err);
                }
                if let Some(mut dead) = guard.worker.take() {
                    dead.shutdown();
                }
                guard.needs_sync = true;
                ensure_ready_locked(&mut guard)?;
                let worker = guard
                    .worker
                    .as_ref()
                    .ok_or_else(|| PluginError::Worker("Worker restart failed".to_string()))?;
                worker.execute_node(type_id, inputs, params, cancel_flag, on_event)
            }
        }
    }

    /// Returns worker health if currently running (or `None` when idle/stopped).
    pub fn health_if_running(&self) -> Option<WorkerHealth> {
        let guard = self.inner.lock().ok()?;
        guard.worker.as_ref()?.health().ok()
    }

    /// Returns warm models & active handles if the worker is running.
    pub fn loaded_models_if_running(&self) -> Option<LoadedModelsResponse> {
        let guard = self.inner.lock().ok()?;
        guard.worker.as_ref()?.loaded_models().ok()
    }

    /// Unloads all warm models & opaque handles from VRAM/RAM if the worker is running.
    pub fn unload_all_models(&self) -> Result<UnloadModelsResponse, PluginError> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| PluginError::Worker("Worker mutex poisoned".to_string()))?;
        let Some(worker) = guard.worker.as_ref() else {
            return Ok(UnloadModelsResponse {
                evicted_models: 0,
                cleared_handles: 0,
            });
        };
        worker.unload_models(None, true)
    }

    /// Cleanly shuts down the sidecar worker (safe to call when already stopped).
    pub fn shutdown(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            if let Some(mut worker) = guard.worker.take() {
                worker.shutdown();
            }
            guard.needs_sync = true;
        }
    }

    /// Computes a fast content fingerprint `(file_size, mtime_nanos)` for a `ModelFile` weight so
    /// `NodeEvalEngine` automatically invalidates cached outputs when weights are replaced on disk.
    pub fn model_file_fingerprint(&self, category: &str, relative_path: &str) -> Option<u64> {
        let (models_dir, extra_paths) = {
            let guard = self.inner.lock().ok()?;
            (
                guard.paths.models_dir.clone(),
                guard.paths.extra_model_paths.clone(),
            )
        };
        let cat = ModelCategory::parse(category).unwrap_or(ModelCategory::Custom);
        let registry = ModelRegistry::scan(models_dir, &extra_paths);
        let entry = registry.find(cat, relative_path)?;
        let meta = std::fs::metadata(&entry.absolute_path).ok()?;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        entry.absolute_path.hash(&mut h);
        meta.len().hash(&mut h);
        if let Ok(modified) = meta.modified()
            && let Ok(dur) = modified.duration_since(UNIX_EPOCH)
        {
            dur.as_nanos().hash(&mut h);
        }
        Some(h.finish())
    }
}

fn ensure_ready_locked(state: &mut InnerState) -> Result<(), PluginError> {
    let cfg = PluginConfig::load_from(&state.paths.config_path);
    if let Some(worker) = state.worker.as_ref()
        && worker.health().is_err()
    {
        if let Some(mut dead) = state.worker.take() {
            dead.shutdown();
        }
        state.needs_sync = true;
    }

    if state.worker.is_none() {
        let interp = detect_python(cfg.python_path.as_deref())?;
        let worker = PythonWorker::start_with_dirs(
            &interp,
            &state.paths.runtime_dir,
            &state.paths.models_dir,
            cfg.max_loaded_models,
        )?;
        state.worker = Some(worker);
        state.needs_sync = true;
    }

    if state.needs_sync {
        let installed = discover_plugins(&state.paths.plugins_dir, &cfg);
        let worker = state
            .worker
            .as_ref()
            .ok_or_else(|| PluginError::Worker("Worker missing after start".to_string()))?;
        let sync = worker.sync_plugins(
            &installed,
            &state.paths.models_dir,
            &state.paths.extra_model_paths,
            cfg.max_loaded_models,
        )?;
        state.last_sync = Some(sync);
        state.needs_sync = false;
    }
    Ok(())
}
