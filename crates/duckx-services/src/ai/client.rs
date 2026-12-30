//! Blocking HTTP client for AI providers (`Bionic LMStudio`, `Ollama`,
//! `OpenAI-compatible`, `OpenRouter`, `Google Gemini`).
//!
//! Modeled after `Manuree/duckx-code` (`src/agent/provider.rs`) using
//! `reqwest::blocking::Client` so calls run on background threads without
//! touching the GPUI UI thread.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use serde_json::{Map, Value, json};

use super::config::{
    AiConfig, AiProviderKind, GEMINI_DEFAULT_SERVER, GEMINI_IMAGE_MODEL_PREFERENCES,
    is_image_capable_model, is_imagen_predict_model,
};

const MAX_BACKOFF: Duration = Duration::from_secs(30);
const MAX_DOWNLOAD_FILE_BYTES: u64 = 32 * 1024 * 1024;

/// Default model IDs shown after verifying a Vertex AI Express Mode API key
/// (Express Mode does not expose a `GET /models` listing endpoint).
pub const VERTEX_EXPRESS_DEFAULT_MODELS: &[&str] = &[
    "gemini-2.5-flash",
    "gemini-2.5-pro",
    "gemini-2.5-flash-lite",
    "gemini-3.1-flash-image-preview",
    "gemini-3-pro-image-preview",
    "gemini-2.5-flash-image",
    "gemini-2.0-flash",
];

/// Binary or text file returned natively by an AI provider or agent tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiReturnedFile {
    pub name: Option<String>,
    pub mime_type: String,
    pub bytes: Vec<u8>,
}

impl AiReturnedFile {
    pub fn is_svg(&self) -> bool {
        let mime = self.mime_type.trim().to_ascii_lowercase();
        let name_svg = self
            .name
            .as_deref()
            .is_some_and(|n| n.to_ascii_lowercase().ends_with(".svg"));
        if mime == "image/svg+xml" || name_svg {
            return true;
        }
        if (mime.starts_with("text/") || mime == "application/xml" || mime.is_empty())
            && let Ok(s) = std::str::from_utf8(&self.bytes)
        {
            let t = s.trim_start();
            return t.starts_with("<svg") || (t.starts_with("<?xml") && t.contains("<svg"));
        }
        false
    }

    pub fn is_raster_image(&self) -> bool {
        if self.is_svg() {
            return false;
        }
        let mime = self.mime_type.trim().to_ascii_lowercase();
        if mime.starts_with("image/") {
            return true;
        }
        self.bytes.starts_with(b"\x89PNG\r\n\x1a\n")
            || self.bytes.starts_with(&[0xFF, 0xD8, 0xFF])
            || (self.bytes.len() >= 12
                && &self.bytes[0..4] == b"RIFF"
                && &self.bytes[8..12] == b"WEBP")
            || self.bytes.starts_with(b"GIF87a")
            || self.bytes.starts_with(b"GIF89a")
    }

    pub fn suggested_extension(&self) -> &'static str {
        let mime = self.mime_type.trim().to_ascii_lowercase();
        match mime.as_str() {
            "image/png" => "png",
            "image/jpeg" | "image/jpg" => "jpg",
            "image/webp" => "webp",
            "image/gif" => "gif",
            "image/bmp" => "bmp",
            "image/svg+xml" => "svg",
            "application/pdf" => "pdf",
            "application/json" => "json",
            "text/markdown" => "md",
            "text/plain" => "txt",
            "text/html" => "html",
            "text/css" => "css",
            "text/csv" => "csv",
            "text/xml" | "application/xml" => "xml",
            "text/javascript" | "application/javascript" => "js",
            "application/zip" => "zip",
            "audio/mpeg" | "audio/mp3" => "mp3",
            "audio/wav" | "audio/x-wav" => "wav",
            "audio/ogg" => "ogg",
            "video/mp4" => "mp4",
            "video/webm" => "webm",
            _ => {
                if self.is_svg() {
                    "svg"
                } else if self.is_raster_image() {
                    match detect_image_mime(&self.bytes) {
                        "image/jpeg" => "jpg",
                        "image/webp" => "webp",
                        "image/gif" => "gif",
                        _ => "png",
                    }
                } else {
                    "bin"
                }
            }
        }
    }

    pub fn display_name(&self, index: usize) -> String {
        if let Some(raw) = self.name.as_deref() {
            let clean = raw
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(raw)
                .trim();
            if !clean.is_empty() {
                return clean.to_string();
            }
        }
        let ext = self.suggested_extension();
        let stem = if self.is_raster_image() || self.is_svg() {
            "ai_image"
        } else {
            "ai_file"
        };
        if index == 0 {
            format!("{stem}.{ext}")
        } else {
            format!("{stem}_{}.{ext}", index + 1)
        }
    }
}

/// Result of a single non-streaming completion request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiReply {
    pub content: String,
    pub thinking: String,
    pub usage: Option<u32>,
    pub files: Vec<AiReturnedFile>,
}

/// A single tool call requested by an AI model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

/// Result of a single non-streaming tool-enabled chat completion request.
#[derive(Debug, Clone, PartialEq)]
pub enum AiToolChatReply {
    /// Model responded with final assistant text (no tool calls).
    Text(AiReply),
    /// Model requested one or more tool calls.
    ToolCalls {
        assistant_message: Value,
        calls: Vec<AiToolCall>,
        thinking: String,
        usage: Option<u32>,
        files: Vec<AiReturnedFile>,
    },
    /// Provider or model rejected tool calling; caller should fall back to single-turn prompting.
    ToolsUnsupported,
}

/// Normalizes an OpenAI-compatible base URL.
///
/// Trims whitespace and trailing slashes. For `LmStudio` (`Bionic LMStudio`),
/// if a user enters `http://127.0.0.1:1234` with no path, `/v1` is appended
/// automatically so `/models` and `/chat/completions` resolve cleanly.
pub fn normalize_openai_base(endpoint: &str, kind: AiProviderKind) -> String {
    let trimmed = endpoint.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return kind.default_server().to_string();
    }
    if kind == AiProviderKind::LmStudio
        && let Some((scheme, rest)) = trimmed.split_once("://")
        && !rest.contains('/')
    {
        return format!("{scheme}://{rest}/v1");
    }
    trimmed.to_string()
}

/// Returns `true` when `endpoint` targets Vertex AI (`aiplatform.googleapis.com` or `/publishers/`).
pub fn is_vertex_endpoint(endpoint: &str) -> bool {
    let lower = endpoint.trim().to_ascii_lowercase();
    lower.contains("aiplatform.googleapis.com") || lower.contains("/publishers/")
}

/// Strips leading `publishers/google/models/` or `models/` prefixes from a Gemini model ID.
pub fn gemini_model_id(model: &str) -> &str {
    let trimmed = model.trim();
    let trimmed = trimmed
        .strip_prefix("publishers/google/models/")
        .unwrap_or(trimmed);
    trimmed.strip_prefix("models/").unwrap_or(trimmed).trim()
}

/// Normalizes a Gemini Developer API or Vertex AI Express base URL.
pub fn normalize_gemini_base(endpoint: &str, _api_key: &str) -> String {
    let mut trimmed = endpoint.trim().trim_end_matches('/').to_string();
    if trimmed.is_empty() {
        return GEMINI_DEFAULT_SERVER.to_string();
    }

    for suffix in ["/openai", "/models"] {
        if trimmed.len() >= suffix.len()
            && trimmed[trimmed.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
        {
            trimmed.truncate(trimmed.len() - suffix.len());
            trimmed = trimmed.trim_end_matches('/').to_string();
        }
    }

    if let Some((scheme, rest)) = trimmed.split_once("://") {
        let (host_port, path) = match rest.split_once('/') {
            Some((h, p)) => (h, format!("/{p}")),
            None => (rest, String::new()),
        };
        let host_lower = host_port.to_ascii_lowercase();
        let path_lower = path.to_ascii_lowercase();

        if host_lower.ends_with("aiplatform.googleapis.com") && !path_lower.contains("/publishers/") {
            if path.is_empty() {
                return format!("{scheme}://{host_port}/v1/publishers/google");
            }
            if path_lower == "/v1" || path_lower == "/v1beta1" || path_lower.contains("/projects/") {
                return format!("{scheme}://{host_port}{path}/publishers/google");
            }
        } else if host_lower == "generativelanguage.googleapis.com" && path.is_empty() {
            return format!("{scheme}://{host_port}/v1beta");
        }
    }

    trimmed
}

/// Gemini / Vertex AI `:generateContent` URL.
pub fn gemini_generate_url(endpoint: &str, api_key: &str, model: &str) -> String {
    format!(
        "{}/models/{}:generateContent",
        normalize_gemini_base(endpoint, api_key),
        gemini_model_id(model)
    )
}

/// Gemini / Vertex AI `:countTokens` URL.
pub fn gemini_count_tokens_url(endpoint: &str, api_key: &str, model: &str) -> String {
    format!(
        "{}/models/{}:countTokens",
        normalize_gemini_base(endpoint, api_key),
        gemini_model_id(model)
    )
}

/// Gemini / Vertex AI Imagen `:predict` URL.
pub fn gemini_predict_url(endpoint: &str, api_key: &str, model: &str) -> String {
    format!(
        "{}/models/{}:predict",
        normalize_gemini_base(endpoint, api_key),
        gemini_model_id(model)
    )
}

/// `/api/tags` for Ollama, `/models` for Gemini and every OpenAI-compatible server.
pub fn models_url(endpoint: &str, kind: AiProviderKind) -> String {
    let trimmed = endpoint.trim().trim_end_matches('/');
    if kind == AiProviderKind::Ollama {
        let base = trimmed.strip_suffix("/v1").unwrap_or(trimmed);
        format!("{}/api/tags", base.trim_end_matches('/'))
    } else if kind == AiProviderKind::Gemini {
        format!("{}/models", normalize_gemini_base(trimmed, ""))
    } else {
        format!("{}/models", normalize_openai_base(trimmed, kind))
    }
}

/// OpenAI `/chat/completions` URL.
pub fn completions_url(endpoint: &str, kind: AiProviderKind) -> String {
    format!("{}/chat/completions", normalize_openai_base(endpoint, kind))
}

/// Native Ollama `/api/chat` URL (strips trailing `/v1` if present).
pub fn ollama_chat_url(endpoint: &str) -> String {
    let trimmed = endpoint.trim().trim_end_matches('/');
    let base = trimmed
        .strip_suffix("/v1")
        .unwrap_or(trimmed)
        .trim_end_matches('/');
    format!("{base}/api/chat")
}

/// Extracts model IDs from either Ollama `/api/tags` (`models[].name`) or
/// OpenAI `/models` (`data[].id`).
pub fn parse_model_names(text: &str) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    for (list, field) in [("models", "name"), ("data", "id")] {
        if let Some(arr) = value.get(list).and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(name) = item.get(field).and_then(|v| v.as_str()) {
                    let name = name.trim();
                    if !name.is_empty() && seen.insert(name.to_string()) {
                        names.push(name.to_string());
                    }
                }
            }
        }
    }
    names
}

/// Splits `<think>…</think>` (including DeepSeek-R1 leading `...</think>`) out of `text`.
pub fn split_think_tags(text: &str) -> (String, String) {
    let mut visible = String::new();
    let mut thinking = String::new();
    let mut rest = text;

    if let Some(end) = rest.find("</think>") {
        let before = &rest[..end];
        if !before.contains("<think>") {
            let piece = before.trim();
            if !piece.is_empty() {
                thinking.push_str(piece);
            }
            rest = &rest[end + "</think>".len()..];
        }
    }

    while let Some(start) = rest.find("<think>") {
        visible.push_str(&rest[..start]);
        rest = &rest[start + "<think>".len()..];
        if let Some(end) = rest.find("</think>") {
            let piece = rest[..end].trim();
            if !piece.is_empty() {
                if !thinking.is_empty() {
                    thinking.push('\n');
                }
                thinking.push_str(piece);
            }
            rest = &rest[end + "</think>".len()..];
        } else {
            let piece = rest.trim();
            if !piece.is_empty() {
                if !thinking.is_empty() {
                    thinking.push('\n');
                }
                thinking.push_str(piece);
            }
            rest = "";
            break;
        }
    }

    visible.push_str(rest);
    (visible.trim().to_string(), thinking)
}

fn http_err(url: &str, err: reqwest::Error) -> String {
    if err.is_timeout() {
        return format!(
            "Timed out talking to {url}. Raise Request Timeout in Settings → AI Providers if the model is still loading."
        );
    }
    if err.is_connect() {
        return format!(
            "Cannot reach {url}: {err}. Check that the server is running (e.g. Bionic LMStudio on http://127.0.0.1:1234/v1)."
        );
    }
    format!("Cannot reach {url}: {err}")
}

fn error_text(text: &str) -> String {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return text.to_string();
    };
    value
        .pointer("/error/message")
        .or_else(|| value.pointer("/0/error/message"))
        .and_then(Value::as_str)
        .or_else(|| value.get("error").and_then(Value::as_str))
        .map(str::to_string)
        .unwrap_or_else(|| text.to_string())
}

fn status_error(status: reqwest::StatusCode, text: &str) -> String {
    let snippet: String = error_text(text).chars().take(300).collect();
    let hint = match status.as_u16() {
        401 => " (check the API key in Settings → AI Providers)",
        402 => " (the account is out of credits)",
        403 => " (this key cannot use that model)",
        429 => " (rate limited; raise Retries or wait)",
        _ => "",
    };
    format!("Server returned {status}{hint}: {snippet}")
}

fn prepare(
    mut request: reqwest::blocking::RequestBuilder,
    api_key: &str,
    headers: &[(String, String)],
) -> reqwest::blocking::RequestBuilder {
    let key = api_key.trim();
    if !key.is_empty() {
        request = request.bearer_auth(key);
    }
    for (name, value) in headers {
        if !name.trim().is_empty() && !value.trim().is_empty() {
            request = request.header(name.trim(), value.trim());
        }
    }
    request
}

fn prepare_gemini(
    mut request: reqwest::blocking::RequestBuilder,
    api_key: &str,
    headers: &[(String, String)],
) -> reqwest::blocking::RequestBuilder {
    let key = api_key.trim();
    if !key.is_empty() {
        request = request.header("x-goog-api-key", key);
    }
    for (name, value) in headers {
        if !name.trim().is_empty() && !value.trim().is_empty() {
            request = request.header(name.trim(), value.trim());
        }
    }
    request
}

fn parse_gemini_model_names(text: &str) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    if let Some(arr) = value.get("models").and_then(Value::as_array) {
        for item in arr {
            if let Some(methods) = item
                .get("supportedGenerationMethods")
                .and_then(Value::as_array)
                && !methods.iter().any(|m| {
                    matches!(m.as_str(), Some("generateContent" | "predict"))
                })
            {
                continue;
            }
            if let Some(raw_name) = item.get("name").and_then(Value::as_str) {
                let id = gemini_model_id(raw_name);
                if !id.is_empty() && seen.insert(id.to_string()) {
                    names.push(id.to_string());
                }
            }
        }
    }
    if names.is_empty() {
        return parse_model_names(text);
    }
    let mut prioritized = Vec::with_capacity(names.len());
    for preferred in VERTEX_EXPRESS_DEFAULT_MODELS
        .iter()
        .chain(GEMINI_IMAGE_MODEL_PREFERENCES.iter())
    {
        if let Some(pos) = names.iter().position(|n| n == preferred) {
            prioritized.push(names.remove(pos));
        }
    }
    prioritized.extend(names);
    prioritized
}

/// Fetches available model IDs from the configured provider.
pub fn list_models(config: &AiConfig) -> Result<Vec<String>, String> {
    let endpoint = config.endpoint();
    let (api_key, _) = config.resolved_api_key();
    let headers = config.extra_headers();
    list_models_at(&endpoint, config.provider, &api_key, &headers)
}

/// Fetches available model IDs from an explicit endpoint/protocol.
pub fn list_models_at(
    endpoint: &str,
    kind: AiProviderKind,
    api_key: &str,
    headers: &[(String, String)],
) -> Result<Vec<String>, String> {
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|err| format!("Cannot start HTTP client: {err}"))?;

    if kind == AiProviderKind::Gemini {
        let base = normalize_gemini_base(endpoint, api_key);
        let probe_vertex_express = || -> Result<Vec<String>, String> {
            let probe_url = gemini_count_tokens_url(&base, api_key, "gemini-2.5-flash");
            let body = r#"{"contents":[{"role":"user","parts":[{"text":"ping"}]}]}"#;
            let resp = prepare_gemini(client.post(&probe_url), api_key, headers)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body)
                .send()
                .map_err(|err| http_err(&probe_url, err))?;
            let status = resp.status();
            let text = resp
                .text()
                .map_err(|err| format!("Cannot read server response: {err}"))?;
            if !status.is_success() {
                return Err(status_error(status, &text));
            }
            Ok(VERTEX_EXPRESS_DEFAULT_MODELS
                .iter()
                .map(|s| (*s).to_string())
                .collect())
        };

        if is_vertex_endpoint(&base) {
            return probe_vertex_express();
        }

        let list_url = format!("{base}/models");
        let response = prepare_gemini(client.get(&list_url), api_key, headers)
            .send()
            .map_err(|err| http_err(&list_url, err))?;
        let status = response.status();
        let text = response
            .text()
            .map_err(|err| format!("Cannot read server response: {err}"))?;
        if status.as_u16() == 404 {
            return probe_vertex_express();
        }
        if !status.is_success() {
            return Err(status_error(status, &text));
        }
        return Ok(parse_gemini_model_names(&text));
    }

    let primary_url = models_url(endpoint, kind);
    let response = prepare(client.get(&primary_url), api_key, headers)
        .send()
        .map_err(|err| http_err(&primary_url, err))?;

    let status = response.status();
    let text = response
        .text()
        .map_err(|err| format!("Cannot read server response: {err}"))?;

    // Ollama behind an OpenAI-only proxy may not expose `/api/tags`; fall back to `/v1/models`.
    if kind == AiProviderKind::Ollama && status.as_u16() == 404 {
        let fallback_url = format!("{}/models", normalize_openai_base(endpoint, kind));
        let fallback_resp = prepare(client.get(&fallback_url), api_key, headers)
            .send()
            .map_err(|err| http_err(&fallback_url, err))?;
        let fb_status = fallback_resp.status();
        let fb_text = fallback_resp
            .text()
            .map_err(|err| format!("Cannot read server response: {err}"))?;
        if !fb_status.is_success() {
            return Err(status_error(fb_status, &fb_text));
        }
        return Ok(parse_model_names(&fb_text));
    }

    if !status.is_success() {
        return Err(status_error(status, &text));
    }
    Ok(parse_model_names(&text))
}

fn retryable_status(status: reqwest::StatusCode) -> bool {
    matches!(status.as_u16(), 408 | 429) || status.is_server_error()
}

fn retry_after(response: &reqwest::blocking::Response) -> Option<Duration> {
    let value = response.headers().get(reqwest::header::RETRY_AFTER)?;
    let seconds: u64 = value.to_str().ok()?.trim().parse().ok()?;
    Some(Duration::from_secs(seconds).min(MAX_BACKOFF))
}

fn send_with_retry<F>(
    retries: u32,
    url: &str,
    cancel: Option<&AtomicBool>,
    build: F,
) -> Result<reqwest::blocking::Response, String>
where
    F: Fn() -> reqwest::blocking::RequestBuilder,
{
    let mut attempt = 0u32;
    let base_backoff = Duration::from_millis(500);
    loop {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err("Cancelled".to_string());
        }
        let response = build().send().map_err(|err| http_err(url, err))?;
        let status = response.status();
        if !retryable_status(status) || attempt >= retries {
            return Ok(response);
        }
        let factor = 1u32.checked_shl(attempt.min(16)).unwrap_or(u32::MAX);
        let wait = retry_after(&response)
            .unwrap_or_else(|| base_backoff.saturating_mul(factor).min(MAX_BACKOFF));
        drop(response);
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err("Cancelled".to_string());
        }
        thread::sleep(wait);
        attempt += 1;
    }
}

fn usage_of(value: &Value) -> Option<u32> {
    let number = |pointer: &str| value.pointer(pointer).and_then(Value::as_u64);
    let total = number("/usage/total_tokens")
        .or_else(|| {
            let prompt = number("/usage/prompt_tokens")?;
            Some(prompt + number("/usage/completion_tokens").unwrap_or(0))
        })
        .or_else(|| {
            let prompt = number("/prompt_eval_count")?;
            Some(prompt + number("/eval_count").unwrap_or(0))
        })
        .or_else(|| number("/usageMetadata/totalTokenCount"))
        .or_else(|| {
            let prompt = number("/usageMetadata/promptTokenCount")?;
            Some(prompt + number("/usageMetadata/candidatesTokenCount").unwrap_or(0))
        })?;
    u32::try_from(total).ok().filter(|tokens| *tokens > 0)
}

fn think_not_supported(status: reqwest::StatusCode, body: &str) -> bool {
    if !status.is_client_error() || matches!(status.as_u16(), 401 | 402 | 403 | 408 | 429) {
        return false;
    }
    let lower = body.to_ascii_lowercase();
    lower.contains("think")
        && (lower.contains("unknown")
            || lower.contains("invalid")
            || lower.contains("not support")
            || lower.contains("unsupported")
            || lower.contains("does not support")
            || lower.contains("extra")
            || lower.contains("unexpected"))
}

/// Per-request options for [`complete_with_options`].
#[derive(Debug, Clone, Copy)]
pub struct CompleteOptions<'a> {
    pub model_override: Option<&'a str>,
    pub temperature: f32,
    /// When `Some(false)`, asks Ollama to disable thinking for faster responses
    /// (falling back gracefully if the server rejects the `think` field).
    /// When `None`, uses `config.think`.
    pub think_override: Option<bool>,
    /// Requests multimodal `IMAGE` output alongside `TEXT` when supported by the provider.
    pub response_modalities_image: bool,
    pub cancel: Option<&'a AtomicBool>,
}

impl Default for CompleteOptions<'_> {
    fn default() -> Self {
        Self {
            model_override: None,
            temperature: 0.2,
            think_override: None,
            response_modalities_image: false,
            cancel: None,
        }
    }
}

/// Image attachment passed to multimodal completion calls.
#[derive(Debug, Clone, Copy)]
pub struct ImageInput<'a> {
    pub bytes: &'a [u8],
    pub mime_type: &'a str,
}

impl<'a> ImageInput<'a> {
    pub fn from_bytes(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            mime_type: detect_image_mime(bytes),
        }
    }
}

/// Detects common raster image MIME types from magic bytes (falls back to `image/png`).
pub fn detect_image_mime(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        "image/gif"
    } else {
        "image/png"
    }
}

/// Standard RFC 4648 base64 encoder (pure Rust, no external dependency).
pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Standard RFC 4648 base64 decoder (pure Rust, ignores ASCII whitespace).
pub fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }

    let bytes: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.chunks(4) {
        if chunk.len() < 2 {
            return Err("Invalid base64 length".to_string());
        }
        let b0 = val(chunk[0]).ok_or_else(|| "Invalid base64 character".to_string())?;
        let b1 = val(chunk[1]).ok_or_else(|| "Invalid base64 character".to_string())?;
        out.push((b0 << 2) | (b1 >> 4));
        if let Some(&c2) = chunk.get(2)
            && c2 != b'='
        {
            let b2 = val(c2).ok_or_else(|| "Invalid base64 character".to_string())?;
            out.push((b1 << 4) | (b2 >> 2));
            if let Some(&c3) = chunk.get(3)
                && c3 != b'='
            {
                let b3 = val(c3).ok_or_else(|| "Invalid base64 character".to_string())?;
                out.push((b2 << 6) | b3);
            }
        }
    }
    Ok(out)
}

fn parse_data_url(s: &str) -> Option<(String, Vec<u8>)> {
    let rest = s.trim().strip_prefix("data:")?;
    let (meta, after) = rest.split_once(";base64,")?;
    let mime = meta
        .split(';')
        .next()
        .unwrap_or("application/octet-stream")
        .trim()
        .to_string();
    let end = after
        .find([')', '"', '\'', ' ', '\n', '\r', '\t', '>', ']'])
        .unwrap_or(after.len());
    let b64 = &after[..end];
    let bytes = decode_base64(b64).ok().filter(|bytes| !bytes.is_empty())?;
    let resolved_mime = if mime.is_empty() || mime == "application/octet-stream" {
        detect_image_mime_opt(&bytes)
            .unwrap_or("application/octet-stream")
            .to_string()
    } else {
        mime
    };
    Some((resolved_mime, bytes))
}

fn detect_image_mime_opt(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else {
        None
    }
}

/// Extracts markdown `![alt](data:<mime>;base64,...)` and bare `data:<mime>;base64,...`
/// payloads out of `text`, returning the cleaned text and decoded files.
fn extract_data_urls_from_text(text: &str) -> (String, Vec<AiReturnedFile>) {
    if !text.contains(";base64,") {
        return (text.to_string(), Vec::new());
    }
    let mut cleaned = String::with_capacity(text.len());
    let mut files = Vec::new();
    let mut rest = text;
    while let Some(idx) = rest.find("data:") {
        let prefix = &rest[..idx];
        let candidate = &rest[idx..];
        let Some(marker) = candidate.find(";base64,") else {
            cleaned.push_str(&rest[..idx + 5]);
            rest = &rest[idx + 5..];
            continue;
        };
        let header = &candidate[5..marker];
        if header.contains(' ') || header.contains('\n') || !header.contains('/') {
            cleaned.push_str(&rest[..idx + 5]);
            rest = &rest[idx + 5..];
            continue;
        }
        let after = &candidate[marker + ";base64,".len()..];
        let end = after
            .find([')', '"', '\'', ' ', '\n', '\r', '\t', '>', ']'])
            .unwrap_or(after.len());
        let b64 = &after[..end];
        if b64.len() >= 16
            && let Ok(bytes) = decode_base64(b64)
            && !bytes.is_empty()
        {
            let mime = header
                .split(';')
                .next()
                .unwrap_or("application/octet-stream")
                .trim()
                .to_string();
            // Check if this data URL sits inside a markdown image `![alt](data:...)`
            let mut alt_name: Option<String> = None;
            if let Some(open_paren) = prefix.rfind("](")
                && prefix[open_paren + 2..].trim().is_empty()
                && let Some(bang_bracket) = prefix[..open_paren].rfind("![")
            {
                let alt = prefix[bang_bracket + 2..open_paren].trim();
                if !alt.is_empty() {
                    alt_name = Some(alt.to_string());
                }
                cleaned.push_str(&prefix[..bang_bracket]);
                let mut advance = idx + marker + ";base64,".len() + end;
                if rest.as_bytes().get(advance) == Some(&b')') {
                    advance += 1;
                }
                rest = &rest[advance..];
            } else {
                cleaned.push_str(prefix);
                rest = &rest[idx + marker + ";base64,".len() + end..];
            }
            files.push(AiReturnedFile {
                name: alt_name,
                mime_type: mime,
                bytes,
            });
            continue;
        }
        cleaned.push_str(&rest[..idx + 5]);
        rest = &rest[idx + 5..];
    }
    cleaned.push_str(rest);
    (cleaned.trim().to_string(), files)
}

fn image_modality_not_supported(status: reqwest::StatusCode, body: &str) -> bool {
    if !status.is_client_error() || matches!(status.as_u16(), 401 | 402 | 403 | 408 | 429) {
        return false;
    }
    let lower = body.to_ascii_lowercase();
    let mentions_modality = lower.contains("responsemodalities")
        || lower.contains("response_modalities")
        || lower.contains("modalities")
        || lower.contains("image output");
    let mentions_unsupported = lower.contains("not support")
        || lower.contains("unsupported")
        || lower.contains("does not support")
        || lower.contains("unknown")
        || lower.contains("invalid")
        || lower.contains("not enabled")
        || lower.contains("not allowed");
    mentions_modality && mentions_unsupported
}

fn url_host(url: &str) -> Option<&str> {
    let (_, rest) = url.split_once("://")?;
    let host_port = rest.split('/').next()?;
    Some(host_port.split(':').next().unwrap_or(host_port))
}

fn is_allowed_gemini_file_uri(uri: &str, endpoint: &str) -> bool {
    let lower = uri.trim().to_ascii_lowercase();
    if !lower.starts_with("https://") && !lower.starts_with("http://") {
        return false;
    }
    let Some(host) = url_host(&lower) else {
        return false;
    };
    if host == "generativelanguage.googleapis.com"
        || host == "aiplatform.googleapis.com"
        || host.ends_with(".aiplatform.googleapis.com")
    {
        return true;
    }
    url_host(&endpoint.to_ascii_lowercase()).is_some_and(|ep| ep == host)
}

fn download_capped_bytes(
    client: &reqwest::blocking::Client,
    url: &str,
    api_key: Option<&str>,
    headers: &[(String, String)],
    gemini_auth: bool,
) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let req = if gemini_auth {
        prepare_gemini(client.get(url), api_key.unwrap_or(""), headers)
    } else {
        prepare(client.get(url), api_key.unwrap_or(""), headers)
    };
    let resp = req
        .send()
        .map_err(|err| format!("Cannot download returned file: {err}"))?;
    if !resp.status().is_success() {
        return Err(format!("File download failed with status {}", resp.status()));
    }
    let mut bytes = Vec::new();
    resp.take(MAX_DOWNLOAD_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| format!("Cannot read downloaded file bytes: {err}"))?;
    if bytes.len() as u64 > MAX_DOWNLOAD_FILE_BYTES {
        return Err(format!(
            "Downloaded file exceeds {} MB limit",
            MAX_DOWNLOAD_FILE_BYTES / (1024 * 1024)
        ));
    }
    Ok(bytes)
}

fn extract_openai_message_content_and_files(msg: &Value) -> (String, Vec<AiReturnedFile>) {
    let mut text_parts = Vec::new();
    let mut files = Vec::new();

    let push_image_url = |url: &str, name: Option<String>, out: &mut Vec<AiReturnedFile>| {
        if let Some((mime, bytes)) = parse_data_url(url) {
            out.push(AiReturnedFile {
                name,
                mime_type: mime,
                bytes,
            });
        }
    };

    match msg.get("content") {
        Some(Value::String(s)) => {
            if !s.is_empty() {
                text_parts.push(s.clone());
            }
        }
        Some(Value::Array(arr)) => {
            for part in arr {
                let kind = part.get("type").and_then(Value::as_str).unwrap_or("");
                match kind {
                    "text" => {
                        if let Some(t) = part.get("text").and_then(Value::as_str)
                            && !t.is_empty()
                        {
                            text_parts.push(t.to_string());
                        }
                    }
                    "image_url" | "image" | "output_image" => {
                        let name = part
                            .get("name")
                            .or_else(|| part.get("filename"))
                            .and_then(Value::as_str)
                            .map(str::to_string);
                        if let Some(url) = part
                            .pointer("/image_url/url")
                            .or_else(|| part.get("url"))
                            .and_then(Value::as_str)
                        {
                            push_image_url(url, name.clone(), &mut files);
                        } else if let Some(b64) = part
                            .get("b64_json")
                            .or_else(|| part.get("data"))
                            .and_then(Value::as_str)
                            && let Ok(bytes) = decode_base64(b64)
                            && !bytes.is_empty()
                        {
                            let mime = part
                                .get("mime_type")
                                .or_else(|| part.get("mimeType"))
                                .and_then(Value::as_str)
                                .map(str::to_string)
                                .unwrap_or_else(|| detect_image_mime(&bytes).to_string());
                            files.push(AiReturnedFile {
                                name,
                                mime_type: mime,
                                bytes,
                            });
                        }
                    }
                    "file" | "inline_data" | "inlineData" => {
                        let name = part
                            .pointer("/file/filename")
                            .or_else(|| part.get("filename"))
                            .or_else(|| part.get("name"))
                            .and_then(Value::as_str)
                            .map(str::to_string);
                        let raw_data = part
                            .pointer("/file/file_data")
                            .or_else(|| part.get("data"))
                            .and_then(Value::as_str);
                        if let Some(data_str) = raw_data {
                            if let Some((mime, bytes)) = parse_data_url(data_str) {
                                files.push(AiReturnedFile {
                                    name,
                                    mime_type: mime,
                                    bytes,
                                });
                            } else if let Ok(bytes) = decode_base64(data_str)
                                && !bytes.is_empty()
                            {
                                let mime = part
                                    .get("mimeType")
                                    .or_else(|| part.get("mime_type"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("application/octet-stream")
                                    .to_string();
                                files.push(AiReturnedFile {
                                    name,
                                    mime_type: mime,
                                    bytes,
                                });
                            }
                        }
                    }
                    _ => {
                        if let Some(t) = part.get("text").and_then(Value::as_str)
                            && !t.is_empty()
                        {
                            text_parts.push(t.to_string());
                        }
                    }
                }
            }
        }
        _ => {}
    }

    if let Some(images) = msg.get("images").and_then(Value::as_array) {
        for item in images {
            let name = item
                .get("name")
                .or_else(|| item.get("filename"))
                .and_then(Value::as_str)
                .map(str::to_string);
            if let Some(url) = item
                .pointer("/image_url/url")
                .or_else(|| item.get("url"))
                .and_then(Value::as_str)
            {
                push_image_url(url, name, &mut files);
            } else if let Some(b64) = item.get("b64_json").and_then(Value::as_str)
                && let Ok(bytes) = decode_base64(b64)
                && !bytes.is_empty()
            {
                let mime = item
                    .get("mime_type")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| detect_image_mime(&bytes).to_string());
                files.push(AiReturnedFile {
                    name,
                    mime_type: mime,
                    bytes,
                });
            }
        }
    }

    let joined = text_parts.join("\n");
    let (cleaned, inline_files) = extract_data_urls_from_text(&joined);
    files.extend(inline_files);
    (cleaned, files)
}

/// Generates one or more images using `config` and optional input reference `images`.
///
/// Supports:
/// - Gemini/Vertex AI Imagen `:predict` models (`imagen-*`).
/// - Gemini/Vertex AI native multimodal `:generateContent` with `responseModalities: ["IMAGE", "TEXT"]`
///   and reference `inlineData` images for image-to-image / editing.
/// - OpenAI-compatible `/images/generations` (when `images` is empty and not OpenRouter).
/// - OpenRouter / chat-completions multimodal fallback (`modalities: ["image", "text"]`).
pub fn generate_image_with_inputs(
    config: &AiConfig,
    prompt: &str,
    images: &[ImageInput<'_>],
    opts: CompleteOptions<'_>,
) -> Result<AiReply, String> {
    if opts.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err("Cancelled".to_string());
    }
    let model = opts
        .model_override
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| config.model.trim());
    if model.is_empty() {
        return Err("No AI model selected in Settings → AI Providers".to_string());
    }
    let endpoint = config.endpoint();
    let (api_key, _) = config.resolved_api_key();
    let headers = config.extra_headers();
    let timeout = Duration::from_secs(u64::from(config.resolved_timeout()));
    let retries = config.resolved_retries();

    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(timeout)
        .build()
        .map_err(|err| format!("Cannot start HTTP client: {err}"))?;

    if config.provider == AiProviderKind::Gemini {
        if is_imagen_predict_model(model) {
            let url = gemini_predict_url(&endpoint, &api_key, model);
            let body = json!({
                "instances": [{ "prompt": prompt }],
                "parameters": { "sampleCount": 1 }
            });
            let body_str = body.to_string();
            let response = send_with_retry(retries, &url, opts.cancel, || {
                prepare_gemini(client.post(&url), &api_key, &headers)
                    .header(reqwest::header::CONTENT_TYPE, "application/json")
                    .body(body_str.clone())
            })?;
            let status = response.status();
            let text = response
                .text()
                .map_err(|err| format!("Cannot read server response: {err}"))?;
            if !status.is_success() {
                return Err(status_error(status, &text));
            }
            let parsed: Value =
                serde_json::from_str(&text).map_err(|err| format!("Bad image response: {err}"))?;
            let mut files = Vec::new();
            if let Some(preds) = parsed.get("predictions").and_then(Value::as_array) {
                for pred in preds {
                    if let Some(b64) = pred
                        .get("bytesBase64Encoded")
                        .or_else(|| pred.get("bytes_base64_encoded"))
                        .and_then(Value::as_str)
                        && let Ok(bytes) = decode_base64(b64)
                        && !bytes.is_empty()
                    {
                        let mime = pred
                            .get("mimeType")
                            .or_else(|| pred.get("mime_type"))
                            .and_then(Value::as_str)
                            .map(str::to_string)
                            .unwrap_or_else(|| detect_image_mime(&bytes).to_string());
                        files.push(AiReturnedFile {
                            name: None,
                            mime_type: mime,
                            bytes,
                        });
                    }
                }
            }
            if files.is_empty() {
                return Err(format!(
                    "Imagen model `{model}` did not return image bytes."
                ));
            }
            return Ok(AiReply {
                content: String::new(),
                thinking: String::new(),
                usage: usage_of(&parsed),
                files,
            });
        }

        let mut parts = vec![json!({ "text": prompt })];
        for img in images {
            parts.push(json!({
                "inlineData": {
                    "mimeType": img.mime_type,
                    "data": encode_base64(img.bytes),
                }
            }));
        }
        let url = gemini_generate_url(&endpoint, &api_key, model);
        let body = json!({
            "contents": [{ "role": "user", "parts": parts }],
            "generationConfig": { "responseModalities": ["IMAGE", "TEXT"] }
        });
        let body_str = body.to_string();
        let response = send_with_retry(retries, &url, opts.cancel, || {
            prepare_gemini(client.post(&url), &api_key, &headers)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body_str.clone())
        })?;
        let status = response.status();
        let text = response
            .text()
            .map_err(|err| format!("Cannot read server response: {err}"))?;
        if !status.is_success() {
            return Err(status_error(status, &text));
        }
        let parsed: Value =
            serde_json::from_str(&text).map_err(|err| format!("Bad image response: {err}"))?;
        let (content, thinking, _, _, mut files) = parse_gemini_parts_reply(&parsed)?;
        if let Some(parts_arr) = parsed
            .pointer("/candidates/0/content/parts")
            .and_then(Value::as_array)
        {
            resolve_gemini_file_data_parts(
                &client,
                &endpoint,
                &api_key,
                &headers,
                parts_arr,
                &mut files,
            );
        }
        if files.iter().any(|f| f.is_raster_image() || f.is_svg()) {
            return Ok(AiReply {
                content,
                thinking,
                usage: usage_of(&parsed),
                files,
            });
        }
        let detail = if content.trim().is_empty() {
            String::new()
        } else {
            let snippet: String = content.trim().chars().take(200).collect();
            format!(" Model replied: {snippet}")
        };
        return Err(format!(
            "Gemini model `{model}` did not return image bytes.{detail} Configure an image-capable model (e.g. gemini-2.5-flash-image) in Settings → AI Providers → Image Model."
        ));
    }

    if images.is_empty() && config.provider != AiProviderKind::OpenRouter {
        let url = format!(
            "{}/images/generations",
            normalize_openai_base(&endpoint, config.provider)
        );
        let body = json!({
            "model": model,
            "prompt": prompt,
            "response_format": "b64_json",
            "n": 1
        });

        let body_str = body.to_string();
        let response = send_with_retry(retries, &url, opts.cancel, || {
            prepare(client.post(&url), &api_key, &headers)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body_str.clone())
        })?;
        let status = response.status();
        let text = response
            .text()
            .map_err(|err| format!("Cannot read server response: {err}"))?;

        if status.is_success() {
            let parsed: Value =
                serde_json::from_str(&text).map_err(|err| format!("Bad image response: {err}"))?;
            let mut files = Vec::new();
            if let Some(arr) = parsed.get("data").and_then(Value::as_array) {
                for item in arr {
                    if let Some(b64) = item.get("b64_json").and_then(Value::as_str)
                        && let Ok(bytes) = decode_base64(b64)
                        && !bytes.is_empty()
                    {
                        let mime = detect_image_mime(&bytes).to_string();
                        files.push(AiReturnedFile {
                            name: None,
                            mime_type: mime,
                            bytes,
                        });
                    } else if let Some(img_url) = item.get("url").and_then(Value::as_str) {
                        if let Some((mime, bytes)) = parse_data_url(img_url) {
                            files.push(AiReturnedFile {
                                name: None,
                                mime_type: mime,
                                bytes,
                            });
                        } else if let Ok(bytes) =
                            download_capped_bytes(&client, img_url, None, &[], false)
                            && !bytes.is_empty()
                        {
                            let mime = detect_image_mime(&bytes).to_string();
                            files.push(AiReturnedFile {
                                name: None,
                                mime_type: mime,
                                bytes,
                            });
                        }
                    }
                }
            }
            if files.is_empty() {
                return Err(
                    "Image response contained neither data[].b64_json nor data[].url".to_string(),
                );
            }
            return Ok(AiReply {
                content: String::new(),
                thinking: String::new(),
                usage: usage_of(&parsed),
                files,
            });
        }

        if !matches!(status.as_u16(), 404 | 405 | 501) {
            return Err(status_error(status, &text));
        }
    }

    // Fallback: chat completions with `modalities: ["image", "text"]` (OpenRouter / multimodal).
    let chat_url = completions_url(&endpoint, config.provider);
    let user_content = if images.is_empty() {
        json!(prompt)
    } else {
        let mut parts = vec![json!({ "type": "text", "text": prompt })];
        for img in images {
            let data_url = format!("data:{};base64,{}", img.mime_type, encode_base64(img.bytes));
            parts.push(json!({
                "type": "image_url",
                "image_url": { "url": data_url },
            }));
        }
        Value::Array(parts)
    };
    let chat_body = json!({
        "model": model,
        "messages": [{ "role": "user", "content": user_content }],
        "modalities": ["image", "text"],
        "stream": false
    });
    let chat_body_str = chat_body.to_string();
    let chat_resp = send_with_retry(retries, &chat_url, opts.cancel, || {
        prepare(client.post(&chat_url), &api_key, &headers)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(chat_body_str.clone())
    })?;
    let chat_status = chat_resp.status();
    let chat_text = chat_resp
        .text()
        .map_err(|err| format!("Cannot read server response: {err}"))?;
    if !chat_status.is_success() {
        return Err(status_error(chat_status, &chat_text));
    }
    let parsed: Value =
        serde_json::from_str(&chat_text).map_err(|err| format!("Bad response: {err}"))?;
    let Some(msg) = parsed.pointer("/choices/0/message") else {
        return Err("Response has no choices[0].message".to_string());
    };
    let (content, files) = extract_openai_message_content_and_files(msg);
    if !files.iter().any(|f| f.is_raster_image() || f.is_svg()) {
        let detail = if content.trim().is_empty() {
            String::new()
        } else {
            let snippet: String = content.trim().chars().take(200).collect();
            format!(" Model replied: {snippet}")
        };
        return Err(format!(
            "Model `{model}` did not return image bytes.{detail} Configure an image-capable model in Settings → AI Providers → Image Model."
        ));
    }
    Ok(AiReply {
        content,
        thinking: String::new(),
        usage: usage_of(&parsed),
        files,
    })
}

/// Generates a single image via [`generate_image_with_inputs`].
pub fn generate_image(
    config: &AiConfig,
    prompt: &str,
    opts: CompleteOptions<'_>,
) -> Result<Vec<u8>, String> {
    let reply = generate_image_with_inputs(config, prompt, &[], opts)?;
    reply
        .files
        .into_iter()
        .find(|f| f.is_raster_image() || f.is_svg())
        .map(|f| f.bytes)
        .ok_or_else(|| {
            "Model did not return image bytes (configure an image-capable model/provider)"
                .to_string()
        })
}

/// Sends a single non-streaming chat completion using `config`.
#[allow(dead_code)]
pub fn complete(
    config: &AiConfig,
    system: Option<&str>,
    user_prompt: &str,
) -> Result<AiReply, String> {
    complete_with_options(config, system, user_prompt, CompleteOptions::default())
}

/// Sends a single non-streaming chat completion using `config` and `opts`.
pub fn complete_with_options(
    config: &AiConfig,
    system: Option<&str>,
    user_prompt: &str,
    opts: CompleteOptions<'_>,
) -> Result<AiReply, String> {
    complete_internal(config, system, user_prompt, &[], opts)
}

/// Sends a single non-streaming multimodal (text + images) chat completion.
pub fn complete_vision_with_options(
    config: &AiConfig,
    system: Option<&str>,
    user_prompt: &str,
    images: &[ImageInput<'_>],
    opts: CompleteOptions<'_>,
) -> Result<AiReply, String> {
    complete_internal(config, system, user_prompt, images, opts)
}

fn complete_internal(
    config: &AiConfig,
    system: Option<&str>,
    user_prompt: &str,
    images: &[ImageInput<'_>],
    opts: CompleteOptions<'_>,
) -> Result<AiReply, String> {
    if opts.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err("Cancelled".to_string());
    }
    let model = opts
        .model_override
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| config.model.trim());
    if model.is_empty() {
        return Err("No AI model selected in Settings → AI Providers".to_string());
    }
    let endpoint = config.endpoint();
    let (api_key, _) = config.resolved_api_key();
    let headers = config.extra_headers();
    let timeout = Duration::from_secs(u64::from(config.resolved_timeout()));
    let retries = config.resolved_retries();

    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(timeout)
        .build()
        .map_err(|err| format!("Cannot start HTTP client: {err}"))?;

    let mut messages = Vec::new();
    if let Some(sys) = system.map(str::trim).filter(|s| !s.is_empty()) {
        messages.push(json!({ "role": "system", "content": sys }));
    }

    if config.provider == AiProviderKind::Gemini {
        let mut parts = vec![json!({ "text": user_prompt })];
        for img in images {
            parts.push(json!({
                "inlineData": {
                    "mimeType": img.mime_type,
                    "data": encode_base64(img.bytes),
                }
            }));
        }
        let mut gen_config = json!({ "temperature": opts.temperature });
        if let Some(max_tokens) = config.resolved_max_tokens() {
            gen_config["maxOutputTokens"] = json!(max_tokens);
        }
        let mut try_image_modality =
            (opts.response_modalities_image || is_image_capable_model(model))
                && !is_imagen_predict_model(model);
        let url = gemini_generate_url(&endpoint, &api_key, model);
        loop {
            let mut body = json!({
                "contents": [{ "role": "user", "parts": parts }],
                "generationConfig": gen_config.clone(),
            });
            if try_image_modality {
                body["generationConfig"]["responseModalities"] = json!(["TEXT", "IMAGE"]);
            }
            if let Some(sys) = system.map(str::trim).filter(|s| !s.is_empty()) {
                body["systemInstruction"] = json!({ "parts": [{ "text": sys }] });
            }
            let payload = serde_json::to_string(&body)
                .map_err(|err| format!("Encode request failed: {err}"))?;
            let resp = send_with_retry(retries, &url, opts.cancel, || {
                prepare_gemini(client.post(&url), &api_key, &headers)
                    .header(reqwest::header::CONTENT_TYPE, "application/json")
                    .body(payload.clone())
            })?;
            let status = resp.status();
            let text = resp
                .text()
                .map_err(|err| format!("Cannot read server response: {err}"))?;
            if try_image_modality && image_modality_not_supported(status, &text) {
                try_image_modality = false;
                continue;
            }
            if !status.is_success() {
                return Err(status_error(status, &text));
            }
            let parsed: Value =
                serde_json::from_str(&text).map_err(|err| format!("Bad response: {err}"))?;
            let (content, thinking, _, raw_parts, mut files) = parse_gemini_parts_reply(&parsed)?;
            resolve_gemini_file_data_parts(
                &client,
                &endpoint,
                &api_key,
                &headers,
                &raw_parts,
                &mut files,
            );
            return Ok(AiReply {
                content,
                thinking,
                usage: usage_of(&parsed),
                files,
            });
        }
    }

    if config.provider == AiProviderKind::Ollama {
        if images.is_empty() {
            messages.push(json!({ "role": "user", "content": user_prompt }));
        } else {
            let encoded: Vec<String> = images.iter().map(|img| encode_base64(img.bytes)).collect();
            messages.push(json!({
                "role": "user",
                "content": user_prompt,
                "images": encoded,
            }));
        }
        let url = ollama_chat_url(&endpoint);
        let mut try_think: Option<bool> = match opts.think_override {
            Some(v) => Some(v),
            None => config.think.then_some(true),
        };
        loop {
            let mut options = json!({
                "temperature": opts.temperature,
                "num_ctx": config.resolved_context_size(),
            });
            if let Some(max_tokens) = config.resolved_max_tokens() {
                options["num_predict"] = json!(max_tokens);
            }
            let mut body = json!({
                "model": model,
                "messages": messages,
                "stream": false,
                "options": options,
            });
            if let Some(think) = try_think {
                body["think"] = json!(think);
            }

            let payload = serde_json::to_string(&body)
                .map_err(|err| format!("Encode request failed: {err}"))?;
            let resp = send_with_retry(retries, &url, opts.cancel, || {
                prepare(client.post(&url), &api_key, &headers)
                    .header(reqwest::header::CONTENT_TYPE, "application/json")
                    .body(payload.clone())
            })?;
            let status = resp.status();
            let text = resp
                .text()
                .map_err(|err| format!("Cannot read server response: {err}"))?;

            if try_think.is_some() && think_not_supported(status, &text) {
                try_think = None;
                continue;
            }
            if !status.is_success() {
                return Err(status_error(status, &text));
            }
            let parsed: Value =
                serde_json::from_str(&text).map_err(|err| format!("Bad response: {err}"))?;
            let raw_content = parsed
                .pointer("/message/content")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let raw_thinking = parsed
                .pointer("/message/thinking")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let (extracted_content, files) = extract_data_urls_from_text(raw_content);
            let (visible, tag_thinking) = split_think_tags(&extracted_content);
            let thinking = if raw_thinking.is_empty() {
                tag_thinking
            } else if tag_thinking.is_empty() {
                raw_thinking
            } else {
                format!("{raw_thinking}\n{tag_thinking}")
            };
            return Ok(AiReply {
                content: visible,
                thinking,
                usage: usage_of(&parsed),
                files,
            });
        }
    }

    if images.is_empty() {
        messages.push(json!({ "role": "user", "content": user_prompt }));
    } else {
        let mut parts = vec![json!({ "type": "text", "text": user_prompt })];
        for img in images {
            let data_url = format!("data:{};base64,{}", img.mime_type, encode_base64(img.bytes));
            parts.push(json!({
                "type": "image_url",
                "image_url": { "url": data_url },
            }));
        }
        messages.push(json!({ "role": "user", "content": parts }));
    }

    let url = completions_url(&endpoint, config.provider);
    let mut try_image_modality = config.provider == AiProviderKind::OpenRouter
        && (opts.response_modalities_image || is_image_capable_model(model));
    loop {
        let mut body = json!({
            "model": model,
            "messages": messages,
            "temperature": opts.temperature,
            "stream": false,
        });
        if try_image_modality {
            body["modalities"] = json!(["image", "text"]);
        }
        if let Some(max_tokens) = config.resolved_max_tokens() {
            body["max_tokens"] = json!(max_tokens);
        }

        let payload =
            serde_json::to_string(&body).map_err(|err| format!("Encode request failed: {err}"))?;
        let resp = send_with_retry(retries, &url, opts.cancel, || {
            prepare(client.post(&url), &api_key, &headers)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(payload.clone())
        })?;
        let status = resp.status();
        let text = resp
            .text()
            .map_err(|err| format!("Cannot read server response: {err}"))?;
        if try_image_modality && image_modality_not_supported(status, &text) {
            try_image_modality = false;
            continue;
        }
        if !status.is_success() {
            return Err(status_error(status, &text));
        }

        let parsed: Value =
            serde_json::from_str(&text).map_err(|err| format!("Bad response: {err}"))?;
        let msg = parsed
            .pointer("/choices/0/message")
            .ok_or_else(|| "Response has no choices[0].message".to_string())?;
        let (raw_content, files) = extract_openai_message_content_and_files(msg);
        let raw_thinking = msg
            .get("reasoning_content")
            .or_else(|| msg.get("reasoning"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let (visible, tag_thinking) = split_think_tags(&raw_content);
        let thinking = if raw_thinking.is_empty() {
            tag_thinking
        } else if tag_thinking.is_empty() {
            raw_thinking
        } else {
            format!("{raw_thinking}\n{tag_thinking}")
        };

        return Ok(AiReply {
            content: visible,
            thinking,
            usage: usage_of(&parsed),
            files,
        });
    }
}

fn tools_not_supported(status: reqwest::StatusCode, body: &str) -> bool {
    if !matches!(status.as_u16(), 400 | 404 | 422 | 501) {
        return false;
    }
    let lower = body.to_ascii_lowercase();
    let mentions_tools = lower.contains("tool") || lower.contains("function");
    let mentions_unsupported = lower.contains("not support")
        || lower.contains("unsupported")
        || lower.contains("does not support")
        || lower.contains("not enabled")
        || lower.contains("disabled")
        || lower.contains("cannot use")
        || lower.contains("not allowed")
        || lower.contains("unknown")
        || lower.contains("invalid")
        || lower.contains("not implemented")
        || lower.contains("extra")
        || lower.contains("unexpected");
    mentions_tools && mentions_unsupported
}

fn parse_tool_calls_from_message(msg: &Value) -> Vec<AiToolCall> {
    let Some(arr) = msg.get("tool_calls").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut calls = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let Some(func) = item.get("function") else {
            continue;
        };
        let Some(name) = func.get("name").and_then(Value::as_str) else {
            continue;
        };
        let id = item
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("call_{idx}"));
        let arguments = match func.get("arguments") {
            Some(Value::String(s)) => s.clone(),
            Some(other) => other.to_string(),
            None => "{}".to_string(),
        };
        calls.push(AiToolCall {
            id,
            name: name.to_string(),
            arguments,
        });
    }
    calls
}

fn resolve_gemini_file_data_parts(
    client: &reqwest::blocking::Client,
    endpoint: &str,
    api_key: &str,
    headers: &[(String, String)],
    parts: &[Value],
    out_files: &mut Vec<AiReturnedFile>,
) {
    for part in parts {
        let Some(fd) = part.get("fileData").or_else(|| part.get("file_data")) else {
            continue;
        };
        let Some(uri) = fd
            .get("fileUri")
            .or_else(|| fd.get("file_uri"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let mime_hint = fd
            .get("mimeType")
            .or_else(|| fd.get("mime_type"))
            .and_then(Value::as_str)
            .unwrap_or("application/octet-stream");
        if let Some((mime, bytes)) = parse_data_url(uri) {
            out_files.push(AiReturnedFile {
                name: None,
                mime_type: if mime.is_empty() {
                    mime_hint.to_string()
                } else {
                    mime
                },
                bytes,
            });
        } else if is_allowed_gemini_file_uri(uri, endpoint)
            && let Ok(bytes) = download_capped_bytes(client, uri, Some(api_key), headers, true)
            && !bytes.is_empty()
        {
            out_files.push(AiReturnedFile {
                name: None,
                mime_type: mime_hint.to_string(),
                bytes,
            });
        }
    }
}

type ParsedGeminiParts = (String, String, Vec<AiToolCall>, Vec<Value>, Vec<AiReturnedFile>);

fn parse_gemini_parts_reply(parsed: &Value) -> Result<ParsedGeminiParts, String> {
    let Some(parts) = parsed
        .pointer("/candidates/0/content/parts")
        .and_then(Value::as_array)
    else {
        if let Some(reason) = parsed
            .pointer("/promptFeedback/blockReason")
            .and_then(Value::as_str)
        {
            return Err(format!("Gemini blocked prompt: {reason}"));
        }
        return Err("Response has no candidates[0].content.parts".to_string());
    };

    let mut raw_content = String::new();
    let mut raw_thinking = String::new();
    let mut code_exec_output = String::new();
    let mut calls = Vec::new();
    let mut files = Vec::new();
    for (idx, part) in parts.iter().enumerate() {
        if let Some(text) = part.get("text").and_then(Value::as_str) {
            if part.get("thought").and_then(Value::as_bool) == Some(true) {
                raw_thinking.push_str(text);
            } else {
                raw_content.push_str(text);
            }
        }
        if let Some(inline) = part.get("inlineData").or_else(|| part.get("inline_data"))
            && let Some(b64) = inline.get("data").and_then(Value::as_str)
            && let Ok(bytes) = decode_base64(b64)
            && !bytes.is_empty()
        {
            let mime = inline
                .get("mimeType")
                .or_else(|| inline.get("mime_type"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| {
                    detect_image_mime_opt(&bytes)
                        .unwrap_or("application/octet-stream")
                        .to_string()
                });
            let name = inline
                .get("displayName")
                .or_else(|| inline.get("display_name"))
                .or_else(|| inline.get("name"))
                .and_then(Value::as_str)
                .map(str::to_string);
            files.push(AiReturnedFile {
                name,
                mime_type: mime,
                bytes,
            });
        }
        if let Some(out) = part
            .pointer("/codeExecutionResult/output")
            .or_else(|| part.pointer("/code_execution_result/output"))
            .and_then(Value::as_str)
            && !out.trim().is_empty()
        {
            if !code_exec_output.is_empty() {
                code_exec_output.push('\n');
            }
            code_exec_output.push_str(out);
        }
        if let Some(fc) = part.get("functionCall")
            && let Some(name) = fc.get("name").and_then(Value::as_str)
        {
            let arguments = fc
                .get("args")
                .map(Value::to_string)
                .unwrap_or_else(|| "{}".to_string());
            calls.push(AiToolCall {
                id: format!("gemini_call_{idx}"),
                name: name.to_string(),
                arguments,
            });
        }
    }

    if raw_content.trim().is_empty() && !code_exec_output.is_empty() {
        raw_content = code_exec_output;
    }

    let (extracted_content, inline_files) = extract_data_urls_from_text(&raw_content);
    files.extend(inline_files);
    let (visible, tag_thinking) = split_think_tags(&extracted_content);
    let thinking = if raw_thinking.is_empty() {
        tag_thinking
    } else if tag_thinking.is_empty() {
        raw_thinking
    } else {
        format!("{raw_thinking}\n{tag_thinking}")
    };
    Ok((visible, thinking, calls, parts.clone(), files))
}

fn sanitize_gemini_schema(val: &Value) -> Value {
    match val {
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                if matches!(
                    k.as_str(),
                    "additionalProperties" | "$schema" | "default" | "title" | "$defs" | "definitions"
                ) {
                    continue;
                }
                out.insert(k.clone(), sanitize_gemini_schema(v));
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(sanitize_gemini_schema).collect()),
        other => other.clone(),
    }
}

fn openai_tools_to_gemini(tools: &Value) -> Vec<Value> {
    let Some(arr) = tools.as_array() else {
        return Vec::new();
    };
    let mut decls = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(func) = item.get("function") else {
            continue;
        };
        let Some(name) = func.get("name").and_then(Value::as_str) else {
            continue;
        };
        let mut decl = Map::new();
        decl.insert("name".to_string(), json!(name));
        if let Some(desc) = func.get("description").and_then(Value::as_str) {
            decl.insert("description".to_string(), json!(desc));
        }
        if let Some(params) = func.get("parameters") {
            decl.insert("parameters".to_string(), sanitize_gemini_schema(params));
        }
        decls.push(Value::Object(decl));
    }
    if decls.is_empty() {
        Vec::new()
    } else {
        vec![json!({ "functionDeclarations": decls })]
    }
}

fn openai_messages_to_gemini(messages: &[Value]) -> (Option<Value>, Vec<Value>) {
    let mut system_parts: Vec<Value> = Vec::new();
    let mut contents: Vec<Value> = Vec::new();
    let mut call_id_to_name: HashMap<String, String> = HashMap::new();

    for msg in messages {
        let role = msg.get("role").and_then(Value::as_str).unwrap_or("user");
        match role {
            "system" => {
                if let Some(text) = msg.get("content").and_then(Value::as_str)
                    && !text.trim().is_empty()
                {
                    system_parts.push(json!({ "text": text }));
                }
            }
            "user" => {
                let mut parts = Vec::new();
                match msg.get("content") {
                    Some(Value::String(s)) => {
                        parts.push(json!({ "text": s }));
                    }
                    Some(Value::Array(arr)) => {
                        for item in arr {
                            match item.get("type").and_then(Value::as_str) {
                                Some("text") => {
                                    if let Some(t) = item.get("text").and_then(Value::as_str) {
                                        parts.push(json!({ "text": t }));
                                    }
                                }
                                Some("image_url") => {
                                    if let Some(url) =
                                        item.pointer("/image_url/url").and_then(Value::as_str)
                                        && let Some(rest) = url.strip_prefix("data:")
                                        && let Some((mime, b64)) = rest.split_once(";base64,")
                                    {
                                        parts.push(json!({
                                            "inlineData": {
                                                "mimeType": mime,
                                                "data": b64,
                                            }
                                        }));
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
                if !parts.is_empty() {
                    contents.push(json!({ "role": "user", "parts": parts }));
                }
            }
            "assistant" => {
                if let Some(arr) = msg.get("tool_calls").and_then(Value::as_array) {
                    for tc in arr {
                        if let Some(id) = tc.get("id").and_then(Value::as_str)
                            && let Some(name) =
                                tc.pointer("/function/name").and_then(Value::as_str)
                        {
                            call_id_to_name.insert(id.to_string(), name.to_string());
                        }
                    }
                }
                if let Some(raw_parts) = msg.get("_gemini_parts").and_then(Value::as_array)
                    && !raw_parts.is_empty()
                {
                    contents.push(json!({ "role": "model", "parts": raw_parts }));
                    continue;
                }
                let mut parts = Vec::new();
                if let Some(text) = msg.get("content").and_then(Value::as_str)
                    && !text.is_empty()
                {
                    parts.push(json!({ "text": text }));
                }
                if let Some(arr) = msg.get("tool_calls").and_then(Value::as_array) {
                    for tc in arr {
                        let Some(name) = tc.pointer("/function/name").and_then(Value::as_str)
                        else {
                            continue;
                        };
                        let args = match tc.pointer("/function/arguments") {
                            Some(Value::String(s)) => {
                                serde_json::from_str::<Value>(s).unwrap_or_else(|_| json!({}))
                            }
                            Some(other) => other.clone(),
                            None => json!({}),
                        };
                        parts.push(json!({
                            "functionCall": { "name": name, "args": args }
                        }));
                    }
                }
                if !parts.is_empty() {
                    contents.push(json!({ "role": "model", "parts": parts }));
                }
            }
            "tool" => {
                let call_id = msg.get("tool_call_id").and_then(Value::as_str).unwrap_or("");
                let name = call_id_to_name
                    .get(call_id)
                    .map(String::as_str)
                    .or_else(|| msg.get("name").and_then(Value::as_str))
                    .unwrap_or("tool");
                let content_str = msg
                    .get("content")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let response_obj = match serde_json::from_str::<Value>(content_str) {
                    Ok(Value::Object(map)) => Value::Object(map),
                    Ok(other) => json!({ "result": other }),
                    Err(_) => json!({ "result": content_str }),
                };
                let part = json!({
                    "functionResponse": {
                        "name": name,
                        "response": response_obj,
                    }
                });
                let merge_into_prev = contents
                    .last()
                    .and_then(|c| c.get("role").and_then(Value::as_str))
                    == Some("user")
                    && contents
                        .last()
                        .and_then(|c| c.get("parts").and_then(Value::as_array))
                        .is_some_and(|p| p.iter().all(|it| it.get("functionResponse").is_some()));
                if merge_into_prev
                    && let Some(prev_parts) = contents
                        .last_mut()
                        .and_then(|c| c.get_mut("parts").and_then(Value::as_array_mut))
                {
                    prev_parts.push(part);
                } else {
                    contents.push(json!({ "role": "user", "parts": [part] }));
                }
            }
            _ => {}
        }
    }

    let system_instruction =
        (!system_parts.is_empty()).then(|| json!({ "parts": system_parts }));
    (system_instruction, contents)
}

/// Sends a single non-streaming chat completion with OpenAI-compatible `tools`
/// definitions. Supports OpenAI `/chat/completions`, native Ollama `/api/chat`,
/// and native Google Gemini / Vertex AI `:generateContent`.
/// Returns [`AiToolChatReply::ToolsUnsupported`] when the endpoint/model rejects tools.
pub fn complete_chat_with_tools(
    config: &AiConfig,
    messages: &[Value],
    tools: &Value,
    opts: CompleteOptions<'_>,
) -> Result<AiToolChatReply, String> {
    if opts.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err("Cancelled".to_string());
    }
    let model = opts
        .model_override
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| config.model.trim());
    if model.is_empty() {
        return Err("No AI model selected in Settings → AI Providers".to_string());
    }
    let endpoint = config.endpoint();
    let (api_key, _) = config.resolved_api_key();
    let headers = config.extra_headers();
    let timeout = Duration::from_secs(u64::from(config.resolved_timeout()));
    let retries = config.resolved_retries();

    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(timeout)
        .build()
        .map_err(|err| format!("Cannot start HTTP client: {err}"))?;

    if config.provider == AiProviderKind::Gemini {
        let (system_instruction, contents) = openai_messages_to_gemini(messages);
        let gemini_tools = openai_tools_to_gemini(tools);
        let mut gen_config = json!({ "temperature": opts.temperature });
        if let Some(max_tokens) = config.resolved_max_tokens() {
            gen_config["maxOutputTokens"] = json!(max_tokens);
        }
        let mut try_image_modality =
            (opts.response_modalities_image || is_image_capable_model(model))
                && !is_imagen_predict_model(model);
        let url = gemini_generate_url(&endpoint, &api_key, model);
        loop {
            let mut body = json!({
                "contents": contents,
                "generationConfig": gen_config.clone(),
            });
            if try_image_modality {
                body["generationConfig"]["responseModalities"] = json!(["TEXT", "IMAGE"]);
            }
            if let Some(ref sys) = system_instruction {
                body["systemInstruction"] = sys.clone();
            }
            if !gemini_tools.is_empty() {
                body["tools"] = Value::Array(gemini_tools.clone());
            }
            let payload = serde_json::to_string(&body)
                .map_err(|err| format!("Encode request failed: {err}"))?;
            let resp = send_with_retry(retries, &url, opts.cancel, || {
                prepare_gemini(client.post(&url), &api_key, &headers)
                    .header(reqwest::header::CONTENT_TYPE, "application/json")
                    .body(payload.clone())
            })?;
            let status = resp.status();
            let text = resp
                .text()
                .map_err(|err| format!("Cannot read server response: {err}"))?;
            if try_image_modality && image_modality_not_supported(status, &text) {
                try_image_modality = false;
                continue;
            }
            if tools_not_supported(status, &text) {
                return Ok(AiToolChatReply::ToolsUnsupported);
            }
            if !status.is_success() {
                return Err(status_error(status, &text));
            }
            let parsed: Value =
                serde_json::from_str(&text).map_err(|err| format!("Bad response: {err}"))?;
            let (visible, thinking, calls, raw_parts, mut files) =
                parse_gemini_parts_reply(&parsed)?;
            resolve_gemini_file_data_parts(
                &client,
                &endpoint,
                &api_key,
                &headers,
                &raw_parts,
                &mut files,
            );
            if !calls.is_empty() {
                let openai_calls: Vec<Value> = calls
                    .iter()
                    .map(|c| {
                        json!({
                            "id": c.id,
                            "type": "function",
                            "function": { "name": c.name, "arguments": c.arguments },
                        })
                    })
                    .collect();
                let assistant_message = json!({
                    "role": "assistant",
                    "content": visible,
                    "tool_calls": openai_calls,
                    "_gemini_parts": raw_parts,
                });
                return Ok(AiToolChatReply::ToolCalls {
                    assistant_message,
                    calls,
                    thinking,
                    usage: usage_of(&parsed),
                    files,
                });
            }
            return Ok(AiToolChatReply::Text(AiReply {
                content: visible,
                thinking,
                usage: usage_of(&parsed),
                files,
            }));
        }
    }

    if config.provider == AiProviderKind::Ollama {
        let url = ollama_chat_url(&endpoint);
        let mut try_think: Option<bool> = match opts.think_override {
            Some(v) => Some(v),
            None => config.think.then_some(true),
        };
        // Ollama expects `tool_calls[].function.arguments` as JSON objects rather than strings.
        let ollama_messages: Vec<Value> = messages
            .iter()
            .cloned()
            .map(|mut msg| {
                if let Some(arr) = msg.get_mut("tool_calls").and_then(Value::as_array_mut) {
                    for tc in arr.iter_mut() {
                        if let Some(func) = tc.get_mut("function").and_then(Value::as_object_mut)
                            && let Some(Value::String(arg_str)) = func.get("arguments")
                            && let Ok(parsed_args) = serde_json::from_str::<Value>(arg_str)
                        {
                            func.insert("arguments".to_string(), parsed_args);
                        }
                    }
                }
                msg
            })
            .collect();
        loop {
            let mut options = json!({
                "temperature": opts.temperature,
                "num_ctx": config.resolved_context_size(),
            });
            if let Some(max_tokens) = config.resolved_max_tokens() {
                options["num_predict"] = json!(max_tokens);
            }
            let mut body = json!({
                "model": model,
                "messages": ollama_messages,
                "tools": tools,
                "stream": false,
                "options": options,
            });
            if let Some(think) = try_think {
                body["think"] = json!(think);
            }
            let payload = serde_json::to_string(&body)
                .map_err(|err| format!("Encode request failed: {err}"))?;
            let resp = send_with_retry(retries, &url, opts.cancel, || {
                prepare(client.post(&url), &api_key, &headers)
                    .header(reqwest::header::CONTENT_TYPE, "application/json")
                    .body(payload.clone())
            })?;
            let status = resp.status();
            let text = resp
                .text()
                .map_err(|err| format!("Cannot read server response: {err}"))?;
            if try_think.is_some() && think_not_supported(status, &text) {
                try_think = None;
                continue;
            }
            if tools_not_supported(status, &text) {
                return Ok(AiToolChatReply::ToolsUnsupported);
            }
            if !status.is_success() {
                return Err(status_error(status, &text));
            }
            let parsed: Value =
                serde_json::from_str(&text).map_err(|err| format!("Bad response: {err}"))?;
            let msg = parsed
                .get("message")
                .cloned()
                .ok_or_else(|| "Response has no message".to_string())?;
            let raw_content = msg
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let raw_thinking = msg
                .get("thinking")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let (extracted_content, files) = extract_data_urls_from_text(raw_content);
            let (visible, tag_thinking) = split_think_tags(&extracted_content);
            let thinking = if raw_thinking.is_empty() {
                tag_thinking
            } else if tag_thinking.is_empty() {
                raw_thinking
            } else {
                format!("{raw_thinking}\n{tag_thinking}")
            };
            let calls = parse_tool_calls_from_message(&msg);
            if !calls.is_empty() {
                return Ok(AiToolChatReply::ToolCalls {
                    assistant_message: msg,
                    calls,
                    thinking,
                    usage: usage_of(&parsed),
                    files,
                });
            }
            return Ok(AiToolChatReply::Text(AiReply {
                content: visible,
                thinking,
                usage: usage_of(&parsed),
                files,
            }));
        }
    }

    let url = completions_url(&endpoint, config.provider);
    let mut try_image_modality = config.provider == AiProviderKind::OpenRouter
        && (opts.response_modalities_image || is_image_capable_model(model));
    loop {
        let mut body = json!({
            "model": model,
            "messages": messages,
            "tools": tools,
            "tool_choice": "auto",
            "temperature": opts.temperature,
            "stream": false,
        });
        if try_image_modality {
            body["modalities"] = json!(["image", "text"]);
        }
        if let Some(max_tokens) = config.resolved_max_tokens() {
            body["max_tokens"] = json!(max_tokens);
        }

        let payload =
            serde_json::to_string(&body).map_err(|err| format!("Encode request failed: {err}"))?;
        let resp = send_with_retry(retries, &url, opts.cancel, || {
            prepare(client.post(&url), &api_key, &headers)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(payload.clone())
        })?;
        let status = resp.status();
        let text = resp
            .text()
            .map_err(|err| format!("Cannot read server response: {err}"))?;
        if try_image_modality && image_modality_not_supported(status, &text) {
            try_image_modality = false;
            continue;
        }
        if tools_not_supported(status, &text) {
            return Ok(AiToolChatReply::ToolsUnsupported);
        }
        if !status.is_success() {
            return Err(status_error(status, &text));
        }

        let parsed: Value =
            serde_json::from_str(&text).map_err(|err| format!("Bad response: {err}"))?;
        let msg = parsed
            .pointer("/choices/0/message")
            .cloned()
            .ok_or_else(|| "Response has no choices[0].message".to_string())?;
        let (raw_content, files) = extract_openai_message_content_and_files(&msg);
        let raw_thinking = msg
            .get("reasoning_content")
            .or_else(|| msg.get("reasoning"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let (visible, tag_thinking) = split_think_tags(&raw_content);
        let thinking = if raw_thinking.is_empty() {
            tag_thinking
        } else if tag_thinking.is_empty() {
            raw_thinking
        } else {
            format!("{raw_thinking}\n{tag_thinking}")
        };
        let calls = parse_tool_calls_from_message(&msg);
        if !calls.is_empty() {
            return Ok(AiToolChatReply::ToolCalls {
                assistant_message: msg,
                calls,
                thinking,
                usage: usage_of(&parsed),
                files,
            });
        }

        return Ok(AiToolChatReply::Text(AiReply {
            content: visible,
            thinking,
            usage: usage_of(&parsed),
            files,
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn spawn_mock<F>(rounds: usize, handler: F) -> (String, thread::JoinHandle<Vec<String>>)
    where
        F: Fn(usize, &str) -> (&'static str, String) + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            let mut requests = Vec::with_capacity(rounds);
            for round in 0..rounds {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 8192];
                let mut raw = Vec::new();
                loop {
                    let n = stream.read(&mut buf).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                    if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        let header_str = String::from_utf8_lossy(&raw[..pos]);
                        let content_len = header_str
                            .lines()
                            .find_map(|line| {
                                let (k, v) = line.split_once(':')?;
                                k.trim()
                                    .eq_ignore_ascii_case("content-length")
                                    .then(|| v.trim().parse::<usize>().ok())
                                    .flatten()
                            })
                            .unwrap_or(0);
                        let body_have = raw.len() - (pos + 4);
                        if body_have >= content_len {
                            break;
                        }
                    }
                }
                let req = String::from_utf8_lossy(&raw).to_string();
                let (status, body) = handler(round, &req);
                requests.push(req);
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes());
            }
            requests
        });
        (format!("http://{addr}"), handle)
    }

    #[test]
    fn url_helpers_handle_bionic_lmstudio_and_ollama() {
        assert_eq!(
            normalize_openai_base("http://127.0.0.1:1234", AiProviderKind::LmStudio),
            "http://127.0.0.1:1234/v1"
        );
        assert_eq!(
            normalize_openai_base("http://127.0.0.1:1234/v1/", AiProviderKind::LmStudio),
            "http://127.0.0.1:1234/v1"
        );
        assert_eq!(
            models_url("http://127.0.0.1:1234", AiProviderKind::LmStudio),
            "http://127.0.0.1:1234/v1/models"
        );
        assert_eq!(
            models_url("http://127.0.0.1:11434/v1", AiProviderKind::Ollama),
            "http://127.0.0.1:11434/api/tags"
        );
        assert_eq!(
            ollama_chat_url("http://127.0.0.1:11434/v1"),
            "http://127.0.0.1:11434/api/chat"
        );
    }

    #[test]
    fn list_models_bionic_lmstudio_sends_auth_and_headers() {
        let (base, server) = spawn_mock(1, |_, _| {
            (
                "200 OK",
                r#"{"data":[{"id":"qwen3-8b"},{"id":"gemma-3-12b"},{"id":"qwen3-8b"}]}"#
                    .to_string(),
            )
        });
        let headers = vec![("X-Title".into(), "Duckx Canvas".into())];
        let models = list_models_at(
            &format!("{base}/v1"),
            AiProviderKind::LmStudio,
            "secret-token",
            &headers,
        )
        .unwrap();
        assert_eq!(models, vec!["qwen3-8b", "gemma-3-12b"]);
        let seen = server.join().unwrap();
        assert!(seen[0].starts_with("GET /v1/models "), "{}", seen[0]);
        assert!(
            seen[0]
                .to_ascii_lowercase()
                .contains("authorization: bearer secret-token"),
            "{}",
            seen[0]
        );
        assert!(
            seen[0]
                .to_ascii_lowercase()
                .contains("x-title: duckx canvas"),
            "{}",
            seen[0]
        );
    }

    #[test]
    fn list_models_ollama_falls_back_from_tags_404_to_v1_models() {
        let (base, server) = spawn_mock(2, |round, _| match round {
            0 => ("404 Not Found", r#"{"error":"not found"}"#.to_string()),
            _ => ("200 OK", r#"{"data":[{"id":"llama3.2"}]}"#.to_string()),
        });
        let models =
            list_models_at(&format!("{base}/v1"), AiProviderKind::Ollama, "", &[]).unwrap();
        assert_eq!(models, vec!["llama3.2"]);
        let seen = server.join().unwrap();
        assert!(seen[0].starts_with("GET /api/tags "));
        assert!(seen[1].starts_with("GET /v1/models "));
    }

    #[test]
    fn list_models_formats_401_with_settings_hint() {
        let (base, server) = spawn_mock(1, |_, _| {
            (
                "401 Unauthorized",
                r#"{"error":{"message":"Invalid API key"}}"#.to_string(),
            )
        });
        let err =
            list_models_at(&format!("{base}/v1"), AiProviderKind::OpenRouter, "", &[]).unwrap_err();
        server.join().unwrap();
        assert!(err.contains("401"), "{err}");
        assert!(err.contains("Invalid API key"), "{err}");
        assert!(err.contains("Settings"), "{err}");
    }

    #[test]
    fn complete_strips_think_tags_and_retries_503() {
        let (base, server) = spawn_mock(2, |round, _| {
            match round {
            0 => ("503 Service Unavailable", r#"{"error":"busy"}"#.to_string()),
            _ => (
                "200 OK",
                r#"{"choices":[{"message":{"content":"<think>reasoning</think>Hello!"}}],"usage":{"prompt_tokens":10,"completion_tokens":5}}"#
                    .to_string(),
            ),
        }
        });
        let cfg = AiConfig {
            server: base, // bare base without /v1 -> auto-appends /v1 for LmStudio
            model: "qwen3-8b".into(),
            retries: 1,
            ..Default::default()
        };

        let reply = complete(&cfg, Some("Be brief."), "Hi").unwrap();
        let seen = server.join().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(seen[1].starts_with("POST /v1/chat/completions "));
        assert_eq!(reply.content, "Hello!");
        assert_eq!(reply.thinking, "reasoning");
        assert_eq!(reply.usage, Some(15));
    }

    #[test]
    fn complete_with_options_uses_model_override_and_honors_cancel() {
        let (base, server) = spawn_mock(1, |_, _| {
            (
                "200 OK",
                r#"{"choices":[{"message":{"content":"สวัสดี"}}]}"#.to_string(),
            )
        });
        let cfg = AiConfig {
            server: base,
            model: "qwen3-32b".into(),
            ..Default::default()
        };

        let reply = complete_with_options(
            &cfg,
            Some("Translate"),
            "Hello",
            CompleteOptions {
                model_override: Some("qwen3-4b"),
                temperature: 0.1,
                think_override: None,
                cancel: None,
                ..CompleteOptions::default()
            },
        )
        .unwrap();
        let seen = server.join().unwrap();
        assert_eq!(reply.content, "สวัสดี");
        assert!(seen[0].contains(r#""model":"qwen3-4b""#), "{}", seen[0]);
        assert!(!seen[0].contains("qwen3-32b"), "{}", seen[0]);

        let cancel = AtomicBool::new(true);
        let err = complete_with_options(
            &cfg,
            None,
            "Hello",
            CompleteOptions {
                cancel: Some(&cancel),
                ..CompleteOptions::default()
            },
        )
        .unwrap_err();
        assert_eq!(err, "Cancelled");
    }

    #[test]
    fn ollama_think_override_false_falls_back_when_unsupported() {
        let (base, server) = spawn_mock(2, |round, _| match round {
            0 => (
                "400 Bad Request",
                r#"{"error":"unknown field: think"}"#.to_string(),
            ),
            _ => ("200 OK", r#"{"message":{"content":"Bonjour"}}"#.to_string()),
        });
        let mut cfg = AiConfig::default();
        cfg.switch_provider(AiProviderKind::Ollama);
        cfg.server = base;
        cfg.model = "llama3.2".into();

        let reply = complete_with_options(
            &cfg,
            Some("Translate"),
            "Hello",
            CompleteOptions {
                think_override: Some(false),
                temperature: 0.1,
                ..CompleteOptions::default()
            },
        )
        .unwrap();
        let seen = server.join().unwrap();
        assert_eq!(reply.content, "Bonjour");
        assert!(seen[0].contains(r#""think":false"#), "{}", seen[0]);
        assert!(!seen[1].contains("think"), "{}", seen[1]);
    }

    #[test]
    fn base64_and_mime_detection_work_for_common_formats() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");

        assert_eq!(detect_image_mime(b"\x89PNG\r\n\x1a\nrest"), "image/png");
        assert_eq!(detect_image_mime(&[0xFF, 0xD8, 0xFF, 0xE0]), "image/jpeg");
        assert_eq!(detect_image_mime(b"RIFF\x00\x00\x00\x00WEBP"), "image/webp");
        assert_eq!(detect_image_mime(b"GIF89a"), "image/gif");
    }

    #[test]
    fn complete_vision_sends_image_url_for_openai_and_images_for_ollama() {
        let png_stub = b"\x89PNG\r\n\x1a\nhello";
        let expected_b64 = encode_base64(png_stub);

        // OpenAI-compatible (LmStudio)
        let (base, server) = spawn_mock(1, |_, _| {
            (
                "200 OK",
                r#"{"choices":[{"message":{"content":"Invoice #42"}}]}"#.to_string(),
            )
        });
        let cfg = AiConfig {
            server: base,
            model: "qwen2.5-vl-7b".into(),
            ..Default::default()
        };
        let reply = complete_vision_with_options(
            &cfg,
            Some("Extract text"),
            "Read image",
            &[ImageInput::from_bytes(png_stub)],
            CompleteOptions::default(),
        )
        .unwrap();
        let seen = server.join().unwrap();
        assert_eq!(reply.content, "Invoice #42");
        assert!(
            seen[0].contains(&format!("data:image/png;base64,{expected_b64}")),
            "{}",
            seen[0]
        );
        assert!(seen[0].contains(r#""type":"image_url""#), "{}", seen[0]);

        // Ollama
        let (base, server) = spawn_mock(1, |_, _| {
            (
                "200 OK",
                r#"{"message":{"content":"ใบเสร็จ #42"}}"#.to_string(),
            )
        });
        let mut ollama_cfg = AiConfig::default();
        ollama_cfg.switch_provider(AiProviderKind::Ollama);
        ollama_cfg.server = base;
        ollama_cfg.model = "qwen2.5vl:7b".into();
        let reply = complete_vision_with_options(
            &ollama_cfg,
            Some("Extract text"),
            "Read image",
            &[ImageInput::from_bytes(png_stub)],
            CompleteOptions {
                think_override: Some(false),
                ..CompleteOptions::default()
            },
        )
        .unwrap();
        let seen = server.join().unwrap();
        assert_eq!(reply.content, "ใบเสร็จ #42");
        assert!(
            seen[0].contains(&format!(r#""images":["{expected_b64}"]"#)),
            "{}",
            seen[0]
        );
    }

    #[test]
    fn complete_chat_with_tools_parses_tool_calls_text_and_unsupported() {
        let tools = json!([{
            "type": "function",
            "function": {
                "name": "exec_commands",
                "description": "Run canvas commands",
                "parameters": { "type": "object" }
            }
        }]);
        let messages = vec![json!({ "role": "user", "content": "Draw a heart" })];

        // 1. Tool calls reply
        let (base, server) = spawn_mock(1, |_, _| {
            (
                "200 OK",
                r#"{"choices":[{"message":{"role":"assistant","content":"","tool_calls":[{"id":"tc_1","type":"function","function":{"name":"exec_commands","arguments":"{\"summary\":\"Heart\",\"commands\":[]}"}}]}}],"usage":{"total_tokens":42}}"#.to_string(),
            )
        });
        let cfg = AiConfig {
            server: base,
            model: "gpt-4o-mini".into(),
            ..Default::default()
        };
        let reply =
            complete_chat_with_tools(&cfg, &messages, &tools, CompleteOptions::default()).unwrap();
        let seen = server.join().unwrap();
        assert!(seen[0].contains(r#""tool_choice":"auto""#), "{}", seen[0]);
        match reply {
            AiToolChatReply::ToolCalls { calls, usage, .. } => {
                assert_eq!(calls.len(), 1);
                assert_eq!(calls[0].id, "tc_1");
                assert_eq!(calls[0].name, "exec_commands");
                assert!(calls[0].arguments.contains("Heart"));
                assert_eq!(usage, Some(42));
            }
            other => panic!("expected ToolCalls, got {other:?}"),
        }

        // 2. Final text reply
        let (base, server) = spawn_mock(1, |_, _| {
            (
                "200 OK",
                r#"{"choices":[{"message":{"role":"assistant","content":"Done drawing heart."}}]}"#
                    .to_string(),
            )
        });
        let cfg = AiConfig {
            server: base,
            model: "gpt-4o-mini".into(),
            ..Default::default()
        };
        let reply =
            complete_chat_with_tools(&cfg, &messages, &tools, CompleteOptions::default()).unwrap();
        server.join().unwrap();
        match reply {
            AiToolChatReply::Text(r) => assert_eq!(r.content, "Done drawing heart."),
            other => panic!("expected Text, got {other:?}"),
        }

        // 3. 400 tools unsupported
        let (base, server) = spawn_mock(1, |_, _| {
            (
                "400 Bad Request",
                r#"{"error":{"message":"This model does not support tool calling"}}"#.to_string(),
            )
        });
        let cfg = AiConfig {
            server: base,
            model: "legacy-model".into(),
            ..Default::default()
        };
        let reply =
            complete_chat_with_tools(&cfg, &messages, &tools, CompleteOptions::default()).unwrap();
        server.join().unwrap();
        assert!(matches!(reply, AiToolChatReply::ToolsUnsupported));
    }

    #[test]
    fn gemini_url_helpers_and_vertex_auto_routing() {
        assert_eq!(
            normalize_gemini_base("", "AIzaFoo"),
            "https://generativelanguage.googleapis.com/v1beta"
        );
        assert_eq!(
            normalize_gemini_base("", "AQ.VertexFoo"),
            "https://generativelanguage.googleapis.com/v1beta"
        );
        assert_eq!(
            normalize_gemini_base("https://generativelanguage.googleapis.com/v1beta/openai/", ""),
            "https://generativelanguage.googleapis.com/v1beta"
        );
        assert_eq!(
            normalize_gemini_base("https://generativelanguage.googleapis.com", ""),
            "https://generativelanguage.googleapis.com/v1beta"
        );
        assert_eq!(
            normalize_gemini_base("https://aiplatform.googleapis.com/v1", "AQ.x"),
            "https://aiplatform.googleapis.com/v1/publishers/google"
        );
        assert_eq!(
            normalize_gemini_base("https://aiplatform.googleapis.com", "AQ.x"),
            "https://aiplatform.googleapis.com/v1/publishers/google"
        );
        assert_eq!(
            normalize_gemini_base("https://aiplatform.googleapis.com/v1/publishers/google/", "AQ.x"),
            "https://aiplatform.googleapis.com/v1/publishers/google"
        );
        assert_eq!(
            normalize_gemini_base("http://127.0.0.1:9999/", "AQ.x"),
            "http://127.0.0.1:9999"
        );
        assert_eq!(gemini_model_id("models/gemini-2.5-flash"), "gemini-2.5-flash");
        assert_eq!(
            gemini_model_id("publishers/google/models/gemini-2.5-pro"),
            "gemini-2.5-pro"
        );
        assert_eq!(
            gemini_generate_url("", "AQ.x", "models/gemini-2.5-flash"),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:generateContent"
        );
        assert_eq!(
            gemini_generate_url(
                "https://aiplatform.googleapis.com",
                "AQ.x",
                "gemini-2.5-flash"
            ),
            "https://aiplatform.googleapis.com/v1/publishers/google/models/gemini-2.5-flash:generateContent"
        );
        assert_eq!(
            gemini_count_tokens_url("", "AQ.x", "gemini-2.5-flash"),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:countTokens"
        );
        assert_eq!(
            models_url("https://generativelanguage.googleapis.com/v1beta/openai", AiProviderKind::Gemini),
            "https://generativelanguage.googleapis.com/v1beta/models"
        );
    }

    #[test]
    fn list_models_gemini_aistudio_and_vertex_express_probe() {
        // AI Studio `/models` filters to generateContent, strips `models/`, prioritizes modern models,
        // and uses `x-goog-api-key` instead of `Authorization: Bearer`.
        let (base, server) = spawn_mock(1, |_, _| {
            (
                "200 OK",
                r#"{"models":[
                    {"name":"models/text-embedding-004","supportedGenerationMethods":["embedContent"]},
                    {"name":"models/gemini-1.5-pro","supportedGenerationMethods":["generateContent"]},
                    {"name":"models/gemini-2.5-flash","supportedGenerationMethods":["generateContent","countTokens"]}
                ]}"#
                .to_string(),
            )
        });
        let models = list_models_at(&base, AiProviderKind::Gemini, "AIzaSecret", &[]).unwrap();
        let seen = server.join().unwrap();
        assert!(seen[0].starts_with("GET /models "), "{}", seen[0]);
        let lower = seen[0].to_ascii_lowercase();
        assert!(lower.contains("x-goog-api-key: aiza"), "{}", seen[0]);
        assert!(!lower.contains("authorization: bearer"), "{}", seen[0]);
        assert_eq!(models, vec!["gemini-2.5-flash", "gemini-1.5-pro"]);

        // 404 from `/models` falls back to `:countTokens` probe (Vertex AI Express behavior).
        let (base, server) = spawn_mock(2, |round, _| match round {
            0 => ("404 Not Found", r#"{"error":{"message":"not found"}}"#.to_string()),
            _ => ("200 OK", r#"{"totalTokens":1}"#.to_string()),
        });
        let models = list_models_at(&base, AiProviderKind::Gemini, "AQ.SecretKey", &[]).unwrap();
        let seen = server.join().unwrap();
        assert!(seen[0].starts_with("GET /models "), "{}", seen[0]);
        assert!(
            seen[1].starts_with("POST /models/gemini-2.5-flash:countTokens "),
            "{}",
            seen[1]
        );
        assert!(
            seen[1]
                .to_ascii_lowercase()
                .contains("x-goog-api-key: aq.secretkey"),
            "{}",
            seen[1]
        );
        assert_eq!(models[0], "gemini-2.5-flash");
        assert!(models.contains(&"gemini-2.5-flash-image".to_string()));
    }

    #[test]
    fn complete_gemini_vision_and_thinking_and_usage() {
        let png_stub = b"\x89PNG\r\n\x1a\nhello";
        let expected_b64 = encode_base64(png_stub);
        let (base, server) = spawn_mock(1, |_, _| {
            (
                "200 OK",
                r#"{"candidates":[{"content":{"parts":[
                    {"text":"internal thought","thought":true},
                    {"text":"Receipt #7"}
                ]}}],"usageMetadata":{"promptTokenCount":12,"candidatesTokenCount":8,"totalTokenCount":20}}"#
                    .to_string(),
            )
        });
        let mut cfg = AiConfig::default();
        cfg.switch_provider(AiProviderKind::Gemini);
        cfg.server = base;
        cfg.model = "gemini-2.5-flash".into();
        cfg.api_key = "AQ.TestKey".into();

        let reply = complete_vision_with_options(
            &cfg,
            Some("Extract text"),
            "Read image",
            &[ImageInput::from_bytes(png_stub)],
            CompleteOptions::default(),
        )
        .unwrap();
        let seen = server.join().unwrap();
        assert!(
            seen[0].starts_with("POST /models/gemini-2.5-flash:generateContent "),
            "{}",
            seen[0]
        );
        assert!(seen[0].contains(r#""systemInstruction""#), "{}", seen[0]);
        assert!(seen[0].contains(r#""inlineData""#), "{}", seen[0]);
        assert!(seen[0].contains(&expected_b64), "{}", seen[0]);
        assert_eq!(reply.content, "Receipt #7");
        assert_eq!(reply.thinking, "internal thought");
        assert_eq!(reply.usage, Some(20));
    }

    #[test]
    fn generate_image_gemini_inline_data() {
        let fake_png = b"\x89PNG\r\n\x1a\nimg";
        let b64 = encode_base64(fake_png);
        let (base, server) = spawn_mock(1, move |_, _| {
            (
                "200 OK",
                format!(
                    r#"{{"candidates":[{{"content":{{"parts":[{{"inlineData":{{"mimeType":"image/png","data":"{b64}"}}}}]}}}}]}}"#
                ),
            )
        });
        let mut cfg = AiConfig::default();
        cfg.switch_provider(AiProviderKind::Gemini);
        cfg.server = base;
        cfg.model = "gemini-2.5-flash-image".into();
        cfg.api_key = "AQ.ImgKey".into();

        let bytes = generate_image(&cfg, "a cute duck", CompleteOptions::default()).unwrap();
        let seen = server.join().unwrap();
        assert!(
            seen[0].contains(r#""responseModalities":["IMAGE","TEXT"]"#),
            "{}",
            seen[0]
        );
        assert_eq!(bytes, fake_png);
    }

    #[test]
    fn complete_chat_with_tools_gemini_sanitizes_schema_and_preserves_thought_signature() {
        let tools = json!([{
            "type": "function",
            "function": {
                "name": "inspect_canvas",
                "description": "Inspect canvas",
                "parameters": {
                    "type": "object",
                    "additionalProperties": false,
                    "$schema": "http://json-schema.org/draft-07/schema#",
                    "properties": {
                        "mode": { "type": "string", "title": "Mode", "default": "summary" }
                    }
                }
            }
        }]);

        let (base, server) = spawn_mock(2, |round, _| match round {
            0 => (
                "200 OK",
                r#"{"candidates":[{"content":{"parts":[
                    {"functionCall":{"name":"inspect_canvas","args":{"mode":"summary"}},"thoughtSignature":"sig_123"}
                ]}}],"usageMetadata":{"totalTokenCount":33}}"#
                    .to_string(),
            ),
            _ => (
                "200 OK",
                r#"{"candidates":[{"content":{"parts":[{"text":"All done."}]}}]}"#.to_string(),
            ),
        });

        let mut cfg = AiConfig::default();
        cfg.switch_provider(AiProviderKind::Gemini);
        cfg.server = base;
        cfg.model = "gemini-2.5-flash".into();
        cfg.api_key = "AQ.ToolKey".into();

        let mut messages = vec![
            json!({ "role": "system", "content": "Be helpful" }),
            json!({ "role": "user", "content": "Inspect" }),
        ];

        let reply1 =
            complete_chat_with_tools(&cfg, &messages, &tools, CompleteOptions::default()).unwrap();
        let (assistant_msg, call_id) = match reply1 {
            AiToolChatReply::ToolCalls {
                assistant_message,
                calls,
                usage,
                ..
            } => {
                assert_eq!(usage, Some(33));
                assert_eq!(calls.len(), 1);
                assert_eq!(calls[0].name, "inspect_canvas");
                (assistant_message, calls[0].id.clone())
            }
            other => panic!("expected ToolCalls, got {other:?}"),
        };

        messages.push(assistant_msg);
        messages.push(json!({
            "role": "tool",
            "tool_call_id": call_id,
            "content": r#"{"objects":2}"#
        }));
        messages.push(json!({
            "role": "tool",
            "tool_call_id": "extra",
            "name": "inspect_canvas",
            "content": "plain ok"
        }));

        let reply2 =
            complete_chat_with_tools(&cfg, &messages, &tools, CompleteOptions::default()).unwrap();
        match reply2 {
            AiToolChatReply::Text(r) => assert_eq!(r.content, "All done."),
            other => panic!("expected Text, got {other:?}"),
        }

        let seen = server.join().unwrap();
        // Schema sanitization stripped unsupported JSON Schema fields.
        assert!(!seen[0].contains("additionalProperties"), "{}", seen[0]);
        assert!(!seen[0].contains("$schema"), "{}", seen[0]);
        assert!(!seen[0].contains("\"title\""), "{}", seen[0]);
        assert!(seen[0].contains("functionDeclarations"), "{}", seen[0]);
        // Second turn replayed thoughtSignature verbatim and merged both tool replies into one user turn.
        assert!(seen[1].contains("sig_123"), "{}", seen[1]);
        assert_eq!(seen[1].matches(r#""functionResponse""#).count(), 2, "{}", seen[1]);
    }

    #[test]
    fn gemini_inline_data_returned_in_reply_and_modality_fallback() {
        let fake_png = b"\x89PNG\r\n\x1a\nimg";
        let b64 = encode_base64(fake_png);
        let (base, server) = spawn_mock(2, move |round, _| match round {
            0 => (
                "400 Bad Request",
                r#"{"error":{"message":"responseModalities IMAGE is not supported by this model"}}"#
                    .to_string(),
            ),
            _ => (
                "200 OK",
                format!(
                    r#"{{"candidates":[{{"content":{{"parts":[{{"inlineData":{{"mimeType":"image/png","data":"{b64}"}}}}]}}}}]}}"#
                ),
            ),
        });
        let mut cfg = AiConfig::default();
        cfg.switch_provider(AiProviderKind::Gemini);
        cfg.server = base;
        cfg.model = "gemini-2.5-flash-image".into();
        cfg.api_key = "AQ.Key".into();

        let reply = complete_with_options(
            &cfg,
            None,
            "draw a duck",
            CompleteOptions {
                response_modalities_image: true,
                ..CompleteOptions::default()
            },
        )
        .unwrap();
        let seen = server.join().unwrap();
        assert!(seen[0].contains(r#""responseModalities":["TEXT","IMAGE"]"#));
        assert!(!seen[1].contains("responseModalities"));
        assert!(reply.content.is_empty());
        assert_eq!(reply.files.len(), 1);
        assert_eq!(reply.files[0].bytes, fake_png);
        assert!(reply.files[0].is_raster_image());
    }

    #[test]
    fn gemini_function_calling_not_enabled_maps_to_tools_unsupported() {
        let tools = json!([{
            "type": "function",
            "function": { "name": "exec_commands", "parameters": { "type": "object" } }
        }]);
        let (base, server) = spawn_mock(1, |_, _| {
            (
                "400 Bad Request",
                r#"{"error":{"message":"Function calling is not enabled for models/gemini-2.5-flash-image"}}"#
                    .to_string(),
            )
        });
        let mut cfg = AiConfig::default();
        cfg.switch_provider(AiProviderKind::Gemini);
        cfg.server = base;
        cfg.model = "gemini-2.5-flash-image".into();
        cfg.api_key = "AQ.Key".into();

        let reply = complete_chat_with_tools(
            &cfg,
            &[json!({ "role": "user", "content": "draw" })],
            &tools,
            CompleteOptions::default(),
        )
        .unwrap();
        server.join().unwrap();
        assert!(matches!(reply, AiToolChatReply::ToolsUnsupported));
    }

    #[test]
    fn generate_image_with_inputs_supports_gemini_refs_imagen_and_openrouter() {
        let fake_png = b"\x89PNG\r\n\x1a\nout";
        let b64 = encode_base64(fake_png);

        // Gemini reference image editing
        let b64_1 = b64.clone();
        let (base, server) = spawn_mock(1, move |_, _| {
            (
                "200 OK",
                format!(
                    r#"{{"candidates":[{{"content":{{"parts":[{{"text":"Edited!"}},{{"inlineData":{{"mimeType":"image/png","data":"{b64_1}"}}}}]}}}}]}}"#
                ),
            )
        });
        let mut cfg = AiConfig::default();
        cfg.switch_provider(AiProviderKind::Gemini);
        cfg.server = base;
        cfg.model = "gemini-2.5-flash-image".into();
        cfg.api_key = "AQ.Key".into();
        let ref_img = b"\x89PNG\r\n\x1a\nref";
        let reply = generate_image_with_inputs(
            &cfg,
            "make it blue",
            &[ImageInput::from_bytes(ref_img)],
            CompleteOptions::default(),
        )
        .unwrap();
        let seen = server.join().unwrap();
        assert!(seen[0].contains(&encode_base64(ref_img)));
        assert_eq!(reply.content, "Edited!");
        assert_eq!(reply.files.len(), 1);
        assert_eq!(reply.files[0].bytes, fake_png);

        // Imagen :predict endpoint
        let b64_2 = b64.clone();
        let (base, server) = spawn_mock(1, move |_, _| {
            (
                "200 OK",
                format!(
                    r#"{{"predictions":[{{"bytesBase64Encoded":"{b64_2}","mimeType":"image/png"}}]}}"#
                ),
            )
        });
        cfg.server = base;
        cfg.model = "imagen-3.0-generate-002".into();
        let reply = generate_image_with_inputs(&cfg, "cat", &[], CompleteOptions::default()).unwrap();
        let seen = server.join().unwrap();
        assert!(seen[0].starts_with("POST /models/imagen-3.0-generate-002:predict "));
        assert_eq!(reply.files[0].bytes, fake_png);

        // Data URL extraction strips base64 from text
        let md = format!("Here you go:\n![duck](data:image/png;base64,{b64})");
        let (cleaned, files) = extract_data_urls_from_text(&md);
        assert!(!cleaned.contains(";base64,"), "{cleaned}");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].name.as_deref(), Some("duck"));
        assert_eq!(files[0].bytes, fake_png);
    }
}
