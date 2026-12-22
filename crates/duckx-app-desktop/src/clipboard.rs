//! Cross-window, cross-process, and OS-interoperable clipboard service.
//!
//! - In-process multi-window (`duck(a)` -> `duck(b)` in the same process): shares
//!   [`SharedClipboard`] via GPUI global state for zero-copy `Arc<[u8]>` assets,
//!   synchronized with OS clipboard tokens so external copies override stale data.
//! - Cross-process (`duck(a)` -> `duck(b)` in separate OS processes): encodes an
//!   envelope inside `ClipboardString.metadata` (inline JSON when asset-free and
//!   <= 256 KB, or an atomic `.duckxclip` ZIP package in `<config_dir>/clipboard/`).
//! - External OS apps: attaches plain-text fallback and single-image bytes on
//!   copy, and reads `ExternalPaths` / `Image` (normalizing `CF_DIB` BMP to PNG)
//!   / `String` on paste without creating temp files on disk.

use std::collections::hash_map::DefaultHasher;
use std::fs::{self, OpenOptions};
use std::hash::{Hash, Hasher};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use duckx_core::{AppPaths, ClipboardBundle, StyleClipboard, TodoTaskSeed};
use gpui::{
    App, BorrowAppContext, ClipboardEntry, ClipboardItem, ClipboardString, Global, ImageFormat,
};
use serde::{Deserialize, Serialize};

use crate::images::is_image_path;

const STYLE_FILE_NAME: &str = "style.json";
const TODO_DATA_FILE_NAME: &str = "todo_data.json";
const ENVELOPE_KIND: &str = "duckx-clipboard";
const ENVELOPE_VERSION: u32 = 1;
const INLINE_JSON_LIMIT: usize = 256 * 1024;
const MAX_SPOOL_FILES: usize = 8;

static CLIPBOARD_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Default)]
pub struct SharedClipboard {
    pub objects: Option<(String, ClipboardBundle)>,
    pub style: Option<StyleClipboard>,
    pub todo_seeds: Option<Vec<TodoTaskSeed>>,
}

impl Global for SharedClipboard {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct DuckxClipboardEnvelope {
    kind: String,
    version: u32,
    token: String,
    payload: EnvelopePayload,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
enum EnvelopePayload {
    Inline { json: String },
    Spool { path: String },
}

#[derive(Debug, Serialize, Deserialize)]
struct TodoSeedDto {
    label: String,
    detail: String,
    completed: bool,
    expanded: bool,
}

pub enum ClipboardPasteAction {
    Bundle {
        token: String,
        bundle: ClipboardBundle,
    },
    ExternalFiles(Vec<PathBuf>),
    ExternalImage {
        bytes: Vec<u8>,
        width: f32,
        height: f32,
        hash_token: String,
    },
    ExternalText {
        text: String,
        hash_token: String,
    },
    Empty,
}

pub fn ensure_shared_clipboard(cx: &mut App) {
    if cx.try_global::<SharedClipboard>().is_none() {
        cx.set_global(SharedClipboard::default());
    }
}

pub fn clipboard_dir() -> PathBuf {
    AppPaths::resolve().clipboard_dir()
}

fn next_token() -> String {
    let pid = std::process::id();
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let seq = CLIPBOARD_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{pid}-{ms}-{seq}")
}

fn hash_str(prefix: &str, bytes: &[u8]) -> String {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    format!("{prefix}:{:016x}", hasher.finish())
}

fn encode_bundle_envelope_in_dir(
    bundle: &ClipboardBundle,
    dir: &Path,
    token: &str,
) -> Result<String, String> {
    let payload = if !bundle.has_assets()
        && let Ok(json) = bundle.encode_json()
        && json.len() <= INLINE_JSON_LIMIT
    {
        EnvelopePayload::Inline { json }
    } else {
        fs::create_dir_all(dir).map_err(|err| format!("create clipboard dir: {err}"))?;
        let spool_path = dir.join(format!("clip_{token}.duckxclip"));
        bundle
            .write_package_atomic(&spool_path)
            .map_err(|err| format!("write clipboard spool: {err}"))?;
        prune_spool_files(dir, MAX_SPOOL_FILES);
        EnvelopePayload::Spool {
            path: spool_path.to_string_lossy().into_owned(),
        }
    };

    let envelope = DuckxClipboardEnvelope {
        kind: ENVELOPE_KIND.to_string(),
        version: ENVELOPE_VERSION,
        token: token.to_string(),
        payload,
    };
    serde_json::to_string(&envelope).map_err(|err| format!("encode clipboard envelope: {err}"))
}

fn decode_bundle_from_envelope(
    envelope: &DuckxClipboardEnvelope,
    cached: Option<&(String, ClipboardBundle)>,
) -> Option<ClipboardBundle> {
    if envelope.kind != ENVELOPE_KIND || envelope.version != ENVELOPE_VERSION {
        return None;
    }
    if let Some((cached_token, cached_bundle)) = cached
        && cached_token == &envelope.token
    {
        return Some(cached_bundle.clone());
    }
    match &envelope.payload {
        EnvelopePayload::Inline { json } => ClipboardBundle::decode_json(json).ok(),
        EnvelopePayload::Spool { path } => {
            let bytes = fs::read(path).ok()?;
            ClipboardBundle::decode_package(&bytes).ok()
        }
    }
}

fn prune_spool_files(dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let path = entry.path();
            let is_spool = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("duckxclip"));
            if !is_spool {
                return None;
            }
            let modified = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(UNIX_EPOCH);
            Some((modified, path))
        })
        .collect();
    if files.len() <= keep {
        return;
    }
    files.sort_by_key(|(time, _)| *time);
    let remove_count = files.len() - keep;
    for (_, path) in files.into_iter().take(remove_count) {
        let _ = fs::remove_file(path);
    }
}

/// Copies `bundle` to both in-process [`SharedClipboard`] and the OS clipboard.
pub fn write_objects_to_clipboard(bundle: ClipboardBundle, cx: &mut App) -> Result<String, String> {
    ensure_shared_clipboard(cx);
    let token = next_token();
    let envelope_json = encode_bundle_envelope_in_dir(&bundle, &clipboard_dir(), &token)?;
    let fallback_text = bundle.plain_text_fallback().unwrap_or_default();
    let single_image = bundle.single_image_asset();

    cx.update_global::<SharedClipboard, _>(|shared, _| {
        shared.objects = Some((token.clone(), bundle));
    });

    let mut entries = vec![ClipboardEntry::String(ClipboardString {
        text: fallback_text,
        metadata: Some(envelope_json),
    })];

    if let Some((_, bytes)) = single_image
        && let Some(format) = guess_gpui_image_format(&bytes)
    {
        entries.push(ClipboardEntry::Image(gpui::Image::from_bytes(
            format,
            bytes.to_vec(),
        )));
    }

    cx.write_to_clipboard(ClipboardItem { entries });
    Ok(token)
}

/// Reads the current OS clipboard + [`SharedClipboard`] cache in priority order.
pub fn read_clipboard_action(cx: &App) -> ClipboardPasteAction {
    let Some(item) = cx.read_from_clipboard() else {
        return ClipboardPasteAction::Empty;
    };

    let cached_objects = cx
        .try_global::<SharedClipboard>()
        .and_then(|s| s.objects.as_ref());

    // 1. Native Duckx ClipboardBundle (works across windows and across OS processes).
    for entry in item.entries() {
        if let ClipboardEntry::String(value) = entry
            && let Some(meta) = &value.metadata
            && let Ok(envelope) = serde_json::from_str::<DuckxClipboardEnvelope>(meta)
            && envelope.kind == ENVELOPE_KIND
            && envelope.version == ENVELOPE_VERSION
            && let Some(bundle) = decode_bundle_from_envelope(&envelope, cached_objects)
        {
            return ClipboardPasteAction::Bundle {
                token: envelope.token,
                bundle,
            };
        }
    }

    // 2. External file paths (e.g. Explorer Ctrl+C on files).
    let mut external_files: Vec<PathBuf> = Vec::new();
    let mut image_entry: Option<&gpui::Image> = None;
    let mut text_parts: Vec<String> = Vec::new();

    for entry in item.entries() {
        match entry {
            ClipboardEntry::ExternalPaths(paths) => {
                for path in &paths.0 {
                    let is_duckx = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("duckx"));
                    if !is_duckx && path.is_file() {
                        external_files.push(path.clone());
                    }
                }
            }
            ClipboardEntry::Image(img) if image_entry.is_none() => {
                image_entry = Some(img);
            }
            ClipboardEntry::String(s) if !s.text.trim().is_empty() => {
                text_parts.push(s.text.clone());
            }
            _ => {}
        }
    }

    if !external_files.is_empty() {
        return ClipboardPasteAction::ExternalFiles(external_files);
    }

    // 3. External image (screenshots, browser "Copy image", MS Paint, etc.).
    if let Some(img) = image_entry
        && let Some((bytes, width, height)) = normalize_external_image(img)
    {
        let hash_token = hash_str("img", &bytes);
        return ClipboardPasteAction::ExternalImage {
            bytes,
            width,
            height,
            hash_token,
        };
    }

    // 4. External plain text.
    if let Some(text) = text_parts
        .into_iter()
        .next()
        .or_else(|| item.text().filter(|t| !t.trim().is_empty()))
    {
        let hash_token = hash_str("txt", text.as_bytes());
        return ClipboardPasteAction::ExternalText { text, hash_token };
    }

    ClipboardPasteAction::Empty
}

/// Fast check used by context menus to enable/disable "Paste".
pub fn can_paste_from_clipboard(cx: &App) -> bool {
    let Some(item) = cx.read_from_clipboard() else {
        return false;
    };
    for entry in item.entries() {
        match entry {
            ClipboardEntry::String(s) => {
                if let Some(meta) = &s.metadata
                    && let Ok(env) = serde_json::from_str::<DuckxClipboardEnvelope>(meta)
                    && env.kind == ENVELOPE_KIND
                    && env.version == ENVELOPE_VERSION
                {
                    return true;
                }
                if !s.text.trim().is_empty() {
                    return true;
                }
            }
            ClipboardEntry::Image(_) => return true,
            ClipboardEntry::ExternalPaths(paths) => {
                if paths.0.iter().any(|p| {
                    p.is_file()
                        && (is_image_path(p)
                            || !p
                                .extension()
                                .and_then(|e| e.to_str())
                                .is_some_and(|e| e.eq_ignore_ascii_case("duckx")))
                }) {
                    return true;
                }
            }
        }
    }
    false
}

/// Fast check used by Edit Path context menus to enable/disable "Paste".
pub fn can_paste_path_from_clipboard(cx: &App) -> bool {
    matches!(
        read_clipboard_action(cx),
        ClipboardPasteAction::Bundle { bundle, .. }
            if bundle
                .objects
                .iter()
                .any(|obj| matches!(obj.payload, duckx_core::Payload::Path(_)))
    )
}

/// Saves copied style both in-process and on disk so `duck(a)` -> `duck(b)` works across windows/processes.
pub fn write_style_clipboard(style: StyleClipboard, cx: &mut App) {
    ensure_shared_clipboard(cx);
    if let Ok(json) = style.encode_json() {
        let _ = write_atomic_bytes(&clipboard_dir().join(STYLE_FILE_NAME), json.as_bytes());
    }
    cx.update_global::<SharedClipboard, _>(|shared, _| {
        shared.style = Some(style);
    });
}

pub fn read_style_clipboard(cx: &App) -> Option<StyleClipboard> {
    if let Some(style) = cx
        .try_global::<SharedClipboard>()
        .and_then(|s| s.style.clone())
    {
        return Some(style);
    }
    let json = fs::read_to_string(clipboard_dir().join(STYLE_FILE_NAME)).ok()?;
    StyleClipboard::decode_json(&json).ok()
}

/// Saves copied Todo tasks both in-process and on disk for cross-window/cross-process Paste Data.
pub fn write_todo_data_clipboard(seeds: Vec<TodoTaskSeed>, cx: &mut App) {
    ensure_shared_clipboard(cx);
    if let Ok(json) = encode_todo_seeds_json(&seeds) {
        let _ = write_atomic_bytes(&clipboard_dir().join(TODO_DATA_FILE_NAME), json.as_bytes());
    }
    cx.update_global::<SharedClipboard, _>(|shared, _| {
        shared.todo_seeds = Some(seeds);
    });
}

pub fn read_todo_data_clipboard(cx: &App) -> Option<Vec<TodoTaskSeed>> {
    if let Some(seeds) = cx
        .try_global::<SharedClipboard>()
        .and_then(|s| s.todo_seeds.clone())
    {
        return Some(seeds);
    }
    let json = fs::read_to_string(clipboard_dir().join(TODO_DATA_FILE_NAME)).ok()?;
    decode_todo_seeds_json(&json)
}

fn encode_todo_seeds_json(seeds: &[TodoTaskSeed]) -> Result<String, serde_json::Error> {
    let dtos: Vec<TodoSeedDto> = seeds
        .iter()
        .map(|s| TodoSeedDto {
            label: s.label.to_string(),
            detail: s.detail.to_string(),
            completed: s.completed,
            expanded: s.expanded,
        })
        .collect();
    serde_json::to_string(&dtos)
}

fn decode_todo_seeds_json(json: &str) -> Option<Vec<TodoTaskSeed>> {
    let dtos: Vec<TodoSeedDto> = serde_json::from_str(json).ok()?;
    Some(
        dtos.into_iter()
            .map(|d| TodoTaskSeed {
                label: Arc::from(d.label),
                detail: Arc::from(d.detail),
                completed: d.completed,
                expanded: d.expanded,
            })
            .collect(),
    )
}

fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> Result<(), std::io::Error> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".tmp_{}_{}", std::process::id(), next_token()));
    let res = (|| -> Result<(), std::io::Error> {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

fn guess_gpui_image_format(bytes: &[u8]) -> Option<ImageFormat> {
    match image::guess_format(bytes).ok()? {
        image::ImageFormat::Png => Some(ImageFormat::PNG),
        image::ImageFormat::Jpeg => Some(ImageFormat::JPEG),
        image::ImageFormat::Gif => Some(ImageFormat::GIF),
        image::ImageFormat::WebP => Some(ImageFormat::WEBP),
        image::ImageFormat::Bmp => Some(ImageFormat::BMP),
        image::ImageFormat::Tiff => Some(ImageFormat::TIFF),
        image::ImageFormat::Ico => Some(ImageFormat::ICO),
        _ => None,
    }
}

fn normalize_external_image(img: &gpui::Image) -> Option<(Vec<u8>, f32, f32)> {
    let bytes = img.bytes();
    if bytes.is_empty() {
        return None;
    }
    let decoded = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    let width = decoded.width();
    let height = decoded.height();
    if width == 0 || height == 0 {
        return None;
    }
    if img.format() == ImageFormat::BMP || img.format() == ImageFormat::TIFF {
        let mut png_bytes = Vec::new();
        decoded
            .write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)
            .ok()?;
        Some((png_bytes, width as f32, height as f32))
    } else {
        Some((bytes.to_vec(), width as f32, height as f32))
    }
}

/// Copies an image object's raw bytes to the system clipboard (PNG + CF_DIB on Windows).
pub fn copy_image_bytes_to_system_clipboard(bytes: &[u8], cx: &mut App) -> Result<(), String> {
    #[cfg(windows)]
    {
        let _ = cx;
        let decoded_rgba = duckx_render::decode_image_bytes(bytes)
            .map_err(|err| format!("Failed to decode image: {err}"))?;
        let rgba_img = image::RgbaImage::from_raw(
            decoded_rgba.width,
            decoded_rgba.height,
            decoded_rgba.rgba.to_vec(),
        )
        .ok_or_else(|| "Invalid decoded image buffer".to_string())?;
        let decoded = image::DynamicImage::ImageRgba8(rgba_img);
        let png_bytes: Arc<[u8]> =
            if image::guess_format(bytes).ok() == Some(image::ImageFormat::Png) {
                Arc::from(bytes)
            } else {
                let mut out = Vec::new();
                decoded
                    .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
                    .map_err(|err| format!("Failed to encode PNG: {err}"))?;
                Arc::from(out)
            };
        let mut bmp_bytes = Vec::new();
        decoded
            .write_to(&mut Cursor::new(&mut bmp_bytes), image::ImageFormat::Bmp)
            .map_err(|err| format!("Failed to encode BMP: {err}"))?;
        if bmp_bytes.len() <= 14 {
            return Err("Invalid BMP conversion result".to_string());
        }
        let dib_bytes = &bmp_bytes[14..];
        if win_clipboard::write_png_and_dib(&png_bytes, dib_bytes) {
            Ok(())
        } else {
            Err("Failed to write image to Windows clipboard".to_string())
        }
    }
    #[cfg(not(windows))]
    {
        let (format, payload_bytes) = if let Some(format) = guess_gpui_image_format(bytes) {
            (format, bytes.to_vec())
        } else {
            let decoded_rgba = duckx_render::decode_image_bytes(bytes)
                .map_err(|err| format!("Failed to decode image: {err}"))?;
            let png = duckx_render::encode_png(&decoded_rgba)
                .map_err(|err| format!("Failed to encode PNG: {err}"))?;
            (ImageFormat::PNG, png)
        };
        let item = ClipboardItem::new_image(&gpui::Image::from_bytes(format, payload_bytes));
        cx.write_to_clipboard(item);
        Ok(())
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod win_clipboard {
    use core::ffi::c_void;

    const GMEM_MOVEABLE: u32 = 0x0002;
    const CF_DIB: u32 = 8;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenClipboard(hwnd: *mut c_void) -> i32;
        fn CloseClipboard() -> i32;
        fn EmptyClipboard() -> i32;
        fn SetClipboardData(format: u32, mem: *mut c_void) -> *mut c_void;
        fn RegisterClipboardFormatW(name: *const u16) -> u32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
        fn GlobalLock(mem: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(mem: *mut c_void) -> i32;
        fn GlobalFree(mem: *mut c_void) -> *mut c_void;
    }

    unsafe fn set_bytes(format: u32, bytes: &[u8]) -> bool {
        if format == 0 || bytes.is_empty() {
            return false;
        }
        let h_mem = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) };
        if h_mem.is_null() {
            return false;
        }
        let ptr = unsafe { GlobalLock(h_mem) };
        if ptr.is_null() {
            unsafe {
                GlobalFree(h_mem);
            }
            return false;
        }
        unsafe {
            core::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len());
            GlobalUnlock(h_mem);
            if SetClipboardData(format, h_mem).is_null() {
                GlobalFree(h_mem);
                return false;
            }
        }
        true
    }

    pub fn write_png_and_dib(png_bytes: &[u8], dib_bytes: &[u8]) -> bool {
        const PNG_NAME: [u16; 4] = [b'P' as u16, b'N' as u16, b'G' as u16, 0];
        let png_format = unsafe { RegisterClipboardFormatW(PNG_NAME.as_ptr()) };
        unsafe {
            if OpenClipboard(core::ptr::null_mut()) == 0 {
                return false;
            }
            EmptyClipboard();
            let ok_png = set_bytes(png_format, png_bytes);
            let ok_dib = set_bytes(CF_DIB, dib_bytes);
            CloseClipboard();
            ok_png || ok_dib
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::{Document, Transform2D, VectorPath};

    #[test]
    fn inline_and_spool_envelopes_round_trip_and_prune_old_spools() {
        let dir = std::env::temp_dir().join(format!("duckx-clip-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);

        // Asset-free bundle -> Inline JSON
        let mut doc = Document::new();
        let rect = doc
            .add_path(
                "Rect",
                VectorPath::rectangle(50.0, 30.0, 4.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let inline_bundle = ClipboardBundle::capture(&doc, &[rect]).unwrap();
        let env_json = encode_bundle_envelope_in_dir(&inline_bundle, &dir, "tok-1").unwrap();
        let parsed: DuckxClipboardEnvelope = serde_json::from_str(&env_json).unwrap();
        assert!(matches!(parsed.payload, EnvelopePayload::Inline { .. }));
        let decoded = decode_bundle_from_envelope(&parsed, None).unwrap();
        assert_eq!(decoded, inline_bundle);

        // Image bundle -> Spool .duckxclip + pruning
        let mut img_doc = Document::new();
        let img = img_doc
            .add_image(
                "Pic",
                16.0,
                16.0,
                b"png-bytes-test",
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let img_bundle = ClipboardBundle::capture(&img_doc, &[img]).unwrap();

        let mut last_json = String::new();
        for i in 0..10 {
            last_json =
                encode_bundle_envelope_in_dir(&img_bundle, &dir, &format!("tok-img-{i}")).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let parsed_img: DuckxClipboardEnvelope = serde_json::from_str(&last_json).unwrap();
        assert!(matches!(parsed_img.payload, EnvelopePayload::Spool { .. }));
        let decoded_img = decode_bundle_from_envelope(&parsed_img, None).unwrap();
        assert_eq!(decoded_img, img_bundle);

        let spool_count = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.path()
                    .extension()
                    .and_then(|x| x.to_str())
                    .is_some_and(|x| x == "duckxclip")
            })
            .count();
        assert!(spool_count <= MAX_SPOOL_FILES);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bmp_external_image_normalizes_to_png() {
        let img = image::RgbaImage::from_pixel(4, 3, image::Rgba([255, 0, 128, 255]));
        let mut bmp = Vec::new();
        img.write_to(&mut Cursor::new(&mut bmp), image::ImageFormat::Bmp)
            .unwrap();
        let gpui_img = gpui::Image::from_bytes(ImageFormat::BMP, bmp);
        let (png_bytes, w, h) = normalize_external_image(&gpui_img).unwrap();
        assert_eq!((w, h), (4.0, 3.0));
        assert!(png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    }

    #[test]
    fn todo_seeds_json_round_trip() {
        let seeds = vec![
            TodoTaskSeed {
                label: Arc::from("Task 1"),
                detail: Arc::from("Details"),
                completed: true,
                expanded: false,
            },
            TodoTaskSeed {
                label: Arc::from("Task 2"),
                detail: Arc::from(""),
                completed: false,
                expanded: true,
            },
        ];
        let json = encode_todo_seeds_json(&seeds).unwrap();
        let decoded = decode_todo_seeds_json(&json).unwrap();
        assert_eq!(decoded, seeds);
    }
}
