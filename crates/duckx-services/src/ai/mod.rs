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
    AiReply, CompleteOptions, complete, complete_with_options, completions_url, list_models,
    list_models_at, models_url, normalize_openai_base, ollama_chat_url, parse_model_names,
    split_think_tags,
};
#[allow(unused_imports)]
pub use config::{AiConfig, AiProviderKind, AiTranslatePrefs, KeySource};
