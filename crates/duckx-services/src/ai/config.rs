//! Persisted AI provider preferences (`ai_providers.json`).
//!
//! Modeled after `Manuree/duckx-code` (`src/settings.rs`), with **Bionic
//! LMStudio** (`http://127.0.0.1:1234/v1`) as the default local-first provider.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const DEFAULT_TIMEOUT_SECS: u32 = 1800;
pub const TIMEOUT_RANGE: std::ops::RangeInclusive<u32> = 10..=7200;
pub const DEFAULT_RETRIES: u32 = 3;
pub const MAX_RETRIES: u32 = 10;
pub const LOCAL_MAX_TOKENS: u32 = 16384;
pub const MAX_TOKENS_LIMIT: u32 = 1_000_000;
pub const PROVIDER_NAME_MAX: usize = 40;
pub const RECENT_LIMIT: usize = 10;
pub const DEFAULT_OPENROUTER_APP_NAME: &str = "Duckx Canvas";
pub const DEFAULT_OPENROUTER_REFERER: &str = "https://github.com/Manuree/Duckx-Canvas";
pub const GEMINI_DEFAULT_SERVER: &str = "https://generativelanguage.googleapis.com/v1beta";
pub const VERTEX_EXPRESS_DEFAULT_SERVER: &str =
    "https://aiplatform.googleapis.com/v1/publishers/google";

/// Preferred Gemini image-generation model IDs (newest first).
pub const GEMINI_IMAGE_MODEL_PREFERENCES: &[&str] = &[
    "gemini-3.1-flash-image-preview",
    "gemini-3-pro-image-preview",
    "gemini-2.5-flash-image",
    "gemini-2.0-flash-exp-image-generation",
];

/// Returns `true` when `model` looks like an image-generation/editing model.
pub fn is_image_capable_model(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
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
}

/// Returns `true` when `model` uses Gemini/Vertex AI's `:predict` Imagen endpoint.
pub fn is_imagen_predict_model(model: &str) -> bool {
    let trimmed = model.trim();
    let trimmed = trimmed
        .strip_prefix("publishers/google/models/")
        .unwrap_or(trimmed);
    let trimmed = trimmed.strip_prefix("models/").unwrap_or(trimmed).trim();
    trimmed.to_ascii_lowercase().starts_with("imagen-")
}

/// Returns `true` when `api_key` looks like a Vertex AI Express Mode key (`AQ.…`).
pub fn is_vertex_express_key(api_key: &str) -> bool {
    api_key.trim().starts_with("AQ.")
}
pub const DEFAULT_TRANSLATE_SOURCE: &str = "auto";
pub const DEFAULT_TRANSLATE_TARGET: &str = "en";
pub const TOOL_OCR: &str = "ocr";
pub const TOOL_TRANSLATE: &str = "translate";
pub const TOOL_UPSCALE: &str = "upscale";
pub const TOOL_REMOVE_BG: &str = "remove-bg";
pub const NATIVE_ENGINE_OPENTHAI: &str = "openthaiv2";
pub const NATIVE_ENGINE_PPOCRV6: &str = "ppocrv6";
pub const NATIVE_ENGINE_OCRS: &str = "ocrs";
pub const DEFAULT_NATIVE_OCR_ENGINE: &str = NATIVE_ENGINE_OPENTHAI;

fn default_translate_source() -> String {
    DEFAULT_TRANSLATE_SOURCE.to_string()
}

fn default_translate_target() -> String {
    DEFAULT_TRANSLATE_TARGET.to_string()
}

fn enabled() -> bool {
    true
}

fn default_context_size() -> String {
    "16384".to_string()
}

fn default_timeout() -> u32 {
    DEFAULT_TIMEOUT_SECS
}

fn default_retries() -> u32 {
    DEFAULT_RETRIES
}

fn default_app_name() -> String {
    DEFAULT_OPENROUTER_APP_NAME.to_string()
}

fn default_referer() -> String {
    DEFAULT_OPENROUTER_REFERER.to_string()
}

/// Built-in provider kind / protocol.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
pub enum AiProviderKind {
    #[default]
    #[serde(
        rename = "lmstudio",
        alias = "bionic",
        alias = "bionic-lmstudio",
        alias = "openai"
    )]
    LmStudio,
    #[serde(rename = "ollama")]
    Ollama,
    #[serde(rename = "openai-compatible")]
    OpenaiCompatible,
    #[serde(rename = "openrouter")]
    OpenRouter,
    #[serde(
        rename = "gemini",
        alias = "google",
        alias = "google-gemini",
        alias = "vertex",
        alias = "vertex-ai"
    )]
    Gemini,
}

impl AiProviderKind {
    /// Picker order in Settings → AI Providers (Bionic LMStudio first as default).
    pub const ALL: [Self; 5] = [
        Self::LmStudio,
        Self::Ollama,
        Self::OpenaiCompatible,
        Self::OpenRouter,
        Self::Gemini,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::LmStudio => "Bionic LMStudio",
            Self::Ollama => "Ollama",
            Self::OpenaiCompatible => "OpenAI-compatible",
            Self::OpenRouter => "OpenRouter",
            Self::Gemini => "Google Gemini",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::LmStudio => "Local OpenAI-compatible server (default :1234/v1)",
            Self::Ollama => "Local Ollama daemon (:11434)",
            Self::OpenaiCompatible => "OpenAI, vLLM, llama.cpp, Groq, or custom /v1",
            Self::OpenRouter => "Cloud model router via openrouter.ai",
            Self::Gemini => "Google AI Studio & Vertex AI Express (AIza… / AQ…)",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::LmStudio => "lmstudio",
            Self::Ollama => "ollama",
            Self::OpenaiCompatible => "openai-compatible",
            Self::OpenRouter => "openrouter",
            Self::Gemini => "gemini",
        }
    }

    pub fn parse(token: &str) -> Option<Self> {
        match token.trim().to_ascii_lowercase().as_str() {
            "lmstudio" | "bionic" | "bionic-lmstudio" | "bionic_lmstudio" | "lm-studio"
            | "lm_studio" => Some(Self::LmStudio),
            "ollama" => Some(Self::Ollama),
            "openai-compatible" | "openai" | "compatible" | "custom" => {
                Some(Self::OpenaiCompatible)
            }
            "openrouter" | "open-router" => Some(Self::OpenRouter),
            "gemini" | "google" | "google-gemini" | "vertex" | "vertex-ai" | "vertex-express" => {
                Some(Self::Gemini)
            }
            _ => None,
        }
    }

    /// Default base URL when `server` is empty.
    pub fn default_server(self) -> &'static str {
        match self {
            Self::LmStudio => "http://127.0.0.1:1234/v1",
            Self::Ollama => "http://127.0.0.1:11434/v1",
            Self::OpenaiCompatible => "https://api.openai.com/v1",
            Self::OpenRouter => "https://openrouter.ai/api/v1",
            Self::Gemini => GEMINI_DEFAULT_SERVER,
        }
    }

    pub fn website_url(self) -> &'static str {
        match self {
            Self::LmStudio => "https://lmstudio.ai/",
            Self::Ollama => "https://ollama.com/",
            Self::OpenaiCompatible => "https://platform.openai.com/",
            Self::OpenRouter => "https://openrouter.ai/",
            Self::Gemini => "https://aistudio.google.com/",
        }
    }

    /// Environment variable that takes precedence over a saved API key.
    pub fn key_env(self) -> Option<&'static str> {
        match self {
            Self::LmStudio | Self::Ollama => None,
            Self::OpenaiCompatible => Some("OPENAI_API_KEY"),
            Self::OpenRouter => Some("OPENROUTER_API_KEY"),
            Self::Gemini => Some("GEMINI_API_KEY"),
        }
    }

    pub fn is_local(self) -> bool {
        matches!(self, Self::LmStudio | Self::Ollama)
    }
}

/// Server, model, and key kept for a built-in provider while another one is selected.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderProfile {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub server: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub image_model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub api_key: String,
}

impl ProviderProfile {
    fn is_empty(&self) -> bool {
        self.server.is_empty()
            && self.model.is_empty()
            && self.image_model.is_empty()
            && self.api_key.is_empty()
    }
}

/// A user-added named provider profile.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamedProvider {
    pub name: String,
    #[serde(default)]
    pub kind: AiProviderKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub server: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub image_model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub api_key: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub api_key_env: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
}

/// Remembered servers and models per provider / endpoint (newest first).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiRecent {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub servers: BTreeMap<AiProviderKind, Vec<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub models: BTreeMap<String, Vec<String>>,
}

impl AiRecent {
    pub fn is_empty(&self) -> bool {
        self.servers.values().all(Vec::is_empty) && self.models.values().all(Vec::is_empty)
    }

    pub fn model_key(provider: AiProviderKind, server: &str) -> String {
        format!(
            "{} {}",
            provider.as_str(),
            server.trim().trim_end_matches('/')
        )
    }

    fn push(list: &mut Vec<String>, value: &str) -> bool {
        let value = value.trim();
        if value.is_empty() || list.first().is_some_and(|first| first == value) {
            return false;
        }
        list.retain(|item| item != value);
        list.insert(0, value.to_string());
        list.truncate(RECENT_LIMIT);
        true
    }

    fn tidy(&mut self) {
        for list in self.servers.values_mut().chain(self.models.values_mut()) {
            let mut seen = BTreeSet::new();
            list.retain(|item| !item.trim().is_empty() && seen.insert(item.clone()));
            list.truncate(RECENT_LIMIT);
        }
        self.servers.retain(|_, list| !list.is_empty());
        self.models.retain(|_, list| !list.is_empty());
    }
}

/// Where the API key used on requests comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeySource {
    None,
    Saved,
    Env(String),
}

/// Persisted preferences for the AI text translation tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiTranslatePrefs {
    #[serde(default = "default_translate_source")]
    pub source_lang: String,
    #[serde(default = "default_translate_target")]
    pub target_lang: String,
    /// Per-provider (`active_provider_id()`) translation model override.
    /// Missing or empty means "use the active provider's main model".
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub model_by_provider: BTreeMap<String, String>,
}

impl Default for AiTranslatePrefs {
    fn default() -> Self {
        Self {
            source_lang: default_translate_source(),
            target_lang: default_translate_target(),
            model_by_provider: BTreeMap::new(),
        }
    }
}

impl AiTranslatePrefs {
    pub fn is_default(&self) -> bool {
        self.source_lang == DEFAULT_TRANSLATE_SOURCE
            && self.target_lang == DEFAULT_TRANSLATE_TARGET
            && self.model_by_provider.is_empty()
    }

    fn sanitize(&mut self) {
        self.source_lang = self.source_lang.trim().to_string();
        if self.source_lang.is_empty() {
            self.source_lang = default_translate_source();
        }
        self.target_lang = self.target_lang.trim().to_string();
        if self.target_lang.is_empty() {
            self.target_lang = default_translate_target();
        }
        let cleaned: BTreeMap<String, String> = std::mem::take(&mut self.model_by_provider)
            .into_iter()
            .filter_map(|(k, v)| {
                let k = k.trim().to_string();
                let v = v.trim().to_string();
                (!k.is_empty() && !v.is_empty()).then_some((k, v))
            })
            .collect();
        self.model_by_provider = cleaned;
    }
}

/// Unified backend/model target assigned to a tool (OCR, Translate, future plugins).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ModelTarget {
    /// Built-in native Rust engine (e.g. `"ocrs"` for local offline OCR).
    Native {
        engine: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
    },
    /// HTTP AI provider + model (uses active provider / main model when omitted).
    Provider {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
    },
    /// Local weight file inside `AppPaths::models_dir()` or `extra_model_paths`
    /// (for ONNX / Comfy-style Python plugin execution).
    LocalFile { category: String, path: String },
    /// Saved reusable Node Graph workflow preset (`AppPaths::presets_dir()`).
    WorkflowPreset { preset_id: String },
}

impl ModelTarget {
    pub fn native(engine: impl Into<String>) -> Self {
        let mut target = Self::Native {
            engine: engine.into(),
            model: None,
        };
        target.sanitize();
        target
    }

    pub fn native_openthaiv2() -> Self {
        Self::native(NATIVE_ENGINE_OPENTHAI)
    }

    pub fn native_ppocrv6() -> Self {
        Self::native(NATIVE_ENGINE_PPOCRV6)
    }

    pub fn native_ocrs() -> Self {
        Self::native(NATIVE_ENGINE_OCRS)
    }

    pub fn native_default_ocr() -> Self {
        Self::native(DEFAULT_NATIVE_OCR_ENGINE)
    }

    pub fn provider(provider_id: Option<String>, model: Option<String>) -> Self {
        let mut target = Self::Provider { provider_id, model };
        target.sanitize();
        target
    }

    pub fn local_file(category: impl Into<String>, path: impl Into<String>) -> Self {
        let mut target = Self::LocalFile {
            category: category.into(),
            path: path.into(),
        };
        target.sanitize();
        target
    }

    pub fn workflow_preset(preset_id: impl Into<String>) -> Self {
        let mut target = Self::WorkflowPreset {
            preset_id: preset_id.into(),
        };
        target.sanitize();
        target
    }

    pub fn is_native_ocrs(&self) -> bool {
        matches!(
            self,
            Self::Native { engine, model }
                if engine.eq_ignore_ascii_case(NATIVE_ENGINE_OCRS)
                    && model.as_deref().map(str::trim).unwrap_or("").is_empty()
        )
    }

    pub fn is_default_native_ocr(&self) -> bool {
        matches!(
            self,
            Self::Native { engine, model }
                if engine.eq_ignore_ascii_case(DEFAULT_NATIVE_OCR_ENGINE)
                    && model.as_deref().map(str::trim).unwrap_or("").is_empty()
        )
    }

    pub fn sanitize(&mut self) {
        match self {
            Self::Native { engine, model } => {
                *engine = engine.trim().to_ascii_lowercase();
                if let Some(m) = model {
                    let trimmed = m.trim().to_string();
                    if trimmed.is_empty() {
                        *model = None;
                    } else {
                        *m = trimmed;
                    }
                }
            }
            Self::Provider { provider_id, model } => {
                if let Some(id) = provider_id {
                    let trimmed = id.trim().to_string();
                    if trimmed.is_empty() {
                        *provider_id = None;
                    } else {
                        *id = trimmed;
                    }
                }
                if let Some(m) = model {
                    let trimmed = m.trim().to_string();
                    if trimmed.is_empty() {
                        *model = None;
                    } else {
                        *m = trimmed;
                    }
                }
            }
            Self::LocalFile { category, path } => {
                *category = category.trim().to_ascii_lowercase();
                *path = path.trim().replace('\\', "/");
            }
            Self::WorkflowPreset { preset_id } => {
                *preset_id = preset_id.trim().to_ascii_lowercase();
            }
        }
    }
}

/// Output formatting mode for Extract Text / OCR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum OcrOutputMode {
    #[default]
    PlainText,
    Markdown,
}

impl OcrOutputMode {
    pub const ALL: [Self; 2] = [Self::PlainText, Self::Markdown];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PlainText => "plain-text",
            Self::Markdown => "markdown",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::PlainText => "Plain text",
            Self::Markdown => "Preserve layout (Markdown)",
        }
    }

    pub fn parse(token: &str) -> Option<Self> {
        match token.trim().to_ascii_lowercase().as_str() {
            "plain" | "plain-text" | "plain_text" | "text" => Some(Self::PlainText),
            "md" | "markdown" | "layout" => Some(Self::Markdown),
            _ => None,
        }
    }
}

/// Persisted preferences for Extract Text / OCR.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiOcrPrefs {
    #[serde(default)]
    pub output_mode: OcrOutputMode,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub custom_prompt: String,
}

impl AiOcrPrefs {
    pub fn is_default(&self) -> bool {
        self.output_mode == OcrOutputMode::PlainText && self.custom_prompt.trim().is_empty()
    }

    fn sanitize(&mut self) {
        self.custom_prompt = self.custom_prompt.trim().to_string();
    }
}

/// Persisted AI provider settings (`ai_providers.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiConfig {
    #[serde(default)]
    pub provider: AiProviderKind,
    #[serde(default)]
    pub server: String,
    #[serde(default)]
    pub model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub image_model: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "enabled")]
    pub streaming: bool,
    #[serde(default = "default_context_size")]
    pub context_size: String,
    #[serde(default = "enabled")]
    pub think: bool,
    #[serde(default)]
    pub max_tokens: String,
    #[serde(default = "default_timeout")]
    pub request_timeout: u32,
    #[serde(default = "default_retries")]
    pub retries: u32,
    #[serde(default = "default_app_name")]
    pub openrouter_app_name: String,
    #[serde(default = "default_referer")]
    pub openrouter_referer: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub profiles: BTreeMap<AiProviderKind, ProviderProfile>,
    #[serde(default, skip_serializing_if = "AiRecent::is_empty")]
    pub recent: AiRecent,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub named: Vec<NamedProvider>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub active: String,
    #[serde(default, skip_serializing_if = "AiTranslatePrefs::is_default")]
    pub translate: AiTranslatePrefs,
    #[serde(default, skip_serializing_if = "AiOcrPrefs::is_default")]
    pub ocr: AiOcrPrefs,
    /// Per-tool backend/model routing (e.g. `"ocr"`, `"translate"`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tool_models: BTreeMap<String, ModelTarget>,
    /// Additional user-configured directories scanned by [`crate::models::ModelRegistry`],
    /// keyed by category name (e.g. `"checkpoints"`, `"ocr"`, `"upscale"`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra_model_paths: BTreeMap<String, Vec<String>>,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            provider: AiProviderKind::LmStudio,
            server: String::new(),
            model: String::new(),
            image_model: String::new(),
            api_key: String::new(),
            streaming: true,
            context_size: default_context_size(),
            think: true,
            max_tokens: String::new(),
            request_timeout: DEFAULT_TIMEOUT_SECS,
            retries: DEFAULT_RETRIES,
            openrouter_app_name: default_app_name(),
            openrouter_referer: default_referer(),
            profiles: BTreeMap::new(),
            recent: AiRecent::default(),
            named: Vec::new(),
            active: String::new(),
            translate: AiTranslatePrefs::default(),
            ocr: AiOcrPrefs::default(),
            tool_models: BTreeMap::new(),
            extra_model_paths: BTreeMap::new(),
        }
    }
}

impl AiConfig {
    pub fn config_path() -> PathBuf {
        duckx_core::AppPaths::resolve().ai_config_path()
    }

    pub fn load() -> Self {
        Self::load_from(&Self::config_path())
    }

    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        match serde_json::from_str::<Self>(&raw) {
            Ok(mut cfg) => {
                cfg.sanitize();
                cfg
            }
            Err(err) => {
                log::warn!("failed to parse {}: {err:#}", path.display());
                Self::default()
            }
        }
    }

    pub fn save(&self) {
        self.save_to(&Self::config_path());
    }

    pub fn save_to(&self, path: &Path) {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && let Err(err) = fs::create_dir_all(parent)
        {
            log::warn!("failed to create {}: {err:#}", parent.display());
            return;
        }
        match serde_json::to_string_pretty(self) {
            Ok(json) => {
                if let Err(err) = fs::write(path, json) {
                    log::warn!("failed to write {}: {err:#}", path.display());
                }
            }
            Err(err) => log::warn!("failed to serialize AI config: {err:#}"),
        }
    }

    pub fn sanitize(&mut self) {
        self.request_timeout = self.resolved_timeout();
        self.retries = self.resolved_retries();
        self.recent.tidy();
        // Deduplicate named entries with empty/colliding names.
        let mut seen = BTreeSet::new();
        self.named.retain(|entry| {
            let trimmed = entry.name.trim();
            !trimmed.is_empty() && seen.insert(trimmed.to_ascii_lowercase())
        });
        if !self.active.is_empty() && self.active_named().is_none() {
            self.active.clear();
        }
        self.translate.sanitize();
        self.ocr.sanitize();
        let cleaned_tools: BTreeMap<String, ModelTarget> = std::mem::take(&mut self.tool_models)
            .into_iter()
            .filter_map(|(k, mut v)| {
                let k = k.trim().to_ascii_lowercase();
                if k.is_empty() {
                    return None;
                }
                v.sanitize();
                Some((k, v))
            })
            .collect();
        self.tool_models = cleaned_tools;
        let cleaned_paths: BTreeMap<String, Vec<String>> =
            std::mem::take(&mut self.extra_model_paths)
                .into_iter()
                .filter_map(|(k, dirs)| {
                    let k = k.trim().to_ascii_lowercase();
                    if k.is_empty() {
                        return None;
                    }
                    let mut seen_dirs = BTreeSet::new();
                    let cleaned: Vec<String> = dirs
                        .into_iter()
                        .map(|d| d.trim().to_string())
                        .filter(|d| !d.is_empty() && seen_dirs.insert(d.clone()))
                        .collect();
                    (!cleaned.is_empty()).then_some((k, cleaned))
                })
                .collect();
        self.extra_model_paths = cleaned_paths;
    }

    /// Effective endpoint URL (falls back to the active kind's default server).
    pub fn endpoint(&self) -> String {
        let server = self.server.trim();
        if server.is_empty() {
            self.provider.default_server().to_string()
        } else {
            server.to_string()
        }
    }

    pub fn active_provider_id(&self) -> String {
        match self.active_named() {
            Some(index) => format!("named:{}", self.named[index].name),
            None => format!("builtin:{}", self.provider.as_str()),
        }
    }

    pub fn active_named(&self) -> Option<usize> {
        if self.active.is_empty() {
            return None;
        }
        self.named
            .iter()
            .position(|entry| entry.name == self.active)
    }

    pub fn find_named(&self, name: &str) -> Option<usize> {
        let name = name.trim();
        self.named
            .iter()
            .position(|entry| entry.name.eq_ignore_ascii_case(name))
    }

    fn stash(&mut self) {
        let server = std::mem::take(&mut self.server);
        let model = std::mem::take(&mut self.model);
        let image_model = std::mem::take(&mut self.image_model);
        let api_key = std::mem::take(&mut self.api_key);
        if let Some(index) = self.active_named() {
            let entry = &mut self.named[index];
            entry.kind = self.provider;
            entry.server = server;
            entry.model = model;
            entry.image_model = image_model;
            entry.api_key = api_key;
        } else {
            let leaving = ProviderProfile {
                server,
                model,
                image_model,
                api_key,
            };
            if leaving.is_empty() {
                self.profiles.remove(&self.provider);
            } else {
                self.profiles.insert(self.provider, leaving);
            }
        }
        self.active.clear();
    }

    pub fn switch_provider(&mut self, next: AiProviderKind) {
        if next == self.provider && self.active_named().is_none() {
            return;
        }
        self.stash();
        let arriving = self.profiles.remove(&next).unwrap_or_default();
        self.server = arriving.server;
        self.model = arriving.model;
        self.image_model = arriving.image_model;
        self.api_key = arriving.api_key;
        self.provider = next;
    }

    pub fn switch_named(&mut self, name: &str) -> bool {
        let Some(index) = self.find_named(name) else {
            return false;
        };
        if self.active_named() == Some(index) {
            return true;
        }
        self.stash();
        let entry = self.named[index].clone();
        self.server = entry.server;
        self.model = entry.model;
        self.image_model = entry.image_model;
        self.api_key = entry.api_key;
        self.provider = entry.kind;
        self.active = entry.name;
        true
    }

    pub fn select_by_id(&mut self, id: &str) -> bool {
        if let Some(name) = id.strip_prefix("named:") {
            return self.switch_named(name);
        }
        let token = id.strip_prefix("builtin:").unwrap_or(id);
        if let Some(kind) = AiProviderKind::parse(token) {
            self.switch_provider(kind);
            return true;
        }
        false
    }

    fn name_problem(&self, name: &str, except: Option<usize>) -> Option<String> {
        if name.is_empty() {
            return Some("Type a name for the provider".to_string());
        }
        if name.chars().count() > PROVIDER_NAME_MAX {
            return Some(format!(
                "A provider name is at most {PROVIDER_NAME_MAX} characters"
            ));
        }
        let builtin = AiProviderKind::ALL.iter().any(|provider| {
            provider.label().eq_ignore_ascii_case(name)
                || AiProviderKind::parse(name) == Some(*provider)
        });
        if builtin {
            return Some(format!("{name} is a built-in provider name"));
        }
        if name.contains(':') {
            return Some("A provider name cannot contain :".to_string());
        }
        if self
            .find_named(name)
            .is_some_and(|index| Some(index) != except)
        {
            return Some(format!("A provider named {name} already exists"));
        }
        None
    }

    pub fn add_named(&mut self, name: &str) -> Result<(), String> {
        let name = name.trim();
        if let Some(problem) = self.name_problem(name, None) {
            return Err(problem);
        }
        self.named.push(NamedProvider {
            name: name.to_string(),
            kind: self.provider,
            server: self.server.trim().to_string(),
            ..NamedProvider::default()
        });
        self.switch_named(name);
        Ok(())
    }

    pub fn rename_named(&mut self, name: &str) -> Result<bool, String> {
        let name = name.trim();
        let Some(index) = self.active_named() else {
            return Ok(false);
        };
        if self.named[index].name == name {
            return Ok(false);
        }
        if let Some(problem) = self.name_problem(name, Some(index)) {
            return Err(problem);
        }
        let old_key = format!("named:{}", self.named[index].name);
        let new_key = format!("named:{name}");
        if let Some(model) = self.translate.model_by_provider.remove(&old_key) {
            self.translate
                .model_by_provider
                .insert(new_key.clone(), model);
        }
        for target in self.tool_models.values_mut() {
            if let ModelTarget::Provider {
                provider_id: Some(pid),
                ..
            } = target
                && pid == &old_key
            {
                *pid = new_key.clone();
            }
        }
        self.named[index].name = name.to_string();
        self.active = name.to_string();
        Ok(true)
    }

    pub fn set_named_kind(&mut self, kind: AiProviderKind) -> bool {
        let Some(index) = self.active_named() else {
            return false;
        };
        self.provider = kind;
        self.named[index].kind = kind;
        true
    }

    pub fn set_named_key_env(&mut self, env_name: &str) -> bool {
        let Some(index) = self.active_named() else {
            return false;
        };
        self.named[index].api_key_env = env_name.trim().to_string();
        true
    }

    pub fn delete_named(&mut self) -> Option<String> {
        let index = self.active_named()?;
        let removed = self.named.remove(index);
        let removed_key = format!("named:{}", removed.name);
        self.translate.model_by_provider.remove(&removed_key);
        for target in self.tool_models.values_mut() {
            if let ModelTarget::Provider { provider_id, model } = target
                && provider_id.as_deref() == Some(removed_key.as_str())
            {
                *provider_id = None;
                *model = None;
            }
        }
        self.active.clear();
        let arriving = self.profiles.remove(&removed.kind).unwrap_or_default();
        self.server = arriving.server;
        self.model = arriving.model;
        self.image_model = arriving.image_model;
        self.api_key = arriving.api_key;
        self.provider = removed.kind;
        Some(removed.name)
    }

    /// Resolves the effective model ID for image generation/editing requests.
    ///
    /// Order:
    /// 1. Explicit `override_model` if non-empty.
    /// 2. Configured `self.image_model` if non-empty.
    /// 3. Active `self.model` if it already looks image-capable.
    /// 4. For Gemini, best image-capable model in `discovered` or `recent_models()`.
    /// 5. Fallback to `self.model.trim()`.
    pub fn effective_image_model(&self, override_model: Option<&str>, discovered: &[String]) -> String {
        if let Some(m) = override_model.map(str::trim).filter(|m| !m.is_empty()) {
            return m.to_string();
        }
        let configured = self.image_model.trim();
        if !configured.is_empty() {
            return configured.to_string();
        }
        let main = self.model.trim();
        if is_image_capable_model(main) {
            return main.to_string();
        }
        if self.provider == AiProviderKind::Gemini {
            let candidates: Vec<&str> = discovered
                .iter()
                .chain(self.recent_models().iter())
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect();
            for preferred in GEMINI_IMAGE_MODEL_PREFERENCES {
                if let Some(found) = candidates
                    .iter()
                    .find(|c| c.eq_ignore_ascii_case(preferred))
                {
                    return (*found).to_string();
                }
            }
            if let Some(found) = candidates.iter().find(|c| is_image_capable_model(c)) {
                return (*found).to_string();
            }
        }
        main.to_string()
    }

    pub fn key_env_name(&self) -> Option<String> {
        match self.active_named() {
            Some(index) => {
                let name = self.named[index].api_key_env.trim();
                (!name.is_empty()).then(|| name.to_string())
            }
            None => self.provider.key_env().map(str::to_string),
        }
    }

    pub fn resolved_api_key(&self) -> (String, KeySource) {
        self.resolved_api_key_with(|name| std::env::var(name).ok())
    }

    pub fn resolved_api_key_with(
        &self,
        env: impl Fn(&str) -> Option<String>,
    ) -> (String, KeySource) {
        if let Some(name) = self.key_env_name()
            && let Some(value) = env(&name).filter(|value| !value.trim().is_empty())
        {
            return (value.trim().to_string(), KeySource::Env(name));
        }
        if self.active_named().is_none()
            && self.provider == AiProviderKind::Gemini
            && let Some(value) = env("GOOGLE_API_KEY").filter(|value| !value.trim().is_empty())
        {
            return (
                value.trim().to_string(),
                KeySource::Env("GOOGLE_API_KEY".to_string()),
            );
        }
        let saved = self.api_key.trim();
        if saved.is_empty() {
            (String::new(), KeySource::None)
        } else {
            (saved.to_string(), KeySource::Saved)
        }
    }

    pub fn recent_models(&self) -> &[String] {
        self.recent
            .models
            .get(&AiRecent::model_key(self.provider, &self.endpoint()))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn remember_current(&mut self) -> bool {
        let mut changed = false;
        if !self.server.trim().is_empty() {
            let server = self.endpoint();
            changed |= AiRecent::push(
                self.recent.servers.entry(self.provider).or_default(),
                &server,
            );
        }
        if !self.model.trim().is_empty() {
            let key = AiRecent::model_key(self.provider, &self.endpoint());
            let model = self.model.clone();
            changed |= AiRecent::push(self.recent.models.entry(key).or_default(), &model);
        }
        changed
    }

    pub fn remember_model(&mut self, model: &str) -> bool {
        let model = model.trim();
        if model.is_empty() {
            return false;
        }
        let key = AiRecent::model_key(self.provider, &self.endpoint());
        AiRecent::push(self.recent.models.entry(key).or_default(), model)
    }

    pub fn translate_model_override(&self) -> &str {
        self.translate
            .model_by_provider
            .get(&self.active_provider_id())
            .map(String::as_str)
            .map(str::trim)
            .unwrap_or("")
    }

    pub fn set_translate_model_override(&mut self, model: &str) {
        let id = self.active_provider_id();
        let trimmed = model.trim();
        if trimmed.is_empty() {
            self.translate.model_by_provider.remove(&id);
        } else {
            self.translate
                .model_by_provider
                .insert(id, trimmed.to_string());
        }
    }

    pub fn effective_translate_model(&self) -> &str {
        let override_model = self.translate_model_override();
        if !override_model.is_empty() {
            override_model
        } else {
            self.model.trim()
        }
    }

    pub fn tool_target(&self, tool_id: &str) -> Option<&ModelTarget> {
        self.tool_models.get(&tool_id.trim().to_ascii_lowercase())
    }

    pub fn set_tool_target(&mut self, tool_id: &str, target: Option<ModelTarget>) {
        let key = tool_id.trim().to_ascii_lowercase();
        if key.is_empty() {
            return;
        }
        match target {
            Some(mut target) => {
                target.sanitize();
                self.tool_models.insert(key, target);
            }
            None => {
                self.tool_models.remove(&key);
            }
        }
    }

    /// Returns the configured OCR target, defaulting to built-in local `openthaiv2`.
    pub fn ocr_target(&self) -> ModelTarget {
        self.tool_target(TOOL_OCR)
            .cloned()
            .unwrap_or_else(ModelTarget::native_default_ocr)
    }

    pub fn set_ocr_target(&mut self, mut target: ModelTarget) {
        target.sanitize();
        if target.is_default_native_ocr() {
            self.tool_models.remove(TOOL_OCR);
        } else {
            self.tool_models.insert(TOOL_OCR.to_string(), target);
        }
    }

    /// Appends a ComfyUI-style external model directory for `category` (deduplicated).
    pub fn add_extra_model_path(&mut self, category: &str, raw_path: &str) -> bool {
        let cat = category.trim().to_ascii_lowercase();
        let path = raw_path.trim().to_string();
        if cat.is_empty() || path.is_empty() {
            return false;
        }
        let list = self.extra_model_paths.entry(cat).or_default();
        if list
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&path))
        {
            return false;
        }
        list.push(path);
        true
    }

    /// Removes a configured external model directory for `category`.
    pub fn remove_extra_model_path(&mut self, category: &str, raw_path: &str) -> bool {
        let cat = category.trim().to_ascii_lowercase();
        let target = raw_path.trim();
        let Some(list) = self.extra_model_paths.get_mut(&cat) else {
            return false;
        };
        let before = list.len();
        list.retain(|existing| !existing.eq_ignore_ascii_case(target));
        let changed = list.len() != before;
        if list.is_empty() {
            self.extra_model_paths.remove(&cat);
        }
        changed
    }

    /// Clones `self` switched to `provider_id` without mutating `self`.
    /// When `provider_id` is `None` or blank, returns the active provider config as-is.
    pub fn resolve_provider(&self, provider_id: Option<&str>) -> Result<Self, String> {
        let Some(raw) = provider_id.map(str::trim).filter(|id| !id.is_empty()) else {
            return Ok(self.clone());
        };
        let mut resolved = self.clone();
        if resolved.select_by_id(raw) {
            return Ok(resolved);
        }
        // Also allow matching a named provider by bare name (e.g. CLI `--provider "Lab GPU"`).
        if resolved.switch_named(raw) {
            return Ok(resolved);
        }
        Err(format!("Unknown AI provider `{raw}`"))
    }

    pub fn provider_label_for(&self, provider_id: Option<&str>) -> String {
        let resolved = self
            .resolve_provider(provider_id)
            .unwrap_or_else(|_| self.clone());
        resolved
            .active_named()
            .map(|idx| resolved.named[idx].name.clone())
            .unwrap_or_else(|| resolved.provider.label().to_string())
    }

    pub fn recent_models_for(&self, provider_id: Option<&str>) -> Vec<String> {
        let Ok(resolved) = self.resolve_provider(provider_id) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        let mut push = |m: &str| {
            let trimmed = m.trim();
            if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
                out.push(trimmed.to_string());
            }
        };
        if let Some(idx) = resolved.active_named() {
            for m in &resolved.named[idx].models {
                push(m);
            }
        }
        for m in resolved.recent_models() {
            push(m);
        }
        push(&resolved.model);
        out
    }

    pub fn remember_model_for(&mut self, provider_id: Option<&str>, model: &str) -> bool {
        let model = model.trim();
        if model.is_empty() {
            return false;
        }
        let Ok(resolved) = self.resolve_provider(provider_id) else {
            return false;
        };
        let key = AiRecent::model_key(resolved.provider, &resolved.endpoint());
        AiRecent::push(self.recent.models.entry(key).or_default(), model)
    }

    pub fn resolved_max_tokens(&self) -> Option<u32> {
        let raw = self.max_tokens.trim();
        if raw.is_empty() {
            return self.provider.is_local().then_some(LOCAL_MAX_TOKENS);
        }
        if matches!(raw.to_ascii_lowercase().as_str(), "off" | "none" | "0") {
            return None;
        }
        match raw.parse::<u32>() {
            Ok(n) if (1..=MAX_TOKENS_LIMIT).contains(&n) => Some(n),
            _ => self.provider.is_local().then_some(LOCAL_MAX_TOKENS),
        }
    }

    pub fn resolved_context_size(&self) -> u32 {
        let raw = self.context_size.trim();
        if raw.is_empty() || raw.eq_ignore_ascii_case("auto") {
            return 16384;
        }
        raw.parse::<u32>()
            .ok()
            .filter(|n| (1024..=262_144).contains(n))
            .unwrap_or(16384)
    }

    pub fn resolved_timeout(&self) -> u32 {
        if TIMEOUT_RANGE.contains(&self.request_timeout) {
            self.request_timeout
        } else {
            DEFAULT_TIMEOUT_SECS
        }
    }

    pub fn resolved_retries(&self) -> u32 {
        self.retries.min(MAX_RETRIES)
    }

    /// OpenRouter attribution headers; empty for all other providers.
    pub fn extra_headers(&self) -> Vec<(String, String)> {
        if self.provider != AiProviderKind::OpenRouter {
            return Vec::new();
        }
        let mut headers = Vec::new();
        let referer = self.openrouter_referer.trim();
        if !referer.is_empty() {
            headers.push(("HTTP-Referer".to_string(), referer.to_string()));
        }
        let title = self.openrouter_app_name.trim();
        if !title.is_empty() {
            headers.push(("X-Title".to_string(), title.to_string()));
        }
        headers
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_provider_is_bionic_lmstudio() {
        let cfg = AiConfig::default();
        assert_eq!(cfg.provider, AiProviderKind::LmStudio);
        assert_eq!(cfg.provider.label(), "Bionic LMStudio");
        assert_eq!(cfg.endpoint(), "http://127.0.0.1:1234/v1");
        assert_eq!(cfg.active_provider_id(), "builtin:lmstudio");
        assert!(cfg.provider.is_local());
    }

    #[test]
    fn switching_providers_preserves_each_profile() {
        let mut cfg = AiConfig {
            model: "qwen3-8b".into(),
            server: "http://127.0.0.1:1234/v1".into(),
            ..Default::default()
        };

        cfg.switch_provider(AiProviderKind::OpenRouter);
        assert_eq!(cfg.provider, AiProviderKind::OpenRouter);
        assert_eq!(cfg.endpoint(), "https://openrouter.ai/api/v1");
        assert!(cfg.model.is_empty());

        cfg.model = "anthropic/claude-sonnet-4".into();
        cfg.api_key = "sk-or-test".into();

        cfg.switch_provider(AiProviderKind::LmStudio);
        assert_eq!(cfg.provider, AiProviderKind::LmStudio);
        assert_eq!(cfg.model, "qwen3-8b");
        assert!(cfg.api_key.is_empty());

        cfg.switch_provider(AiProviderKind::OpenRouter);
        assert_eq!(cfg.model, "anthropic/claude-sonnet-4");
        assert_eq!(cfg.api_key, "sk-or-test");
    }

    #[test]
    fn named_provider_lifecycle_validates_and_switches() {
        let mut cfg = AiConfig::default();
        assert!(cfg.add_named("").is_err());
        assert!(cfg.add_named("Ollama").is_err());
        assert!(cfg.add_named("bad:name").is_err());

        cfg.server = "http://10.0.0.5:1234/v1".into();
        cfg.add_named("Lab GPU").unwrap();
        assert_eq!(cfg.active_provider_id(), "named:Lab GPU");
        assert_eq!(cfg.provider, AiProviderKind::LmStudio);
        assert_eq!(cfg.endpoint(), "http://10.0.0.5:1234/v1");

        cfg.model = "llama-3.3-70b".into();
        assert_eq!(cfg.rename_named("Office GPU"), Ok(true));
        assert_eq!(cfg.active_provider_id(), "named:Office GPU");
        assert!(cfg.set_named_kind(AiProviderKind::OpenaiCompatible));
        assert!(cfg.set_named_key_env("OFFICE_AI_KEY"));

        cfg.switch_provider(AiProviderKind::LmStudio);
        assert_eq!(cfg.active_provider_id(), "builtin:lmstudio");
        assert!(cfg.select_by_id("named:Office GPU"));
        assert_eq!(cfg.model, "llama-3.3-70b");
        assert_eq!(cfg.key_env_name().as_deref(), Some("OFFICE_AI_KEY"));

        assert_eq!(cfg.delete_named().as_deref(), Some("Office GPU"));
        assert!(cfg.active_named().is_none());
    }

    #[test]
    fn env_key_overrides_saved_key() {
        let mut cfg = AiConfig::default();
        cfg.switch_provider(AiProviderKind::OpenRouter);
        cfg.api_key = "saved-key".into();

        assert_eq!(
            cfg.resolved_api_key_with(|_| None),
            ("saved-key".into(), KeySource::Saved)
        );
        assert_eq!(
            cfg.resolved_api_key_with(
                |name| (name == "OPENROUTER_API_KEY").then(|| "env-key".into())
            ),
            (
                "env-key".into(),
                KeySource::Env("OPENROUTER_API_KEY".into())
            )
        );
    }

    #[test]
    fn legacy_and_partial_json_round_trip() {
        let legacy = r#"{"provider":"bionic","model":"local-model"}"#;
        let cfg: AiConfig = serde_json::from_str(legacy).unwrap();
        assert_eq!(cfg.provider, AiProviderKind::LmStudio);
        assert_eq!(cfg.model, "local-model");
        assert_eq!(cfg.request_timeout, DEFAULT_TIMEOUT_SECS);
        assert_eq!(cfg.retries, DEFAULT_RETRIES);

        let dir = std::env::temp_dir().join(format!("duckx-ai-cfg-{}", std::process::id()));
        let path = dir.join("ai_providers.json");
        cfg.save_to(&path);
        let back = AiConfig::load_from(&path);
        assert_eq!(back, cfg);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn translate_prefs_defaults_and_per_provider_override() {
        let mut cfg = AiConfig::default();
        assert_eq!(cfg.translate.source_lang, DEFAULT_TRANSLATE_SOURCE);
        assert_eq!(cfg.translate.target_lang, DEFAULT_TRANSLATE_TARGET);
        assert!(cfg.translate.is_default());
        assert_eq!(cfg.effective_translate_model(), "");

        cfg.model = "qwen3-32b".into();
        assert_eq!(cfg.effective_translate_model(), "qwen3-32b");

        cfg.set_translate_model_override("qwen3-4b");
        assert_eq!(cfg.translate_model_override(), "qwen3-4b");
        assert_eq!(cfg.effective_translate_model(), "qwen3-4b");

        cfg.switch_provider(AiProviderKind::OpenRouter);
        cfg.model = "anthropic/claude-sonnet-4".into();
        assert_eq!(cfg.translate_model_override(), "");
        assert_eq!(cfg.effective_translate_model(), "anthropic/claude-sonnet-4");

        cfg.set_translate_model_override("google/gemini-2.5-flash");
        assert_eq!(cfg.effective_translate_model(), "google/gemini-2.5-flash");

        cfg.switch_provider(AiProviderKind::LmStudio);
        assert_eq!(cfg.effective_translate_model(), "qwen3-4b");

        // Clearing override falls back to main model.
        cfg.set_translate_model_override("   ");
        assert_eq!(cfg.translate_model_override(), "");
        assert_eq!(cfg.effective_translate_model(), "qwen3-32b");
    }

    #[test]
    fn translate_override_follows_named_provider_rename_and_delete() {
        let mut cfg = AiConfig::default();
        cfg.add_named("Fast Local").unwrap();
        cfg.model = "llama-3.3-70b".into();
        cfg.set_translate_model_override("llama-3.2-3b");

        assert_eq!(cfg.rename_named("Fast GPU"), Ok(true));
        assert_eq!(cfg.translate_model_override(), "llama-3.2-3b");
        assert!(
            !cfg.translate
                .model_by_provider
                .contains_key("named:Fast Local")
        );

        assert_eq!(cfg.delete_named().as_deref(), Some("Fast GPU"));
        assert!(
            !cfg.translate
                .model_by_provider
                .contains_key("named:Fast GPU")
        );
    }

    #[test]
    fn translate_prefs_omitted_in_legacy_json_uses_defaults() {
        let json = r#"{"provider":"ollama","model":"qwen3:8b"}"#;
        let mut cfg: AiConfig = serde_json::from_str(json).unwrap();
        cfg.sanitize();
        assert_eq!(cfg.translate.source_lang, "auto");
        assert_eq!(cfg.translate.target_lang, "en");
        assert!(cfg.translate.model_by_provider.is_empty());
        assert_eq!(cfg.effective_translate_model(), "qwen3:8b");
        assert!(cfg.ocr_target().is_default_native_ocr());
    }

    #[test]
    fn ocr_target_routing_and_provider_resolution() {
        let mut cfg = AiConfig {
            model: "qwen3-8b".into(),
            ..Default::default()
        };
        cfg.switch_provider(AiProviderKind::Ollama);
        cfg.model = "qwen2.5vl:7b".into();
        cfg.switch_provider(AiProviderKind::LmStudio);

        // Default OCR target is native openthaiv2 and omits from JSON.
        assert!(cfg.ocr_target().is_default_native_ocr());
        assert!(!cfg.tool_models.contains_key(TOOL_OCR));

        // Legacy & alternate native engines round-trip cleanly through JSON.
        cfg.set_ocr_target(ModelTarget::native_ocrs());
        let ocrs_json = serde_json::to_string(&cfg).unwrap();
        let ocrs_back: AiConfig = serde_json::from_str(&ocrs_json).unwrap();
        assert!(ocrs_back.ocr_target().is_native_ocrs());

        cfg.set_ocr_target(ModelTarget::native_ppocrv6());
        let v6_json = serde_json::to_string(&cfg).unwrap();
        let v6_back: AiConfig = serde_json::from_str(&v6_json).unwrap();
        assert_eq!(v6_back.ocr_target(), ModelTarget::native_ppocrv6());

        // Assign OCR to Ollama without changing active provider (LmStudio).
        cfg.set_ocr_target(ModelTarget::provider(
            Some("builtin:ollama".into()),
            Some("qwen2.5vl:7b".into()),
        ));
        assert_eq!(cfg.provider, AiProviderKind::LmStudio);

        let resolved = cfg.resolve_provider(Some("builtin:ollama")).unwrap();
        assert_eq!(resolved.provider, AiProviderKind::Ollama);
        assert_eq!(resolved.model, "qwen2.5vl:7b");

        // Round-trip serialization preserves tool_models and extra_model_paths.
        cfg.extra_model_paths.insert(
            "checkpoints".into(),
            vec!["D:/ComfyUI/models/checkpoints".into()],
        );
        let json = serde_json::to_string(&cfg).unwrap();
        let mut back: AiConfig = serde_json::from_str(&json).unwrap();
        back.sanitize();
        assert_eq!(back, cfg);

        // Resetting back to default native OCR removes the entry cleanly.
        back.set_ocr_target(ModelTarget::native_default_ocr());
        assert!(!back.tool_models.contains_key(TOOL_OCR));
    }

    #[test]
    fn tool_models_follow_named_provider_rename_and_delete() {
        let mut cfg = AiConfig::default();
        cfg.add_named("Vision Box").unwrap();
        cfg.set_ocr_target(ModelTarget::provider(
            Some("named:Vision Box".into()),
            Some("qwen2.5-vl".into()),
        ));

        assert_eq!(cfg.rename_named("GPU Box"), Ok(true));
        assert_eq!(
            cfg.ocr_target(),
            ModelTarget::Provider {
                provider_id: Some("named:GPU Box".into()),
                model: Some("qwen2.5-vl".into()),
            }
        );

        assert_eq!(cfg.delete_named().as_deref(), Some("GPU Box"));
        assert_eq!(
            cfg.ocr_target(),
            ModelTarget::Provider {
                provider_id: None,
                model: None,
            }
        );
    }

    #[test]
    fn gemini_provider_aliases_env_precedence_and_vertex_default_endpoint() {
        let mut cfg = AiConfig::default();
        assert_eq!(AiProviderKind::parse("gemini"), Some(AiProviderKind::Gemini));
        assert_eq!(AiProviderKind::parse("google"), Some(AiProviderKind::Gemini));
        assert_eq!(
            AiProviderKind::parse("google-gemini"),
            Some(AiProviderKind::Gemini)
        );
        assert_eq!(AiProviderKind::parse("vertex"), Some(AiProviderKind::Gemini));
        assert_eq!(
            AiProviderKind::parse("vertex-ai"),
            Some(AiProviderKind::Gemini)
        );
        assert_eq!(
            AiProviderKind::parse("vertex-express"),
            Some(AiProviderKind::Gemini)
        );
        // Existing custom providers named "Google AI Studio" must never collide.
        assert_eq!(AiProviderKind::parse("Google AI Studio"), None);
        assert!(cfg.add_named("Google AI Studio").is_ok());

        cfg.switch_provider(AiProviderKind::Gemini);
        assert_eq!(cfg.active_provider_id(), "builtin:gemini");
        assert_eq!(cfg.provider.label(), "Google Gemini");
        assert!(!cfg.provider.is_local());
        assert_eq!(cfg.endpoint(), GEMINI_DEFAULT_SERVER);

        cfg.api_key = "AIzaTestKey".into();
        assert_eq!(cfg.endpoint(), GEMINI_DEFAULT_SERVER);
        assert!(!is_vertex_express_key(&cfg.api_key));

        cfg.api_key = "AQ.VertexExpressTestKey".into();
        assert!(is_vertex_express_key(&cfg.api_key));
        assert_eq!(cfg.endpoint(), GEMINI_DEFAULT_SERVER);

        // Explicit server overrides the default (including Vertex AI Express).
        cfg.server = VERTEX_EXPRESS_DEFAULT_SERVER.into();
        assert_eq!(cfg.endpoint(), VERTEX_EXPRESS_DEFAULT_SERVER);
        cfg.server = "https://custom.example.com/v1beta".into();
        assert_eq!(cfg.endpoint(), "https://custom.example.com/v1beta");
        cfg.server.clear();

        // GEMINI_API_KEY takes precedence over GOOGLE_API_KEY and saved key.
        assert_eq!(
            cfg.resolved_api_key_with(|name| match name {
                "GEMINI_API_KEY" => Some("gem-env".into()),
                "GOOGLE_API_KEY" => Some("goog-env".into()),
                _ => None,
            }),
            ("gem-env".into(), KeySource::Env("GEMINI_API_KEY".into()))
        );
        assert_eq!(
            cfg.resolved_api_key_with(|name| match name {
                "GOOGLE_API_KEY" => Some("goog-env".into()),
                _ => None,
            }),
            ("goog-env".into(), KeySource::Env("GOOGLE_API_KEY".into()))
        );
        assert_eq!(
            cfg.resolved_api_key_with(|_| None),
            ("AQ.VertexExpressTestKey".into(), KeySource::Saved)
        );
    }

    #[test]
    fn image_model_profile_persistence_and_resolution() {
        let mut cfg = AiConfig {
            model: "qwen3-8b".into(),
            image_model: "flux-dev".into(),
            ..Default::default()
        };
        assert_eq!(cfg.effective_image_model(None, &[]), "flux-dev");
        assert_eq!(cfg.effective_image_model(Some("override-img"), &[]), "override-img");

        cfg.switch_provider(AiProviderKind::Gemini);
        assert!(cfg.image_model.is_empty());
        cfg.model = "gemini-2.5-flash".into();
        let discovered = vec![
            "gemini-2.5-flash".to_string(),
            "gemini-2.5-flash-image".to_string(),
            "gemini-3.1-flash-image-preview".to_string(),
        ];
        assert_eq!(
            cfg.effective_image_model(None, &discovered),
            "gemini-3.1-flash-image-preview"
        );
        cfg.image_model = "imagen-3.0-generate-002".into();
        assert_eq!(
            cfg.effective_image_model(None, &discovered),
            "imagen-3.0-generate-002"
        );

        let json = serde_json::to_string(&cfg).unwrap();
        let back: AiConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(back.image_model, "imagen-3.0-generate-002");

        // Switching back preserves LmStudio's image_model.
        cfg.switch_provider(AiProviderKind::LmStudio);
        assert_eq!(cfg.image_model, "flux-dev");

        // Legacy JSON without image_model loads cleanly.
        let legacy: AiConfig = serde_json::from_str(r#"{"provider":"gemini","model":"gemini-2.5-pro"}"#).unwrap();
        assert!(legacy.image_model.is_empty());

        assert!(is_image_capable_model("gemini-2.5-flash-image"));
        assert!(is_image_capable_model("imagen-3.0-generate-002"));
        assert!(is_image_capable_model("black-forest-labs/flux-schnell"));
        assert!(!is_image_capable_model("gemini-2.5-flash"));
        assert!(is_imagen_predict_model("models/imagen-3.0-generate-002"));
        assert!(is_imagen_predict_model("publishers/google/models/imagen-4.0"));
        assert!(!is_imagen_predict_model("gemini-2.5-flash-image"));
    }
}
