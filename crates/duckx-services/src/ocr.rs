//! Headless OCR service supporting switchable backends:
//! - Built-in local `openthaiv2` (OpenThai 2.2 OCR Text, Thai + English, Apache-2.0, `rten` ONNX)
//! - Built-in local `ppocrv6` (PP-OCRv6 Tiny, 50 languages, Apache-2.0, `rten` ONNX)
//! - Built-in local `ocrs` / `rten` (legacy English/Latin, cached under `models/ocr/ocrs/`)
//! - Vision LLM via [`crate::ai`] (`Bionic LMStudio`, `Ollama`, `OpenAI-compatible`, `OpenRouter`, `Google Gemini`)
//! - Forward-compatible `ModelTarget::LocalFile` hook for Stage 3 Python Plugin Worker

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

#[cfg(feature = "ai")]
use std::sync::atomic::{AtomicBool, Ordering};

use duckx_core::AppPaths;
use ocrs::{ImageSource, OcrEngine, OcrEngineParams};

#[cfg(feature = "ai")]
use crate::ai::{
    AiConfig, CompleteOptions, ImageInput, ModelTarget, NATIVE_ENGINE_OCRS, NATIVE_ENGINE_OPENTHAI,
    NATIVE_ENGINE_PPOCRV6, OcrOutputMode, complete_vision_with_options,
};
#[cfg(feature = "ai")]
use crate::models::{ModelCategory, ModelRegistry};
use crate::ocr_onnx::{OnnxOcrPack, is_pack_bundled, is_pack_ready, run_onnx_ocr_blocking};

/// Built-in local OCR engines running purely in Rust on `rten`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeOcrEngine {
    /// OpenThai 2.2 OCR Text (`iapp/OpenThai2.2-OCR-Text-20261127`, Apache-2.0) — Thai + English.
    OpenThaiV2,
    /// PP-OCRv6 Tiny (`PaddlePaddle/PP-OCRv6_tiny_*_onnx`, Apache-2.0) — 50 languages.
    PpOcrV6,
    /// Legacy `ocrs` (`robertknight/ocrs`, CC BY-SA 4.0 weights) — English/Latin.
    Ocrs,
}

impl NativeOcrEngine {
    pub const ALL: [Self; 3] = [Self::OpenThaiV2, Self::PpOcrV6, Self::Ocrs];

    pub fn parse(id: &str) -> Option<Self> {
        match id.trim().to_ascii_lowercase().as_str() {
            "" | "openthaiv2" | "openthai" | "thai" => Some(Self::OpenThaiV2),
            "ppocrv6" | "ppocr" | "pp-ocrv6" => Some(Self::PpOcrV6),
            "ocrs" => Some(Self::Ocrs),
            _ => None,
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::OpenThaiV2 => "openthaiv2",
            Self::PpOcrV6 => "ppocrv6",
            Self::Ocrs => "ocrs",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::OpenThaiV2 => "Built-in Local · OpenThai 2.2",
            Self::PpOcrV6 => "Built-in Local · PP-OCRv6 Tiny",
            Self::Ocrs => "Built-in Local · Legacy (ocrs)",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::OpenThaiV2 => "OpenThai 2.2",
            Self::PpOcrV6 => "PP-OCRv6 Tiny",
            Self::Ocrs => "ocrs",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::OpenThaiV2 => "Thai & English",
            Self::PpOcrV6 => "50 languages (EN, CJK, Latin)",
            Self::Ocrs => "English & Latin",
        }
    }

    pub const fn cache_subdir(self) -> &'static str {
        match self {
            Self::OpenThaiV2 => "models/ocr/openthaiv2/",
            Self::PpOcrV6 => "models/ocr/ppocrv6/",
            Self::Ocrs => "models/ocr/ocrs/",
        }
    }

    pub const fn trailing(self) -> &'static str {
        match self {
            Self::OpenThaiV2 => "TH + EN",
            Self::PpOcrV6 => "50 Langs",
            Self::Ocrs => "Legacy",
        }
    }

    pub fn is_bundled(self) -> bool {
        match self {
            Self::OpenThaiV2 => is_pack_bundled(OnnxOcrPack::OpenThaiV2),
            Self::PpOcrV6 => is_pack_bundled(OnnxOcrPack::PpOcrV6),
            Self::Ocrs => false,
        }
    }

    pub fn is_ready(self) -> bool {
        match self {
            Self::OpenThaiV2 => is_pack_ready(OnnxOcrPack::OpenThaiV2),
            Self::PpOcrV6 => is_pack_ready(OnnxOcrPack::PpOcrV6),
            Self::Ocrs => ocr_models_cached(),
        }
    }
}

/// Returns whether the specified built-in native OCR engine has all weights available locally.
pub fn native_ocr_ready(engine: NativeOcrEngine) -> bool {
    engine.is_ready()
}

/// Extracts recognized text from encoded image bytes using the specified built-in native engine.
pub fn run_native_ocr_blocking(engine: NativeOcrEngine, bytes: &[u8]) -> Result<String, String> {
    match engine {
        NativeOcrEngine::OpenThaiV2 => run_onnx_ocr_blocking(OnnxOcrPack::OpenThaiV2, bytes),
        NativeOcrEngine::PpOcrV6 => run_onnx_ocr_blocking(OnnxOcrPack::PpOcrV6, bytes),
        NativeOcrEngine::Ocrs => run_ocr_blocking(bytes),
    }
}

const DETECTION_MODEL_FILE: &str = "text-detection.rten";
const RECOGNITION_MODEL_FILE: &str = "text-recognition.rten";
const DETECTION_MODEL_URL: &str =
    "https://ocrs-models.s3-accelerate.amazonaws.com/text-detection.rten";
const RECOGNITION_MODEL_URL: &str =
    "https://ocrs-models.s3-accelerate.amazonaws.com/text-recognition.rten";

/// Categorized directory for built-in `ocrs` weights (`models/ocr/ocrs/`).
pub fn ocr_models_dir() -> PathBuf {
    AppPaths::resolve().models_dir().join("ocr").join("ocrs")
}

/// Resolves `(detection_path, recognition_path)` honoring legacy `models/*.rten` files
/// if they are already cached, while defaulting new downloads to `models/ocr/ocrs/`.
fn resolve_ocrs_model_paths(models_root: &Path) -> (PathBuf, PathBuf) {
    let legacy_det = models_root.join(DETECTION_MODEL_FILE);
    let legacy_rec = models_root.join(RECOGNITION_MODEL_FILE);
    if legacy_det.exists() && legacy_rec.exists() {
        return (legacy_det, legacy_rec);
    }
    let dir = models_root.join("ocr").join("ocrs");
    (
        dir.join(DETECTION_MODEL_FILE),
        dir.join(RECOGNITION_MODEL_FILE),
    )
}

fn models_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

pub fn ocr_models_cached() -> bool {
    let (det, rec) = resolve_ocrs_model_paths(&AppPaths::resolve().models_dir());
    det.exists() && rec.exists()
}

fn download_cached_file(url: &str, dest: &Path) -> Result<(), String> {
    if dest.exists() {
        return Ok(());
    }
    let dir = dest.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir).map_err(|err| format!("Could not create model cache dir: {err}"))?;

    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|err| format!("http client error: {err}"))?;
    let response = client
        .get(url)
        .send()
        .map_err(|err| format!("Failed to download {url}: {err}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "Failed to download {url}: HTTP {}",
            response.status()
        ));
    }
    let bytes = response
        .bytes()
        .map_err(|err| format!("Failed to read model download: {err}"))?;

    let part_path = dest.with_extension("part");
    fs::write(&part_path, &bytes).map_err(|err| format!("Failed to save model: {err}"))?;
    fs::rename(&part_path, dest).map_err(|err| format!("Failed to save model: {err}"))?;
    Ok(())
}

/// Ensures the `ocrs` detection and recognition models exist locally, downloading them on demand.
pub fn ensure_ocr_models_blocking() -> Result<(PathBuf, PathBuf), String> {
    let _guard = models_lock()
        .lock()
        .map_err(|_| "OCR model download was interrupted".to_string())?;
    let (detection_path, recognition_path) =
        resolve_ocrs_model_paths(&AppPaths::resolve().models_dir());
    download_cached_file(DETECTION_MODEL_URL, &detection_path)?;
    download_cached_file(RECOGNITION_MODEL_URL, &recognition_path)?;
    Ok((detection_path, recognition_path))
}

/// Extracts recognized text from encoded image bytes using built-in local `ocrs`.
pub fn run_ocr_blocking(bytes: &[u8]) -> Result<String, String> {
    let (detection_path, recognition_path) = ensure_ocr_models_blocking()?;

    let detection_model = rten::Model::load_file(&detection_path)
        .map_err(|err| format!("Failed to load text detection model: {err}"))?;
    let recognition_model = rten::Model::load_file(&recognition_path)
        .map_err(|err| format!("Failed to load text recognition model: {err}"))?;

    let engine = OcrEngine::new(OcrEngineParams {
        detection_model: Some(detection_model),
        recognition_model: Some(recognition_model),
        ..Default::default()
    })
    .map_err(|err| format!("Failed to initialize OCR engine: {err}"))?;

    let image = image::load_from_memory(bytes)
        .map_err(|err| format!("Failed to open image: {err}"))?
        .into_rgb8();
    let source = ImageSource::from_bytes(image.as_raw(), image.dimensions())
        .map_err(|err| format!("Failed to read image: {err}"))?;
    let input = engine
        .prepare_input(source)
        .map_err(|err| format!("Failed to process image: {err}"))?;

    engine
        .get_text(&input)
        .map_err(|err| format!("Text recognition failed: {err}"))
}

/// Options for [`run_ocr_with_options`].
#[cfg(feature = "ai")]
#[derive(Clone, Copy, Default)]
pub struct OcrOptions<'a> {
    pub output_mode: OcrOutputMode,
    pub custom_prompt: Option<&'a str>,
    pub cancel: Option<&'a AtomicBool>,
    /// Optional warm [`crate::plugins::SharedPythonWorker`] to reuse for `ModelTarget::LocalFile`
    /// Python OCR add-ons so loaded OCR models stay cached across calls.
    #[cfg(feature = "plugins")]
    pub python_worker: Option<&'a crate::plugins::SharedPythonWorker>,
}

#[cfg(feature = "ai")]
impl std::fmt::Debug for OcrOptions<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut d = f.debug_struct("OcrOptions");
        d.field("output_mode", &self.output_mode)
            .field("custom_prompt", &self.custom_prompt)
            .field("has_cancel", &self.cancel.is_some());
        #[cfg(feature = "plugins")]
        d.field("has_python_worker", &self.python_worker.is_some());
        d.finish()
    }
}

/// Result returned by [`run_ocr_with_options`], including which backend/model ran.
#[cfg(feature = "ai")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrOutcome {
    pub text: String,
    pub engine: String,
    pub provider_id: Option<String>,
    pub model: Option<String>,
}

#[cfg(feature = "ai")]
pub fn build_ocr_prompts(mode: OcrOutputMode, custom_prompt: Option<&str>) -> (String, String) {
    let system = match mode {
        OcrOutputMode::PlainText => {
            "You are an accurate OCR engine. Transcribe all readable text from the image faithfully in its original language(s) and reading order. Preserve line breaks and paragraphs. Output ONLY the extracted text with no commentary, no introductory phrases, and no markdown code fences. If the image contains no readable text, return an empty string."
        }
        OcrOutputMode::Markdown => {
            "You are an accurate OCR engine. Transcribe all readable text from the image faithfully in its original language(s) while preserving headings, lists, and tables as clean Markdown. Output ONLY the extracted Markdown with no commentary or surrounding outer code fences. If the image contains no readable text, return an empty string."
        }
    }
    .to_string();

    let extra = custom_prompt.map(str::trim).unwrap_or("");
    let user = if extra.is_empty() {
        "Extract all text from this image.".to_string()
    } else {
        format!("Extract all text from this image.\nAdditional instructions: {extra}")
    };
    (system, user)
}

#[cfg(feature = "ai")]
pub fn clean_ocr_output(raw: &str, mode: OcrOutputMode) -> String {
    let mut trimmed = raw.trim();
    if trimmed.starts_with("```") && trimmed.ends_with("```") && trimmed.len() >= 6 {
        let without_open = &trimmed[3..];
        let body = match without_open.find('\n') {
            Some(nl) => &without_open[nl + 1..],
            None => without_open,
        };
        if let Some(inner) = body.strip_suffix("```") {
            let candidate = inner.trim();
            // In plain-text mode always unwrap a single outer fence; in markdown mode
            // only unwrap if the inner content itself does not start another fence.
            if mode == OcrOutputMode::PlainText || !candidate.contains("```") {
                trimmed = candidate;
            }
        }
    }
    trimmed.to_string()
}

/// Runs OCR against the selected [`ModelTarget`] (built-in `ocrs`, AI Vision provider,
/// or forward-compatible local weight file).
#[cfg(feature = "ai")]
pub fn run_ocr_with_options(
    bytes: &[u8],
    target: &ModelTarget,
    ai_config: &AiConfig,
    opts: OcrOptions<'_>,
) -> Result<OcrOutcome, String> {
    if opts.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err("Cancelled".to_string());
    }

    match target {
        ModelTarget::Native { engine, .. } => {
            let native_engine = NativeOcrEngine::parse(engine).ok_or_else(|| {
                format!(
                    "Unsupported built-in OCR engine `{engine}` (available: `{NATIVE_ENGINE_OPENTHAI}`, `{NATIVE_ENGINE_PPOCRV6}`, `{NATIVE_ENGINE_OCRS}`)"
                )
            })?;
            let text = run_native_ocr_blocking(native_engine, bytes)?;
            if opts.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err("Cancelled".to_string());
            }
            Ok(OcrOutcome {
                text: text.trim().to_string(),
                engine: native_engine.id().to_string(),
                provider_id: None,
                model: Some(native_engine.id().to_string()),
            })
        }
        ModelTarget::Provider { provider_id, model } => {
            let resolved = ai_config.resolve_provider(provider_id.as_deref())?;
            let effective_model = model
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .unwrap_or_else(|| resolved.model.trim())
                .to_string();
            if effective_model.is_empty() {
                return Err(format!(
                    "No AI vision model selected for {} (configure in Extract Text or Settings → AI Providers)",
                    ai_config.provider_label_for(provider_id.as_deref())
                ));
            }

            let (system, user) = build_ocr_prompts(opts.output_mode, opts.custom_prompt);
            let reply = complete_vision_with_options(
                &resolved,
                Some(&system),
                &user,
                &[ImageInput::from_bytes(bytes)],
                CompleteOptions {
                    model_override: Some(&effective_model),
                    temperature: 0.0,
                    think_override: Some(false),
                    cancel: opts.cancel,
                    ..CompleteOptions::default()
                },
            )?;
            Ok(OcrOutcome {
                text: clean_ocr_output(&reply.content, opts.output_mode),
                engine: "ai".to_string(),
                provider_id: Some(resolved.active_provider_id()),
                model: Some(effective_model),
            })
        }
        ModelTarget::LocalFile { category, path } => {
            let cat = ModelCategory::parse(category).unwrap_or(ModelCategory::Ocr);
            let registry = ModelRegistry::scan_default(&ai_config.extra_model_paths);
            let Some(entry) = registry.find(cat, path) else {
                return Err(format!(
                    "Local model `{category}/{path}` was not found in `{}`",
                    registry.root_dir.display()
                ));
            };
            run_ocr_via_python_plugin(bytes, &opts, ai_config, entry)
        }
        ModelTarget::WorkflowPreset { preset_id } => Err(format!(
            "OCR is assigned to Workflow Preset `{preset_id}`. Place the preset on the canvas (Settings → Models & Add-ons → Tools & Presets, or Shift+A) to run its node graph, or switch OCR back to Local (ocrs) / AI Vision."
        )),
    }
}

#[cfg(feature = "plugins")]
fn run_ocr_via_python_plugin(
    bytes: &[u8],
    opts: &OcrOptions<'_>,
    ai_config: &AiConfig,
    entry: &crate::models::LocalModelEntry,
) -> Result<OcrOutcome, String> {
    use crate::plugins::{PluginConfig, SharedPythonWorker, discover_default_plugins};

    let paths = AppPaths::resolve();
    let plugin_cfg = PluginConfig::load();
    let installed = discover_default_plugins(&plugin_cfg);
    if !installed.iter().any(|p| p.enabled) {
        return Err(format!(
            "Local model `{}` requires an enabled Python OCR Add-on in `{}` (install a `.py` or `.zip` addon with a `duckx.Tool` whose `capability = \"ocr\"`, or switch OCR engine to `Local (ocrs)` / `AI Vision`).",
            entry.id,
            paths.plugins_dir().display()
        ));
    }

    let owned_worker;
    let (worker, is_shared) = match opts.python_worker {
        Some(shared) => (shared, true),
        None => {
            owned_worker = SharedPythonWorker::from_default_paths(ai_config.extra_model_paths.clone());
            (&owned_worker, false)
        }
    };

    let outcome = execute_ocr_on_shared_worker(worker, bytes, opts, entry);
    if !is_shared {
        worker.shutdown();
    }
    outcome
}

#[cfg(feature = "plugins")]
fn execute_ocr_on_shared_worker(
    worker: &crate::plugins::SharedPythonWorker,
    bytes: &[u8],
    opts: &OcrOptions<'_>,
    entry: &crate::models::LocalModelEntry,
) -> Result<OcrOutcome, String> {
    let sync = worker.ensure_synced().map_err(|e| e.to_string())?;
    let ocr_tool = sync
        .tools
        .iter()
        .find(|t| t.capability.eq_ignore_ascii_case("ocr"))
        .ok_or_else(|| {
            format!(
                "No enabled Python Add-on registers a `duckx.Tool` with `capability = \"ocr\"` to run `{}`.",
                entry.id
            )
        })?;

    let ext = match crate::ai::client::detect_image_mime(bytes) {
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => "png",
    };
    let tmp_img = std::env::temp_dir().join(format!(
        "duckx-ocr-input-{}-{}.{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        ext
    ));
    std::fs::write(&tmp_img, bytes)
        .map_err(|e| format!("Failed writing temp image for Python OCR addon: {e}"))?;

    let mode_str = match opts.output_mode {
        OcrOutputMode::PlainText => "plain",
        OcrOutputMode::Markdown => "markdown",
    };
    let tool_inputs = serde_json::json!({ "image_path": tmp_img.display().to_string() });
    let tool_params = serde_json::json!({
        "mode": mode_str,
        "model": entry.relative_path,
        "model_path": entry.absolute_path.display().to_string(),
        "category": entry.category.dir_name(),
        "prompt": opts.custom_prompt.unwrap_or(""),
    });

    let res = if let Some(ext_cancel) = opts.cancel {
        let cancel_arc = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
            ext_cancel.load(std::sync::atomic::Ordering::Relaxed),
        ));
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancel_for_watch = std::sync::Arc::clone(&cancel_arc);
        let done_for_watch = std::sync::Arc::clone(&done);
        std::thread::scope(|s| {
            s.spawn(move || {
                while !done_for_watch.load(std::sync::atomic::Ordering::Relaxed) {
                    if ext_cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        cancel_for_watch.store(true, std::sync::atomic::Ordering::Relaxed);
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            });
            let r = worker.execute_tool(
                &ocr_tool.id,
                tool_inputs,
                tool_params,
                Some(cancel_arc),
                |_| {},
            );
            done.store(true, std::sync::atomic::Ordering::Relaxed);
            r
        })
    } else {
        worker.execute_tool(&ocr_tool.id, tool_inputs, tool_params, None, |_| {})
    };
    let _ = std::fs::remove_file(&tmp_img);

    let outputs = res.map_err(|e| e.to_string())?;
    let raw_text = outputs
        .get("text")
        .and_then(|v| v.as_str())
        .or_else(|| outputs.get("result").and_then(|v| v.as_str()))
        .unwrap_or("");
    Ok(OcrOutcome {
        text: clean_ocr_output(raw_text, opts.output_mode),
        engine: format!("plugin:{}", ocr_tool.id),
        provider_id: None,
        model: Some(entry.id.clone()),
    })
}

#[cfg(not(feature = "plugins"))]
fn run_ocr_via_python_plugin(
    _bytes: &[u8],
    _opts: &OcrOptions<'_>,
    _ai_config: &AiConfig,
    entry: &crate::models::LocalModelEntry,
) -> Result<OcrOutcome, String> {
    Err(format!(
        "Local model `{}` requires `duckx-services` built with the `plugins` feature.",
        entry.id
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_download_skips_existing_file() {
        let dir = std::env::temp_dir().join(format!("duckx-ocr-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let dest = dir.join("text-detection.rten");
        std::fs::write(&dest, b"cached").expect("seed");
        super::download_cached_file("https://invalid.example/missing.rten", &dest)
            .expect("existing file short-circuits");
        assert_eq!(std::fs::read(&dest).expect("read"), b"cached");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_ocrs_model_paths_prefers_legacy_if_present_else_categorized() {
        let base = std::env::temp_dir().join(format!("duckx-ocr-paths-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let (det, rec) = resolve_ocrs_model_paths(&base);
        assert_eq!(
            det,
            base.join("ocr").join("ocrs").join(DETECTION_MODEL_FILE)
        );
        assert_eq!(
            rec,
            base.join("ocr").join("ocrs").join(RECOGNITION_MODEL_FILE)
        );

        fs::write(base.join(DETECTION_MODEL_FILE), b"a").unwrap();
        fs::write(base.join(RECOGNITION_MODEL_FILE), b"b").unwrap();
        let (det_legacy, rec_legacy) = resolve_ocrs_model_paths(&base);
        assert_eq!(det_legacy, base.join(DETECTION_MODEL_FILE));
        assert_eq!(rec_legacy, base.join(RECOGNITION_MODEL_FILE));

        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(feature = "ai")]
    #[test]
    fn run_ocr_with_ai_provider_sends_image_and_unwraps_fences() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::thread;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let body = serde_json::json!({
            "choices": [{
                "message": { "content": "```\nสวัสดี OCR\nLine 2\n```" }
            }]
        })
        .to_string();
        let server = thread::spawn(move || {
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

        let cfg = AiConfig {
            server: format!("http://{addr}"),
            model: "qwen2.5-vl-7b".into(),
            ..Default::default()
        };
        let target = ModelTarget::provider(None, Some("qwen2.5-vl-3b".into()));
        let outcome = run_ocr_with_options(
            b"\x89PNG\r\n\x1a\nstub",
            &target,
            &cfg,
            OcrOptions {
                output_mode: OcrOutputMode::PlainText,
                custom_prompt: None,
                cancel: None,
                ..Default::default()
            },
        )
        .unwrap();

        let req = server.join().unwrap();
        assert_eq!(outcome.text, "สวัสดี OCR\nLine 2");
        assert_eq!(outcome.engine, "ai");
        assert_eq!(outcome.provider_id.as_deref(), Some("builtin:lmstudio"));
        assert_eq!(outcome.model.as_deref(), Some("qwen2.5-vl-3b"));
        assert!(req.contains("qwen2.5-vl-3b"), "{req}");
        assert!(req.contains("data:image/png;base64,"), "{req}");
    }

    #[cfg(all(feature = "ai", feature = "plugins"))]
    #[test]
    fn execute_ocr_on_shared_worker_reuses_warm_worker_pid() {
        use crate::plugins::{SharedPythonWorker, detect_python};

        if detect_python(None).is_err() {
            return;
        }
        let base = std::env::temp_dir().join(format!(
            "duckx-ocr-shared-worker-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let plugins_dir = base.join("plugins");
        let runtime_dir = base.join("runtime");
        let models_dir = base.join("models");
        let config_path = base.join("plugins_config.json");
        fs::create_dir_all(&plugins_dir).unwrap();
        fs::create_dir_all(models_dir.join("ocr")).unwrap();
        let model_path = models_dir.join("ocr").join("demo.onnx");
        fs::write(&model_path, b"stub").unwrap();
        fs::write(
            plugins_dir.join("ocr_pid.py"),
            r#"import os, duckx
duckx_info = {"id": "test.ocr_pid", "name": "OCR PID", "version": (1, 0, 0)}

class PidOcr(duckx.Tool):
    id = "test.ocr_pid.ocr"
    capability = "ocr"
    title = "PID OCR"

    def run(self, ctx, image_path="", mode="plain", model=""):
        return {"text": f"pid={os.getpid()} mode={mode} model={model}"}

def main(addon):
    addon.add(PidOcr)
"#,
        )
        .unwrap();

        let shared = SharedPythonWorker::new(
            plugins_dir,
            config_path,
            runtime_dir,
            models_dir,
            std::collections::BTreeMap::new(),
        );
        let entry = crate::models::LocalModelEntry {
            id: "ocr/demo.onnx".into(),
            category: ModelCategory::Ocr,
            name: "demo".into(),
            filename: "demo.onnx".into(),
            relative_path: "demo.onnx".into(),
            absolute_path: model_path,
            extension: "onnx".into(),
            size_bytes: 4,
            from_extra_path: false,
        };
        let opts = OcrOptions {
            output_mode: OcrOutputMode::PlainText,
            custom_prompt: None,
            cancel: None,
            python_worker: Some(&shared),
        };

        let first =
            execute_ocr_on_shared_worker(&shared, b"\x89PNG\r\n\x1a\nstub", &opts, &entry).unwrap();
        assert!(shared.is_running(), "shared worker should stay warm");
        let pid1 = shared.health_if_running().unwrap().pid;

        let second =
            execute_ocr_on_shared_worker(&shared, b"\x89PNG\r\n\x1a\nstub", &opts, &entry).unwrap();
        let pid2 = shared.health_if_running().unwrap().pid;

        assert_eq!(pid1, pid2, "second OCR call must reuse the same worker PID");
        assert!(first.text.contains(&format!("pid={pid1}")));
        assert!(second.text.contains(&format!("pid={pid1}")));
        assert_eq!(first.engine, "plugin:test.ocr_pid.ocr");

        shared.shutdown();
        let _ = fs::remove_dir_all(&base);
    }
}
