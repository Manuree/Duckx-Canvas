//! `.duckx` package serializer and unified loader (v3 default write format, v2 read compatibility, and legacy v4 read-only import).
//!
//! Current v3 packages are zip archives written by `duckx_core::io_v3`
//! (`manifest.json`, `canvas.json`, `objects/<kind>_<slug>_<key>.json`,
//! `graph/nodes.json`, `graph/wires.json`, `assets/<slug>_<sha256_16>.<ext>`,
//! and recomputable `cache/`). Version-2 packages remain readable via
//! `duckx_core::io_v2` and are rewritten as v3 on save. Unknown JSON fields
//! and unknown zip entries are rejected strictly so a newer package is never
//! opened with data stripped out. Damaged packages are recovered in place:
//! unreadable items become placeholders, raw bytes are kept under `recovery/`,
//! and [`LoadedPackage::recovery`] reports what was repaired.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Cursor, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use duckx_geom::{
    AnchorKind, FillRule, PathAnchor, PathData, StrokeAlign, StrokeCap, StrokeJoin, SubPath,
};
use serde::{Deserialize, Serialize};

use crate::data::{
    AsciiArtboard, Bookmark, CodeBlock, ComicGrid, ComicNode, CopyFiles, CopyFilesMode,
    CopyFilesNodeStatus, CopyFilesSummaryStatus, Document, DocumentTheme, Draw, DrawStroke, Frame,
    Group, Line, Markdown, Payload, PipState, Rgba, ScheduledBar, ScheduledTask, ScheduledTasks,
    Text, TextAlign, TextSpan, TimeGranularity, TodoList, TodoTask, VectorPath,
    sanitize_code_filename, sanitize_embedded_url, sanitize_markdown_filename,
};
use crate::io_v2::{
    MANIFEST_PATH, V2OutputSettings, node_from_serde_parts, node_to_serde_parts, read_v2_archive,
};
use crate::io_v3::{V3SnapshotData, build_v3_snapshot, read_v3_archive, write_v3_to};
use crate::legacy::{SkipReason, SkippedObject, load_legacy_v4};
use crate::math::{Transform2D, Vec2};
use crate::{AssetId, ObjectId};

const LEGACY_MANIFEST_PATH: &str = "document.json";

static TEMP_FILE_SEQ: AtomicU64 = AtomicU64::new(0);

/// Package provenance metadata written in version-2 `manifest.json` and read from v2 or legacy v4.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentMeta {
    pub saved_at_unix: u64,
    pub app_name: String,
    pub app_version: String,
}

/// Camera state persisted inside a version-2 package (`pan` is the world point at screen center).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedView {
    pub pan: [f32; 2],
    pub zoom: f32,
}

/// Optional camera, selection, and provenance metadata attached to a saved `.duckx` package.
#[derive(Clone, Debug, Default)]
pub struct SaveOptions {
    pub view: Option<SavedView>,
    pub selection: Vec<ObjectId>,
    pub app_name: Option<String>,
    pub app_version: Option<String>,
}

/// Summary of unported items encountered while importing a legacy v4 `.duckx` file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LegacyReport {
    pub skipped: Vec<SkippedObject>,
    pub skipped_node_connections: usize,
    pub skipped_link_relationships: usize,
    pub skipped_frames: usize,
}

impl LegacyReport {
    pub fn has_skipped(&self) -> bool {
        !self.skipped.is_empty()
            || self.skipped_node_connections > 0
            || self.skipped_link_relationships > 0
            || self.skipped_frames > 0
    }

    pub fn summary(&self) -> Option<String> {
        if !self.has_skipped() {
            return None;
        }
        let unsupported = self
            .skipped
            .iter()
            .filter(|s| s.reason == SkipReason::UnsupportedKind)
            .count();
        let broken = self
            .skipped
            .iter()
            .filter(|s| s.reason == SkipReason::Broken)
            .count();
        let mut parts = Vec::new();
        if unsupported > 0 {
            parts.push(plural_count(unsupported, "unsupported object"));
        }
        if broken > 0 {
            parts.push(plural_count(broken, "unreadable object"));
        }
        if self.skipped_frames > 0 {
            parts.push(plural_count(self.skipped_frames, "frame"));
        }
        if self.skipped_node_connections > 0 {
            parts.push(plural_count(
                self.skipped_node_connections,
                "node connection",
            ));
        }
        if self.skipped_link_relationships > 0 {
            parts.push(plural_count(self.skipped_link_relationships, "link"));
        }
        Some(format!("{} skipped", parts.join(", ")))
    }
}

fn plural_count(count: usize, singular: &str) -> String {
    if count == 1 {
        format!("1 {singular}")
    } else {
        format!("{count} {singular}s")
    }
}

/// Format origin reported by [`load_duckx_package`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PackageOrigin {
    V4,
    V3,
    V2,
    LegacyV4(LegacyReport),
}

/// Camera state loaded from either a v2 package or a legacy v4 file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LoadedView {
    WorldCenter(SavedView),
    LegacyScreenPan { pan: [f32; 2], zoom: f32 },
}

/// Complete document package returned by [`load_duckx_package`] and [`load_duckx_path`].
#[derive(Debug)]
pub struct LoadedPackage {
    pub document: Document,
    pub view: Option<LoadedView>,
    pub selection: Vec<ObjectId>,
    pub meta: Option<DocumentMeta>,
    pub origin: PackageOrigin,
    pub recovery: crate::recovery::RecoveryReport,
}

/// Immutable, `Send`-safe save snapshot capturing `.duckx` v3 JSON files and `Arc<[u8]>` asset handles.
///
/// Capturing on the UI thread copies zero raw pixel buffers; compression and disk I/O run
/// entirely on a background thread via [`Self::write_atomic`] or [`Self::encode_bytes`].
#[derive(Debug)]
pub struct DuckxSaveSnapshot {
    v3: V3SnapshotData,
}

impl DuckxSaveSnapshot {
    pub fn capture(document: &Document, options: SaveOptions) -> Self {
        Self {
            v3: build_v3_snapshot(document, options),
        }
    }

    pub fn write_to<W: Write + Seek>(&self, writer: W) -> Result<(), IoError> {
        write_v3_to(&self.v3, writer)
    }

    pub fn encode_bytes(&self) -> Result<Vec<u8>, IoError> {
        let mut cursor = Cursor::new(Vec::new());
        self.write_to(&mut cursor)?;
        Ok(cursor.into_inner())
    }

    /// Streams the ZIP archive to a unique sibling temp file, fsyncs, and atomically renames
    /// onto `path`, leaving any existing target file intact if serialization or I/O fails.
    pub fn write_atomic(&self, path: &Path) -> Result<(), IoError> {
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(dir)?;

        let (tmp_path, file) = create_unique_temp_file(dir)?;
        let write_result = (|| -> Result<(), IoError> {
            let mut writer = BufWriter::new(file);
            self.write_to(&mut writer)?;
            writer.flush()?;
            let file = writer
                .into_inner()
                .map_err(|err| IoError::Io(err.into_error()))?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&tmp_path, path)?;
            Ok(())
        })();

        if write_result.is_err() {
            let _ = std::fs::remove_file(&tmp_path);
        }
        write_result
    }
}

pub(crate) fn create_unique_temp_file(dir: &Path) -> Result<(PathBuf, File), IoError> {
    let pid = std::process::id();
    for _ in 0..16 {
        let seq = TEMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = dir.join(format!(".duckx_tmp_{pid}_{seq}.tmp"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(IoError::Io(err)),
        }
    }
    Err(IoError::Io(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "could not allocate unique temp file",
    )))
}

pub(crate) fn is_already_compressed_asset(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(&[0xFF, 0xD8, 0xFF])
        || bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
        || (bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP")
        || bytes.starts_with(b"PK\x03\x04")
        || bytes.starts_with(&[0x1F, 0x8B])
        || bytes.starts_with(&[0x28, 0xB5, 0x2F, 0xFD])
}

/// Failure while reading or writing a `.duckx` package.
#[derive(Debug)]
pub enum IoError {
    Zip(zip::result::ZipError),
    Json(serde_json::Error),
    Io(std::io::Error),
    Invalid(&'static str),
}

impl fmt::Display for IoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IoError::Zip(err) => write!(f, "{err}"),
            IoError::Json(err) => write!(f, "{err}"),
            IoError::Io(err) => write!(f, "{err}"),
            IoError::Invalid(reason) => write!(f, "{reason}"),
        }
    }
}

impl std::error::Error for IoError {}

impl From<zip::result::ZipError> for IoError {
    fn from(err: zip::result::ZipError) -> Self {
        IoError::Zip(err)
    }
}

impl From<std::io::Error> for IoError {
    fn from(err: std::io::Error) -> Self {
        IoError::Io(err)
    }
}

impl From<serde_json::Error> for IoError {
    fn from(err: serde_json::Error) -> Self {
        IoError::Json(err)
    }
}

/// Writes `document` to a zip package in memory.
pub fn save_duckx(document: &Document) -> Result<Vec<u8>, IoError> {
    save_duckx_package(document, SaveOptions::default())
}

/// Writes `document` with optional view, selection, and metadata to a zip package in memory.
pub fn save_duckx_package(document: &Document, options: SaveOptions) -> Result<Vec<u8>, IoError> {
    DuckxSaveSnapshot::capture(document, options).encode_bytes()
}

/// Atomically writes `document` to `path` via a sibling temp file, fsync, and rename.
pub fn save_duckx_to_path(
    path: &Path,
    document: &Document,
    options: SaveOptions,
) -> Result<(), IoError> {
    DuckxSaveSnapshot::capture(document, options).write_atomic(path)
}

/// Reads a version-3 or version-2 package into a new document.
pub fn load_duckx(bytes: &[u8]) -> Result<Document, IoError> {
    Ok(load_duckx_package(bytes)?.document)
}

fn fill_missing_original_names(document: &mut Document) {
    let ids: Vec<ObjectId> = document.iter_objects().map(|(id, _)| id).collect();
    for id in ids {
        let Some(object) = document.object(id) else {
            continue;
        };
        if !object.original_name().is_empty() {
            continue;
        }
        if matches!(
            document.object_payload(id),
            Some(Payload::Image(_) | Payload::Svg(_))
        ) {
            let name = object.name().to_string();
            document.set_original_name(id, name);
        }
    }
}

/// Reads a version-4, version-3, version-2, or legacy version-4 `.duckx` archive.
pub fn load_duckx_package(bytes: &[u8]) -> Result<LoadedPackage, IoError> {
    let mut recovery = crate::recovery::RecoveryReport::default();
    let scanned = crate::recovery::scan_zip_package(bytes, &mut recovery)?;
    if scanned.files.contains_key(MANIFEST_PATH)
        || crate::recovery::looks_like_v4(&scanned.files)
        || crate::recovery::looks_like_v3(&scanned.files)
        || crate::recovery::looks_like_v2(&scanned.files)
    {
        let version = detect_package_version(&scanned, &mut recovery)?;
        let (mut document, view, selection, meta, origin) = match version {
            4 => {
                let (document, view, selection, meta) = read_v3_archive(&scanned, &mut recovery)?;
                (document, view, selection, meta, PackageOrigin::V4)
            }
            3 => {
                let (document, view, selection, meta) = read_v3_archive(&scanned, &mut recovery)?;
                (document, view, selection, meta, PackageOrigin::V3)
            }
            2 => {
                let (document, view, selection, meta) = read_v2_archive(&scanned, &mut recovery)?;
                (document, view, selection, meta, PackageOrigin::V2)
            }
            other if other > 4 => return Err(IoError::Invalid("unsupported version")),
            _ => return Err(IoError::Invalid("unsupported version")),
        };
        fill_missing_original_names(&mut document);
        crate::io_v3::resolve_image_input_sources_with_report(&mut document, &mut recovery);
        for (path, data) in scanned.recovery_entries {
            document.set_recovery_entry(path, Some(std::sync::Arc::from(data)));
        }
        return Ok(LoadedPackage {
            document,
            view: view.map(LoadedView::WorldCenter),
            selection,
            meta,
            origin,
            recovery,
        });
    }
    if scanned.files.contains_key(LEGACY_MANIFEST_PATH) {
        let import = load_legacy_v4(bytes)?;
        let view = match (import.canvas_pan, import.canvas_zoom) {
            (Some(pan), Some(zoom)) => Some(LoadedView::LegacyScreenPan {
                pan: [pan.x, pan.y],
                zoom,
            }),
            _ => None,
        };
        return Ok(LoadedPackage {
            document: import.document,
            view,
            selection: import.selected_object_ids,
            meta: import.meta,
            origin: PackageOrigin::LegacyV4(LegacyReport {
                skipped: import.skipped,
                skipped_node_connections: import.skipped_node_connections,
                skipped_link_relationships: import.skipped_link_relationships,
                skipped_frames: import.skipped_frames,
            }),
            recovery,
        });
    }
    Err(IoError::Invalid("missing manifest.json"))
}

fn detect_package_version(
    scanned: &crate::recovery::ScannedPackage,
    recovery: &mut crate::recovery::RecoveryReport,
) -> Result<u32, IoError> {
    if let Some(bytes) = scanned.files.get(MANIFEST_PATH) {
        match serde_json::from_slice::<serde_json::Value>(bytes) {
            Ok(value) => {
                if let Some(format) = value.get("format").and_then(|v| v.as_str())
                    && format != crate::io_v2::FORMAT
                {
                    return Err(IoError::Invalid("unsupported format"));
                }
                if let Some(version) = value.get("version").and_then(|v| v.as_u64()) {
                    let version = version as u32;
                    if version > 4 {
                        return Err(IoError::Invalid("unsupported version"));
                    }
                    if matches!(version, 2 | 3 | 4) {
                        return Ok(version);
                    }
                }
                recovery.push(crate::recovery::RecoveryIssue::new(
                    "manifest_corrupt",
                    "manifest.json is missing a usable version; detecting layout",
                ));
            }
            Err(_) => {
                recovery.push(
                    crate::recovery::RecoveryIssue::new(
                        "manifest_corrupt",
                        "manifest.json is not valid JSON; detecting layout",
                    )
                    .with_path(MANIFEST_PATH),
                );
            }
        }
    } else {
        recovery.push(
            crate::recovery::RecoveryIssue::new("manifest_missing", "manifest.json is missing")
                .with_path(MANIFEST_PATH),
        );
    }
    if crate::recovery::looks_like_v4(&scanned.files) {
        Ok(4)
    } else if crate::recovery::looks_like_v3(&scanned.files) {
        Ok(3)
    } else if crate::recovery::looks_like_v2(&scanned.files) {
        Ok(2)
    } else {
        Err(IoError::Invalid("missing manifest.json"))
    }
}

/// Reads and decodes a `.duckx` package (v3, v2, or legacy v4) from disk.
pub fn load_duckx_path(path: &Path) -> Result<LoadedPackage, IoError> {
    let bytes = std::fs::read(path)?;
    load_duckx_package(&bytes)
}

pub(crate) fn asset_path(id: &AssetId) -> String {
    format!("assets/{id}")
}

pub(crate) fn parse_asset_name(hex: &str) -> Result<AssetId, IoError> {
    if hex.len() != 64 || !hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return Err(IoError::Invalid("bad asset name"));
    }
    let mut bytes = [0u8; 32];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16)
            .map_err(|_| IoError::Invalid("bad asset name"))?;
    }
    Ok(AssetId::from_digest(bytes))
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileTransform {
    pub(crate) translation: [f32; 2],
    pub(crate) rotation: f32,
    pub(crate) scale: [f32; 2],
}

/// Serialized form of [`crate::data::FrameSource`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileFrameSource {
    pub(crate) path: String,
    pub(crate) frame_key: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum FilePayload {
    /// Old packages. Read into [`VectorPath::rectangle`]. New saves write `Path`.
    Rectangle {
        width: f32,
        height: f32,
        corner_radius: f32,
    },
    Path {
        subpaths: Vec<FileSubPath>,
        #[serde(default)]
        fill_rule: FillRule,
        #[serde(default)]
        corner_radius: f32,
        #[serde(default)]
        fill: Option<FilePaint>,
        #[serde(default = "default_paint")]
        stroke: FilePaint,
        #[serde(default)]
        stroke_width: f32,
        #[serde(default)]
        stroke_cap: StrokeCap,
        #[serde(default)]
        stroke_join: StrokeJoin,
        #[serde(default = "default_miter_limit")]
        stroke_miter_limit: f32,
        #[serde(default)]
        stroke_align: StrokeAlign,
        #[serde(default)]
        border_dashed: bool,
        #[serde(default = "default_dash")]
        border_dash_length: f32,
        #[serde(default = "default_dash")]
        border_dash_gap: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
    },
    Image {
        asset: String,
        width: f32,
        height: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pip_state: Option<FilePipState>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        #[serde(
            default = "default_opacity",
            skip_serializing_if = "is_default_opacity"
        )]
        opacity: f32,
    },
    AnimatedImage {
        asset: String,
        width: f32,
        height: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        #[serde(
            default = "default_opacity",
            skip_serializing_if = "is_default_opacity"
        )]
        opacity: f32,
        #[serde(default = "default_true")]
        playing: bool,
        #[serde(default)]
        current_frame: u32,
    },
    Svg {
        asset: String,
        width: f32,
        height: f32,
        color: FileRgba,
        #[serde(default)]
        preserve_colors: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
    },
    Text {
        content: String,
        width: f32,
        height: f32,
        #[serde(default)]
        font_family: Option<String>,
        font_size: f32,
        line_height: f32,
        #[serde(default)]
        letter_spacing: f32,
        #[serde(default = "default_true")]
        kerning: bool,
        color: FileRgba,
        fill: FileRgba,
        stroke: FileRgba,
        stroke_width: f32,
        #[serde(default)]
        border_dashed: bool,
        #[serde(default = "default_dash")]
        border_dash_length: f32,
        #[serde(default = "default_dash")]
        border_dash_gap: f32,
        corner_radius: f32,
        padding: f32,
        weight: f32,
        italic: bool,
        #[serde(default)]
        strikethrough: bool,
        align: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        spans: Vec<FileTextSpan>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
    },
    Draw {
        size: [f32; 2],
        default_stroke: FileRgba,
        default_width: f32,
        #[serde(default)]
        default_dashed: bool,
        #[serde(default = "default_dash")]
        default_dash_length: f32,
        #[serde(default = "default_dash")]
        default_dash_gap: f32,
        strokes: Vec<FileDrawStroke>,
    },
    Line {
        from: [f32; 2],
        to: [f32; 2],
        stroke: FileRgba,
        stroke_width: f32,
        #[serde(default)]
        stroke_dashed: bool,
        #[serde(default = "default_dash")]
        stroke_dash_length: f32,
        #[serde(default = "default_dash")]
        stroke_dash_gap: f32,
        #[serde(default)]
        arrow_start: bool,
        #[serde(default)]
        arrow_end: bool,
        #[serde(default = "default_arrow_ratio")]
        arrow_size_ratio: f32,
    },
    CodeBlock {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        code: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        asset: Option<String>,
        filename: String,
        language: String,
        theme: DocumentTheme,
        #[serde(default)]
        font_family: Option<String>,
        width: f32,
        height: f32,
        font_size: f32,
        line_height: f32,
        padding: f32,
        fill: FileRgba,
        stroke: FileRgba,
        corner_radius: f32,
    },
    Markdown {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        markdown: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        asset: Option<String>,
        filename: String,
        theme: DocumentTheme,
        #[serde(default)]
        font_family: Option<String>,
        preview: bool,
        width: f32,
        height: f32,
        font_size: f32,
        line_height: f32,
        padding: f32,
        fill: FileRgba,
        stroke: FileRgba,
        corner_radius: f32,
        text_color: FileRgba,
        muted_color: FileRgba,
        accent_color: FileRgba,
    },
    Bookmark {
        label: String,
        width: f32,
        height: f32,
        font_size: f32,
        line_height: f32,
        padding: f32,
        fill: FileRgba,
        stroke: FileRgba,
        corner_radius: f32,
        text_color: FileRgba,
    },
    ColorPalette {
        title: String,
        #[serde(default)]
        swatches: Vec<FilePaletteSwatch>,
        #[serde(default = "default_palette_next_id")]
        next_swatch_id: u64,
        #[serde(default)]
        width: f32,
        #[serde(default)]
        height: f32,
        #[serde(default = "default_palette_padding")]
        padding: f32,
        #[serde(default = "default_palette_swatch_gap")]
        swatch_gap: f32,
        #[serde(default = "default_palette_swatch_width")]
        swatch_width: f32,
        #[serde(default = "default_palette_swatch_height")]
        swatch_height: f32,
        #[serde(default = "default_palette_header_height")]
        header_height: f32,
        #[serde(default = "default_palette_corner_radius")]
        corner_radius: f32,
        #[serde(default = "default_palette_swatch_corner_radius")]
        swatch_corner_radius: f32,
        #[serde(default = "default_palette_title_font_size")]
        title_font_size: f32,
        #[serde(default = "default_palette_label_font_size")]
        label_font_size: f32,
    },
    PluginObject {
        type_id: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        plugin_id: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        plugin_name: String,
        #[serde(default)]
        title: String,
        width: f32,
        height: f32,
        #[serde(default)]
        corner_radius: f32,
        #[serde(default = "default_opacity")]
        content_scale: f32,
        #[serde(default)]
        param_defs: Vec<crate::data::CustomNodeParamDef>,
        #[serde(default)]
        params: serde_json::Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cached_asset: Option<String>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        cached_format: String,
    },
    TodoList {
        title: String,
        tasks: Vec<FileTodoTask>,
        next_task_id: u64,
        width: f32,
        height: f32,
        padding: f32,
        row_gap: f32,
        header_height: f32,
        footer_height: f32,
        corner_radius: f32,
        task_corner_radius: f32,
        font_size: f32,
        line_height: f32,
        task_collapsed_height: f32,
        task_detail_height: f32,
    },
    ScheduledTasks {
        title: String,
        tasks: Vec<FileScheduledTask>,
        granularity: String,
        view_start: i64,
        view_end: i64,
        next_task_id: u64,
        time_zoom: f32,
        scroll_x: f32,
        width: f32,
        height: f32,
        corner_radius: f32,
        header_height: f32,
        axis_header_height: f32,
        footer_height: f32,
        row_height: f32,
        label_col_width: f32,
        scrollbar_height: f32,
        title_font_size: f32,
        small_font_size: f32,
    },
    CopyFiles {
        label: String,
        width: f32,
        height: f32,
        #[serde(default)]
        from_path: String,
        #[serde(default)]
        to_path: String,
        #[serde(default = "default_copy_files_mode")]
        mode: String,
        #[serde(default = "default_copy_files_name_col_width")]
        from_name_column_width: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        modal_position: Option<[f32; 2]>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        selected_paths: Vec<String>,
        #[serde(default)]
        auto_select_new: bool,
        #[serde(default)]
        background_scan_enabled: bool,
        #[serde(default = "default_copy_files_bg_interval")]
        background_scan_interval_secs: u32,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        from_folder_expansion_overrides: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        to_folder_expansion_overrides: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_summary_status: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        last_scan_at: Option<u64>,
        #[serde(default)]
        scroll_y: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status_filter: Option<String>,
        #[serde(default = "default_copy_files_corner_radius")]
        corner_radius: f32,
        #[serde(default = "default_copy_files_header_height")]
        header_height: f32,
        #[serde(default = "default_copy_files_row_height")]
        row_height: f32,
        #[serde(default = "default_copy_files_row_gap")]
        row_gap: f32,
        #[serde(default = "default_copy_files_body_padding")]
        body_padding: f32,
        #[serde(default = "default_copy_files_filter_row_height")]
        filter_row_height: f32,
        #[serde(default = "default_copy_files_filter_row_gap")]
        filter_row_gap: f32,
        #[serde(default = "default_copy_files_scrollbar_width")]
        scrollbar_width: f32,
        #[serde(default = "default_copy_files_scrollbar_gap")]
        scrollbar_gap: f32,
        #[serde(default = "default_copy_files_open_button_size")]
        open_button_size: f32,
        #[serde(default = "default_copy_files_label_font_size")]
        label_font_size: f32,
        #[serde(default = "default_copy_files_section_font_size")]
        section_font_size: f32,
        #[serde(default = "default_copy_files_icon_size")]
        icon_size: f32,
    },
    AsciiArtboard {
        title: String,
        grid_width: usize,
        grid_height: usize,
        cell_width: f32,
        cell_height: f32,
        content: String,
        primary_char: String,
        secondary_char: String,
        font_size: f32,
        header_height: f32,
        border_width: f32,
        corner_radius: f32,
        theme: DocumentTheme,
        show_grid: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        layers: Vec<crate::AsciiLayer>,
        #[serde(default = "default_ascii_next_layer_id")]
        next_layer_id: u32,
    },
    ComicGrid {
        width: f32,
        height: f32,
        gap: f32,
        fill: FileRgba,
        stroke: FileRgba,
        border_width: f32,
        corner_radius: f32,
        root: FileComicNode,
        next_node_id: u32,
    },
    #[serde(alias = "container")]
    Frame {
        width: f32,
        height: f32,
        fill: FileRgba,
        stroke: FileRgba,
        stroke_width: f32,
        corner_radius: f32,
        #[serde(default)]
        border_dashed: bool,
        #[serde(default = "default_dash")]
        border_dash_length: f32,
        #[serde(default = "default_dash")]
        border_dash_gap: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<FileFrameSource>,
    },
    Group {
        width: f32,
        height: f32,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        clip: bool,
    },
    Node {
        kind: String,
        #[serde(default)]
        collapsed: bool,
        params: serde_json::Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output: Option<V2OutputSettings>,
    },
    /// Targets are `@index:generation` tokens in memory and object keys on disk.
    Flow {
        start: crate::io_flow::FileFlowEnd,
        end: crate::io_flow::FileFlowEnd,
        #[serde(default)]
        direction: crate::data::FlowDirection,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default)]
        style: crate::io_flow::FileFlowStyle,
    },
    Placeholder {
        #[serde(default = "default_placeholder_width")]
        width: f32,
        #[serde(default = "default_placeholder_height")]
        height: f32,
        #[serde(default)]
        reason: String,
        #[serde(default)]
        original_kind: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recovery_path: Option<String>,
    },
}

fn default_placeholder_width() -> f32 {
    crate::data::Placeholder::DEFAULT_WIDTH
}

fn default_placeholder_height() -> f32 {
    crate::data::Placeholder::DEFAULT_HEIGHT
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum FileComicNode {
    Leaf {
        id: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fill: Option<FileRgba>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        image_asset: Option<String>,
        #[serde(default)]
        content_offset: [f32; 2],
        #[serde(default = "default_comic_scale")]
        content_scale: f32,
    },
    Cut {
        id: u32,
        vertical: bool,
        angle_deg: f32,
        t: f32,
        left: Box<FileComicNode>,
        right: Box<FileComicNode>,
    },
}

fn default_comic_scale() -> f32 {
    1.0
}

fn comic_node_to_file(node: &ComicNode) -> FileComicNode {
    match node {
        ComicNode::Leaf {
            id,
            fill,
            image_asset,
            content_offset,
            content_scale,
        } => FileComicNode::Leaf {
            id: *id,
            fill: fill.map(Into::into),
            image_asset: image_asset.map(|a| a.to_string()),
            content_offset: [content_offset.0, content_offset.1],
            content_scale: *content_scale,
        },
        ComicNode::Cut {
            id,
            vertical,
            angle_deg,
            t,
            left,
            right,
        } => FileComicNode::Cut {
            id: *id,
            vertical: *vertical,
            angle_deg: *angle_deg,
            t: *t,
            left: Box::new(comic_node_to_file(left)),
            right: Box::new(comic_node_to_file(right)),
        },
    }
}

fn comic_node_from_file_with<F>(
    node: FileComicNode,
    has_asset: &mut F,
    used_assets: &mut HashSet<AssetId>,
) -> Result<ComicNode, IoError>
where
    F: FnMut(AssetId) -> bool,
{
    match node {
        FileComicNode::Leaf {
            id,
            fill,
            image_asset,
            content_offset,
            content_scale,
        } => {
            let asset = match image_asset {
                Some(hex) => {
                    let parsed = parse_asset_name(&hex)?;
                    if has_asset(parsed) {
                        used_assets.insert(parsed);
                    }
                    Some(parsed)
                }
                None => None,
            };
            Ok(ComicNode::Leaf {
                id,
                fill: fill.map(Into::into),
                image_asset: asset,
                content_offset: (content_offset[0], content_offset[1]),
                content_scale: content_scale.clamp(1.0, 8.0),
            })
        }
        FileComicNode::Cut {
            id,
            vertical,
            angle_deg,
            t,
            left,
            right,
        } => Ok(ComicNode::Cut {
            id,
            vertical,
            angle_deg: angle_deg.clamp(-45.0, 45.0),
            t: t.clamp(0.05, 0.95),
            left: Box::new(comic_node_from_file_with(*left, has_asset, used_assets)?),
            right: Box::new(comic_node_from_file_with(*right, has_asset, used_assets)?),
        }),
    }
}

#[cfg(test)]
#[allow(dead_code)]
fn comic_node_from_file(
    node: FileComicNode,
    blobs: &HashMap<AssetId, Vec<u8>>,
    used_assets: &mut HashSet<AssetId>,
) -> Result<ComicNode, IoError> {
    comic_node_from_file_with(node, &mut |id| blobs.contains_key(&id), used_assets)
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FilePipState {
    position: [f32; 2],
    scale: f32,
    opacity: f32,
    #[serde(default)]
    locked: bool,
    #[serde(default)]
    flipped_h: bool,
}

impl From<PipState> for FilePipState {
    fn from(state: PipState) -> Self {
        let s = state.sanitized();
        Self {
            position: [s.position.x, s.position.y],
            scale: s.scale,
            opacity: s.opacity,
            locked: s.locked,
            flipped_h: s.flipped_h,
        }
    }
}

impl From<FilePipState> for PipState {
    fn from(state: FilePipState) -> Self {
        Self {
            position: Vec2::new(state.position[0], state.position[1]),
            scale: state.scale,
            opacity: state.opacity,
            locked: state.locked,
            flipped_h: state.flipped_h,
        }
        .sanitized()
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileScheduledBar {
    id: u64,
    name: String,
    start: i64,
    end: i64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileScheduledTask {
    id: u64,
    name: String,
    color: FileRgba,
    bars: Vec<FileScheduledBar>,
    next_bar_id: u64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FilePaletteSwatch {
    id: u64,
    name: String,
    color: FileRgba,
}

fn default_palette_next_id() -> u64 {
    1
}
fn default_palette_padding() -> f32 {
    crate::data::ColorPalette::DEFAULT_PADDING
}
fn default_palette_swatch_gap() -> f32 {
    crate::data::ColorPalette::DEFAULT_SWATCH_GAP
}
fn default_palette_swatch_width() -> f32 {
    crate::data::ColorPalette::DEFAULT_SWATCH_WIDTH
}
fn default_palette_swatch_height() -> f32 {
    crate::data::ColorPalette::DEFAULT_SWATCH_HEIGHT
}
fn default_palette_header_height() -> f32 {
    crate::data::ColorPalette::DEFAULT_HEADER_HEIGHT
}
fn default_palette_corner_radius() -> f32 {
    crate::data::ColorPalette::DEFAULT_CORNER_RADIUS
}
fn default_palette_swatch_corner_radius() -> f32 {
    crate::data::ColorPalette::DEFAULT_SWATCH_CORNER_RADIUS
}
fn default_palette_title_font_size() -> f32 {
    crate::data::ColorPalette::DEFAULT_TITLE_FONT_SIZE
}
fn default_palette_label_font_size() -> f32 {
    crate::data::ColorPalette::DEFAULT_LABEL_FONT_SIZE
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileTodoTask {
    id: u64,
    label: String,
    detail: String,
    completed: bool,
    expanded: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileDrawStroke {
    points: Vec<[f32; 2]>,
    color: FileRgba,
    width: f32,
    #[serde(default)]
    dashed: bool,
    #[serde(default = "default_dash")]
    dash_length: f32,
    #[serde(default = "default_dash")]
    dash_gap: f32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileTextSpan {
    start: usize,
    end: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    color: Option<FileRgba>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    weight: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    italic: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    strikethrough: Option<bool>,
}

fn default_dash() -> f32 {
    6.0
}

fn default_true() -> bool {
    true
}

fn default_opacity() -> f32 {
    1.0
}

fn is_default_opacity(value: &f32) -> bool {
    (*value - 1.0).abs() < 1e-6
}

fn default_arrow_ratio() -> f32 {
    Line::DEFAULT_ARROW_SIZE_RATIO
}

fn default_copy_files_mode() -> String {
    "modified".to_string()
}

fn default_copy_files_name_col_width() -> f32 {
    CopyFiles::DEFAULT_NAME_COL_WIDTH
}

fn default_copy_files_bg_interval() -> u32 {
    CopyFiles::BG_SCAN_DEFAULT_INTERVAL_SECS
}

fn default_copy_files_corner_radius() -> f32 {
    CopyFiles::DEFAULT_CORNER_RADIUS
}

fn default_copy_files_header_height() -> f32 {
    CopyFiles::DEFAULT_HEADER_HEIGHT
}

fn default_copy_files_row_height() -> f32 {
    CopyFiles::DEFAULT_ROW_HEIGHT
}

fn default_copy_files_row_gap() -> f32 {
    CopyFiles::DEFAULT_ROW_GAP
}

fn default_copy_files_body_padding() -> f32 {
    CopyFiles::DEFAULT_BODY_PADDING
}

fn default_copy_files_filter_row_height() -> f32 {
    CopyFiles::DEFAULT_FILTER_ROW_HEIGHT
}

fn default_copy_files_filter_row_gap() -> f32 {
    CopyFiles::DEFAULT_FILTER_ROW_GAP
}

fn default_copy_files_scrollbar_width() -> f32 {
    CopyFiles::DEFAULT_SCROLLBAR_WIDTH
}

fn default_copy_files_scrollbar_gap() -> f32 {
    CopyFiles::DEFAULT_SCROLLBAR_GAP
}

fn default_copy_files_open_button_size() -> f32 {
    CopyFiles::DEFAULT_OPEN_BUTTON_SIZE
}

fn default_copy_files_label_font_size() -> f32 {
    CopyFiles::DEFAULT_LABEL_FONT_SIZE
}

fn default_copy_files_section_font_size() -> f32 {
    CopyFiles::DEFAULT_SECTION_FONT_SIZE
}

fn default_ascii_next_layer_id() -> u32 {
    1
}

fn default_copy_files_icon_size() -> f32 {
    CopyFiles::DEFAULT_ICON_SIZE
}

fn default_rgba() -> FileRgba {
    FileRgba {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    }
}

fn default_paint() -> FilePaint {
    FilePaint::Solid(default_rgba())
}

fn is_zero_f32(v: &f32) -> bool {
    v.abs() <= 1e-6
}

fn default_miter_limit() -> f32 {
    4.0
}

fn is_corner_kind(kind: &AnchorKind) -> bool {
    *kind == AnchorKind::Corner
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileSubPath {
    points: Vec<FilePathPoint>,
    closed: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FilePathPoint {
    anchor: [f32; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    handle_in: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    handle_out: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "is_corner_kind")]
    kind: AnchorKind,
}

#[derive(Debug, Serialize)]
pub(crate) struct FileRgba {
    r: f32,
    g: f32,
    b: f32,
    a: f32,
}

impl<'de> Deserialize<'de> for FileRgba {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Rgba::deserialize(deserializer).map(FileRgba::from)
    }
}

fn default_one_f32() -> f32 {
    1.0
}

fn is_one_f32(v: &f32) -> bool {
    (*v - 1.0).abs() <= 1e-6
}

fn default_freeform_falloff_f32() -> f32 {
    crate::DEFAULT_FREEFORM_FALLOFF
}

fn is_default_freeform_falloff_f32(v: &f32) -> bool {
    (*v - crate::DEFAULT_FREEFORM_FALLOFF).abs() <= 1e-6
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileGradientStop {
    offset: f32,
    color: FileRgba,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileFreeformPoint {
    pos: [f32; 2],
    color: FileRgba,
    #[serde(default = "default_one_f32", skip_serializing_if = "is_one_f32")]
    spread: f32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum FileGradient {
    Linear {
        start: [f32; 2],
        end: [f32; 2],
        stops: Vec<FileGradientStop>,
        #[serde(default, skip_serializing_if = "crate::GradientSpread::is_default")]
        spread: crate::GradientSpread,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transform: Option<[f32; 6]>,
    },
    Radial {
        center: [f32; 2],
        radius: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        focal: Option<[f32; 2]>,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        focal_radius: f32,
        stops: Vec<FileGradientStop>,
        #[serde(default, skip_serializing_if = "crate::GradientSpread::is_default")]
        spread: crate::GradientSpread,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transform: Option<[f32; 6]>,
    },
    Conic {
        center: [f32; 2],
        #[serde(default)]
        angle: f32,
        stops: Vec<FileGradientStop>,
        #[serde(default, skip_serializing_if = "crate::GradientSpread::is_default")]
        spread: crate::GradientSpread,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transform: Option<[f32; 6]>,
    },
    Diamond {
        center: [f32; 2],
        radius: f32,
        #[serde(default)]
        angle: f32,
        stops: Vec<FileGradientStop>,
        #[serde(default, skip_serializing_if = "crate::GradientSpread::is_default")]
        spread: crate::GradientSpread,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transform: Option<[f32; 6]>,
    },
    Freeform {
        points: Vec<FileFreeformPoint>,
        #[serde(
            default = "default_freeform_falloff_f32",
            skip_serializing_if = "is_default_freeform_falloff_f32"
        )]
        falloff: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transform: Option<[f32; 6]>,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum FilePaint {
    Solid(FileRgba),
    Gradient(FileGradient),
}

pub(crate) fn file_payload_into_payload(
    file_payload: FilePayload,
    blobs: &HashMap<AssetId, Vec<u8>>,
    used_assets: &mut HashSet<AssetId>,
) -> Result<Payload, IoError> {
    file_payload_into_payload_with(file_payload, &mut |id| blobs.contains_key(&id), used_assets)
}

pub(crate) fn file_payload_into_payload_with<F>(
    file_payload: FilePayload,
    has_asset: &mut F,
    used_assets: &mut HashSet<AssetId>,
) -> Result<Payload, IoError>
where
    F: FnMut(AssetId) -> bool,
{
    let payload = match file_payload {
        FilePayload::Rectangle {
            width,
            height,
            corner_radius,
        } => Payload::Path(VectorPath::rectangle(width, height, corner_radius)),
        FilePayload::Path {
            subpaths,
            fill_rule,
            corner_radius,
            fill,
            stroke,
            stroke_width,
            stroke_cap,
            stroke_join,
            stroke_miter_limit,
            stroke_align,
            border_dashed,
            border_dash_length,
            border_dash_gap,
            url,
        } => {
            if subpaths.is_empty() || subpaths.iter().any(|sp| sp.points.len() < 2) {
                return Err(IoError::Invalid(
                    "path needs at least one contour with two points",
                ));
            }
            let geom = PathData::new(subpaths.into_iter().map(SubPath::from).collect(), fill_rule);
            let mut path = VectorPath::from_geometry(geom);
            path.corner_radius = if corner_radius.is_finite() {
                corner_radius.max(0.0)
            } else {
                0.0
            };
            path.fill = fill.map(crate::Paint::from);
            path.stroke = stroke.into();
            path.stroke_width = stroke_width;
            path.stroke_cap = stroke_cap;
            path.stroke_join = stroke_join;
            path.stroke_miter_limit = if stroke_miter_limit.is_finite() && stroke_miter_limit > 0.0
            {
                stroke_miter_limit
            } else {
                4.0
            };
            path.stroke_align = stroke_align;
            path.border_dashed = border_dashed;
            path.border_dash_length = border_dash_length;
            path.border_dash_gap = border_dash_gap;
            path.url = url.as_deref().and_then(sanitize_embedded_url);
            Payload::Path(path)
        }
        FilePayload::Image {
            asset,
            width,
            height,
            pip_state,
            url,
            opacity,
        } => {
            let asset = parse_asset_name(&asset)?;
            if has_asset(asset) {
                used_assets.insert(asset);
            }
            Payload::Image(crate::Image {
                asset,
                width,
                height,
                pip_state: pip_state.map(PipState::from),
                url: url.as_deref().and_then(sanitize_embedded_url),
                opacity: crate::Image::clamp_opacity(opacity),
            })
        }
        FilePayload::AnimatedImage {
            asset,
            width,
            height,
            url,
            opacity,
            playing,
            current_frame,
        } => {
            let asset = parse_asset_name(&asset)?;
            if has_asset(asset) {
                used_assets.insert(asset);
            }
            Payload::AnimatedImage(crate::AnimatedImage {
                asset,
                width,
                height,
                url: url.as_deref().and_then(sanitize_embedded_url),
                opacity: crate::AnimatedImage::clamp_opacity(opacity),
                playing,
                current_frame,
            })
        }
        FilePayload::Svg {
            asset,
            width,
            height,
            color,
            preserve_colors,
            url,
        } => {
            let asset = parse_asset_name(&asset)?;
            if has_asset(asset) {
                used_assets.insert(asset);
            }
            Payload::Svg(crate::Svg {
                asset,
                width,
                height,
                color: color.into(),
                preserve_colors,
                url: url.as_deref().and_then(sanitize_embedded_url),
            })
        }
        FilePayload::Text {
            content,
            width,
            height,
            font_family,
            font_size,
            line_height,
            letter_spacing,
            kerning,
            color,
            fill,
            stroke,
            stroke_width,
            border_dashed,
            border_dash_length,
            border_dash_gap,
            corner_radius,
            padding,
            weight,
            italic,
            strikethrough,
            align,
            spans,
            url,
        } => {
            let Some(align) = TextAlign::parse(&align) else {
                return Err(IoError::Invalid("bad text align"));
            };
            let mut text = Text {
                content: std::sync::Arc::from(content),
                width,
                height,
                font_family: font_family
                    .filter(|family| !family.is_empty())
                    .map(std::sync::Arc::from),
                font_size,
                line_height,
                letter_spacing: if letter_spacing.is_finite() {
                    letter_spacing.clamp(-64.0, 256.0)
                } else {
                    0.0
                },
                kerning,
                color: color.into(),
                fill: fill.into(),
                stroke: stroke.into(),
                stroke_width,
                border_dashed,
                border_dash_length,
                border_dash_gap,
                corner_radius,
                padding,
                weight,
                italic,
                strikethrough,
                align,
                spans: spans
                    .into_iter()
                    .map(|span| TextSpan {
                        start: span.start,
                        end: span.end,
                        color: span.color.map(Into::into),
                        weight: span.weight,
                        italic: span.italic,
                        strikethrough: span.strikethrough,
                    })
                    .collect(),
                url: url.as_deref().and_then(sanitize_embedded_url),
            };
            text.normalize_spans();
            Payload::Text(text)
        }
        FilePayload::Draw {
            size,
            default_stroke,
            default_width,
            default_dashed,
            default_dash_length,
            default_dash_gap,
            strokes,
        } => {
            if strokes.is_empty() || strokes.iter().any(|s| s.points.is_empty()) {
                return Err(IoError::Invalid(
                    "draw needs at least one stroke with points",
                ));
            }
            Payload::Draw(Draw {
                size: Vec2::new(size[0].max(1.0), size[1].max(1.0)),
                default_stroke: default_stroke.into(),
                default_width,
                default_dashed,
                default_dash_length,
                default_dash_gap,
                strokes: strokes
                    .into_iter()
                    .map(|s| DrawStroke {
                        points: s
                            .points
                            .into_iter()
                            .map(|p| Vec2::new(p[0], p[1]))
                            .collect(),
                        color: s.color.into(),
                        width: s.width,
                        dashed: s.dashed,
                        dash_length: s.dash_length,
                        dash_gap: s.dash_gap,
                    })
                    .collect(),
            })
        }
        FilePayload::Line {
            from,
            to,
            stroke,
            stroke_width,
            stroke_dashed,
            stroke_dash_length,
            stroke_dash_gap,
            arrow_start,
            arrow_end,
            arrow_size_ratio,
        } => {
            let mut line = Line {
                from: Vec2::new(from[0], from[1]),
                to: Vec2::new(to[0], to[1]),
                stroke: stroke.into(),
                stroke_width: 0.0,
                stroke_dashed,
                stroke_dash_length: 6.0,
                stroke_dash_gap: 6.0,
                arrow_start,
                arrow_end,
                arrow_size_ratio: Line::DEFAULT_ARROW_SIZE_RATIO,
            };
            line.set_stroke_width(stroke_width);
            line.set_dash_length(stroke_dash_length);
            line.set_dash_gap(stroke_dash_gap);
            line.set_arrow_size_ratio(arrow_size_ratio);
            Payload::Line(line)
        }
        FilePayload::CodeBlock {
            code,
            asset: _,
            filename,
            language,
            theme,
            font_family,
            width,
            height,
            font_size,
            line_height,
            padding,
            fill,
            stroke,
            corner_radius,
        } => {
            let lang = if language.trim().is_empty() {
                "plain".to_string()
            } else {
                language
            };
            Payload::CodeBlock(CodeBlock {
                code: std::sync::Arc::from(code),
                filename: std::sync::Arc::from(sanitize_code_filename(&filename, &lang)),
                language: std::sync::Arc::from(lang),
                theme,
                font_family: font_family
                    .filter(|family| !family.is_empty())
                    .map(std::sync::Arc::from),
                width: width.max(CodeBlock::MIN_WIDTH),
                height: height.max(CodeBlock::MIN_HEIGHT),
                font_size,
                line_height,
                padding,
                fill: fill.into(),
                stroke: stroke.into(),
                corner_radius,
            })
        }
        FilePayload::Markdown {
            markdown,
            asset: _,
            filename,
            theme,
            font_family,
            preview,
            width,
            height,
            font_size,
            line_height,
            padding,
            fill,
            stroke,
            corner_radius,
            text_color,
            muted_color,
            accent_color,
        } => Payload::Markdown(Markdown {
            markdown: std::sync::Arc::from(markdown),
            filename: std::sync::Arc::from(sanitize_markdown_filename(&filename, 1)),
            theme,
            font_family: font_family
                .filter(|family| !family.is_empty())
                .map(std::sync::Arc::from),
            preview,
            width: width.max(Markdown::MIN_WIDTH),
            height: height.max(Markdown::MIN_HEIGHT),
            font_size,
            line_height,
            padding,
            fill: fill.into(),
            stroke: stroke.into(),
            corner_radius,
            text_color: text_color.into(),
            muted_color: muted_color.into(),
            accent_color: accent_color.into(),
        }),
        FilePayload::Bookmark {
            label,
            width,
            height,
            font_size,
            line_height,
            padding,
            fill,
            stroke,
            corner_radius,
            text_color,
        } => Payload::Bookmark(Bookmark {
            label: std::sync::Arc::from(label),
            width: width.max(Bookmark::MIN_WIDTH),
            height: height.max(Bookmark::MIN_HEIGHT),
            font_size,
            line_height,
            padding,
            fill: fill.into(),
            stroke: stroke.into(),
            corner_radius,
            text_color: text_color.into(),
        }),
        FilePayload::ColorPalette {
            title,
            swatches,
            next_swatch_id,
            width: _,
            height: _,
            padding,
            swatch_gap,
            swatch_width,
            swatch_height,
            header_height,
            corner_radius,
            swatch_corner_radius,
            title_font_size,
            label_font_size,
        } => {
            let mut max_id = 0u64;
            let swatches: Vec<crate::data::PaletteSwatch> = swatches
                .into_iter()
                .take(crate::data::ColorPalette::MAX_SWATCHES)
                .map(|s| {
                    max_id = max_id.max(s.id);
                    crate::data::PaletteSwatch {
                        id: s.id,
                        name: std::sync::Arc::from(s.name),
                        color: s.color.into(),
                    }
                })
                .collect();
            let mut pal = crate::data::ColorPalette {
                title: std::sync::Arc::from(title),
                swatches,
                next_swatch_id: next_swatch_id.max(max_id + 1),
                width: 0.0,
                height: 0.0,
                padding: padding.max(0.0),
                swatch_gap: swatch_gap.max(0.0),
                swatch_width: swatch_width.max(24.0),
                swatch_height: swatch_height.max(32.0),
                header_height: header_height.max(20.0),
                corner_radius: corner_radius.max(0.0),
                swatch_corner_radius: swatch_corner_radius.max(0.0),
                title_font_size: title_font_size.max(8.0),
                label_font_size: label_font_size.max(8.0),
            };
            pal.recompute_size();
            Payload::ColorPalette(pal)
        }
        FilePayload::PluginObject {
            type_id,
            plugin_id,
            plugin_name,
            title,
            width,
            height,
            corner_radius,
            content_scale,
            param_defs,
            params,
            cached_asset,
            cached_format,
        } => {
            let asset = cached_asset
                .as_deref()
                .and_then(|raw| parse_asset_name(raw).ok())
                .filter(|id| {
                    let ok = has_asset(*id);
                    if ok {
                        used_assets.insert(*id);
                    }
                    ok
                });
            Payload::PluginObject(crate::data::PluginObject {
                type_id,
                plugin_id,
                plugin_name,
                title,
                width: width.max(crate::data::PluginObject::MIN_WIDTH),
                height: height.max(crate::data::PluginObject::MIN_HEIGHT),
                corner_radius: corner_radius.max(0.0),
                content_scale: if content_scale.is_finite() && content_scale > 0.0 {
                    content_scale.clamp(0.25, 4.0)
                } else {
                    1.0
                },
                param_defs,
                params,
                cached_asset: asset,
                cached_format,
            })
        }
        FilePayload::TodoList {
            title,
            tasks,
            next_task_id,
            width,
            height,
            padding,
            row_gap,
            header_height,
            footer_height,
            corner_radius,
            task_corner_radius,
            font_size,
            line_height,
            task_collapsed_height,
            task_detail_height,
        } => {
            let tasks: Vec<TodoTask> = tasks
                .into_iter()
                .map(|t| TodoTask {
                    id: t.id,
                    label: std::sync::Arc::from(t.label),
                    detail: std::sync::Arc::from(TodoList::detail_for_edit(&t.detail)),
                    completed: t.completed,
                    expanded: t.expanded,
                })
                .collect();
            let max_id = tasks.iter().map(|t| t.id).max().unwrap_or(0);
            let mut list = TodoList {
                title: std::sync::Arc::from(title),
                tasks,
                next_task_id: next_task_id.max(max_id + 1),
                width,
                height,
                padding,
                row_gap,
                header_height,
                footer_height,
                corner_radius,
                task_corner_radius,
                font_size,
                line_height,
                task_collapsed_height,
                task_detail_height,
            };
            list.ensure_height();
            Payload::TodoList(list)
        }
        FilePayload::ScheduledTasks {
            title,
            tasks,
            granularity,
            view_start,
            view_end,
            next_task_id,
            time_zoom,
            scroll_x,
            width,
            height,
            corner_radius,
            header_height,
            axis_header_height,
            footer_height,
            row_height,
            label_col_width,
            scrollbar_height,
            title_font_size,
            small_font_size,
        } => {
            let tasks: Vec<ScheduledTask> = tasks
                .into_iter()
                .map(|t| {
                    let bars: Vec<ScheduledBar> = t
                        .bars
                        .into_iter()
                        .map(|b| ScheduledBar {
                            id: b.id,
                            name: std::sync::Arc::from(b.name),
                            start: b.start,
                            end: b.end.max(b.start + 1),
                        })
                        .collect();
                    let max_bar = bars.iter().map(|b| b.id).max().unwrap_or(0);
                    ScheduledTask {
                        id: t.id,
                        name: std::sync::Arc::from(t.name),
                        color: t.color.into(),
                        bars,
                        next_bar_id: t.next_bar_id.max(max_bar + 1),
                    }
                })
                .collect();
            let max_task = tasks.iter().map(|t| t.id).max().unwrap_or(0);
            let mut grid = ScheduledTasks {
                title: std::sync::Arc::from(title),
                tasks,
                granularity: TimeGranularity::parse(&granularity),
                view_start,
                view_end,
                next_task_id: next_task_id.max(max_task + 1),
                time_zoom,
                scroll_x,
                width,
                height,
                corner_radius,
                header_height,
                axis_header_height,
                footer_height,
                row_height,
                label_col_width,
                scrollbar_height,
                title_font_size,
                small_font_size,
            };
            grid.ensure_layout();
            Payload::ScheduledTasks(grid)
        }
        FilePayload::CopyFiles {
            label,
            width,
            height,
            from_path,
            to_path,
            mode,
            from_name_column_width,
            modal_position,
            selected_paths,
            auto_select_new,
            background_scan_enabled,
            background_scan_interval_secs,
            from_folder_expansion_overrides,
            to_folder_expansion_overrides,
            from_summary_status,
            last_scan_at,
            scroll_y,
            status_filter,
            corner_radius,
            header_height,
            row_height,
            row_gap,
            body_padding,
            filter_row_height,
            filter_row_gap,
            scrollbar_width,
            scrollbar_gap,
            open_button_size,
            label_font_size,
            section_font_size,
            icon_size,
        } => {
            let mut cf = CopyFiles {
                label: std::sync::Arc::from(label),
                width,
                height,
                from_path: std::sync::Arc::from(from_path),
                to_path: std::sync::Arc::from(to_path),
                mode: CopyFilesMode::parse(&mode),
                from_name_column_width,
                modal_position: modal_position.map(|[x, y]| Vec2::new(x, y)),
                selected_paths: selected_paths
                    .into_iter()
                    .map(std::sync::Arc::from)
                    .collect(),
                auto_select_new,
                background_scan_enabled,
                background_scan_interval_secs,
                from_folder_expansion_overrides: from_folder_expansion_overrides
                    .into_iter()
                    .map(std::sync::Arc::from)
                    .collect(),
                to_folder_expansion_overrides: to_folder_expansion_overrides
                    .into_iter()
                    .map(std::sync::Arc::from)
                    .collect(),
                from_summary_status: from_summary_status
                    .as_deref()
                    .and_then(CopyFilesSummaryStatus::parse),
                last_scan_at,
                scroll_y,
                status_filter: status_filter
                    .as_deref()
                    .and_then(CopyFilesNodeStatus::parse),
                corner_radius,
                header_height,
                row_height,
                row_gap,
                body_padding,
                filter_row_height,
                filter_row_gap,
                scrollbar_width,
                scrollbar_gap,
                open_button_size,
                label_font_size,
                section_font_size,
                icon_size,
            };
            cf.ensure_layout();
            Payload::CopyFiles(cf)
        }
        FilePayload::AsciiArtboard {
            title,
            grid_width,
            grid_height,
            cell_width,
            cell_height,
            content,
            primary_char,
            secondary_char,
            font_size,
            header_height,
            border_width,
            corner_radius,
            theme,
            show_grid,
            layers,
            next_layer_id,
        } => {
            let w = grid_width.clamp(1, AsciiArtboard::MAX_GRID_DIM);
            let h = grid_height.clamp(1, AsciiArtboard::MAX_GRID_DIM);
            let cells = std::sync::Arc::new(AsciiArtboard::from_content(w, h, &content));
            let max_id = layers.iter().map(|l| l.id).max().unwrap_or(0);
            let next_id = next_layer_id.max(max_id.saturating_add(1)).max(1);
            let mut board = AsciiArtboard {
                title: std::sync::Arc::from(title),
                grid_width: w,
                grid_height: h,
                cell_width: cell_width.max(1.0),
                cell_height: cell_height.max(1.0),
                cells,
                primary_char: primary_char.chars().next().unwrap_or('+'),
                secondary_char: secondary_char.chars().next().unwrap_or('.'),
                font_size: font_size
                    .clamp(AsciiArtboard::MIN_FONT_SIZE, AsciiArtboard::MAX_FONT_SIZE),
                header_height: header_height.max(1.0),
                border_width: border_width.max(0.5),
                corner_radius: corner_radius.max(0.0),
                theme,
                show_grid,
                layers,
                next_layer_id: next_id,
            };
            board.recompute_cells();
            Payload::AsciiArtboard(board)
        }
        FilePayload::ComicGrid {
            width,
            height,
            gap,
            fill,
            stroke,
            border_width,
            corner_radius,
            root,
            next_node_id,
        } => {
            let root = comic_node_from_file_with(root, has_asset, used_assets)?;
            let max_id = root.max_node_id();
            Payload::ComicGrid(ComicGrid {
                width: width.max(ComicGrid::MIN_SIZE),
                height: height.max(ComicGrid::MIN_SIZE),
                gap: gap.clamp(0.0, ComicGrid::MAX_GAP),
                fill: fill.into(),
                stroke: stroke.into(),
                border_width: border_width.clamp(0.0, ComicGrid::MAX_BORDER_WIDTH),
                corner_radius: corner_radius.clamp(0.0, ComicGrid::MAX_CORNER_RADIUS),
                root,
                next_node_id: next_node_id.max(max_id + 1),
            })
        }
        FilePayload::Frame {
            width,
            height,
            fill,
            stroke,
            stroke_width,
            corner_radius,
            border_dashed,
            border_dash_length,
            border_dash_gap,
            source,
        } => Payload::Frame(Frame {
            width: width.max(Frame::MIN_EXTENT),
            height: height.max(Frame::MIN_EXTENT),
            fill: fill.into(),
            stroke: stroke.into(),
            stroke_width: stroke_width.clamp(0.0, 255.0),
            corner_radius: corner_radius.clamp(0.0, 512.0),
            border_dashed,
            border_dash_length,
            border_dash_gap,
            source: source.map(|source| crate::data::FrameSource {
                path: source.path,
                frame_key: source.frame_key,
            }),
        }),
        FilePayload::Group {
            width,
            height,
            clip,
        } => {
            let mut group = Group::new(width, height);
            group.clip = clip;
            Payload::Group(group)
        }
        FilePayload::Node {
            kind,
            collapsed,
            params,
            output,
        } => Payload::Node(node_from_serde_parts(&kind, collapsed, params, output)?),
        FilePayload::Flow {
            start,
            end,
            direction,
            label,
            style,
        } => {
            let mut resolve = |raw: &str| crate::io_flow::parse_flow_target_token(raw);
            let start = crate::io_flow::end_from_file(start, &mut resolve)
                .map_err(|_| IoError::Invalid("flow target is not an id token"))?;
            let end = crate::io_flow::end_from_file(end, &mut resolve)
                .map_err(|_| IoError::Invalid("flow target is not an id token"))?;
            Payload::Flow(crate::io_flow::flow_from_parts(
                start, end, direction, label, style,
            ))
        }
        FilePayload::Placeholder {
            width,
            height,
            reason,
            original_kind,
            recovery_path,
        } => Payload::Placeholder(crate::data::Placeholder {
            width: crate::recovery::usable_size(width, crate::data::Placeholder::DEFAULT_WIDTH),
            height: crate::recovery::usable_size(height, crate::data::Placeholder::DEFAULT_HEIGHT),
            reason,
            original_kind,
            recovery_path,
        }),
    };
    Ok(payload)
}

pub(crate) fn non_node_payload_to_parts(payload: &Payload) -> Option<(String, serde_json::Value)> {
    if matches!(payload, Payload::Node(_)) {
        return None;
    }
    let fp = FilePayload::from(payload.clone());
    let mut val = serde_json::to_value(&fp).expect("serialize file payload");
    let obj_map = val.as_object_mut()?;
    let kind = obj_map
        .remove("type")
        .and_then(|v| v.as_str().map(str::to_owned))?;
    Some((kind, serde_json::Value::Object(obj_map.clone())))
}

pub(crate) fn non_node_parts_to_payload(
    kind: &str,
    data: serde_json::Value,
    document: &Document,
) -> Result<Payload, String> {
    let mut obj = match data {
        serde_json::Value::Object(map) => map,
        serde_json::Value::Null => serde_json::Map::new(),
        other => {
            return Err(format!(
                "expected JSON object for payload `{kind}`, got {other}"
            ));
        }
    };
    obj.insert(
        "type".to_string(),
        serde_json::Value::String(kind.to_string()),
    );
    let fp: FilePayload = serde_json::from_value(serde_json::Value::Object(obj))
        .map_err(|e| format!("invalid `{kind}` payload: {e}"))?;
    let mut used_assets = HashSet::new();
    file_payload_into_payload_with(
        fp,
        &mut |aid| document.asset_bytes(aid).is_some(),
        &mut used_assets,
    )
    .map_err(|e| format!("invalid `{kind}` payload: {e}"))
}

pub(crate) fn connection_error(err: crate::DocumentError) -> IoError {
    match err {
        crate::DocumentError::UnknownSocket => IoError::Invalid("unknown socket"),
        crate::DocumentError::IncompatibleSockets => IoError::Invalid("incompatible sockets"),
        crate::DocumentError::InputOccupied => IoError::Invalid("input already connected"),
        crate::DocumentError::ConnectionCycle => IoError::Invalid("connection cycle"),
        crate::DocumentError::DuplicateConnection => IoError::Invalid("duplicate connection id"),
        crate::DocumentError::MissingObject(_) => IoError::Invalid("missing connection object"),
        _ => IoError::Invalid("bad connection"),
    }
}

impl From<Transform2D> for FileTransform {
    fn from(transform: Transform2D) -> Self {
        Self {
            translation: [transform.translation.x, transform.translation.y],
            rotation: transform.rotation,
            scale: [transform.scale.x, transform.scale.y],
        }
    }
}

impl From<FileTransform> for Transform2D {
    fn from(transform: FileTransform) -> Self {
        Self {
            translation: Vec2::new(transform.translation[0], transform.translation[1]),
            rotation: transform.rotation,
            scale: Vec2::new(transform.scale[0], transform.scale[1]),
        }
    }
}

impl From<Payload> for FilePayload {
    fn from(payload: Payload) -> Self {
        match payload {
            Payload::Path(path) => FilePayload::Path {
                subpaths: path
                    .geometry
                    .subpaths
                    .into_iter()
                    .map(FileSubPath::from)
                    .collect(),
                fill_rule: path.geometry.fill_rule,
                corner_radius: path.corner_radius,
                fill: path.fill.map(FilePaint::from),
                stroke: path.stroke.into(),
                stroke_width: path.stroke_width,
                stroke_cap: path.stroke_cap,
                stroke_join: path.stroke_join,
                stroke_miter_limit: path.stroke_miter_limit,
                stroke_align: path.stroke_align,
                border_dashed: path.border_dashed,
                border_dash_length: path.border_dash_length,
                border_dash_gap: path.border_dash_gap,
                url: path.url.as_deref().map(str::to_string),
            },
            Payload::Image(image) => FilePayload::Image {
                asset: image.asset.to_string(),
                width: image.width,
                height: image.height,
                pip_state: image.pip_state.map(FilePipState::from),
                url: image.url.as_deref().map(str::to_string),
                opacity: crate::Image::clamp_opacity(image.opacity),
            },
            Payload::AnimatedImage(anim) => FilePayload::AnimatedImage {
                asset: anim.asset.to_string(),
                width: anim.width,
                height: anim.height,
                url: anim.url.as_deref().map(str::to_string),
                opacity: crate::AnimatedImage::clamp_opacity(anim.opacity),
                playing: anim.playing,
                current_frame: anim.current_frame,
            },
            Payload::Svg(svg) => FilePayload::Svg {
                asset: svg.asset.to_string(),
                width: svg.width,
                height: svg.height,
                color: svg.color.into(),
                preserve_colors: svg.preserve_colors,
                url: svg.url.as_deref().map(str::to_string),
            },
            Payload::Text(text) => FilePayload::Text {
                content: text.content.to_string(),
                width: text.width,
                height: text.height,
                font_family: text.font_family.as_ref().map(|family| family.to_string()),
                font_size: text.font_size,
                line_height: text.line_height,
                letter_spacing: text.letter_spacing,
                kerning: text.kerning,
                color: text.color.into(),
                fill: text.fill.into(),
                stroke: text.stroke.into(),
                stroke_width: text.stroke_width,
                border_dashed: text.border_dashed,
                border_dash_length: text.border_dash_length,
                border_dash_gap: text.border_dash_gap,
                corner_radius: text.corner_radius,
                padding: text.padding,
                weight: text.weight,
                italic: text.italic,
                strikethrough: text.strikethrough,
                align: text.align.as_str().to_string(),
                spans: text
                    .spans
                    .iter()
                    .map(|span| FileTextSpan {
                        start: span.start,
                        end: span.end,
                        color: span.color.map(Into::into),
                        weight: span.weight,
                        italic: span.italic,
                        strikethrough: span.strikethrough,
                    })
                    .collect(),
                url: text.url.as_deref().map(str::to_string),
            },
            Payload::Draw(draw) => FilePayload::Draw {
                size: [draw.size.x, draw.size.y],
                default_stroke: draw.default_stroke.into(),
                default_width: draw.default_width,
                default_dashed: draw.default_dashed,
                default_dash_length: draw.default_dash_length,
                default_dash_gap: draw.default_dash_gap,
                strokes: draw
                    .strokes
                    .into_iter()
                    .map(|s| FileDrawStroke {
                        points: s.points.into_iter().map(|p| [p.x, p.y]).collect(),
                        color: s.color.into(),
                        width: s.width,
                        dashed: s.dashed,
                        dash_length: s.dash_length,
                        dash_gap: s.dash_gap,
                    })
                    .collect(),
            },
            Payload::Flow(flow) => {
                let mut name = |id| Some(crate::io_flow::flow_target_token(id));
                FilePayload::Flow {
                    start: crate::io_flow::end_to_file(&flow.start, Vec2::ZERO, &mut name),
                    end: crate::io_flow::end_to_file(&flow.end, Vec2::ZERO, &mut name),
                    direction: flow.direction(),
                    label: flow.label.as_deref().map(str::to_owned),
                    style: crate::io_flow::style_to_file(&flow),
                }
            }
            Payload::Placeholder(placeholder) => FilePayload::Placeholder {
                width: placeholder.width,
                height: placeholder.height,
                reason: placeholder.reason,
                original_kind: placeholder.original_kind,
                recovery_path: placeholder.recovery_path,
            },
            Payload::Line(line) => FilePayload::Line {
                from: [line.from.x, line.from.y],
                to: [line.to.x, line.to.y],
                stroke: line.stroke.into(),
                stroke_width: line.stroke_width,
                stroke_dashed: line.stroke_dashed,
                stroke_dash_length: line.stroke_dash_length,
                stroke_dash_gap: line.stroke_dash_gap,
                arrow_start: line.arrow_start,
                arrow_end: line.arrow_end,
                arrow_size_ratio: line.arrow_size_ratio,
            },
            Payload::CodeBlock(code) => FilePayload::CodeBlock {
                code: code.code.to_string(),
                asset: None,
                filename: code.filename.to_string(),
                language: code.language.to_string(),
                theme: code.theme,
                font_family: code.font_family.as_ref().map(|family| family.to_string()),
                width: code.width,
                height: code.height,
                font_size: code.font_size,
                line_height: code.line_height,
                padding: code.padding,
                fill: code.fill.into(),
                stroke: code.stroke.into(),
                corner_radius: code.corner_radius,
            },
            Payload::Markdown(md) => FilePayload::Markdown {
                markdown: md.markdown.to_string(),
                asset: None,
                filename: md.filename.to_string(),
                theme: md.theme,
                font_family: md.font_family.as_ref().map(|family| family.to_string()),
                preview: md.preview,
                width: md.width,
                height: md.height,
                font_size: md.font_size,
                line_height: md.line_height,
                padding: md.padding,
                fill: md.fill.into(),
                stroke: md.stroke.into(),
                corner_radius: md.corner_radius,
                text_color: md.text_color.into(),
                muted_color: md.muted_color.into(),
                accent_color: md.accent_color.into(),
            },
            Payload::Bookmark(bm) => FilePayload::Bookmark {
                label: bm.label.to_string(),
                width: bm.width,
                height: bm.height,
                font_size: bm.font_size,
                line_height: bm.line_height,
                padding: bm.padding,
                fill: bm.fill.into(),
                stroke: bm.stroke.into(),
                corner_radius: bm.corner_radius,
                text_color: bm.text_color.into(),
            },
            Payload::ColorPalette(pal) => FilePayload::ColorPalette {
                title: pal.title.to_string(),
                swatches: pal
                    .swatches
                    .iter()
                    .map(|s| FilePaletteSwatch {
                        id: s.id,
                        name: s.name.to_string(),
                        color: s.color.into(),
                    })
                    .collect(),
                next_swatch_id: pal.next_swatch_id,
                width: pal.width,
                height: pal.height,
                padding: pal.padding,
                swatch_gap: pal.swatch_gap,
                swatch_width: pal.swatch_width,
                swatch_height: pal.swatch_height,
                header_height: pal.header_height,
                corner_radius: pal.corner_radius,
                swatch_corner_radius: pal.swatch_corner_radius,
                title_font_size: pal.title_font_size,
                label_font_size: pal.label_font_size,
            },
            Payload::PluginObject(obj) => FilePayload::PluginObject {
                type_id: obj.type_id.clone(),
                plugin_id: obj.plugin_id.clone(),
                plugin_name: obj.plugin_name.clone(),
                title: obj.title.clone(),
                width: obj.width,
                height: obj.height,
                corner_radius: obj.corner_radius,
                content_scale: obj.content_scale,
                param_defs: obj.param_defs.clone(),
                params: obj.params.clone(),
                cached_asset: obj.cached_asset.map(|a| a.to_string()),
                cached_format: obj.cached_format.clone(),
            },
            Payload::TodoList(todo) => FilePayload::TodoList {
                title: todo.title.to_string(),
                tasks: todo
                    .tasks
                    .iter()
                    .map(|t| FileTodoTask {
                        id: t.id,
                        label: t.label.to_string(),
                        detail: t.detail.to_string(),
                        completed: t.completed,
                        expanded: t.expanded,
                    })
                    .collect(),
                next_task_id: todo.next_task_id,
                width: todo.width,
                height: todo.height,
                padding: todo.padding,
                row_gap: todo.row_gap,
                header_height: todo.header_height,
                footer_height: todo.footer_height,
                corner_radius: todo.corner_radius,
                task_corner_radius: todo.task_corner_radius,
                font_size: todo.font_size,
                line_height: todo.line_height,
                task_collapsed_height: todo.task_collapsed_height,
                task_detail_height: todo.task_detail_height,
            },
            Payload::ScheduledTasks(grid) => FilePayload::ScheduledTasks {
                title: grid.title.to_string(),
                tasks: grid
                    .tasks
                    .iter()
                    .map(|t| FileScheduledTask {
                        id: t.id,
                        name: t.name.to_string(),
                        color: t.color.into(),
                        bars: t
                            .bars
                            .iter()
                            .map(|b| FileScheduledBar {
                                id: b.id,
                                name: b.name.to_string(),
                                start: b.start,
                                end: b.end,
                            })
                            .collect(),
                        next_bar_id: t.next_bar_id,
                    })
                    .collect(),
                granularity: grid.granularity.as_str().to_string(),
                view_start: grid.view_start,
                view_end: grid.view_end,
                next_task_id: grid.next_task_id,
                time_zoom: grid.time_zoom,
                scroll_x: grid.scroll_x,
                width: grid.width,
                height: grid.height,
                corner_radius: grid.corner_radius,
                header_height: grid.header_height,
                axis_header_height: grid.axis_header_height,
                footer_height: grid.footer_height,
                row_height: grid.row_height,
                label_col_width: grid.label_col_width,
                scrollbar_height: grid.scrollbar_height,
                title_font_size: grid.title_font_size,
                small_font_size: grid.small_font_size,
            },
            Payload::CopyFiles(cf) => FilePayload::CopyFiles {
                label: cf.label.to_string(),
                width: cf.width,
                height: cf.height,
                from_path: cf.from_path.to_string(),
                to_path: cf.to_path.to_string(),
                mode: cf.mode.as_str().to_string(),
                from_name_column_width: cf.from_name_column_width,
                modal_position: cf.modal_position.map(|p| [p.x, p.y]),
                selected_paths: cf.selected_paths.iter().map(|s| s.to_string()).collect(),
                auto_select_new: cf.auto_select_new,
                background_scan_enabled: cf.background_scan_enabled,
                background_scan_interval_secs: cf.background_scan_interval_secs,
                from_folder_expansion_overrides: cf
                    .from_folder_expansion_overrides
                    .iter()
                    .map(|s| s.to_string())
                    .collect(),
                to_folder_expansion_overrides: cf
                    .to_folder_expansion_overrides
                    .iter()
                    .map(|s| s.to_string())
                    .collect(),
                from_summary_status: cf.from_summary_status.map(|s| s.as_str().to_string()),
                last_scan_at: cf.last_scan_at,
                scroll_y: cf.scroll_y,
                status_filter: cf.status_filter.map(|s| s.as_str().to_string()),
                corner_radius: cf.corner_radius,
                header_height: cf.header_height,
                row_height: cf.row_height,
                row_gap: cf.row_gap,
                body_padding: cf.body_padding,
                filter_row_height: cf.filter_row_height,
                filter_row_gap: cf.filter_row_gap,
                scrollbar_width: cf.scrollbar_width,
                scrollbar_gap: cf.scrollbar_gap,
                open_button_size: cf.open_button_size,
                label_font_size: cf.label_font_size,
                section_font_size: cf.section_font_size,
                icon_size: cf.icon_size,
            },
            Payload::AsciiArtboard(ascii) => FilePayload::AsciiArtboard {
                title: ascii.title.to_string(),
                grid_width: ascii.grid_width,
                grid_height: ascii.grid_height,
                cell_width: ascii.cell_width,
                cell_height: ascii.cell_height,
                content: ascii.content_string(),
                primary_char: ascii.primary_char.to_string(),
                secondary_char: ascii.secondary_char.to_string(),
                font_size: ascii.font_size,
                header_height: ascii.header_height,
                border_width: ascii.border_width,
                corner_radius: ascii.corner_radius,
                theme: ascii.theme,
                show_grid: ascii.show_grid,
                layers: ascii.layers.clone(),
                next_layer_id: ascii.next_layer_id,
            },
            Payload::ComicGrid(grid) => FilePayload::ComicGrid {
                width: grid.width,
                height: grid.height,
                gap: grid.gap,
                fill: grid.fill.into(),
                stroke: grid.stroke.into(),
                border_width: grid.border_width,
                corner_radius: grid.corner_radius,
                root: comic_node_to_file(&grid.root),
                next_node_id: grid.next_node_id,
            },
            Payload::Frame(frame) => FilePayload::Frame {
                width: frame.width,
                height: frame.height,
                fill: frame.fill.into(),
                stroke: frame.stroke.into(),
                stroke_width: frame.stroke_width,
                corner_radius: frame.corner_radius,
                border_dashed: frame.border_dashed,
                border_dash_length: frame.border_dash_length,
                border_dash_gap: frame.border_dash_gap,
                source: frame.source.as_ref().map(|source| FileFrameSource {
                    path: source.path.clone(),
                    frame_key: source.frame_key.clone(),
                }),
            },
            Payload::Group(group) => FilePayload::Group {
                width: group.width,
                height: group.height,
                clip: group.clip,
            },
            Payload::Node(node) => {
                let (kind, collapsed, params, output) = node_to_serde_parts(&node);
                FilePayload::Node {
                    kind,
                    collapsed,
                    params,
                    output,
                }
            }
        }
    }
}

impl From<SubPath> for FileSubPath {
    fn from(subpath: SubPath) -> Self {
        Self {
            points: subpath
                .points
                .into_iter()
                .map(FilePathPoint::from)
                .collect(),
            closed: subpath.closed,
        }
    }
}

impl From<FileSubPath> for SubPath {
    fn from(subpath: FileSubPath) -> Self {
        Self {
            points: subpath.points.into_iter().map(PathAnchor::from).collect(),
            closed: subpath.closed,
        }
    }
}

impl From<PathAnchor> for FilePathPoint {
    fn from(point: PathAnchor) -> Self {
        Self {
            anchor: [point.anchor.x as f32, point.anchor.y as f32],
            handle_in: point
                .handle_in
                .map(|offset| [offset.x as f32, offset.y as f32]),
            handle_out: point
                .handle_out
                .map(|offset| [offset.x as f32, offset.y as f32]),
            kind: point.kind,
        }
    }
}

impl From<FilePathPoint> for PathAnchor {
    fn from(point: FilePathPoint) -> Self {
        Self {
            anchor: duckx_geom::Point::new(f64::from(point.anchor[0]), f64::from(point.anchor[1])),
            handle_in: point
                .handle_in
                .map(|offset| duckx_geom::Vec2::new(f64::from(offset[0]), f64::from(offset[1]))),
            handle_out: point
                .handle_out
                .map(|offset| duckx_geom::Vec2::new(f64::from(offset[0]), f64::from(offset[1]))),
            kind: point.kind,
        }
    }
}

impl From<FileRgba> for Rgba {
    fn from(color: FileRgba) -> Self {
        Self {
            r: color.r,
            g: color.g,
            b: color.b,
            a: color.a,
        }
    }
}

impl From<crate::Paint> for FilePaint {
    fn from(paint: crate::Paint) -> Self {
        match paint {
            crate::Paint::Solid(c) => Self::Solid(FileRgba::from(c)),
            crate::Paint::Linear(g) => {
                let g = g.sanitized();
                Self::Gradient(FileGradient::Linear {
                    start: [g.start.x, g.start.y],
                    end: [g.end.x, g.end.y],
                    stops: g
                        .stops
                        .into_iter()
                        .map(|s| FileGradientStop {
                            offset: s.offset,
                            color: FileRgba::from(s.color),
                        })
                        .collect(),
                    spread: g.spread,
                    transform: g.transform,
                })
            }
            crate::Paint::Radial(g) => {
                let g = g.sanitized();
                let focal = ((g.focal.x - g.center.x).abs() > 1e-6
                    || (g.focal.y - g.center.y).abs() > 1e-6)
                    .then_some([g.focal.x, g.focal.y]);
                Self::Gradient(FileGradient::Radial {
                    center: [g.center.x, g.center.y],
                    radius: g.radius,
                    focal,
                    focal_radius: g.focal_radius,
                    stops: g
                        .stops
                        .into_iter()
                        .map(|s| FileGradientStop {
                            offset: s.offset,
                            color: FileRgba::from(s.color),
                        })
                        .collect(),
                    spread: g.spread,
                    transform: g.transform,
                })
            }
            crate::Paint::Conic(g) => {
                let g = g.sanitized();
                Self::Gradient(FileGradient::Conic {
                    center: [g.center.x, g.center.y],
                    angle: g.angle,
                    stops: g
                        .stops
                        .into_iter()
                        .map(|s| FileGradientStop {
                            offset: s.offset,
                            color: FileRgba::from(s.color),
                        })
                        .collect(),
                    spread: g.spread,
                    transform: g.transform,
                })
            }
            crate::Paint::Diamond(g) => {
                let g = g.sanitized();
                Self::Gradient(FileGradient::Diamond {
                    center: [g.center.x, g.center.y],
                    radius: g.radius,
                    angle: g.angle,
                    stops: g
                        .stops
                        .into_iter()
                        .map(|s| FileGradientStop {
                            offset: s.offset,
                            color: FileRgba::from(s.color),
                        })
                        .collect(),
                    spread: g.spread,
                    transform: g.transform,
                })
            }
            crate::Paint::Freeform(g) => {
                let g = g.sanitized();
                Self::Gradient(FileGradient::Freeform {
                    points: g
                        .points
                        .into_iter()
                        .map(|p| FileFreeformPoint {
                            pos: [p.pos.x, p.pos.y],
                            color: FileRgba::from(p.color),
                            spread: p.spread,
                        })
                        .collect(),
                    falloff: g.falloff,
                    transform: g.transform,
                })
            }
        }
    }
}

impl From<FilePaint> for crate::Paint {
    fn from(paint: FilePaint) -> Self {
        match paint {
            FilePaint::Solid(c) => Self::Solid(Rgba::from(c)).sanitized(),
            FilePaint::Gradient(FileGradient::Linear {
                start,
                end,
                stops,
                spread,
                transform,
            }) => Self::Linear(crate::LinearGradient {
                start: Vec2::new(start[0], start[1]),
                end: Vec2::new(end[0], end[1]),
                stops: stops
                    .into_iter()
                    .map(|s| crate::GradientStop::new(s.offset, Rgba::from(s.color)))
                    .collect(),
                spread,
                transform,
            })
            .sanitized(),
            FilePaint::Gradient(FileGradient::Radial {
                center,
                radius,
                focal,
                focal_radius,
                stops,
                spread,
                transform,
            }) => {
                let center = Vec2::new(center[0], center[1]);
                let focal = focal.map(|f| Vec2::new(f[0], f[1])).unwrap_or(center);
                Self::Radial(crate::RadialGradient {
                    center,
                    radius,
                    focal,
                    focal_radius,
                    stops: stops
                        .into_iter()
                        .map(|s| crate::GradientStop::new(s.offset, Rgba::from(s.color)))
                        .collect(),
                    spread,
                    transform,
                })
                .sanitized()
            }
            FilePaint::Gradient(FileGradient::Conic {
                center,
                angle,
                stops,
                spread,
                transform,
            }) => Self::Conic(crate::ConicGradient {
                center: Vec2::new(center[0], center[1]),
                angle,
                stops: stops
                    .into_iter()
                    .map(|s| crate::GradientStop::new(s.offset, Rgba::from(s.color)))
                    .collect(),
                spread,
                transform,
            })
            .sanitized(),
            FilePaint::Gradient(FileGradient::Diamond {
                center,
                radius,
                angle,
                stops,
                spread,
                transform,
            }) => Self::Diamond(crate::DiamondGradient {
                center: Vec2::new(center[0], center[1]),
                radius,
                angle,
                stops: stops
                    .into_iter()
                    .map(|s| crate::GradientStop::new(s.offset, Rgba::from(s.color)))
                    .collect(),
                spread,
                transform,
            })
            .sanitized(),
            FilePaint::Gradient(FileGradient::Freeform {
                points,
                falloff,
                transform,
            }) => {
                Self::Freeform(crate::FreeformGradient {
                    points: points
                        .into_iter()
                        .map(|p| {
                            crate::FreeformPoint::new(Vec2::new(p.pos[0], p.pos[1]), Rgba::from(p.color))
                                .with_spread(p.spread)
                        })
                        .collect(),
                    falloff,
                    transform,
                })
                .sanitized()
            }
        }
    }
}

impl From<Rgba> for FileRgba {
    fn from(color: Rgba) -> Self {
        Self {
            r: color.r,
            g: color.g,
            b: color.b,
            a: color.a,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{
        ImageInputSource, MathOp, NodeKind, NodeParams, NodePayload, OutputSettings,
        PreviewResolution, Rgba, SocketKey, Text, TextAlign, VectorPath,
    };
    use crate::io_v2::{
        CANVAS_PATH, MANIFEST_PATH, NODES_PATH, WIRES_PATH, build_v2_snapshot, write_v2_to,
    };
    use crate::io_v3::{sanitize_slug, stored_blob_filename};
    use crate::math::Vec2;
    use std::io::{Read, Write};
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipArchive, ZipWriter};

    fn find_by_name(doc: &Document, name: &str) -> ObjectId {
        doc.iter_objects()
            .find(|(_, obj)| obj.name() == name)
            .map(|(id, _)| id)
            .unwrap_or_else(|| panic!("missing object named {name}"))
    }

    fn sample() -> (Document, ObjectId, ObjectId) {
        let mut doc = Document::new();
        let frame = doc
            .add_path(
                "frame",
                VectorPath::rectangle(30.0, 20.0, 0.0),
                Transform2D {
                    translation: Vec2::new(5.0, 6.0),
                    ..Transform2D::IDENTITY
                },
                None,
            )
            .unwrap();
        let image = doc
            .add_image(
                "photo",
                8.0,
                4.0,
                b"same-pixels",
                Transform2D {
                    translation: Vec2::new(40.0, 0.0),
                    ..Transform2D::IDENTITY
                },
                Some(frame),
            )
            .unwrap();
        doc.add_image(
            "photo-copy",
            8.0,
            4.0,
            b"same-pixels",
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();
        (doc, frame, image)
    }

    fn encode_v2_fixture(doc: &Document) -> Vec<u8> {
        let snapshot = build_v2_snapshot(doc, SaveOptions::default());
        let mut cursor = Cursor::new(Vec::new());
        write_v2_to(&snapshot, &mut cursor).unwrap();
        cursor.into_inner()
    }

    #[test]
    fn v3_zip_layout_has_expected_files_and_stable_keys() {
        let (mut doc, _, image) = sample();
        let invert = doc
            .add_node(
                "Invert",
                NodePayload::from_params(NodeParams::Invert { amount: 75.0 }, false),
                Transform2D {
                    translation: Vec2::new(300.0, 40.0),
                    ..Transform2D::IDENTITY
                },
                None,
            )
            .unwrap();
        let output = doc
            .add_node(
                "Final",
                NodePayload::from_params(
                    NodeParams::ImageOutput(OutputSettings {
                        auto_enabled: true,
                        auto_delay_ms: 150,
                        preview: PreviewResolution::LongEdge(128),
                        format: crate::data::OutputImageFormat::Tiff,
                        auto_save_enabled: true,
                        auto_save_path: Some("renders/final.tif".to_string()),
                        file_name: String::new(),
                    }),
                    false,
                ),
                Transform2D {
                    translation: Vec2::new(620.0, 40.0),
                    ..Transform2D::IDENTITY
                },
                None,
            )
            .unwrap();
        doc.connect(image, SocketKey::IMAGE, invert, SocketKey::IMAGE)
            .unwrap();
        doc.connect(invert, SocketKey::IMAGE, output, SocketKey::IMAGE)
            .unwrap();

        let saved = save_duckx(&doc).unwrap();
        let archive = ZipArchive::new(Cursor::new(&saved)).unwrap();
        let names: Vec<String> = archive
            .file_names()
            .map(|n| n.unwrap().to_string())
            .collect();
        assert!(names.contains(&MANIFEST_PATH.to_string()));
        assert!(names.contains(&CANVAS_PATH.to_string()));
        assert!(!names.iter().any(|n| n == "objects.json"));
        assert!(!names.iter().any(|n| n == "objects/_index.json"));
        assert!(
            names
                .iter()
                .any(|n| n.starts_with("objects/") && n.ends_with(".json"))
        );
        assert!(names.contains(&NODES_PATH.to_string()));
        assert!(names.contains(&WIRES_PATH.to_string()));
        assert!(
            names
                .iter()
                .any(|n| n.starts_with("assets/") && n.ends_with(".bin"))
        );

        let image_key = doc.object(image).unwrap().key().to_string();
        let invert_key = doc.object(invert).unwrap().key().to_string();
        let output_key = doc.object(output).unwrap().key().to_string();
        let (_, files) = split_v2_package(&saved);
        let wires_str = String::from_utf8_lossy(
            files
                .iter()
                .find(|(n, _)| n == WIRES_PATH)
                .map(|(_, b)| b.as_slice())
                .unwrap(),
        );
        assert!(wires_str.contains(&format!("{image_key}.image")));
        assert!(wires_str.contains(&format!("{invert_key}.image")));
        assert!(wires_str.contains(&format!("{output_key}.image")));

        let loaded = load_duckx(&saved).unwrap();
        assert_eq!(loaded.object_count(), 5);
        assert_eq!(loaded.connection_count(), 2);
        let l_img = find_by_name(&loaded, "photo");
        let l_inv = find_by_name(&loaded, "Invert");
        let l_out = find_by_name(&loaded, "Final");
        assert_eq!(loaded.object_payload(l_inv), doc.object_payload(invert));
        assert_eq!(loaded.object_payload(l_out), doc.object_payload(output));
        assert_eq!(loaded.upstream_subgraph(l_out), vec![l_img, l_inv, l_out]);
    }

    #[test]
    fn rectangle_and_image_round_trip() {
        let (doc, frame, image) = sample();
        let asset = match doc.object_payload(image).unwrap() {
            Payload::Image(image) => image.asset,
            other => panic!("expected image, got {other:?}"),
        };
        let saved = save_duckx(&doc).unwrap();
        let loaded = load_duckx(&saved).unwrap();
        let l_frame = find_by_name(&loaded, "frame");
        let l_image = find_by_name(&loaded, "photo");
        assert_eq!(loaded.object(l_image).unwrap().parent(), Some(l_frame));
        assert_eq!(
            loaded.object(l_frame).unwrap().transform().translation,
            Vec2::new(5.0, 6.0)
        );
        assert_eq!(loaded.object_payload(l_frame), doc.object_payload(frame));
        assert_eq!(loaded.object_payload(l_image), doc.object_payload(image));
        assert_eq!(&loaded.asset_bytes(asset).unwrap()[..], b"same-pixels");
        assert_eq!(loaded.asset_count(), 1);
        assert_eq!(loaded.hit_test(Vec2::new(10.0, 10.0)), Some(l_frame));
        assert_eq!(loaded.object_count(), 3);
    }

    #[test]
    fn all_node_kinds_and_wires_round_trip() {
        let mut doc = Document::new();
        let v = doc
            .add_node(
                "Val",
                NodePayload::from_params(NodeParams::Value { value: 42.5 }, true),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let m = doc
            .add_node(
                "Math",
                NodePayload::from_params(
                    NodeParams::Math {
                        op: MathOp::Mul,
                        a: 1.0,
                        b: 3.0,
                        c: 0.0,
                        clamp: false,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let lvl = doc
            .add_node(
                "Levels",
                NodePayload::from_params(
                    NodeParams::Levels {
                        in_black: 10.0,
                        in_white: 240.0,
                        gamma: 1.2,
                        out_black: 5.0,
                        out_white: 250.0,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(v, SocketKey::VALUE, m, SocketKey::A).unwrap();
        doc.connect(m, SocketKey::RESULT, lvl, SocketKey::GAMMA)
            .unwrap();
        doc.connect(lvl, SocketKey::IMAGE, out, SocketKey::IMAGE)
            .unwrap();

        let loaded = load_duckx(&save_duckx(&doc).unwrap()).unwrap();
        assert_eq!(
            loaded.object_payload(find_by_name(&loaded, "Val")),
            doc.object_payload(v)
        );
        assert_eq!(
            loaded.object_payload(find_by_name(&loaded, "Math")),
            doc.object_payload(m)
        );
        assert_eq!(
            loaded.object_payload(find_by_name(&loaded, "Levels")),
            doc.object_payload(lvl)
        );
        assert_eq!(
            loaded.object_payload(find_by_name(&loaded, "Out")),
            doc.object_payload(out)
        );
        assert_eq!(loaded.connection_count(), 3);
    }

    #[test]
    fn v2_round_trips_every_node_kind() {
        let mut doc = Document::new();
        let mut ids = Vec::new();
        for (idx, &kind) in NodeKind::ALL.iter().enumerate() {
            let mut payload = NodePayload::new(kind);
            if let NodeParams::Channels {
                ref mut mode,
                ref mut custom_channels,
            } = payload.params
            {
                *mode = crate::ChannelMode::Combine;
                *custom_channels = vec!["Alpha 1".to_string(), "Roughness".to_string()];
            }
            if let NodeParams::VectorXy { ref mut mode, .. } = payload.params {
                *mode = crate::VectorXyMode::Combine;
            }
            if let NodeParams::BlendingEffect { ref mut layers } = payload.params {
                *layers = vec![
                    crate::BlendLayer {
                        name: "Layer 1".to_string(),
                        mode: crate::BlendMode::Multiply,
                        opacity: 80.0,
                        visible: true,
                        collapsed: false,
                    },
                    crate::BlendLayer {
                        name: "Highlights".to_string(),
                        mode: crate::BlendMode::Screen,
                        opacity: 45.0,
                        visible: false,
                        collapsed: true,
                    },
                ];
            }
            let id = doc
                .add_node(
                    format!("Node_{idx}"),
                    payload,
                    Transform2D {
                        translation: Vec2::new(idx as f32 * 260.0, 40.0),
                        ..Transform2D::IDENTITY
                    },
                    None,
                )
                .expect("add node");
            ids.push(id);
        }

        let bytes = save_duckx(&doc).expect("save every node kind");
        let loaded = load_duckx(&bytes).expect("load every node kind");
        assert_eq!(ids.len(), NodeKind::ALL.len());
        for id in ids {
            assert_eq!(loaded.object_payload(id), doc.object_payload(id));
        }
    }

    #[test]
    fn rasterize_v2_round_trips_custom_scale() {
        let mut doc = Document::new();
        doc.add_node(
            "Raster",
            NodePayload::from_params(NodeParams::Rasterize { scale: 2.5 }, false),
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();
        let loaded = load_duckx(&save_duckx(&doc).unwrap()).unwrap();
        assert_eq!(
            loaded.object_payload(find_by_name(&loaded, "Raster")),
            doc.object_payload(find_by_name(&doc, "Raster"))
        );
        match loaded.object_payload(find_by_name(&loaded, "Raster")) {
            Some(crate::Payload::Node(node)) => {
                assert!(matches!(
                    node.params,
                    NodeParams::Rasterize { scale } if (scale - 2.5).abs() < 1e-4
                ));
            }
            other => panic!("expected rasterize node, got {other:?}"),
        }
    }

    #[test]
    fn rasterize_scale_accepts_numbers_and_legacy_labels() {
        let cases = [
            (serde_json::json!({"scale": 9.0}), 9.0),
            (serde_json::json!({"scale": "5"}), 5.0),
            (serde_json::json!({"scale": "x4"}), 4.0),
            (serde_json::json!({"scale": "2.5"}), 2.5),
            (serde_json::json!({"scale": 100.0}), 64.0),
            (serde_json::json!({"scale": "nope"}), 2.0),
            (serde_json::json!({}), 2.0),
        ];
        for (params, expect) in cases {
            let node = crate::io_v2::node_from_serde_parts("rasterize", false, params, None)
                .expect("parse rasterize");
            match node.params {
                NodeParams::Rasterize { scale } => {
                    assert!((scale - expect).abs() < 1e-4, "{scale} != {expect}")
                }
                other => panic!("expected rasterize node, got {other:?}"),
            }
        }
    }

    #[test]
    fn depth_of_field_v2_round_trips_focus_and_size() {
        let mut doc = Document::new();
        doc.add_node(
            "Dof",
            NodePayload::from_params(
                NodeParams::DepthOfField {
                    bokeh: crate::BokehShape::Blades,
                    blades: 6,
                    bokeh_rotation: 15.0,
                    bokeh_roundness: 0.35,
                    focus: 0.2,
                    range: 0.35,
                    size: 12.0,
                    max_size: Some(48.0),
                    lens: crate::LensEffects {
                        catseye: 0.4,
                        astigmatism: 0.0,
                        barndoors: 0.25,
                        axial: 0.5,
                        axial_colors: crate::AxialFringe::GreenPurple,
                        eclipsed: true,
                    },
                },
                false,
            ),
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();
        let bytes = save_duckx(&doc).expect("save depth of field");
        let loaded = load_duckx(&bytes).expect("load depth of field");
        let id = find_by_name(&loaded, "Dof");
        match loaded.object_payload(id) {
            Some(Payload::Node(node)) => match node.params {
                NodeParams::DepthOfField {
                    bokeh,
                    blades,
                    bokeh_rotation,
                    bokeh_roundness,
                    focus,
                    range,
                    size,
                    max_size,
                    lens,
                } => {
                    assert_eq!(bokeh, crate::BokehShape::Blades);
                    assert_eq!(blades, 6);
                    assert!((bokeh_rotation - 15.0).abs() < 1e-5);
                    assert!((bokeh_roundness - 0.35).abs() < 1e-5);
                    assert!((focus - 0.2).abs() < 1e-5);
                    assert!((range - 0.35).abs() < 1e-5);
                    assert!((size - 12.0).abs() < 1e-5);
                    assert_eq!(max_size, Some(48.0));
                    assert!((lens.catseye - 0.4).abs() < 1e-5);
                    assert_eq!(lens.astigmatism, 0.0);
                    assert!((lens.barndoors - 0.25).abs() < 1e-5);
                    assert!((lens.axial - 0.5).abs() < 1e-5);
                    assert_eq!(lens.axial_colors, crate::AxialFringe::GreenPurple);
                    assert!(lens.eclipsed);
                }
                ref other => panic!("expected depth of field params, got {other:?}"),
            },
            other => panic!("expected a node payload, got {other:?}"),
        }
    }

    #[test]
    fn noise_v2_round_trips_every_field_and_its_wires() {
        use crate::{
            NoiseColorMode, NoiseDimension, NoiseFractal, NoiseKind, NoiseMetric, NoiseParams,
            WorleyFeature,
        };

        let mut doc = Document::new();
        let noise = doc
            .add_node(
                "Grain",
                NodePayload::from_params(
                    NodeParams::Noise(NoiseParams {
                        dimension: NoiseDimension::D3,
                        z: 1.25,
                        kind: NoiseKind::Worley,
                        fractal: NoiseFractal::Ridged,
                        seed: 99,
                        scale: 6.5,
                        offset_x: -2.0,
                        offset_y: 3.5,
                        tileable: true,
                        octaves: 6,
                        lacunarity: 3.0,
                        persistence: 0.35,
                        metric: NoiseMetric::Chebyshev,
                        worley_feature: WorleyFeature::F2MinusF1,
                        jitter: 0.4,
                        warp_strength: 0.8,
                        warp_scale: 2.5,
                        contrast: 1.4,
                        brightness: -0.1,
                        invert: true,
                        color_mode: NoiseColorMode::ColorRamp,
                        color_a: [10, 20, 30, 255],
                        color_b: [240, 230, 220, 200],
                        width: 640,
                        height: 480,
                    }),
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let value = doc
            .add_node(
                "SeedSrc",
                NodePayload::from_params(NodeParams::Value { value: 7.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(value, SocketKey::VALUE, noise, SocketKey::SEED)
            .unwrap();

        let loaded = load_duckx(&save_duckx(&doc).unwrap()).unwrap();
        let loaded_noise = find_by_name(&loaded, "Grain");
        let loaded_value = find_by_name(&loaded, "SeedSrc");
        match loaded.object_payload(loaded_noise) {
            Some(Payload::Node(node)) => match node.params {
                NodeParams::Noise(params) => {
                    assert_eq!(params.dimension, NoiseDimension::D3);
                    assert!((params.z - 1.25).abs() < 1e-5);
                    assert_eq!(params.kind, NoiseKind::Worley);
                    assert_eq!(params.fractal, NoiseFractal::Ridged);
                    assert_eq!(params.seed, 99);
                    assert!((params.scale - 6.5).abs() < 1e-5);
                    assert!((params.offset_x - -2.0).abs() < 1e-5);
                    assert!((params.offset_y - 3.5).abs() < 1e-5);
                    assert!(params.tileable);
                    assert_eq!(params.octaves, 6);
                    assert!((params.lacunarity - 3.0).abs() < 1e-5);
                    assert!((params.persistence - 0.35).abs() < 1e-5);
                    assert_eq!(params.metric, NoiseMetric::Chebyshev);
                    assert_eq!(params.worley_feature, WorleyFeature::F2MinusF1);
                    assert!((params.jitter - 0.4).abs() < 1e-5);
                    assert!((params.warp_strength - 0.8).abs() < 1e-5);
                    assert!((params.warp_scale - 2.5).abs() < 1e-5);
                    assert!((params.contrast - 1.4).abs() < 1e-5);
                    assert!((params.brightness - -0.1).abs() < 1e-5);
                    assert!(params.invert);
                    assert_eq!(params.color_mode, NoiseColorMode::ColorRamp);
                    assert_eq!(params.color_a, [10, 20, 30, 255]);
                    assert_eq!(params.color_b, [240, 230, 220, 200]);
                    assert_eq!(params.width, 640);
                    assert_eq!(params.height, 480);
                }
                ref other => panic!("expected noise params, got {other:?}"),
            },
            other => panic!("expected a node payload, got {other:?}"),
        }
        let wires: Vec<_> = loaded.connections_to(loaded_noise);
        assert_eq!(wires.len(), 1);
        assert_eq!(wires[0].1.from_object, loaded_value);
        assert_eq!(wires[0].1.from_socket, SocketKey::VALUE);
        assert_eq!(wires[0].1.to_socket, SocketKey::SEED);
    }

    #[test]
    fn noise_white_gaussian_film_grain_and_rgb_round_trip() {
        use crate::{NoiseColorMode, NoiseKind, NoiseParams};

        for (kind, color_mode) in [
            (NoiseKind::White, NoiseColorMode::Rgb),
            (NoiseKind::Gaussian, NoiseColorMode::Grayscale),
            (NoiseKind::FilmGrain, NoiseColorMode::Grayscale),
            (NoiseKind::FilmGrain, NoiseColorMode::Rgb),
        ] {
            let mut doc = Document::new();
            doc.add_node(
                    "Noise",
                    NodePayload::from_params(
                        NodeParams::Noise(NoiseParams {
                            kind,
                            color_mode,
                            scale: 256.0,
                            ..NoiseParams::default()
                        }),
                        false,
                    ),
                    Transform2D::IDENTITY,
                    None,
                )
                .unwrap();
            let bytes = save_duckx(&doc).unwrap();
            let loaded = load_duckx(&bytes).unwrap();
            let loaded_id = find_by_name(&loaded, "Noise");
            let Payload::Node(node) = loaded.object_payload(loaded_id).unwrap() else {
                panic!("expected node payload");
            };
            let NodeParams::Noise(params) = node.params else {
                panic!("expected noise params");
            };
            assert_eq!(params.kind, kind);
            assert_eq!(params.color_mode, color_mode);
        }
    }

    #[test]
    fn tile_v2_round_trips_every_field_and_its_wires() {
        use crate::TileSizeMode;

        let mut doc = Document::new();
        let tile = doc
            .add_node(
                "Brick",
                NodePayload::from_params(
                    NodeParams::Tile {
                        size_mode: TileSizeMode::KeepSize,
                        columns: 5,
                        rows: 4,
                        mirror_x: true,
                        mirror_y: false,
                        offset_x: 0.5,
                        offset_y: -0.25,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let val = doc
            .add_node(
                "ColsSrc",
                NodePayload::from_params(NodeParams::Value { value: 6.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(val, SocketKey::VALUE, tile, SocketKey::COLUMNS)
            .unwrap();

        let loaded = load_duckx(&save_duckx(&doc).unwrap()).unwrap();
        let loaded_tile = find_by_name(&loaded, "Brick");
        let loaded_val = find_by_name(&loaded, "ColsSrc");
        match loaded.object_payload(loaded_tile) {
            Some(Payload::Node(node)) => assert_eq!(
                node.params,
                NodeParams::Tile {
                    size_mode: TileSizeMode::KeepSize,
                    columns: 5,
                    rows: 4,
                    mirror_x: true,
                    mirror_y: false,
                    offset_x: 0.5,
                    offset_y: -0.25,
                }
            ),
            other => panic!("expected tile node, got {other:?}"),
        }
        let wires: Vec<_> = loaded.connections_to(loaded_tile);
        assert_eq!(wires.len(), 1);
        assert_eq!(wires[0].1.from_object, loaded_val);
        assert_eq!(wires[0].1.to_socket, SocketKey::COLUMNS);
    }

    #[test]
    fn v2_document_without_noise_still_loads() {
        let mut doc = Document::new();
        doc.add_node(
            "OnlyValue",
            NodePayload::from_params(NodeParams::Value { value: 3.5 }, false),
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();
        let loaded = load_duckx(&save_duckx(&doc).unwrap()).expect("older-shaped v2 doc");
        match loaded.object_payload(find_by_name(&loaded, "OnlyValue")) {
            Some(Payload::Node(node)) => match node.params {
                NodeParams::Value { value } => assert!((value - 3.5).abs() < 1e-5),
                ref other => panic!("expected value params, got {other:?}"),
            },
            other => panic!("expected a node payload, got {other:?}"),
        }
    }

    #[test]
    fn depth_of_field_v2_missing_bokeh_is_circle() {
        let parsed: crate::io_v2::V2DepthOfFieldParams =
            serde_json::from_str(r#"{"focus":0.2,"size":12.0}"#).expect("parse depth of field");
        assert_eq!(parsed.bokeh, "circle");
        assert_eq!(parsed.range, 0.0);
        assert_eq!(parsed.max_size, None);
        assert_eq!(parsed.catseye, 0.0);
        assert_eq!(parsed.astigmatism, 0.0);
        assert_eq!(parsed.barndoors, 0.0);
        assert_eq!(parsed.axial, 0.0);
        assert_eq!(parsed.axial_colors, "red-blue");
        assert!(!parsed.eclipsed);
        assert_eq!(parsed.blades, 5);
        assert_eq!(parsed.bokeh_rotation, 0.0);
        assert_eq!(parsed.bokeh_roundness, 0.0);
        let loaded = crate::io_v2::node_from_serde_parts(
            "depth_of_field",
            false,
            serde_json::json!({"focus": 0.2, "size": 12.0}),
            None,
        )
        .expect("load depth of field without blade fields");
        match loaded.params {
            NodeParams::DepthOfField {
                blades,
                bokeh_rotation,
                bokeh_roundness,
                ..
            } => {
                assert_eq!(blades, 5);
                assert_eq!(bokeh_rotation, 0.0);
                assert_eq!(bokeh_roundness, 0.0);
            }
            other => panic!("expected depth of field params, got {other:?}"),
        }
    }

    #[test]
    fn chroma_key_node_and_dual_output_wires_round_trip() {
        let mut doc = Document::new();
        let src = doc
            .add_node(
                "Color",
                NodePayload::new(NodeKind::Color),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let ck = doc
            .add_node(
                "Chroma",
                NodePayload::from_params(
                    NodeParams::ChromaKey {
                        key_r: 12.0,
                        key_g: 180.0,
                        key_b: 240.0,
                        similarity: 33.5,
                        smoothness: 14.0,
                        spill: 75.0,
                        clip_black: 5.0,
                        clip_white: 92.0,
                        choke: -2.5,
                        feather: 3.0,
                        invert_matte: true,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out_rgba = doc
            .add_node(
                "OutRgba",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out_bw = doc
            .add_node(
                "OutBw",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();

        doc.connect(src, SocketKey::IMAGE, ck, SocketKey::IMAGE)
            .unwrap();
        doc.connect(ck, SocketKey::IMAGE, out_rgba, SocketKey::IMAGE)
            .unwrap();
        doc.connect(ck, SocketKey::BW, out_bw, SocketKey::IMAGE)
            .unwrap();

        let loaded = load_duckx(&save_duckx(&doc).unwrap()).unwrap();
        assert_eq!(
            loaded.object_payload(find_by_name(&loaded, "Chroma")),
            doc.object_payload(ck)
        );
        assert_eq!(loaded.connection_count(), 3);
    }

    #[test]
    fn locked_node_frame_and_content_scale_round_trip() {
        let mut doc = Document::new();
        let settings = OutputSettings {
            preview: PreviewResolution::Percent(100),
            ..Default::default()
        };
        let mut locked = NodePayload::from_params(NodeParams::ImageOutput(settings), false);
        locked.set_frame_size(320.0, 280.0);
        locked.scale_metrics(1.5);
        doc.add_node(
            "Locked",
            locked,
            Transform2D {
                translation: Vec2::new(10.0, 20.0),
                ..Transform2D::IDENTITY
            },
            None,
        )
        .unwrap();
        doc.add_node(
            "Plain",
            NodePayload::new(NodeKind::Value),
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();
        let mut width_only = NodePayload::from_params(NodeParams::Invert { amount: 40.0 }, false);
        width_only.set_frame_size(320.0, 180.0);
        doc.add_node("WidthOnly", width_only, Transform2D::IDENTITY, None)
            .unwrap();

        let before_locked = doc.object_payload(find_by_name(&doc, "Locked")).unwrap();
        let before_plain = doc.object_payload(find_by_name(&doc, "Plain")).unwrap();
        let before_width = doc.object_payload(find_by_name(&doc, "WidthOnly")).unwrap();
        let Payload::Node(locked_node) = &before_locked else {
            panic!("locked node");
        };
        assert!((locked_node.width - 320.0).abs() < 1e-3);
        assert!((locked_node.height - 280.0).abs() < 1e-3);
        assert!((locked_node.content_scale - 1.5).abs() < 1e-3);
        assert!(locked_node.width_locked);
        assert!(locked_node.height_locked);
        let Payload::Node(plain_node) = &before_plain else {
            panic!("plain node");
        };
        assert!(plain_node.width_locked);
        assert!(!plain_node.height_locked);
        assert!((plain_node.content_scale - 1.0).abs() < 1e-4);
        assert!((plain_node.width - NodeKind::Value.default_width()).abs() < 1e-3);
        let Payload::Node(width_node) = &before_width else {
            panic!("width-only node");
        };
        let invert_height = NodePayload::computed_height(&width_node.params, width_node.collapsed);
        assert!((invert_height - 104.0).abs() < 1e-3);
        assert!((width_node.width - 320.0).abs() < 1e-3);
        assert!((width_node.height - invert_height).abs() < 1e-3);
        assert!(width_node.width_locked);
        assert!(!width_node.height_locked);

        let loaded = load_duckx(&save_duckx(&doc).unwrap()).unwrap();
        let Payload::Node(loaded_locked) = loaded
            .object_payload(find_by_name(&loaded, "Locked"))
            .unwrap()
        else {
            panic!("loaded locked node");
        };
        assert!((loaded_locked.width - 320.0).abs() < 1e-3);
        assert!((loaded_locked.height - 280.0).abs() < 1e-3);
        assert!((loaded_locked.content_scale - 1.5).abs() < 1e-3);
        assert!(loaded_locked.width_locked);
        assert!(loaded_locked.height_locked);
        assert_eq!(
            loaded_locked.params,
            NodeParams::ImageOutput(OutputSettings {
                preview: PreviewResolution::Percent(100),
                ..OutputSettings::default()
            })
        );

        // Verify legacy v2 output without explicit `format` field infers format from `auto_save.path`.
        let legacy_node = crate::io_v2::node_from_serde_parts(
            "image_output",
            false,
            serde_json::json!({}),
            Some(V2OutputSettings {
                auto: crate::io_v2::V2AutoSettings {
                    enabled: true,
                    delay_ms: 150,
                },
                preview: crate::io_v2::V2PreviewSettings::Percent { value: 50 },
                format: None,
                auto_save: crate::io_v2::V2AutoSaveSettings {
                    enabled: false,
                    path: Some("exports/render.exr".to_string()),
                },
                file_name: String::new(),
            }),
        )
        .unwrap();
        let NodeParams::ImageOutput(legacy_settings) = legacy_node.params else {
            panic!("expected ImageOutput");
        };
        assert_eq!(legacy_settings.format, crate::data::OutputImageFormat::Exr);
        let Payload::Node(loaded_width) = loaded
            .object_payload(find_by_name(&loaded, "WidthOnly"))
            .unwrap()
        else {
            panic!("loaded width-only node");
        };
        assert!((loaded_width.width - 320.0).abs() < 1e-3);
        assert!((loaded_width.height - invert_height).abs() < 1e-3);
        assert!(loaded_width.width_locked);
        assert!(!loaded_width.height_locked);
        assert_eq!(loaded_width.params, NodeParams::Invert { amount: 40.0 });
        let Payload::Node(loaded_plain) = loaded
            .object_payload(find_by_name(&loaded, "Plain"))
            .unwrap()
        else {
            panic!("loaded plain node");
        };
        assert!(loaded_plain.width_locked);
        assert!(!loaded_plain.height_locked);
        assert!((loaded_plain.width - NodeKind::Value.default_width()).abs() < 1e-3);
        assert_eq!(
            loaded.object_payload(find_by_name(&loaded, "Plain")),
            Some(before_plain)
        );
        assert_eq!(
            loaded.object_payload(find_by_name(&loaded, "Locked")),
            Some(before_locked)
        );
        assert_eq!(
            loaded.object_payload(find_by_name(&loaded, "WidthOnly")),
            Some(before_width)
        );
    }

    #[test]
    fn duplicate_image_bytes_are_one_blob() {
        let (doc, _, _) = sample();
        let saved = save_duckx(&doc).unwrap();
        let mut archive = ZipArchive::new(Cursor::new(saved)).unwrap();
        let blobs = (0..archive.len())
            .filter(|index| {
                archive
                    .by_index(*index)
                    .unwrap()
                    .name()
                    .unwrap()
                    .starts_with("assets/")
            })
            .count();
        assert_eq!(blobs, 1);
    }

    #[test]
    fn unknown_json_field_is_tolerated_for_forward_compat() {
        let (doc, _, _) = sample();
        let saved = save_duckx(&doc).unwrap();
        let object_path = split_v2_package(&saved)
            .1
            .into_iter()
            .find(|(name, _)| name.starts_with("objects/") && name.ends_with(".json"))
            .map(|(name, _)| name)
            .expect("object file");
        let edited = rewrite_v2_json(&saved, &object_path, |value| {
            value
                .as_object_mut()
                .unwrap()
                .insert("future".to_string(), serde_json::json!(1));
        });
        assert!(load_duckx(&edited).is_ok());
    }

    #[test]
    fn unknown_zip_entry_is_kept_when_path_is_safe() {
        let (doc, _, _) = sample();
        let saved = save_duckx(&doc).unwrap();
        let (_, mut files) = split_v2_package(&saved);
        files.push(("extra/junk.txt".to_string(), b"hi".to_vec()));
        let edited = pack_v2_package(&files);
        let loaded = load_duckx_package(&edited).unwrap();
        assert!(loaded.document.extra_archive_entries().contains_key("extra/junk.txt"));
    }

    #[test]
    fn asset_hash_mismatch_is_recovered() {
        let (doc, _, _) = sample();
        let saved = save_duckx(&doc).unwrap();
        let (_, mut files) = split_v2_package(&saved);
        for (name, blob) in &mut files {
            if name.starts_with("assets/") {
                *blob = b"tampered".to_vec();
            }
        }
        let edited = pack_v2_package(&files);
        let loaded = load_duckx_package(&edited).unwrap();
        assert!(loaded.recovery.has_abnormalities());
    }

    fn split_v2_package(pkg: &[u8]) -> (Vec<String>, Vec<(String, Vec<u8>)>) {
        let mut archive = ZipArchive::new(Cursor::new(pkg)).unwrap();
        let mut names = Vec::new();
        let mut files = Vec::new();
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).unwrap();
            let name = entry.name().unwrap().to_string();
            let mut buf = Vec::new();
            entry.read_to_end(&mut buf).unwrap();
            names.push(name.clone());
            files.push((name, buf));
        }
        (names, files)
    }

    fn pack_v2_package(files: &[(String, Vec<u8>)]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        let mut zip = ZipWriter::new(&mut cursor);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, bytes) in files {
            zip.start_file(name, options).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        cursor.into_inner()
    }

    fn rewrite_v2_json(
        pkg: &[u8],
        target_entry: &str,
        edit: impl FnOnce(&mut serde_json::Value),
    ) -> Vec<u8> {
        let (_, mut files) = split_v2_package(pkg);
        if let Some((_, blob)) = files.iter_mut().find(|(name, _)| name == target_entry) {
            let mut value: serde_json::Value = serde_json::from_slice(blob).unwrap();
            edit(&mut value);
            *blob = serde_json::to_vec_pretty(&value).unwrap();
        }
        pack_v2_package(&files)
    }

    #[test]
    fn text_draw_line_code_markdown_bookmark_todo_scheduled_ascii_copyfiles_comic_round_trip() {
        let mut doc = Document::new();

        let mut text = Text::new("hello\nสวัสดี");
        text.italic = true;
        text.align = TextAlign::Center;
        text.set_range_color(0..5, Rgba::new(0.9, 0.1, 0.1, 1.0));
        let t_id = doc
            .add_text("note", text, Transform2D::IDENTITY, None)
            .unwrap();

        let (draw, d_t) = Draw::from_stroke(DrawStroke {
            points: vec![Vec2::new(10.0, 20.0), Vec2::new(40.0, 55.0)],
            color: Rgba::new(0.2, 0.4, 0.8, 1.0),
            width: 3.5,
            dashed: true,
            dash_length: 8.0,
            dash_gap: 5.0,
        })
        .unwrap();
        let d_id = doc
            .add_draw(
                "Draw 1",
                draw,
                Transform2D {
                    translation: d_t,
                    ..Transform2D::IDENTITY
                },
                None,
            )
            .unwrap();

        let (line, l_t) =
            Line::from_endpoints(Vec2::new(0.0, 0.0), Vec2::new(80.0, 0.0), Rgba::BLACK, 2.0);
        let l_id = doc
            .add_line(
                "Line 1",
                line,
                Transform2D {
                    translation: l_t,
                    ..Transform2D::IDENTITY
                },
                None,
            )
            .unwrap();

        let c_id = doc
            .add_code_block(
                "Code 1",
                CodeBlock::new("fn hi() {}", "rust", "hi.rs"),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let m_id = doc
            .add_markdown(
                "Markdown 1",
                Markdown::new("# Hi", "hi.md"),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let b_id = doc
            .add_bookmark(
                "Bookmark",
                Bookmark::new("Section", Rgba::BLACK, Rgba::new(1.0, 1.0, 1.0, 1.0)),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let todo_id = doc
            .add_todo_list("Todo", TodoList::new(), Transform2D::IDENTITY, None)
            .unwrap();
        let sched_id = doc
            .add_scheduled_tasks(
                "Schedule",
                ScheduledTasks::new(),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let mut board = AsciiArtboard::new();
        crate::draw_rect(&mut board, 1, 1, 6, 4, crate::AsciiBoxStyle::Double);
        let asc_id = doc
            .add_ascii_artboard("Ascii", board, Transform2D::IDENTITY, None)
            .unwrap();
        let cf_id = doc
            .add_copy_files(
                "Copy",
                CopyFiles::with_label("Copy"),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();

        let loaded = load_duckx(&save_duckx(&doc).unwrap()).unwrap();
        for (orig_id, name) in [
            (t_id, "note"),
            (d_id, "Draw 1"),
            (l_id, "Line 1"),
            (c_id, "Code 1"),
            (m_id, "Markdown 1"),
            (b_id, "Bookmark"),
            (todo_id, "Todo"),
            (sched_id, "Schedule"),
            (asc_id, "Ascii"),
            (cf_id, "Copy"),
        ] {
            let lid = find_by_name(&loaded, name);
            assert_eq!(loaded.object_payload(lid), doc.object_payload(orig_id));
        }
    }

    #[test]
    fn comic_grid_round_trips_with_extensioned_assets() {
        let mut session = crate::Session::new(Vec2::new(800.0, 600.0));
        let crate::OpResult::Done(id) = session.exec(crate::AddObject {
            name: "Comic Grid".into(),
            object: crate::NewObject::ComicGrid(ComicGrid::with_size(500.0, 700.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add comic grid");
        };
        assert!(
            session
                .exec(crate::AssignComicPanelImages {
                    id,
                    assignments: vec![(0, b"\x89PNG\r\n\x1a\npanel-zero".to_vec())],
                })
                .is_done()
        );
        let pkg = save_duckx(session.document()).unwrap();
        let loaded = load_duckx(&pkg).unwrap();
        let lid = find_by_name(&loaded, "Comic Grid");
        assert_eq!(
            loaded.object_payload(lid),
            session.document().object_payload(id)
        );
    }

    #[test]
    fn comic_grid_per_panel_fill_round_trips_and_defaults_none() {
        let mut session = crate::Session::new(Vec2::new(800.0, 600.0));
        let mut grid = ComicGrid::with_size(400.0, 400.0);
        grid.fill = Rgba::new(0.2, 0.8, 0.3, 1.0);
        grid.root
            .split_leaf(0, true, 0.0, 0.5, &mut grid.next_node_id)
            .unwrap();
        let eval = grid.evaluate();
        let left_id = eval.leaves[0].node_id;
        let right_id = eval.leaves[1].node_id;
        let red = Rgba::new(0.9, 0.1, 0.2, 1.0);
        assert!(grid.set_leaf_fill(left_id, Some(red)));
        assert_eq!(grid.leaf_fill(right_id), None);

        let crate::OpResult::Done(id) = session.exec(crate::AddObject {
            name: "Colored Comic".into(),
            object: crate::NewObject::ComicGrid(grid),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add comic grid");
        };

        let pkg = save_duckx(session.document()).unwrap();
        let loaded = load_duckx(&pkg).unwrap();
        let lid = find_by_name(&loaded, "Colored Comic");
        assert_eq!(
            loaded.object_payload(lid),
            session.document().object_payload(id)
        );

        let Payload::ComicGrid(loaded_grid) = loaded.object_payload(lid).unwrap() else {
            panic!("expected comic grid");
        };
        assert_eq!(loaded_grid.leaf_fill(left_id), Some(red));
        assert_eq!(loaded_grid.leaf_fill(right_id), None);
        assert_eq!(loaded_grid.effective_leaf_fill(right_id), loaded_grid.fill);
    }

    #[test]
    fn view_selection_and_meta_round_trip() {
        let (doc, frame, image) = sample();
        let bytes = save_duckx_package(
            &doc,
            SaveOptions {
                view: Some(SavedView {
                    pan: [120.5, -44.25],
                    zoom: 1.75,
                }),
                selection: vec![image, frame, image],
                app_name: Some("duckx-canvas".to_string()),
                app_version: Some("0.4.0".to_string()),
            },
        )
        .unwrap();

        let loaded = load_duckx_package(&bytes).unwrap();
        assert_eq!(loaded.origin, PackageOrigin::V4);
        assert_eq!(
            loaded.view,
            Some(LoadedView::WorldCenter(SavedView {
                pan: [120.5, -44.25],
                zoom: 1.75,
            }))
        );
        let l_image = find_by_name(&loaded.document, "photo");
        let l_frame = find_by_name(&loaded.document, "frame");
        assert_eq!(loaded.selection, vec![l_image, l_frame]);
        let meta = loaded.meta.expect("meta persisted");
        assert_eq!(meta.app_name, "duckx-canvas");
        assert_eq!(meta.app_version, "0.4.0");
        assert!(meta.saved_at_unix > 0);
    }

    #[test]
    fn already_compressed_png_uses_stored_while_json_uses_deflated() {
        let mut doc = Document::new();
        let png_bytes = b"\x89PNG\r\n\x1a\nfake-png-payload".to_vec();
        let asset_id = crate::content_digest(&png_bytes);
        doc.add_image("Photo", 10.0, 10.0, &png_bytes, Transform2D::IDENTITY, None)
            .unwrap();

        let bytes = save_duckx_package(&doc, SaveOptions::default()).unwrap();
        let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
        let manifest_entry = archive.by_name(MANIFEST_PATH).unwrap();
        assert_eq!(manifest_entry.compression(), CompressionMethod::Deflated);
        drop(manifest_entry);
        let filename = stored_blob_filename(&sanitize_slug("Photo"), asset_id, "png");
        let img_entry = archive.by_name(&format!("assets/{filename}")).unwrap();
        assert_eq!(img_entry.compression(), CompressionMethod::Stored);
    }

    #[test]
    fn atomic_write_replaces_existing_file_and_leaves_no_temp_files() {
        let dir = std::env::temp_dir().join(format!("duckx-atomic-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("board.duckx");

        let (doc1, _, _) = sample();
        save_duckx_to_path(&target, &doc1, SaveOptions::default()).unwrap();

        let mut doc2 = Document::new();
        doc2.add_path(
            "updated",
            VectorPath::rectangle(50.0, 40.0, 4.0),
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();
        save_duckx_to_path(&target, &doc2, SaveOptions::default()).unwrap();

        let loaded = load_duckx_path(&target).unwrap();
        assert_eq!(loaded.document.object_count(), 1);
        assert_eq!(
            loaded
                .document
                .object(find_by_name(&loaded.document, "updated"))
                .unwrap()
                .name(),
            "updated"
        );

        let entries: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["board.duckx".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_duckx_package_auto_detects_legacy_v4() {
        let legacy_manifest = r#"{
  "format": "duckx",
  "version": 4,
  "meta": { "saved_at_unix": 100, "app_name": "duckx-canvas", "app_version": "0.3.2" },
  "canvas": { "zoom": 1.5, "pan": { "x": 10.0, "y": -20.0 } },
  "editor": { "next_object_id": 5, "selected_object_ids": [1] },
  "assets": [],
  "objects": [
    {
      "kind": "rectangle",
      "id": 1,
      "name": "Box",
      "transform": { "position": { "x": 0.0, "y": 0.0 }, "rotation_degrees": 0.0, "scale": { "x": 1.0, "y": 1.0 } },
      "size": { "width": 40.0, "height": 20.0 },
      "radius": 0.0
    }
  ]
}"#;
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut cursor);
            let options =
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            zip.start_file("document.json", options).unwrap();
            zip.write_all(legacy_manifest.as_bytes()).unwrap();
            zip.finish().unwrap();
        }
        let loaded = load_duckx_package(&cursor.into_inner()).unwrap();
        assert_eq!(
            loaded.view,
            Some(LoadedView::LegacyScreenPan {
                pan: [10.0, -20.0],
                zoom: 1.5,
            })
        );
        assert_eq!(loaded.selection.len(), 1);
        assert!(matches!(loaded.origin, PackageOrigin::LegacyV4(_)));
    }

    #[test]
    fn v2_svg_round_trip_writes_svg_asset_and_preserves_flags() {
        let mut doc = Document::new();
        let svg_a = br#"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="10"/></svg>"#;
        let svg_b = br#"  <svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32"/></svg>"#;
        let color_a = Rgba::new(0.2, 0.4, 0.8, 1.0);
        let color_b = Rgba::new(0.9, 0.1, 0.3, 0.5);

        let id_a = doc
            .add_svg(
                "badge",
                80.0,
                80.0,
                color_a,
                true,
                svg_a,
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let id_b = doc
            .add_svg(
                "tint-icon",
                48.0,
                48.0,
                color_b,
                false,
                svg_b,
                Transform2D {
                    translation: Vec2::new(120.0, 20.0),
                    rotation: 0.5,
                    scale: Vec2::new(1.5, 1.5),
                },
                None,
            )
            .unwrap();

        let bytes = DuckxSaveSnapshot::capture(&doc, SaveOptions::default())
            .encode_bytes()
            .unwrap();

        let archive = ZipArchive::new(Cursor::new(&bytes)).unwrap();
        let svg_entries: Vec<String> = archive
            .file_names()
            .filter_map(Result::ok)
            .filter(|n| n.starts_with("assets/") && n.ends_with(".svg"))
            .map(|n| n.to_string())
            .collect();
        assert_eq!(svg_entries.len(), 2);

        let loaded = load_duckx_package(&bytes).unwrap();
        assert_eq!(loaded.document.object_count(), 2);
        let loaded_a = find_by_name(&loaded.document, "badge");
        let loaded_b = find_by_name(&loaded.document, "tint-icon");
        assert_eq!(
            loaded.document.object_payload(loaded_a),
            doc.object_payload(id_a)
        );
        assert_eq!(
            loaded.document.object_payload(loaded_b),
            doc.object_payload(id_b)
        );
        let Payload::Svg(pa) = loaded.document.object_payload(loaded_a).unwrap() else {
            panic!("expected svg");
        };
        assert!(pa.preserve_colors);
        assert_eq!(&loaded.document.asset_bytes(pa.asset).unwrap()[..], svg_a);
    }

    #[test]
    fn v2_channels_backward_compat_and_custom_socket_wires_roundtrip() {
        // Legacy v2 channels JSON without `custom_channels` must deserialize cleanly.
        let legacy = crate::io_v2::node_from_serde_parts(
            "channels",
            false,
            serde_json::json!({ "mode": "separate" }),
            None,
        )
        .expect("legacy channels deserialize");
        assert_eq!(
            legacy.params,
            NodeParams::Channels {
                mode: crate::ChannelMode::Separate,
                custom_channels: Vec::new(),
            }
        );

        let mut doc = Document::new();
        let src_rgb = doc
            .add_node(
                "RGBSrc",
                NodePayload::new(NodeKind::Color),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let src_alpha = doc
            .add_node(
                "RoughnessSrc",
                NodePayload::new(NodeKind::Color),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let ch = doc
            .add_node(
                "Channels",
                NodePayload::from_params(
                    NodeParams::Channels {
                        mode: crate::ChannelMode::Combine,
                        custom_channels: vec!["Alpha 1".to_string()],
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(src_rgb, SocketKey::IMAGE, ch, SocketKey::RGB)
            .unwrap();
        doc.connect(src_alpha, SocketKey::IMAGE, ch, SocketKey::CUSTOM_0)
            .unwrap();

        let bytes = save_duckx(&doc).expect("save");
        let loaded = load_duckx(&bytes).expect("load");
        let loaded_ch = find_by_name(&loaded, "Channels");
        assert_eq!(loaded.object_payload(loaded_ch), doc.object_payload(ch));
        assert_eq!(loaded.connection_count(), 2);
        assert!(
            loaded
                .connection_to_input(loaded_ch, SocketKey::RGB)
                .is_some()
        );
        assert!(
            loaded
                .connection_to_input(loaded_ch, SocketKey::CUSTOM_0)
                .is_some()
        );

        assert_eq!(
            crate::io_v2::asset_extension(b"II\x2A\x00\x08\x00\x00\x00"),
            "tif"
        );
        assert_eq!(
            crate::io_v2::asset_extension(b"MM\x00\x2A\x00\x00\x00\x08"),
            "tif"
        );
        assert_eq!(
            crate::io_v2::asset_extension(&[0x76, 0x2F, 0x31, 0x01, 0x02, 0x00, 0x00, 0x00]),
            "exr"
        );
    }

    #[test]
    fn v2_blending_effect_legacy_compat_and_multilayer_wires_roundtrip() {
        let legacy = crate::io_v2::node_from_serde_parts(
            "blending_effect",
            false,
            serde_json::json!({ "mode": "multiply", "opacity": 65.0 }),
            None,
        )
        .expect("legacy blending_effect deserialize");
        assert_eq!(
            legacy.params,
            NodeParams::BlendingEffect {
                layers: vec![
                    crate::BlendLayer::new("Layer 1"),
                    crate::BlendLayer {
                        name: "Layer 2".to_string(),
                        mode: crate::BlendMode::Multiply,
                        opacity: 65.0,
                        visible: true,
                        collapsed: false,
                    },
                ],
            }
        );

        let mut doc = Document::new();
        let l0 = doc
            .add_node(
                "L0",
                NodePayload::new(NodeKind::Color),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let l1 = doc
            .add_node(
                "L1",
                NodePayload::new(NodeKind::Color),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let l2 = doc
            .add_node(
                "L2",
                NodePayload::new(NodeKind::Color),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let mask2 = doc
            .add_node(
                "Mask2",
                NodePayload::new(NodeKind::Value),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let blend = doc
            .add_node(
                "Layers",
                NodePayload::from_params(
                    NodeParams::BlendingEffect {
                        layers: vec![
                            crate::BlendLayer::new("Base"),
                            crate::BlendLayer {
                                name: "Shadow".to_string(),
                                mode: crate::BlendMode::Multiply,
                                opacity: 80.0,
                                visible: true,
                                collapsed: false,
                            },
                            crate::BlendLayer {
                                name: "Highlight".to_string(),
                                mode: crate::BlendMode::Screen,
                                opacity: 50.0,
                                visible: false,
                                collapsed: false,
                            },
                        ],
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(l0, SocketKey::IMAGE, blend, SocketKey::IMAGE_A)
            .unwrap();
        doc.connect(l1, SocketKey::IMAGE, blend, SocketKey::IMAGE_B)
            .unwrap();
        doc.connect(l2, SocketKey::IMAGE, blend, SocketKey::LAYER_2)
            .unwrap();
        doc.connect(mask2, SocketKey::VALUE, blend, SocketKey::OPACITY_2)
            .unwrap();

        let bytes = save_duckx(&doc).expect("save");
        let loaded = load_duckx(&bytes).expect("load");
        let loaded_id = find_by_name(&loaded, "Layers");
        assert_eq!(loaded.object_payload(loaded_id), doc.object_payload(blend));
        assert_eq!(loaded.connection_count(), 4);
    }

    #[test]
    fn v2_extended_blend_modes_round_trip() {
        let mut doc = Document::new();
        let modes = [
            crate::BlendMode::Dissolve,
            crate::BlendMode::LinearDodge,
            crate::BlendMode::SoftLight,
            crate::BlendMode::HardMix,
            crate::BlendMode::Luminosity,
            crate::BlendMode::Reflect,
            crate::BlendMode::Xor,
        ];
        let layers = modes
            .iter()
            .enumerate()
            .map(|(i, &mode)| crate::BlendLayer {
                name: format!("Mode {i}"),
                mode,
                opacity: 75.0,
                visible: true,
                collapsed: false,
            })
            .collect();
        let id = doc
            .add_node(
                "ExtendedLayers",
                NodePayload::from_params(NodeParams::BlendingEffect { layers }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();

        let bytes = save_duckx(&doc).expect("save");
        let loaded = load_duckx(&bytes).expect("load");
        let loaded_id = find_by_name(&loaded, "ExtendedLayers");
        assert_eq!(loaded.object_payload(loaded_id), doc.object_payload(id));
    }

    #[test]
    fn v2_blank_legacy_params_default_the_gradient() {
        let legacy = node_from_serde_parts(
            "blank",
            false,
            serde_json::json!({
                "width": 100.0,
                "height": 50.0,
                "unit": "px",
                "ppi": 72.0,
                "background": "white",
                "r": 1.0,
                "g": 2.0,
                "b": 3.0
            }),
            None,
        )
        .expect("legacy blank");
        let crate::NodeParams::Blank {
            background,
            r,
            gradient,
            ..
        } = legacy.params
        else {
            panic!("blank");
        };
        assert_eq!(background, crate::BlankBackground::White);
        assert_eq!(r, 1.0);
        assert!(gradient.approx_eq(&crate::BlankGradient::default()));

        let mut authored = crate::BlankGradient::default();
        authored.angle = 90.0;
        authored.stops[0].r = 10.0;
        let saved = node_from_serde_parts(
            "blank",
            false,
            serde_json::json!({
                "width": 8.0,
                "height": 8.0,
                "unit": "px",
                "ppi": 72.0,
                "background": "gradient",
                "r": 255.0,
                "g": 255.0,
                "b": 255.0,
                "gradient": {
                    "angle": 90.0,
                    "stops": [
                        { "position": 0.0, "r": 10.0, "g": 255.0, "b": 255.0, "a": 1.0 },
                        { "position": 1.0, "r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0 }
                    ]
                }
            }),
            None,
        )
        .expect("gradient blank");
        let crate::NodeParams::Blank {
            background,
            gradient,
            ..
        } = saved.params
        else {
            panic!("blank");
        };
        assert_eq!(background, crate::BlankBackground::Gradient);
        assert!(gradient.approx_eq(&authored));
    }

    #[test]
    fn image_pip_state_round_trips_in_v2_package() {
        let mut session = crate::Session::new(Vec2::new(800.0, 600.0));
        let crate::OpResult::Done(id) = session.exec(crate::AddObject {
            name: "Ref".into(),
            object: crate::NewObject::Image {
                width: 200.0,
                height: 150.0,
                bytes: b"fake-png".to_vec(),
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add image");
        };
        let expected = PipState {
            position: Vec2::new(320.0, 140.0),
            scale: 1.75,
            opacity: 0.65,
            locked: true,
            flipped_h: true,
        };
        assert!(session.set_image_pip_state(id, Some(expected)));

        let bytes = save_duckx(session.document()).expect("save");
        let loaded = load_duckx(&bytes).expect("load");
        let loaded_id = find_by_name(&loaded, "Ref");
        let Some(Payload::Image(loaded_img)) = loaded.object_payload(loaded_id) else {
            panic!("expected image");
        };
        assert_eq!(loaded_img.pip_state, Some(expected));
    }

    #[test]
    fn image_opacity_round_trips_in_v2_package() {
        let mut session = crate::Session::new(Vec2::new(800.0, 600.0));
        let crate::OpResult::Done(id) = session.exec(crate::AddObject {
            name: "Fade".into(),
            object: crate::NewObject::Image {
                width: 64.0,
                height: 48.0,
                bytes: b"fake-png".to_vec(),
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add image");
        };
        {
            let Some(Payload::Image(mut image)) = session.document().object_payload(id) else {
                panic!("expected image");
            };
            assert!((image.opacity - 1.0).abs() < 1e-6);
            image.opacity = 0.42;
            assert!(
                session
                    .document_mut()
                    .replace_payload(id, Payload::Image(image))
            );
        }

        let bytes = save_duckx(session.document()).expect("save");
        let (_, files) = split_v2_package(&bytes);
        let objects_json = files
            .iter()
            .filter(|(n, _)| n.starts_with("objects/") && n.ends_with(".json"))
            .map(|(_, b)| String::from_utf8_lossy(b).into_owned())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            objects_json.contains("\"opacity\""),
            "non-default opacity must be written"
        );

        let loaded = load_duckx(&bytes).expect("load");
        let loaded_id = find_by_name(&loaded, "Fade");
        let Some(Payload::Image(loaded_img)) = loaded.object_payload(loaded_id) else {
            panic!("expected image");
        };
        assert!((loaded_img.opacity - 0.42).abs() < 1e-6);
    }

    #[test]
    fn embedded_url_round_trips_in_v2_package() {
        let mut session = crate::Session::new(Vec2::new(800.0, 600.0));
        let crate::OpResult::Done(text_id) = session.exec(crate::AddObject {
            name: "LinkText".into(),
            object: crate::NewObject::Text(Text::new("Docs")),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add text");
        };
        let crate::OpResult::Done(shape_id) = session.exec(crate::AddObject {
            name: "LinkRect".into(),
            object: crate::NewObject::Path(VectorPath::rectangle(120.0, 60.0, 8.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add rect");
        };
        let crate::OpResult::Done(image_id) = session.exec(crate::AddObject {
            name: "LinkImg".into(),
            object: crate::NewObject::Image {
                width: 100.0,
                height: 80.0,
                bytes: b"png-bytes".to_vec(),
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add image");
        };
        let crate::OpResult::Done(svg_id) = session.exec(crate::AddObject {
            name: "LinkSvg".into(),
            object: crate::NewObject::Svg {
                width: 48.0,
                height: 48.0,
                color: Rgba::BLACK,
                preserve_colors: false,
                bytes: br#"<svg xmlns="http://www.w3.org/2000/svg"/>"#.to_vec(),
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add svg");
        };

        assert!(
            session
                .exec(crate::SetObjectUrl {
                    id: text_id,
                    url: Some("https://example.com/text".into()),
                })
                .is_done()
        );
        assert!(
            session
                .exec(crate::SetObjectUrl {
                    id: shape_id,
                    url: Some("example.com/shape".into()),
                })
                .is_done()
        );
        assert!(
            session
                .exec(crate::SetObjectUrl {
                    id: image_id,
                    url: Some("https://example.com/image".into()),
                })
                .is_done()
        );
        assert!(
            session
                .exec(crate::SetObjectUrl {
                    id: svg_id,
                    url: Some("mailto:hi@example.com".into()),
                })
                .is_done()
        );

        let bytes = save_duckx(session.document()).expect("save");
        let loaded = load_duckx(&bytes).expect("load");
        assert_eq!(
            loaded
                .object_payload(find_by_name(&loaded, "LinkText"))
                .and_then(|p| p.url().map(str::to_string)),
            Some("https://example.com/text".to_string())
        );
        assert_eq!(
            loaded
                .object_payload(find_by_name(&loaded, "LinkRect"))
                .and_then(|p| p.url().map(str::to_string)),
            Some("example.com/shape".to_string())
        );
        assert_eq!(
            loaded
                .object_payload(find_by_name(&loaded, "LinkImg"))
                .and_then(|p| p.url().map(str::to_string)),
            Some("https://example.com/image".to_string())
        );
        assert_eq!(
            loaded
                .object_payload(find_by_name(&loaded, "LinkSvg"))
                .and_then(|p| p.url().map(str::to_string)),
            Some("mailto:hi@example.com".to_string())
        );
    }

    #[test]
    fn compound_path_with_hole_round_trips_through_duckx_package() {
        let mut doc = Document::new();
        let outer = SubPath::new(
            vec![
                PathAnchor::corner(duckx_geom::Point::new(0.0, 0.0)),
                PathAnchor::corner(duckx_geom::Point::new(80.0, 0.0)),
                PathAnchor::corner(duckx_geom::Point::new(80.0, 80.0)),
                PathAnchor::corner(duckx_geom::Point::new(0.0, 80.0)),
            ],
            true,
        );
        let hole = SubPath::new(
            vec![
                PathAnchor::corner(duckx_geom::Point::new(20.0, 20.0)),
                PathAnchor::corner(duckx_geom::Point::new(20.0, 60.0)),
                PathAnchor::corner(duckx_geom::Point::new(60.0, 60.0)),
                PathAnchor::corner(duckx_geom::Point::new(60.0, 20.0)),
            ],
            true,
        );
        let mut compound =
            VectorPath::from_geometry(PathData::new(vec![outer, hole], FillRule::NonZero));
        compound.stroke_cap = StrokeCap::Round;
        compound.stroke_join = StrokeJoin::Bevel;
        compound.stroke_miter_limit = 8.0;
        compound.stroke_align = StrokeAlign::Inner;
        let id = doc
            .add_path("Donut", compound.clone(), Transform2D::IDENTITY, None)
            .unwrap();

        let bytes = save_duckx(&doc).expect("save");
        let loaded = load_duckx(&bytes).expect("load");
        let Some(Payload::Path(roundtrip)) = loaded.object_payload(find_by_name(&loaded, "Donut"))
        else {
            panic!("expected compound path");
        };
        assert_eq!(roundtrip.contour_count(), 2);
        assert_eq!(roundtrip.fill_rule(), FillRule::NonZero);
        assert_eq!(roundtrip.stroke_cap, StrokeCap::Round);
        assert_eq!(roundtrip.stroke_join, StrokeJoin::Bevel);
        assert_eq!(roundtrip.stroke_miter_limit, 8.0);
        assert_eq!(roundtrip.stroke_align, StrokeAlign::Inner);
        assert_eq!(loaded.hit_test(Vec2::new(40.0, 40.0)), None);
        assert_eq!(
            loaded.hit_test(Vec2::new(10.0, 10.0)),
            Some(find_by_name(&loaded, "Donut"))
        );
        let _ = id;
    }

    #[test]
    fn custom_node_meta_and_extension_entries_round_trip_v2() {
        use crate::data::{
            CustomNodeData, CustomNodeParamDef, CustomParamKind, SocketDef, SocketDir, SocketKey,
            SocketType,
        };

        let mut doc = Document::new();
        doc.set_meta(
            "plugin.demo",
            Some(serde_json::json!({ "version": "1.2.0", "enabled": true })),
        );
        doc.set_extra_archive_entry(
            "extensions/plugin.demo/state.json",
            Some(std::sync::Arc::from(&br#"{"cache_hit":42}"#[..])),
        );

        let rect_id = doc
            .add_path(
                "Target",
                VectorPath::rectangle(40.0, 30.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let rect_key = doc.object(rect_id).unwrap().key().to_string();

        let custom_sock_in = SocketKey::intern("custom_mask").unwrap();
        let custom_sock_out = SocketKey::intern("custom_rgba").unwrap();
        let custom = CustomNodeData {
            type_id: "acme.halftone".to_string(),
            plugin_id: String::new(),
            plugin_name: String::new(),
            title: "Halftone".to_string(),
            schema_version: 2,
            sockets: vec![
                SocketDef {
                    key: custom_sock_in,
                    ty: SocketType::Image,
                    dir: SocketDir::In,
                    multi: false,
                    mask: false,
                    handle_tag: None,
                },
                SocketDef {
                    key: custom_sock_out,
                    ty: SocketType::Image,
                    dir: SocketDir::Out,
                    multi: false,
                    mask: false,
                    handle_tag: None,
                },
            ],
            param_defs: vec![CustomNodeParamDef {
                key: "dot_size".to_string(),
                label: "Dot Size".to_string(),
                kind: CustomParamKind::Float {
                    min: 1.0,
                    max: 64.0,
                    step: 0.5,
                },
                default: serde_json::json!(8.0),
            }],
            params: serde_json::json!({ "dot_size": 12.5 }),
        };
        let node_id = doc
            .add_node(
                "Halftone",
                NodePayload::from_params(NodeParams::Custom(custom), false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let sink_id = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(node_id, custom_sock_out, sink_id, SocketKey::IMAGE)
            .unwrap();

        let bytes = save_duckx(&doc).expect("save v2");
        let loaded = load_duckx(&bytes).expect("load v2");
        assert_eq!(
            loaded.meta_get("plugin.demo"),
            Some(&serde_json::json!({ "version": "1.2.0", "enabled": true }))
        );
        assert_eq!(
            loaded
                .extra_archive_entries()
                .get("extensions/plugin.demo/state.json")
                .map(|b| b.as_ref()),
            Some(&br#"{"cache_hit":42}"#[..])
        );
        assert_eq!(
            loaded.object_by_key(&rect_key),
            Some(find_by_name(&loaded, "Target"))
        );

        let loaded_node = find_by_name(&loaded, "Halftone");
        let Some(Payload::Node(n)) = loaded.object_payload(loaded_node) else {
            panic!("expected custom node");
        };
        match n.params {
            NodeParams::Custom(c) => {
                assert_eq!(c.type_id, "acme.halftone");
                assert_eq!(c.schema_version, 2);
                assert_eq!(c.params["dot_size"], serde_json::json!(12.5));
                assert_eq!(c.sockets.len(), 2);
            }
            other => panic!("expected Custom params, got {other:?}"),
        }
        assert_eq!(loaded.connection_count(), 1);
    }

    #[test]
    fn unknown_plugin_node_round_trips_losslessly() {
        let mut doc = Document::new();
        doc.add_node(
            "Seed",
            NodePayload::new(NodeKind::Value),
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();
        let saved = save_duckx(&doc).unwrap();
        let edited = rewrite_v2_json(&saved, crate::io_v2::NODES_PATH, |value| {
            let arr = value.as_array_mut().unwrap();
            arr.push(serde_json::json!({
                "kind": "plugin:future.ai_upscale",
                "name": "Future Upscale",
                "key": "kfutureupscale0001",
                "position": [100.0, 200.0],
                "params": { "factor": 4, "model": "x4-ultra" }
            }));
        });
        let edited = rewrite_v2_json(&edited, crate::io_v2::CANVAS_PATH, |value| {
            value["order"]
                .as_array_mut()
                .unwrap()
                .push(serde_json::json!("kfutureupscale0001"));
        });
        let edited = rewrite_v2_json(&edited, crate::io_v2::MANIFEST_PATH, |value| {
            value["counts"]["nodes"] = serde_json::json!(2);
        });
        let loaded = load_duckx(&edited).expect("unknown plugin node loads as passthrough");
        let n99 = find_by_name(&loaded, "Future Upscale");
        let Some(Payload::Node(payload)) = loaded.object_payload(n99) else {
            panic!("expected node");
        };
        assert_eq!(payload.kind(), NodeKind::Custom);
        if let NodeParams::Custom(c) = payload.params {
            assert_eq!(c.type_id, "future.ai_upscale");
            assert_eq!(c.params["factor"], serde_json::json!(4));
        } else {
            panic!("expected custom passthrough");
        }
        let resaved = save_duckx(&loaded).expect("resave");
        let reloaded = load_duckx(&resaved).expect("reload");
        assert!(reloaded.objects_by_name("Future Upscale").len() == 1);
        let package = load_duckx_package(&edited).expect("package load");
        assert!(
            !package
                .recovery
                .issues
                .iter()
                .any(|issue| issue.code == "unknown_node_kind"),
            "plugin nodes must not be reported as recovered damage"
        );
    }

    #[test]
    fn create_outline_node_and_text_metrics_round_trip() {
        let mut doc = Document::new();
        let mut text = Text::new("Typography");
        text.align = TextAlign::Justify;
        text.letter_spacing = 3.5;
        text.kerning = false;
        let text_id = doc
            .add_text("Heading", text, Transform2D::IDENTITY, None)
            .unwrap();
        let outline_id = doc
            .add_node(
                "Outliner",
                NodePayload::from_params(
                    NodeParams::CreateOutline {
                        split_by_color: true,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(text_id, SocketKey::TEXT, outline_id, SocketKey::TEXT)
            .unwrap();

        let saved = save_duckx(&doc).expect("save");
        let loaded = load_duckx(&saved).expect("load");
        let loaded_text_id = find_by_name(&loaded, "Heading");
        let Some(Payload::Text(loaded_text)) = loaded.object_payload(loaded_text_id) else {
            panic!("expected text");
        };
        assert_eq!(loaded_text.align, TextAlign::Justify);
        assert!((loaded_text.letter_spacing - 3.5).abs() < 1e-4);
        assert!(!loaded_text.kerning);

        let loaded_node_id = find_by_name(&loaded, "Outliner");
        let Some(Payload::Node(node)) = loaded.object_payload(loaded_node_id) else {
            panic!("expected node");
        };
        assert_eq!(node.kind(), NodeKind::CreateOutline);
        assert_eq!(
            node.params,
            NodeParams::CreateOutline {
                split_by_color: true
            }
        );
        assert_eq!(loaded.connection_count(), 1);
    }

    #[test]
    fn v2_output_preview_cache_roundtrips_and_prunes_on_delete_or_clear() {
        use crate::{AddObject, DeleteObjects, NewObject, OpResult, Session, SetNode};

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(sink_id) = session.exec(AddObject {
            name: "Out".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::ImageOutput)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add sink");
        };

        let png_bytes_1 = b"\x89PNG\r\n\x1a\npreview-one".to_vec();
        let asset_1 = session
            .set_output_preview_bytes(sink_id, &png_bytes_1)
            .expect("attach preview 1");
        assert_eq!(session.document().output_preview(sink_id), Some(asset_1));

        let saved_1 = DuckxSaveSnapshot::capture(session.document(), SaveOptions::default())
            .encode_bytes()
            .expect("encode v2 with preview cache");
        let archive_1 = ZipArchive::new(Cursor::new(&saved_1)).unwrap();
        let cache_entries_1: Vec<String> = archive_1
            .file_names()
            .filter_map(Result::ok)
            .filter(|n| n.starts_with("cache/"))
            .map(|n| n.to_string())
            .collect();
        assert_eq!(cache_entries_1.len(), 1);
        assert!(cache_entries_1[0].ends_with(".png"));

        let loaded_1 = load_duckx_package(&saved_1).expect("reload v2 with preview cache");
        let reloaded_sink = find_by_name(&loaded_1.document, "Out");
        assert_eq!(
            loaded_1.document.output_preview(reloaded_sink),
            Some(asset_1)
        );
        assert_eq!(
            loaded_1
                .document
                .asset_bytes(asset_1)
                .as_deref()
                .map(|b| b.to_vec()),
            Some(png_bytes_1)
        );

        // Undo/redo on the ImageOutput node keeps preview management safe and frees superseded bytes.
        let Payload::Node(mut modified_node) = session.document().object_payload(sink_id).unwrap()
        else {
            panic!();
        };
        modified_node.width = 300.0;
        assert!(
            session
                .exec(SetNode {
                    id: sink_id,
                    node: modified_node,
                    coalesce: false,
                })
                .is_done()
        );
        let png_bytes_2 = b"\x89PNG\r\n\x1a\npreview-two".to_vec();
        let asset_2 = session
            .set_output_preview_bytes(sink_id, &png_bytes_2)
            .expect("attach preview 2");
        assert_ne!(asset_1, asset_2);
        assert!(session.document().asset_bytes(asset_1).is_none());
        assert!(session.undo());
        assert!(session.redo());

        // Deleting the Output Image node must immediately free the preview asset in memory
        // (even while the deleted node stays in Undo history) and exclude it from saved archives.
        session.select_only(sink_id);
        assert!(session.exec(DeleteObjects).is_done());
        assert!(session.document().output_preview(sink_id).is_none());
        assert!(session.document().asset_bytes(asset_2).is_none());

        let saved_after_delete =
            DuckxSaveSnapshot::capture(session.document(), SaveOptions::default())
                .encode_bytes()
                .expect("encode v2 after delete");
        let mut archive_2 = ZipArchive::new(Cursor::new(&saved_after_delete)).unwrap();
        let asset_entries_2: Vec<String> = archive_2
            .file_names()
            .filter_map(Result::ok)
            .filter(|n| n.starts_with("assets/") || n.starts_with("cache/"))
            .map(|n| n.to_string())
            .collect();
        assert!(asset_entries_2.is_empty());
        let manifest_2: serde_json::Value =
            serde_json::from_reader(archive_2.by_name("manifest.json").unwrap()).unwrap();
        assert_eq!(manifest_2["counts"]["assets"], 0);
        assert_eq!(manifest_2["counts"]["cache"], 0);
        assert!(load_duckx_package(&saved_after_delete).is_ok());

        // Clearing preview explicitly also drops all bytes and omits assets on save.
        let OpResult::Done(sink_2) = session.exec(AddObject {
            name: "Out2".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::ImageOutput)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add sink 2");
        };
        let asset_3 = session
            .set_output_preview_bytes(sink_2, b"\x89PNG\r\n\x1a\npreview-three")
            .expect("attach preview 3");
        assert!(session.clear_output_preview(sink_2));
        assert!(session.document().output_preview(sink_2).is_none());
        assert!(session.document().asset_bytes(asset_3).is_none());
        let saved_after_clear =
            DuckxSaveSnapshot::capture(session.document(), SaveOptions::default())
                .encode_bytes()
                .expect("encode v2 after clear");
        let archive_3 = ZipArchive::new(Cursor::new(&saved_after_clear)).unwrap();
        assert!(
            !archive_3
                .file_names()
                .filter_map(Result::ok)
                .any(|n| n.starts_with("assets/") || n.starts_with("cache/"))
        );
    }

    #[test]
    fn v2_image_input_drops_legacy_vector_wire_and_roundtrips_width_height_name() {
        let mut doc = Document::new();
        let img_in = doc
            .add_node(
                "ImgIn",
                NodePayload::from_params(
                    NodeParams::ImageInput {
                        source: "hero.png".to_string(),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let _vec_xy = doc
            .add_node(
                "VecSep",
                NodePayload::new(NodeKind::VectorXy),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out_w = doc
            .add_node(
                "OutW",
                NodePayload::new(NodeKind::Output),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let math_h = doc
            .add_node(
                "MathH",
                NodePayload::new(NodeKind::Math),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let outline_n = doc
            .add_node(
                "OutlineN",
                NodePayload::new(NodeKind::CreateOutline),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();

        doc.connect(img_in, SocketKey::WIDTH, out_w, SocketKey::INPUT)
            .unwrap();
        doc.connect(img_in, SocketKey::HEIGHT, math_h, SocketKey::A)
            .unwrap();
        doc.connect(img_in, SocketKey::NAME, outline_n, SocketKey::TEXT)
            .unwrap();

        let saved = DuckxSaveSnapshot::capture(&doc, SaveOptions::default())
            .encode_bytes()
            .expect("encode v2");

        // Inject a legacy `ImgIn.vector -> VecSep.vector` wire and verify loading drops it
        // cleanly while keeping the new `width`, `height`, and `name` wires intact.
        let mut archive = ZipArchive::new(Cursor::new(&saved)).unwrap();
        let nodes_json: serde_json::Value =
            serde_json::from_reader(archive.by_name(NODES_PATH).unwrap()).unwrap();
        let nodes = nodes_json.as_array().unwrap();
        let img_in_str_id = nodes.iter().find(|n| n["name"] == "ImgIn").unwrap()["key"]
            .as_str()
            .unwrap()
            .to_string();
        let vec_xy_str_id = nodes.iter().find(|n| n["name"] == "VecSep").unwrap()["key"]
            .as_str()
            .unwrap()
            .to_string();

        let mut wires_json: serde_json::Value =
            serde_json::from_reader(archive.by_name(WIRES_PATH).unwrap()).unwrap();
        wires_json.as_array_mut().unwrap().push(serde_json::json!({
            "id": "w_legacy_image_input_vector",
            "from": format!("{img_in_str_id}.vector"),
            "to": format!("{vec_xy_str_id}.vector"),
        }));
        let mut manifest_json: serde_json::Value =
            serde_json::from_reader(archive.by_name(MANIFEST_PATH).unwrap()).unwrap();
        manifest_json["counts"]["wires"] = serde_json::json!(wires_json.as_array().unwrap().len());

        let mut patched_cursor = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut patched_cursor);
            let options =
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            for i in 0..archive.len() {
                let mut entry = archive.by_index(i).unwrap();
                let name = entry.name().unwrap().to_string();
                zip.start_file(&name, options).unwrap();
                if name == WIRES_PATH {
                    zip.write_all(&serde_json::to_vec(&wires_json).unwrap())
                        .unwrap();
                } else if name == MANIFEST_PATH {
                    zip.write_all(&serde_json::to_vec(&manifest_json).unwrap())
                        .unwrap();
                } else {
                    let mut buf = Vec::new();
                    entry.read_to_end(&mut buf).unwrap();
                    zip.write_all(&buf).unwrap();
                }
            }
            zip.finish().unwrap();
        }

        let loaded = load_duckx_package(&patched_cursor.into_inner()).expect("load legacy v2");
        let loaded_doc = &loaded.document;
        let l_img_in = find_by_name(loaded_doc, "ImgIn");
        let l_vec_xy = find_by_name(loaded_doc, "VecSep");
        let l_out_w = find_by_name(loaded_doc, "OutW");
        let l_math_h = find_by_name(loaded_doc, "MathH");
        let l_outline_n = find_by_name(loaded_doc, "OutlineN");

        assert!(
            loaded_doc
                .connection_to_input(l_vec_xy, SocketKey::VECTOR)
                .is_none(),
            "obsolete ImageInput.vector wire should be dropped on load"
        );
        assert_eq!(
            loaded_doc
                .connection_to_input(l_out_w, SocketKey::INPUT)
                .map(|(_, c)| (c.from_object, c.from_socket)),
            Some((l_img_in, SocketKey::WIDTH))
        );
        assert_eq!(
            loaded_doc
                .connection_to_input(l_math_h, SocketKey::A)
                .map(|(_, c)| (c.from_object, c.from_socket)),
            Some((l_img_in, SocketKey::HEIGHT))
        );
        assert_eq!(
            loaded_doc
                .connection_to_input(l_outline_n, SocketKey::TEXT)
                .map(|(_, c)| (c.from_object, c.from_socket)),
            Some((l_img_in, SocketKey::NAME))
        );
    }

    #[test]
    fn color_and_color_ramp_nodes_round_trip() {
        use crate::{
            ColorRampColorMode, ColorRampHueInterpolation, ColorRampInterpolation, ColorRampParams,
            ColorRampStop,
        };
        let mut doc = Document::new();
        let color = doc
            .add_node(
                "MyColor",
                NodePayload::from_params(
                    NodeParams::Color {
                        r: 0.1,
                        g: 0.4,
                        b: 0.9,
                        a: 0.6,
                        is_gradient: true,
                        gradient: crate::BlankGradient {
                            angle: 90.0,
                            stops: vec![
                                crate::BlankGradientStop::new(0.0, 255.0, 0.0, 0.0, 1.0),
                                crate::BlankGradientStop::new(1.0, 0.0, 0.0, 255.0, 0.5),
                            ],
                        },
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let ramp_params = ColorRampParams {
            color_mode: ColorRampColorMode::Hsv,
            interpolation: ColorRampInterpolation::Ease,
            hue_interpolation: ColorRampHueInterpolation::Far,
            factor: 0.35,
            stops: vec![
                ColorRampStop::new(0.0, 1.0, 0.0, 0.0, 1.0),
                ColorRampStop::new(0.5, 0.0, 1.0, 0.0, 0.5),
                ColorRampStop::new(1.0, 0.0, 0.0, 1.0, 1.0),
            ],
        };
        let ramp = doc
            .add_node(
                "MyRamp",
                NodePayload::from_params(NodeParams::ColorRamp(ramp_params.clone()), false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let loaded = load_duckx(&save_duckx(&doc).unwrap()).unwrap();
        assert_eq!(
            loaded.object_payload(find_by_name(&loaded, "MyColor")),
            doc.object_payload(color)
        );
        assert_eq!(
            loaded.object_payload(find_by_name(&loaded, "MyRamp")),
            doc.object_payload(ramp)
        );
    }

    #[test]
    fn v3_round_trip_preserves_objects_nodes_and_keys() {
        let (doc, frame, image) = sample();
        let frame_key = doc.object(frame).unwrap().key().to_string();
        let image_key = doc.object(image).unwrap().key().to_string();
        let saved = save_duckx(&doc).unwrap();
        let loaded = load_duckx_package(&saved).unwrap();
        assert_eq!(loaded.origin, PackageOrigin::V4);
        assert_eq!(
            loaded.document.object_by_key(&frame_key).map(|id| loaded
                .document
                .object(id)
                .unwrap()
                .name()
                .to_string()),
            Some("frame".to_string())
        );
        assert_eq!(
            loaded.document.object_by_key(&image_key).map(|id| loaded
                .document
                .object(id)
                .unwrap()
                .name()
                .to_string()),
            Some("photo".to_string())
        );
        let manifest: serde_json::Value = {
            let mut archive = ZipArchive::new(Cursor::new(&saved)).unwrap();
            serde_json::from_reader(archive.by_name("manifest.json").unwrap()).unwrap()
        };
        assert_eq!(manifest["version"], 4);
        assert_eq!(manifest["format"], "duckx");
    }

    #[test]
    fn opening_v2_file_loads_without_rewriting_and_save_writes_v3() {
        let (doc, _, _) = sample();
        let v2 = encode_v2_fixture(&doc);
        let dir = std::env::temp_dir().join(format!("duckx-v2-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("board.duckx");
        std::fs::write(&path, &v2).unwrap();

        let loaded = load_duckx_path(&path).unwrap();
        assert_eq!(loaded.origin, PackageOrigin::V2);
        assert_eq!(loaded.document.object_count(), 3);
        assert_eq!(std::fs::read(&path).unwrap(), v2);

        save_duckx_to_path(&path, &loaded.document, SaveOptions::default()).unwrap();
        let saved = std::fs::read(&path).unwrap();
        let reloaded = load_duckx_package(&saved).unwrap();
        assert_eq!(reloaded.origin, PackageOrigin::V4);
        let mut archive = ZipArchive::new(Cursor::new(&saved)).unwrap();
        let manifest: serde_json::Value =
            serde_json::from_reader(archive.by_name("manifest.json").unwrap()).unwrap();
        assert_eq!(manifest["version"], 4);

        let save_as = dir.join("copy.duckx");
        std::fs::write(&path, &v2).unwrap();
        let loaded_again = load_duckx_path(&path).unwrap();
        save_duckx_to_path(&save_as, &loaded_again.document, SaveOptions::default()).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), v2);
        assert_eq!(
            load_duckx_package(&std::fs::read(&save_as).unwrap())
                .unwrap()
                .origin,
            PackageOrigin::V4
        );
    }

    #[test]
    fn grouped_children_are_packed_into_the_parent_file() {
        let mut doc = Document::new();
        let group = doc
            .add_group(
                "Cards",
                crate::data::Group::new(80.0, 40.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let child = doc
            .add_path(
                "Inner",
                VectorPath::rectangle(10.0, 10.0, 0.0),
                Transform2D::IDENTITY,
                Some(group),
            )
            .unwrap();
        let group_key = doc.object(group).unwrap().key().to_string();
        let child_key = doc.object(child).unwrap().key().to_string();
        let saved = save_duckx(&doc).unwrap();
        let (_, files) = split_v2_package(&saved);
        let object_files: Vec<_> = files
            .iter()
            .filter(|(name, _)| name.starts_with("objects/") && name.ends_with(".json"))
            .collect();
        assert_eq!(object_files.len(), 1);
        assert!(object_files[0].0.contains(&group_key));
        assert!(!object_files[0].0.contains(&child_key));
        let packed: serde_json::Value = serde_json::from_slice(&object_files[0].1).unwrap();
        assert_eq!(packed["children"].as_array().unwrap().len(), 1);
        assert_eq!(packed["children"][0]["key"], child_key);
        let canvas: serde_json::Value = serde_json::from_slice(
            &files
                .iter()
                .find(|(name, _)| name == CANVAS_PATH)
                .unwrap()
                .1,
        )
        .unwrap();
        let order = canvas["order"].as_array().unwrap();
        assert_eq!(order.len(), 1);
        assert_eq!(order[0], group_key);

        let loaded = load_duckx(&saved).unwrap();
        let loaded_child = loaded.object_by_key(&child_key).unwrap();
        let loaded_group = loaded.object_by_key(&group_key).unwrap();
        assert_eq!(
            loaded.object(loaded_child).unwrap().parent(),
            Some(loaded_group)
        );
    }

    #[test]
    fn multilingual_asset_slugs_keep_original_names() {
        let mut doc = Document::new();
        doc.add_image(
            "ภาพปก.png",
            8.0,
            4.0,
            b"thai-bytes",
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();
        doc.add_image(
            "表紙.jpg",
            8.0,
            4.0,
            b"jp-bytes",
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();
        let saved = save_duckx(&doc).unwrap();
        let archive = ZipArchive::new(Cursor::new(&saved)).unwrap();
        let names: Vec<String> = archive
            .file_names()
            .map(|n| n.unwrap().to_string())
            .collect();
        assert!(names.iter().any(|n| n.contains("ภาพปก")));
        assert!(names.iter().any(|n| n.contains("表紙")));
        let loaded = load_duckx(&saved).unwrap();
        let thai = find_by_name(&loaded, "ภาพปก.png");
        assert_eq!(loaded.object(thai).unwrap().original_name(), "ภาพปก.png");
    }

    #[test]
    fn identical_asset_bytes_dedup_but_keep_separate_original_names() {
        let mut doc = Document::new();
        doc.add_image(
            "alpha.png",
            8.0,
            4.0,
            b"shared-bytes",
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();
        doc.add_image(
            "beta.png",
            8.0,
            4.0,
            b"shared-bytes",
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();
        let saved = save_duckx(&doc).unwrap();
        let mut archive = ZipArchive::new(Cursor::new(&saved)).unwrap();
        let blobs = (0..archive.len())
            .filter(|index| {
                archive
                    .by_index(*index)
                    .unwrap()
                    .name()
                    .unwrap()
                    .starts_with("assets/")
            })
            .count();
        assert_eq!(blobs, 1);
        let loaded = load_duckx(&saved).unwrap();
        let alpha = find_by_name(&loaded, "alpha.png");
        let beta = find_by_name(&loaded, "beta.png");
        assert_eq!(loaded.object(alpha).unwrap().original_name(), "alpha.png");
        assert_eq!(loaded.object(beta).unwrap().original_name(), "beta.png");
        let Payload::Image(a) = loaded.object_payload(alpha).unwrap() else {
            panic!("alpha");
        };
        let Payload::Image(b) = loaded.object_payload(beta).unwrap() else {
            panic!("beta");
        };
        assert_eq!(a.asset, b.asset);
    }

    #[test]
    fn every_asset_is_zip_stored_including_uncompressed_bytes() {
        let mut doc = Document::new();
        doc.add_image(
            "raw.bin",
            4.0,
            4.0,
            b"not-a-compressed-image",
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();
        let saved = save_duckx(&doc).unwrap();
        let mut archive = ZipArchive::new(Cursor::new(saved)).unwrap();
        for index in 0..archive.len() {
            let entry = archive.by_index(index).unwrap();
            let name = entry.name().unwrap().to_string();
            if name.starts_with("assets/") || name.starts_with("cache/") {
                assert_eq!(entry.compression(), CompressionMethod::Stored, "{name}");
            }
            if name.ends_with(".json") {
                assert_eq!(entry.compression(), CompressionMethod::Deflated, "{name}");
            }
        }
    }

    #[test]
    fn preview_cache_goes_to_cache_until_output_is_wired_to_an_image() {
        let mut doc = Document::new();
        let sink = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let preview = b"\x89PNG\r\n\x1a\npreview-cache".to_vec();
        doc.set_output_preview_bytes(sink, &preview).unwrap();
        let saved = save_duckx(&doc).unwrap();
        let names: Vec<String> = ZipArchive::new(Cursor::new(&saved))
            .unwrap()
            .file_names()
            .map(|n| n.unwrap().to_string())
            .collect();
        assert!(names.iter().any(|n| n.starts_with("cache/")));
        assert!(!names.iter().any(|n| n.starts_with("assets/")));

        let (_, mut files) = split_v2_package(&saved);
        files.retain(|(name, _)| !name.starts_with("cache/"));
        let without_cache = pack_v2_package(&files);
        let loaded_missing = load_duckx(&without_cache).expect("missing cache still loads");
        let loaded_sink = find_by_name(&loaded_missing, "Out");
        assert!(loaded_missing.output_preview(loaded_sink).is_none());

        let image = doc
            .add_image("Placed", 8.0, 4.0, &preview, Transform2D::IDENTITY, None)
            .unwrap();
        doc.connect(sink, SocketKey::IMAGE, image, SocketKey::IMAGE)
            .unwrap();
        let saved_connected = save_duckx(&doc).unwrap();
        let connected_names: Vec<String> = ZipArchive::new(Cursor::new(&saved_connected))
            .unwrap()
            .file_names()
            .map(|n| n.unwrap().to_string())
            .collect();
        assert!(connected_names.iter().any(|n| n.starts_with("assets/")));
        assert!(!connected_names.iter().any(|n| n.starts_with("cache/")));
        let loaded_connected = load_duckx(&saved_connected).unwrap();
        assert_eq!(loaded_connected.connection_count(), 1);
    }

    #[test]
    fn v3_canvas_order_controls_top_level_stacking_without_z() {
        let mut doc = Document::new();
        let back = doc
            .add_path(
                "Back",
                VectorPath::rectangle(10.0, 10.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let front = doc
            .add_path(
                "Front",
                VectorPath::rectangle(12.0, 12.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let back_key = doc.object(back).unwrap().key().to_string();
        let front_key = doc.object(front).unwrap().key().to_string();
        let saved = save_duckx(&doc).unwrap();
        let edited = rewrite_v2_json(&saved, CANVAS_PATH, |value| {
            value["order"] = serde_json::json!([front_key, back_key]);
        });
        let loaded = load_duckx(&edited).unwrap();
        let names: Vec<_> = loaded
            .stack_order()
            .into_iter()
            .map(|id| loaded.object(id).unwrap().name().to_string())
            .collect();
        assert_eq!(names, vec!["Front".to_string(), "Back".to_string()]);
        let loaded_front = find_by_name(&loaded, "Front");
        let loaded_back = find_by_name(&loaded, "Back");
        assert!(
            loaded.object(loaded_front).unwrap().z_index()
                < loaded.object(loaded_back).unwrap().z_index()
        );
    }

    #[test]
    fn image_input_canvas_source_round_trips_through_stable_key() {
        let mut doc = Document::new();
        let photo = doc
            .add_image("Hero", 8.0, 4.0, b"hero-bytes", Transform2D::IDENTITY, None)
            .unwrap();
        let photo_key = doc.object(photo).unwrap().key().to_string();
        doc.add_node(
            "Input",
            NodePayload::from_params(
                NodeParams::ImageInput {
                    source: ImageInputSource::format_canvas(photo.index(), photo.generation()),
                },
                false,
            ),
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();

        let saved = save_duckx(&doc).unwrap();
        let (_, files) = split_v2_package(&saved);
        let nodes_json =
            String::from_utf8_lossy(&files.iter().find(|(name, _)| name == NODES_PATH).unwrap().1)
                .into_owned();
        assert!(nodes_json.contains(&format!("key:{photo_key}")));
        assert!(!nodes_json.contains("canvas:"));

        let loaded = load_duckx(&saved).unwrap();
        let loaded_photo = find_by_name(&loaded, "Hero");
        let loaded_input = find_by_name(&loaded, "Input");
        let Some(Payload::Node(node)) = loaded.object_payload(loaded_input) else {
            panic!("expected image input");
        };
        let NodeParams::ImageInput { source } = node.params else {
            panic!("expected image input params");
        };
        assert_eq!(
            source,
            ImageInputSource::format_canvas(loaded_photo.index(), loaded_photo.generation())
        );

        let v2 = encode_v2_fixture(&doc);
        let loaded_v2 = load_duckx_package(&v2).unwrap();
        assert_eq!(loaded_v2.origin, PackageOrigin::V2);
        let v2_photo = find_by_name(&loaded_v2.document, "Hero");
        let v2_input = find_by_name(&loaded_v2.document, "Input");
        let Some(Payload::Node(v2_node)) = loaded_v2.document.object_payload(v2_input) else {
            panic!("expected v2 image input");
        };
        let NodeParams::ImageInput { source: v2_source } = v2_node.params else {
            panic!("expected v2 image input params");
        };
        assert_eq!(
            v2_source,
            ImageInputSource::format_canvas(v2_photo.index(), v2_photo.generation())
        );
        let resaved = save_duckx(&loaded_v2.document).unwrap();
        let reloaded = load_duckx(&resaved).unwrap();
        let re_photo = find_by_name(&reloaded, "Hero");
        let re_input = find_by_name(&reloaded, "Input");
        let Some(Payload::Node(re_node)) = reloaded.object_payload(re_input) else {
            panic!("expected resaved image input");
        };
        let NodeParams::ImageInput { source: re_source } = re_node.params else {
            panic!("expected resaved image input params");
        };
        assert_eq!(
            re_source,
            ImageInputSource::format_canvas(re_photo.index(), re_photo.generation())
        );
    }

    #[test]
    fn v3_group_keeps_interleaved_object_and_node_order() {
        let mut doc = Document::new();
        let group = doc
            .add_group(
                "Cards",
                crate::data::Group::new(80.0, 40.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.add_path(
            "Back",
            VectorPath::rectangle(10.0, 10.0, 0.0),
            Transform2D::IDENTITY,
            Some(group),
        )
        .unwrap();
        doc.add_node(
            "Mid",
            NodePayload::new(NodeKind::Value),
            Transform2D::IDENTITY,
            Some(group),
        )
        .unwrap();
        doc.add_path(
            "Front",
            VectorPath::rectangle(12.0, 12.0, 0.0),
            Transform2D::IDENTITY,
            Some(group),
        )
        .unwrap();

        let loaded = load_duckx(&save_duckx(&doc).unwrap()).unwrap();
        let loaded_group = find_by_name(&loaded, "Cards");
        let names: Vec<_> = loaded
            .stack_order()
            .into_iter()
            .filter(|id| loaded.object(*id).unwrap().parent() == Some(loaded_group))
            .map(|id| loaded.object(id).unwrap().name().to_string())
            .collect();
        assert_eq!(
            names,
            vec!["Back".to_string(), "Mid".to_string(), "Front".to_string()]
        );
    }

    #[test]
    fn image_input_filesystem_path_is_not_rewritten_when_it_equals_an_object_key() {
        let mut doc = Document::new();
        let photo = doc
            .add_image("Hero", 8.0, 4.0, b"hero-bytes", Transform2D::IDENTITY, None)
            .unwrap();
        let photo_key = doc.object(photo).unwrap().key().to_string();
        doc.add_node(
            "PathInput",
            NodePayload::from_params(
                NodeParams::ImageInput {
                    source: photo_key.clone(),
                },
                false,
            ),
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();
        doc.add_node(
            "FileInput",
            NodePayload::from_params(
                NodeParams::ImageInput {
                    source: "hero.png".to_string(),
                },
                false,
            ),
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();

        let loaded = load_duckx(&save_duckx(&doc).unwrap()).unwrap();
        let path_input = find_by_name(&loaded, "PathInput");
        let file_input = find_by_name(&loaded, "FileInput");
        let Some(Payload::Node(path_node)) = loaded.object_payload(path_input) else {
            panic!("expected path input");
        };
        let Some(Payload::Node(file_node)) = loaded.object_payload(file_input) else {
            panic!("expected file input");
        };
        let NodeParams::ImageInput {
            source: path_source,
        } = path_node.params
        else {
            panic!("expected path input params");
        };
        let NodeParams::ImageInput {
            source: file_source,
        } = file_node.params
        else {
            panic!("expected file input params");
        };
        assert_eq!(path_source, photo_key);
        assert_eq!(
            ImageInputSource::parse(&path_source),
            ImageInputSource::Path(photo_key)
        );
        assert_eq!(file_source, "hero.png");
    }

    #[test]
    fn malformed_multibyte_asset_name_is_rejected_without_panic() {
        let mut doc = Document::new();
        doc.add_image(
            "ภาพปก.png",
            8.0,
            4.0,
            b"thai-bytes",
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();
        let saved = save_duckx(&doc).unwrap();
        let (_, mut files) = split_v2_package(&saved);
        for (name, _) in &mut files {
            if name.starts_with("assets/") {
                *name = "assets/ภาพปก_not_a_hash_xx.png".to_string();
            }
        }
        let edited = pack_v2_package(&files);
        let loaded = load_duckx_package(&edited).unwrap();
        assert!(loaded.recovery.issues.iter().any(|issue| issue.code == "asset_renamed"));
    }

    #[test]
    fn unreadable_zip_still_fails_to_open() {
        let err = load_duckx_package(b"not a zip").unwrap_err();
        assert!(!err.to_string().is_empty());
    }

    #[test]
    fn counts_mismatch_opens_and_reports() {
        let (doc, _, _) = sample();
        let saved = save_duckx(&doc).unwrap();
        let edited = rewrite_v2_json(&saved, "manifest.json", |value| {
            value["counts"]["objects"] = serde_json::json!(99);
        });
        let loaded = load_duckx_package(&edited).unwrap();
        assert!(loaded
            .recovery
            .issues
            .iter()
            .any(|issue| issue.code == "manifest_counts_mismatch"));
        assert!(loaded.document.object_count() > 0);
    }

    #[test]
    fn missing_object_in_order_becomes_placeholder() {
        let (doc, _, _) = sample();
        let saved = save_duckx(&doc).unwrap();
        let (_, mut files) = split_v2_package(&saved);
        let removed = files
            .iter()
            .find(|(name, _)| name.starts_with("objects/") && name.ends_with(".json"))
            .map(|(name, _)| name.clone())
            .expect("object file");
        let key = removed
            .rsplit('_')
            .next()
            .unwrap()
            .trim_end_matches(".json")
            .to_string();
        files.retain(|(name, _)| name != &removed);
        let edited = pack_v2_package(&files);
        let loaded = load_duckx_package(&edited).unwrap();
        let id = loaded.document.object_by_key(&key).expect("placeholder key");
        assert!(matches!(
            loaded.document.object_payload(id),
            Some(crate::Payload::Placeholder(_))
        ));
        assert!(loaded
            .recovery
            .issues
            .iter()
            .any(|issue| issue.code == "missing_object"));
    }

    #[test]
    fn unreferenced_asset_is_reported_and_kept_on_save() {
        let (doc, _, _) = sample();
        let saved = save_duckx(&doc).unwrap();
        let (_, mut files) = split_v2_package(&saved);
        files.push((
            "assets/orphan_aaaaaaaaaaaaaaaa.png".to_string(),
            b"orphan-bytes".to_vec(),
        ));
        let edited = pack_v2_package(&files);
        let loaded = load_duckx_package(&edited).unwrap();
        assert!(!loaded.recovery.unreferenced_assets.is_empty());
        let resaved = save_duckx(&loaded.document).unwrap();
        let (names, _) = split_v2_package(&resaved);
        assert!(names.iter().any(|name| name.starts_with("assets/")));
        assert!(loaded.document.pinned_assets().len() >= 1);
    }

    #[test]
    fn save_after_recovery_keeps_raw_damage_under_recovery() {
        let (doc, _, _) = sample();
        let saved = save_duckx(&doc).unwrap();
        let (_, mut files) = split_v2_package(&saved);
        if let Some((_, bytes)) = files
            .iter_mut()
            .find(|(name, _)| name.starts_with("objects/") && name.ends_with(".json"))
        {
            *bytes = b"{not-json".to_vec();
        }
        let edited = pack_v2_package(&files);
        let loaded = load_duckx_package(&edited).unwrap();
        assert!(!loaded.document.recovery_entries().is_empty());
        let resaved = save_duckx(&loaded.document).unwrap();
        let (names, _) = split_v2_package(&resaved);
        assert!(names.iter().any(|name| name.starts_with("recovery/")));
        let reloaded = load_duckx_package(&resaved).unwrap();
        assert!(reloaded.document.iter_objects().any(|(_, object)| {
            matches!(
                reloaded.document.payload(object.payload()),
                Some(crate::Payload::Placeholder(_))
            )
        }));
    }

    #[test]
    fn missing_canvas_rebuilds_order() {
        let (doc, _, _) = sample();
        let saved = save_duckx(&doc).unwrap();
        let (_, mut files) = split_v2_package(&saved);
        files.retain(|(name, _)| name != "canvas.json");
        let edited = pack_v2_package(&files);
        let loaded = load_duckx_package(&edited).unwrap();
        assert!(loaded.document.object_count() > 0);
        assert!(loaded
            .recovery
            .issues
            .iter()
            .any(|issue| issue.code == "canvas_missing"));
    }

    #[test]
    fn newer_than_v4_still_fails() {
        let (doc, _, _) = sample();
        let saved = save_duckx(&doc).unwrap();
        let edited = rewrite_v2_json(&saved, "manifest.json", |value| {
            value["version"] = serde_json::json!(5);
        });
        let err = load_duckx_package(&edited).unwrap_err();
        assert_eq!(err.to_string(), "unsupported version");
    }

    #[test]
    fn v4_container_uses_nested_folder_local_coords_and_internal_flow() {
        let mut doc = Document::new();
        let c = doc
            .add_frame(
                "My Flow",
                Frame::new(500.0, 300.0),
                Transform2D {
                    translation: Vec2::new(100.0, 200.0),
                    ..Transform2D::IDENTITY
                },
                None,
            )
            .unwrap();
        let a = doc
            .add_path(
                "A",
                VectorPath::rectangle(80.0, 40.0, 4.0),
                Transform2D {
                    translation: Vec2::new(120.0, 230.0),
                    ..Transform2D::IDENTITY
                },
                Some(c),
            )
            .unwrap();
        let b = doc
            .add_path(
                "B",
                VectorPath::rectangle(80.0, 40.0, 4.0),
                Transform2D {
                    translation: Vec2::new(320.0, 230.0),
                    ..Transform2D::IDENTITY
                },
                Some(c),
            )
            .unwrap();
        let internal_flow = doc
            .add_flow(
                "Link",
                crate::data::Flow::new(
                    crate::data::FlowEnd::Object {
                        target: a,
                        anchor: crate::data::FlowAnchor::default(),
                        pointer: None,
                    },
                    crate::data::FlowEnd::Object {
                        target: b,
                        anchor: crate::data::FlowAnchor::default(),
                        pointer: None,
                    },
                ),
            )
            .unwrap();
        doc.set_parent(internal_flow, Some(c)).unwrap();

        let outside = doc
            .add_path(
                "Outside",
                VectorPath::rectangle(50.0, 50.0, 0.0),
                Transform2D {
                    translation: Vec2::new(900.0, 900.0),
                    ..Transform2D::IDENTITY
                },
                None,
            )
            .unwrap();
        let cross_flow = doc
            .add_flow(
                "Cross",
                crate::data::Flow::new(
                    crate::data::FlowEnd::Object {
                        target: a,
                        anchor: crate::data::FlowAnchor::default(),
                        pointer: None,
                    },
                    crate::data::FlowEnd::Object {
                        target: outside,
                        anchor: crate::data::FlowAnchor::default(),
                        pointer: None,
                    },
                ),
            )
            .unwrap();
        assert!(doc.set_parent(cross_flow, Some(c)).is_err());

        let saved = save_duckx(&doc).unwrap();
        let mut archive = ZipArchive::new(Cursor::new(&saved)).unwrap();
        let names: Vec<String> = (0..archive.len())
            .map(|i| archive.by_index(i).unwrap().name().unwrap().to_string())
            .collect();
        let c_key = doc.object(c).unwrap().key().to_string();
        let container_dir = format!("containers/My Flow_{c_key}");
        assert!(names.contains(&format!("{container_dir}/container.json")), "{names:?}");
        assert!(
            names.iter().any(|n| n.starts_with(&format!("{container_dir}/objects/flow_"))),
            "internal flow must live inside container folder: {names:?}"
        );
        assert!(
            names.iter().any(|n| n.starts_with("objects/flow_Cross_")),
            "cross-boundary flow must stay at root: {names:?}"
        );

        let loaded = load_duckx_package(&saved).unwrap();
        assert_eq!(loaded.origin, PackageOrigin::V4);
        assert!(loaded.recovery.is_clean(), "{:?}", loaded.recovery);

        let la = find_by_name(&loaded.document, "A");
        let l_pos = loaded.document.object(la).unwrap().transform().translation;
        assert!((l_pos.x - 120.0).abs() < 1e-3 && (l_pos.y - 230.0).abs() < 1e-3);

        let lf = find_by_name(&loaded.document, "Link");
        let lc = find_by_name(&loaded.document, "My Flow");
        assert_eq!(loaded.document.object(lf).unwrap().parent(), Some(lc));

        let lcross = find_by_name(&loaded.document, "Cross");
        assert_eq!(loaded.document.object(lcross).unwrap().parent(), None);
    }

    #[test]
    fn wrong_format_still_fails() {
        let (doc, _, _) = sample();
        let saved = save_duckx(&doc).unwrap();
        let edited = rewrite_v2_json(&saved, "manifest.json", |value| {
            value["format"] = serde_json::json!("other");
        });
        let err = load_duckx_package(&edited).unwrap_err();
        assert_eq!(err.to_string(), "unsupported format");
    }

    #[test]
    fn unsafe_zip_path_is_skipped() {
        let (doc, _, _) = sample();
        let saved = save_duckx(&doc).unwrap();
        let (_, mut files) = split_v2_package(&saved);
        files.push(("../escape.txt".to_string(), b"nope".to_vec()));
        let edited = pack_v2_package(&files);
        let loaded = load_duckx_package(&edited).unwrap();
        assert!(loaded
            .recovery
            .issues
            .iter()
            .any(|issue| issue.code == "unsafe_zip_path"));
    }

    #[test]
    fn healthy_v3_and_v2_files_have_empty_recovery_reports() {
        let (doc, _, _) = sample();
        let mut healthy = Document::new();
        healthy
            .add_path(
                "rect",
                VectorPath::rectangle(20.0, 10.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let v3 = load_duckx_package(&save_duckx(&healthy).unwrap()).unwrap();
        assert!(v3.recovery.is_clean(), "{:?}", v3.recovery);
        let v2 = load_duckx_package(&encode_v2_fixture(&healthy)).unwrap();
        assert!(v2.recovery.is_clean(), "{:?}", v2.recovery);
        let sample_v3 = load_duckx_package(&save_duckx(&doc).unwrap()).unwrap();
        assert!(
            sample_v3
                .recovery
                .issues
                .iter()
                .all(|issue| issue.code != "objects_missing"),
            "{:?}",
            sample_v3.recovery
        );
    }

    #[test]
    fn nodes_only_v3_package_does_not_report_missing_objects() {
        let mut doc = Document::new();
        doc.add_node(
            "Value",
            NodePayload::new(NodeKind::Value),
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();
        let loaded = load_duckx_package(&save_duckx(&doc).unwrap()).unwrap();
        assert!(loaded
            .recovery
            .issues
            .iter()
            .all(|issue| issue.code != "objects_missing"));
        assert!(loaded.recovery.is_clean(), "{:?}", loaded.recovery);
    }

    #[test]
    fn image_input_filesystem_path_is_not_reported_missing() {
        let mut doc = Document::new();
        doc.add_node(
            "PathInput",
            NodePayload::from_params(
                NodeParams::ImageInput {
                    source: "hero.png".into(),
                },
                false,
            ),
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();
        let loaded = load_duckx_package(&save_duckx(&doc).unwrap()).unwrap();
        assert!(loaded
            .recovery
            .issues
            .iter()
            .all(|issue| issue.code != "image_input_missing"));
    }

    #[test]
    fn damaged_group_child_becomes_its_own_placeholder() {
        let mut doc = Document::new();
        let group = doc
            .add_group(
                "Cards",
                crate::data::Group::new(100.0, 100.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.add_path(
            "Inside",
            VectorPath::rectangle(10.0, 10.0, 0.0),
            Transform2D::IDENTITY,
            Some(group),
        )
        .unwrap();
        let saved = save_duckx(&doc).unwrap();
        let edited = rewrite_v2_json(&saved, &split_v2_package(&saved).0.into_iter().find(|name| name.starts_with("objects/group_")).unwrap(), |value| {
            value["children"][0] = serde_json::json!("bad-child");
        });
        let loaded = load_duckx_package(&edited).unwrap();
        let group = loaded.document.objects_by_name("Cards")[0];
        let placeholder = loaded
            .document
            .iter_objects()
            .find(|(_, object)| {
                matches!(
                    loaded.document.payload(object.payload()),
                    Some(crate::Payload::Placeholder(_))
                )
            })
            .map(|(id, _)| id)
            .expect("damaged child placeholder");
        assert_eq!(loaded.document.object(placeholder).unwrap().parent(), Some(group));
        assert_eq!(
            loaded
                .document
                .object(placeholder)
                .unwrap()
                .transform()
                .translation,
            Vec2::ZERO
        );
    }

    #[test]
    fn unreadable_node_becomes_placeholder_with_key() {
        let mut doc = Document::new();
        let node = doc
            .add_node(
                "Value",
                NodePayload::new(NodeKind::Value),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let key = doc.object(node).unwrap().key().to_string();
        let saved = save_duckx(&doc).unwrap();
        let edited = rewrite_v2_json(&saved, "graph/nodes.json", |value| {
            value[0]["position"] = serde_json::json!("nope");
        });
        let loaded = load_duckx_package(&edited).unwrap();
        let id = loaded.document.object_by_key(&key).expect("placeholder key");
        assert!(matches!(
            loaded.document.object_payload(id),
            Some(crate::Payload::Placeholder(_))
        ));
    }

    #[test]
    fn wire_to_missing_key_creates_placeholder() {
        let mut doc = Document::new();
        let image = doc
            .add_image("photo", 8.0, 4.0, b"px", Transform2D::IDENTITY, None)
            .unwrap();
        let node = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(image, SocketKey::IMAGE, node, SocketKey::IMAGE)
            .unwrap();
        let image_key = doc.object(image).unwrap().key().to_string();
        let saved = save_duckx(&doc).unwrap();
        let (_, mut files) = split_v2_package(&saved);
        files.retain(|(name, _)| !name.contains(&image_key));
        let edited = rewrite_v2_json(&pack_v2_package(&files), "canvas.json", |value| {
            if let Some(order) = value["order"].as_array_mut() {
                order.retain(|key| key.as_str() != Some(image_key.as_str()));
            }
        });
        let loaded = load_duckx_package(&edited).unwrap();
        let id = loaded.document.object_by_key(&image_key).expect("wire placeholder");
        assert!(matches!(
            loaded.document.object_payload(id),
            Some(crate::Payload::Placeholder(_))
        ));
        assert_eq!(loaded.document.connection_count(), 1);
        let placed = loaded.document.object(id).unwrap().transform().translation;
        assert!(placed.x != 0.0 || placed.y != 0.0);
    }

    #[test]
    fn saved_placeholder_is_reported_again_on_reopen() {
        let (doc, _, _) = sample();
        let saved = save_duckx(&doc).unwrap();
        let (_, mut files) = split_v2_package(&saved);
        if let Some((_, bytes)) = files
            .iter_mut()
            .find(|(name, _)| name.starts_with("objects/") && name.ends_with(".json"))
        {
            *bytes = b"{not-json".to_vec();
        }
        let loaded = load_duckx_package(&pack_v2_package(&files)).unwrap();
        let resaved = save_duckx(&loaded.document).unwrap();
        let reloaded = load_duckx_package(&resaved).unwrap();
        assert!(reloaded
            .recovery
            .issues
            .iter()
            .any(|issue| issue.code == "placeholder_persisted"));
    }

    #[test]
    fn unusable_envelope_field_is_repaired_and_object_kept() {
        let (doc, _, _) = sample();
        let saved = save_duckx(&doc).unwrap();
        let (names, _) = split_v2_package(&saved);
        let path = names
            .iter()
            .find(|name| name.starts_with("objects/path_"))
            .cloned()
            .expect("path object");
        let edited = rewrite_v2_json(&saved, &path, |value| {
            value["name"] = serde_json::json!(12);
        });
        let loaded = load_duckx_package(&edited).unwrap();
        assert!(loaded.document.object_count() >= 1);
        assert!(loaded
            .recovery
            .issues
            .iter()
            .any(|issue| issue.code == "field_repaired"));
        assert!(loaded.document.iter_objects().all(|(_, object)| {
            !matches!(
                loaded.document.payload(object.payload()),
                Some(crate::Payload::Placeholder(_))
            )
        }));
    }

    #[test]
    fn nested_safe_asset_path_is_kept() {
        let (doc, _, image) = sample();
        let saved = save_duckx(&doc).unwrap();
        let (_, mut files) = split_v2_package(&saved);
        let asset = files
            .iter()
            .find(|(name, _)| name.starts_with("assets/"))
            .cloned()
            .expect("asset");
        files.retain(|(name, _)| name != &asset.0);
        files.push((format!("assets/nested/{}", asset.0.trim_start_matches("assets/")), asset.1));
        let loaded = load_duckx_package(&pack_v2_package(&files)).unwrap();
        let image_id = loaded
            .document
            .iter_objects()
            .find_map(|(id, _)| match loaded.document.object_payload(id) {
                Some(crate::Payload::Image(_)) => Some(id),
                _ => None,
            })
            .expect("image");
        let asset = match loaded.document.object_payload(image_id) {
            Some(crate::Payload::Image(image)) => image.asset,
            _ => panic!("image"),
        };
        assert!(loaded.document.asset_bytes(asset).is_some());
        assert!(loaded
            .recovery
            .issues
            .iter()
            .any(|issue| issue.code == "nested_asset"));
        let _ = image;
    }

    #[test]
    fn invalid_node_field_repairs_only_that_field() {
        let mut doc = Document::new();
        doc.add_node(
            "Value",
            NodePayload::from_params(NodeParams::Value { value: 7.0 }, false),
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();
        let saved = save_duckx(&doc).unwrap();
        let edited = rewrite_v2_json(&saved, "graph/nodes.json", |value| {
            value[0]["params"]["value"] = serde_json::json!(3.5);
            value[0]["params"]["collapsed"] = serde_json::json!("bad");
        });
        let loaded = load_duckx_package(&edited).unwrap();
        let node = loaded
            .document
            .iter_objects()
            .find_map(|(_, object)| match loaded.document.payload(object.payload()) {
                Some(crate::Payload::Node(node)) => Some(node.clone()),
                _ => None,
            })
            .expect("node");
        assert!(matches!(node.params, NodeParams::Value { value } if (value - 3.5).abs() < f32::EPSILON));
    }

    #[test]
    fn duplicate_node_keys_get_new_stable_keys() {
        let mut doc = Document::new();
        doc.add_node(
            "A",
            NodePayload::new(NodeKind::Value),
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();
        doc.add_node(
            "B",
            NodePayload::new(NodeKind::Value),
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();
        let saved = save_duckx(&doc).unwrap();
        let edited = rewrite_v2_json(&saved, "graph/nodes.json", |value| {
            let key = value[0]["key"].clone();
            value[1]["key"] = key;
        });
        let loaded = load_duckx_package(&edited).unwrap();
        let keys: Vec<_> = loaded
            .document
            .iter_objects()
            .filter(|(_, object)| {
                matches!(
                    loaded.document.payload(object.payload()),
                    Some(crate::Payload::Node(_))
                )
            })
            .map(|(_, object)| object.key().to_string())
            .collect();
        assert_eq!(keys.len(), 2);
        assert_ne!(keys[0], keys[1]);
        assert!(loaded
            .recovery
            .issues
            .iter()
            .any(|issue| issue.code == "duplicate_object_key"));

        let v2 = encode_v2_fixture(&doc);
        let edited_v2 = rewrite_v2_json(&v2, "graph/nodes.json", |value| {
            let key = value[0]["key"].clone();
            value[1]["key"] = key;
        });
        let loaded_v2 = load_duckx_package(&edited_v2).unwrap();
        let v2_keys: Vec<_> = loaded_v2
            .document
            .iter_objects()
            .map(|(_, object)| object.key().to_string())
            .collect();
        assert_eq!(v2_keys.len(), 2);
        assert_ne!(v2_keys[0], v2_keys[1]);
    }

    #[test]
    fn duplicate_object_stable_keys_are_replaced() {
        let (doc, _, _) = sample();
        let saved = save_duckx(&doc).unwrap();
        let (names, _) = split_v2_package(&saved);
        let paths: Vec<_> = names
            .iter()
            .filter(|name| name.starts_with("objects/") && name.ends_with(".json"))
            .cloned()
            .collect();
        assert!(paths.len() >= 2);
        let first = rewrite_v2_json(&saved, &paths[0], |value| {
            value["name"] = serde_json::json!("first");
        });
        let key = {
            let (_, files) = split_v2_package(&first);
            let bytes = files.iter().find(|(name, _)| name == &paths[0]).unwrap().1.clone();
            let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            value["key"].as_str().unwrap().to_string()
        };
        let edited = rewrite_v2_json(&first, &paths[1], |value| {
            value["key"] = serde_json::json!(key);
        });
        let loaded = load_duckx_package(&edited).unwrap();
        let keys: Vec<_> = loaded
            .document
            .iter_objects()
            .filter(|(_, object)| !matches!(loaded.document.payload(object.payload()), Some(crate::Payload::Node(_))))
            .map(|(_, object)| object.key().to_string())
            .collect();
        let unique: std::collections::HashSet<_> = keys.iter().cloned().collect();
        assert_eq!(unique.len(), keys.len());

        let v2 = encode_v2_fixture(&doc);
        let edited_v2 = rewrite_v2_json(&v2, "objects.json", |value| {
            let key = value[0]["key"].clone();
            value[1]["key"] = key;
        });
        let loaded_v2 = load_duckx_package(&edited_v2).unwrap();
        let v2_keys: Vec<_> = loaded_v2
            .document
            .iter_objects()
            .map(|(_, object)| object.key().to_string())
            .collect();
        let v2_unique: std::collections::HashSet<_> = v2_keys.iter().cloned().collect();
        assert_eq!(v2_unique.len(), v2_keys.len());
    }

    #[test]
    fn damaged_node_group_port_is_kept_in_recovery() {
        let mut doc = Document::new();
        doc.add_node(
            "Group",
            NodePayload::new(NodeKind::NodeGroup),
            Transform2D::IDENTITY,
            None,
        )
        .unwrap();
        let saved = save_duckx(&doc).unwrap();
        let edited = rewrite_v2_json(&saved, "graph/nodes.json", |value| {
            value[0]["params"]["ports"] = serde_json::json!([{ "bad": true }]);
        });
        let loaded = load_duckx_package(&edited).unwrap();
        assert!(loaded
            .recovery
            .issues
            .iter()
            .any(|issue| issue.code == "node_group_repaired"));
        assert!(loaded
            .document
            .recovery_entries()
            .keys()
            .any(|path| path.contains("node-group-") && path.contains("port-")));
    }

    #[test]
    fn placeholder_at_origin_keeps_its_stored_position() {
        let mut doc = Document::new();
        doc.add_path(
            "rect",
            VectorPath::rectangle(20.0, 10.0, 0.0),
            Transform2D {
                translation: Vec2::new(80.0, 40.0),
                ..Transform2D::IDENTITY
            },
            None,
        )
        .unwrap();
        let saved = save_duckx(&doc).unwrap();
        let (_, mut files) = split_v2_package(&saved);
        if let Some((_, bytes)) = files
            .iter_mut()
            .find(|(name, _)| name.starts_with("objects/") && name.ends_with(".json"))
        {
            *bytes = b"{not-json".to_vec();
        }
        let loaded = load_duckx_package(&pack_v2_package(&files)).unwrap();
        let placeholder = loaded
            .document
            .iter_objects()
            .find(|(_, object)| {
                matches!(
                    loaded.document.payload(object.payload()),
                    Some(crate::Payload::Placeholder(_))
                )
            })
            .map(|(id, object)| (id, object.transform().translation))
            .expect("placeholder");
        assert!(placeholder.1.x != 0.0 || placeholder.1.y != 0.0);
        let resaved = save_duckx(&loaded.document).unwrap();
        let (names, _) = split_v2_package(&resaved);
        let path = names
            .iter()
            .find(|name| name.starts_with("objects/") && name.contains("placeholder"))
            .cloned()
            .expect("saved placeholder");
        let edited = rewrite_v2_json(&resaved, &path, |value| {
            value["transform"]["position"] = serde_json::json!([0.0, 0.0]);
        });
        let reloaded = load_duckx_package(&edited).unwrap();
        let stored = reloaded
            .document
            .iter_objects()
            .find(|(_, object)| {
                matches!(
                    reloaded.document.payload(object.payload()),
                    Some(crate::Payload::Placeholder(_))
                )
            })
            .map(|(_, object)| object.transform().translation)
            .expect("reloaded placeholder");
        assert_eq!(stored, Vec2::ZERO);
    }

    #[test]
    fn docs_objects_store_content_as_assets_and_name_json_from_filename() {
        let mut session = crate::session::Session::new(Vec2::new(800.0, 600.0));
        let md_body = "# Plan\n\nImprove Python Add-on";
        let md = Markdown::new(md_body, "Improve_Python_Add-on_Pland.md");
        let crate::ops::OpResult::Done(md_id) = session.exec(crate::ops::AddObject {
            name: "markdown-2".into(),
            object: crate::ops::NewObject::Markdown(md),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("insert markdown");
        };
        let md_key = session.document().object(md_id).unwrap().key().to_string();

        let code_body = "fn main() {\n    println!(\"hello\");\n}\n";
        let code = CodeBlock::new(code_body, "rust", "hello_world.rs");
        let crate::ops::OpResult::Done(code_id) = session.exec(crate::ops::AddObject {
            name: "code-1".into(),
            object: crate::ops::NewObject::CodeBlock(code),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("insert code");
        };
        let code_key = session.document().object(code_id).unwrap().key().to_string();

        let bytes = save_duckx(session.document()).expect("save v3");
        let (names, file_list) = split_v2_package(&bytes);
        let files: HashMap<String, Vec<u8>> = file_list.into_iter().collect();

        let md_obj_path = format!("objects/markdown_Improve_Python_Add-on_Pland_{md_key}.json");
        let code_obj_path = format!("objects/code_block_hello_world_{code_key}.json");
        assert!(
            names.contains(&md_obj_path),
            "expected {md_obj_path} in {names:?}"
        );
        assert!(
            names.contains(&code_obj_path),
            "expected {code_obj_path} in {names:?}"
        );

        let md_json: serde_json::Value =
            serde_json::from_slice(&files[&md_obj_path]).expect("parse md json");
        let md_asset_name = md_json["data"]["asset"].as_str().expect("md asset ref");
        assert!(
            md_asset_name.starts_with("Improve_Python_Add-on_Pland_")
                && md_asset_name.ends_with(".md"),
            "unexpected md asset name: {md_asset_name}"
        );
        assert!(md_json["data"].get("markdown").is_none());
        assert_eq!(
            md_json["original_name"].as_str(),
            Some("Improve_Python_Add-on_Pland.md")
        );
        assert_eq!(
            std::str::from_utf8(&files[&format!("assets/{md_asset_name}")]).unwrap(),
            md_body
        );

        let code_json: serde_json::Value =
            serde_json::from_slice(&files[&code_obj_path]).expect("parse code json");
        let code_asset_name = code_json["data"]["asset"].as_str().expect("code asset ref");
        assert!(
            code_asset_name.starts_with("hello_world_") && code_asset_name.ends_with(".rs"),
            "unexpected code asset name: {code_asset_name}"
        );
        assert!(code_json["data"].get("code").is_none());
        assert_eq!(code_json["original_name"].as_str(), Some("hello_world.rs"));
        assert_eq!(
            std::str::from_utf8(&files[&format!("assets/{code_asset_name}")]).unwrap(),
            code_body
        );

        let loaded = load_duckx_package(&bytes).expect("reload v3");
        assert!(
            loaded.recovery.unreferenced_assets.is_empty(),
            "unexpected unreferenced assets: {:?}",
            loaded.recovery.unreferenced_assets
        );
        assert!(
            loaded.recovery.issues.is_empty(),
            "unexpected recovery issues: {:?}",
            loaded.recovery.issues
        );
        let reloaded_md_id = loaded.document.object_by_key(&md_key).expect("md id");
        let Some(Payload::Markdown(reloaded_md)) = loaded.document.object_payload(reloaded_md_id)
        else {
            panic!("expected markdown payload");
        };
        assert_eq!(reloaded_md.markdown.as_ref(), md_body);
        assert_eq!(reloaded_md.filename.as_ref(), "Improve_Python_Add-on_Pland.md");

        let reloaded_code_id = loaded.document.object_by_key(&code_key).expect("code id");
        let Some(Payload::CodeBlock(reloaded_code)) =
            loaded.document.object_payload(reloaded_code_id)
        else {
            panic!("expected code payload");
        };
        assert_eq!(reloaded_code.code.as_ref(), code_body);
        assert_eq!(reloaded_code.filename.as_ref(), "hello_world.rs");

        // Second consecutive save -> load round-trip must preserve .md / .rs extensions (not .bin).
        let bytes2 = save_duckx(&loaded.document).expect("second save v3");
        let (_, file_list2) = split_v2_package(&bytes2);
        let files2: HashMap<String, Vec<u8>> = file_list2.into_iter().collect();
        let md_json2: serde_json::Value =
            serde_json::from_slice(&files2[&md_obj_path]).expect("parse md json 2");
        let md_asset_name2 = md_json2["data"]["asset"].as_str().expect("md asset ref 2");
        assert!(
            md_asset_name2.ends_with(".md"),
            "expected .md extension after resave, got {md_asset_name2}"
        );
        let code_json2: serde_json::Value =
            serde_json::from_slice(&files2[&code_obj_path]).expect("parse code json 2");
        let code_asset_name2 = code_json2["data"]["asset"]
            .as_str()
            .expect("code asset ref 2");
        assert!(
            code_asset_name2.ends_with(".rs"),
            "expected .rs extension after resave, got {code_asset_name2}"
        );
        let loaded2 = load_duckx_package(&bytes2).expect("second reload v3");
        assert!(
            loaded2.recovery.is_clean(),
            "expected clean recovery after second save/load: {:?}",
            loaded2.recovery
        );

        // Backward compatibility: inline markdown JSON without "asset" still loads.
        let inline_bytes = rewrite_v2_json(&bytes, &md_obj_path, |value| {
            value["data"].as_object_mut().unwrap().remove("asset");
            value["data"]["markdown"] = serde_json::json!("# Inline Legacy");
        });
        let loaded_inline = load_duckx_package(&inline_bytes).expect("reload inline md");
        let inline_md_id = loaded_inline.document.object_by_key(&md_key).expect("md id");
        let Some(Payload::Markdown(inline_md)) =
            loaded_inline.document.object_payload(inline_md_id)
        else {
            panic!("expected inline markdown payload");
        };
        assert_eq!(inline_md.markdown.as_ref(), "# Inline Legacy");
    }

    #[test]
    fn path_gradients_round_trip_v3_and_legacy_solid_json_still_loads() {
        let linear = crate::LinearGradient {
            start: Vec2::new(0.0, 0.25),
            end: Vec2::new(1.0, 0.75),
            stops: vec![
                crate::GradientStop::new(0.0, Rgba::new(1.0, 0.0, 0.0, 1.0)),
                crate::GradientStop::new(0.5, Rgba::new(0.0, 1.0, 0.0, 0.5)),
                crate::GradientStop::new(1.0, Rgba::new(0.0, 0.0, 1.0, 1.0)),
            ],
            spread: crate::GradientSpread::Repeat,
            transform: Some([1.1, 0.2, 0.0, 0.9, 0.05, -0.05]),
        };
        let radial = crate::RadialGradient {
            center: Vec2::new(0.5, 0.5),
            radius: 0.6,
            focal: Vec2::new(0.3, 0.25),
            focal_radius: 0.05,
            stops: vec![
                crate::GradientStop::new(0.0, Rgba::new(1.0, 1.0, 0.0, 1.0)),
                crate::GradientStop::new(1.0, Rgba::new(0.0, 0.0, 0.0, 0.0)),
            ],
            spread: crate::GradientSpread::Reflect,
            transform: Some([1.0, 0.0, 0.0, 0.5, 0.0, 0.25]),
        };

        let mut doc = Document::new();
        let mut grad_path = VectorPath::rectangle(120.0, 80.0, 10.0);
        grad_path.fill = Some(crate::Paint::Linear(linear.clone()));
        grad_path.stroke = crate::Paint::Radial(radial.clone());
        grad_path.stroke_width = 4.0;
        let grad_id = doc
            .add_path("GradBox", grad_path, Transform2D::IDENTITY, None)
            .unwrap();
        let grad_key = doc.object(grad_id).unwrap().key().to_string();

        let bytes = save_duckx(&doc).expect("save v3 with gradients");
        let loaded = load_duckx(&bytes).expect("reload v3 with gradients");
        let loaded_id = loaded.object_by_key(&grad_key).expect("grad id");
        let Some(Payload::Path(round)) = loaded.object_payload(loaded_id) else {
            panic!("expected path payload");
        };
        assert_eq!(round.fill, Some(crate::Paint::Linear(linear)));
        assert_eq!(round.stroke, crate::Paint::Radial(radial));
        assert_eq!(round.stroke_width, 4.0);

        // Conic, Diamond, and Freeform gradients also round-trip through .duckx v3.
        let conic = crate::ConicGradient::centered(
            45.0,
            vec![
                crate::GradientStop::new(0.0, Rgba::new(1.0, 0.0, 0.0, 1.0)),
                crate::GradientStop::new(1.0, Rgba::new(0.0, 0.0, 1.0, 1.0)),
            ],
        );
        let diamond = crate::DiamondGradient::centered(vec![
            crate::GradientStop::new(0.0, Rgba::new(0.0, 1.0, 0.0, 1.0)),
            crate::GradientStop::new(1.0, Rgba::new(0.0, 0.0, 0.0, 1.0)),
        ]);
        let freeform = crate::FreeformGradient::default_four_corner();
        let mut p2 = VectorPath::rectangle(80.0, 80.0, 0.0);
        p2.fill = Some(crate::Paint::Conic(conic.clone()));
        p2.stroke = crate::Paint::Diamond(diamond.clone());
        p2.stroke_width = 3.0;
        let id2 = doc.add_path("ConicDiamond", p2, Transform2D::IDENTITY, None).unwrap();
        let key2 = doc.object(id2).unwrap().key().to_string();

        let mut p3 = VectorPath::rectangle(80.0, 80.0, 0.0);
        p3.fill = Some(crate::Paint::Freeform(freeform.clone()));
        let id3 = doc.add_path("FreeformBox", p3, Transform2D::IDENTITY, None).unwrap();
        let key3 = doc.object(id3).unwrap().key().to_string();

        let bytes2 = save_duckx(&doc).expect("save v3 with procedural gradients");
        let loaded2 = load_duckx(&bytes2).expect("reload v3 with procedural gradients");
        let Some(Payload::Path(r2)) = loaded2.object_payload(loaded2.object_by_key(&key2).unwrap())
        else {
            panic!("expected path payload");
        };
        assert_eq!(r2.fill, Some(crate::Paint::Conic(conic)));
        assert_eq!(r2.stroke, crate::Paint::Diamond(diamond));
        let Some(Payload::Path(r3)) = loaded2.object_payload(loaded2.object_by_key(&key3).unwrap())
        else {
            panic!("expected path payload");
        };
        assert_eq!(r3.fill, Some(crate::Paint::Freeform(freeform)));

        // Legacy solid JSON format still deserializes as Paint::Solid.
        let legacy_json = serde_json::json!({
            "type": "path",
            "subpaths": [{
                "points": [
                    { "anchor": [0.0, 0.0] },
                    { "anchor": [40.0, 0.0] },
                    { "anchor": [40.0, 30.0] }
                ],
                "closed": true
            }],
            "fill": { "r": 0.2, "g": 0.4, "b": 0.8, "a": 1.0 },
            "stroke": { "r": 0.1, "g": 0.1, "b": 0.1, "a": 0.9 },
            "stroke_width": 2.0
        });
        let fp: FilePayload = serde_json::from_value(legacy_json).expect("legacy path json");
        let mut used = HashSet::new();
        let payload = file_payload_into_payload(fp, &HashMap::new(), &mut used).expect("convert");
        let Payload::Path(legacy_path) = payload else {
            panic!("expected path");
        };
        assert_eq!(
            legacy_path.fill,
            Some(crate::Paint::Solid(Rgba::new(0.2, 0.4, 0.8, 1.0)))
        );
        assert_eq!(
            legacy_path.stroke,
            crate::Paint::Solid(Rgba::new(0.1, 0.1, 0.1, 0.9))
        );
    }
}
