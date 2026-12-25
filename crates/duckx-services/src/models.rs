//! Categorized local AI model store and registry (`AppPaths::models_dir()`).
//!
//! Organizes local weights by capability category (`ocr/`, `checkpoints/`,
//! `loras/`, `upscale/`, `vlm/`, `embeddings/`, `custom/`) and supports
//! ComfyUI-style `extra_model_paths` so users can share existing model folders
//! across both one-click tools and future Python plugin nodes.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use duckx_core::AppPaths;
use serde::{Deserialize, Serialize};

/// Recognized local model weight file extensions (lowercase, without leading dot).
pub const MODEL_EXTENSIONS: &[&str] = &[
    "safetensors",
    "onnx",
    "gguf",
    "rten",
    "pt",
    "pth",
    "bin",
    "ckpt",
];

const MAX_SCAN_DEPTH: usize = 4;

/// Standard model categories under `AppPaths::models_dir()`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(rename_all = "kebab-case")]
pub enum ModelCategory {
    #[default]
    Ocr,
    Checkpoints,
    Loras,
    Upscale,
    Vlm,
    Embeddings,
    Custom,
}

impl ModelCategory {
    pub const ALL: [Self; 7] = [
        Self::Ocr,
        Self::Checkpoints,
        Self::Loras,
        Self::Upscale,
        Self::Vlm,
        Self::Embeddings,
        Self::Custom,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ocr => "ocr",
            Self::Checkpoints => "checkpoints",
            Self::Loras => "loras",
            Self::Upscale => "upscale",
            Self::Vlm => "vlm",
            Self::Embeddings => "embeddings",
            Self::Custom => "custom",
        }
    }

    pub const fn dir_name(self) -> &'static str {
        self.as_str()
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Ocr => "OCR",
            Self::Checkpoints => "Checkpoints",
            Self::Loras => "LoRAs",
            Self::Upscale => "Upscale",
            Self::Vlm => "Vision / VLM",
            Self::Embeddings => "Embeddings",
            Self::Custom => "Custom",
        }
    }

    pub fn parse(token: &str) -> Option<Self> {
        match token.trim().to_ascii_lowercase().as_str() {
            "ocr" => Some(Self::Ocr),
            "checkpoint" | "checkpoints" => Some(Self::Checkpoints),
            "lora" | "loras" => Some(Self::Loras),
            "upscale" | "upscalers" | "esrgan" => Some(Self::Upscale),
            "vlm" | "vision" | "multimodal" => Some(Self::Vlm),
            "embedding" | "embeddings" => Some(Self::Embeddings),
            "custom" | "other" => Some(Self::Custom),
            _ => None,
        }
    }
}

/// A discovered local model file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalModelEntry {
    /// Canonical identifier (`<category>/<relative_posix_path>`).
    pub id: String,
    pub category: ModelCategory,
    /// Display name (file stem without extension).
    pub name: String,
    pub filename: String,
    /// Forward-slash path relative to the scanned category root.
    pub relative_path: String,
    pub absolute_path: PathBuf,
    pub extension: String,
    pub size_bytes: u64,
    pub from_extra_path: bool,
}

/// Snapshot of local model files discovered on disk.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelRegistry {
    pub root_dir: PathBuf,
    pub entries: Vec<LocalModelEntry>,
}

impl ModelRegistry {
    /// Returns the default models root (`AppPaths::resolve().models_dir()`).
    pub fn default_root_dir() -> PathBuf {
        AppPaths::resolve().models_dir()
    }

    /// Returns the standard subdirectory for a given model category.
    pub fn category_dir(root: &Path, category: ModelCategory) -> PathBuf {
        root.join(category.dir_name())
    }

    /// Creates the standard category folders under `root` on demand.
    pub fn ensure_standard_dirs(root: &Path) -> Result<(), String> {
        for category in ModelCategory::ALL {
            let dir = Self::category_dir(root, category);
            fs::create_dir_all(&dir).map_err(|err| {
                format!("Could not create model dir `{}`: {err}", dir.display())
            })?;
        }
        Ok(())
    }

    /// Scans `AppPaths::resolve().models_dir()` plus any configured `extra_model_paths`.
    pub fn scan_default(extra_paths: &BTreeMap<String, Vec<String>>) -> Self {
        Self::scan(Self::default_root_dir(), extra_paths)
    }

    /// Scans `root_dir` (all category subdirs + legacy root `.rten` files) and `extra_paths`.
    pub fn scan(root_dir: PathBuf, extra_paths: &BTreeMap<String, Vec<String>>) -> Self {
        let mut entries = Vec::new();
        let mut seen_ids = BTreeSet::new();

        for category in ModelCategory::ALL {
            let dir = Self::category_dir(&root_dir, category);
            scan_dir_recursive(
                &dir,
                &dir,
                category,
                false,
                0,
                &mut seen_ids,
                &mut entries,
            );
        }

        // Backward-compatible discovery for legacy OCR `.rten` files placed directly in `models/`.
        if let Ok(read_dir) = fs::read_dir(&root_dir) {
            for entry in read_dir.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let Some(ext) = recognized_extension(&path) else {
                    continue;
                };
                if ext != "rten" {
                    continue;
                }
                push_entry(
                    &path,
                    &root_dir,
                    ModelCategory::Ocr,
                    false,
                    &mut seen_ids,
                    &mut entries,
                );
            }
        }

        for (raw_category, dirs) in extra_paths {
            let category = ModelCategory::parse(raw_category).unwrap_or(ModelCategory::Custom);
            for raw_dir in dirs {
                let trimmed = raw_dir.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let dir = PathBuf::from(trimmed);
                if dir.is_dir() {
                    scan_dir_recursive(
                        &dir,
                        &dir,
                        category,
                        true,
                        0,
                        &mut seen_ids,
                        &mut entries,
                    );
                }
            }
        }

        entries.sort_by(|a, b| {
            a.category
                .cmp(&b.category)
                .then_with(|| a.relative_path.cmp(&b.relative_path))
                .then_with(|| a.absolute_path.cmp(&b.absolute_path))
        });

        Self { root_dir, entries }
    }

    pub fn entries(&self) -> &[LocalModelEntry] {
        &self.entries
    }

    pub fn by_category(&self, category: ModelCategory) -> Vec<&LocalModelEntry> {
        self.entries
            .iter()
            .filter(|entry| entry.category == category)
            .collect()
    }

    /// Finds an entry by canonical id (`ocr/foo.onnx`), relative path (`foo.onnx`), or filename.
    pub fn find(&self, category: ModelCategory, query: &str) -> Option<&LocalModelEntry> {
        let normalized = normalize_posix(query);
        if normalized.is_empty() {
            return None;
        }
        self.entries.iter().find(|entry| {
            entry.category == category
                && (entry.id.eq_ignore_ascii_case(&normalized)
                    || entry.relative_path.eq_ignore_ascii_case(&normalized)
                    || entry.filename.eq_ignore_ascii_case(&normalized))
        })
    }

    /// Total disk usage in bytes across all discovered model entries.
    pub fn total_size_bytes(&self) -> u64 {
        self.entries.iter().map(|e| e.size_bytes).sum()
    }

    /// Safely deletes an owned model file inside `self.root_dir`.
    /// Refuses to delete files discovered from read-only `extra_model_paths`.
    pub fn delete_local_model(&self, id: &str) -> Result<(), String> {
        let Some(entry) = self
            .entries
            .iter()
            .find(|e| e.id.eq_ignore_ascii_case(id.trim()))
        else {
            return Err(format!("Model `{id}` was not found"));
        };
        if entry.from_extra_path {
            return Err(format!(
                "Refusing to delete `{}` because it belongs to an external shared model path.",
                entry.id
            ));
        }
        let root_canon = fs::canonicalize(&self.root_dir)
            .map_err(|e| format!("Could not resolve models dir: {e}"))?;
        let target_canon = fs::canonicalize(&entry.absolute_path)
            .map_err(|e| format!("Could not resolve model file: {e}"))?;
        if !target_canon.starts_with(&root_canon) {
            return Err(format!(
                "Refusing to delete `{}` outside `{}`",
                target_canon.display(),
                root_canon.display()
            ));
        }
        fs::remove_file(&target_canon)
            .map_err(|e| format!("Could not delete `{}`: {e}", target_canon.display()))
    }
}

/// Formats a byte count into a compact human-readable string (`1.4 GB`, `24.8 MB`, `512 KB`, `96 B`).
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn recognized_extension(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    MODEL_EXTENSIONS.contains(&ext.as_str()).then_some(ext)
}

fn normalize_posix(raw: &str) -> String {
    raw.trim()
        .replace('\\', "/")
        .trim_start_matches("./")
        .trim_start_matches('/')
        .to_string()
}

fn push_entry(
    path: &Path,
    base_dir: &Path,
    category: ModelCategory,
    from_extra_path: bool,
    seen_ids: &mut BTreeSet<String>,
    out: &mut Vec<LocalModelEntry>,
) {
    let Some(extension) = recognized_extension(path) else {
        return;
    };
    let Some(filename) = path.file_name().and_then(|s| s.to_str()) else {
        return;
    };
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(filename)
        .to_string();
    let relative = path
        .strip_prefix(base_dir)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/");
    let id = format!("{}/{relative}", category.as_str());
    let dedup_key = format!(
        "{}::{}",
        id.to_ascii_lowercase(),
        path.to_string_lossy().to_ascii_lowercase()
    );
    if !seen_ids.insert(dedup_key) {
        return;
    }
    let size_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    out.push(LocalModelEntry {
        id,
        category,
        name,
        filename: filename.to_string(),
        relative_path: relative,
        absolute_path: path.to_path_buf(),
        extension,
        size_bytes,
        from_extra_path,
    });
}

fn scan_dir_recursive(
    base_dir: &Path,
    current_dir: &Path,
    category: ModelCategory,
    from_extra_path: bool,
    depth: usize,
    seen_ids: &mut BTreeSet<String>,
    out: &mut Vec<LocalModelEntry>,
) {
    if depth > MAX_SCAN_DEPTH || !current_dir.is_dir() {
        return;
    }
    let Ok(read_dir) = fs::read_dir(current_dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        if let Some(name) = path.file_name().and_then(|s| s.to_str())
            && name.starts_with('.')
        {
            continue;
        }
        if path.is_dir() {
            scan_dir_recursive(
                base_dir,
                &path,
                category,
                from_extra_path,
                depth + 1,
                seen_ids,
                out,
            );
        } else if path.is_file() {
            push_entry(&path, base_dir, category, from_extra_path, seen_ids, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_categorized_dirs_legacy_rten_and_extra_paths() {
        let base = std::env::temp_dir().join(format!("duckx-models-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("models");
        let extra = base.join("comfy-checkpoints");
        fs::create_dir_all(root.join("ocr/ocrs")).unwrap();
        fs::create_dir_all(root.join("upscale")).unwrap();
        fs::create_dir_all(&extra).unwrap();

        fs::write(root.join("ocr/ocrs/text-detection.rten"), b"det").unwrap();
        fs::write(root.join("ocr/ocrs/text-detection.part"), b"ignored").unwrap();
        fs::write(root.join("upscale/4x-UltraSharp.onnx"), b"onnx").unwrap();
        fs::write(root.join("legacy-model.rten"), b"legacy").unwrap();
        fs::write(extra.join("flux1-schnell.safetensors"), b"weights").unwrap();

        let mut extra_paths = BTreeMap::new();
        extra_paths.insert(
            "checkpoints".to_string(),
            vec![extra.to_string_lossy().to_string()],
        );

        let registry = ModelRegistry::scan(root.clone(), &extra_paths);
        assert_eq!(registry.entries().len(), 4);

        let ocr = registry.by_category(ModelCategory::Ocr);
        assert_eq!(ocr.len(), 2);
        assert!(registry.find(ModelCategory::Ocr, "ocrs/text-detection.rten").is_some());
        assert!(registry.find(ModelCategory::Ocr, "legacy-model.rten").is_some());

        let ckpts = registry.by_category(ModelCategory::Checkpoints);
        assert_eq!(ckpts.len(), 1);
        assert!(ckpts[0].from_extra_path);
        assert_eq!(ckpts[0].extension, "safetensors");
        assert_eq!(ckpts[0].id, "checkpoints/flux1-schnell.safetensors");

        let upscale = registry.find(ModelCategory::Upscale, "4x-UltraSharp.onnx").unwrap();
        assert_eq!(upscale.size_bytes, 4);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn category_parse_handles_aliases() {
        assert_eq!(ModelCategory::parse("ocr"), Some(ModelCategory::Ocr));
        assert_eq!(ModelCategory::parse("checkpoint"), Some(ModelCategory::Checkpoints));
        assert_eq!(ModelCategory::parse("LoRAs"), Some(ModelCategory::Loras));
        assert_eq!(ModelCategory::parse("vision"), Some(ModelCategory::Vlm));
        assert_eq!(ModelCategory::parse("unknown"), None);
    }
}
