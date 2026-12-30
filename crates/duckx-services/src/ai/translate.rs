//! AI-powered text translation helpers.
//!
//! Uses [`crate::ai::client::complete_with_options`] so translation can run
//! with an optional faster/lighter model override, low temperature, and
//! cancellation support.

use std::sync::atomic::AtomicBool;

use super::client::{CompleteOptions, complete_with_options};
use super::config::{AiConfig, DEFAULT_TRANSLATE_SOURCE, DEFAULT_TRANSLATE_TARGET};

pub const AUTO_LANG_CODE: &str = DEFAULT_TRANSLATE_SOURCE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TranslateLanguage {
    pub code: &'static str,
    pub name: &'static str,
    pub native: &'static str,
}

pub const AUTO_LANGUAGE: TranslateLanguage = TranslateLanguage {
    code: AUTO_LANG_CODE,
    name: "Auto-detect",
    native: "Detect source language",
};

pub const TRANSLATE_LANGUAGES: [TranslateLanguage; 20] = [
    TranslateLanguage {
        code: "en",
        name: "English",
        native: "English",
    },
    TranslateLanguage {
        code: "th",
        name: "Thai",
        native: "ภาษาไทย",
    },
    TranslateLanguage {
        code: "ja",
        name: "Japanese",
        native: "日本語",
    },
    TranslateLanguage {
        code: "ko",
        name: "Korean",
        native: "한국어",
    },
    TranslateLanguage {
        code: "zh-CN",
        name: "Chinese (Simplified)",
        native: "简体中文",
    },
    TranslateLanguage {
        code: "zh-TW",
        name: "Chinese (Traditional)",
        native: "繁體中文",
    },
    TranslateLanguage {
        code: "vi",
        name: "Vietnamese",
        native: "Tiếng Việt",
    },
    TranslateLanguage {
        code: "id",
        name: "Indonesian",
        native: "Bahasa Indonesia",
    },
    TranslateLanguage {
        code: "ms",
        name: "Malay",
        native: "Bahasa Melayu",
    },
    TranslateLanguage {
        code: "fr",
        name: "French",
        native: "Français",
    },
    TranslateLanguage {
        code: "de",
        name: "German",
        native: "Deutsch",
    },
    TranslateLanguage {
        code: "es",
        name: "Spanish",
        native: "Español",
    },
    TranslateLanguage {
        code: "pt",
        name: "Portuguese",
        native: "Português",
    },
    TranslateLanguage {
        code: "it",
        name: "Italian",
        native: "Italiano",
    },
    TranslateLanguage {
        code: "ru",
        name: "Russian",
        native: "Русский",
    },
    TranslateLanguage {
        code: "ar",
        name: "Arabic",
        native: "العربية",
    },
    TranslateLanguage {
        code: "hi",
        name: "Hindi",
        native: "हिन्दी",
    },
    TranslateLanguage {
        code: "nl",
        name: "Dutch",
        native: "Nederlands",
    },
    TranslateLanguage {
        code: "pl",
        name: "Polish",
        native: "Polski",
    },
    TranslateLanguage {
        code: "tr",
        name: "Turkish",
        native: "Türkçe",
    },
];

pub fn is_auto_lang(code: &str) -> bool {
    code.trim().eq_ignore_ascii_case(AUTO_LANG_CODE)
}

pub fn find_language(code: &str) -> Option<&'static TranslateLanguage> {
    let code = code.trim();
    if code.eq_ignore_ascii_case(AUTO_LANG_CODE) {
        return Some(&AUTO_LANGUAGE);
    }
    TRANSLATE_LANGUAGES
        .iter()
        .find(|lang| lang.code.eq_ignore_ascii_case(code))
}

pub fn source_language_label(code: &str) -> &'static str {
    if is_auto_lang(code) {
        return AUTO_LANGUAGE.name;
    }
    find_language(code)
        .map(|lang| lang.name)
        .unwrap_or(AUTO_LANGUAGE.name)
}

pub fn target_language_label(code: &str) -> &'static str {
    find_language(code)
        .filter(|lang| !is_auto_lang(lang.code))
        .or_else(|| find_language(DEFAULT_TRANSLATE_TARGET))
        .map(|lang| lang.name)
        .unwrap_or("English")
}

pub fn build_translation_system_prompt(source_code: &str, target_code: &str) -> String {
    let target = find_language(target_code)
        .filter(|lang| !is_auto_lang(lang.code))
        .unwrap_or(&TRANSLATE_LANGUAGES[0]);

    let direction = if is_auto_lang(source_code) {
        format!(
            "Detect the source language of the user's text automatically and translate it naturally and accurately into {} ({}).",
            target.name, target.native
        )
    } else if let Some(source) = find_language(source_code) {
        format!(
            "Translate the user's text naturally and accurately from {} ({}) into {} ({}).",
            source.name, source.native, target.name, target.native
        )
    } else {
        format!(
            "Detect the source language of the user's text automatically and translate it naturally and accurately into {} ({}).",
            target.name, target.native
        )
    };

    format!(
        "{direction}\nPreserve paragraph breaks, line breaks, bullet points, punctuation, numbers, and formatting. Output ONLY the translated text with no explanations, notes, surrounding quotes, or markdown code fences."
    )
}

/// Normalizes a model translation response, stripping a single outer markdown
/// code fence when the original text did not contain code fences.
pub fn clean_translation_output(raw: &str, original: &str) -> Result<String, String> {
    let mut trimmed = raw.trim();
    if !original.contains("```")
        && trimmed.starts_with("```")
        && trimmed.ends_with("```")
        && trimmed.len() >= 6
    {
        let without_open = &trimmed[3..];
        let body = match without_open.find('\n') {
            Some(nl) => &without_open[nl + 1..],
            None => without_open,
        };
        if let Some(inner) = body.strip_suffix("```") {
            trimmed = inner.trim();
        }
    }
    if trimmed.is_empty() {
        return Err("AI returned an empty translation".to_string());
    }
    Ok(trimmed.to_string())
}

/// Translates `text` from `source_code` (`"auto"` supported) into `target_code`.
pub fn translate_text(
    config: &AiConfig,
    source_code: &str,
    target_code: &str,
    text: &str,
    model_override: Option<&str>,
    cancel: Option<&AtomicBool>,
) -> Result<String, String> {
    let system = build_translation_system_prompt(source_code, target_code);
    let reply = complete_with_options(
        config,
        Some(&system),
        text,
        CompleteOptions {
            model_override,
            temperature: 0.1,
            think_override: Some(false),
            cancel,
            ..CompleteOptions::default()
        },
    )?;
    clean_translation_output(&reply.content, text)
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    fn spawn_mock_completion(response_content: &str) -> (String, thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let body = serde_json::json!({
            "choices": [{
                "message": { "content": response_content }
            }]
        })
        .to_string();
        let handle = thread::spawn(move || {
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
                    if raw.len() - (pos + 4) >= content_len {
                        break;
                    }
                }
            }
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
            String::from_utf8_lossy(&raw).to_string()
        });
        (format!("http://{addr}"), handle)
    }

    #[test]
    fn language_lookup_handles_auto_and_case_insensitive_codes() {
        assert!(is_auto_lang("auto"));
        assert!(is_auto_lang(" AUTO "));
        assert_eq!(source_language_label("auto"), "Auto-detect");
        assert_eq!(find_language("th").unwrap().name, "Thai");
        assert_eq!(find_language("zh-cn").unwrap().code, "zh-CN");
        assert_eq!(target_language_label("ja"), "Japanese");
        assert_eq!(target_language_label("unknown"), "English");
    }

    #[test]
    fn prompt_distinguishes_auto_and_explicit_source_language() {
        let auto_prompt = build_translation_system_prompt("auto", "th");
        assert!(auto_prompt.contains("Detect the source language"));
        assert!(auto_prompt.contains("Thai (ภาษาไทย)"));

        let explicit_prompt = build_translation_system_prompt("en", "ja");
        assert!(explicit_prompt.contains("from English (English) into Japanese (日本語)"));
        assert!(!explicit_prompt.contains("Detect the source language"));
    }

    #[test]
    fn clean_output_unwraps_fences_only_when_original_has_none() {
        assert_eq!(
            clean_translation_output("```\nสวัสดี\n```", "Hello").unwrap(),
            "สวัสดี"
        );
        assert_eq!(
            clean_translation_output("```text\nBonjour\n```", "Hello").unwrap(),
            "Bonjour"
        );
        assert_eq!(
            clean_translation_output("```\ncode\n```", "```\ncode\n```").unwrap(),
            "```\ncode\n```"
        );
        assert!(clean_translation_output("   \n  ", "Hello").is_err());
    }

    #[test]
    fn translate_text_uses_override_model_and_cleans_reply() {
        let (base, server) = spawn_mock_completion("```\nสวัสดีชาวโลก\n```");
        let cfg = AiConfig {
            server: base,
            model: "heavy-main-model".into(),
            ..Default::default()
        };

        let translated = translate_text(
            &cfg,
            "auto",
            "th",
            "Hello world",
            Some("fast-light-model"),
            None,
        )
        .unwrap();
        let req = server.join().unwrap();
        assert_eq!(translated, "สวัสดีชาวโลก");
        assert!(req.contains("fast-light-model"), "{req}");
        assert!(!req.contains("heavy-main-model"), "{req}");
        assert!(req.contains("Thai"), "{req}");
    }
}
