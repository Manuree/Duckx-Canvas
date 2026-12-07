//! Headless local OCR via `ocrs` / `rten`.
//!
//! Models are downloaded once into [`duckx_core::AppPaths::models_dir`] and reused offline.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use duckx_core::AppPaths;
use ocrs::{ImageSource, OcrEngine, OcrEngineParams};

const DETECTION_MODEL_URL: &str =
    "https://ocrs-models.s3-accelerate.amazonaws.com/text-detection.rten";
const RECOGNITION_MODEL_URL: &str =
    "https://ocrs-models.s3-accelerate.amazonaws.com/text-recognition.rten";

pub fn ocr_models_dir() -> PathBuf {
    AppPaths::resolve().models_dir()
}

fn models_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

pub fn ocr_models_cached() -> bool {
    let dir = ocr_models_dir();
    dir.join("text-detection.rten").exists() && dir.join("text-recognition.rten").exists()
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
    let dir = ocr_models_dir();
    let detection_path = dir.join("text-detection.rten");
    let recognition_path = dir.join("text-recognition.rten");
    download_cached_file(DETECTION_MODEL_URL, &detection_path)?;
    download_cached_file(RECOGNITION_MODEL_URL, &recognition_path)?;
    Ok((detection_path, recognition_path))
}

/// Extracts recognized text from encoded image bytes (PNG/JPEG/WebP/etc.).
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

#[cfg(test)]
mod tests {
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
}
