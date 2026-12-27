//! Out-of-process Python Add-on Sidecar Worker client & lifecycle manager.
//!
//! Spawns `duckx_worker.py` bound strictly to `127.0.0.1:0` with a per-session bearer token,
//! streams NDJSON execution events (`progress`, `preview`, `log`, `result`, `cancelled`, `error`),
//! and manages the worker's LRU model cache and opaque handle store.

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use duckx_core::AppPaths;
use serde::{Deserialize, Serialize};

use super::manifest::{
    InstalledPlugin, PluginConfig, PluginError, PluginEventHookSchema, PluginExporterSchema,
    PluginImporterSchema, PluginNodeSchema, PluginObjectSchema, PluginScriptSchema,
    PluginToolSchema,
};

const DUCKX_SDK_PY: &str = include_str!("runtime/duckx_sdk.py");
const DUCKX_WORKER_PY: &str = include_str!("runtime/duckx_worker.py");

static JOB_SEQ: AtomicU64 = AtomicU64::new(1);

/// Resolved Python interpreter command (supports both direct binaries and `py -3` on Windows).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PythonInterpreter {
    pub executable: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prefix_args: Vec<String>,
    pub version: String,
}

impl PythonInterpreter {
    fn command(&self) -> Command {
        let mut cmd = Command::new(&self.executable);
        for arg in &self.prefix_args {
            cmd.arg(arg);
        }
        cmd
    }
}

/// Detects a usable Python 3.9+ interpreter.
///
/// Order of preference:
/// 1. Explicit `configured_path` (from `plugins_config.json` or CLI `--python`)
/// 2. Managed Duckx virtual environment (`<config_dir>/runtime/venv/...`)
/// 3. `py -3` (Windows launcher) / `python3` / `python`
pub fn detect_python(configured_path: Option<&str>) -> Result<PythonInterpreter, PluginError> {
    let mut candidates: Vec<(String, Vec<String>)> = Vec::new();
    if let Some(custom) = configured_path.map(str::trim).filter(|s| !s.is_empty()) {
        candidates.push((custom.to_string(), Vec::new()));
    } else {
        let venv_root = AppPaths::resolve()
            .config_dir()
            .join("runtime")
            .join("venv");
        #[cfg(target_os = "windows")]
        let venv_py = venv_root.join("Scripts").join("python.exe");
        #[cfg(not(target_os = "windows"))]
        let venv_py = venv_root.join("bin").join("python");
        if venv_py.is_file() {
            candidates.push((venv_py.display().to_string(), Vec::new()));
        }
        #[cfg(target_os = "windows")]
        {
            candidates.push(("python".to_string(), Vec::new()));
            candidates.push(("py".to_string(), vec!["-3".to_string()]));
            candidates.push(("python3".to_string(), Vec::new()));
        }
        #[cfg(not(target_os = "windows"))]
        {
            candidates.push(("python3".to_string(), Vec::new()));
            candidates.push(("python".to_string(), Vec::new()));
        }
    }

    let mut errors = Vec::new();
    for (exe, prefix) in candidates {
        match probe_python_candidate(&exe, &prefix) {
            Ok(interp) => return Ok(interp),
            Err(err) => errors.push(format!("{exe}: {err}")),
        }
    }

    Err(PluginError::PythonNotFound(format!(
        "Python 3.9+ is required for Duckx Python Add-ons. Tried: {}",
        errors.join("; ")
    )))
}

fn probe_python_candidate(exe: &str, prefix: &[String]) -> Result<PythonInterpreter, String> {
    let mut cmd = Command::new(exe);
    for arg in prefix {
        cmd.arg(arg);
    }
    cmd.args([
        "-c",
        "import sys; print(f'{sys.version_info.major}.{sys.version_info.minor}.{sys.version_info.micro}')",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = cmd.output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(stderr.trim().to_string());
    }
    let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let mut parts = version.split('.');
    let major: u32 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("Unexpected Python version `{version}`"))?;
    let minor: u32 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("Unexpected Python version `{version}`"))?;
    if (major, minor) < (3, 9) {
        return Err(format!("Python {version} is too old (need >= 3.9)"));
    }
    Ok(PythonInterpreter {
        executable: exe.to_string(),
        prefix_args: prefix.to_vec(),
        version,
    })
}

/// Writes the embedded `duckx` SDK package and `duckx_worker.py` into `runtime_dir` when missing
/// or outdated, returning the path to `duckx_worker.py`.
pub fn materialize_python_runtime(runtime_dir: &Path) -> Result<PathBuf, PluginError> {
    let sdk_dir = runtime_dir.join("duckx");
    fs::create_dir_all(&sdk_dir)?;
    write_if_changed(&sdk_dir.join("__init__.py"), DUCKX_SDK_PY)?;
    let worker_script = runtime_dir.join("duckx_worker.py");
    write_if_changed(&worker_script, DUCKX_WORKER_PY)?;
    Ok(worker_script)
}

fn write_if_changed(path: &Path, content: &str) -> Result<(), PluginError> {
    if let Ok(existing) = fs::read_to_string(path)
        && existing == content
    {
        return Ok(());
    }
    fs::write(path, content)?;
    Ok(())
}

/// Health snapshot reported by `GET /v1/health`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerHealth {
    pub status: String,
    pub worker_version: String,
    pub python_version: String,
    pub pid: u32,
    pub loaded_plugins: usize,
    pub loaded_models: usize,
    pub active_handles: usize,
}

/// Result of syncing enabled addons into the worker (`POST /v1/plugins/sync`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SyncPluginsResponse {
    #[serde(default)]
    pub loaded_plugins: Vec<String>,
    #[serde(default)]
    pub errors: BTreeMap<String, String>,
    #[serde(default)]
    pub nodes: Vec<PluginNodeSchema>,
    #[serde(default)]
    pub tools: Vec<PluginToolSchema>,
    #[serde(default)]
    pub objects: Vec<PluginObjectSchema>,
    #[serde(default)]
    pub scripts: Vec<PluginScriptSchema>,
    #[serde(default)]
    pub event_hooks: Vec<PluginEventHookSchema>,
    #[serde(default)]
    pub importers: Vec<PluginImporterSchema>,
    #[serde(default)]
    pub exporters: Vec<PluginExporterSchema>,
    #[serde(default)]
    pub ui: super::ui_schema::PluginUiExtensionBundle,
}

/// Output from executing a `duckx.Script`, `duckx.Tool` with commands, event hook, or UI event.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct ScriptExecResult {
    #[serde(default)]
    pub outputs: serde_json::Value,
    #[serde(default)]
    pub commands: Vec<serde_json::Value>,
}

/// One warm cached model entry reported by `GET /v1/models/loaded`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LoadedModelInfo {
    pub key: String,
    #[serde(default)]
    pub loader_kind: String,
    #[serde(default)]
    pub device: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub loaded_at: f64,
    #[serde(default)]
    pub last_used: f64,
}

/// Response from `GET /v1/models/loaded`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LoadedModelsResponse {
    #[serde(default)]
    pub models: Vec<LoadedModelInfo>,
    #[serde(default)]
    pub active_handles: usize,
}

/// Response from `POST /v1/models/unload`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnloadModelsResponse {
    #[serde(default)]
    pub evicted_models: usize,
    #[serde(default)]
    pub cleared_handles: usize,
}

/// Streaming event emitted by a running Python plugin node or tool.
#[derive(Clone, Debug, PartialEq)]
pub enum WorkerEvent {
    Progress { progress: f32, stage: String },
    Preview { path: PathBuf },
    Log { message: String },
}

#[derive(Deserialize)]
struct ReadyHandshake {
    status: String,
    port: u16,
    pid: u32,
    python: String,
    #[serde(default)]
    worker_version: String,
}

/// Handle to a running out-of-process Python Add-on Sidecar Worker.
///
/// Shuts down gracefully on `Drop` (and the worker also runs a parent-PID watchdog so it exits
/// even if the host process crashes).
pub struct PythonWorker {
    child: Child,
    port: u16,
    token: String,
    python_version: String,
    worker_version: String,
    worker_pid: u32,
    client: reqwest::blocking::Client,
    shut_down: bool,
}

impl PythonWorker {
    /// Starts a sidecar worker using standard `AppPaths` and `PluginConfig`.
    pub fn start(config: &PluginConfig, paths: &AppPaths) -> Result<Self, PluginError> {
        let interp = detect_python(config.python_path.as_deref())?;
        Self::start_with_dirs(
            &interp,
            &paths.python_runtime_dir(),
            &paths.models_dir(),
            config.max_loaded_models,
        )
    }

    /// Starts a sidecar worker with explicit runtime and models directories (ideal for tests/CLI).
    pub fn start_with_dirs(
        interp: &PythonInterpreter,
        runtime_dir: &Path,
        models_dir: &Path,
        max_loaded_models: usize,
    ) -> Result<Self, PluginError> {
        let script = materialize_python_runtime(runtime_dir)?;
        let token = generate_session_token();
        let parent_pid = std::process::id();

        let mut cmd = interp.command();
        cmd.arg("-u")
            .arg(&script)
            .arg("--token")
            .arg(&token)
            .arg("--parent-pid")
            .arg(parent_pid.to_string())
            .arg("--models-dir")
            .arg(models_dir)
            .arg("--max-loaded-models")
            .arg(max_loaded_models.max(1).to_string())
            .env("PYTHONUNBUFFERED", "1")
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| PluginError::Worker(format!("Failed to spawn Python worker: {e}")))?;

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| PluginError::Worker("Worker stdout unavailable".to_string()))?;

        // Read the single startup handshake line on a helper thread so we can enforce a timeout.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            let res = reader.read_line(&mut line).map(|_| line);
            let _ = tx.send(res);
        });

        let line = match rx.recv_timeout(Duration::from_secs(15)) {
            Ok(Ok(l)) if !l.trim().is_empty() => l,
            Ok(Ok(_)) => {
                let stderr = collect_child_stderr(&mut child);
                let _ = child.kill();
                return Err(PluginError::Worker(format!(
                    "Python worker exited before ready handshake. {stderr}"
                )));
            }
            Ok(Err(err)) => {
                let _ = child.kill();
                return Err(PluginError::Worker(format!(
                    "Failed reading worker handshake: {err}"
                )));
            }
            Err(_) => {
                let _ = child.kill();
                return Err(PluginError::Worker(
                    "Timed out waiting for Python worker startup handshake".to_string(),
                ));
            }
        };

        let handshake: ReadyHandshake = serde_json::from_str(line.trim()).map_err(|e| {
            let _ = child.kill();
            PluginError::Worker(format!("Invalid worker handshake `{}`: {e}", line.trim()))
        })?;
        if handshake.status != "ready" || handshake.port == 0 {
            let _ = child.kill();
            return Err(PluginError::Worker(format!(
                "Worker reported non-ready status: {}",
                handshake.status
            )));
        }

        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(5))
            .timeout(None)
            .build()
            .map_err(|e| PluginError::Worker(format!("Failed to build HTTP client: {e}")))?;

        Ok(Self {
            child,
            port: handshake.port,
            token,
            python_version: handshake.python,
            worker_version: handshake.worker_version,
            worker_pid: handshake.pid,
            client,
            shut_down: false,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn worker_pid(&self) -> u32 {
        self.worker_pid
    }

    pub fn python_version(&self) -> &str {
        &self.python_version
    }

    pub fn worker_version(&self) -> &str {
        &self.worker_version
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{}", self.port, path)
    }

    fn auth_header(&self) -> String {
        format!("Bearer {}", self.token)
    }

    /// Checks worker liveness and memory/plugin counts (`GET /v1/health`).
    pub fn health(&self) -> Result<WorkerHealth, PluginError> {
        let resp = self
            .client
            .get(self.url("/v1/health"))
            .header("Authorization", self.auth_header())
            .timeout(Duration::from_secs(5))
            .send()
            .map_err(|e| PluginError::Worker(format!("Health check failed: {e}")))?;
        parse_json_response(resp)
    }

    /// Loads or hot-reloads enabled plugins inside the worker and returns all registered schemas.
    pub fn sync_plugins(
        &self,
        plugins: &[InstalledPlugin],
        models_dir: &Path,
        extra_model_paths: &BTreeMap<String, Vec<String>>,
        max_loaded_models: usize,
    ) -> Result<SyncPluginsResponse, PluginError> {
        let enabled_specs: Vec<serde_json::Value> = plugins
            .iter()
            .filter(|p| p.enabled)
            .map(|p| {
                serde_json::json!({
                    "id": p.manifest.id,
                    "entry": p.source.entry_path().display().to_string(),
                })
            })
            .collect();

        let body = serde_json::json!({
            "plugins": enabled_specs,
            "models_dir": models_dir.display().to_string(),
            "extra_model_paths": extra_model_paths,
            "max_loaded_models": max_loaded_models.max(1),
        });

        let body_bytes = serde_json::to_vec(&body)
            .map_err(|e| PluginError::Worker(format!("Failed serializing sync body: {e}")))?;
        let resp = self
            .client
            .post(self.url("/v1/plugins/sync"))
            .header("Authorization", self.auth_header())
            .header("Content-Type", "application/json")
            .timeout(Duration::from_secs(60))
            .body(body_bytes)
            .send()
            .map_err(|e| PluginError::Worker(format!("Plugin sync failed: {e}")))?;
        parse_json_response(resp)
    }

    /// Executes a registered `duckx.Node` subclass by `type_id`.
    pub fn execute_node<F>(
        &self,
        type_id: &str,
        inputs: serde_json::Value,
        params: serde_json::Value,
        cancel_flag: Option<Arc<AtomicBool>>,
        on_event: F,
    ) -> Result<serde_json::Value, PluginError>
    where
        F: FnMut(WorkerEvent),
    {
        self.execute_inner("node", type_id, inputs, params, cancel_flag, on_event)
    }

    /// Executes a registered `duckx.Tool` subclass by tool ID or capability name (e.g. `"ocr"`).
    pub fn execute_tool<F>(
        &self,
        tool_or_capability: &str,
        inputs: serde_json::Value,
        params: serde_json::Value,
        cancel_flag: Option<Arc<AtomicBool>>,
        on_event: F,
    ) -> Result<serde_json::Value, PluginError>
    where
        F: FnMut(WorkerEvent),
    {
        self.execute_inner(
            "tool",
            tool_or_capability,
            inputs,
            params,
            cancel_flag,
            on_event,
        )
    }

    /// Executes a registered `duckx.Object` subclass's `render()` method by `type_id`.
    pub fn execute_object<F>(
        &self,
        type_id: &str,
        inputs: serde_json::Value,
        params: serde_json::Value,
        cancel_flag: Option<Arc<AtomicBool>>,
        on_event: F,
    ) -> Result<serde_json::Value, PluginError>
    where
        F: FnMut(WorkerEvent),
    {
        self.execute_inner("object", type_id, inputs, params, cancel_flag, on_event)
    }

    /// Executes a registered `duckx.Script` subclass with a read-only `doc_snapshot`, returning
    /// both its JSON outputs and any queued `duckx_core::Command` objects.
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

    /// Executes any plugin target with an optional `doc_snapshot`, returning both `outputs`
    /// and any `commands` accumulated via `ctx.exec(...)`.
    #[allow(clippy::too_many_arguments)]
    pub fn execute_with_doc<F>(
        &self,
        kind: &str,
        target_id: &str,
        inputs: serde_json::Value,
        params: serde_json::Value,
        doc_snapshot: Option<serde_json::Value>,
        cancel_flag: Option<Arc<AtomicBool>>,
        on_event: F,
    ) -> Result<ScriptExecResult, PluginError>
    where
        F: FnMut(WorkerEvent),
    {
        self.execute_inner_full(
            kind,
            target_id,
            inputs,
            params,
            doc_snapshot,
            cancel_flag,
            on_event,
        )
    }

    fn execute_inner<F>(
        &self,
        kind: &str,
        target_id: &str,
        inputs: serde_json::Value,
        params: serde_json::Value,
        cancel_flag: Option<Arc<AtomicBool>>,
        on_event: F,
    ) -> Result<serde_json::Value, PluginError>
    where
        F: FnMut(WorkerEvent),
    {
        self.execute_inner_full(kind, target_id, inputs, params, None, cancel_flag, on_event)
            .map(|r| r.outputs)
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_inner_full<F>(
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
        if cancel_flag
            .as_ref()
            .is_some_and(|f| f.load(Ordering::Relaxed))
        {
            return Err(PluginError::Cancelled);
        }

        let seq = JOB_SEQ.fetch_add(1, Ordering::Relaxed);
        let job_id = format!("job-{}-{seq}", std::process::id());
        let done_flag = Arc::new(AtomicBool::new(false));

        // Spawn a lightweight watcher to forward `cancel_flag` to `POST /v1/cancel`.
        if let Some(cancel) = cancel_flag {
            let done = Arc::clone(&done_flag);
            let client = self.client.clone();
            let cancel_url = self.url("/v1/cancel");
            let auth = self.auth_header();
            let jid = job_id.clone();
            std::thread::spawn(move || {
                while !done.load(Ordering::Relaxed) {
                    if cancel.load(Ordering::Relaxed) {
                        let cancel_body = serde_json::to_vec(&serde_json::json!({ "job_id": jid }))
                            .unwrap_or_default();
                        let _ = client
                            .post(&cancel_url)
                            .header("Authorization", &auth)
                            .header("Content-Type", "application/json")
                            .timeout(Duration::from_secs(3))
                            .body(cancel_body)
                            .send();
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            });
        }

        let mut payload = serde_json::json!({
            "kind": kind,
            "target_id": target_id,
            "job_id": job_id,
            "inputs": inputs,
            "params": params,
        });
        if let (Some(doc), Some(obj)) = (doc_snapshot, payload.as_object_mut()) {
            obj.insert("doc_snapshot".to_string(), doc);
        }

        let payload_bytes = serde_json::to_vec(&payload)
            .map_err(|e| PluginError::Worker(format!("Failed serializing execute payload: {e}")))?;
        let resp_res = self
            .client
            .post(self.url("/v1/execute"))
            .header("Authorization", self.auth_header())
            .header("Content-Type", "application/json")
            .body(payload_bytes)
            .send();

        let resp = match resp_res {
            Ok(r) => r,
            Err(err) => {
                done_flag.store(true, Ordering::Relaxed);
                return Err(PluginError::Worker(format!(
                    "Failed executing {kind} `{target_id}`: {err}"
                )));
            }
        };

        if !resp.status().is_success() {
            done_flag.store(true, Ordering::Relaxed);
            let status = resp.status();
            let text = resp.text().unwrap_or_default();
            return Err(PluginError::Worker(format!(
                "Worker returned HTTP {status} for {kind} `{target_id}`: {text}"
            )));
        }

        let mut reader = BufReader::new(resp);
        let mut line = String::new();
        let mut final_result: Option<Result<ScriptExecResult, PluginError>> = None;

        loop {
            line.clear();
            let n = reader.read_line(&mut line).map_err(|e| {
                done_flag.store(true, Ordering::Relaxed);
                PluginError::Worker(format!("Stream read error: {e}"))
            })?;
            if n == 0 {
                break;
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(ev) = serde_json::from_str::<serde_json::Value>(trimmed) else {
                continue;
            };
            match ev.get("event").and_then(|v| v.as_str()).unwrap_or("") {
                "progress" => {
                    let progress =
                        ev.get("progress").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                    let stage = ev
                        .get("stage")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    on_event(WorkerEvent::Progress { progress, stage });
                }
                "preview" => {
                    if let Some(p) = ev.get("path").and_then(|v| v.as_str()) {
                        on_event(WorkerEvent::Preview {
                            path: PathBuf::from(p),
                        });
                    }
                }
                "log" => {
                    if let Some(m) = ev.get("message").and_then(|v| v.as_str()) {
                        on_event(WorkerEvent::Log {
                            message: m.to_string(),
                        });
                    }
                }
                "result" => {
                    let outputs = ev
                        .get("outputs")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!({}));
                    let commands = ev
                        .get("commands")
                        .and_then(|v| v.as_array())
                        .cloned()
                        .unwrap_or_default();
                    final_result = Some(Ok(ScriptExecResult { outputs, commands }));
                }
                "cancelled" => {
                    final_result = Some(Err(PluginError::Cancelled));
                }
                "error" => {
                    let msg = ev
                        .get("message")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Unknown Python plugin error");
                    final_result = Some(Err(PluginError::Worker(msg.to_string())));
                }
                _ => {}
            }
        }

        done_flag.store(true, Ordering::Relaxed);
        final_result.unwrap_or_else(|| {
            Err(PluginError::Worker(format!(
                "Worker stream ended without a result for {kind} `{target_id}`"
            )))
        })
    }

    /// Lists models currently warm in the worker's LRU cache (`GET /v1/models/loaded`).
    pub fn loaded_models(&self) -> Result<LoadedModelsResponse, PluginError> {
        let resp = self
            .client
            .get(self.url("/v1/models/loaded"))
            .header("Authorization", self.auth_header())
            .timeout(Duration::from_secs(5))
            .send()
            .map_err(|e| PluginError::Worker(format!("Failed querying loaded models: {e}")))?;
        parse_json_response(resp)
    }

    /// Unloads one model key or all warm models & handles (`POST /v1/models/unload`).
    pub fn unload_models(
        &self,
        key: Option<&str>,
        clear_handles: bool,
    ) -> Result<UnloadModelsResponse, PluginError> {
        let body = serde_json::json!({
            "key": key,
            "clear_handles": clear_handles,
        });
        let body_bytes = serde_json::to_vec(&body)
            .map_err(|e| PluginError::Worker(format!("Failed serializing unload payload: {e}")))?;
        let resp = self
            .client
            .post(self.url("/v1/models/unload"))
            .header("Authorization", self.auth_header())
            .header("Content-Type", "application/json")
            .timeout(Duration::from_secs(10))
            .body(body_bytes)
            .send()
            .map_err(|e| PluginError::Worker(format!("Failed unloading models: {e}")))?;
        parse_json_response(resp)
    }

    /// Cleanly shuts down the sidecar worker (calls `unregister()` on all plugins and unloads models).
    pub fn shutdown(&mut self) {
        if self.shut_down {
            return;
        }
        self.shut_down = true;
        let _ = self
            .client
            .post(self.url("/v1/shutdown"))
            .header("Authorization", self.auth_header())
            .header("Content-Type", "application/json")
            .timeout(Duration::from_secs(2))
            .body("{}")
            .send();

        // Give the worker a brief window to exit cleanly before force-killing.
        for _ in 0..15 {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for PythonWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn parse_json_response<T: serde::de::DeserializeOwned>(
    resp: reqwest::blocking::Response,
) -> Result<T, PluginError> {
    let status = resp.status();
    let text = resp
        .text()
        .map_err(|e| PluginError::Worker(format!("Failed reading worker response: {e}")))?;
    if !status.is_success() {
        return Err(PluginError::Worker(format!("Worker HTTP {status}: {text}")));
    }
    serde_json::from_str(&text)
        .map_err(|e| PluginError::Worker(format!("Invalid worker JSON: {e} ({text})")))
}

fn collect_child_stderr(child: &mut Child) -> String {
    let Some(mut err) = child.stderr.take() else {
        return String::new();
    };
    let mut buf = String::new();
    let _ = std::io::Read::read_to_string(&mut err, &mut buf);
    buf.trim().to_string()
}

fn generate_session_token() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let pid = u128::from(std::process::id());
    let seq = u128::from(JOB_SEQ.fetch_add(1, Ordering::Relaxed));
    let mut s1 = (nanos as u64) ^ ((pid as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let mut s2 = ((nanos >> 64) as u64)
        ^ ((seq as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9))
        ^ 0x94D0_49BB_1331_11EB;
    s1 = splitmix64(s1);
    s2 = splitmix64(s2 ^ s1);
    format!("{s1:016x}{s2:016x}")
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::manifest::{discover_plugins, install_plugin_from_path};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "duckx-py-worker-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn sidecar_worker_runs_blender_style_addon_handles_lru_cache_progress_and_cancel() {
        let Ok(interp) = detect_python(None) else {
            // Skip cleanly on CI environments without Python 3.9+.
            return;
        };

        let root = temp_dir("e2e");
        let runtime_dir = root.join("runtime");
        let models_dir = root.join("models");
        let plugins_dir = root.join("plugins");
        let ckpt_dir = models_dir.join("checkpoints");
        fs::create_dir_all(&ckpt_dir).unwrap();
        fs::write(ckpt_dir.join("alpha.safetensors"), b"weights-alpha").unwrap();
        fs::write(ckpt_dir.join("beta.safetensors"), b"weights-beta").unwrap();

        // Author a zero-boilerplate single-file Blender-style addon!
        let addon_src = root.join("demo_ai.py");
        fs::write(
            &addon_src,
            r#"
import time
import duckx

duckx_info = {
    "id": "demo.comfy_addon",
    "name": "Demo Comfy Addon",
    "version": (1, 0, 0),
    "author": "Duckx",
    "category": "AI",
    "capabilities": ["ocr"],
}

class LoadModel(duckx.Node):
    id = "demo.load_model"
    title = "Load Demo Model"
    params = [duckx.ModelFile("ckpt", category="checkpoints", extensions=["safetensors"])]
    outputs = [duckx.HandleOut("model", tag="MODEL")]

    def run(self, ctx: duckx.Context, ckpt: str):
        ctx.progress(0.25, f"Resolving {ckpt}")
        path = ctx.resolve_model("checkpoints", ckpt)
        weights = ctx.load_cached(
            f"ckpt:{ckpt}",
            lambda: {"name": ckpt, "data": path.read_text(encoding="utf-8")},
            loader_kind="safetensors",
            device="cpu",
            size_bytes=path.stat().st_size,
        )
        ctx.progress(1.0, "Loaded")
        return {"model": ctx.put_handle("MODEL", weights)}

class InspectModel(duckx.Node):
    id = "demo.inspect_model"
    title = "Inspect Model"
    inputs = [duckx.HandleIn("model", tag="MODEL")]
    outputs = [duckx.TextOut("summary")]

    def run(self, ctx: duckx.Context, model: str):
        obj = ctx.get_handle(model, expected_tag="MODEL")
        return {"summary": f"{obj['name']}:{obj['data']}"}

class SlowJob(duckx.Node):
    id = "demo.slow_job"
    title = "Slow Job"
    outputs = [duckx.TextOut("done")]

    def run(self, ctx: duckx.Context):
        for i in range(40):
            ctx.progress(i / 40.0, f"Step {i}")
            time.sleep(0.05)
        return {"done": "ok"}

class DemoOcr(duckx.Tool):
    id = "demo.ocr"
    capability = "ocr"

    def run(self, ctx: duckx.Context, image_path: str = "", mode: str = "plain", model: str = ""):
        ctx.progress(0.5, "Demo OCR")
        return {"text": f"OCR({mode},{model}):{image_path}"}

def main(addon: duckx.Addon):
    addon.add(LoadModel, InspectModel, SlowJob, DemoOcr)
"#,
        )
        .unwrap();

        let mut cfg = PluginConfig {
            max_loaded_models: 1,
            ..PluginConfig::default()
        };
        install_plugin_from_path(&addon_src, &plugins_dir, &mut cfg).unwrap();
        let installed = discover_plugins(&plugins_dir, &cfg);
        assert_eq!(installed.len(), 1);

        let mut worker = PythonWorker::start_with_dirs(&interp, &runtime_dir, &models_dir, 1)
            .expect("worker starts");
        let health = worker.health().unwrap();
        assert_eq!(health.status, "ok");

        // Sync plugins and verify introspected node & tool schemas.
        let sync = worker
            .sync_plugins(&installed, &models_dir, &BTreeMap::new(), 1)
            .unwrap();
        assert!(sync.errors.is_empty(), "sync errors: {:?}", sync.errors);
        assert_eq!(sync.loaded_plugins, vec!["demo.comfy_addon"]);
        assert_eq!(sync.nodes.len(), 3);
        assert_eq!(sync.tools.len(), 1);
        assert_eq!(sync.tools[0].capability, "ocr");

        // Execute LoadModel -> InspectModel passing opaque MODEL handle!
        let mut events = Vec::new();
        let load_out = worker
            .execute_node(
                "demo.load_model",
                serde_json::json!({}),
                serde_json::json!({ "ckpt": "alpha.safetensors" }),
                None,
                |ev| events.push(ev),
            )
            .unwrap();
        assert!(
            events
                .iter()
                .any(|e| matches!(e, WorkerEvent::Progress { .. }))
        );
        let handle_id = load_out["model"].as_str().unwrap().to_string();
        assert!(handle_id.starts_with("handle:MODEL:"));

        let inspect_out = worker
            .execute_node(
                "demo.inspect_model",
                serde_json::json!({ "model": handle_id }),
                serde_json::json!({}),
                None,
                |_| {},
            )
            .unwrap();
        assert_eq!(inspect_out["summary"], "alpha.safetensors:weights-alpha");

        // LRU eviction check: max_loaded_models = 1, loading beta evicts alpha!
        worker
            .execute_node(
                "demo.load_model",
                serde_json::json!({}),
                serde_json::json!({ "ckpt": "beta.safetensors" }),
                None,
                |_| {},
            )
            .unwrap();
        let loaded = worker.loaded_models().unwrap();
        assert_eq!(loaded.models.len(), 1);
        assert_eq!(loaded.models[0].key, "ckpt:beta.safetensors");

        // Explicit unload clears cache & handles.
        let unloaded = worker.unload_models(None, true).unwrap();
        assert_eq!(unloaded.evicted_models, 1);
        assert!(unloaded.cleared_handles >= 2);
        assert_eq!(worker.loaded_models().unwrap().models.len(), 0);

        // Execute OCR tool capability.
        let ocr_out = worker
            .execute_tool(
                "ocr",
                serde_json::json!({ "image_path": "sample.png" }),
                serde_json::json!({ "mode": "markdown", "model": "paddle.onnx" }),
                None,
                |_| {},
            )
            .unwrap();
        assert_eq!(ocr_out["text"], "OCR(markdown,paddle.onnx):sample.png");

        // Cooperative cancellation check!
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_trigger = Arc::clone(&cancel);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(120));
            cancel_trigger.store(true, Ordering::Relaxed);
        });
        let cancel_res = worker.execute_node(
            "demo.slow_job",
            serde_json::json!({}),
            serde_json::json!({}),
            Some(cancel),
            |_| {},
        );
        assert!(matches!(cancel_res, Err(PluginError::Cancelled)));

        worker.shutdown();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sidecar_worker_runs_class_based_addon_and_standalone_app_cli() {
        let Ok(interp) = detect_python(None) else {
            return;
        };

        let root = temp_dir("class_addon");
        let runtime_dir = root.join("runtime");
        let models_dir = root.join("models");
        let plugins_dir = root.join("plugins");
        fs::create_dir_all(&models_dir).unwrap();

        let addon_src = root.join("class_demo.py");
        fs::write(
            &addon_src,
            r#"
import duckx

duckx_info = {
    "id": "demo.class_addon",
    "name": "Class Demo Addon",
    "version": (1, 0, 0),
    "author": "Duckx",
    "category": "Examples",
}

class EchoNode(duckx.Node):
    id = "demo.class.echo"
    title = "Echo Node"
    inputs = [duckx.TextIn("text")]
    outputs = [duckx.TextOut("text")]
    params = [duckx.String("prefix", label="Prefix", default="Hi: ")]

    def run(self, ctx: duckx.Context, text: str = "", prefix: str = "Hi: "):
        ctx.progress(0.5, "echoing")
        return {"text": f"{prefix}{text}"}

class GreetTool(duckx.Tool):
    id = "demo.class.greet"
    capability = "greeting"
    title = "Greet Tool"

    def run(self, ctx: duckx.Context, name: str = "Duckx"):
        return {"message": f"Hello, {name}!"}

class DemoCard(duckx.Object):
    id = "demo.class.card"
    title = "Demo Card"
    default_size = (300, 150)
    params = [duckx.String("label", default="Card")]

    def render(self, ctx: duckx.Context, label: str = "Card"):
        pass

def main(addon: duckx.Addon):
    addon.add(EchoNode, GreetTool, DemoCard)

if __name__ == "__main__":
    raise SystemExit(duckx.app(main))
"#,
        )
        .unwrap();

        let mut cfg = PluginConfig::default();
        install_plugin_from_path(&addon_src, &plugins_dir, &mut cfg).unwrap();
        let installed = discover_plugins(&plugins_dir, &cfg);

        let mut worker = PythonWorker::start_with_dirs(&interp, &runtime_dir, &models_dir, 1)
            .expect("worker starts");
        let sync = worker
            .sync_plugins(&installed, &models_dir, &BTreeMap::new(), 1)
            .unwrap();
        assert!(sync.errors.is_empty(), "sync errors: {:?}", sync.errors);
        assert_eq!(sync.loaded_plugins, vec!["demo.class_addon"]);
        assert_eq!(sync.nodes.len(), 1);
        assert_eq!(sync.tools.len(), 1);
        assert_eq!(sync.objects.len(), 1);
        assert_eq!(sync.objects[0].type_id, "demo.class.card");

        let node_out = worker
            .execute_node(
                "demo.class.echo",
                serde_json::json!({ "text": "World" }),
                serde_json::json!({ "prefix": "Yo " }),
                None,
                |_| {},
            )
            .unwrap();
        assert_eq!(node_out["text"], "Yo World");

        let tool_out = worker
            .execute_tool(
                "demo.class.greet",
                serde_json::json!({}),
                serde_json::json!({ "name": "Canvas" }),
                None,
                |_| {},
            )
            .unwrap();
        assert_eq!(tool_out["message"], "Hello, Canvas!");

        worker.shutdown();

        // Standalone Flet-style `if __name__ == "__main__": duckx.app(main)` smoke check.
        let mut json_cmd = interp.command();
        json_cmd
            .env("PYTHONPATH", &runtime_dir)
            .arg(&addon_src)
            .arg("--json");
        let json_out = json_cmd.output().expect("run standalone --json");
        assert!(
            json_out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&json_out.stderr)
        );
        let parsed: serde_json::Value =
            serde_json::from_slice(&json_out.stdout).expect("valid standalone json");
        assert_eq!(parsed["id"], "demo.class_addon");
        assert_eq!(parsed["nodes"].as_array().unwrap().len(), 1);
        assert_eq!(parsed["tools"].as_array().unwrap().len(), 1);
        assert_eq!(parsed["objects"].as_array().unwrap().len(), 1);

        let mut run_cmd = interp.command();
        run_cmd
            .env("PYTHONPATH", &runtime_dir)
            .arg(&addon_src)
            .args([
                "--run",
                "demo.class.echo",
                "--inputs",
                r#"{"text":"Standalone"}"#,
                "--params",
                r#"{"prefix":"OK: "}"#,
            ]);
        let run_out = run_cmd.output().expect("run standalone --run");
        assert!(
            run_out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&run_out.stderr)
        );
        let run_parsed: serde_json::Value =
            serde_json::from_slice(&run_out.stdout).expect("valid standalone run json");
        assert_eq!(run_parsed["text"], "OK: Standalone");

        let _ = fs::remove_dir_all(&root);
    }
}
