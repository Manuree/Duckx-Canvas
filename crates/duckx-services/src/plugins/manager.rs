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
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use duckx_core::AppPaths;

use crate::models::{ModelCategory, ModelRegistry};

use super::manifest::{PluginConfig, PluginError, discover_plugins};
use super::worker::{
    LoadedModelsResponse, PythonWorker, ScriptExecResult, SyncPluginsResponse,
    UnloadModelsResponse, WorkerEvent, WorkerHealth, detect_python,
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
    epoch: AtomicU64,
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
            epoch: AtomicU64::new(0),
        }
    }

    /// Monotonic runtime epoch incremented whenever opaque worker handles are cleared
    /// (worker start/restart, VRAM unload, or shutdown).
    pub fn runtime_epoch(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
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

    /// Ensures the worker is running and synced (without forcing a hot-reload when already
    /// synced), returning the current plugin schema snapshot.
    pub fn ensure_synced(&self) -> Result<SyncPluginsResponse, PluginError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| PluginError::Worker("Worker mutex poisoned".to_string()))?;
        ensure_ready_locked(&mut guard, &self.epoch)?;
        guard
            .last_sync
            .clone()
            .ok_or_else(|| PluginError::Worker("Worker sync produced no snapshot".to_string()))
    }

    /// Ensures the worker is running and hot-reloads all enabled addons right now.
    pub fn sync_now(&self) -> Result<SyncPluginsResponse, PluginError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| PluginError::Worker("Worker mutex poisoned".to_string()))?;
        guard.needs_sync = true;
        ensure_ready_locked(&mut guard, &self.epoch)?;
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
        ensure_ready_locked(&mut guard, &self.epoch)?;
        let res = {
            let worker = guard
                .worker
                .as_ref()
                .ok_or_else(|| PluginError::Worker("Worker unavailable".to_string()))?;
            worker.execute_node(
                type_id,
                inputs.clone(),
                params.clone(),
                cancel_flag.clone(),
                &mut on_event,
            )
        };
        match res {
            Ok(out) => Ok(out),
            Err(PluginError::Cancelled) => Err(PluginError::Cancelled),
            Err(err) => {
                // If the worker died mid-flight, restart cleanly once and bump runtime epoch.
                let alive = guard.worker.as_ref().is_some_and(|w| w.health().is_ok());
                if alive {
                    return Err(err);
                }
                if let Some(mut dead) = guard.worker.take() {
                    dead.shutdown();
                }
                guard.needs_sync = true;
                ensure_ready_locked(&mut guard, &self.epoch)?;
                // Do not retry a downstream node carrying stale `handle:*` IDs;
                // let `NodeEvalEngine` observe the bumped `runtime_epoch()` and re-run from loaders.
                if json_contains_handle(&inputs) {
                    return Err(err);
                }
                let worker = guard
                    .worker
                    .as_ref()
                    .ok_or_else(|| PluginError::Worker("Worker restart failed".to_string()))?;
                worker.execute_node(type_id, inputs, params, cancel_flag, on_event)
            }
        }
    }

    /// Executes a registered `duckx.Tool` by tool ID or capability name inside the persistent
    /// sidecar worker, restarting it once if it crashed.
    pub fn execute_tool<F>(
        &self,
        tool_or_capability: &str,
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
        ensure_ready_locked(&mut guard, &self.epoch)?;
        let res = {
            let worker = guard
                .worker
                .as_ref()
                .ok_or_else(|| PluginError::Worker("Worker unavailable".to_string()))?;
            worker.execute_tool(
                tool_or_capability,
                inputs.clone(),
                params.clone(),
                cancel_flag.clone(),
                &mut on_event,
            )
        };
        match res {
            Ok(out) => Ok(out),
            Err(PluginError::Cancelled) => Err(PluginError::Cancelled),
            Err(err) => {
                let alive = guard.worker.as_ref().is_some_and(|w| w.health().is_ok());
                if alive {
                    return Err(err);
                }
                if let Some(mut dead) = guard.worker.take() {
                    dead.shutdown();
                }
                guard.needs_sync = true;
                ensure_ready_locked(&mut guard, &self.epoch)?;
                let worker = guard
                    .worker
                    .as_ref()
                    .ok_or_else(|| PluginError::Worker("Worker restart failed".to_string()))?;
                worker.execute_tool(tool_or_capability, inputs, params, cancel_flag, on_event)
            }
        }
    }

    /// Executes a registered `duckx.Object`'s `render()` method inside the persistent sidecar
    /// worker, restarting it once if it crashed.
    pub fn execute_object<F>(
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
        ensure_ready_locked(&mut guard, &self.epoch)?;
        let res = {
            let worker = guard
                .worker
                .as_ref()
                .ok_or_else(|| PluginError::Worker("Worker unavailable".to_string()))?;
            worker.execute_object(
                type_id,
                inputs.clone(),
                params.clone(),
                cancel_flag.clone(),
                &mut on_event,
            )
        };
        match res {
            Ok(out) => Ok(out),
            Err(PluginError::Cancelled) => Err(PluginError::Cancelled),
            Err(err) => {
                let alive = guard.worker.as_ref().is_some_and(|w| w.health().is_ok());
                if alive {
                    return Err(err);
                }
                if let Some(mut dead) = guard.worker.take() {
                    dead.shutdown();
                }
                guard.needs_sync = true;
                ensure_ready_locked(&mut guard, &self.epoch)?;
                let worker = guard
                    .worker
                    .as_ref()
                    .ok_or_else(|| PluginError::Worker("Worker restart failed".to_string()))?;
                worker.execute_object(type_id, inputs, params, cancel_flag, on_event)
            }
        }
    }

    /// Executes a registered `duckx.Script` with a read-only `doc_snapshot`, restarting once on crash.
    pub fn execute_script<F>(
        &self,
        script_id: &str,
        doc_snapshot: serde_json::Value,
        inputs: serde_json::Value,
        params: serde_json::Value,
        cancel_flag: Option<Arc<AtomicBool>>,
        on_event: F,
    ) -> Result<ScriptExecResult, PluginError>
    where
        F: FnMut(WorkerEvent),
    {
        self.execute_with_doc(
            "script",
            script_id,
            inputs,
            params,
            Some(doc_snapshot),
            cancel_flag,
            on_event,
        )
    }

    /// Executes a registered declarative UI event handler (`kind == "ui_event"`).
    pub fn execute_ui_event<F>(
        &self,
        handler_id: &str,
        event: serde_json::Value,
        doc_snapshot: serde_json::Value,
        cancel_flag: Option<Arc<AtomicBool>>,
        on_event: F,
    ) -> Result<ScriptExecResult, PluginError>
    where
        F: FnMut(WorkerEvent),
    {
        let inputs = serde_json::json!({ "event": event });
        self.execute_with_doc(
            "ui_event",
            handler_id,
            inputs,
            serde_json::json!({}),
            Some(doc_snapshot),
            cancel_flag,
            on_event,
        )
    }

    /// Executes a registered `addon.on_event` hook with a batch of `SessionEventDto`s.
    pub fn execute_event_hook<F>(
        &self,
        hook_id: &str,
        events: &[duckx_core::SessionEventDto],
        doc_snapshot: serde_json::Value,
        cancel_flag: Option<Arc<AtomicBool>>,
        on_event: F,
    ) -> Result<ScriptExecResult, PluginError>
    where
        F: FnMut(WorkerEvent),
    {
        let first = events
            .first()
            .map(|e| serde_json::to_value(e).unwrap_or_default())
            .unwrap_or(serde_json::Value::Null);
        let inputs = serde_json::json!({
            "event": first,
            "events": events,
        });
        self.execute_with_doc(
            "event_hook",
            hook_id,
            inputs,
            serde_json::json!({}),
            Some(doc_snapshot),
            cancel_flag,
            on_event,
        )
    }

    /// Executes any plugin target with an optional `doc_snapshot`, restarting once on crash.
    #[allow(clippy::too_many_arguments)]
    pub fn execute_with_doc<F>(
        &self,
        kind: &str,
        target_id: &str,
        inputs: serde_json::Value,
        params: serde_json::Value,
        doc_snapshot: Option<serde_json::Value>,
        cancel_flag: Option<Arc<AtomicBool>>,
        mut on_event: F,
    ) -> Result<ScriptExecResult, PluginError>
    where
        F: FnMut(WorkerEvent),
    {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| PluginError::Worker("Worker mutex poisoned".to_string()))?;
        ensure_ready_locked(&mut guard, &self.epoch)?;
        let res = {
            let worker = guard
                .worker
                .as_ref()
                .ok_or_else(|| PluginError::Worker("Worker unavailable".to_string()))?;
            worker.execute_with_doc(
                kind,
                target_id,
                inputs.clone(),
                params.clone(),
                doc_snapshot.clone(),
                cancel_flag.clone(),
                &mut on_event,
            )
        };
        match res {
            Ok(out) => Ok(out),
            Err(PluginError::Cancelled) => Err(PluginError::Cancelled),
            Err(err) => {
                let alive = guard.worker.as_ref().is_some_and(|w| w.health().is_ok());
                if alive {
                    return Err(err);
                }
                if let Some(mut dead) = guard.worker.take() {
                    dead.shutdown();
                }
                guard.needs_sync = true;
                ensure_ready_locked(&mut guard, &self.epoch)?;
                let worker = guard
                    .worker
                    .as_ref()
                    .ok_or_else(|| PluginError::Worker("Worker restart failed".to_string()))?;
                worker.execute_with_doc(
                    kind,
                    target_id,
                    inputs,
                    params,
                    doc_snapshot,
                    cancel_flag,
                    on_event,
                )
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
        let res = worker.unload_models(None, true)?;
        self.epoch.fetch_add(1, Ordering::AcqRel);
        Ok(res)
    }

    /// Cleanly shuts down the sidecar worker (safe to call when already stopped).
    pub fn shutdown(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            if let Some(mut worker) = guard.worker.take() {
                worker.shutdown();
                self.epoch.fetch_add(1, Ordering::AcqRel);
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

fn json_contains_handle(val: &serde_json::Value) -> bool {
    match val {
        serde_json::Value::String(s) => s.starts_with("handle:"),
        serde_json::Value::Array(arr) => arr.iter().any(json_contains_handle),
        serde_json::Value::Object(map) => map.values().any(json_contains_handle),
        _ => false,
    }
}

fn ensure_ready_locked(state: &mut InnerState, epoch: &AtomicU64) -> Result<(), PluginError> {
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
        epoch.fetch_add(1, Ordering::AcqRel);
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn json_contains_handle_detects_nested_handles() {
        assert!(!json_contains_handle(
            &serde_json::json!({ "text": "hello" })
        ));
        assert!(json_contains_handle(
            &serde_json::json!({ "model": "handle:MODEL:abc123" })
        ));
        assert!(json_contains_handle(
            &serde_json::json!({ "items": ["ok", "handle:VAE:ff00"] })
        ));
    }

    #[test]
    fn resolve_model_supports_diffusion_models_vae_aliases_and_custom_fallback() {
        let interp = match detect_python(None) {
            Ok(i) => i,
            Err(_) => return,
        };
        let base =
            std::env::temp_dir().join(format!("duckx-resolve-model-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let runtime_dir = base.join("runtime");
        let plugins_dir = base.join("plugins");
        let models_dir = base.join("models");
        let extra_unet = base.join("comfy-unets");
        let config_path = base.join("plugins_config.json");

        fs::create_dir_all(&plugins_dir).unwrap();
        fs::create_dir_all(models_dir.join("vae")).unwrap();
        fs::create_dir_all(models_dir.join("custom")).unwrap();
        fs::create_dir_all(&extra_unet).unwrap();

        fs::write(models_dir.join("vae").join("sd.safetensors"), b"vae").unwrap();
        fs::write(models_dir.join("custom").join("fallback.bin"), b"custom").unwrap();
        fs::write(extra_unet.join("lotus-depth-d-v1-1.safetensors"), b"lotus").unwrap();

        let addon_py = plugins_dir.join("resolve_test.py");
        fs::write(
            &addon_py,
            r#"import duckx
duckx_info = {"id": "test.resolve_model", "name": "Resolve Test", "version": (1, 0, 0)}

class ResolveNode(duckx.Node):
    id = "test.resolve"
    title = "Resolve"
    outputs = [duckx.TextOut("path")]
    params = [duckx.String("category"), duckx.String("rel")]

    def run(self, ctx, category="", rel=""):
        return {"path": str(ctx.resolve_model(category, rel))}

def main(addon):
    addon.add(ResolveNode)
"#,
        )
        .unwrap();

        let mut extra = BTreeMap::new();
        extra.insert(
            "diffusion_models".to_string(),
            vec![extra_unet.display().to_string()],
        );
        // Also test root extra_model_paths `"all"` auto-discovering `diffusion_models/` and `vae/`.
        let root_shared = base.join("shared-ai-models");
        fs::create_dir_all(root_shared.join("diffusion_models")).unwrap();
        fs::create_dir_all(root_shared.join("vae")).unwrap();
        fs::write(
            root_shared.join("diffusion_models/root-unet.safetensors"),
            b"ru",
        )
        .unwrap();
        fs::write(root_shared.join("vae/root-vae.ckpt"), b"rv").unwrap();
        extra.insert("all".to_string(), vec![root_shared.display().to_string()]);
        let shared =
            SharedPythonWorker::new(plugins_dir, config_path, runtime_dir, models_dir, extra);
        assert_eq!(shared.runtime_epoch(), 0);

        let r_vae = shared
            .execute_node(
                "test.resolve",
                serde_json::json!({}),
                serde_json::json!({ "category": "vae", "rel": "sd.safetensors" }),
                None,
                |_| {},
            )
            .unwrap();
        assert!(r_vae["path"].as_str().unwrap().ends_with("sd.safetensors"));

        let epoch_after_start = shared.runtime_epoch();
        assert!(epoch_after_start >= 1);

        // Alias `unet` resolves into extra_model_paths `diffusion_models`.
        let r_unet = shared
            .execute_node(
                "test.resolve",
                serde_json::json!({}),
                serde_json::json!({ "category": "unet", "rel": "lotus-depth-d-v1-1.safetensors" }),
                None,
                |_| {},
            )
            .unwrap();
        assert!(
            r_unet["path"]
                .as_str()
                .unwrap()
                .ends_with("lotus-depth-d-v1-1.safetensors")
        );

        // Unknown category falls back to `models/custom/` matching the UI dropdown.
        let r_custom = shared
            .execute_node(
                "test.resolve",
                serde_json::json!({}),
                serde_json::json!({ "category": "unknown_cat", "rel": "fallback.bin" }),
                None,
                |_| {},
            )
            .unwrap();
        assert!(r_custom["path"].as_str().unwrap().ends_with("fallback.bin"));

        // Root extra_model_paths (`"all"`) resolves both `diffusion_models` and `vae`.
        let r_root_unet = shared
            .execute_node(
                "test.resolve",
                serde_json::json!({}),
                serde_json::json!({ "category": "diffusion_models", "rel": "root-unet.safetensors" }),
                None,
                |_| {},
            )
            .unwrap();
        assert!(
            r_root_unet["path"]
                .as_str()
                .unwrap()
                .ends_with("root-unet.safetensors")
        );
        let r_root_vae = shared
            .execute_node(
                "test.resolve",
                serde_json::json!({}),
                serde_json::json!({ "category": "vae", "rel": "root-vae.ckpt" }),
                None,
                |_| {},
            )
            .unwrap();
        assert!(
            r_root_vae["path"]
                .as_str()
                .unwrap()
                .ends_with("root-vae.ckpt")
        );
        assert!(
            shared
                .model_file_fingerprint("diffusion_models", "root-unet.safetensors")
                .is_some()
        );
        assert!(
            shared
                .model_file_fingerprint("vae", "root-vae.ckpt")
                .is_some()
        );

        // `unload_all_models` bumps epoch.
        let _ = shared.unload_all_models().unwrap();
        let epoch_after_unload = shared.runtime_epoch();
        assert!(epoch_after_unload > epoch_after_start);

        // `shutdown` bumps epoch when worker was running.
        shared.shutdown();
        assert!(shared.runtime_epoch() > epoch_after_unload);

        let _ = interp;
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn sample_model_builtin_addon_syncs_lazily_and_exposes_model_info_metadata() {
        let interp = match detect_python(None) {
            Ok(i) => i,
            Err(_) => return,
        };

        let base =
            std::env::temp_dir().join(format!("duckx-model-addon-sync-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let plugins_dir = base.join("plugins");
        let builtin_target = plugins_dir
            .join("built-in-plugins")
            .join("sample_model_addon");
        let runtime_dir = base.join("runtime");
        let models_dir = base.join("models");
        let config_path = base.join("plugins_config.json");

        fs::create_dir_all(&builtin_target).unwrap();
        fs::write(
            builtin_target.join("__init__.py"),
            r#"import duckx

duckx_info = {
    "id": "duckx.sample_model_addon",
    "name": "Sample Model Add-on",
    "version": (1, 0, 0),
    "author": "Test",
    "category": "AI",
    "description": "Synthetic add-on exercising ModelFile metadata round-trip.",
}

class SampleLoadUnet(duckx.Node):
    id = "duckx.sample.load_unet"
    title = "Sample Load UNet"
    category = "AI"
    outputs = [duckx.HandleOut("unet", tag="UNET")]

    def run(self, ctx: duckx.Context):
        return {}

class SampleLoadVae(duckx.Node):
    id = "duckx.sample.load_vae"
    title = "Sample Load VAE"
    category = "AI"
    outputs = [duckx.HandleOut("vae", tag="VAE")]

    def run(self, ctx: duckx.Context):
        return {}

class SampleDepth(duckx.Node):
    id = "duckx.sample.depth"
    title = "Sample Depth"
    category = "AI"
    inputs = [duckx.ImageIn("image")]
    outputs = [duckx.ImageOut("image")]
    params = [
        duckx.ModelFile(
            "unet",
            label="UNet",
            category="diffusion_models",
            extensions=["safetensors"],
            source_url="https://huggingface.co/example/sample-unet",
            example_files=["sample-depth.safetensors"],
            hint="Place the UNet safetensors file in models/diffusion_models/.",
        ),
        duckx.ModelFile(
            "vae",
            label="VAE",
            category="vae",
            extensions=["safetensors", "pt", "ckpt"],
            source_url="https://huggingface.co/example/sample-vae",
            example_files=["sample-vae.safetensors"],
        ),
    ]

    def run(self, ctx: duckx.Context, image: str = "", unet: str = "", vae: str = ""):
        return {"image": image}

def main(addon: duckx.Addon):
    addon.add(SampleLoadUnet, SampleLoadVae, SampleDepth)
"#,
        )
        .unwrap();
        fs::write(
            builtin_target.join("requirements.txt"),
            "torch>=2.1.0\nsafetensors>=0.4.0\n",
        )
        .unwrap();
        fs::create_dir_all(&models_dir).unwrap();

        let shared = SharedPythonWorker::new(
            plugins_dir,
            config_path,
            runtime_dir,
            models_dir,
            BTreeMap::new(),
        );
        let sync = shared.sync_now().unwrap();
        assert!(
            sync.errors.is_empty(),
            "unexpected sample_model_addon load errors: {:?}",
            sync.errors
        );
        assert!(
            sync.loaded_plugins
                .iter()
                .any(|p| p == "duckx.sample_model_addon"),
            "loaded_plugins={:?}",
            sync.loaded_plugins
        );

        let depth = sync
            .nodes
            .iter()
            .find(|n| n.type_id == "duckx.sample.depth")
            .expect("duckx.sample.depth node exported");
        assert!(
            sync.nodes
                .iter()
                .any(|n| n.type_id == "duckx.sample.load_unet")
        );
        assert!(
            sync.nodes
                .iter()
                .any(|n| n.type_id == "duckx.sample.load_vae")
        );

        // Verify `unet` ModelFile guide metadata round-trips through worker JSON schema.
        let unet_def = depth
            .param_defs
            .iter()
            .find(|d| d.key == "unet")
            .expect("unet param_def");
        match &unet_def.kind {
            duckx_core::CustomParamKind::ModelFile {
                category,
                extensions,
                source_url,
                example_files,
                hint,
            } => {
                assert_eq!(category, "diffusion_models");
                assert_eq!(extensions, &["safetensors"]);
                assert_eq!(
                    source_url.as_deref(),
                    Some("https://huggingface.co/example/sample-unet")
                );
                assert_eq!(example_files, &["sample-depth.safetensors"]);
                assert!(hint.as_deref().is_some_and(|h| !h.is_empty()));
            }
            other => panic!("expected ModelFile, got {other:?}"),
        }

        // Verify `vae` ModelFile guide metadata round-trips through worker JSON schema.
        let vae_def = depth
            .param_defs
            .iter()
            .find(|d| d.key == "vae")
            .expect("vae param_def");
        match &vae_def.kind {
            duckx_core::CustomParamKind::ModelFile {
                category,
                extensions,
                source_url,
                example_files,
                ..
            } => {
                assert_eq!(category, "vae");
                assert_eq!(extensions, &["safetensors", "pt", "ckpt"]);
                assert_eq!(
                    source_url.as_deref(),
                    Some("https://huggingface.co/example/sample-vae")
                );
                assert_eq!(example_files, &["sample-vae.safetensors"]);
            }
            other => panic!("expected ModelFile, got {other:?}"),
        }

        shared.shutdown();
        let _ = interp;
        let _ = fs::remove_dir_all(&base);
    }
}
