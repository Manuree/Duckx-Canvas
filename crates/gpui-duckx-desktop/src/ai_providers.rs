//! Core-agnostic Settings → AI Providers panel (`DESIGN.md` §9.2).
//!
//! Renders provider selection, endpoint URL, model selection + live connection
//! test status, masked API key input, and request/protocol options strictly
//! through `Theme`/`Density` tokens, Tabler icons, and the Nested Curves Frame
//! System (`Frame::medium()` cards inside `Modal`'s `Frame::large()`).

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, IntoElement, ParentElement, SharedString, Styled, Window, div, px};
use gpui_duckx_primitives::{
    Badge, Button, ButtonSize, Column, Divider, Dropdown, DropdownItem, DropdownOption, Frame,
    Icon, NumberInput, Row, SurfaceKind, Switch, Text, TextInput, resolve_theme,
};
use gpui_duckx_theme::{Density, Theme};

/// Visual tone of the connection test status line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AiStatusTone {
    #[default]
    Neutral,
    Info,
    Success,
    Warning,
    Error,
}

/// Where the effective API key comes from for the active provider.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AiKeyStatus {
    #[default]
    None,
    Saved,
    Env(SharedString),
}

/// Entry displayed in the Provider selector dropdown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiProviderOption {
    pub id: SharedString,
    pub label: SharedString,
    pub description: Option<SharedString>,
    pub is_local: bool,
    pub is_custom: bool,
}

/// Protocol option for custom providers (how requests are formatted).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiProtocolOption {
    pub id: SharedString,
    pub label: SharedString,
}

/// Display & draft state for Settings → AI Providers.
#[derive(Clone, Debug, PartialEq)]
pub struct AiProvidersProps {
    pub providers: Vec<AiProviderOption>,
    pub protocols: Vec<AiProtocolOption>,
    pub active_provider_id: SharedString,
    pub active_protocol_id: SharedString,
    pub active_is_local: bool,
    pub active_is_custom: bool,
    pub active_website_url: Option<SharedString>,
    pub default_server: SharedString,
    pub server: SharedString,
    pub model: SharedString,
    pub image_model: SharedString,
    pub available_models: Vec<SharedString>,
    pub api_key: SharedString,
    pub api_key_revealed: bool,
    pub key_status: AiKeyStatus,
    pub streaming: bool,
    pub max_tokens: SharedString,
    pub timeout_secs: u32,
    pub retries: u32,
    pub show_ollama_options: bool,
    pub context_size: SharedString,
    pub think: bool,
    pub show_openrouter_options: bool,
    pub openrouter_app_name: SharedString,
    pub openrouter_referer: SharedString,
    pub custom_name_draft: SharedString,
    pub custom_key_env: SharedString,
    pub add_provider_open: bool,
    pub add_provider_draft: SharedString,
    pub add_provider_error: Option<SharedString>,
    pub testing: bool,
    pub status: Option<(AiStatusTone, SharedString)>,
}

impl Default for AiProvidersProps {
    fn default() -> Self {
        Self {
            providers: vec![
                AiProviderOption {
                    id: "builtin:lmstudio".into(),
                    label: "Bionic LMStudio".into(),
                    description: Some("Local OpenAI-compatible server (default :1234/v1)".into()),
                    is_local: true,
                    is_custom: false,
                },
                AiProviderOption {
                    id: "builtin:ollama".into(),
                    label: "Ollama".into(),
                    description: Some("Local Ollama daemon (:11434)".into()),
                    is_local: true,
                    is_custom: false,
                },
                AiProviderOption {
                    id: "builtin:openai-compatible".into(),
                    label: "OpenAI-compatible".into(),
                    description: Some("OpenAI, vLLM, llama.cpp, Groq, or custom /v1".into()),
                    is_local: false,
                    is_custom: false,
                },
                AiProviderOption {
                    id: "builtin:openrouter".into(),
                    label: "OpenRouter".into(),
                    description: Some("Cloud model router via openrouter.ai".into()),
                    is_local: false,
                    is_custom: false,
                },
                AiProviderOption {
                    id: "builtin:gemini".into(),
                    label: "Google Gemini".into(),
                    description: Some("Google AI Studio (AIza…) & Vertex AI Express (AQ…)".into()),
                    is_local: false,
                    is_custom: false,
                },
            ],
            protocols: vec![
                AiProtocolOption {
                    id: "lmstudio".into(),
                    label: "Bionic LMStudio".into(),
                },
                AiProtocolOption {
                    id: "ollama".into(),
                    label: "Ollama".into(),
                },
                AiProtocolOption {
                    id: "openai-compatible".into(),
                    label: "OpenAI-compatible".into(),
                },
                AiProtocolOption {
                    id: "openrouter".into(),
                    label: "OpenRouter".into(),
                },
                AiProtocolOption {
                    id: "gemini".into(),
                    label: "Google Gemini".into(),
                },
            ],
            active_provider_id: "builtin:lmstudio".into(),
            active_protocol_id: "lmstudio".into(),
            active_is_local: true,
            active_is_custom: false,
            active_website_url: Some("https://lmstudio.ai/".into()),
            default_server: "http://127.0.0.1:1234/v1".into(),
            server: SharedString::default(),
            model: SharedString::default(),
            image_model: SharedString::default(),
            available_models: Vec::new(),
            api_key: SharedString::default(),
            api_key_revealed: false,
            key_status: AiKeyStatus::None,
            streaming: true,
            max_tokens: SharedString::default(),
            timeout_secs: 1800,
            retries: 3,
            show_ollama_options: false,
            context_size: "16384".into(),
            think: true,
            show_openrouter_options: false,
            openrouter_app_name: "Duckx Canvas".into(),
            openrouter_referer: "https://github.com/Manuree/Duckx-Canvas".into(),
            custom_name_draft: SharedString::default(),
            custom_key_env: SharedString::default(),
            add_provider_open: false,
            add_provider_draft: SharedString::default(),
            add_provider_error: None,
            testing: false,
            status: None,
        }
    }
}

/// User interactions emitted by [`AiProvidersPanel`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AiProvidersEvent {
    SelectProvider(SharedString),
    OpenAddProvider,
    CancelAddProvider,
    AddProviderDraftChanged(String),
    ConfirmAddProvider,
    CustomNameChanged(String),
    CustomNameCommit(String),
    SetCustomProtocol(SharedString),
    SetCustomKeyEnv(String),
    DeleteCustomProvider,
    ServerChanged(String),
    ResetServer,
    ModelChanged(String),
    SelectModel(SharedString),
    ImageModelChanged(String),
    SelectImageModel(SharedString),
    ApiKeyChanged(String),
    ToggleApiKeyVisible,
    TestConnection,
    SetStreaming(bool),
    MaxTokensChanged(String),
    SetTimeoutSecs(u32),
    SetRetries(u32),
    ContextSizeChanged(String),
    SetThink(bool),
    OpenRouterAppNameChanged(String),
    OpenRouterRefererChanged(String),
    OpenWebsite(SharedString),
}

pub type AiProvidersEventCallback = Rc<dyn Fn(AiProvidersEvent, &mut Window, &mut App)>;

/// Settings → AI Providers body panel.
#[derive(IntoElement)]
pub struct AiProvidersPanel {
    props: AiProvidersProps,
    on_event: Option<AiProvidersEventCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl AiProvidersPanel {
    pub fn new(props: AiProvidersProps) -> Self {
        Self {
            props,
            on_event: None,
            theme: None,
            density: None,
        }
    }

    pub fn on_event(
        mut self,
        cb: impl Fn(AiProvidersEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_event = Some(Rc::new(cb));
        self
    }

    pub fn theme(mut self, theme: Theme) -> Self {
        self.theme = Some(theme);
        self
    }

    pub fn density(mut self, density: Density) -> Self {
        self.density = Some(density);
        self
    }
}

fn provider_dropdown_items(providers: &[AiProviderOption], theme: &Theme) -> Vec<DropdownItem> {
    let mut items = Vec::new();
    let builtins: Vec<&AiProviderOption> = providers.iter().filter(|p| !p.is_custom).collect();
    let customs: Vec<&AiProviderOption> = providers.iter().filter(|p| p.is_custom).collect();

    if !builtins.is_empty() {
        items.push(DropdownItem::group("Built-in Providers"));
        for p in builtins {
            let mut opt = DropdownOption::new(p.id.clone(), p.label.clone())
                .icon(if p.is_local { "cpu" } else { "cloud" })
                .color_dot(if p.is_local {
                    theme.status.success
                } else {
                    theme.status.info
                });
            if let Some(ref desc) = p.description {
                opt = opt.description(desc.clone());
            }
            if p.id.as_ref() == "builtin:lmstudio" {
                opt = opt.trailing("Default");
            }
            items.push(DropdownItem::Option(opt));
        }
    }

    if !customs.is_empty() {
        items.push(DropdownItem::separator());
        items.push(DropdownItem::group("Custom Providers"));
        for p in customs {
            let mut opt = DropdownOption::new(p.id.clone(), p.label.clone())
                .icon("server")
                .color_dot(if p.is_local {
                    theme.status.success
                } else {
                    theme.accent
                });
            if let Some(ref desc) = p.description {
                opt = opt.description(desc.clone());
            }
            items.push(DropdownItem::Option(opt));
        }
    }

    items
}

impl RenderOnce for AiProvidersPanel {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = theme.control_sizes(density);
        let props = self.props;
        let on_event = self.on_event;

        // ── Card 1: Provider & Connection ─────────────────────────────────────
        let scope_badge = if props.active_is_local {
            Badge::new("Local-First")
                .color(theme.status.success)
                .filled(true)
                .theme(theme.clone())
                .density(density)
        } else {
            Badge::new("Cloud")
                .color(theme.status.info)
                .filled(true)
                .theme(theme.clone())
                .density(density)
        };

        let mut header_actions = Row::new().gap_small().theme(theme.clone()).density(density);
        if let Some(ref url) = props.active_website_url {
            let mut web_btn = Button::icon_square("world")
                .id("set-ai-website")
                .size(ButtonSize::Medium)
                .ghost()
                .tooltip("Open provider website")
                .theme(theme.clone())
                .density(density);
            if let Some(ref cb) = on_event {
                let f = cb.clone();
                let u = url.clone();
                web_btn = web_btn
                    .on_click(move |w, cx| f(AiProvidersEvent::OpenWebsite(u.clone()), w, cx));
            }
            header_actions = header_actions.child(web_btn);
        }

        let mut add_btn = Button::new("Add")
            .id("set-ai-add-open")
            .icon("plus")
            .size(ButtonSize::Medium)
            .theme(theme.clone())
            .density(density);
        if let Some(ref cb) = on_event {
            let f = cb.clone();
            let next_open = !props.add_provider_open;
            add_btn = add_btn.on_click(move |w, cx| {
                let ev = if next_open {
                    AiProvidersEvent::OpenAddProvider
                } else {
                    AiProvidersEvent::CancelAddProvider
                };
                f(ev, w, cx);
            });
        }
        header_actions = header_actions.child(add_btn);

        let provider_header = Row::new()
            .fill()
            .wrap()
            .justify_between()
            .gap_small()
            .theme(theme.clone())
            .density(density)
            .child(
                Row::new()
                    .gap_small()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Text::new("Provider")
                            .md()
                            .medium()
                            .primary()
                            .theme(theme.clone()),
                    )
                    .child(scope_badge),
            )
            .child(header_actions);

        let provider_items = provider_dropdown_items(&props.providers, &theme);
        let mut provider_dd = Dropdown::from_items(
            "set-ai-provider",
            provider_items,
            Some(props.active_provider_id.clone()),
        )
        .fill_width()
        .placeholder("Select AI provider…")
        .theme(theme.clone())
        .density(density);
        if let Some(ref cb) = on_event {
            let f = cb.clone();
            provider_dd = provider_dd.on_select(move |val, w, cx| {
                f(AiProvidersEvent::SelectProvider(val), w, cx);
            });
        }

        let mut conn_card = Frame::medium()
            .surface(SurfaceKind::Field)
            .bordered(true)
            .fill_width()
            .theme(theme.clone())
            .density(density)
            .child(provider_header)
            .child(provider_dd);

        // Inline "Add Custom Provider" row
        if props.add_provider_open {
            let mut name_input =
                TextInput::new("set-ai-add-name", props.add_provider_draft.clone())
                    .placeholder("Custom provider name (e.g. Lab)")
                    .invalid(props.add_provider_error.is_some())
                    .theme(theme.clone())
                    .density(density);
            if let Some(ref cb) = on_event {
                let f1 = cb.clone();
                let f2 = cb.clone();
                let f3 = cb.clone();
                name_input = name_input
                    .on_change(move |v, w, cx| {
                        f1(AiProvidersEvent::AddProviderDraftChanged(v), w, cx)
                    })
                    .on_submit(move |_, w, cx| f2(AiProvidersEvent::ConfirmAddProvider, w, cx))
                    .on_escape(move |w, cx| f3(AiProvidersEvent::CancelAddProvider, w, cx));
            }

            let mut create_btn = Button::new("Create")
                .id("set-ai-add-confirm")
                .primary()
                .size(ButtonSize::Medium)
                .theme(theme.clone())
                .density(density);
            if let Some(ref cb) = on_event {
                let f = cb.clone();
                create_btn = create_btn
                    .on_click(move |w, cx| f(AiProvidersEvent::ConfirmAddProvider, w, cx));
            }

            let mut cancel_btn = Button::new("Cancel")
                .id("set-ai-add-cancel")
                .ghost()
                .size(ButtonSize::Medium)
                .theme(theme.clone())
                .density(density);
            if let Some(ref cb) = on_event {
                let f = cb.clone();
                cancel_btn =
                    cancel_btn.on_click(move |w, cx| f(AiProvidersEvent::CancelAddProvider, w, cx));
            }

            let add_row = Row::new()
                .fill()
                .wrap()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(div().flex_1().min_w(px(140.0)).child(name_input))
                .child(create_btn)
                .child(cancel_btn);

            conn_card = conn_card.child(add_row);
            if let Some(ref err) = props.add_provider_error {
                conn_card = conn_card.child(
                    Text::new(err.clone())
                        .xs()
                        .color(theme.status.error)
                        .theme(theme.clone()),
                );
            }
        }

        // Custom provider settings
        if props.active_is_custom {
            let mut custom_name =
                TextInput::new("set-ai-custom-name", props.custom_name_draft.clone())
                    .placeholder("Provider name")
                    .theme(theme.clone())
                    .density(density);
            if let Some(ref cb) = on_event {
                let f1 = cb.clone();
                let f2 = cb.clone();
                let f3 = cb.clone();
                custom_name = custom_name
                    .on_change(move |v, w, cx| f1(AiProvidersEvent::CustomNameChanged(v), w, cx))
                    .on_submit(move |v, w, cx| f2(AiProvidersEvent::CustomNameCommit(v), w, cx))
                    .on_blur(move |v, w, cx| f3(AiProvidersEvent::CustomNameCommit(v), w, cx));
            }

            let proto_opts: Vec<DropdownOption> = props
                .protocols
                .iter()
                .map(|p| DropdownOption::new(p.id.clone(), p.label.clone()))
                .collect();
            let mut proto_dd = Dropdown::new(
                "set-ai-custom-kind",
                proto_opts,
                Some(props.active_protocol_id.clone()),
            )
            .width(px(170.0))
            .theme(theme.clone())
            .density(density);
            if let Some(ref cb) = on_event {
                let f = cb.clone();
                proto_dd = proto_dd
                    .on_select(move |v, w, cx| f(AiProvidersEvent::SetCustomProtocol(v), w, cx));
            }

            let mut key_env_input =
                TextInput::new("set-ai-custom-key-env", props.custom_key_env.clone())
                    .mono(true)
                    .placeholder("Key env var (optional)")
                    .clearable(true)
                    .theme(theme.clone())
                    .density(density);
            if let Some(ref cb) = on_event {
                let f = cb.clone();
                key_env_input = key_env_input
                    .on_change(move |v, w, cx| f(AiProvidersEvent::SetCustomKeyEnv(v), w, cx));
            }

            let mut del_btn = Button::new("Delete")
                .id("set-ai-custom-delete")
                .icon("trash")
                .danger(true)
                .size(ButtonSize::Medium)
                .tooltip("Delete this custom provider")
                .theme(theme.clone())
                .density(density);
            if let Some(ref cb) = on_event {
                let f = cb.clone();
                del_btn =
                    del_btn.on_click(move |w, cx| f(AiProvidersEvent::DeleteCustomProvider, w, cx));
            }

            conn_card = conn_card
                .child(Divider::horizontal().theme(theme.clone()))
                .child(
                    Row::new()
                        .fill()
                        .wrap()
                        .gap_small()
                        .theme(theme.clone())
                        .density(density)
                        .child(div().flex_1().min_w(px(130.0)).child(custom_name))
                        .child(proto_dd)
                        .child(del_btn),
                )
                .child(key_env_input);
        }

        // Endpoint URL
        let show_reset_server =
            !props.server.trim().is_empty() && props.server.trim() != props.default_server.as_ref();
        let mut server_header = Row::new()
            .fill()
            .justify_between()
            .gap_small()
            .theme(theme.clone())
            .density(density)
            .child(
                Text::new("Endpoint URL")
                    .sm()
                    .medium()
                    .secondary()
                    .theme(theme.clone()),
            );
        if show_reset_server {
            let mut reset_btn = Button::new("Reset")
                .id("set-ai-server-reset")
                .ghost()
                .size(ButtonSize::Small)
                .tooltip("Restore default server URL")
                .theme(theme.clone())
                .density(density);
            if let Some(ref cb) = on_event {
                let f = cb.clone();
                reset_btn =
                    reset_btn.on_click(move |w, cx| f(AiProvidersEvent::ResetServer, w, cx));
            }
            server_header = server_header.child(reset_btn);
        }

        let mut server_input = TextInput::new("set-ai-server", props.server.clone())
            .icon("link")
            .mono(true)
            .placeholder(props.default_server.clone())
            .clearable(true)
            .theme(theme.clone())
            .density(density);
        if let Some(ref cb) = on_event {
            let f = cb.clone();
            server_input = server_input
                .on_change(move |v, w, cx| f(AiProvidersEvent::ServerChanged(v), w, cx));
        }

        conn_card = conn_card.child(server_header).child(server_input);

        // Model + Test & Fetch
        let test_label = if props.testing {
            "Checking…"
        } else {
            "Test & Fetch"
        };
        let test_icon = if props.testing {
            "refresh"
        } else {
            "plug-connected"
        };
        let mut test_btn = Button::new(test_label)
            .id("set-ai-test")
            .icon(test_icon)
            .size(ButtonSize::Small)
            .disabled(props.testing)
            .theme(theme.clone())
            .density(density);
        if props.status.is_none() && !props.testing {
            test_btn = test_btn.primary();
        }
        if let Some(ref cb) = on_event
            && !props.testing
        {
            let f = cb.clone();
            test_btn = test_btn.on_click(move |w, cx| f(AiProvidersEvent::TestConnection, w, cx));
        }

        let model_header = Row::new()
            .fill()
            .justify_between()
            .gap_small()
            .theme(theme.clone())
            .density(density)
            .child(
                Text::new("Model")
                    .sm()
                    .medium()
                    .secondary()
                    .theme(theme.clone()),
            )
            .child(test_btn);

        let mut model_input = TextInput::new("set-ai-model", props.model.clone())
            .icon("sparkles")
            .mono(true)
            .placeholder("Model ID (e.g. qwen3-8b)")
            .clearable(true)
            .theme(theme.clone())
            .density(density);
        if let Some(ref cb) = on_event {
            let f = cb.clone();
            model_input =
                model_input.on_change(move |v, w, cx| f(AiProvidersEvent::ModelChanged(v), w, cx));
        }

        let model_options: Vec<DropdownOption> = props
            .available_models
            .iter()
            .map(|m| DropdownOption::new(m.clone(), m.clone()))
            .collect();
        let selected_in_list = props
            .available_models
            .iter()
            .find(|m| m.as_ref() == props.model.as_ref())
            .cloned();
        let mut model_dd = Dropdown::new("set-ai-model-pick", model_options, selected_in_list)
            .placeholder(if props.available_models.is_empty() {
                "No models fetched"
            } else {
                "Pick model…"
            })
            .empty_text("Click Test & Fetch to load models")
            .width(px(200.0))
            .disabled(props.available_models.is_empty())
            .theme(theme.clone())
            .density(density);
        if let Some(ref cb) = on_event {
            let f = cb.clone();
            model_dd =
                model_dd.on_select(move |v, w, cx| f(AiProvidersEvent::SelectModel(v), w, cx));
        }

        let model_row = Row::new()
            .fill()
            .wrap()
            .gap_small()
            .theme(theme.clone())
            .density(density)
            .child(div().flex_1().min_w(px(150.0)).child(model_input))
            .child(model_dd);

        conn_card = conn_card.child(model_header).child(model_row);

        // Image / Media Model (optional override)
        let image_model_header = Row::new()
            .fill()
            .justify_between()
            .gap_small()
            .theme(theme.clone())
            .density(density)
            .child(
                Text::new("Image / Media Model (Optional)")
                    .sm()
                    .medium()
                    .secondary()
                    .theme(theme.clone()),
            );

        let mut image_model_input =
            TextInput::new("set-ai-image-model", props.image_model.clone())
                .icon("photo")
                .mono(true)
                .placeholder("Auto / same as Model (e.g. gemini-2.5-flash-image)")
                .clearable(true)
                .theme(theme.clone())
                .density(density);
        if let Some(ref cb) = on_event {
            let f = cb.clone();
            image_model_input = image_model_input
                .on_change(move |v, w, cx| f(AiProvidersEvent::ImageModelChanged(v), w, cx));
        }

        let is_img_model = |m: &str| {
            let lower = m.to_ascii_lowercase();
            [
                "image",
                "imagen",
                "nano-banana",
                "dall-e",
                "gpt-image",
                "flux",
                "sdxl",
                "stable-diffusion",
                "recraft",
                "ideogram",
                "seedream",
                "qwen-image",
            ]
            .iter()
            .any(|needle| lower.contains(needle))
        };
        let mut prioritized_img_models: Vec<&SharedString> = props
            .available_models
            .iter()
            .filter(|m| is_img_model(m.as_ref()))
            .collect();
        prioritized_img_models.extend(
            props
                .available_models
                .iter()
                .filter(|m| !is_img_model(m.as_ref())),
        );
        let mut image_model_options = Vec::with_capacity(prioritized_img_models.len() + 1);
        image_model_options.push(DropdownOption::new("", "Auto (same as main)"));
        for m in prioritized_img_models {
            image_model_options.push(DropdownOption::new(m.clone(), m.clone()));
        }
        let selected_img_in_list = if props.image_model.trim().is_empty() {
            Some(SharedString::from(""))
        } else {
            props
                .available_models
                .iter()
                .find(|m| m.as_ref() == props.image_model.as_ref())
                .cloned()
        };
        let mut image_model_dd =
            Dropdown::new("set-ai-image-model-pick", image_model_options, selected_img_in_list)
                .placeholder("Auto (same as main)")
                .empty_text("Click Test & Fetch to load models")
                .width(px(200.0))
                .theme(theme.clone())
                .density(density);
        if let Some(ref cb) = on_event {
            let f = cb.clone();
            image_model_dd = image_model_dd
                .on_select(move |v, w, cx| f(AiProvidersEvent::SelectImageModel(v), w, cx));
        }

        let image_model_row = Row::new()
            .fill()
            .wrap()
            .gap_small()
            .theme(theme.clone())
            .density(density)
            .child(div().flex_1().min_w(px(150.0)).child(image_model_input))
            .child(image_model_dd);

        conn_card = conn_card.child(image_model_header).child(image_model_row);

        // Connection test status
        if let Some((tone, msg)) = props.status {
            let (status_icon, status_color) = match tone {
                AiStatusTone::Neutral => ("info-circle", theme.text.secondary),
                AiStatusTone::Info => ("info-circle", theme.status.info),
                AiStatusTone::Success => ("check", theme.status.success),
                AiStatusTone::Warning => ("alert-triangle", theme.status.warning),
                AiStatusTone::Error => ("alert-circle", theme.status.error),
            };
            conn_card = conn_card.child(
                Row::new()
                    .fill()
                    .gap_small()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Icon::new(status_icon)
                            .size(px(sizes.icon_small))
                            .color(status_color)
                            .theme(theme.clone()),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            Text::new(msg)
                                .xs()
                                .medium()
                                .color(status_color)
                                .theme(theme.clone()),
                        ),
                    ),
            );
        }

        // API Key
        let key_badge = match &props.key_status {
            AiKeyStatus::Env(var) => Badge::new(format!("From {var}"))
                .color(theme.status.info)
                .theme(theme.clone())
                .density(density),
            AiKeyStatus::Saved => Badge::new("Saved")
                .color(theme.status.success)
                .theme(theme.clone())
                .density(density),
            AiKeyStatus::None if props.active_is_local => Badge::new("Optional")
                .color(theme.text.muted)
                .theme(theme.clone())
                .density(density),
            AiKeyStatus::None => Badge::new("Required")
                .color(theme.status.warning)
                .theme(theme.clone())
                .density(density),
        };

        let key_header = Row::new()
            .fill()
            .justify_between()
            .gap_small()
            .theme(theme.clone())
            .density(density)
            .child(
                Text::new("API Key")
                    .sm()
                    .medium()
                    .secondary()
                    .theme(theme.clone()),
            )
            .child(key_badge);

        let key_placeholder: SharedString = match &props.key_status {
            AiKeyStatus::Env(var) => format!("Using {var} from environment (override here)").into(),
            _ if props.active_is_local => "Optional Bearer token".into(),
            _ => "Enter API key…".into(),
        };
        let mut key_input = TextInput::new("set-ai-api-key", props.api_key.clone())
            .icon("key")
            .mono(true)
            .masked(!props.api_key_revealed)
            .placeholder(key_placeholder)
            .clearable(true)
            .theme(theme.clone())
            .density(density);
        if let Some(ref cb) = on_event {
            let f = cb.clone();
            key_input =
                key_input.on_change(move |v, w, cx| f(AiProvidersEvent::ApiKeyChanged(v), w, cx));
        }

        let mut reveal_btn = Button::icon_square(if props.api_key_revealed {
            "eye-off"
        } else {
            "eye"
        })
        .id("set-ai-key-reveal")
        .size(ButtonSize::Medium)
        .ghost()
        .tooltip(if props.api_key_revealed {
            "Hide API key"
        } else {
            "Show API key"
        })
        .theme(theme.clone())
        .density(density);
        if let Some(ref cb) = on_event {
            let f = cb.clone();
            reveal_btn =
                reveal_btn.on_click(move |w, cx| f(AiProvidersEvent::ToggleApiKeyVisible, w, cx));
        }

        let key_row = Row::new()
            .fill()
            .gap_small()
            .theme(theme.clone())
            .density(density)
            .child(div().flex_1().min_w_0().child(key_input))
            .child(reveal_btn);

        conn_card = conn_card.child(key_header).child(key_row);

        // ── Card 2: Connection & Protocol Options ─────────────────────────────
        let mut sw_stream = Switch::new("set-ai-stream", props.streaming)
            .label("Stream responses (SSE)")
            .theme(theme.clone())
            .density(density);
        if let Some(ref cb) = on_event {
            let f = cb.clone();
            sw_stream =
                sw_stream.on_toggle(move |on, w, cx| f(AiProvidersEvent::SetStreaming(on), w, cx));
        }

        let mut max_tokens_input = TextInput::new("set-ai-max-tokens", props.max_tokens.clone())
            .mono(true)
            .width(px(160.0))
            .placeholder(if props.active_is_local {
                "16384 (default)"
            } else {
                "Provider default"
            })
            .clearable(true)
            .theme(theme.clone())
            .density(density);
        if let Some(ref cb) = on_event {
            let f = cb.clone();
            max_tokens_input = max_tokens_input
                .on_change(move |v, w, cx| f(AiProvidersEvent::MaxTokensChanged(v), w, cx));
        }

        let mut timeout_input =
            NumberInput::new("set-ai-timeout", props.timeout_secs as f32, 10.0..=7200.0)
                .step(30.0)
                .integer()
                .unit("s")
                .theme(theme.clone())
                .density(density);
        if let Some(ref cb) = on_event {
            let f = cb.clone();
            timeout_input = timeout_input.on_change(move |v, w, cx| {
                f(
                    AiProvidersEvent::SetTimeoutSecs(v.round().clamp(10.0, 7200.0) as u32),
                    w,
                    cx,
                );
            });
        }

        let mut retries_input =
            NumberInput::new("set-ai-retries", props.retries as f32, 0.0..=10.0)
                .step(1.0)
                .integer()
                .theme(theme.clone())
                .density(density);
        if let Some(ref cb) = on_event {
            let f = cb.clone();
            retries_input = retries_input.on_change(move |v, w, cx| {
                f(
                    AiProvidersEvent::SetRetries(v.round().clamp(0.0, 10.0) as u32),
                    w,
                    cx,
                );
            });
        }

        let mut opts_card = Frame::medium()
            .surface(SurfaceKind::Field)
            .bordered(true)
            .fill_width()
            .theme(theme.clone())
            .density(density)
            .child(
                Text::new("Connection Options")
                    .md()
                    .medium()
                    .primary()
                    .theme(theme.clone()),
            )
            .child(sw_stream)
            .child(
                Row::new()
                    .fill()
                    .wrap()
                    .justify_between()
                    .gap_small()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Text::new("Max Output Tokens")
                            .md()
                            .primary()
                            .theme(theme.clone()),
                    )
                    .child(max_tokens_input),
            )
            .child(
                Row::new()
                    .fill()
                    .wrap()
                    .justify_between()
                    .gap_small()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Text::new("Request Timeout")
                            .md()
                            .primary()
                            .theme(theme.clone()),
                    )
                    .child(timeout_input),
            )
            .child(
                Row::new()
                    .fill()
                    .wrap()
                    .justify_between()
                    .gap_small()
                    .theme(theme.clone())
                    .density(density)
                    .child(Text::new("Retries").md().primary().theme(theme.clone()))
                    .child(retries_input),
            );

        if props.show_ollama_options {
            let mut ctx_input = TextInput::new("set-ai-context-size", props.context_size.clone())
                .mono(true)
                .width(px(160.0))
                .placeholder("16384 (auto)")
                .clearable(true)
                .theme(theme.clone())
                .density(density);
            if let Some(ref cb) = on_event {
                let f = cb.clone();
                ctx_input = ctx_input
                    .on_change(move |v, w, cx| f(AiProvidersEvent::ContextSizeChanged(v), w, cx));
            }

            let mut sw_think = Switch::new("set-ai-think", props.think)
                .label("Enable Ollama thinking (think: true)")
                .theme(theme.clone())
                .density(density);
            if let Some(ref cb) = on_event {
                let f = cb.clone();
                sw_think =
                    sw_think.on_toggle(move |on, w, cx| f(AiProvidersEvent::SetThink(on), w, cx));
            }

            opts_card = opts_card
                .child(Divider::horizontal().theme(theme.clone()))
                .child(
                    Row::new()
                        .fill()
                        .wrap()
                        .justify_between()
                        .gap_small()
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            Text::new("Context Size (num_ctx)")
                                .md()
                                .primary()
                                .theme(theme.clone()),
                        )
                        .child(ctx_input),
                )
                .child(sw_think);
        }

        if props.show_openrouter_options {
            let mut app_input = TextInput::new("set-ai-or-app", props.openrouter_app_name.clone())
                .width(px(240.0))
                .placeholder("Duckx Canvas")
                .clearable(true)
                .theme(theme.clone())
                .density(density);
            if let Some(ref cb) = on_event {
                let f = cb.clone();
                app_input = app_input.on_change(move |v, w, cx| {
                    f(AiProvidersEvent::OpenRouterAppNameChanged(v), w, cx)
                });
            }

            let mut ref_input =
                TextInput::new("set-ai-or-referer", props.openrouter_referer.clone())
                    .mono(true)
                    .width(px(240.0))
                    .placeholder("https://github.com/Manuree/Duckx-Canvas")
                    .clearable(true)
                    .theme(theme.clone())
                    .density(density);
            if let Some(ref cb) = on_event {
                let f = cb.clone();
                ref_input = ref_input.on_change(move |v, w, cx| {
                    f(AiProvidersEvent::OpenRouterRefererChanged(v), w, cx)
                });
            }

            opts_card = opts_card
                .child(Divider::horizontal().theme(theme.clone()))
                .child(
                    Row::new()
                        .fill()
                        .wrap()
                        .justify_between()
                        .gap_small()
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            Text::new("App Name (X-Title)")
                                .md()
                                .primary()
                                .theme(theme.clone()),
                        )
                        .child(app_input),
                )
                .child(
                    Row::new()
                        .fill()
                        .wrap()
                        .justify_between()
                        .gap_small()
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            Text::new("Referer (HTTP-Referer)")
                                .md()
                                .primary()
                                .theme(theme.clone()),
                        )
                        .child(ref_input),
                );
        }

        Column::new()
            .fill()
            .gap_large()
            .theme(theme)
            .density(density)
            .child(conn_card)
            .child(opts_card)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_provider_is_bionic_lmstudio() {
        let props = AiProvidersProps::default();
        assert_eq!(props.active_provider_id.as_ref(), "builtin:lmstudio");
        assert_eq!(props.active_protocol_id.as_ref(), "lmstudio");
        assert!(props.active_is_local);
        assert_eq!(props.default_server.as_ref(), "http://127.0.0.1:1234/v1");
        assert_eq!(
            props.providers.first().map(|p| p.label.as_ref()),
            Some("Bionic LMStudio")
        );
    }
}
