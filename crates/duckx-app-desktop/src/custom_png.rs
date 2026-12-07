//! Custom PNG library scanner, persistent settings, background thumbnail worker,
//! and Microsoft Fluent Emoji 3D pack installer.
//!
//! All PNGs live under `<config_dir>/png/`. Sub-folders become collapsible groups.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use gpui::{RenderImage, Window};
use serde::{Deserialize, Serialize};

use crate::custom_svg::{
    CACHE_CHECK_INTERVAL, CUSTOM_SVG_LARGE_GROUP_THRESHOLD, CustomAssetGroup, CustomAssetItem,
    asset_root_generation, dedup_recent_in_place, scan_asset_groups, touch_lru,
};
use crate::images::upload_bgra;
use crate::style_store::config_dir;

pub const FLUENT_EMOJI_3D_GROUP: &str = "Fluentui Emoji 3D";
pub const PNG_THUMBS_DIR_NAME: &str = ".thumbs";
pub const PNG_PICKER_THUMB_SIZE: u32 = 64;
pub const MAX_RECENT_CUSTOM_PNGS: usize = 10;

const PNG_SETTINGS_FILE: &str = "custom_png.json";
const MAX_THUMB_UPLOADS_PER_FRAME: usize = 16;
const THUMB_LRU_CAP: usize = 512;
const FLUENT_EMOJI_ZIP_URL: &str =
    "https://codeload.github.com/microsoft/fluentui-emoji/zip/refs/heads/main";

pub type CustomPngItem = CustomAssetItem;
pub type CustomPngGroup = CustomAssetGroup;

pub fn custom_png_dir() -> PathBuf {
    config_dir().join("png")
}

pub fn custom_png_settings_path() -> PathBuf {
    config_dir().join(PNG_SETTINGS_FILE)
}

pub fn png_sidecar_thumb_path(abs_path: &Path) -> Option<PathBuf> {
    Some(
        abs_path
            .parent()?
            .join(PNG_THUMBS_DIR_NAME)
            .join(abs_path.file_name()?),
    )
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomPngSettings {
    #[serde(default)]
    pub recent: Vec<String>,
    #[serde(default)]
    pub collapsed_groups: BTreeSet<String>,
    #[serde(default)]
    pub known_groups: BTreeSet<String>,
}

fn load_custom_png_settings_from(path: &Path) -> CustomPngSettings {
    let Ok(raw) = fs::read_to_string(path) else {
        return CustomPngSettings::default();
    };
    match serde_json::from_str::<CustomPngSettings>(&raw) {
        Ok(mut settings) => {
            dedup_recent_in_place(&mut settings.recent, MAX_RECENT_CUSTOM_PNGS);
            settings
        }
        Err(err) => {
            log::warn!("failed to parse {}: {err:#}", path.display());
            CustomPngSettings::default()
        }
    }
}

fn save_custom_png_settings_to(path: &Path, settings: &CustomPngSettings) {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && let Err(err) = fs::create_dir_all(parent)
    {
        log::warn!("failed to create {}: {err:#}", parent.display());
        return;
    }
    match serde_json::to_string_pretty(settings) {
        Ok(json) => {
            if let Err(err) = fs::write(path, json) {
                log::warn!("failed to write {}: {err:#}", path.display());
            }
        }
        Err(err) => log::warn!("failed to serialize custom PNG settings: {err:#}"),
    }
}

pub fn scan_custom_png_groups(root: &Path) -> Vec<CustomPngGroup> {
    scan_asset_groups(root, "png")
}

pub struct CustomPngLibrary {
    root: PathBuf,
    settings_path: PathBuf,
    groups: Vec<CustomPngGroup>,
    by_rel: HashMap<String, CustomPngItem>,
    last_check: Option<Instant>,
    root_generation: Option<u64>,
    force_reload: bool,
    pub settings: CustomPngSettings,
}

impl CustomPngLibrary {
    pub fn load() -> Self {
        Self::with_paths(custom_png_dir(), custom_png_settings_path())
    }

    pub fn with_paths(root: PathBuf, settings_path: PathBuf) -> Self {
        let settings = load_custom_png_settings_from(&settings_path);
        Self {
            root,
            settings_path,
            groups: Vec::new(),
            by_rel: HashMap::new(),
            last_check: None,
            root_generation: None,
            force_reload: true,
            settings,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn invalidate(&mut self) {
        self.last_check = None;
        self.root_generation = None;
        self.force_reload = true;
    }

    pub fn ensure_refreshed(&mut self) {
        let now = Instant::now();
        let due = self
            .last_check
            .map(|t| now.duration_since(t) >= CACHE_CHECK_INTERVAL)
            .unwrap_or(true);
        if !due && !self.force_reload && self.root_generation.is_some() {
            return;
        }
        self.last_check = Some(now);
        let hash_gen = asset_root_generation(&self.root);
        if !self.force_reload && self.root_generation == Some(hash_gen) {
            return;
        }

        let groups = scan_custom_png_groups(&self.root);
        let mut by_rel = HashMap::new();
        let mut changed = false;
        for group in &groups {
            if !self.settings.known_groups.contains(&group.name) {
                self.settings.known_groups.insert(group.name.clone());
                changed = true;
                if group.items.len() > CUSTOM_SVG_LARGE_GROUP_THRESHOLD {
                    self.settings.collapsed_groups.insert(group.name.clone());
                }
            }
            for item in &group.items {
                by_rel.insert(item.rel_path.clone(), item.clone());
            }
        }
        self.groups = groups;
        self.by_rel = by_rel;
        self.root_generation = Some(hash_gen);
        self.force_reload = false;
        if changed {
            save_custom_png_settings_to(&self.settings_path, &self.settings);
        }
    }

    pub fn groups(&mut self) -> &[CustomPngGroup] {
        self.ensure_refreshed();
        &self.groups
    }

    pub fn item(&mut self, rel_path: &str) -> Option<&CustomPngItem> {
        self.ensure_refreshed();
        self.by_rel.get(rel_path)
    }

    pub fn recent_items(&mut self) -> Vec<CustomPngItem> {
        self.ensure_refreshed();
        self.settings
            .recent
            .iter()
            .filter_map(|rel| self.by_rel.get(rel).cloned())
            .collect()
    }

    pub fn note_used(&mut self, rel_path: &str) {
        if rel_path.is_empty() {
            return;
        }
        self.settings.recent.retain(|p| p != rel_path);
        self.settings.recent.insert(0, rel_path.to_string());
        self.settings.recent.truncate(MAX_RECENT_CUSTOM_PNGS);
        save_custom_png_settings_to(&self.settings_path, &self.settings);
    }

    pub fn toggle_group_collapsed(&mut self, group_name: &str) {
        if self.settings.collapsed_groups.contains(group_name) {
            self.settings.collapsed_groups.remove(group_name);
        } else {
            self.settings
                .collapsed_groups
                .insert(group_name.to_string());
        }
        save_custom_png_settings_to(&self.settings_path, &self.settings);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PngThumbKey {
    pub rel_path: String,
    pub mtime_secs: u64,
}

struct PngThumbJob {
    key: PngThumbKey,
    abs_path: PathBuf,
}

struct PngThumbResult {
    key: PngThumbKey,
    bgra: Option<(u32, u32, Vec<u8>)>,
}

#[derive(Default)]
struct PngThumbQueueState {
    queue: VecDeque<PngThumbJob>,
    queued_keys: HashSet<PngThumbKey>,
    shutdown: bool,
}

enum PngThumbSlot {
    Pending,
    Ready(Arc<RenderImage>),
    Failed,
}

pub struct PngThumbCache {
    slots: HashMap<PngThumbKey, PngThumbSlot>,
    ready_queue: VecDeque<(PngThumbKey, (u32, u32, Vec<u8>))>,
    lru: VecDeque<PngThumbKey>,
    shared: Arc<(Mutex<PngThumbQueueState>, Condvar)>,
    rx: Receiver<PngThumbResult>,
    tx: mpsc::Sender<PngThumbResult>,
    workers: Vec<JoinHandle<()>>,
}

impl Default for PngThumbCache {
    fn default() -> Self {
        Self::new()
    }
}

impl PngThumbCache {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            slots: HashMap::new(),
            ready_queue: VecDeque::new(),
            lru: VecDeque::new(),
            shared: Arc::new((Mutex::new(PngThumbQueueState::default()), Condvar::new())),
            rx,
            tx,
            workers: Vec::new(),
        }
    }

    fn ensure_workers(&mut self) {
        if !self.workers.is_empty() {
            return;
        }
        for idx in 0..2 {
            let shared = Arc::clone(&self.shared);
            let tx = self.tx.clone();
            if let Ok(handle) = std::thread::Builder::new()
                .name(format!("duckx-png-thumb-{idx}"))
                .spawn(move || png_thumb_worker_loop(&shared, &tx))
            {
                self.workers.push(handle);
            }
        }
    }

    pub fn request(&mut self, key: PngThumbKey, abs_path: &Path) {
        if self.slots.contains_key(&key) {
            return;
        }
        self.ensure_workers();
        self.slots.insert(key.clone(), PngThumbSlot::Pending);
        let (lock, cvar) = &*self.shared;
        if let Ok(mut state) = lock.lock()
            && state.queued_keys.insert(key.clone())
        {
            // Push to back and pop from back (LIFO) so recently scrolled-in cells render first.
            state.queue.push_back(PngThumbJob {
                key,
                abs_path: abs_path.to_path_buf(),
            });
            cvar.notify_one();
        }
    }

    pub fn get(&mut self, key: &PngThumbKey) -> Option<Arc<RenderImage>> {
        let tex = match self.slots.get(key) {
            Some(PngThumbSlot::Ready(tex)) => Arc::clone(tex),
            _ => return None,
        };
        touch_lru(&mut self.lru, key.clone());
        Some(tex)
    }

    pub fn poll_uploads(&mut self, window: &mut Window) -> bool {
        loop {
            match self.rx.try_recv() {
                Ok(res) => match res.bgra {
                    Some(bgra) => self.ready_queue.push_back((res.key, bgra)),
                    None => {
                        self.slots.insert(res.key, PngThumbSlot::Failed);
                    }
                },
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }

        let mut uploads_left = MAX_THUMB_UPLOADS_PER_FRAME;
        while uploads_left > 0 {
            let Some((key, (w, h, bgra))) = self.ready_queue.pop_front() else {
                break;
            };
            if let Some(tex) = upload_bgra(w, h, bgra) {
                self.slots.insert(key.clone(), PngThumbSlot::Ready(tex));
                touch_lru(&mut self.lru, key);
                while self.lru.len() > THUMB_LRU_CAP {
                    if let Some(old_key) = self.lru.pop_front()
                        && let Some(PngThumbSlot::Ready(old_tex)) = self.slots.remove(&old_key)
                    {
                        let _ = window.drop_image(old_tex);
                    }
                }
            } else {
                self.slots.insert(key, PngThumbSlot::Failed);
            }
            uploads_left -= 1;
        }

        !self.ready_queue.is_empty()
            || self
                .slots
                .values()
                .any(|slot| matches!(slot, PngThumbSlot::Pending))
    }
}

impl Drop for PngThumbCache {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.shutdown = true;
            state.queue.clear();
            state.queued_keys.clear();
            cvar.notify_all();
        }
        for handle in self.workers.drain(..) {
            let _ = handle.join();
        }
    }
}

fn png_thumb_worker_loop(
    shared: &Arc<(Mutex<PngThumbQueueState>, Condvar)>,
    tx: &mpsc::Sender<PngThumbResult>,
) {
    let (lock, cvar) = &**shared;
    loop {
        let job = {
            let Ok(mut state) = lock.lock() else {
                break;
            };
            loop {
                if state.shutdown {
                    return;
                }
                if let Some(job) = state.queue.pop_back() {
                    state.queued_keys.remove(&job.key);
                    break job;
                }
                let Ok(guard) = cvar.wait(state) else {
                    return;
                };
                state = guard;
            }
        };

        let bgra = decode_png_thumb_bgra(&job.abs_path, PNG_PICKER_THUMB_SIZE);
        let _ = tx.send(PngThumbResult { key: job.key, bgra });
    }
}

pub fn decode_png_thumb_bgra(abs_path: &Path, target_edge: u32) -> Option<(u32, u32, Vec<u8>)> {
    let target_edge = target_edge.max(1);
    let sidecar = png_sidecar_thumb_path(abs_path).filter(|p| p.is_file());
    let loaded = sidecar
        .as_deref()
        .and_then(|p| image::open(p).ok())
        .or_else(|| image::open(abs_path).ok())?;
    let rgba = loaded.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let (out_w, out_h, resized) = if w.max(h) > target_edge {
        let (tw, th) = duckx_render::fit_thumbnail_dimensions(w, h, target_edge);
        let buf = duckx_render::resize_rgba_premultiplied(
            rgba.as_raw(),
            w,
            h,
            tw,
            th,
            image::imageops::FilterType::Triangle,
        )?;
        (tw, th, buf)
    } else {
        (w, h, rgba.into_raw())
    };
    let bgra = duckx_render::rgba_to_gpu_bgra(out_w, out_h, &resized)?;
    Some((out_w, out_h, bgra))
}

#[derive(Clone, Debug)]
pub enum FluentEmojiProgress {
    Downloading { received: u64, total: Option<u64> },
    Extracting { done: u32, total: u32 },
}

impl FluentEmojiProgress {
    pub fn label(&self) -> String {
        match self {
            Self::Downloading { received, total } => {
                let recv_mb = *received as f64 / (1024.0 * 1024.0);
                if let Some(total) = *total
                    && total > 0
                {
                    let total_mb = total as f64 / (1024.0 * 1024.0);
                    let pct = ((*received as f64 / total as f64) * 100.0).clamp(0.0, 100.0);
                    return format!("Downloading… {pct:.0}% ({recv_mb:.0}/{total_mb:.0} MB)");
                }
                format!("Downloading… {recv_mb:.0} MB")
            }
            Self::Extracting { done, total } => {
                if *total == 0 {
                    "Extracting…".to_string()
                } else {
                    let pct = ((*done as f64 / *total as f64) * 100.0).clamp(0.0, 100.0);
                    format!("Extracting… {pct:.0}% ({done}/{total})")
                }
            }
        }
    }

    pub fn fraction(&self) -> f32 {
        match self {
            Self::Downloading { received, total } => {
                if let Some(total) = *total
                    && total > 0
                {
                    (*received as f32 / total as f32).clamp(0.0, 1.0) * 0.7
                } else {
                    0.05
                }
            }
            Self::Extracting { done, total } => {
                if *total == 0 {
                    0.75
                } else {
                    0.7 + ((*done as f32 / *total as f32).clamp(0.0, 1.0) * 0.3)
                }
            }
        }
    }
}

pub(crate) fn is_3d_png_entry(name: &str) -> bool {
    let normalized = name.replace('\\', "/");
    if !normalized.to_ascii_lowercase().ends_with(".png") {
        return false;
    }
    normalized.split('/').any(|seg| seg == "3D")
}

/// Blocking download and extraction of Microsoft Fluent Emoji 3D PNGs into `<png_root>/Fluentui Emoji 3D`.
/// Call from a background thread only.
pub fn download_fluent_emoji_3d_blocking(
    png_root: &Path,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(FluentEmojiProgress),
) -> Result<usize, String> {
    let dest = png_root.join(FLUENT_EMOJI_3D_GROUP);
    fs::create_dir_all(&dest)
        .map_err(|err| format!("Could not create {}: {err}", dest.display()))?;

    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(60 * 30))
        .user_agent(concat!("duckx-canvas/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|err| format!("HTTP client error: {err}"))?;

    let mut response = client
        .get(FLUENT_EMOJI_ZIP_URL)
        .send()
        .map_err(|err| format!("Failed to download Fluent Emoji: {err}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "Failed to download Fluent Emoji: HTTP {}",
            response.status()
        ));
    }
    let total = response.content_length();

    let tmp_dir = tempfile::tempdir().map_err(|err| format!("Temp dir error: {err}"))?;
    let zip_path = tmp_dir.path().join("fluentui-emoji.zip");
    let mut out = File::create(&zip_path).map_err(|err| format!("Temp file error: {err}"))?;

    let mut buf = [0u8; 64 * 1024];
    let mut received = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".to_string());
        }
        let n = response
            .read(&mut buf)
            .map_err(|err| format!("Download interrupted: {err}"))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])
            .map_err(|err| format!("Failed to write download: {err}"))?;
        received = received.saturating_add(n as u64);
        on_progress(FluentEmojiProgress::Downloading { received, total });
    }
    out.flush()
        .map_err(|err| format!("Failed to finalize download: {err}"))?;
    drop(out);

    let file = File::open(&zip_path).map_err(|err| format!("Failed to open zip: {err}"))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|err| format!("Invalid zip archive: {err}"))?;

    let mut png_indices = Vec::new();
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|err| format!("Zip read error: {err}"))?;
        if !entry.is_dir()
            && let Ok(name) = entry.name()
            && is_3d_png_entry(&name)
        {
            png_indices.push(i);
        }
    }
    if png_indices.is_empty() {
        return Err("No 3D PNG files found in Fluent Emoji archive".to_string());
    }

    let thumbs_dir = dest.join(PNG_THUMBS_DIR_NAME);
    fs::create_dir_all(&thumbs_dir)
        .map_err(|err| format!("Could not create {}: {err}", thumbs_dir.display()))?;

    let total_pngs = png_indices.len() as u32;
    let mut extracted = 0usize;
    for (idx, &i) in png_indices.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".to_string());
        }
        let mut entry = archive
            .by_index(i)
            .map_err(|err| format!("Zip read error: {err}"))?;
        let Ok(entry_name) = entry.name() else {
            continue;
        };
        let Some(file_name) = Path::new(&*entry_name)
            .file_name()
            .and_then(|n| n.to_str())
            .map(|s| s.to_string())
        else {
            continue;
        };
        if file_name.starts_with('.') {
            continue;
        }
        let mut png_bytes = Vec::new();
        entry
            .read_to_end(&mut png_bytes)
            .map_err(|err| format!("Failed to extract {file_name}: {err}"))?;
        let out_path = dest.join(&file_name);
        fs::write(&out_path, &png_bytes)
            .map_err(|err| format!("Failed to write {file_name}: {err}"))?;

        if let Ok(img) = image::load_from_memory(&png_bytes) {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            let (tw, th) = duckx_render::fit_thumbnail_dimensions(w, h, PNG_PICKER_THUMB_SIZE);
            let thumb_path = thumbs_dir.join(&file_name);
            if let Some(resized) = duckx_render::resize_rgba_premultiplied(
                rgba.as_raw(),
                w,
                h,
                tw,
                th,
                image::imageops::FilterType::Triangle,
            ) && let Some(thumb_img) = image::RgbaImage::from_raw(tw, th, resized)
                && let Err(err) = thumb_img.save(&thumb_path)
            {
                log::warn!("Fluent emoji thumb failed for {file_name}: {err}");
            }
        } else {
            log::warn!("Fluent emoji thumb decode failed for {file_name}");
        }

        extracted += 1;
        on_progress(FluentEmojiProgress::Extracting {
            done: (idx as u32).saturating_add(1),
            total: total_pngs,
        });
    }

    Ok(extracted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("duckx-custom-png-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_test_png(path: &Path, w: u32, h: u32, color: [u8; 4]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let img = ImageBuffer::from_pixel(w, h, Rgba(color));
        img.save(path).unwrap();
    }

    #[test]
    fn scan_png_groups_ignores_thumbs_and_pins_uncategorized() {
        let root = temp_dir("scan");
        write_test_png(&root.join("top.png"), 4, 4, [255, 0, 0, 255]);
        write_test_png(&root.join(".hidden.png"), 4, 4, [0, 0, 0, 255]);
        write_test_png(&root.join("Stickers/star.png"), 4, 4, [0, 255, 0, 255]);
        write_test_png(
            &root.join("Stickers/.thumbs/star.png"),
            4,
            4,
            [0, 255, 0, 255],
        );
        write_test_png(&root.join("Badges/pro.png"), 4, 4, [0, 0, 255, 255]);
        fs::write(root.join("readme.txt"), "skip").unwrap();

        let groups = scan_custom_png_groups(&root);
        let names: Vec<&str> = groups.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, vec!["Uncategorized", "Badges", "Stickers"]);
        assert_eq!(groups[0].items.len(), 1);
        assert_eq!(groups[2].items.len(), 1);
        assert_eq!(groups[2].items[0].rel_path, "Stickers/star.png");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn custom_png_settings_recent_and_auto_collapse_persist() {
        let dir = temp_dir("settings");
        let png_root = dir.join("png");
        fs::create_dir_all(png_root.join("Huge")).unwrap();
        for i in 0..205 {
            fs::write(png_root.join("Huge").join(format!("item-{i:03}.png")), b"x").unwrap();
        }
        let settings_path = dir.join("custom_png.json");

        let mut lib = CustomPngLibrary::with_paths(png_root, settings_path.clone());
        lib.ensure_refreshed();
        assert!(lib.settings.known_groups.contains("Huge"));
        assert!(lib.settings.collapsed_groups.contains("Huge"));

        for i in 0..12 {
            lib.note_used(&format!("Huge/item-{i:03}.png"));
        }
        lib.note_used("Huge/item-003.png");
        assert_eq!(lib.settings.recent.len(), MAX_RECENT_CUSTOM_PNGS);
        assert_eq!(lib.settings.recent[0], "Huge/item-003.png");

        let reloaded = load_custom_png_settings_from(&settings_path);
        assert_eq!(reloaded.recent, lib.settings.recent);
        assert!(reloaded.collapsed_groups.contains("Huge"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn is_3d_png_entry_filters_correctly() {
        assert!(is_3d_png_entry(
            "fluentui-emoji-main/assets/Fire/3D/fire_3d.png"
        ));
        assert!(is_3d_png_entry(
            "fluentui-emoji-main\\assets\\1st place medal\\3D\\first_place_medal_3d.png"
        ));
        assert!(!is_3d_png_entry(
            "fluentui-emoji-main/assets/Fire/Color/fire_color.svg"
        ));
        assert!(!is_3d_png_entry(
            "fluentui-emoji-main/assets/Fire/Flat/fire_flat.svg"
        ));
        assert!(!is_3d_png_entry("fluentui-emoji-main/docs/banner.png"));
    }

    #[test]
    fn decode_png_thumb_bgra_prefers_sidecar_and_downscales_large_png() {
        let root = temp_dir("thumb");
        let main_path = root.join("Pack/hero.png");
        let sidecar_path = root.join("Pack/.thumbs/hero.png");
        // Blue main image (128x128), Red sidecar (16x16).
        write_test_png(&main_path, 128, 128, [0, 0, 255, 255]);
        write_test_png(&sidecar_path, 16, 16, [255, 0, 0, 255]);

        let (sw, sh, s_bgra) = decode_png_thumb_bgra(&main_path, PNG_PICKER_THUMB_SIZE).unwrap();
        assert_eq!((sw, sh), (16, 16));
        assert_eq!(&s_bgra[..4], &[0, 0, 255, 255]); // Red RGBA -> [0, 0, 255, 255] BGRA

        fs::remove_file(&sidecar_path).unwrap();
        let (mw, mh, m_bgra) = decode_png_thumb_bgra(&main_path, PNG_PICKER_THUMB_SIZE).unwrap();
        assert_eq!((mw, mh), (PNG_PICKER_THUMB_SIZE, PNG_PICKER_THUMB_SIZE));
        assert_eq!(m_bgra.len(), (mw * mh * 4) as usize);

        let _ = fs::remove_dir_all(&root);
    }
}
