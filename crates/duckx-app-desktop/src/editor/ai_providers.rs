//! Settings → AI Providers editor state and live connection probe.

use std::collections::{BTreeMap, BTreeSet};

use gpui::{Context, SharedString};
use gpui_duckx::{
    AiKeyStatus, AiProtocolOption, AiProviderOption, AiProvidersEvent, AiProvidersProps,
    AiStatusTone,
};

use super::Editor;
use super::models_plugins::ModelsPluginsUiState;
use crate::ai::{self, AiConfig, AiProviderKind, KeySource};
use duckx_services::models::ModelRegistry;
use duckx_services::plugins::{
    InstalledPlugin, PluginConfig, PluginEventHookSchema, PluginExporterSchema,
    PluginImporterSchema, PluginNodeSchema, PluginObjectSchema, PluginSchemaCache,
    PluginScriptSchema, PluginUiExtensionBundle, SharedPythonWorker, SyncPluginsResponse,
    discover_default_plugins, ensure_plugin_dirs, seed_builtin_plugins_if_empty,
};
use std::sync::Arc;

pub(crate) struct AiProvidersUiState {
    pub(crate) config: AiConfig,
    pub(crate) model_registry: ModelRegistry,
    pub(crate) plugin_config: PluginConfig,
    pub(crate) installed_plugins: Vec<InstalledPlugin>,
    pub(crate) plugin_schema_cache: PluginSchemaCache,
    pub(crate) plugin_nodes: Vec<PluginNodeSchema>,
    pub(crate) plugin_objects: Vec<PluginObjectSchema>,
    pub(crate) plugin_scripts: Vec<PluginScriptSchema>,
    pub(crate) plugin_event_hooks: Vec<PluginEventHookSchema>,
    pub(crate) plugin_importers: Vec<PluginImporterSchema>,
    pub(crate) plugin_exporters: Vec<PluginExporterSchema>,
    pub(crate) plugin_ui: PluginUiExtensionBundle,
    pub(crate) plugin_load_errors: BTreeMap<String, String>,
    pub(crate) python_worker: Arc<SharedPythonWorker>,
    pub(crate) models_plugins: ModelsPluginsUiState,
    api_key_revealed: bool,
    add_provider_open: bool,
    add_provider_draft: String,
    add_provider_error: Option<String>,
    custom_name_draft: String,
    discovered_models: Vec<String>,
    testing: bool,
    probe_generation: u64,
    status: Option<(AiStatusTone, SharedString)>,
    auto_probed_endpoint: Option<String>,
}

impl AiProvidersUiState {
    pub(crate) fn load() -> Self {
        let config = AiConfig::load();
        let model_registry = ModelRegistry::scan_default(&config.extra_model_paths);
        let mut plugin_config = PluginConfig::load();
        let plugins_dir = duckx_core::AppPaths::resolve().plugins_dir();
        let _ = ensure_plugin_dirs(&plugins_dir);
        if seed_builtin_plugins_if_empty(&plugins_dir, &mut plugin_config).is_some() {
            let _ = plugin_config.save();
        }
        let installed_plugins = discover_default_plugins(&plugin_config);
        let plugin_schema_cache = PluginSchemaCache::load();
        let plugin_nodes = plugin_schema_cache.collect_enabled_nodes(&installed_plugins);
        let plugin_objects = plugin_schema_cache.collect_enabled_objects(&installed_plugins);
        let plugin_scripts = plugin_schema_cache.collect_enabled_scripts(&installed_plugins);
        let plugin_event_hooks = plugin_schema_cache.collect_enabled_event_hooks(&installed_plugins);
        let plugin_importers = plugin_schema_cache.collect_enabled_importers(&installed_plugins);
        let plugin_exporters = plugin_schema_cache.collect_enabled_exporters(&installed_plugins);
        let plugin_ui = plugin_schema_cache.collect_enabled_ui(&installed_plugins);
        let python_worker = Arc::new(SharedPythonWorker::from_default_paths(
            config.extra_model_paths.clone(),
        ));
        let models_plugins = ModelsPluginsUiState::load(plugin_config.python_path.as_deref());
        let custom_name_draft = config
            .active_named()
            .map(|idx| config.named[idx].name.clone())
            .unwrap_or_default();
        Self {
            config,
            model_registry,
            plugin_config,
            installed_plugins,
            plugin_schema_cache,
            plugin_nodes,
            plugin_objects,
            plugin_scripts,
            plugin_event_hooks,
            plugin_importers,
            plugin_exporters,
            plugin_ui,
            plugin_load_errors: BTreeMap::new(),
            python_worker,
            models_plugins,
            api_key_revealed: false,
            add_provider_open: false,
            add_provider_draft: String::new(),
            add_provider_error: None,
            custom_name_draft,
            discovered_models: Vec::new(),
            testing: false,
            probe_generation: 0,
            status: None,
            auto_probed_endpoint: None,
        }
    }

    pub(crate) fn refresh_model_registry(&mut self) {
        self.model_registry = ModelRegistry::scan_default(&self.config.extra_model_paths);
        self.refresh_plugins();
    }

    pub(crate) fn refresh_plugins(&mut self) {
        self.plugin_config = PluginConfig::load();
        self.installed_plugins = discover_default_plugins(&self.plugin_config);
        self.plugin_load_errors.retain(|id, _| {
            self.installed_plugins
                .iter()
                .any(|p| p.manifest.id.eq_ignore_ascii_case(id))
        });
        self.plugin_nodes = self
            .plugin_schema_cache
            .collect_enabled_nodes(&self.installed_plugins);
        self.plugin_objects = self
            .plugin_schema_cache
            .collect_enabled_objects(&self.installed_plugins);
        self.plugin_scripts = self
            .plugin_schema_cache
            .collect_enabled_scripts(&self.installed_plugins);
        self.plugin_event_hooks = self
            .plugin_schema_cache
            .collect_enabled_event_hooks(&self.installed_plugins);
        self.plugin_importers = self
            .plugin_schema_cache
            .collect_enabled_importers(&self.installed_plugins);
        self.plugin_exporters = self
            .plugin_schema_cache
            .collect_enabled_exporters(&self.installed_plugins);
        self.plugin_ui = self
            .plugin_schema_cache
            .collect_enabled_ui(&self.installed_plugins);
        self.python_worker
            .set_extra_model_paths(self.config.extra_model_paths.clone());
        self.python_worker.mark_plugins_dirty();
    }

    pub(crate) fn apply_worker_sync(&mut self, sync: &SyncPluginsResponse) {
        self.plugin_load_errors = sync.errors.clone();
        self.plugin_schema_cache.apply_sync_complete(
            &self.installed_plugins,
            &sync.nodes,
            &sync.tools,
            &sync.objects,
            &sync.scripts,
            &sync.event_hooks,
            &sync.importers,
            &sync.exporters,
            &sync.ui,
            &sync.errors,
        );
        let _ = self.plugin_schema_cache.save();
        self.plugin_nodes = self
            .plugin_schema_cache
            .collect_enabled_nodes(&self.installed_plugins);
        self.plugin_objects = self
            .plugin_schema_cache
            .collect_enabled_objects(&self.installed_plugins);
        self.plugin_scripts = self
            .plugin_schema_cache
            .collect_enabled_scripts(&self.installed_plugins);
        self.plugin_event_hooks = self
            .plugin_schema_cache
            .collect_enabled_event_hooks(&self.installed_plugins);
        self.plugin_importers = self
            .plugin_schema_cache
            .collect_enabled_importers(&self.installed_plugins);
        self.plugin_exporters = self
            .plugin_schema_cache
            .collect_enabled_exporters(&self.installed_plugins);
        self.plugin_ui = self
            .plugin_schema_cache
            .collect_enabled_ui(&self.installed_plugins);
    }

    pub(crate) fn prune_removed_plugin_cache(&mut self, plugin_id: &str) {
        self.plugin_load_errors
            .retain(|k, _| !k.eq_ignore_ascii_case(plugin_id));
        self.plugin_schema_cache.remove_plugin(plugin_id);
        let _ = self.plugin_schema_cache.save();
        self.plugin_nodes = self
            .plugin_schema_cache
            .collect_enabled_nodes(&self.installed_plugins);
        self.plugin_objects = self
            .plugin_schema_cache
            .collect_enabled_objects(&self.installed_plugins);
        self.plugin_scripts = self
            .plugin_schema_cache
            .collect_enabled_scripts(&self.installed_plugins);
        self.plugin_event_hooks = self
            .plugin_schema_cache
            .collect_enabled_event_hooks(&self.installed_plugins);
        self.plugin_importers = self
            .plugin_schema_cache
            .collect_enabled_importers(&self.installed_plugins);
        self.plugin_exporters = self
            .plugin_schema_cache
            .collect_enabled_exporters(&self.installed_plugins);
        self.plugin_ui = self
            .plugin_schema_cache
            .collect_enabled_ui(&self.installed_plugins);
    }

    pub(crate) fn plugin_object_for_schema(
        &self,
        schema: &PluginObjectSchema,
    ) -> duckx_core::PluginObject {
        let plugin_name = self
            .installed_plugins
            .iter()
            .find(|p| p.manifest.id.eq_ignore_ascii_case(&schema.plugin_id))
            .map(|p| p.manifest.name.as_str())
            .unwrap_or("");
        schema.to_plugin_object(plugin_name)
    }

    pub(crate) fn custom_node_data_for_schema(
        &self,
        schema: &PluginNodeSchema,
    ) -> duckx_core::CustomNodeData {
        let plugin_name = self
            .installed_plugins
            .iter()
            .find(|p| p.manifest.id.eq_ignore_ascii_case(&schema.plugin_id))
            .map(|p| p.manifest.name.as_str())
            .unwrap_or("");
        schema.to_custom_node_data_with_plugin(plugin_name)
    }

    pub(crate) fn plugin_schemas_stale(&self) -> bool {
        !self.installed_plugins.is_empty()
            && self
                .plugin_schema_cache
                .needs_sync(&self.installed_plugins)
    }

    pub(crate) fn probe_key(&self) -> String {
        format!(
            "{} {}",
            self.config.active_provider_id(),
            self.config.endpoint()
        )
    }

    fn clear_probe_state(&mut self) {
        self.probe_generation = self.probe_generation.wrapping_add(1);
        self.testing = false;
        self.discovered_models.clear();
        self.status = None;
        self.auto_probed_endpoint = None;
    }

    fn sync_custom_name_draft(&mut self) {
        self.custom_name_draft = self
            .config
            .active_named()
            .map(|idx| self.config.named[idx].name.clone())
            .unwrap_or_default();
    }

    pub(crate) fn is_testing(&self) -> bool {
        self.testing
    }

    pub(crate) fn active_provider_label(&self) -> String {
        self.config
            .active_named()
            .map(|idx| self.config.named[idx].name.clone())
            .unwrap_or_else(|| self.config.provider.label().to_string())
    }

    pub(crate) fn available_models(&self) -> Vec<String> {
        let mut seen = BTreeSet::new();
        let mut models = Vec::new();
        let mut push_model = |m: &str| {
            let trimmed = m.trim();
            if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
                models.push(trimmed.to_string());
            }
        };
        for m in &self.discovered_models {
            push_model(m);
        }
        if let Some(idx) = self.config.active_named() {
            for m in &self.config.named[idx].models {
                push_model(m);
            }
        }
        for m in self.config.recent_models() {
            push_model(m);
        }
        push_model(&self.config.model);
        models
    }

    pub(crate) fn props(&self) -> AiProvidersProps {
        let mut providers: Vec<AiProviderOption> = AiProviderKind::ALL
            .iter()
            .map(|kind| AiProviderOption {
                id: format!("builtin:{}", kind.as_str()).into(),
                label: kind.label().into(),
                description: Some(kind.description().into()),
                is_local: kind.is_local(),
                is_custom: false,
            })
            .collect();

        for entry in &self.config.named {
            providers.push(AiProviderOption {
                id: format!("named:{}", entry.name).into(),
                label: entry.name.clone().into(),
                description: Some(format!("Custom · {}", entry.kind.label()).into()),
                is_local: entry.kind.is_local(),
                is_custom: true,
            });
        }

        let protocols: Vec<AiProtocolOption> = AiProviderKind::ALL
            .iter()
            .map(|kind| AiProtocolOption {
                id: kind.as_str().into(),
                label: kind.label().into(),
            })
            .collect();

        let active_named = self.config.active_named();
        let active_is_custom = active_named.is_some();
        let custom_key_env = active_named
            .map(|idx| self.config.named[idx].api_key_env.clone())
            .unwrap_or_default();

        let available_models: Vec<SharedString> = self
            .available_models()
            .into_iter()
            .map(Into::into)
            .collect();

        let (_, key_source) = self.config.resolved_api_key();
        let key_status = match key_source {
            KeySource::None => AiKeyStatus::None,
            KeySource::Saved => AiKeyStatus::Saved,
            KeySource::Env(var) => AiKeyStatus::Env(var.into()),
        };

        AiProvidersProps {
            providers,
            protocols,
            active_provider_id: self.config.active_provider_id().into(),
            active_protocol_id: self.config.provider.as_str().into(),
            active_is_local: self.config.provider.is_local(),
            active_is_custom,
            active_website_url: Some(self.config.provider.website_url().into()),
            default_server: self.config.provider.default_server().into(),
            server: self.config.server.clone().into(),
            model: self.config.model.clone().into(),
            image_model: self.config.image_model.clone().into(),
            available_models,
            api_key: self.config.api_key.clone().into(),
            api_key_revealed: self.api_key_revealed,
            key_status,
            streaming: self.config.streaming,
            max_tokens: self.config.max_tokens.clone().into(),
            timeout_secs: self.config.resolved_timeout(),
            retries: self.config.resolved_retries(),
            show_ollama_options: self.config.provider == AiProviderKind::Ollama,
            context_size: self.config.context_size.clone().into(),
            think: self.config.think,
            show_openrouter_options: self.config.provider == AiProviderKind::OpenRouter,
            openrouter_app_name: self.config.openrouter_app_name.clone().into(),
            openrouter_referer: self.config.openrouter_referer.clone().into(),
            custom_name_draft: self.custom_name_draft.clone().into(),
            custom_key_env: custom_key_env.into(),
            add_provider_open: self.add_provider_open,
            add_provider_draft: self.add_provider_draft.clone().into(),
            add_provider_error: self.add_provider_error.clone().map(Into::into),
            testing: self.testing,
            status: self.status.clone(),
        }
    }
}

impl Editor {
    pub(crate) fn on_ai_provider_event(&mut self, event: AiProvidersEvent, cx: &mut Context<Self>) {
        match event {
            AiProvidersEvent::SelectProvider(id) => {
                if self.ai.config.select_by_id(id.as_ref()) {
                    self.ai.api_key_revealed = false;
                    self.ai.add_provider_open = false;
                    self.ai.add_provider_error = None;
                    self.ai.sync_custom_name_draft();
                    self.ai.clear_probe_state();
                    self.ai.config.save();
                    self.maybe_auto_probe_ai_provider(cx);
                }
            }
            AiProvidersEvent::OpenAddProvider => {
                self.ai.add_provider_open = true;
                self.ai.add_provider_draft.clear();
                self.ai.add_provider_error = None;
            }
            AiProvidersEvent::CancelAddProvider => {
                self.ai.add_provider_open = false;
                self.ai.add_provider_draft.clear();
                self.ai.add_provider_error = None;
            }
            AiProvidersEvent::AddProviderDraftChanged(draft) => {
                self.ai.add_provider_draft = draft;
                self.ai.add_provider_error = None;
            }
            AiProvidersEvent::ConfirmAddProvider => {
                let draft = self.ai.add_provider_draft.clone();
                match self.ai.config.add_named(&draft) {
                    Ok(()) => {
                        self.ai.add_provider_open = false;
                        self.ai.add_provider_draft.clear();
                        self.ai.add_provider_error = None;
                        self.ai.api_key_revealed = false;
                        self.ai.sync_custom_name_draft();
                        self.ai.clear_probe_state();
                        self.ai.config.save();
                        self.maybe_auto_probe_ai_provider(cx);
                    }
                    Err(err) => {
                        self.ai.add_provider_error = Some(err);
                    }
                }
            }
            AiProvidersEvent::CustomNameChanged(draft) => {
                self.ai.custom_name_draft = draft;
            }
            AiProvidersEvent::CustomNameCommit(raw) => match self.ai.config.rename_named(&raw) {
                Ok(true) => {
                    self.ai.sync_custom_name_draft();
                    self.ai.config.save();
                }
                Ok(false) => {
                    self.ai.sync_custom_name_draft();
                }
                Err(err) => {
                    self.ai.sync_custom_name_draft();
                    self.ai.status = Some((AiStatusTone::Error, err.into()));
                }
            },
            AiProvidersEvent::SetCustomProtocol(proto_id) => {
                if let Some(kind) = AiProviderKind::parse(proto_id.as_ref())
                    && self.ai.config.set_named_kind(kind)
                {
                    self.ai.clear_probe_state();
                    self.ai.config.save();
                    self.maybe_auto_probe_ai_provider(cx);
                }
            }
            AiProvidersEvent::SetCustomKeyEnv(env_name) => {
                if self.ai.config.set_named_key_env(&env_name) {
                    self.ai.config.save();
                }
            }
            AiProvidersEvent::DeleteCustomProvider => {
                if self.ai.config.delete_named().is_some() {
                    self.ai.api_key_revealed = false;
                    self.ai.sync_custom_name_draft();
                    self.ai.clear_probe_state();
                    self.ai.config.save();
                    self.maybe_auto_probe_ai_provider(cx);
                }
            }
            AiProvidersEvent::ServerChanged(server) => {
                self.ai.config.server = server;
                self.ai.clear_probe_state();
                self.ai.config.save();
            }
            AiProvidersEvent::ResetServer => {
                self.ai.config.server.clear();
                self.ai.clear_probe_state();
                self.ai.config.save();
                self.maybe_auto_probe_ai_provider(cx);
            }
            AiProvidersEvent::ModelChanged(model) => {
                self.ai.config.model = model;
                self.ai.config.remember_current();
                self.ai.config.save();
            }
            AiProvidersEvent::SelectModel(model) => {
                self.ai.config.model = model.to_string();
                self.ai.config.remember_current();
                self.ai.config.save();
            }
            AiProvidersEvent::ImageModelChanged(model) => {
                self.ai.config.image_model = model;
                self.ai.config.save();
            }
            AiProvidersEvent::SelectImageModel(model) => {
                self.ai.config.image_model = model.to_string();
                self.ai.config.remember_model(&self.ai.config.image_model.clone());
                self.ai.config.save();
            }
            AiProvidersEvent::ApiKeyChanged(key) => {
                self.ai.config.api_key = key;
                self.ai.config.save();
            }
            AiProvidersEvent::ToggleApiKeyVisible => {
                self.ai.api_key_revealed = !self.ai.api_key_revealed;
            }
            AiProvidersEvent::TestConnection => {
                self.start_ai_connection_test(cx);
                return;
            }
            AiProvidersEvent::SetStreaming(on) => {
                self.ai.config.streaming = on;
                self.ai.config.save();
            }
            AiProvidersEvent::MaxTokensChanged(val) => {
                self.ai.config.max_tokens = val;
                self.ai.config.save();
            }
            AiProvidersEvent::SetTimeoutSecs(secs) => {
                self.ai.config.request_timeout = secs;
                self.ai.config.sanitize();
                self.ai.config.save();
            }
            AiProvidersEvent::SetRetries(retries) => {
                self.ai.config.retries = retries;
                self.ai.config.sanitize();
                self.ai.config.save();
            }
            AiProvidersEvent::ContextSizeChanged(size) => {
                self.ai.config.context_size = size;
                self.ai.config.save();
            }
            AiProvidersEvent::SetThink(on) => {
                self.ai.config.think = on;
                self.ai.config.save();
            }
            AiProvidersEvent::OpenRouterAppNameChanged(name) => {
                self.ai.config.openrouter_app_name = name;
                self.ai.config.save();
            }
            AiProvidersEvent::OpenRouterRefererChanged(referer) => {
                self.ai.config.openrouter_referer = referer;
                self.ai.config.save();
            }
            AiProvidersEvent::OpenWebsite(url) => {
                cx.open_url(url.as_ref());
                return;
            }
        }
        cx.notify();
    }

    pub(crate) fn maybe_auto_probe_ai_provider(&mut self, cx: &mut Context<Self>) {
        if self.ai.testing {
            return;
        }
        let key = self.ai.probe_key();
        if self.ai.auto_probed_endpoint.as_deref() == Some(key.as_str()) {
            return;
        }
        self.start_ai_connection_test(cx);
    }

    pub(crate) fn start_ai_connection_test(&mut self, cx: &mut Context<Self>) {
        self.ai.probe_generation = self.ai.probe_generation.wrapping_add(1);
        let generation = self.ai.probe_generation;
        self.ai.testing = true;
        self.ai.auto_probed_endpoint = Some(self.ai.probe_key());
        let cfg = self.ai.config.clone();
        let endpoint = cfg.endpoint();
        self.ai.status = Some((
            AiStatusTone::Info,
            format!("Connecting to {endpoint}…").into(),
        ));

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { ai::list_models(&cfg) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.finish_ai_connection_test(generation, result, cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn finish_ai_connection_test(
        &mut self,
        generation: u64,
        result: Result<Vec<String>, String>,
        cx: &mut Context<Self>,
    ) {
        if self.ai.probe_generation != generation {
            return;
        }
        self.ai.testing = false;
        match result {
            Ok(models) => {
                let count = models.len();
                self.ai.discovered_models = models.clone();
                if self.ai.config.model.trim().is_empty()
                    && let Some(first) = models.first()
                {
                    self.ai.config.model = first.clone();
                }
                self.ai.config.remember_current();
                self.ai.config.save();

                self.ai.status = Some(if count == 0 {
                    (
                        AiStatusTone::Warning,
                        "Connected to server, but no models are loaded".into(),
                    )
                } else {
                    let noun = if count == 1 { "model" } else { "models" };
                    (
                        AiStatusTone::Success,
                        format!("Connected — {count} {noun} available").into(),
                    )
                });
            }
            Err(err) => {
                self.ai.discovered_models.clear();
                self.ai.status = Some((AiStatusTone::Error, err.into()));
            }
        }
        cx.notify();
    }

    pub(crate) fn addon_node_fault(
        &self,
        obj_id: duckx_core::ObjectId,
        custom: &duckx_core::CustomNodeData,
    ) -> Option<AddonNodeFault> {
        let runtime_err = self.nodes.node_errors.get(&obj_id).map(String::as_str);
        classify_addon_node_fault(
            custom,
            &self.ai.installed_plugins,
            &self.ai.plugin_nodes,
            &self.ai.plugin_schema_cache,
            &self.ai.plugin_load_errors,
            self.ai.plugin_schemas_stale(),
            runtime_err,
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AddonFaultKind {
    Missing,
    Disabled { plugin_id: String },
    LoadError(String),
    RuntimeError(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AddonNodeFault {
    pub(crate) addon_name: String,
    pub(crate) kind: AddonFaultKind,
}

impl AddonNodeFault {
    pub(crate) fn badge_label(&self) -> &'static str {
        match &self.kind {
            AddonFaultKind::Missing => "Missing",
            AddonFaultKind::Disabled { .. } => "Disabled",
            AddonFaultKind::LoadError(_) | AddonFaultKind::RuntimeError(_) => "Error",
        }
    }

    pub(crate) fn message(&self) -> String {
        match &self.kind {
            AddonFaultKind::Missing => {
                "Add-on not installed or node type unavailable".to_string()
            }
            AddonFaultKind::Disabled { .. } => "Add-on is currently disabled".to_string(),
            AddonFaultKind::LoadError(err) => format!("Add-on failed to load: {err}"),
            AddonFaultKind::RuntimeError(err) => err.clone(),
        }
    }

    pub(crate) fn is_disconnected(&self) -> bool {
        matches!(
            self.kind,
            AddonFaultKind::Missing
                | AddonFaultKind::Disabled { .. }
                | AddonFaultKind::LoadError(_)
        )
    }
}

pub(crate) fn classify_addon_node_fault(
    custom: &duckx_core::CustomNodeData,
    installed_plugins: &[InstalledPlugin],
    plugin_nodes: &[PluginNodeSchema],
    schema_cache: &duckx_services::plugins::PluginSchemaCache,
    load_errors: &BTreeMap<String, String>,
    schemas_stale: bool,
    runtime_error: Option<&str>,
) -> Option<AddonNodeFault> {
    let plugin_id = if !custom.plugin_id.trim().is_empty() {
        custom.plugin_id.trim().to_string()
    } else if let Some(n) = plugin_nodes.iter().find(|n| n.type_id == custom.type_id) {
        n.plugin_id.clone()
    } else if let Some((pid, _)) = schema_cache
        .entries
        .iter()
        .find(|(_, entry)| entry.nodes.iter().any(|n| n.type_id == custom.type_id))
    {
        pid.clone()
    } else {
        String::new()
    };

    let matched_plugin = if !plugin_id.is_empty() {
        installed_plugins
            .iter()
            .find(|p| p.manifest.id.eq_ignore_ascii_case(&plugin_id))
    } else {
        None
    };

    let addon_name = if let Some(p) = matched_plugin {
        p.manifest.name.clone()
    } else if !custom.plugin_name.trim().is_empty() {
        custom.plugin_name.trim().to_string()
    } else if !plugin_id.is_empty() {
        plugin_id.clone()
    } else if !custom.title.trim().is_empty() {
        custom.title.trim().to_string()
    } else {
        custom.type_id.clone()
    };

    if !plugin_id.is_empty()
        && let Some((_, err)) = load_errors
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(&plugin_id))
    {
        return Some(AddonNodeFault {
            addon_name,
            kind: AddonFaultKind::LoadError(err.clone()),
        });
    }

    let node_available = plugin_nodes.iter().any(|n| n.type_id == custom.type_id);
    if let Some(p) = matched_plugin {
        if !p.enabled {
            return Some(AddonNodeFault {
                addon_name,
                kind: AddonFaultKind::Disabled {
                    plugin_id: p.manifest.id.clone(),
                },
            });
        }
        if !node_available && !schemas_stale {
            return Some(AddonNodeFault {
                addon_name,
                kind: AddonFaultKind::Missing,
            });
        }
    } else if !node_available
        && (!schemas_stale || !plugin_id.is_empty() || installed_plugins.is_empty())
    {
        return Some(AddonNodeFault {
            addon_name,
            kind: AddonFaultKind::Missing,
        });
    }

    if let Some(err) = runtime_error {
        return Some(AddonNodeFault {
            addon_name,
            kind: AddonFaultKind::RuntimeError(err.to_string()),
        });
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_services::plugins::{PluginManifest, PluginSchemaCache, PluginSource};
    use std::path::PathBuf;

    fn sample_plugin(id: &str, name: &str, enabled: bool) -> InstalledPlugin {
        InstalledPlugin {
            manifest: PluginManifest {
                id: id.to_string(),
                name: name.to_string(),
                version: "1.0.0".to_string(),
                author: String::new(),
                description: String::new(),
                category: "Examples".to_string(),
                entry: "__init__.py".to_string(),
                python_requires: String::new(),
                requirements: Vec::new(),
                capabilities: Vec::new(),
            },
            source: PluginSource::SingleFile {
                entry: PathBuf::from(format!("{id}.py")),
            },
            origin: duckx_services::plugins::PluginOrigin::External,
            enabled,
            warning: None,
        }
    }

    fn sample_schema(plugin_id: &str, type_id: &str) -> PluginNodeSchema {
        PluginNodeSchema {
            type_id: type_id.to_string(),
            title: "Hello".to_string(),
            category: "Examples".to_string(),
            description: String::new(),
            schema_version: 1,
            sockets: Vec::new(),
            param_defs: Vec::new(),
            default_params: serde_json::json!({}),
            plugin_id: plugin_id.to_string(),
        }
    }

    #[test]
    fn classify_addon_node_fault_covers_all_states() {
        let custom = duckx_core::CustomNodeData {
            type_id: "demo.hello.palette".into(),
            plugin_id: "demo.hello_plugin".into(),
            plugin_name: "Hello Plugin".into(),
            title: "Hello Palette".into(),
            schema_version: 1,
            sockets: Vec::new(),
            param_defs: Vec::new(),
            params: serde_json::json!({}),
        };
        let cache = PluginSchemaCache::default();
        let no_errs = BTreeMap::new();

        // 1. Missing when not installed
        let missing =
            classify_addon_node_fault(&custom, &[], &[], &cache, &no_errs, false, None).unwrap();
        assert_eq!(missing.addon_name, "Hello Plugin");
        assert_eq!(missing.badge_label(), "Missing");
        assert!(missing.is_disconnected());

        // 2. Disabled when installed with enabled = false
        let disabled_plugins = vec![sample_plugin("demo.hello_plugin", "Hello Plugin", false)];
        let disabled = classify_addon_node_fault(
            &custom,
            &disabled_plugins,
            &[],
            &cache,
            &no_errs,
            false,
            None,
        )
        .unwrap();
        assert_eq!(disabled.badge_label(), "Disabled");
        assert!(disabled.is_disconnected());

        // 3. LoadError takes precedence over enabled state
        let enabled_plugins = vec![sample_plugin("demo.hello_plugin", "Hello Plugin", true)];
        let mut load_errs = BTreeMap::new();
        load_errs.insert("demo.hello_plugin".into(), "SyntaxError".into());
        let load_fault = classify_addon_node_fault(
            &custom,
            &enabled_plugins,
            &[],
            &cache,
            &load_errs,
            false,
            None,
        )
        .unwrap();
        assert_eq!(load_fault.badge_label(), "Error");
        assert!(load_fault.is_disconnected());
        assert!(load_fault.message().contains("SyntaxError"));

        // 4. RuntimeError when healthy but execution failed
        let schemas = vec![sample_schema("demo.hello_plugin", "demo.hello.palette")];
        let rt = classify_addon_node_fault(
            &custom,
            &enabled_plugins,
            &schemas,
            &cache,
            &no_errs,
            false,
            Some("boom"),
        )
        .unwrap();
        assert_eq!(rt.badge_label(), "Error");
        assert!(!rt.is_disconnected());
        assert_eq!(rt.message(), "boom");

        // 5. Healthy returns None
        assert!(
            classify_addon_node_fault(
                &custom,
                &enabled_plugins,
                &schemas,
                &cache,
                &no_errs,
                false,
                None,
            )
            .is_none()
        );
    }
}
