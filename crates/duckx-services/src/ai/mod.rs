//! AI provider configuration and blocking HTTP client.
//!
//! Modeled after `Manuree/duckx-code` (`src/settings.rs` and
//! `src/agent/provider.rs`), with **Bionic LMStudio** as the default local-first
//! provider (`http://127.0.0.1:1234/v1`).

pub mod client;
pub mod config;
pub mod translate;

#[allow(unused_imports)]
pub use client::{
    AiReply, CompleteOptions, ImageInput, complete, complete_vision_with_options,
    complete_with_options, completions_url, detect_image_mime, encode_base64, list_models,
    list_models_at, models_url, normalize_openai_base, ollama_chat_url, parse_model_names,
    split_think_tags,
};
#[allow(unused_imports)]
pub use config::{
    AiConfig, AiOcrPrefs, AiProviderKind, AiTranslatePrefs, DEFAULT_NATIVE_OCR_ENGINE, KeySource,
    ModelTarget, NATIVE_ENGINE_OCRS, NATIVE_ENGINE_OPENTHAI, NATIVE_ENGINE_PPOCRV6, OcrOutputMode,
    TOOL_OCR, TOOL_REMOVE_BG, TOOL_TRANSLATE, TOOL_UPSCALE,
};
