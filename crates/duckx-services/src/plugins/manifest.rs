//! Python Add-on manifest, discovery, config, schema cache, and disk installer.
//!
//! An addon can be either:
//! - A **single `.py` file** (`plugins/my_addon.py`) declaring `duckx_info = { ... }` and
//!   `def main(addon: duckx.Addon):`, or
//! - A **folder package** (`plugins/my_addon/`) containing `__init__.py` (and optional
//!   `requirements.txt`).
//!
//! Installing from disk accepts `.py`, `.zip` (with automatic single-root unwrapping and Zip Slip
//! protection), or an unpacked directory.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use duckx_core::{AppPaths, CustomNodeData, CustomNodeParamDef, SocketDef};
use serde::{Deserialize, Serialize};

/// Errors returned by plugin discovery, installation, or runtime execution.
#[derive(Debug)]
pub enum PluginError {
    InvalidAddon(String),
    NotFound(String),
    Io(String),
    PythonNotFound(String),
    Worker(String),
    Cancelled,
}

impl std::fmt::Display for PluginError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidAddon(msg) => write!(f, "Invalid plugin addon: {msg}"),
            Self::NotFound(msg) => write!(f, "Plugin not found: {msg}"),
            Self::Io(msg) => write!(f, "Plugin I/O error: {msg}"),
            Self::PythonNotFound(msg) => write!(f, "Python interpreter not found: {msg}"),
            Self::Worker(msg) => write!(f, "Python plugin worker error: {msg}"),
            Self::Cancelled => write!(f, "Plugin execution cancelled"),
        }
    }
}

impl std::error::Error for PluginError {}

impl From<std::io::Error> for PluginError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}

/// Persistent plugin manager configuration stored in `plugins_config.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginConfig {
    /// Per-addon enabled state (`plugin_id -> enabled`). Missing entries default to `true`.
    #[serde(default)]
    pub enabled: BTreeMap<String, bool>,
    /// Optional explicit Python interpreter path (e.g. a venv `python.exe` / `python3`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub python_path: Option<String>,
    /// Maximum number of warm models kept in the Python worker LRU cache.
    #[serde(default = "default_max_loaded_models")]
    pub max_loaded_models: usize,
}

fn default_max_loaded_models() -> usize {
    2
}

impl Default for PluginConfig {
    fn default() -> Self {
        Self {
            enabled: BTreeMap::new(),
            python_path: None,
            max_loaded_models: default_max_loaded_models(),
        }
    }
}

impl PluginConfig {
    pub fn load() -> Self {
        Self::load_from(&AppPaths::resolve().plugins_config_path())
    }

    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), PluginError> {
        self.save_to(&AppPaths::resolve().plugins_config_path())
    }

    pub fn save_to(&self, path: &Path) -> Result<(), PluginError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let body = serde_json::to_string_pretty(self)
            .map_err(|e| PluginError::Io(format!("Failed to serialize plugin config: {e}")))?;
        fs::write(path, body)?;
        Ok(())
    }

    pub fn is_enabled(&self, plugin_id: &str) -> bool {
        self.enabled.get(plugin_id).copied().unwrap_or(true)
    }

    pub fn set_enabled(&mut self, plugin_id: &str, enabled: bool) {
        self.enabled.insert(plugin_id.to_string(), enabled);
    }
}

/// Declarative node schema exported by a Python addon (`duckx.Node`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginNodeSchema {
    /// Globally unique node type ID (e.g. `"comfy.checkpoint_loader"`).
    pub type_id: String,
    /// Display title shown in Place Search (`Shift+A`) and on the `NodeCard` header.
    pub title: String,
    /// Menu category (e.g. `"AI"`, `"OCR"`, `"Upscale"`). Supports `/` separators for nested
    /// Add-ons submenus (e.g. `"AI/Upscale"`, `"Examples/Color"`).
    #[serde(default = "default_plugin_category")]
    pub category: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub sockets: Vec<SocketDef>,
    #[serde(default)]
    pub param_defs: Vec<CustomNodeParamDef>,
    #[serde(default)]
    pub default_params: serde_json::Value,
    /// Owning addon ID (filled during discovery/sync).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plugin_id: String,
}

fn default_plugin_category() -> String {
    "AI".to_string()
}

fn default_schema_version() -> u32 {
    1
}

impl PluginNodeSchema {
    /// Converts this plugin node descriptor into a `duckx_core::CustomNodeData` template ready
    /// to place on the canvas.
    pub fn to_custom_node_data(&self) -> CustomNodeData {
        self.to_custom_node_data_with_plugin("")
    }

    /// Converts this plugin node descriptor into a `duckx_core::CustomNodeData` template and
    /// records the owning add-on display name for fault/missing-addon UI.
    pub fn to_custom_node_data_with_plugin(&self, plugin_name: &str) -> CustomNodeData {
        let mut params = match &self.default_params {
            serde_json::Value::Object(map) => map.clone(),
            _ => serde_json::Map::new(),
        };
        for def in &self.param_defs {
            if !params.contains_key(&def.key) && !def.default.is_null() {
                params.insert(def.key.clone(), def.default.clone());
            }
        }
        CustomNodeData {
            type_id: self.type_id.clone(),
            plugin_id: self.plugin_id.clone(),
            plugin_name: plugin_name.to_string(),
            title: if self.title.trim().is_empty() {
                self.type_id.clone()
            } else {
                self.title.clone()
            },
            schema_version: self.schema_version.max(1),
            sockets: self.sockets.clone(),
            param_defs: self.param_defs.clone(),
            params: serde_json::Value::Object(params),
        }
    }
}

/// Tool capability descriptor exported by a Python addon (`duckx.Tool`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginToolSchema {
    /// Tool identifier (e.g. `"my_ocr.paddle_ocr"`).
    pub id: String,
    /// Capability slot (e.g. `"ocr"`, `"remove_bg"`, `"upscale"`).
    pub capability: String,
    #[serde(default)]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plugin_id: String,
}

/// Preview/future Canvas Object descriptor exported by a Python addon (`duckx.Object`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginObjectSchema {
    pub type_id: String,
    pub title: String,
    #[serde(default = "default_object_category")]
    pub category: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default = "default_object_size")]
    pub default_size: [f32; 2],
    #[serde(default)]
    pub param_defs: Vec<CustomNodeParamDef>,
    #[serde(default)]
    pub default_params: serde_json::Value,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plugin_id: String,
    #[serde(default = "default_true")]
    pub experimental: bool,
}

impl PluginObjectSchema {
    /// Converts this schema into a placeable [`duckx_core::PluginObject`] with default size/params.
    pub fn to_plugin_object(&self, plugin_name: &str) -> duckx_core::PluginObject {
        let mut params = match &self.default_params {
            serde_json::Value::Object(map) => map.clone(),
            _ => serde_json::Map::new(),
        };
        for def in &self.param_defs {
            if !params.contains_key(&def.key) && !def.default.is_null() {
                params.insert(def.key.clone(), def.default.clone());
            }
        }
        let mut obj = duckx_core::PluginObject::new(
            self.type_id.clone(),
            if self.title.trim().is_empty() {
                self.type_id.clone()
            } else {
                self.title.clone()
            },
        );
        obj.plugin_id = self.plugin_id.clone();
        obj.plugin_name = plugin_name.to_string();
        obj.set_frame_size(self.default_size[0], self.default_size[1]);
        obj.param_defs = self.param_defs.clone();
        obj.params = serde_json::Value::Object(params);
        obj
    }
}

fn default_object_category() -> String {
    "Custom".to_string()
}

fn default_object_size() -> [f32; 2] {
    [240.0, 120.0]
}

/// Scripting action descriptor exported by a Python addon (`duckx.Script`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginScriptSchema {
    pub id: String,
    pub title: String,
    #[serde(default = "default_script_category")]
    pub category: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default)]
    pub needs_selection: bool,
    #[serde(default = "default_true")]
    pub full_snapshot: bool,
    #[serde(default)]
    pub param_defs: Vec<CustomNodeParamDef>,
    #[serde(default)]
    pub default_params: serde_json::Value,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plugin_id: String,
}

/// Event hook subscription exported by a Python addon (`addon.on_event(...)`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginEventHookSchema {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plugin_id: String,
    /// Subscribed event kinds (`"committed"`, `"undone"`, `"redone"`, `"selection_changed"`,
    /// `"document_replaced"`, or `"*"`).
    #[serde(default)]
    pub events: Vec<String>,
    #[serde(default = "default_hook_debounce_ms")]
    pub debounce_ms: u32,
}

fn default_hook_debounce_ms() -> u32 {
    150
}

impl PluginEventHookSchema {
    pub fn matches(&self, event_kind: &str) -> bool {
        let needle = event_kind.trim().to_ascii_lowercase();
        self.events.iter().any(|e| {
            let pat = e.trim().to_ascii_lowercase();
            pat == "*" || pat == "all" || pat == needle
        })
    }
}

/// Custom file format importer descriptor exported by a Python addon (`duckx.Importer`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginImporterSchema {
    pub id: String,
    pub title: String,
    /// Lowercase dotless extensions (e.g. `["psd", "ora"]`).
    #[serde(default)]
    pub extensions: Vec<String>,
    #[serde(default)]
    pub mime_types: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default)]
    pub param_defs: Vec<CustomNodeParamDef>,
    #[serde(default)]
    pub default_params: serde_json::Value,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plugin_id: String,
}

impl PluginImporterSchema {
    pub fn matches_extension(&self, ext: &str) -> bool {
        let needle = ext.trim().trim_start_matches('.').to_ascii_lowercase();
        !needle.is_empty()
            && self
                .extensions
                .iter()
                .any(|e| e.trim().trim_start_matches('.').eq_ignore_ascii_case(&needle))
    }
}

/// Custom file format exporter descriptor exported by a Python addon (`duckx.Exporter`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginExporterSchema {
    pub id: String,
    pub title: String,
    /// Lowercase dotless extensions (e.g. `["kra", "dxtxt"]`).
    #[serde(default)]
    pub extensions: Vec<String>,
    #[serde(default)]
    pub mime_types: Vec<String>,
    /// `"document"`, `"selection"`, or `"image"`.
    #[serde(default = "default_exporter_scope")]
    pub scope: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default)]
    pub param_defs: Vec<CustomNodeParamDef>,
    #[serde(default)]
    pub default_params: serde_json::Value,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plugin_id: String,
}

fn default_exporter_scope() -> String {
    "document".to_string()
}

impl PluginExporterSchema {
    pub fn matches_extension(&self, ext: &str) -> bool {
        let needle = ext.trim().trim_start_matches('.').to_ascii_lowercase();
        !needle.is_empty()
            && self
                .extensions
                .iter()
                .any(|e| e.trim().trim_start_matches('.').eq_ignore_ascii_case(&needle))
    }
}

fn default_script_category() -> String {
    "Scripts".to_string()
}

fn default_true() -> bool {
    true
}

const CURRENT_SCHEMA_CACHE_VERSION: u32 = 1;

/// Cached introspected schemas for one installed plugin, keyed by a deterministic file fingerprint.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct CachedPluginSchemas {
    pub fingerprint: String,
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

/// Persistent schema cache stored in `plugins_schema_cache.json` so `Shift+A` and Settings list
/// Python-declared nodes/tools without starting the Python worker on every app launch.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginSchemaCache {
    #[serde(default = "default_schema_cache_version")]
    pub version: u32,
    #[serde(default)]
    pub entries: BTreeMap<String, CachedPluginSchemas>,
}

fn default_schema_cache_version() -> u32 {
    CURRENT_SCHEMA_CACHE_VERSION
}

impl Default for PluginSchemaCache {
    fn default() -> Self {
        Self {
            version: CURRENT_SCHEMA_CACHE_VERSION,
            entries: BTreeMap::new(),
        }
    }
}

impl PluginSchemaCache {
    pub fn load() -> Self {
        Self::load_from(&AppPaths::resolve().plugins_schema_cache_path())
    }

    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        let Ok(parsed) = serde_json::from_str::<Self>(&raw) else {
            return Self::default();
        };
        if parsed.version != CURRENT_SCHEMA_CACHE_VERSION {
            return Self::default();
        }
        parsed
    }

    pub fn save(&self) -> Result<(), PluginError> {
        self.save_to(&AppPaths::resolve().plugins_schema_cache_path())
    }

    pub fn save_to(&self, path: &Path) -> Result<(), PluginError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let body = serde_json::to_string_pretty(self).map_err(|e| {
            PluginError::Io(format!("Failed to serialize plugin schema cache: {e}"))
        })?;
        fs::write(path, body)?;
        Ok(())
    }

    /// Returns `true` when any enabled plugin has no cached schema or its files changed on disk.
    pub fn needs_sync(&self, plugins: &[InstalledPlugin]) -> bool {
        plugins.iter().any(|p| {
            if !p.enabled {
                return false;
            }
            let fp = compute_plugin_fingerprint(&p.source);
            self.find_entry(&p.manifest.id)
                .is_none_or(|entry| entry.fingerprint != fp)
        })
    }

    /// Updates cached schemas from a worker sync response and prunes uninstalled plugins.
    pub fn apply_sync(
        &mut self,
        plugins: &[InstalledPlugin],
        nodes: &[PluginNodeSchema],
        tools: &[PluginToolSchema],
        objects: &[PluginObjectSchema],
        errors: &BTreeMap<String, String>,
    ) {
        self.apply_sync_full(plugins, nodes, tools, objects, &[], errors);
    }

    /// Updates cached schemas including scripts and newer plugin extension descriptors.
    pub fn apply_sync_full(
        &mut self,
        plugins: &[InstalledPlugin],
        nodes: &[PluginNodeSchema],
        tools: &[PluginToolSchema],
        objects: &[PluginObjectSchema],
        scripts: &[PluginScriptSchema],
        errors: &BTreeMap<String, String>,
    ) {
        self.apply_sync_response(plugins, nodes, tools, objects, scripts, &[], errors);
    }

    /// Updates cached schemas from all known extension collections returned by `/v1/plugins/sync`.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_sync_response(
        &mut self,
        plugins: &[InstalledPlugin],
        nodes: &[PluginNodeSchema],
        tools: &[PluginToolSchema],
        objects: &[PluginObjectSchema],
        scripts: &[PluginScriptSchema],
        event_hooks: &[PluginEventHookSchema],
        errors: &BTreeMap<String, String>,
    ) {
        self.apply_sync_all(
            plugins,
            nodes,
            tools,
            objects,
            scripts,
            event_hooks,
            &[],
            &[],
            errors,
        );
    }

    /// Updates cached schemas from every extension collection returned by `/v1/plugins/sync`.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_sync_all(
        &mut self,
        plugins: &[InstalledPlugin],
        nodes: &[PluginNodeSchema],
        tools: &[PluginToolSchema],
        objects: &[PluginObjectSchema],
        scripts: &[PluginScriptSchema],
        event_hooks: &[PluginEventHookSchema],
        importers: &[PluginImporterSchema],
        exporters: &[PluginExporterSchema],
        errors: &BTreeMap<String, String>,
    ) {
        self.apply_sync_complete(
            plugins,
            nodes,
            tools,
            objects,
            scripts,
            event_hooks,
            importers,
            exporters,
            &super::ui_schema::PluginUiExtensionBundle::default(),
            errors,
        );
    }

    /// Updates cached schemas from every extension collection including declarative UI extensions.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_sync_complete(
        &mut self,
        plugins: &[InstalledPlugin],
        nodes: &[PluginNodeSchema],
        tools: &[PluginToolSchema],
        objects: &[PluginObjectSchema],
        scripts: &[PluginScriptSchema],
        event_hooks: &[PluginEventHookSchema],
        importers: &[PluginImporterSchema],
        exporters: &[PluginExporterSchema],
        ui: &super::ui_schema::PluginUiExtensionBundle,
        errors: &BTreeMap<String, String>,
    ) {
        self.entries.retain(|id, _| {
            plugins
                .iter()
                .any(|p| p.manifest.id.eq_ignore_ascii_case(id))
        });

        for plugin in plugins {
            if !plugin.enabled {
                continue;
            }
            let pid = &plugin.manifest.id;
            if errors.keys().any(|k| k.eq_ignore_ascii_case(pid)) {
                continue;
            }
            let matched_nodes: Vec<PluginNodeSchema> = nodes
                .iter()
                .filter(|n| n.plugin_id.eq_ignore_ascii_case(pid))
                .cloned()
                .collect();
            let matched_tools: Vec<PluginToolSchema> = tools
                .iter()
                .filter(|t| t.plugin_id.eq_ignore_ascii_case(pid))
                .cloned()
                .collect();
            let matched_objects: Vec<PluginObjectSchema> = objects
                .iter()
                .filter(|o| o.plugin_id.eq_ignore_ascii_case(pid))
                .cloned()
                .collect();
            let matched_scripts: Vec<PluginScriptSchema> = scripts
                .iter()
                .filter(|s| s.plugin_id.eq_ignore_ascii_case(pid))
                .cloned()
                .collect();
            let matched_hooks: Vec<PluginEventHookSchema> = event_hooks
                .iter()
                .filter(|h| h.plugin_id.eq_ignore_ascii_case(pid))
                .cloned()
                .collect();
            let matched_importers: Vec<PluginImporterSchema> = importers
                .iter()
                .filter(|i| i.plugin_id.eq_ignore_ascii_case(pid))
                .cloned()
                .collect();
            let matched_exporters: Vec<PluginExporterSchema> = exporters
                .iter()
                .filter(|e| e.plugin_id.eq_ignore_ascii_case(pid))
                .cloned()
                .collect();
            let matched_ui = ui.filter_for_plugin(pid);

            self.entries.insert(
                pid.clone(),
                CachedPluginSchemas {
                    fingerprint: compute_plugin_fingerprint(&plugin.source),
                    nodes: matched_nodes,
                    tools: matched_tools,
                    objects: matched_objects,
                    scripts: matched_scripts,
                    event_hooks: matched_hooks,
                    importers: matched_importers,
                    exporters: matched_exporters,
                    ui: matched_ui,
                },
            );
        }
    }

    pub fn collect_enabled_ui(
        &self,
        plugins: &[InstalledPlugin],
    ) -> super::ui_schema::PluginUiExtensionBundle {
        let mut out = super::ui_schema::PluginUiExtensionBundle::default();
        for plugin in plugins {
            if !plugin.enabled {
                continue;
            }
            if let Some(entry) = self.find_entry(&plugin.manifest.id) {
                out.extend(&entry.ui);
            }
        }
        out
    }

    pub fn collect_enabled_importers(
        &self,
        plugins: &[InstalledPlugin],
    ) -> Vec<PluginImporterSchema> {
        let mut out = Vec::new();
        for plugin in plugins {
            if !plugin.enabled {
                continue;
            }
            if let Some(entry) = self.find_entry(&plugin.manifest.id) {
                for imp in &entry.importers {
                    let mut copy = imp.clone();
                    if copy.plugin_id.is_empty() {
                        copy.plugin_id = plugin.manifest.id.clone();
                    }
                    out.push(copy);
                }
            }
        }
        out
    }

    pub fn collect_enabled_exporters(
        &self,
        plugins: &[InstalledPlugin],
    ) -> Vec<PluginExporterSchema> {
        let mut out = Vec::new();
        for plugin in plugins {
            if !plugin.enabled {
                continue;
            }
            if let Some(entry) = self.find_entry(&plugin.manifest.id) {
                for exp in &entry.exporters {
                    let mut copy = exp.clone();
                    if copy.plugin_id.is_empty() {
                        copy.plugin_id = plugin.manifest.id.clone();
                    }
                    out.push(copy);
                }
            }
        }
        out
    }

    /// Collects all enabled plugin event hook subscriptions.
    pub fn collect_enabled_event_hooks(
        &self,
        plugins: &[InstalledPlugin],
    ) -> Vec<PluginEventHookSchema> {
        let mut out = Vec::new();
        for plugin in plugins {
            if !plugin.enabled {
                continue;
            }
            if let Some(entry) = self.find_entry(&plugin.manifest.id) {
                for hook in &entry.event_hooks {
                    let mut copy = hook.clone();
                    if copy.plugin_id.is_empty() {
                        copy.plugin_id = plugin.manifest.id.clone();
                    }
                    out.push(copy);
                }
            }
        }
        out
    }

    /// Collects all enabled plugin script schemas.
    pub fn collect_enabled_scripts(&self, plugins: &[InstalledPlugin]) -> Vec<PluginScriptSchema> {
        let mut out = Vec::new();
        for plugin in plugins {
            if !plugin.enabled {
                continue;
            }
            out.extend(self.plugin_scripts_for(plugin));
        }
        out
    }

    /// Returns cached script schemas for a single plugin.
    pub fn plugin_scripts_for(&self, plugin: &InstalledPlugin) -> Vec<PluginScriptSchema> {
        let mut out = Vec::new();
        if let Some(entry) = self.find_entry(&plugin.manifest.id) {
            for script in &entry.scripts {
                let mut copy = script.clone();
                if copy.plugin_id.is_empty() {
                    copy.plugin_id = plugin.manifest.id.clone();
                }
                out.push(copy);
            }
        }
        out
    }

    /// Removes cached schemas for an uninstalled plugin (case-insensitive ID match).
    pub fn remove_plugin(&mut self, plugin_id: &str) {
        self.entries
            .retain(|k, _| !k.eq_ignore_ascii_case(plugin_id));
    }

    /// Collects all enabled plugin node schemas (cached worker schemas merged with static manifest nodes).
    pub fn collect_enabled_nodes(&self, plugins: &[InstalledPlugin]) -> Vec<PluginNodeSchema> {
        let mut out = Vec::new();
        for plugin in plugins {
            if !plugin.enabled {
                continue;
            }
            out.extend(self.plugin_nodes_for(plugin));
        }
        out
    }

    /// Returns cached node schemas for a single plugin.
    pub fn plugin_nodes_for(&self, plugin: &InstalledPlugin) -> Vec<PluginNodeSchema> {
        let mut out = Vec::new();
        if let Some(entry) = self.find_entry(&plugin.manifest.id) {
            for node in &entry.nodes {
                let mut copy = node.clone();
                if copy.plugin_id.is_empty() {
                    copy.plugin_id = plugin.manifest.id.clone();
                }
                out.push(copy);
            }
        }
        out
    }

    /// Returns cached tool schemas for a single plugin.
    pub fn plugin_tools_for(&self, plugin: &InstalledPlugin) -> Vec<PluginToolSchema> {
        let mut out = Vec::new();
        if let Some(entry) = self.find_entry(&plugin.manifest.id) {
            for tool in &entry.tools {
                let mut copy = tool.clone();
                if copy.plugin_id.is_empty() {
                    copy.plugin_id = plugin.manifest.id.clone();
                }
                out.push(copy);
            }
        }
        out
    }

    /// Collects all enabled plugin object schemas (`duckx.Object`).
    pub fn collect_enabled_objects(&self, plugins: &[InstalledPlugin]) -> Vec<PluginObjectSchema> {
        let mut out = Vec::new();
        for plugin in plugins {
            if !plugin.enabled {
                continue;
            }
            out.extend(self.plugin_objects_for(plugin));
        }
        out
    }

    /// Returns cached object schemas for a single plugin.
    pub fn plugin_objects_for(&self, plugin: &InstalledPlugin) -> Vec<PluginObjectSchema> {
        let mut out = Vec::new();
        if let Some(entry) = self.find_entry(&plugin.manifest.id) {
            for obj in &entry.objects {
                let mut copy = obj.clone();
                if copy.plugin_id.is_empty() {
                    copy.plugin_id = plugin.manifest.id.clone();
                }
                out.push(copy);
            }
        }
        out
    }

    fn find_entry(&self, plugin_id: &str) -> Option<&CachedPluginSchemas> {
        self.entries
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(plugin_id))
            .map(|(_, v)| v)
    }
}

/// Computes a deterministic 64-bit FNV-1a fingerprint over a plugin's source files (path, size, mtime).
pub fn compute_plugin_fingerprint(source: &PluginSource) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    match source {
        PluginSource::SingleFile { entry } => {
            hash_file_meta(&mut hash, entry, entry);
        }
        PluginSource::Directory { root, .. } => {
            let mut files = Vec::new();
            collect_fingerprint_files(root, root, &mut files);
            files.sort_by(|a, b| a.0.cmp(&b.0));
            for (rel, full) in files {
                fnv1a_update(&mut hash, rel.as_bytes());
                fnv1a_update(&mut hash, &[0]);
                hash_file_meta(&mut hash, root, &full);
            }
        }
    }
    format!("{hash:016x}")
}

fn collect_fingerprint_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if matches!(name, "__pycache__" | ".git" | ".venv" | "venv") {
            continue;
        }
        if path.is_dir() {
            collect_fingerprint_files(root, &path, out);
        } else if path.is_file() {
            let is_relevant = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("py"));
            if is_relevant {
                let rel = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((rel, path));
            }
        }
    }
}

fn hash_file_meta(hash: &mut u64, base: &Path, path: &Path) {
    let label = path
        .strip_prefix(base)
        .unwrap_or(path)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    fnv1a_update(hash, label.as_bytes());
    if let Ok(meta) = fs::metadata(path) {
        fnv1a_update(hash, &meta.len().to_le_bytes());
        let nanos = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        fnv1a_update(hash, &nanos.to_le_bytes());
    }
}

fn fnv1a_update(hash: &mut u64, bytes: &[u8]) {
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
    for &b in bytes {
        *hash ^= u64::from(b);
        *hash = hash.wrapping_mul(FNV_PRIME);
    }
}

/// Addon metadata parsed from `duckx_info = { ... }` in Python.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default = "default_plugin_category")]
    pub category: String,
    /// Relative entry Python file inside a directory addon (defaults to `"__init__.py"`).
    #[serde(default = "default_entry")]
    pub entry: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub python_requires: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requirements: Vec<String>,
    /// High-level tool capabilities declared by this addon (e.g. `["ocr", "upscale"]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<String>,
}

fn default_version() -> String {
    "0.1.0".to_string()
}

fn default_entry() -> String {
    "__init__.py".to_string()
}

/// Layout of an installed Blender-style Python addon on disk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PluginSource {
    /// Single-file `.py` addon (e.g. `plugins/hello_ai.py`).
    SingleFile { entry: PathBuf },
    /// Directory package addon (e.g. `plugins/my_addon/__init__.py`).
    Directory { root: PathBuf, entry: PathBuf },
}

impl PluginSource {
    pub fn entry_path(&self) -> &Path {
        match self {
            Self::SingleFile { entry } | Self::Directory { entry, .. } => entry.as_path(),
        }
    }

    pub fn install_path(&self) -> &Path {
        match self {
            Self::SingleFile { entry } => entry.as_path(),
            Self::Directory { root, .. } => root.as_path(),
        }
    }
}

/// Origin directory of an installed Python addon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginOrigin {
    /// Official add-on synced from the repository's `built-in-plugins/` folder.
    BuiltIn,
    /// User-installed add-on under `external-plugins/` (or legacy root `plugins/`).
    #[default]
    External,
}

/// A discovered installed plugin with its resolved manifest, source path, origin, and enabled flag.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InstalledPlugin {
    pub manifest: PluginManifest,
    pub source: PluginSource,
    #[serde(default)]
    pub origin: PluginOrigin,
    pub enabled: bool,
    /// Optional parse or layout warning (never prevents listing other addons).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// Returns `<plugins_dir>/built-in-plugins`.
pub fn builtin_plugins_dir(plugins_dir: &Path) -> PathBuf {
    plugins_dir.join(AppPaths::BUILTIN_PLUGINS_DIR_NAME)
}

/// Returns `<plugins_dir>/external-plugins`.
pub fn external_plugins_dir(plugins_dir: &Path) -> PathBuf {
    plugins_dir.join(AppPaths::EXTERNAL_PLUGINS_DIR_NAME)
}

/// Ensures both `<plugins_dir>/built-in-plugins` and `<plugins_dir>/external-plugins` exist.
pub fn ensure_plugin_dirs(plugins_dir: &Path) -> Result<(PathBuf, PathBuf), PluginError> {
    let builtin_dir = builtin_plugins_dir(plugins_dir);
    let external_dir = external_plugins_dir(plugins_dir);
    fs::create_dir_all(&builtin_dir)?;
    fs::create_dir_all(&external_dir)?;
    Ok((builtin_dir, external_dir))
}

/// Discovers all installed addons in `AppPaths::resolve().plugins_dir()`.
pub fn discover_default_plugins(config: &PluginConfig) -> Vec<InstalledPlugin> {
    discover_plugins(&AppPaths::resolve().plugins_dir(), config)
}

/// Discovers all single-file `.py` and folder addons in `plugins_dir`.
///
/// Scans `built-in-plugins/` (`BuiltIn`), `external-plugins/` (`External`), and legacy root
/// entries directly inside `plugins_dir` (`External`). On ID collision, priority is:
/// `external-plugins/` > legacy root > `built-in-plugins/`.
pub fn discover_plugins(plugins_dir: &Path, config: &PluginConfig) -> Vec<InstalledPlugin> {
    let builtin = discover_plugins_in_dir(
        &builtin_plugins_dir(plugins_dir),
        config,
        PluginOrigin::BuiltIn,
        false,
    );
    let legacy = discover_plugins_in_dir(plugins_dir, config, PluginOrigin::External, true);
    let external = discover_plugins_in_dir(
        &external_plugins_dir(plugins_dir),
        config,
        PluginOrigin::External,
        false,
    );

    let mut by_id: BTreeMap<String, InstalledPlugin> = BTreeMap::new();
    for p in builtin.into_iter().chain(legacy).chain(external) {
        by_id.insert(p.manifest.id.to_ascii_lowercase(), p);
    }

    let mut out: Vec<InstalledPlugin> = by_id.into_values().collect();
    out.sort_by(|a, b| {
        (a.origin != PluginOrigin::BuiltIn)
            .cmp(&(b.origin != PluginOrigin::BuiltIn))
            .then_with(|| {
                a.manifest
                    .name
                    .to_ascii_lowercase()
                    .cmp(&b.manifest.name.to_ascii_lowercase())
            })
            .then_with(|| a.manifest.id.cmp(&b.manifest.id))
    });
    out
}

pub(crate) fn discover_plugins_in_dir(
    dir: &Path,
    config: &PluginConfig,
    origin: PluginOrigin,
    skip_reserved_subdirs: bool,
) -> Vec<InstalledPlugin> {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in read_dir.flatten() {
        let path = entry.path();
        let Some(file_name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if file_name.starts_with('.') || file_name == "__pycache__" {
            continue;
        }
        if skip_reserved_subdirs
            && (file_name == AppPaths::BUILTIN_PLUGINS_DIR_NAME
                || file_name == AppPaths::EXTERNAL_PLUGINS_DIR_NAME)
        {
            continue;
        }
        if path.is_file() {
            let is_py = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("py"));
            if !is_py {
                continue;
            }
            if let Ok(plugin) = inspect_single_file_plugin(&path, config, origin) {
                out.push(plugin);
            }
        } else if path.is_dir()
            && let Ok(plugin) = inspect_directory_plugin(&path, config, origin)
        {
            out.push(plugin);
        }
    }
    out.sort_by(|a, b| {
        a.manifest
            .name
            .to_ascii_lowercase()
            .cmp(&b.manifest.name.to_ascii_lowercase())
            .then_with(|| a.manifest.id.cmp(&b.manifest.id))
    });
    out
}

fn inspect_single_file_plugin(
    py_path: &Path,
    config: &PluginConfig,
    origin: PluginOrigin,
) -> Result<InstalledPlugin, PluginError> {
    let stem = py_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("addon");
    let raw = fs::read_to_string(py_path)?;
    let manifest = parse_python_duckx_info(&raw, stem);
    let enabled = config.is_enabled(&manifest.id);
    Ok(InstalledPlugin {
        manifest,
        source: PluginSource::SingleFile {
            entry: py_path.to_path_buf(),
        },
        origin,
        enabled,
        warning: None,
    })
}

fn inspect_directory_plugin(
    dir: &Path,
    config: &PluginConfig,
    origin: PluginOrigin,
) -> Result<InstalledPlugin, PluginError> {
    let folder_name = dir.file_name().and_then(|s| s.to_str()).unwrap_or("addon");
    let init_path = dir.join("__init__.py");
    if !init_path.is_file() {
        return Err(PluginError::InvalidAddon(format!(
            "Directory `{}` is missing `__init__.py`",
            dir.display()
        )));
    }

    let raw = fs::read_to_string(&init_path)?;
    let mut manifest = parse_python_duckx_info(&raw, folder_name);

    if manifest.id.trim().is_empty() {
        manifest.id = sanitize_plugin_id(folder_name);
    }
    if manifest.name.trim().is_empty() {
        manifest.name = manifest.id.clone();
    }
    manifest.entry = default_entry();

    // Merge optional requirements.txt if manifest.requirements is empty.
    let req_txt = dir.join("requirements.txt");
    if manifest.requirements.is_empty()
        && let Ok(raw_req) = fs::read_to_string(&req_txt)
    {
        manifest.requirements = raw_req
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(ToString::to_string)
            .collect();
    }

    let enabled = config.is_enabled(&manifest.id);

    Ok(InstalledPlugin {
        manifest,
        source: PluginSource::Directory {
            root: dir.to_path_buf(),
            entry: init_path,
        },
        origin,
        enabled,
        warning: None,
    })
}

/// Sanitizes an arbitrary filename/folder name into a safe plugin ID (`[a-z0-9._-]`).
pub fn sanitize_plugin_id(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.') {
            out.push(ch.to_ascii_lowercase());
        } else if ch.is_whitespace() {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches(|c| c == '.' || c == '-' || c == '_');
    if trimmed.is_empty() {
        "custom_addon".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Installs a Blender-style Python addon from a `.py` file, `.zip` archive, or unpacked directory
/// into `<plugins_dir>/external-plugins/`.
///
/// Mirrors Blender's *Install from Disk...* workflow:
/// - Single `.py` file → copied to `external-plugins/<id>.py`
/// - Directory → copied to `external-plugins/<id>/` (skipping `__pycache__` / `.git`)
/// - `.zip` archive → extracted safely (Zip Slip guarded, auto-unwrapping a single top-level folder)
pub fn install_plugin_from_path(
    src: &Path,
    plugins_dir: &Path,
    config: &mut PluginConfig,
) -> Result<InstalledPlugin, PluginError> {
    if !src.exists() {
        return Err(PluginError::NotFound(format!(
            "Source path does not exist: {}",
            src.display()
        )));
    }
    let (_, external_dir) = ensure_plugin_dirs(plugins_dir)?;

    if src.is_file() {
        let ext = src
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match ext.as_str() {
            "py" => {
                let inspected = inspect_single_file_plugin(src, config, PluginOrigin::External)?;
                let id = sanitize_plugin_id(&inspected.manifest.id);
                remove_existing_slot(&external_dir, &id)?;
                remove_existing_slot(plugins_dir, &id)?;
                let dest = external_dir.join(format!("{id}.py"));
                fs::copy(src, &dest)?;
                config.set_enabled(&inspected.manifest.id, true);
                inspect_single_file_plugin(&dest, config, PluginOrigin::External)
            }
            "zip" => install_plugin_from_zip(src, plugins_dir, &external_dir, config),
            _ => Err(PluginError::InvalidAddon(format!(
                "Unsupported addon file `{}` (expected `.py`, `.zip`, or an addon folder)",
                src.display()
            ))),
        }
    } else if src.is_dir() {
        let inspected = inspect_directory_plugin(src, config, PluginOrigin::External)?;
        let id = sanitize_plugin_id(&inspected.manifest.id);
        remove_existing_slot(&external_dir, &id)?;
        remove_existing_slot(plugins_dir, &id)?;
        let dest_dir = external_dir.join(&id);
        copy_dir_filtered(src, &dest_dir)?;
        config.set_enabled(&inspected.manifest.id, true);
        inspect_directory_plugin(&dest_dir, config, PluginOrigin::External)
    } else {
        Err(PluginError::InvalidAddon(format!(
            "Unsupported source path `{}`",
            src.display()
        )))
    }
}

fn install_plugin_from_zip(
    zip_path: &Path,
    plugins_dir: &Path,
    external_dir: &Path,
    config: &mut PluginConfig,
) -> Result<InstalledPlugin, PluginError> {
    let file = fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| PluginError::InvalidAddon(format!("Failed to open zip archive: {e}")))?;

    // Extract into a temporary staging folder inside plugins_dir so renames stay on one filesystem.
    let stage = plugins_dir.join(format!(".staging-{}", std::process::id()));
    let _ = fs::remove_dir_all(&stage);
    fs::create_dir_all(&stage)?;

    let extract_res = (|| -> Result<(), PluginError> {
        for idx in 0..archive.len() {
            let mut entry = archive
                .by_index(idx)
                .map_err(|e| PluginError::InvalidAddon(format!("Bad zip entry: {e}")))?;
            let entry_name = entry
                .name()
                .map_err(|e| PluginError::InvalidAddon(format!("Bad zip entry name: {e}")))?
                .into_owned();
            let rel = safe_zip_rel_path(&entry_name)?;
            if rel.as_os_str().is_empty() {
                continue;
            }
            if rel.components().any(|c| {
                matches!(
                    c,
                    Component::Normal(name)
                        if name == "__MACOSX" || name == "__pycache__" || name == ".git"
                )
            }) {
                continue;
            }
            let out_path = stage.join(&rel);
            if entry.is_dir() {
                fs::create_dir_all(&out_path)?;
            } else {
                if let Some(parent) = out_path.parent() {
                    fs::create_dir_all(parent)?;
                }
                let mut buf = Vec::new();
                entry
                    .read_to_end(&mut buf)
                    .map_err(|e| PluginError::Io(e.to_string()))?;
                fs::write(&out_path, buf)?;
            }
        }
        Ok(())
    })();

    if let Err(err) = extract_res {
        let _ = fs::remove_dir_all(&stage);
        return Err(err);
    }

    // Unwrap a single top-level directory (standard for GitHub / Blender zip downloads).
    let root_entries: Vec<PathBuf> = fs::read_dir(&stage)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| !n.starts_with('.'))
        })
        .collect();

    let payload_path = if root_entries.len() == 1 {
        root_entries[0].clone()
    } else {
        stage.clone()
    };

    let result = if payload_path.is_file()
        && payload_path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("py"))
    {
        let inspected = inspect_single_file_plugin(&payload_path, config, PluginOrigin::External)?;
        let id = sanitize_plugin_id(&inspected.manifest.id);
        remove_existing_slot(external_dir, &id)?;
        remove_existing_slot(plugins_dir, &id)?;
        let dest = external_dir.join(format!("{id}.py"));
        fs::copy(&payload_path, &dest)?;
        config.set_enabled(&inspected.manifest.id, true);
        inspect_single_file_plugin(&dest, config, PluginOrigin::External)
    } else if payload_path.is_dir() {
        let inspected = inspect_directory_plugin(&payload_path, config, PluginOrigin::External)?;
        let id = sanitize_plugin_id(&inspected.manifest.id);
        remove_existing_slot(external_dir, &id)?;
        remove_existing_slot(plugins_dir, &id)?;
        let dest_dir = external_dir.join(&id);
        copy_dir_filtered(&payload_path, &dest_dir)?;
        config.set_enabled(&inspected.manifest.id, true);
        inspect_directory_plugin(&dest_dir, config, PluginOrigin::External)
    } else {
        Err(PluginError::InvalidAddon(
            "Zip archive did not contain a `.py` addon or folder with `__init__.py`".to_string(),
        ))
    };

    let _ = fs::remove_dir_all(&stage);
    result
}

/// Removes an installed external plugin by its manifest ID.
///
/// Built-in plugins cannot be uninstalled — disable them in `PluginConfig` instead.
pub fn remove_plugin(
    plugin_id: &str,
    plugins_dir: &Path,
    config: &mut PluginConfig,
) -> Result<(), PluginError> {
    let installed = discover_plugins(plugins_dir, config);
    let Some(target) = installed
        .into_iter()
        .find(|p| p.manifest.id.eq_ignore_ascii_case(plugin_id))
    else {
        return Err(PluginError::NotFound(format!(
            "No installed plugin with id `{plugin_id}`"
        )));
    };
    if target.origin == PluginOrigin::BuiltIn {
        return Err(PluginError::InvalidAddon(format!(
            "Built-in plugin `{}` cannot be uninstalled; disable it instead.",
            target.manifest.id
        )));
    }
    match target.source {
        PluginSource::SingleFile { entry } => {
            if entry.exists() {
                fs::remove_file(entry)?;
            }
        }
        PluginSource::Directory { root, .. } => {
            if root.exists() {
                fs::remove_dir_all(root)?;
            }
        }
    }
    let builtin_shadow_exists = discover_plugins_in_dir(
        &builtin_plugins_dir(plugins_dir),
        config,
        PluginOrigin::BuiltIn,
        false,
    )
    .iter()
    .any(|p| p.manifest.id.eq_ignore_ascii_case(&target.manifest.id));
    if !builtin_shadow_exists {
        config.enabled.remove(&target.manifest.id);
    }
    Ok(())
}

fn remove_existing_slot(plugins_dir: &Path, sanitized_id: &str) -> Result<(), PluginError> {
    let as_file = plugins_dir.join(format!("{sanitized_id}.py"));
    if as_file.is_file() {
        fs::remove_file(&as_file)?;
    }
    let as_dir = plugins_dir.join(sanitized_id);
    if as_dir.is_dir() {
        fs::remove_dir_all(&as_dir)?;
    }
    Ok(())
}

pub(crate) fn safe_zip_rel_path(name: &str) -> Result<PathBuf, PluginError> {
    let normalized = name.replace('\\', "/");
    let mut out = PathBuf::new();
    for comp in Path::new(&normalized).components() {
        match comp {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(PluginError::InvalidAddon(format!(
                    "Unsafe path inside zip archive: `{name}`"
                )));
            }
        }
    }
    Ok(out)
}

pub(crate) fn copy_dir_filtered(src: &Path, dst: &Path) -> Result<(), PluginError> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)?.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if matches!(
            name,
            "__pycache__" | ".git" | ".venv" | "venv" | ".DS_Store"
        ) {
            continue;
        }
        let target = dst.join(name);
        if path.is_dir() {
            copy_dir_filtered(&path, &target)?;
        } else if path.is_file() {
            fs::copy(&path, &target)?;
        }
    }
    Ok(())
}

/// Lightweight static parser for `duckx_info = { ... }` dicts in Python source files,
/// allowing instant addon listing without launching Python.
pub fn parse_python_duckx_info(source: &str, fallback_stem: &str) -> PluginManifest {
    let fallback_id = sanitize_plugin_id(fallback_stem);
    let mut manifest = PluginManifest {
        id: fallback_id.clone(),
        name: title_case_stem(fallback_stem),
        version: default_version(),
        author: String::new(),
        description: String::new(),
        category: default_plugin_category(),
        entry: default_entry(),
        python_requires: String::new(),
        requirements: Vec::new(),
        capabilities: Vec::new(),
    };

    let Some(dict_body) = extract_python_dict(source, "duckx_info") else {
        return manifest;
    };

    let entries = parse_simple_py_dict(&dict_body);
    if let Some(id) = entries.get("id").and_then(PyLit::as_str)
        && !id.trim().is_empty()
    {
        manifest.id = sanitize_plugin_id(id);
    }
    if let Some(name) = entries.get("name").and_then(PyLit::as_str)
        && !name.trim().is_empty()
    {
        manifest.name = name.to_string();
    }
    if let Some(ver) = entries.get("version") {
        match ver {
            PyLit::Str(s) if !s.trim().is_empty() => manifest.version = s.clone(),
            PyLit::List(parts) if !parts.is_empty() => manifest.version = parts.join("."),
            _ => {}
        }
    }
    if let Some(author) = entries.get("author").and_then(PyLit::as_str) {
        manifest.author = author.to_string();
    }
    if let Some(desc) = entries.get("description").and_then(PyLit::as_str) {
        manifest.description = desc.to_string();
    }
    if let Some(cat) = entries.get("category").and_then(PyLit::as_str)
        && !cat.trim().is_empty()
    {
        manifest.category = cat.to_string();
    }
    if let Some(py_req) = entries.get("python_requires").and_then(PyLit::as_str) {
        manifest.python_requires = py_req.to_string();
    }
    if let Some(PyLit::List(caps)) = entries.get("capabilities") {
        manifest.capabilities = caps.clone();
    }
    if let Some(PyLit::List(reqs)) = entries.get("requirements") {
        manifest.requirements = reqs.clone();
    }
    manifest
}

fn title_case_stem(stem: &str) -> String {
    stem.split(['_', '-', '.'])
        .filter(|p| !p.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Debug)]
enum PyLit {
    Str(String),
    List(Vec<String>),
}

impl PyLit {
    fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            Self::List(_) => None,
        }
    }
}

fn extract_python_dict(source: &str, var_name: &str) -> Option<String> {
    let bytes = source.as_bytes();
    let mut search_from = 0;
    while let Some(rel) = source[search_from..].find(var_name) {
        let idx = search_from + rel;
        search_from = idx + var_name.len();
        // Ensure identifier boundary on the left.
        if idx > 0 {
            let prev = bytes[idx - 1] as char;
            if prev.is_ascii_alphanumeric() || prev == '_' {
                continue;
            }
        }
        let rest = &source[idx + var_name.len()..];
        let trimmed = rest.trim_start_matches([' ', '\t']);
        let Some(after_eq) = trimmed.strip_prefix('=') else {
            continue;
        };
        let after_eq = after_eq.trim_start();
        let Some(open_rel) = after_eq.find('{') else {
            continue;
        };
        if open_rel > 0 {
            continue;
        }
        // Scan balanced `{ ... }` while respecting string quotes and `#` comments.
        let chars: Vec<char> = after_eq.chars().collect();
        let mut depth = 0usize;
        let mut quote: Option<char> = None;
        let mut escaped = false;
        let mut in_comment = false;
        let mut end = None;
        for (i, &ch) in chars.iter().enumerate() {
            if in_comment {
                if ch == '\n' {
                    in_comment = false;
                }
                continue;
            }
            if let Some(q) = quote {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == q {
                    quote = None;
                }
                continue;
            }
            match ch {
                '#' => in_comment = true,
                '\'' | '"' => quote = Some(ch),
                '{' => depth += 1,
                '}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        end = Some(i);
                        break;
                    }
                }
                _ => {}
            }
        }
        if let Some(end_idx) = end {
            return Some(chars[1..end_idx].iter().collect());
        }
    }
    None
}

fn parse_simple_py_dict(body: &str) -> BTreeMap<String, PyLit> {
    let mut out = BTreeMap::new();
    let chars: Vec<char> = body.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        skip_ws_and_comments(&chars, &mut i);
        if i >= chars.len() {
            break;
        }
        if chars[i] == ',' {
            i += 1;
            continue;
        }
        let Some(key) = parse_py_string(&chars, &mut i) else {
            advance_to_comma(&chars, &mut i);
            continue;
        };
        skip_ws_and_comments(&chars, &mut i);
        if i >= chars.len() || chars[i] != ':' {
            advance_to_comma(&chars, &mut i);
            continue;
        }
        i += 1; // consume ':'
        skip_ws_and_comments(&chars, &mut i);
        if i >= chars.len() {
            break;
        }
        if chars[i] == '"' || chars[i] == '\'' {
            if let Some(val) = parse_py_string(&chars, &mut i) {
                out.insert(key, PyLit::Str(val));
            }
        } else if chars[i] == '[' || chars[i] == '(' {
            let close = if chars[i] == '[' { ']' } else { ')' };
            i += 1;
            let mut items = Vec::new();
            while i < chars.len() {
                skip_ws_and_comments(&chars, &mut i);
                if i >= chars.len() {
                    break;
                }
                if chars[i] == close {
                    i += 1;
                    break;
                }
                if chars[i] == ',' {
                    i += 1;
                    continue;
                }
                if chars[i] == '"' || chars[i] == '\'' {
                    if let Some(s) = parse_py_string(&chars, &mut i) {
                        items.push(s);
                    }
                } else {
                    let start = i;
                    while i < chars.len() && !matches!(chars[i], ',' | ']' | ')' | '\n' | '#') {
                        i += 1;
                    }
                    let token: String = chars[start..i].iter().collect();
                    let trimmed = token.trim();
                    if !trimmed.is_empty() {
                        items.push(trimmed.to_string());
                    }
                }
            }
            out.insert(key, PyLit::List(items));
        } else {
            advance_to_comma(&chars, &mut i);
        }
    }
    out
}

fn skip_ws_and_comments(chars: &[char], i: &mut usize) {
    while *i < chars.len() {
        let ch = chars[*i];
        if ch.is_whitespace() {
            *i += 1;
        } else if ch == '#' {
            while *i < chars.len() && chars[*i] != '\n' {
                *i += 1;
            }
        } else {
            break;
        }
    }
}

fn parse_py_string(chars: &[char], i: &mut usize) -> Option<String> {
    if *i >= chars.len() || (chars[*i] != '"' && chars[*i] != '\'') {
        return None;
    }
    let quote = chars[*i];
    *i += 1;
    let mut out = String::new();
    let mut escaped = false;
    while *i < chars.len() {
        let ch = chars[*i];
        *i += 1;
        if escaped {
            match ch {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                other => out.push(other),
            }
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == quote {
            return Some(out);
        } else {
            out.push(ch);
        }
    }
    None
}

fn advance_to_comma(chars: &[char], i: &mut usize) {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    while *i < chars.len() {
        let ch = chars[*i];
        *i += 1;
        if let Some(q) = quote {
            if ch == '\\' {
                *i += 1;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => break,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "duckx-plugins-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parses_blender_style_single_file_duckx_info() {
        let src = r#"
import duckx

duckx_info = {
    "id": "demo.upscaler",
    "name": "Real-ESRGAN Upscaler",
    "version": (1, 2, 3),  # Blender tuple style!
    "author": "Duckx Community",
    "description": "Upscale images with local ONNX/PyTorch weights",
    "category": "Upscale",
    "capabilities": ["upscale", "ocr"],
}
"#;
        let manifest = parse_python_duckx_info(src, "fallback_name");
        assert_eq!(manifest.id, "demo.upscaler");
        assert_eq!(manifest.name, "Real-ESRGAN Upscaler");
        assert_eq!(manifest.version, "1.2.3");
        assert_eq!(manifest.author, "Duckx Community");
        assert_eq!(manifest.category, "Upscale");
        assert_eq!(manifest.capabilities, vec!["upscale", "ocr"]);
    }

    #[test]
    fn installs_single_py_zip_and_folder_addons_and_toggles_enable() {
        let root = temp_dir("install");
        let plugins_dir = root.join("plugins");
        let staging = root.join("downloads");
        fs::create_dir_all(&staging).unwrap();
        let mut cfg = PluginConfig::default();

        // 1. Single-file .py addon (Blender style)
        let py_src = staging.join("hello_ocr.py");
        fs::write(
            &py_src,
            r#"
duckx_info = {
    "id": "demo.hello_ocr",
    "name": "Hello OCR",
    "version": "1.0.0",
    "capabilities": ["ocr"],
}
"#,
        )
        .unwrap();
        let installed_py = install_plugin_from_path(&py_src, &plugins_dir, &mut cfg).unwrap();
        assert_eq!(installed_py.manifest.id, "demo.hello_ocr");
        assert_eq!(installed_py.origin, PluginOrigin::External);
        assert!(
            installed_py
                .source
                .install_path()
                .starts_with(external_plugins_dir(&plugins_dir))
        );
        assert!(matches!(
            installed_py.source,
            PluginSource::SingleFile { .. }
        ));
        assert!(installed_py.enabled);

        // 2. Zip archive with single top-level wrapper directory (GitHub release style)
        let zip_src = staging.join("comfy-demo-main.zip");
        {
            let f = fs::File::create(&zip_src).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("comfy-demo-main/__init__.py", opts).unwrap();
            zw.write_all(
                br#"import duckx

duckx_info = {
    "id": "comfy.demo_loader",
    "name": "Comfy Demo Loader",
    "version": (0, 2, 0),
    "category": "AI",
}
"#,
            )
            .unwrap();
            zw.finish().unwrap();
        }
        let installed_zip = install_plugin_from_path(&zip_src, &plugins_dir, &mut cfg).unwrap();
        assert_eq!(installed_zip.manifest.id, "comfy.demo_loader");
        assert!(matches!(
            installed_zip.source,
            PluginSource::Directory { .. }
        ));

        // Discover & disable/remove
        let all = discover_plugins(&plugins_dir, &cfg);
        assert_eq!(all.len(), 2);

        cfg.set_enabled("comfy.demo_loader", false);
        let after_disable = discover_plugins(&plugins_dir, &cfg);
        assert!(
            after_disable
                .iter()
                .any(|p| p.manifest.id == "comfy.demo_loader" && !p.enabled)
        );

        remove_plugin("demo.hello_ocr", &plugins_dir, &mut cfg).unwrap();
        let remaining = discover_plugins(&plugins_dir, &cfg);
        assert_eq!(remaining.len(), 1);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn zip_slip_entries_are_rejected() {
        let root = temp_dir("zip_slip");
        let plugins_dir = root.join("plugins");
        let zip_src = root.join("evil.zip");
        {
            let f = fs::File::create(&zip_src).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("../escape.py", opts).unwrap();
            zw.write_all(b"print('nope')").unwrap();
            zw.finish().unwrap();
        }
        let mut cfg = PluginConfig::default();
        let err = install_plugin_from_path(&zip_src, &plugins_dir, &mut cfg).unwrap_err();
        assert!(matches!(err, PluginError::InvalidAddon(_)));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn schema_cache_round_trips_detects_edits_and_prunes_removed() {
        let root = temp_dir("schema_cache");
        let plugins_dir = root.join("plugins");
        let cache_path = root.join("plugins_schema_cache.json");
        fs::create_dir_all(&plugins_dir).unwrap();

        let py_path = plugins_dir.join("demo_class_addon.py");
        fs::write(
            &py_path,
            "duckx_info = {'id': 'demo.class_addon', 'name': 'Demo'}\n",
        )
        .unwrap();

        let cfg = PluginConfig::default();
        let plugins = discover_plugins(&plugins_dir, &cfg);
        assert_eq!(plugins.len(), 1);

        let mut cache = PluginSchemaCache::default();
        assert!(cache.needs_sync(&plugins));

        let synced_node = PluginNodeSchema {
            type_id: "demo.node_a".into(),
            title: "Node A".into(),
            category: "Examples".into(),
            description: String::new(),
            schema_version: 1,
            sockets: Vec::new(),
            param_defs: Vec::new(),
            default_params: serde_json::json!({}),
            plugin_id: "demo.class_addon".into(),
        };
        let synced_tool = PluginToolSchema {
            id: "demo.tool_a".into(),
            capability: "greeting".into(),
            title: "Tool A".into(),
            description: String::new(),
            plugin_id: "demo.class_addon".into(),
        };
        let synced_obj = PluginObjectSchema {
            type_id: "demo.obj_a".into(),
            title: "Obj A".into(),
            category: "Examples".into(),
            description: String::new(),
            default_size: [240.0, 120.0],
            param_defs: Vec::new(),
            default_params: serde_json::json!({}),
            plugin_id: "demo.class_addon".into(),
            experimental: true,
        };

        cache.apply_sync(
            &plugins,
            &[synced_node.clone()],
            &[synced_tool],
            &[synced_obj],
            &BTreeMap::new(),
        );
        assert!(!cache.needs_sync(&plugins));
        cache.save_to(&cache_path).unwrap();

        let reloaded = PluginSchemaCache::load_from(&cache_path);
        assert!(!reloaded.needs_sync(&plugins));
        assert_eq!(reloaded.collect_enabled_nodes(&plugins).len(), 1);
        assert_eq!(reloaded.plugin_tools_for(&plugins[0]).len(), 1);

        // Converting a cached schema to CustomNodeData preserves type_id.
        let custom = synced_node.to_custom_node_data();
        assert_eq!(custom.type_id, "demo.node_a");

        // Modifying the .py file invalidates fingerprint.
        fs::write(
            &py_path,
            "duckx_info = {'id': 'demo.class_addon', 'name': 'Demo Updated'}\n",
        )
        .unwrap();
        assert!(reloaded.needs_sync(&plugins));

        // Removing the plugin prunes cache entries.
        let mut pruned = reloaded;
        pruned.apply_sync(&[], &[], &[], &[], &BTreeMap::new());
        assert!(pruned.entries.is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn discovers_builtin_external_and_legacy_with_override_and_protects_builtin_remove() {
        let root = temp_dir("origin_sep");
        let plugins_dir = root.join("plugins");
        let (builtin_dir, external_dir) = ensure_plugin_dirs(&plugins_dir).unwrap();
        let mut cfg = PluginConfig::default();

        // Built-in plugin
        let b_dir = builtin_dir.join("hello_plugin");
        fs::create_dir_all(&b_dir).unwrap();
        fs::write(
            b_dir.join("__init__.py"),
            "duckx_info = {'id': 'demo.hello', 'name': 'Hello Builtin', 'version': '1.0.0'}\n",
        )
        .unwrap();

        // Shared ID plugin in both built-in and external — external must win.
        let b_shared = builtin_dir.join("shared_plugin");
        fs::create_dir_all(&b_shared).unwrap();
        fs::write(
            b_shared.join("__init__.py"),
            "duckx_info = {'id': 'demo.shared', 'name': 'Shared Builtin', 'version': '1.0.0'}\n",
        )
        .unwrap();
        fs::write(
            external_dir.join("shared_plugin.py"),
            "duckx_info = {'id': 'demo.shared', 'name': 'Shared External', 'version': '2.0.0'}\n",
        )
        .unwrap();

        // Legacy root plugin — treated as External.
        fs::write(
            plugins_dir.join("legacy_addon.py"),
            "duckx_info = {'id': 'demo.legacy', 'name': 'Legacy Addon', 'version': '0.5.0'}\n",
        )
        .unwrap();

        let all = discover_plugins(&plugins_dir, &cfg);
        assert_eq!(all.len(), 3);

        let hello = all.iter().find(|p| p.manifest.id == "demo.hello").unwrap();
        assert_eq!(hello.origin, PluginOrigin::BuiltIn);

        let shared = all.iter().find(|p| p.manifest.id == "demo.shared").unwrap();
        assert_eq!(shared.origin, PluginOrigin::External);
        assert_eq!(shared.manifest.version, "2.0.0");

        let legacy = all.iter().find(|p| p.manifest.id == "demo.legacy").unwrap();
        assert_eq!(legacy.origin, PluginOrigin::External);

        // Built-in plugin cannot be uninstalled.
        let err = remove_plugin("demo.hello", &plugins_dir, &mut cfg).unwrap_err();
        assert!(matches!(err, PluginError::InvalidAddon(_)));
        assert!(b_dir.join("__init__.py").is_file());

        // External override can be removed, revealing the built-in copy again.
        cfg.set_enabled("demo.shared", false);
        remove_plugin("demo.shared", &plugins_dir, &mut cfg).unwrap();
        assert!(!cfg.is_enabled("demo.shared"));
        let after = discover_plugins(&plugins_dir, &cfg);
        let restored = after
            .iter()
            .find(|p| p.manifest.id == "demo.shared")
            .unwrap();
        assert_eq!(restored.origin, PluginOrigin::BuiltIn);
        assert_eq!(restored.manifest.version, "1.0.0");

        let _ = fs::remove_dir_all(&root);
    }
}
