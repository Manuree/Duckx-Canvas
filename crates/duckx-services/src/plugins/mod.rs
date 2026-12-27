//! Python Add-on system & Out-of-Process Sidecar Worker.
//!
//! - [`manifest`]: Add-on discovery (`plugins/*.py` or `plugins/<dir>/__init__.py` with
//!   `duckx_info` and `def main(addon: duckx.Addon):`), `.py`/`.zip`/folder installer, and
//!   `PluginSchemaCache`.
//! - [`worker`]: Out-of-process Python sidecar server (`duckx_worker.py` + auto-injected `duckx`
//!   SDK), authenticated loopback HTTP/NDJSON streaming, LRU VRAM/model cache, and opaque handles.

pub mod builtin;
pub mod env;
pub mod hooks;
pub mod io_plugins;
pub mod manager;
pub mod manifest;
pub mod tool_run;
pub mod ui_schema;
pub mod worker;

pub use builtin::{
    BUILTIN_SYNC_STATE_FILE, BuiltinPluginRepo, BuiltinPluginSyncState, BuiltinSyncReport,
    BuiltinSyncSource, BuiltinUpdateCheck, DEFAULT_BUILTIN_REPO_BRANCH, DEFAULT_BUILTIN_REPO_NAME,
    DEFAULT_BUILTIN_REPO_OWNER, DEFAULT_BUILTIN_REPO_SUBDIR, check_builtin_plugins_update,
    find_local_builtin_plugins_source, load_builtin_sync_state, save_builtin_sync_state,
    seed_builtin_plugins_if_empty, sync_builtin_plugins_from_local_dir, update_builtin_plugins,
};
pub use env::{
    AddonHealthKind, AddonHealthReport, ComputeBackend, GpuProbeInfo, PackageHealthEntry,
    PackageStatus, ParsedRequirement, RuntimeHealthReport, canonicalize_pkg_name, compare_versions,
    detect_gpu_hardware, evaluate_health_from_snapshot, inspect_runtime_health,
    install_requirements, managed_venv_dir, managed_venv_python, parse_requirement,
    reinstall_torch_backend, setup_managed_venv, version_satisfies,
};
pub use hooks::{EventHookDispatcher, PendingHookDispatch};
pub use io_plugins::{
    ImportPluginResult, find_exporter_for_path, find_importer_for_path, run_exporter,
    run_exporter_direct, run_importer, run_importer_direct,
};
pub use manager::SharedPythonWorker;
pub use manifest::{
    CachedPluginSchemas, InstalledPlugin, PluginConfig, PluginError, PluginEventHookSchema,
    PluginExporterSchema, PluginImporterSchema, PluginManifest, PluginNodeSchema,
    PluginObjectSchema, PluginOrigin, PluginSchemaCache, PluginScriptSchema, PluginSource,
    PluginToolSchema, builtin_plugins_dir, compute_plugin_fingerprint, discover_default_plugins,
    discover_plugins, ensure_plugin_dirs, external_plugins_dir, install_plugin_from_path,
    parse_python_duckx_info, remove_plugin, sanitize_plugin_id,
};
pub use tool_run::{
    ToolRunOutput, normalize_capability, parse_object_render_output, parse_tool_outputs,
    parse_tool_outputs_with_commands, run_image_tool,
};
pub use ui_schema::{
    PluginContextMenuSchema, PluginKeybindingSchema, PluginModalSchema, PluginObjectBarSchema,
    PluginPanelSchema, PluginToolbarToolSchema, PluginUiExtensionBundle, PluginUiWidget,
};
pub use worker::{
    LoadedModelInfo, LoadedModelsResponse, PythonInterpreter, PythonWorker, ScriptExecResult,
    SyncPluginsResponse, UnloadModelsResponse, WorkerEvent, WorkerHealth, detect_python,
    materialize_python_runtime,
};
