//! Settings → Models & Add-ons editor state, native pickers, VRAM controls,
//! Blender-style add-on management, central tool routing, and Workflow Tool Presets.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc;

use duckx_core::{AppPaths, ImportSharedNodes, ObjectId, Payload, ToolKind};
use duckx_services::ai::{
    AiProviderKind, ModelTarget, TOOL_OCR, TOOL_REMOVE_BG, TOOL_TRANSLATE, TOOL_UPSCALE,
};
use duckx_services::models::{ModelCategory, ModelRegistry, format_bytes, is_root_extra_path_key};
use duckx_services::plugins::{
    BuiltinPluginRepo, BuiltinPluginSyncState, BuiltinSyncSource, BuiltinUpdateCheck,
    ComputeBackend, LoadedModelInfo, PluginOrigin, PluginSource, check_builtin_plugins_update,
    install_plugin_from_path, load_builtin_sync_state, remove_plugin, update_builtin_plugins,
};
use duckx_services::presets::{
    WorkflowPreset, create_preset_from_document, delete_preset_in, list_default_presets,
    load_preset_in, save_preset_in,
};
use gpui::{Context, PathPromptOptions, Subscription, Window};
use gpui_duckx::{
    AddonsSection, ExtraModelPathProps, InstalledAddonProps, LoadedVramModelProps, ModelEntryProps,
    ModelsPluginsEvent, ModelsPluginsProps, ModelsPluginsSection, SnackbarKind, ToolBindingOption,
    ToolBindingProps, WorkflowPresetProps,
};

use super::Editor;
use super::runtime_setup::{
    RuntimeSetupUiState, build_runtime_package_props, map_addon_health_ui,
};
use crate::picker::{PickerOutcome, picker_outcome};

const TOOL_DEFAULT_VALUE: &str = "default";

pub(crate) struct ModelsPluginsUiState {
    pub(crate) active_section: ModelsPluginsSection,
    pub(crate) active_addons_section: AddonsSection,
    pub(crate) selected_category: String,
    pub(crate) search_query: String,
    pub(crate) extra_path_category: String,
    pub(crate) extra_path_draft: String,
    pub(crate) python_path_draft: String,
    pub(crate) worker_running: bool,
    pub(crate) worker_label: String,
    pub(crate) loaded_vram_models: Vec<LoadedModelInfo>,
    pub(crate) busy: bool,
    pub(crate) presets: Vec<WorkflowPreset>,
    pub(crate) preset_name_draft: String,
    pub(crate) preset_tool_draft: String,
    pub(crate) schema_sync_gen: u64,
    pub(crate) builtin_sync_state: Option<BuiltinPluginSyncState>,
    pub(crate) builtin_checking: bool,
    pub(crate) builtin_updating: bool,
    pub(crate) builtin_update_available: bool,
    pub(crate) builtin_latest_sha: Option<String>,
    pub(crate) builtin_check_attempted: bool,
    pub(crate) runtime: RuntimeSetupUiState,
    pub(crate) window_activation_sub: Option<Subscription>,
}

impl ModelsPluginsUiState {
    pub(crate) fn load(python_path: Option<&str>) -> Self {
        let builtin_sync_state = load_builtin_sync_state(&AppPaths::resolve().plugins_dir());
        Self {
            active_section: ModelsPluginsSection::Providers,
            active_addons_section: AddonsSection::Builtin,
            selected_category: "all".to_string(),
            search_query: String::new(),
            extra_path_category: "all".to_string(),
            extra_path_draft: String::new(),
            python_path_draft: python_path.unwrap_or("").to_string(),
            worker_running: false,
            worker_label: "Idle (starts on demand when a Python add-on node runs)".to_string(),
            loaded_vram_models: Vec::new(),
            busy: false,
            presets: list_default_presets(),
            preset_name_draft: String::new(),
            preset_tool_draft: String::new(),
            schema_sync_gen: 0,
            builtin_sync_state,
            builtin_checking: false,
            builtin_updating: false,
            builtin_update_available: false,
            builtin_latest_sha: None,
            builtin_check_attempted: false,
            runtime: RuntimeSetupUiState::default(),
            window_activation_sub: None,
        }
    }

    pub(crate) fn refresh_presets(&mut self) {
        self.presets = list_default_presets();
    }
}

fn encode_tool_target_value(tool_id: &str, target: Option<&ModelTarget>) -> String {
    match target {
        None => {
            if tool_id == TOOL_OCR {
                format!("native:{}", duckx_services::ai::DEFAULT_NATIVE_OCR_ENGINE)
            } else {
                TOOL_DEFAULT_VALUE.to_string()
            }
        }
        Some(ModelTarget::Native { engine, .. }) => format!("native:{engine}"),
        Some(ModelTarget::Provider { provider_id, .. }) => match provider_id.as_deref() {
            Some(pid) if !pid.trim().is_empty() => format!("provider:{}", pid.trim()),
            _ => "provider:".to_string(),
        },
        Some(ModelTarget::LocalFile { category, path }) => format!("file:{category}/{path}"),
        Some(ModelTarget::WorkflowPreset { preset_id }) => format!("preset:{preset_id}"),
    }
}

fn decode_tool_target_value(value: &str) -> Option<ModelTarget> {
    let v = value.trim();
    if v.is_empty() || v == TOOL_DEFAULT_VALUE {
        return None;
    }
    if let Some(engine) = v.strip_prefix("native:") {
        return Some(ModelTarget::Native {
            engine: engine.to_string(),
            model: None,
        });
    }
    if let Some(pid) = v.strip_prefix("provider:") {
        let pid = pid.trim();
        return Some(ModelTarget::provider(
            (!pid.is_empty()).then(|| pid.to_string()),
            None,
        ));
    }
    if let Some(rest) = v.strip_prefix("file:")
        && let Some((cat, rel)) = rest.split_once('/')
    {
        return Some(ModelTarget::local_file(cat, rel));
    }
    if let Some(preset_id) = v.strip_prefix("preset:") {
        let pid = preset_id.trim();
        if !pid.is_empty() {
            return Some(ModelTarget::workflow_preset(pid));
        }
    }
    None
}

impl Editor {
    fn selected_node_ids_for_preset(&self) -> Vec<ObjectId> {
        let doc = self.session.document();
        self.session
            .context()
            .selection()
            .iter()
            .filter(|&id| matches!(doc.object_payload(id), Some(Payload::Node(_))))
            .collect()
    }

    pub(crate) fn refresh_addons_from_disk(&mut self, cx: &mut Context<Self>) -> bool {
        let prev_plugins = self.ai.installed_plugins.clone();
        let prev_sync_state = self.ai.models_plugins.builtin_sync_state.clone();
        self.ai.refresh_plugins();
        self.ai.models_plugins.builtin_sync_state =
            load_builtin_sync_state(&AppPaths::resolve().plugins_dir());
        let plugins_changed = self.ai.installed_plugins != prev_plugins;
        let sync_state_changed = self.ai.models_plugins.builtin_sync_state != prev_sync_state;
        let schemas_stale = self.ai.plugin_schemas_stale();
        if plugins_changed || schemas_stale {
            self.nodes.node_errors.clear();
            self.nodes.engine.invalidate_cache();
            if schemas_stale || (plugins_changed && self.ai.python_worker.is_running()) {
                self.spawn_plugin_schema_sync(None, cx);
            }
            if plugins_changed && !self.ai.models_plugins.runtime.busy {
                self.spawn_runtime_health_probe(false, false, cx);
            }
        }
        plugins_changed || sync_state_changed || schemas_stale
    }

    pub(crate) fn register_window_activation_handler(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sub = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.flush_autosave_now(window, cx);
                return;
            }
            let mut changed = this.chrome.reload_recent_documents();
            this.check_for_newly_orphaned_recoveries(window, cx);
            if this.chrome.settings_open
                && this.themes.settings_tab == gpui_duckx::SettingsTab::Addons
                && !this.ai.models_plugins.builtin_updating
                && this.refresh_addons_from_disk(cx)
            {
                changed = true;
            }
            if changed {
                cx.notify();
            }
        });
        self.ai.models_plugins.window_activation_sub = Some(sub);
    }

    pub(crate) fn refresh_models_plugins_snapshot(&mut self) {
        self.ai.refresh_model_registry();
        self.ai.models_plugins.refresh_presets();
        self.ai.models_plugins.builtin_sync_state =
            load_builtin_sync_state(&AppPaths::resolve().plugins_dir());
        let running = self.ai.python_worker.is_running();
        self.ai.models_plugins.worker_running = running;
        if running {
            self.ai.models_plugins.loaded_vram_models = self
                .ai
                .python_worker
                .loaded_models_if_running()
                .map(|r| r.models)
                .unwrap_or_default();
            let count = self.ai.models_plugins.loaded_vram_models.len();
            self.ai.models_plugins.worker_label = if count == 0 {
                "Running · 0 models warm in VRAM".to_string()
            } else {
                format!("Running · {count} model(s) warm in VRAM")
            };
        } else {
            self.ai.models_plugins.loaded_vram_models.clear();
            self.ai.models_plugins.worker_label =
                "Idle (starts on demand when a Python add-on node runs)".to_string();
        }
    }

    fn build_tool_bindings(&self) -> Vec<ToolBindingProps> {
        let tool_specs: [(&str, &str, &str, Option<ModelCategory>, bool); 4] = [
            (
                TOOL_OCR,
                "Extract Text (OCR)",
                "Default engine for Extract Text on images",
                Some(ModelCategory::Ocr),
                true,
            ),
            (
                TOOL_TRANSLATE,
                "Translate Text",
                "Default AI provider for Translate Text",
                None,
                false,
            ),
            (
                TOOL_UPSCALE,
                "Upscale Image",
                "Local upscaler weight or Workflow Preset",
                Some(ModelCategory::Upscale),
                false,
            ),
            (
                TOOL_REMOVE_BG,
                "Remove Background",
                "Local segmentation model or Workflow Preset",
                Some(ModelCategory::Custom),
                false,
            ),
        ];

        tool_specs
            .into_iter()
            .map(|(tool_id, label, desc, local_cat, has_native_ocr)| {
                let mut options = Vec::new();
                if has_native_ocr {
                    for engine in duckx_services::ocr::NativeOcrEngine::ALL {
                        options.push(ToolBindingOption {
                            value: format!("native:{}", engine.id()).into(),
                            label: engine.label().into(),
                            group: "Built-in Engine".into(),
                            description: Some(format!("{} · Offline Rust OCR", engine.description()).into()),
                            icon: "cpu".into(),
                        });
                    }
                } else {
                    options.push(ToolBindingOption {
                        value: TOOL_DEFAULT_VALUE.into(),
                        label: "Follow Active AI Provider".into(),
                        group: "Default".into(),
                        description: Some("Uses the active provider in Settings → AI Providers".into()),
                        icon: "sparkles".into(),
                    });
                }

                // AI Providers
                for kind in AiProviderKind::ALL {
                    let pid = format!("builtin:{}", kind.as_str());
                    options.push(ToolBindingOption {
                        value: format!("provider:{pid}").into(),
                        label: kind.label().into(),
                        group: "AI Providers".into(),
                        description: Some(kind.description().into()),
                        icon: if kind.is_local() { "cpu" } else { "cloud" }.into(),
                    });
                }
                for entry in &self.ai.config.named {
                    let pid = format!("named:{}", entry.name);
                    options.push(ToolBindingOption {
                        value: format!("provider:{pid}").into(),
                        label: entry.name.clone().into(),
                        group: "AI Providers".into(),
                        description: Some(format!("Custom · {}", entry.kind.label()).into()),
                        icon: "server".into(),
                    });
                }

                // Local Model Files matching category (if applicable)
                if let Some(cat) = local_cat {
                    for entry in self.ai.model_registry.by_category(cat) {
                        options.push(ToolBindingOption {
                            value: format!("file:{}", entry.id).into(),
                            label: entry.name.clone().into(),
                            group: format!("Local {} Models", cat.label()).into(),
                            description: Some(
                                format!(
                                    "{} · {}",
                                    entry.relative_path,
                                    format_bytes(entry.size_bytes)
                                )
                                .into(),
                            ),
                            icon: "box".into(),
                        });
                    }
                }

                // Saved Workflow Tool Presets
                for preset in &self.ai.models_plugins.presets {
                    let matches_tool = preset
                        .tool_id
                        .as_deref()
                        .map(|t| t.eq_ignore_ascii_case(tool_id))
                        .unwrap_or(true);
                    if !matches_tool {
                        continue;
                    }
                    options.push(ToolBindingOption {
                        value: format!("preset:{}", preset.id).into(),
                        label: preset.name.clone().into(),
                        group: "Workflow Presets".into(),
                        description: Some(format!("{} node(s)", preset.node_count).into()),
                        icon: "wand".into(),
                    });
                }

                let selected =
                    encode_tool_target_value(tool_id, self.ai.config.tool_target(tool_id));

                // If the saved value refers to an active-provider shorthand (`provider:`),
                // include a clean option so the dropdown always reflects the persisted target.
                if !options.iter().any(|o| o.value.as_ref() == selected) {
                    options.insert(
                        0,
                        ToolBindingOption {
                            value: selected.clone().into(),
                            label: if selected == "provider:" {
                                "Active AI Provider".into()
                            } else {
                                selected.clone().into()
                            },
                            group: "Current".into(),
                            description: None,
                            icon: "sparkles".into(),
                        },
                    );
                }

                ToolBindingProps {
                    tool_id: tool_id.into(),
                    label: label.into(),
                    description: desc.into(),
                    selected_value: selected.into(),
                    options,
                }
            })
            .collect()
    }

    pub(crate) fn models_plugins_props(&self) -> ModelsPluginsProps {
        let paths = AppPaths::resolve();
        let mp = &self.ai.models_plugins;

        let models: Vec<ModelEntryProps> = self
            .ai
            .model_registry
            .entries()
            .iter()
            .map(|e| ModelEntryProps {
                id: e.id.clone().into(),
                category: e.category.as_str().into(),
                category_label: e.category.label().into(),
                name: e.name.clone().into(),
                relative_path: e.relative_path.clone().into(),
                extension: e.extension.clone().into(),
                size_label: format_bytes(e.size_bytes).into(),
                from_extra_path: e.from_extra_path,
            })
            .collect();

        let mut extra_paths = Vec::new();
        for (cat_key, list) in &self.ai.config.extra_model_paths {
            let cat_label = if is_root_extra_path_key(cat_key) {
                "All Categories"
            } else {
                ModelCategory::parse(cat_key)
                    .map(|c| c.label())
                    .unwrap_or(cat_key.as_str())
            };
            for p in list {
                extra_paths.push(ExtraModelPathProps {
                    category: cat_key.clone().into(),
                    category_label: cat_label.to_string().into(),
                    path: p.clone().into(),
                });
            }
        }

        let loaded_vram_models: Vec<LoadedVramModelProps> = mp
            .loaded_vram_models
            .iter()
            .map(|m| LoadedVramModelProps {
                key: m.key.clone().into(),
                backend: format!("{} · {}", m.loader_kind, m.device).into(),
            })
            .collect();

        let addons: Vec<InstalledAddonProps> = self
            .ai
            .installed_plugins
            .iter()
            .map(|p| {
                let nodes = self.ai.plugin_schema_cache.plugin_nodes_for(p);
                let needs_model_files = nodes.iter().any(|n| {
                    n.param_defs
                        .iter()
                        .any(|d| matches!(d.kind, duckx_core::CustomParamKind::ModelFile { .. }))
                });
                let health_report = mp.runtime.health.as_ref().and_then(|h| h.addon(&p.manifest.id));
                let load_error = self.ai.plugin_load_errors.get(&p.manifest.id);
                let (health_status, health_label, health_detail, can_install_deps) =
                    if let Some(err) = load_error {
                        (
                            gpui_duckx::AddonHealthUi::Error,
                            "Error".into(),
                            err.clone().into(),
                            false,
                        )
                    } else if let Some(hr) = health_report {
                        (
                            map_addon_health_ui(hr.kind),
                            hr.label.clone().into(),
                            hr.detail.clone().into(),
                            !hr.missing_specs.is_empty(),
                        )
                    } else {
                        (
                            gpui_duckx::AddonHealthUi::Unknown,
                            "".into(),
                            "".into(),
                            false,
                        )
                    };
                InstalledAddonProps {
                    id: p.manifest.id.clone().into(),
                    name: p.manifest.name.clone().into(),
                    version: p.manifest.version.clone().into(),
                    category: p.manifest.category.clone().into(),
                    author: p.manifest.author.clone().into(),
                    description: p.manifest.description.clone().into(),
                    enabled: p.enabled,
                    is_builtin: p.origin == PluginOrigin::BuiltIn,
                    is_single_file: matches!(p.source, PluginSource::SingleFile { .. }),
                    node_names: nodes.into_iter().map(|n| n.title.into()).collect(),
                    tools: self
                        .ai
                        .plugin_schema_cache
                        .plugin_tools_for(p)
                        .into_iter()
                        .map(|t| t.capability.into())
                        .collect(),
                    health_status,
                    health_label,
                    health_detail,
                    can_install_deps,
                    needs_model_files,
                }
            })
            .collect();

        let presets: Vec<WorkflowPresetProps> = mp
            .presets
            .iter()
            .map(|p| WorkflowPresetProps {
                id: p.id.clone().into(),
                name: p.name.clone().into(),
                description: p.description.clone().into(),
                tool_id: p.tool_id.clone().map(Into::into),
                node_count: p.node_count,
            })
            .collect();

        let builtin_sync_label = match mp.builtin_sync_state.as_ref() {
            Some(state) => match state.short_sha() {
                Some(sha) => format!("@{sha}"),
                None if state.source == BuiltinSyncSource::LocalSeed => "Local seed".to_string(),
                None => String::new(),
            },
            None => String::new(),
        };
        let builtin_status_detail = if mp.builtin_updating {
            "Downloading latest built-in add-ons from GitHub…".to_string()
        } else if mp.builtin_checking {
            "Checking GitHub for built-in add-on updates…".to_string()
        } else if mp.builtin_update_available {
            match mp.builtin_latest_sha.as_deref() {
                Some(sha) if sha.len() >= 7 => {
                    format!("New built-in add-on commit @{} is available.", &sha[..7])
                }
                _ => "New built-in add-on updates are available.".to_string(),
            }
        } else if let Some(state) = mp.builtin_sync_state.as_ref() {
            match state.source {
                BuiltinSyncSource::LocalSeed => {
                    "Seeded locally. Click Update Built-in to sync from GitHub.".to_string()
                }
                BuiltinSyncSource::GitHubApi | BuiltinSyncSource::GitHubZip => {
                    let sha = state.short_sha().unwrap_or("latest");
                    if let Some(msg) = state.commit_message.as_deref() {
                        format!("Synced @{sha} · {msg}")
                    } else {
                        format!("Synced @{sha} from {}", state.repo)
                    }
                }
            }
        } else {
            String::new()
        };

        ModelsPluginsProps {
            active_section: mp.active_section,
            active_addons_section: mp.active_addons_section,
            busy: mp.busy,
            models_root_dir: paths.models_dir().to_string_lossy().into_owned().into(),
            total_disk_label: format_bytes(self.ai.model_registry.total_size_bytes()).into(),
            selected_category: mp.selected_category.clone().into(),
            search_query: mp.search_query.clone().into(),
            models,
            extra_paths,
            extra_path_category: mp.extra_path_category.clone().into(),
            extra_path_draft: mp.extra_path_draft.clone().into(),
            worker_running: mp.worker_running,
            worker_label: mp.worker_label.clone().into(),
            loaded_vram_models,
            plugins_dir: paths.plugins_dir().to_string_lossy().into_owned().into(),
            builtin_plugins_dir: paths
                .builtin_plugins_dir()
                .to_string_lossy()
                .into_owned()
                .into(),
            external_plugins_dir: paths
                .external_plugins_dir()
                .to_string_lossy()
                .into_owned()
                .into(),
            builtin_checking: mp.builtin_checking,
            builtin_updating: mp.builtin_updating,
            builtin_update_available: mp.builtin_update_available,
            builtin_sync_label: builtin_sync_label.into(),
            builtin_status_detail: builtin_status_detail.into(),
            python_path: mp.python_path_draft.clone().into(),
            max_loaded_models: self.ai.plugin_config.max_loaded_models as u32,
            addons,
            runtime_probed: mp.runtime.health.is_some(),
            runtime_checking: mp.runtime.checking,
            runtime_busy: mp.runtime.busy,
            runtime_task_label: mp.runtime.task_label.clone().into(),
            runtime_python_found: mp
                .runtime
                .health
                .as_ref()
                .is_some_and(|h| h.python_found),
            runtime_python_summary: mp
                .runtime
                .health
                .as_ref()
                .map(|h| h.summary_line())
                .unwrap_or_default()
                .into(),
            runtime_is_managed_venv: mp
                .runtime
                .health
                .as_ref()
                .is_some_and(|h| h.is_managed_venv),
            runtime_managed_venv_exists: mp
                .runtime
                .health
                .as_ref()
                .is_some_and(|h| h.managed_venv_exists),
            runtime_error: mp
                .runtime
                .health
                .as_ref()
                .and_then(|h| h.error.clone())
                .unwrap_or_default()
                .into(),
            runtime_backend: mp.runtime.backend.as_str().into(),
            runtime_cpu_torch_on_gpu: mp
                .runtime
                .health
                .as_ref()
                .is_some_and(|h| h.is_cpu_torch_on_nvidia_gpu()),
            runtime_packages: build_runtime_package_props(mp.runtime.health.as_ref()),
            tool_bindings: self.build_tool_bindings(),
            presets,
            selected_canvas_nodes: self.selected_node_ids_for_preset().len(),
            preset_name_draft: mp.preset_name_draft.clone().into(),
            preset_tool_draft: mp.preset_tool_draft.clone().into(),
        }
    }

    pub(crate) fn insert_workflow_preset(
        &mut self,
        preset_id: &str,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let dir = AppPaths::resolve().presets_dir();
        let preset = match load_preset_in(&dir, preset_id) {
            Ok(p) => p,
            Err(err) => {
                self.show_toast(SnackbarKind::Error, err.to_string(), cx);
                return;
            }
        };
        let graph = match preset.decode_graph() {
            Ok(g) => g,
            Err(err) => {
                self.show_toast(SnackbarKind::Error, err.to_string(), cx);
                return;
            }
        };
        let node_count = graph.nodes.len();
        let pan = self.session.context().viewport().pan();
        let token = format!("preset:{}", preset.id);
        let anchor_center = self.resolve_paste_anchor(&token, pan);
        if self
            .session
            .exec(ImportSharedNodes {
                graph,
                anchor_center,
            })
            .is_done()
        {
            self.bento.popover_open = false;
            self.bento.session = None;
            self.session.set_tool(ToolKind::Select);
            self.sync_copy_files_after_document_mutation();
            if let Some(w) = window {
                self.focus.focus(w, cx);
            }
            self.show_toast(
                SnackbarKind::Success,
                format!("Inserted preset `{}` ({node_count} nodes)", preset.name),
                cx,
            );
            cx.notify();
        }
    }

    pub(crate) fn spawn_plugin_schema_sync(
        &mut self,
        status_prefix: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.ai.models_plugins.schema_sync_gen =
            self.ai.models_plugins.schema_sync_gen.wrapping_add(1);
        let sync_gen = self.ai.models_plugins.schema_sync_gen;
        let show_status = status_prefix.is_some();
        if show_status {
            self.ai.models_plugins.busy = true;
        }
        let worker = Arc::clone(&self.ai.python_worker);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let res = worker.sync_now();
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            let res = loop {
                match rx.try_recv() {
                    Ok(r) => break r,
                    Err(mpsc::TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(30))
                            .await;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        break Err(duckx_services::plugins::PluginError::Worker(
                            "Plugin schema sync cancelled".into(),
                        ));
                    }
                }
            };
            let _ = this.update(cx, |this, cx| {
                if this.ai.models_plugins.schema_sync_gen != sync_gen {
                    return;
                }
                if show_status {
                    this.ai.models_plugins.busy = false;
                }
                match res {
                    Ok(sync) => {
                        this.ai.apply_worker_sync(&sync);
                        this.nodes.node_errors.clear();
                        this.refresh_models_plugins_snapshot();
                        this.nodes.engine.invalidate_cache();
                        if let Some(prefix) = status_prefix {
                            if !sync.errors.is_empty() {
                                let errs = sync
                                    .errors
                                    .iter()
                                    .map(|(k, v)| format!("{k}: {v}"))
                                    .collect::<Vec<_>>()
                                    .join("; ");
                                this.show_toast(
                                    SnackbarKind::Warning,
                                    format!(
                                        "{prefix} ({} node(s) in Shift+A) — load error(s): {errs}",
                                        this.ai.plugin_nodes.len()
                                    ),
                                    cx,
                                );
                            } else {
                                this.show_toast(
                                    SnackbarKind::Success,
                                    format!(
                                        "{prefix} ({} node(s) in Shift+A).",
                                        this.ai.plugin_nodes.len()
                                    ),
                                    cx,
                                );
                            }
                        }
                    }
                    Err(err) => {
                        if show_status {
                            let kind = match err {
                                duckx_services::plugins::PluginError::PythonNotFound(_) => {
                                    SnackbarKind::Warning
                                }
                                _ => SnackbarKind::Error,
                            };
                            this.show_toast(kind, err.to_string(), cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn spawn_builtin_plugins_check(
        &mut self,
        notify_on_result: bool,
        cx: &mut Context<Self>,
    ) {
        if self.ai.models_plugins.builtin_checking || self.ai.models_plugins.builtin_updating {
            return;
        }
        self.ai.models_plugins.builtin_checking = true;
        self.ai.models_plugins.builtin_check_attempted = true;
        let plugins_dir = AppPaths::resolve().plugins_dir();
        let repo = BuiltinPluginRepo::from_env();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let res = check_builtin_plugins_update(&plugins_dir, &repo);
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            let res = loop {
                match rx.try_recv() {
                    Ok(r) => break r,
                    Err(mpsc::TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(40))
                            .await;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        break Err(duckx_services::plugins::PluginError::Io(
                            "Built-in plugin update check cancelled".into(),
                        ));
                    }
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.ai.models_plugins.builtin_checking = false;
                match res {
                    Ok(BuiltinUpdateCheck::UpdateAvailable { latest_sha, .. }) => {
                        this.ai.models_plugins.builtin_update_available = true;
                        this.ai.models_plugins.builtin_latest_sha = Some(latest_sha.clone());
                        if notify_on_result {
                            let short = if latest_sha.len() >= 7 {
                                &latest_sha[..7]
                            } else {
                                latest_sha.as_str()
                            };
                            this.show_toast(
                                SnackbarKind::Info,
                                format!("Built-in add-on updates available (@{short})."),
                                cx,
                            );
                        }
                    }
                    Ok(BuiltinUpdateCheck::UpToDate { commit_sha, .. }) => {
                        this.ai.models_plugins.builtin_update_available = false;
                        this.ai.models_plugins.builtin_latest_sha = Some(commit_sha.clone());
                        if notify_on_result {
                            let short = if commit_sha.len() >= 7 {
                                &commit_sha[..7]
                            } else {
                                commit_sha.as_str()
                            };
                            this.show_toast(
                                SnackbarKind::Success,
                                format!("Built-in add-ons are up to date (@{short})."),
                                cx,
                            );
                        }
                    }
                    Err(err) => {
                        if notify_on_result {
                            this.show_toast(SnackbarKind::Warning, err.to_string(), cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn spawn_builtin_plugins_update(&mut self, cx: &mut Context<Self>) {
        if self.ai.models_plugins.builtin_updating {
            return;
        }
        self.ai.models_plugins.builtin_updating = true;
        let plugins_dir = AppPaths::resolve().plugins_dir();
        let mut cfg = self.ai.plugin_config.clone();
        let repo = BuiltinPluginRepo::from_env();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let res = update_builtin_plugins(&plugins_dir, &mut cfg, &repo)
                .and_then(|report| cfg.save().map(|()| (report, cfg)));
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            let res = loop {
                match rx.try_recv() {
                    Ok(r) => break r,
                    Err(mpsc::TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(40))
                            .await;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        break Err(duckx_services::plugins::PluginError::Io(
                            "Built-in plugin update cancelled".into(),
                        ));
                    }
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.ai.models_plugins.builtin_updating = false;
                match res {
                    Ok((report, new_cfg)) => {
                        this.ai.plugin_config = new_cfg;
                        for rid in &report.removed_ids {
                            this.ai.prune_removed_plugin_cache(rid);
                        }
                        this.ai.models_plugins.builtin_sync_state = Some(report.state.clone());
                        this.ai.models_plugins.builtin_update_available = false;
                        this.ai.models_plugins.builtin_latest_sha =
                            report.state.commit_sha.clone();
                        this.refresh_models_plugins_snapshot();
                        this.nodes.node_errors.clear();
                        this.nodes.engine.invalidate_cache();
                        let count = report.installed.len();
                        let summary = if let Some(sha) = report.state.short_sha() {
                            format!("Updated {count} built-in add-on(s) (@{sha})")
                        } else {
                            format!("Updated {count} built-in add-on(s)")
                        };
                        this.spawn_plugin_schema_sync(Some(summary), cx);
                    }
                    Err(err) => {
                        this.show_toast(SnackbarKind::Error, err.to_string(), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn maybe_check_builtin_addons(&mut self, cx: &mut Context<Self>) {
        if !self.ai.models_plugins.builtin_check_attempted
            && std::env::var_os(crate::updater::DISABLE_STARTUP_CHECK_ENV).is_none()
        {
            self.spawn_builtin_plugins_check(false, cx);
        }
    }

    pub(crate) fn on_models_plugins_event(
        &mut self,
        event: ModelsPluginsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ModelsPluginsEvent::SelectSection(sec) => {
                self.ai.models_plugins.active_section = sec;
                if sec == ModelsPluginsSection::Providers {
                    self.maybe_auto_probe_ai_provider(cx);
                } else {
                    self.refresh_models_plugins_snapshot();
                }
            }
            ModelsPluginsEvent::SelectAddonsSection(sec) => {
                self.ai.models_plugins.active_addons_section = sec;
                self.refresh_addons_from_disk(cx);
                self.refresh_models_plugins_snapshot();
                self.maybe_probe_runtime_health(cx);
                if sec == AddonsSection::Builtin {
                    self.maybe_check_builtin_addons(cx);
                }
            }

            // ── Models & VRAM ────────────────────────────────────────────────
            ModelsPluginsEvent::RefreshModels => {
                self.refresh_models_plugins_snapshot();
                let count = self.ai.model_registry.entries().len();
                self.show_toast(
                    SnackbarKind::Success,
                    format!("Scanned {count} local model(s)."),
                    cx,
                );
            }
            ModelsPluginsEvent::OpenModelsFolder => {
                let dir = AppPaths::resolve().models_dir();
                let _ = ModelRegistry::ensure_standard_dirs(&dir);
                cx.reveal_path(&dir);
            }
            ModelsPluginsEvent::SelectCategory(cat) => {
                self.ai.models_plugins.selected_category = cat.to_string();
            }
            ModelsPluginsEvent::SearchChanged(q) => {
                self.ai.models_plugins.search_query = q;
            }
            ModelsPluginsEvent::DeleteLocalModel(id) => {
                match self.ai.model_registry.delete_local_model(id.as_ref()) {
                    Ok(()) => {
                        self.ai.refresh_model_registry();
                        self.show_toast(
                            SnackbarKind::Success,
                            format!("Deleted local model `{id}`."),
                            cx,
                        );
                    }
                    Err(err) => {
                        self.show_toast(SnackbarKind::Error, err, cx);
                    }
                }
            }
            ModelsPluginsEvent::ExtraPathCategoryChanged(cat) => {
                self.ai.models_plugins.extra_path_category = cat.to_string();
            }
            ModelsPluginsEvent::ExtraPathDraftChanged(path) => {
                self.ai.models_plugins.extra_path_draft = path;
            }
            ModelsPluginsEvent::BrowseExtraPath => {
                let rx = cx.prompt_for_paths(PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: Some("Select external model folder".into()),
                });
                cx.spawn(async move |this, cx| {
                    let outcome = picker_outcome(rx.await)
                        .map_picked(|paths: Vec<PathBuf>| paths.into_iter().next());
                    let _ = this.update(cx, |this, cx| {
                        match outcome {
                            PickerOutcome::Picked(path) => {
                                let path_str = path.to_string_lossy().into_owned();
                                let cat = this.ai.models_plugins.extra_path_category.clone();
                                if this.ai.config.add_extra_model_path(&cat, &path_str) {
                                    this.ai.config.save();
                                    this.ai.models_plugins.extra_path_draft.clear();
                                    this.refresh_models_plugins_snapshot();
                                    let count = this.ai.model_registry.entries().len();
                                    this.show_toast(
                                        SnackbarKind::Success,
                                        format!("Added model folder: {path_str} ({count} model(s) found)"),
                                        cx,
                                    );
                                } else {
                                    this.ai.models_plugins.extra_path_draft = path_str;
                                    this.show_toast(
                                        SnackbarKind::Info,
                                        "That folder is already configured for this category.",
                                        cx,
                                    );
                                }
                            }
                            PickerOutcome::Failed(msg) => {
                                this.show_toast(SnackbarKind::Error, msg, cx);
                            }
                            PickerOutcome::Cancelled => {}
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            ModelsPluginsEvent::AddExtraPath => {
                let cat = self.ai.models_plugins.extra_path_category.clone();
                let path = self.ai.models_plugins.extra_path_draft.trim().to_string();
                if path.is_empty() {
                    return;
                }
                if self.ai.config.add_extra_model_path(&cat, &path) {
                    self.ai.config.save();
                    self.ai.models_plugins.extra_path_draft.clear();
                    self.refresh_models_plugins_snapshot();
                    self.show_toast(
                        SnackbarKind::Success,
                        format!("Added shared `{cat}` folder: {path}"),
                        cx,
                    );
                } else {
                    self.show_toast(
                        SnackbarKind::Warning,
                        "That folder is already configured for this category.",
                        cx,
                    );
                }
            }
            ModelsPluginsEvent::RemoveExtraPath { category, path } => {
                if self
                    .ai
                    .config
                    .remove_extra_model_path(category.as_ref(), path.as_ref())
                {
                    self.ai.config.save();
                    self.refresh_models_plugins_snapshot();
                    self.show_toast(
                        SnackbarKind::Info,
                        format!("Removed shared `{category}` folder."),
                        cx,
                    );
                }
            }
            ModelsPluginsEvent::RefreshWorkerStatus => {
                self.refresh_models_plugins_snapshot();
                self.show_toast(
                    SnackbarKind::Info,
                    self.ai.models_plugins.worker_label.clone(),
                    cx,
                );
            }
            ModelsPluginsEvent::UnloadAllVram => {
                let worker = Arc::clone(&self.ai.python_worker);
                self.ai.models_plugins.busy = true;
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let res = worker.unload_all_models();
                    let _ = tx.send(res);
                });
                cx.spawn(async move |this, cx| {
                    let res = loop {
                        match rx.try_recv() {
                            Ok(r) => break r,
                            Err(mpsc::TryRecvError::Empty) => {
                                cx.background_executor()
                                    .timer(std::time::Duration::from_millis(30))
                                    .await;
                            }
                            Err(mpsc::TryRecvError::Disconnected) => {
                                break Err(duckx_services::plugins::PluginError::Worker(
                                    "Unload channel disconnected".into(),
                                ));
                            }
                        }
                    };
                    let _ = this.update(cx, |this, cx| {
                        this.ai.models_plugins.busy = false;
                        this.refresh_models_plugins_snapshot();
                        match res {
                            Ok(info) => {
                                this.nodes.engine.invalidate_cache();
                                this.show_toast(
                                    SnackbarKind::Success,
                                    format!(
                                        "Unloaded {} cached model(s) and cleared {} handle(s).",
                                        info.evicted_models, info.cleared_handles
                                    ),
                                    cx,
                                );
                            }
                            Err(err) => {
                                this.show_toast(SnackbarKind::Error, err.to_string(), cx);
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }

            // ── Python Add-ons ───────────────────────────────────────────────
            ModelsPluginsEvent::InstallAddonFromDisk => {
                let rx = cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: true,
                    multiple: false,
                    prompt: Some("Install Python Add-on (.py, .zip, or folder)".into()),
                });
                cx.spawn(async move |this, cx| {
                    let outcome = picker_outcome(rx.await)
                        .map_picked(|paths: Vec<PathBuf>| paths.into_iter().next());
                    let _ = this.update(cx, |this, cx| {
                        match outcome {
                            PickerOutcome::Picked(path) => {
                                let plugins_dir = AppPaths::resolve().plugins_dir();
                                match install_plugin_from_path(
                                    &path,
                                    &plugins_dir,
                                    &mut this.ai.plugin_config,
                                ) {
                                    Ok(addon) => {
                                        this.ai
                                            .plugin_config
                                            .set_enabled(&addon.manifest.id, true);
                                        let _ = this.ai.plugin_config.save();
                                        this.refresh_models_plugins_snapshot();
                                        this.nodes.engine.invalidate_cache();
                                        this.spawn_plugin_schema_sync(
                                            Some(format!(
                                                "Installed add-on `{}` v{}",
                                                addon.manifest.name, addon.manifest.version
                                            )),
                                            cx,
                                        );
                                    }
                                    Err(err) => {
                                        this.show_toast(SnackbarKind::Error, err.to_string(), cx);
                                    }
                                }
                            }
                            PickerOutcome::Failed(msg) => {
                                this.show_toast(SnackbarKind::Error, msg, cx);
                            }
                            PickerOutcome::Cancelled => {}
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            ModelsPluginsEvent::OpenPluginsFolder => {
                let dir = AppPaths::resolve().plugins_dir();
                let _ = fs::create_dir_all(&dir);
                cx.reveal_path(&dir);
            }
            ModelsPluginsEvent::OpenBuiltinPluginsFolder => {
                let dir = AppPaths::resolve().builtin_plugins_dir();
                let _ = fs::create_dir_all(&dir);
                cx.reveal_path(&dir);
            }
            ModelsPluginsEvent::OpenExternalPluginsFolder => {
                let dir = AppPaths::resolve().external_plugins_dir();
                let _ = fs::create_dir_all(&dir);
                cx.reveal_path(&dir);
            }
            ModelsPluginsEvent::CheckBuiltinUpdates => {
                self.refresh_addons_from_disk(cx);
                self.spawn_builtin_plugins_check(true, cx);
            }
            ModelsPluginsEvent::UpdateBuiltinAddons => {
                self.spawn_builtin_plugins_update(cx);
            }
            ModelsPluginsEvent::ReloadAddons => {
                self.refresh_models_plugins_snapshot();
                self.nodes.node_errors.clear();
                self.nodes.engine.invalidate_cache();
                if !self.ai.models_plugins.runtime.busy {
                    self.spawn_runtime_health_probe(false, false, cx);
                }
                self.spawn_plugin_schema_sync(Some("Reloaded add-ons".to_string()), cx);
            }
            ModelsPluginsEvent::CheckPython => {
                self.spawn_runtime_health_probe(false, true, cx);
            }
            ModelsPluginsEvent::RuntimeBackendChanged(raw) => {
                if let Some(backend) = ComputeBackend::parse(raw.as_ref()) {
                    self.ai.models_plugins.runtime.backend = backend;
                }
            }
            ModelsPluginsEvent::SetupManagedVenv => {
                self.spawn_setup_managed_venv(cx);
            }
            ModelsPluginsEvent::UseManagedVenv => {
                self.ai.models_plugins.python_path_draft.clear();
                self.ai.plugin_config.python_path = None;
                let _ = self.ai.plugin_config.save();
                self.ai.python_worker.shutdown();
                self.refresh_models_plugins_snapshot();
                self.spawn_runtime_health_probe(false, true, cx);
                self.spawn_plugin_schema_sync(None, cx);
            }
            ModelsPluginsEvent::ReinstallTorchBackend => {
                self.spawn_reinstall_torch_backend(cx);
            }
            ModelsPluginsEvent::CheckPackageUpdates => {
                self.spawn_runtime_health_probe(true, true, cx);
            }
            ModelsPluginsEvent::InstallAllMissingDeps => {
                let specs = self
                    .ai
                    .models_plugins
                    .runtime
                    .health
                    .as_ref()
                    .map(|h| h.missing_specs())
                    .unwrap_or_default();
                if specs.is_empty() {
                    self.show_toast(SnackbarKind::Info, "No missing packages to install.", cx);
                } else {
                    self.spawn_install_requirements(specs, false, cx);
                }
            }
            ModelsPluginsEvent::UpdateOutdatedPackages => {
                let specs = self
                    .ai
                    .models_plugins
                    .runtime
                    .health
                    .as_ref()
                    .map(|h| h.outdated_specs())
                    .unwrap_or_default();
                if specs.is_empty() {
                    self.show_toast(SnackbarKind::Info, "All packages are up to date.", cx);
                } else {
                    self.spawn_install_requirements(specs, true, cx);
                }
            }
            ModelsPluginsEvent::InstallAddonDeps(plugin_id) => {
                let specs = self
                    .ai
                    .models_plugins
                    .runtime
                    .health
                    .as_ref()
                    .and_then(|h| h.addon(plugin_id.as_ref()))
                    .map(|a| a.missing_specs.clone())
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| {
                        self.ai
                            .installed_plugins
                            .iter()
                            .find(|p| p.manifest.id.eq_ignore_ascii_case(plugin_id.as_ref()))
                            .map(|p| p.manifest.requirements.clone())
                            .unwrap_or_default()
                    });
                if specs.is_empty() {
                    self.show_toast(
                        SnackbarKind::Info,
                        format!("No packages needed for `{plugin_id}`."),
                        cx,
                    );
                } else {
                    self.spawn_install_requirements(specs, false, cx);
                }
            }
            ModelsPluginsEvent::InstallSinglePackage { spec, upgrade } => {
                self.spawn_install_requirements(vec![spec.to_string()], upgrade, cx);
            }
            ModelsPluginsEvent::PythonPathChanged(raw) => {
                self.ai.models_plugins.python_path_draft = raw.clone();
                let trimmed = raw.trim();
                self.ai.plugin_config.python_path =
                    (!trimmed.is_empty()).then(|| trimmed.to_string());
                let _ = self.ai.plugin_config.save();
                self.ai.python_worker.shutdown();
                self.refresh_models_plugins_snapshot();
                self.spawn_runtime_health_probe(false, false, cx);
            }
            ModelsPluginsEvent::BrowsePythonPath => {
                let rx = cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some("Select Python executable (python / python.exe)".into()),
                });
                cx.spawn(async move |this, cx| {
                    let outcome = picker_outcome(rx.await)
                        .map_picked(|paths: Vec<PathBuf>| paths.into_iter().next());
                    let _ = this.update(cx, |this, cx| {
                        match outcome {
                            PickerOutcome::Picked(path) => {
                                let s = path.to_string_lossy().into_owned();
                                this.ai.models_plugins.python_path_draft = s.clone();
                                this.ai.plugin_config.python_path = Some(s);
                                let _ = this.ai.plugin_config.save();
                                this.ai.python_worker.shutdown();
                                this.refresh_models_plugins_snapshot();
                            }
                            PickerOutcome::Failed(msg) => {
                                this.show_toast(SnackbarKind::Error, msg, cx);
                            }
                            PickerOutcome::Cancelled => {}
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            ModelsPluginsEvent::SetMaxLoadedModels(max) => {
                self.ai.plugin_config.max_loaded_models = max.clamp(1, 16) as usize;
                let _ = self.ai.plugin_config.save();
                self.ai.python_worker.mark_plugins_dirty();
            }
            ModelsPluginsEvent::ToggleAddon { id, enabled } => {
                self.ai.plugin_config.set_enabled(id.as_ref(), enabled);
                let _ = self.ai.plugin_config.save();
                self.refresh_models_plugins_snapshot();
                self.nodes.node_errors.clear();
                self.nodes.engine.invalidate_cache();
                self.show_toast(
                    SnackbarKind::Info,
                    format!(
                        "{} add-on `{id}`.",
                        if enabled { "Enabled" } else { "Disabled" }
                    ),
                    cx,
                );
                if enabled
                    && (self.ai.plugin_schemas_stale() || self.ai.python_worker.is_running())
                {
                    self.spawn_plugin_schema_sync(None, cx);
                }
            }
            ModelsPluginsEvent::RemoveAddon(id) => {
                let plugins_dir = AppPaths::resolve().plugins_dir();
                match remove_plugin(id.as_ref(), &plugins_dir, &mut self.ai.plugin_config) {
                    Ok(()) => {
                        let _ = self.ai.plugin_config.save();
                        self.ai.prune_removed_plugin_cache(id.as_ref());
                        self.nodes.node_errors.clear();
                        self.refresh_models_plugins_snapshot();
                        self.nodes.engine.invalidate_cache();
                        self.show_toast(
                            SnackbarKind::Success,
                            format!("Uninstalled add-on `{id}`."),
                            cx,
                        );
                    }
                    Err(err) => {
                        self.show_toast(SnackbarKind::Error, err.to_string(), cx);
                    }
                }
            }

            // ── Tool Routing & Workflow Presets ──────────────────────────────
            ModelsPluginsEvent::SetToolBinding { tool_id, value } => {
                let target = decode_tool_target_value(value.as_ref());
                if tool_id.as_ref() == TOOL_OCR {
                    self.ai
                        .config
                        .set_ocr_target(target.unwrap_or_else(ModelTarget::native_default_ocr));
                } else {
                    self.ai.config.set_tool_target(tool_id.as_ref(), target);
                }
                self.ai.config.save();
                self.show_toast(
                    SnackbarKind::Success,
                    format!("Updated default backend for `{tool_id}`."),
                    cx,
                );
            }
            ModelsPluginsEvent::PresetNameDraftChanged(name) => {
                self.ai.models_plugins.preset_name_draft = name;
            }
            ModelsPluginsEvent::PresetToolDraftChanged(tool) => {
                self.ai.models_plugins.preset_tool_draft = tool.to_string();
            }
            ModelsPluginsEvent::SaveSelectedNodesAsPreset => {
                let selected = self.selected_node_ids_for_preset();
                if selected.is_empty() {
                    self.show_toast(
                        SnackbarKind::Warning,
                        "Select one or more nodes on the canvas first.",
                        cx,
                    );
                    cx.notify();
                    return;
                }
                let name = self.ai.models_plugins.preset_name_draft.trim().to_string();
                let tool_id = (!self.ai.models_plugins.preset_tool_draft.trim().is_empty())
                    .then(|| self.ai.models_plugins.preset_tool_draft.trim().to_string());
                match create_preset_from_document(
                    self.session.document(),
                    &selected,
                    name,
                    "",
                    tool_id,
                ) {
                    Ok(preset) => {
                        let dir = AppPaths::resolve().presets_dir();
                        match save_preset_in(&dir, &preset) {
                            Ok(_) => {
                                self.ai.models_plugins.preset_name_draft.clear();
                                self.ai.models_plugins.refresh_presets();
                                self.show_toast(
                                    SnackbarKind::Success,
                                    format!(
                                        "Saved workflow preset `{}` ({} nodes). Available in Shift+A.",
                                        preset.name, preset.node_count
                                    ),
                                    cx,
                                );
                            }
                            Err(err) => {
                                self.show_toast(SnackbarKind::Error, err.to_string(), cx);
                            }
                        }
                    }
                    Err(err) => {
                        self.show_toast(SnackbarKind::Error, err.to_string(), cx);
                    }
                }
            }
            ModelsPluginsEvent::InsertPresetOnCanvas(preset_id) => {
                self.chrome.settings_open = false;
                self.insert_workflow_preset(preset_id.as_ref(), Some(window), cx);
            }
            ModelsPluginsEvent::DeletePreset(preset_id) => {
                let dir = AppPaths::resolve().presets_dir();
                match delete_preset_in(&dir, preset_id.as_ref()) {
                    Ok(()) => {
                        self.ai.models_plugins.refresh_presets();
                        self.show_toast(
                            SnackbarKind::Info,
                            format!("Deleted workflow preset `{preset_id}`."),
                            cx,
                        );
                    }
                    Err(err) => {
                        self.show_toast(SnackbarKind::Error, err.to_string(), cx);
                    }
                }
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_target_value_round_trips_every_variant() {
        assert_eq!(
            encode_tool_target_value(TOOL_OCR, None),
            "native:openthaiv2"
        );
        assert_eq!(
            encode_tool_target_value(TOOL_TRANSLATE, None),
            "default"
        );
        assert_eq!(decode_tool_target_value("default"), None);

        let prov = ModelTarget::provider(Some("builtin:ollama".into()), None);
        let enc_prov = encode_tool_target_value(TOOL_OCR, Some(&prov));
        assert_eq!(enc_prov, "provider:builtin:ollama");
        assert_eq!(decode_tool_target_value(&enc_prov), Some(prov));

        let file = ModelTarget::local_file("upscale", "realesrgan_x4.onnx");
        let enc_file = encode_tool_target_value(TOOL_UPSCALE, Some(&file));
        assert_eq!(enc_file, "file:upscale/realesrgan_x4.onnx");
        assert_eq!(decode_tool_target_value(&enc_file), Some(file));

        let preset = ModelTarget::workflow_preset("upscale-2x-sharp");
        let enc_preset = encode_tool_target_value(TOOL_UPSCALE, Some(&preset));
        assert_eq!(enc_preset, "preset:upscale-2x-sharp");
        assert_eq!(decode_tool_target_value(&enc_preset), Some(preset));
    }
}
