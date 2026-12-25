//! Blocking HTTP client for AI providers (`Bionic LMStudio`, `Ollama`,
//! `OpenAI-compatible`, `OpenRouter`).
//!
//! Modeled after `Manuree/duckx-code` (`src/agent/provider.rs`) using
//! `reqwest::blocking::Client` so calls run on background threads without
//! touching the GPUI UI thread.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

use super::config::{AiConfig, AiProviderKind};

const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// Result of a single non-streaming completion request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiReply {
    pub content: String,
    pub thinking: String,
    pub usage: Option<u32>,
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

/// `/api/tags` for Ollama, `/models` for every OpenAI-compatible server.
pub fn models_url(endpoint: &str, kind: AiProviderKind) -> String {
    let trimmed = endpoint.trim().trim_end_matches('/');
    if kind == AiProviderKind::Ollama {
        let base = trimmed.strip_suffix("/v1").unwrap_or(trimmed);
        format!("{}/api/tags", base.trim_end_matches('/'))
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
    pub cancel: Option<&'a AtomicBool>,
}

impl Default for CompleteOptions<'_> {
    fn default() -> Self {
        Self {
            model_override: None,
            temperature: 0.2,
            think_override: None,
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
            let (visible, tag_thinking) = split_think_tags(raw_content);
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
    let mut body = json!({
        "model": model,
        "messages": messages,
        "temperature": opts.temperature,
        "stream": false,
    });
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
    if !status.is_success() {
        return Err(status_error(status, &text));
    }

    let parsed: Value =
        serde_json::from_str(&text).map_err(|err| format!("Bad response: {err}"))?;
    let msg = parsed
        .pointer("/choices/0/message")
        .ok_or_else(|| "Response has no choices[0].message".to_string())?;
    let raw_content = msg
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let raw_thinking = msg
        .get("reasoning_content")
        .or_else(|| msg.get("reasoning"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let (visible, tag_thinking) = split_think_tags(raw_content);
    let thinking = if raw_thinking.is_empty() {
        tag_thinking
    } else if tag_thinking.is_empty() {
        raw_thinking
    } else {
        format!("{raw_thinking}\n{tag_thinking}")
    };

    Ok(AiReply {
        content: visible,
        thinking,
        usage: usage_of(&parsed),
    })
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
}
