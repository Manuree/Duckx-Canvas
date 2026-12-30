//! AI provider configuration and blocking HTTP client.
//!
//! Modeled after `Manuree/duckx-code` (`src/settings.rs` and
//! `src/agent/provider.rs`), with **Bionic LMStudio** as the default local-first
//! provider (`http://127.0.0.1:1234/v1`).

pub mod client;
pub mod config;
pub mod prompt_agent;
pub mod translate;

#[allow(unused_imports)]
pub use client::{
    AiReply, AiReturnedFile, AiToolCall, AiToolChatReply, CompleteOptions, ImageInput,
    VERTEX_EXPRESS_DEFAULT_MODELS, complete, complete_chat_with_tools,
    complete_vision_with_options, complete_with_options, completions_url, decode_base64,
    detect_image_mime, encode_base64, gemini_count_tokens_url, gemini_generate_url,
    gemini_model_id, gemini_predict_url, generate_image, generate_image_with_inputs,
    is_vertex_endpoint, list_models, list_models_at, models_url, normalize_gemini_base,
    normalize_openai_base, ollama_chat_url, parse_model_names, split_think_tags,
};
#[allow(unused_imports)]
pub use config::{
    AiConfig, AiOcrPrefs, AiProviderKind, AiTranslatePrefs, DEFAULT_NATIVE_OCR_ENGINE,
    GEMINI_DEFAULT_SERVER, GEMINI_IMAGE_MODEL_PREFERENCES, KeySource, ModelTarget,
    NATIVE_ENGINE_OCRS, NATIVE_ENGINE_OPENTHAI, NATIVE_ENGINE_PPOCRV6, OcrOutputMode, TOOL_OCR,
    TOOL_REMOVE_BG, TOOL_TRANSLATE, TOOL_UPSCALE, VERTEX_EXPRESS_DEFAULT_SERVER,
    is_image_capable_model, is_imagen_predict_model, is_vertex_express_key,
};
#[allow(unused_imports)]
pub use prompt_agent::{
    AiAttachment, AiNodeOutputMode, AiNodeRunResult, PromptAgentOutput, PromptAgentScope,
    build_canvas_agent_system_prompt, build_command_repair_prompt,
    build_multimodal_fallback_system_prompt, build_tool_agent_system_prompt,
    build_web_ai_error_feedback, build_web_ai_system_prompt, canvas_agent_tool_definitions,
    normalize_ai_command, normalize_ai_command_batch, parse_direct_agent_json_detailed,
    parse_prompt_agent_response, resolve_attachments, run_ai_node_request,
    try_parse_direct_agent_json,
};
