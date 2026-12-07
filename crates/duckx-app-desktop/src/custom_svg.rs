//! Custom SVG library scanner, persistent settings, background thumbnail worker,
//! and canvas vector-rasterization cache.
//!
//! All SVGs are user-supplied in `<config_dir>/svg/` (no built-in icon sets).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use duckx_core::{AssetId, Document, Rgba};
use duckx_render::{
    MAX_SVG_BYTES, SvgTree, parse_svg_tree, rasterize_svg_bgra, rasterize_svg_thumbnail_bgra,
};
use gpui::{RenderImage, Window};
use gpui_duckx::CanvasHitMask;
use serde::{Deserialize, Serialize};

use crate::images::upload_bgra;
use crate::style_store::config_dir;

pub const CUSTOM_SVG_UNCATEGORIZED: &str = "Uncategorized";
pub const CUSTOM_SVG_LARGE_GROUP_THRESHOLD: usize = 200;
pub const MAX_RECENT_CUSTOM_SVGS: usize = 10;

const SVG_SETTINGS_FILE: &str = "custom_svg.json";
pub(crate) const CACHE_CHECK_INTERVAL: Duration = Duration::from_millis(1500);
const THUMB_EDGE_PX: u32 = 64;
const MAX_THUMB_UPLOADS_PER_FRAME: usize = 16;
const THUMB_LRU_CAP: usize = 512;
const CANVAS_TEXTURE_LRU_CAP: usize = 128;
const MAX_SVG_RASTERS_PER_FRAME: usize = 2;
const CANVAS_MAX_UNROTATED_EDGE: u32 = 2048;
const CANVAS_MAX_ROTATED_EDGE: u32 = 1024;
const CANVAS_HIT_MASK_MAX_EDGE: u32 = 256;
const CANVAS_HIT_MASK_ALPHA_THRESHOLD: u8 = 8;

pub fn custom_svg_dir() -> PathBuf {
    config_dir().join("svg")
}

pub fn custom_svg_settings_path() -> PathBuf {
    config_dir().join(SVG_SETTINGS_FILE)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomSvgSettings {
    #[serde(default = "default_true")]
    pub preserve_colors: bool,
    #[serde(default)]
    pub recent: Vec<String>,
    #[serde(default)]
    pub collapsed_groups: BTreeSet<String>,
    #[serde(default)]
    pub known_groups: BTreeSet<String>,
}

fn default_true() -> bool {
    true
}

impl Default for CustomSvgSettings {
    fn default() -> Self {
        Self {
            preserve_colors: true,
            recent: Vec::new(),
            collapsed_groups: BTreeSet::new(),
            known_groups: BTreeSet::new(),
        }
    }
}

fn load_custom_svg_settings_from(path: &Path) -> CustomSvgSettings {
    let Ok(raw) = fs::read_to_string(path) else {
        return CustomSvgSettings::default();
    };
    match serde_json::from_str::<CustomSvgSettings>(&raw) {
        Ok(mut settings) => {
            dedup_recent_in_place(&mut settings.recent, MAX_RECENT_CUSTOM_SVGS);
            settings
        }
        Err(err) => {
            log::warn!("failed to parse {}: {err:#}", path.display());
            CustomSvgSettings::default()
        }
    }
}

fn save_custom_svg_settings_to(path: &Path, settings: &CustomSvgSettings) {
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
        Err(err) => log::warn!("failed to serialize custom SVG settings: {err:#}"),
    }
}

pub(crate) fn dedup_recent_in_place(recent: &mut Vec<String>, max: usize) {
    let mut seen = HashSet::new();
    recent.retain(|item| !item.is_empty() && seen.insert(item.clone()));
    recent.truncate(max);
}

pub fn open_folder_in_file_manager(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path)
        .map_err(|err| format!("Could not create folder {}: {err}", path.display()))?;
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(path)
            .spawn()
            .map_err(|err| err.to_string())?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(path)
            .spawn()
            .map_err(|err| err.to_string())?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map_err(|err| err.to_string())?;
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomAssetItem {
    pub rel_path: String,
    pub abs_path: PathBuf,
    pub display_name: String,
    pub mtime_secs: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomAssetGroup {
    pub name: String,
    pub items: Vec<CustomAssetItem>,
}

pub type CustomSvgItem = CustomAssetItem;
pub type CustomSvgGroup = CustomAssetGroup;

pub fn scan_custom_svg_groups(root: &Path) -> Vec<CustomSvgGroup> {
    scan_asset_groups(root, "svg")
}

pub(crate) fn scan_asset_groups(root: &Path, extension: &str) -> Vec<CustomAssetGroup> {
    if !root.is_dir() {
        return Vec::new();
    }
    let mut buckets: BTreeMap<String, Vec<CustomAssetItem>> = BTreeMap::new();
    walk_asset_dir(root, root, extension, &mut buckets);

    for items in buckets.values_mut() {
        items.sort_by(|a, b| {
            a.display_name
                .to_ascii_lowercase()
                .cmp(&b.display_name.to_ascii_lowercase())
                .then_with(|| a.rel_path.cmp(&b.rel_path))
        });
    }

    let mut groups: Vec<CustomAssetGroup> = buckets
        .into_iter()
        .map(|(name, items)| CustomAssetGroup { name, items })
        .collect();
    groups.sort_by(|a, b| {
        let a_default = a.name == CUSTOM_SVG_UNCATEGORIZED;
        let b_default = b.name == CUSTOM_SVG_UNCATEGORIZED;
        match (a_default, b_default) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => a
                .name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
                .then_with(|| a.name.cmp(&b.name)),
        }
    });
    groups
}

fn walk_asset_dir(
    dir: &Path,
    root: &Path,
    extension: &str,
    buckets: &mut BTreeMap<String, Vec<CustomAssetItem>>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if file_name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            walk_asset_dir(&path, root, extension, buckets);
            continue;
        }
        if !path.is_file()
            || !path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case(extension))
        {
            continue;
        }
        let Ok(rel) = path.strip_prefix(root) else {
            continue;
        };
        let rel_path = rel.to_string_lossy().replace('\\', "/");
        let group_name = rel
            .parent()
            .and_then(|p| p.to_str())
            .map(|s| s.replace('\\', "/"))
            .unwrap_or_default();
        let key = if group_name.is_empty() {
            CUSTOM_SVG_UNCATEGORIZED.to_string()
        } else {
            group_name
        };
        let display_name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(file_name)
            .to_string();
        let mtime_secs = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .map(system_time_secs)
            .unwrap_or(0);
        buckets.entry(key).or_default().push(CustomAssetItem {
            rel_path,
            abs_path: path,
            display_name,
            mtime_secs,
        });
    }
}

pub(crate) fn asset_root_generation(root: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(root) else {
        return 0;
    };
    let mut items: Vec<_> = entries.flatten().collect();
    items.sort_by_key(|e| e.file_name());

    let mut hash_gen = 0x9e37_79b9_7f4a_7c15_u64;
    for entry in items {
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if name.starts_with('.') {
            continue;
        }
        let modified = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .map(system_time_secs)
            .unwrap_or(0);
        hash_gen = hash_gen.wrapping_mul(31).wrapping_add(modified);
        hash_gen = hash_gen
            .wrapping_mul(31)
            .wrapping_add(fnv1a64(name.as_bytes()));
        if path.is_dir() {
            let file_count = fs::read_dir(&path)
                .map(|rd| {
                    rd.flatten()
                        .filter(|e| e.file_name().to_str().is_some_and(|n| !n.starts_with('.')))
                        .count()
                })
                .unwrap_or(0) as u64;
            hash_gen = hash_gen.wrapping_mul(31).wrapping_add(file_count);
        } else {
            hash_gen = hash_gen.wrapping_add(1);
        }
    }
    hash_gen
}

fn system_time_secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}

pub struct CustomSvgLibrary {
    root: PathBuf,
    settings_path: PathBuf,
    groups: Vec<CustomSvgGroup>,
    by_rel: HashMap<String, CustomSvgItem>,
    last_check: Option<Instant>,
    root_generation: Option<u64>,
    force_reload: bool,
    pub settings: CustomSvgSettings,
}

impl CustomSvgLibrary {
    pub fn load() -> Self {
        Self::with_paths(custom_svg_dir(), custom_svg_settings_path())
    }

    pub fn with_paths(root: PathBuf, settings_path: PathBuf) -> Self {
        let settings = load_custom_svg_settings_from(&settings_path);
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

        let groups = scan_custom_svg_groups(&self.root);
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
            save_custom_svg_settings_to(&self.settings_path, &self.settings);
        }
    }

    pub fn groups(&mut self) -> &[CustomSvgGroup] {
        self.ensure_refreshed();
        &self.groups
    }

    pub fn item(&mut self, rel_path: &str) -> Option<&CustomSvgItem> {
        self.ensure_refreshed();
        self.by_rel.get(rel_path)
    }

    pub fn recent_items(&mut self) -> Vec<CustomSvgItem> {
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
        self.settings.recent.truncate(MAX_RECENT_CUSTOM_SVGS);
        save_custom_svg_settings_to(&self.settings_path, &self.settings);
    }

    pub fn toggle_preserve_colors(&mut self) -> bool {
        self.settings.preserve_colors = !self.settings.preserve_colors;
        save_custom_svg_settings_to(&self.settings_path, &self.settings);
        self.settings.preserve_colors
    }

    pub fn toggle_group_collapsed(&mut self, group_name: &str) {
        if self.settings.collapsed_groups.contains(group_name) {
            self.settings.collapsed_groups.remove(group_name);
        } else {
            self.settings
                .collapsed_groups
                .insert(group_name.to_string());
        }
        save_custom_svg_settings_to(&self.settings_path, &self.settings);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SvgThumbKey {
    pub rel_path: String,
    pub mtime_secs: u64,
    pub tint: Option<[u8; 4]>,
}

struct ThumbJob {
    key: SvgThumbKey,
    abs_path: PathBuf,
}

struct ThumbResult {
    key: SvgThumbKey,
    bgra: Option<(u32, u32, Vec<u8>)>,
}

#[derive(Default)]
struct ThumbQueueState {
    queue: VecDeque<ThumbJob>,
    queued_keys: HashSet<SvgThumbKey>,
    shutdown: bool,
}

enum ThumbSlot {
    Pending,
    Ready(Arc<RenderImage>),
    Failed,
}

pub struct SvgThumbCache {
    slots: HashMap<SvgThumbKey, ThumbSlot>,
    ready_queue: VecDeque<(SvgThumbKey, (u32, u32, Vec<u8>))>,
    lru: VecDeque<SvgThumbKey>,
    shared: Arc<(Mutex<ThumbQueueState>, Condvar)>,
    rx: Receiver<ThumbResult>,
    tx: mpsc::Sender<ThumbResult>,
    workers: Vec<JoinHandle<()>>,
}

impl Default for SvgThumbCache {
    fn default() -> Self {
        Self::new()
    }
}

impl SvgThumbCache {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            slots: HashMap::new(),
            ready_queue: VecDeque::new(),
            lru: VecDeque::new(),
            shared: Arc::new((Mutex::new(ThumbQueueState::default()), Condvar::new())),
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
                .name(format!("duckx-svg-thumb-{idx}"))
                .spawn(move || thumb_worker_loop(&shared, &tx))
            {
                self.workers.push(handle);
            }
        }
    }

    pub fn request(&mut self, key: SvgThumbKey, abs_path: &Path) {
        if self.slots.contains_key(&key) {
            return;
        }
        self.ensure_workers();
        self.slots.insert(key.clone(), ThumbSlot::Pending);
        let (lock, cvar) = &*self.shared;
        if let Ok(mut state) = lock.lock()
            && state.queued_keys.insert(key.clone())
        {
            // Push to back and pop from back (LIFO) so visible tiles scroll-requested last run first.
            state.queue.push_back(ThumbJob {
                key,
                abs_path: abs_path.to_path_buf(),
            });
            cvar.notify_one();
        }
    }

    pub fn get(&mut self, key: &SvgThumbKey) -> Option<Arc<RenderImage>> {
        let tex = match self.slots.get(key) {
            Some(ThumbSlot::Ready(tex)) => Arc::clone(tex),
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
                        self.slots.insert(res.key, ThumbSlot::Failed);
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
                self.slots.insert(key.clone(), ThumbSlot::Ready(tex));
                touch_lru(&mut self.lru, key);
                while self.lru.len() > THUMB_LRU_CAP {
                    if let Some(old_key) = self.lru.pop_front()
                        && let Some(ThumbSlot::Ready(old_tex)) = self.slots.remove(&old_key)
                    {
                        let _ = window.drop_image(old_tex);
                    }
                }
            } else {
                self.slots.insert(key, ThumbSlot::Failed);
            }
            uploads_left -= 1;
        }

        !self.ready_queue.is_empty()
            || self
                .slots
                .values()
                .any(|slot| matches!(slot, ThumbSlot::Pending))
    }
}

impl Drop for SvgThumbCache {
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

fn thumb_worker_loop(
    shared: &Arc<(Mutex<ThumbQueueState>, Condvar)>,
    tx: &mpsc::Sender<ThumbResult>,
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

        let bgra = fs::read(&job.abs_path)
            .ok()
            .filter(|b| !b.is_empty() && b.len() <= MAX_SVG_BYTES)
            .and_then(|bytes| rasterize_svg_thumbnail_bgra(&bytes, THUMB_EDGE_PX, job.key.tint));
        let _ = tx.send(ThumbResult { key: job.key, bgra });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct SvgTextureKey {
    asset: AssetId,
    res_bucket: u32,
    aspect_q: u16,
    rot_deg: i16,
    tint: Option<[u8; 4]>,
}

#[derive(Clone)]
pub struct SvgCanvasFrame {
    pub texture: Arc<RenderImage>,
    pub hit_mask: Option<CanvasHitMask>,
}

#[derive(Default)]
pub struct SvgCanvasCache {
    trees: HashMap<AssetId, Option<Arc<SvgTree>>>,
    textures: HashMap<SvgTextureKey, SvgCanvasFrame>,
    hit_masks: HashMap<(AssetId, u16, i16), Option<CanvasHitMask>>,
    lru: VecDeque<SvgTextureKey>,
    pending_drops: Vec<Arc<RenderImage>>,
    rasters_this_frame: usize,
    has_deferred: bool,
    defer_upgrade: bool,
}

impl SvgCanvasCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn begin_frame(&mut self, defer_upgrade: bool) {
        self.rasters_this_frame = 0;
        self.has_deferred = false;
        self.defer_upgrade = defer_upgrade;
    }

    pub fn has_deferred(&self) -> bool {
        self.has_deferred
    }

    pub fn flush_drops(&mut self, window: &mut Window) {
        for tex in self.pending_drops.drain(..) {
            let _ = window.drop_image(tex);
        }
    }

    pub fn retain_live(&mut self, window: &mut Window, live: &HashSet<AssetId>) {
        self.flush_drops(window);
        self.trees.retain(|id, _| live.contains(id));
        self.hit_masks.retain(|(id, _, _), _| live.contains(id));
        let stale: Vec<SvgTextureKey> = self
            .textures
            .keys()
            .copied()
            .filter(|k| !live.contains(&k.asset))
            .collect();
        for key in stale {
            if let Some(frame) = self.textures.remove(&key) {
                let _ = window.drop_image(frame.texture);
            }
            self.lru.retain(|k| *k != key);
        }
    }

    fn fallback_frame(&self, target: &SvgTextureKey) -> Option<(SvgTextureKey, SvgCanvasFrame)> {
        self.textures
            .iter()
            .filter(|(k, _)| {
                k.asset == target.asset
                    && k.aspect_q == target.aspect_q
                    && k.rot_deg == target.rot_deg
                    && k.tint == target.tint
            })
            .max_by_key(|(k, _)| k.res_bucket)
            .map(|(k, frame)| (*k, frame.clone()))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn frame(
        &mut self,
        document: &Document,
        asset: AssetId,
        screen_w: f32,
        screen_h: f32,
        rotation_degrees: f32,
        preserve_colors: bool,
        color: Rgba,
    ) -> Option<SvgCanvasFrame> {
        if !screen_w.is_finite() || !screen_h.is_finite() || screen_w <= 0.0 || screen_h <= 0.0 {
            return None;
        }
        let rot_deg = quantize_rotation_deg(rotation_degrees);
        let max_edge = if rot_deg == 0 {
            CANVAS_MAX_UNROTATED_EDGE
        } else {
            CANVAS_MAX_ROTATED_EDGE
        };
        let res_bucket = quantize_res_bucket(screen_w.max(screen_h), max_edge);
        let aspect_q = ((screen_w / screen_h.max(1e-3)) * 100.0)
            .round()
            .clamp(1.0, 65000.0) as u16;
        let tint = (!preserve_colors).then(|| rgba_to_u8(color));
        let key = SvgTextureKey {
            asset,
            res_bucket,
            aspect_q,
            rot_deg,
            tint,
        };
        if let Some(frame) = self.textures.get(&key) {
            let frame = frame.clone();
            touch_lru(&mut self.lru, key);
            return Some(frame);
        }
        if let Some((fb_key, fb_frame)) = self.fallback_frame(&key)
            && (self.defer_upgrade || self.rasters_this_frame >= MAX_SVG_RASTERS_PER_FRAME)
        {
            self.has_deferred = true;
            touch_lru(&mut self.lru, fb_key);
            return Some(fb_frame);
        }

        let tree = self.get_or_parse_tree(document, asset)?;
        let long = screen_w.max(screen_h).max(1.0);
        let scale = res_bucket as f32 / long;
        let target_w = (screen_w * scale).max(1.0);
        let target_h = (screen_h * scale).max(1.0);
        let (w, h, bgra) =
            rasterize_svg_bgra(&tree, target_w, target_h, rot_deg as f32, tint, max_edge)?;
        let mask_key = (asset, aspect_q, rot_deg);
        let hit_mask = if let Some(cached_mask) = self.hit_masks.get(&mask_key) {
            cached_mask.clone()
        } else {
            let mask = CanvasHitMask::from_bgra_alpha(
                w,
                h,
                &bgra,
                CANVAS_HIT_MASK_MAX_EDGE,
                CANVAS_HIT_MASK_ALPHA_THRESHOLD,
            );
            self.hit_masks.insert(mask_key, mask.clone());
            mask
        };
        let texture = upload_bgra(w, h, bgra)?;
        self.rasters_this_frame += 1;
        let frame = SvgCanvasFrame { texture, hit_mask };
        self.textures.insert(key, frame.clone());
        touch_lru(&mut self.lru, key);
        while self.lru.len() > CANVAS_TEXTURE_LRU_CAP {
            if let Some(old_key) = self.lru.pop_front()
                && let Some(old_frame) = self.textures.remove(&old_key)
            {
                self.pending_drops.push(old_frame.texture);
            }
        }
        Some(frame)
    }

    fn get_or_parse_tree(&mut self, document: &Document, asset: AssetId) -> Option<Arc<SvgTree>> {
        if let Some(cached) = self.trees.get(&asset) {
            return cached.clone();
        }
        let bytes = document.asset_bytes(asset)?;
        let parsed = parse_svg_tree(&bytes).ok().map(Arc::new);
        self.trees.insert(asset, parsed.clone());
        parsed
    }
}

pub fn rgba_to_u8(color: Rgba) -> [u8; 4] {
    [
        (color.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (color.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (color.b.clamp(0.0, 1.0) * 255.0).round() as u8,
        (color.a.clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

fn quantize_rotation_deg(degrees: f32) -> i16 {
    if !degrees.is_finite() {
        return 0;
    }
    let mut d = degrees.rem_euclid(360.0).round() as i16;
    if d >= 360 {
        d = 0;
    }
    d
}

fn quantize_res_bucket(long_edge: f32, max_edge: u32) -> u32 {
    let target = long_edge.max(1.0);
    for bucket in [64_u32, 128, 256, 512, 1024, 2048] {
        if bucket >= max_edge {
            return max_edge;
        }
        if target <= bucket as f32 {
            return bucket;
        }
    }
    max_edge
}

pub(crate) fn touch_lru<K: Eq + Clone>(lru: &mut VecDeque<K>, key: K) {
    if let Some(pos) = lru.iter().position(|k| *k == key) {
        lru.remove(pos);
    }
    lru.push_back(key);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("duckx-custom-svg-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn scans_nested_folders_pins_uncategorized_and_skips_dotfiles() {
        let root = temp_dir("scan");
        fs::write(root.join("top.svg"), "<svg/>").unwrap();
        fs::write(root.join(".hidden.svg"), "<svg/>").unwrap();
        fs::write(root.join("note.txt"), "ignore").unwrap();

        fs::create_dir_all(root.join(".thumbs")).unwrap();
        fs::write(root.join(".thumbs/skip.svg"), "<svg/>").unwrap();

        fs::create_dir_all(root.join("UI/Arrows")).unwrap();
        fs::write(root.join("UI/Arrows/left.svg"), "<svg/>").unwrap();
        fs::create_dir_all(root.join("Brand")).unwrap();
        fs::write(root.join("Brand/logo.svg"), "<svg/>").unwrap();

        let groups = scan_custom_svg_groups(&root);
        let names: Vec<&str> = groups.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, vec![CUSTOM_SVG_UNCATEGORIZED, "Brand", "UI/Arrows"]);
        assert_eq!(groups[0].items.len(), 1);
        assert_eq!(groups[0].items[0].rel_path, "top.svg");
        assert_eq!(groups[2].items[0].rel_path, "UI/Arrows/left.svg");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn library_note_used_dedups_truncates_and_persists_settings() {
        let dir = temp_dir("settings");
        let svg_root = dir.join("svg");
        fs::create_dir_all(&svg_root).unwrap();
        let settings_path = dir.join("custom_svg.json");

        let mut lib = CustomSvgLibrary::with_paths(svg_root, settings_path.clone());
        assert!(lib.settings.preserve_colors);
        assert!(!lib.toggle_preserve_colors());

        for i in 0..12 {
            lib.note_used(&format!("icon-{i}.svg"));
        }
        lib.note_used("icon-3.svg");

        assert_eq!(lib.settings.recent.len(), MAX_RECENT_CUSTOM_SVGS);
        assert_eq!(lib.settings.recent[0], "icon-3.svg");
        assert_eq!(lib.settings.recent[1], "icon-11.svg");

        let reloaded = load_custom_svg_settings_from(&settings_path);
        assert!(!reloaded.preserve_colors);
        assert_eq!(reloaded.recent, lib.settings.recent);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn canvas_cache_defers_res_upgrade_when_fallback_exists() {
        let mut doc = Document::new();
        let svg_bytes = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect width="24" height="24" fill="red"/></svg>"#;
        let id = doc
            .add_svg(
                "rect",
                24.0,
                24.0,
                Rgba::BLACK,
                true,
                svg_bytes,
                duckx_core::Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let duckx_core::Payload::Svg(svg) = doc.object_payload_ref(id).unwrap() else {
            panic!("expected svg");
        };
        let asset = svg.asset;

        let mut cache = SvgCanvasCache::new();
        cache.begin_frame(false);
        let first = cache
            .frame(&doc, asset, 60.0, 60.0, 0.0, true, Rgba::BLACK)
            .expect("initial 64px bucket raster");
        assert!(!cache.has_deferred());

        // During zoom settling (defer_upgrade = true), crossing to 256px bucket returns the 64px fallback immediately.
        cache.begin_frame(true);
        let deferred = cache
            .frame(&doc, asset, 200.0, 200.0, 0.0, true, Rgba::BLACK)
            .expect("fallback frame");
        assert!(cache.has_deferred());
        assert!(Arc::ptr_eq(&first.texture, &deferred.texture));

        // After settling (defer_upgrade = false), it upgrades cleanly and reuses the cached hit mask.
        cache.begin_frame(false);
        let upgraded = cache
            .frame(&doc, asset, 200.0, 200.0, 0.0, true, Rgba::BLACK)
            .expect("upgraded frame");
        assert!(!cache.has_deferred());
        assert!(!Arc::ptr_eq(&first.texture, &upgraded.texture));
    }
}
