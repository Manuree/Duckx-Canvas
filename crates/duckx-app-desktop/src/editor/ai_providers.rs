//! Settings → AI Providers editor state and live connection probe.

use std::collections::BTreeSet;

use gpui::{Context, SharedString};
use gpui_duckx::{
    AiKeyStatus, AiProtocolOption, AiProviderOption, AiProvidersEvent, AiProvidersProps,
    AiStatusTone,
};

use super::Editor;
use crate::ai::{self, AiConfig, AiProviderKind, KeySource};

pub(crate) struct AiProvidersUiState {
    pub(crate) config: AiConfig,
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
        let custom_name_draft = config
            .active_named()
            .map(|idx| config.named[idx].name.clone())
            .unwrap_or_default();
        Self {
            config,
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
                description: Some(
                    format!("Custom · {}", entry.kind.label()).into(),
                ),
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
    pub(crate) fn on_ai_provider_event(
        &mut self,
        event: AiProvidersEvent,
        cx: &mut Context<Self>,
    ) {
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
            AiProvidersEvent::CustomNameCommit(raw) => {
                match self.ai.config.rename_named(&raw) {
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
                }
            }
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
}
