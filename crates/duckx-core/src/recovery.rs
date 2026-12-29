//! Recovery report and helpers for opening partially damaged `.duckx` packages.
//!
//! The ZIP envelope must still be readable. Damage to individual entries is
//! isolated, recorded here, and preserved under `recovery/` on the next save.

use std::collections::BTreeMap;
use std::io::{Cursor, Read};
use serde::Serialize;
use zip::ZipArchive;

use crate::AssetId;
use crate::data::content_digest;
use crate::io::IoError;

/// One abnormality found while opening a package.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RecoveryIssue {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

impl RecoveryIssue {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            object_key: None,
            path: None,
        }
    }

    pub fn with_key(mut self, key: impl Into<String>) -> Self {
        self.object_key = Some(key.into());
        self
    }

    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.path = Some(path.into());
        self
    }
}

/// An asset that is present in `assets/` but not referenced by any object.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UnreferencedAsset {
    pub filename: String,
    pub asset_id: String,
    pub original_name: String,
}

/// Abnormalities found while opening a `.duckx` package.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RecoveryReport {
    pub issues: Vec<RecoveryIssue>,
    pub unreferenced_assets: Vec<UnreferencedAsset>,
}

impl RecoveryReport {
    pub fn is_clean(&self) -> bool {
        self.issues.is_empty() && self.unreferenced_assets.is_empty()
    }

    pub fn has_abnormalities(&self) -> bool {
        !self.is_clean()
    }

    pub fn push(&mut self, issue: RecoveryIssue) {
        self.issues.push(issue);
    }

    pub fn summary(&self) -> Option<String> {
        if self.is_clean() {
            return None;
        }
        let mut parts = Vec::new();
        if !self.issues.is_empty() {
            parts.push(plural(self.issues.len(), "issue"));
        }
        if !self.unreferenced_assets.is_empty() {
            parts.push(plural(
                self.unreferenced_assets.len(),
                "unreferenced asset",
            ));
        }
        Some(parts.join(", "))
    }
}

fn plural(count: usize, singular: &str) -> String {
    if count == 1 {
        format!("1 {singular}")
    } else {
        format!("{count} {singular}s")
    }
}

/// Classified ZIP contents after a tolerant scan.
#[derive(Debug, Default)]
pub(crate) struct ScannedPackage {
    pub files: BTreeMap<String, Vec<u8>>,
    pub duplicate_files: Vec<(String, Vec<u8>)>,
    #[allow(dead_code)]
    pub extra_entries: Vec<(String, Vec<u8>)>,
    pub recovery_entries: Vec<(String, Vec<u8>)>,
}

/// True when a ZIP path is relative, uses `/`, and does not escape the archive.
pub fn is_safe_zip_path(name: &str) -> bool {
    if name.is_empty()
        || name.starts_with('/')
        || name.starts_with('\\')
        || name.contains('\\')
        || name.contains(':')
    {
        return false;
    }
    name.split('/').all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

pub(crate) fn recovery_path_for(original: &str) -> String {
    let cleaned: String = original
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let stem = if cleaned.is_empty() {
        "item".to_string()
    } else {
        cleaned
    };
    format!("recovery/{stem}")
}

pub(crate) fn scan_zip_package(
    bytes: &[u8],
    report: &mut RecoveryReport,
) -> Result<ScannedPackage, IoError> {
    let mut archive = ZipArchive::new(Cursor::new(bytes))?;
    let mut scanned = ScannedPackage::default();
    for index in 0..archive.len() {
        let mut entry = match archive.by_index(index) {
            Ok(entry) => entry,
            Err(_) => {
                report.push(
                    RecoveryIssue::new(
                        "unreadable_zip_entry",
                        format!("ZIP entry {index} could not be read"),
                    )
                    .with_path(format!("#{index}")),
                );
                continue;
            }
        };
        let name = match entry.name() {
            Ok(name) => name.to_string(),
            Err(_) => {
                report.push(RecoveryIssue::new(
                    "unreadable_zip_entry",
                    format!("ZIP entry {index} has an unreadable name"),
                ));
                continue;
            }
        };
        if name.ends_with('/') {
            continue;
        }
        if !is_safe_zip_path(&name) {
            report.push(
                RecoveryIssue::new(
                    "unsafe_zip_path",
                    format!("Skipped unsafe ZIP path `{name}`"),
                )
                .with_path(name),
            );
            continue;
        }
        let mut buf = Vec::new();
        if entry.read_to_end(&mut buf).is_err() {
            report.push(
                RecoveryIssue::new(
                    "unreadable_zip_entry",
                    format!("ZIP entry `{name}` could not be read"),
                )
                .with_path(name.clone()),
            );
            scanned
                .recovery_entries
                .push((recovery_path_for(&name), Vec::new()));
            continue;
        }
        if name.starts_with("recovery/") {
            scanned.recovery_entries.push((name, buf));
            continue;
        }
        if scanned.files.contains_key(&name) {
            scanned.duplicate_files.push((name, buf));
            continue;
        }
        scanned.files.insert(name, buf);
    }
    Ok(scanned)
}

pub(crate) fn looks_like_v4(files: &BTreeMap<String, Vec<u8>>) -> bool {
    files.keys().any(|name| {
        name.starts_with("containers/") && name.ends_with("/container.json")
    })
}

pub(crate) fn looks_like_v3(files: &BTreeMap<String, Vec<u8>>) -> bool {
    files.keys().any(|name| {
        name.starts_with("objects/") && name.ends_with(".json") && name != "objects/_index.json"
    }) || files.contains_key("canvas.json") && !files.contains_key("objects.json")
}

pub(crate) fn looks_like_v2(files: &BTreeMap<String, Vec<u8>>) -> bool {
    files.contains_key("objects.json")
}

pub(crate) fn sentinel_asset_id(name: &str) -> AssetId {
    content_digest(format!("missing-asset:{name}").as_bytes())
}

pub fn asset_bytes_decodable(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    if crate::image_format::image_dimensions_from_bytes(bytes).is_some() {
        return true;
    }
    let trimmed = bytes
        .iter()
        .copied()
        .skip_while(|b| b.is_ascii_whitespace())
        .take(256)
        .collect::<Vec<_>>();
    let head = String::from_utf8_lossy(&trimmed).to_ascii_lowercase();
    head.contains("<svg")
}

pub(crate) fn original_asset_stem(filename: &str) -> String {
    let stem = filename
        .rsplit_once('.')
        .map(|(stem, _)| stem)
        .unwrap_or(filename);
    if let Some((prefix, suffix)) = stem.rsplit_once('_')
        && suffix.len() >= 16
        && suffix.chars().all(|ch| ch.is_ascii_hexdigit())
    {
        prefix.to_string()
    } else {
        stem.to_string()
    }
}

pub(crate) fn stash_recovery(
    document_entries: &mut BTreeMap<String, Vec<u8>>,
    path: &str,
    bytes: &[u8],
) {
    let mut name = recovery_path_for(path);
    let mut n = 2usize;
    while document_entries.contains_key(&name) {
        name = format!("{}.{}", recovery_path_for(path), n);
        n += 1;
    }
    document_entries.insert(name, bytes.to_vec());
}

pub(crate) fn finite_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        fallback
    }
}

pub(crate) fn usable_size(value: f32, fallback: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        fallback
    }
}
