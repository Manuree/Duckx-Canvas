//! `.duckx` package version 3 archive layout and serialization.
//!
//! Zip layout:
//! - `manifest.json`
//! - `canvas.json`
//! - `objects/<kind>_<slug>_<key>.json` (one file per top-level object)
//! - `graph/nodes.json`
//! - `graph/wires.json`
//! - `assets/<slug>_<sha256_16>.<ext>`
//! - `cache/<slug>_<sha256_16>.<ext>`

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Cursor, Read, Write};
use std::sync::Arc;

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::data::{
    Document, ImageInputSource, NodeKind, NodeParams, Payload, SocketKey, enclosing_frame,
    is_clip_group, is_frame, is_group,
};
use crate::io::{
    DocumentMeta, FilePayload, IoError, SaveOptions, SavedView, file_payload_into_payload,
};
use crate::io_v2::{
    CANVAS_PATH, FORMAT, MANIFEST_PATH, NODES_PATH, V2Canvas, V2Transform, V2Wire, WIRES_PATH,
    apply_saved_node_frame, asset_extension, is_safe_extension_entry, node_from_serde_parts,
    node_to_serde_parts, rewrite_comic_node_assets_for_v2, rewrite_comic_node_assets_from_v2,
};
use crate::math::{Transform2D, Vec2};
use crate::{AssetId, ObjectId, content_digest};

pub(crate) const VERSION: u32 = 4;
const MAX_SLUG_CHARS: usize = 80;
const SHA256_16_LEN: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct V3Counts {
    pub(crate) objects: usize,
    pub(crate) nodes: usize,
    pub(crate) wires: usize,
    pub(crate) assets: usize,
    #[serde(default)]
    pub(crate) cache: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct V3Manifest {
    pub(crate) format: String,
    pub(crate) version: u32,
    #[serde(default)]
    pub(crate) app_name: String,
    #[serde(default)]
    pub(crate) app_version: String,
    pub(crate) saved_at: String,
    pub(crate) counts: V3Counts,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) meta: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct V3Object {
    pub(crate) kind: String,
    pub(crate) name: String,
    pub(crate) key: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) original_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) z: Option<i32>,
    pub(crate) transform: V2Transform,
    pub(crate) data: serde_json::Value,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) meta: BTreeMap<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) children: Vec<V3Object>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct V3Node {
    pub(crate) kind: String,
    #[serde(default)]
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) key: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) original_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) z: Option<i32>,
    pub(crate) position: [f32; 2],
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) collapsed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) height: Option<f32>,
    #[serde(
        default = "default_node_content_scale",
        skip_serializing_if = "is_approx_one"
    )]
    pub(crate) content_scale: f32,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub(crate) width_locked: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) height_locked: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) frame_locked: bool,
    pub(crate) params: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) output: Option<crate::io_v2::V2OutputSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) preview_cache: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) meta: BTreeMap<String, serde_json::Value>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn default_true() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

fn default_node_content_scale() -> f32 {
    1.0
}

fn is_approx_one(value: &f32) -> bool {
    (*value - 1.0).abs() <= 1.0e-4
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct V4Container {
    pub(crate) kind: String,
    pub(crate) name: String,
    pub(crate) key: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) original_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) z: Option<i32>,
    pub(crate) transform: V2Transform,
    #[serde(default = "default_coordinate_space")]
    pub(crate) coordinate_space: String,
    pub(crate) data: serde_json::Value,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) meta: BTreeMap<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) order: Vec<String>,
}

fn default_coordinate_space() -> String {
    "local".to_string()
}

#[derive(Debug)]
pub(crate) struct V4ContainerFolder {
    pub(crate) dir: String,
    pub(crate) manifest: V4Container,
    pub(crate) objects: Vec<(String, V3Object)>,
    pub(crate) nodes: Vec<V3Node>,
    pub(crate) wires: Vec<V2Wire>,
}

#[derive(Debug)]
pub(crate) struct V3SnapshotData {
    pub(crate) manifest: V3Manifest,
    pub(crate) canvas: V2Canvas,
    pub(crate) objects: Vec<(String, V3Object)>,
    pub(crate) containers: Vec<V4ContainerFolder>,
    pub(crate) nodes: Vec<V3Node>,
    pub(crate) wires: Vec<V2Wire>,
    pub(crate) assets: Vec<(String, Arc<[u8]>)>,
    pub(crate) cache: Vec<(String, Arc<[u8]>)>,
    pub(crate) extra_entries: Vec<(String, Arc<[u8]>)>,
}

pub(crate) fn sanitize_slug(name: &str) -> String {
    let trimmed = name.trim();
    let stem = trimmed
        .rsplit_once('.')
        .filter(|(stem, ext)| {
            !stem.is_empty()
                && !ext.is_empty()
                && ext.len() <= 12
                && ext.chars().all(|c| c.is_ascii_alphanumeric())
        })
        .map(|(stem, _)| stem)
        .unwrap_or(trimmed);

    let mut out = String::new();
    for ch in stem.chars() {
        if out.chars().count() >= MAX_SLUG_CHARS {
            break;
        }
        if is_forbidden_slug_char(ch) {
            continue;
        }
        out.push(ch);
    }
    let cleaned = out
        .trim_matches(|c: char| c == '.' || c.is_whitespace())
        .to_string();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        String::new()
    } else {
        cleaned
    }
}

fn is_forbidden_slug_char(ch: char) -> bool {
    ch.is_control()
        || matches!(
            ch,
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '#' | '%'
        )
}

pub(crate) fn sha256_16(id: AssetId) -> String {
    id.to_string()[..SHA256_16_LEN].to_string()
}

pub(crate) fn stored_blob_filename(slug: &str, id: AssetId, ext: &str) -> String {
    let short = sha256_16(id);
    if slug.is_empty() {
        format!("{short}.{ext}")
    } else {
        format!("{slug}_{short}.{ext}")
    }
}

pub(crate) fn object_filename(kind: &str, slug: &str, key: &str) -> String {
    if slug.is_empty() {
        format!("objects/{kind}_{key}.json")
    } else {
        format!("objects/{kind}_{slug}_{key}.json")
    }
}

fn unique_blob_filename(
    slug: &str,
    id: AssetId,
    ext: &str,
    used: &mut HashSet<String>,
) -> Result<String, IoError> {
    let hex = id.to_string();
    let mut len = SHA256_16_LEN;
    loop {
        if len > hex.len() {
            return Err(IoError::Invalid("could not allocate unique asset name"));
        }
        let name = if len == SHA256_16_LEN {
            stored_blob_filename(slug, id, ext)
        } else {
            let short = &hex[..len];
            if slug.is_empty() {
                format!("{short}.{ext}")
            } else {
                format!("{slug}_{short}.{ext}")
            }
        };
        if used.insert(name.clone()) {
            return Ok(name);
        }
        if len == hex.len() {
            return Err(IoError::Invalid("could not allocate unique asset name"));
        }
        len = len.saturating_add(16).min(hex.len());
    }
}

pub(crate) fn parse_stored_blob_filename_pub(filename: &str) -> Result<(String, String), IoError> {
    parse_stored_blob_filename(filename)
}

fn parse_stored_blob_filename(filename: &str) -> Result<(String, String), IoError> {
    if filename.contains('/') || filename.contains('\\') || filename.is_empty() {
        return Err(IoError::Invalid("bad asset name"));
    }
    let Some((stem, ext)) = filename.rsplit_once('.') else {
        return Err(IoError::Invalid("bad asset name"));
    };
    if ext.is_empty() || ext.len() > 12 || !ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(IoError::Invalid("bad asset name"));
    }
    let short = if let Some((_, suffix)) = stem.rsplit_once('_') {
        suffix
    } else {
        stem
    };
    if short.len() < SHA256_16_LEN || !short.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(IoError::Invalid("bad asset name"));
    }
    Ok((short.to_ascii_lowercase(), ext.to_string()))
}

struct PendingRecord {
    key: String,
    name: String,
    original_name: String,
    parent: Option<String>,
    z: i32,
    transform: Transform2D,
    payload: Payload,
    preview_cache: Option<AssetId>,
    meta: BTreeMap<String, serde_json::Value>,
}

fn rewrite_image_input_source_to_key(
    document: &Document,
    node: &crate::data::NodePayload,
    params: &mut serde_json::Value,
) {
    let NodeParams::ImageInput { source } = &node.params else {
        return;
    };
    let ImageInputSource::Canvas { index, generation } = ImageInputSource::parse(source) else {
        return;
    };
    let Some(id) = ObjectId::from_parts(index, generation) else {
        return;
    };
    let Some(object) = document.object(id) else {
        return;
    };
    if let Some(map) = params.as_object_mut() {
        map.insert(
            "source".to_string(),
            serde_json::Value::String(format!("key:{}", object.key())),
        );
    }
}

pub(crate) fn resolve_image_input_sources(document: &mut Document) {
    let ids: Vec<ObjectId> = document.iter_objects().map(|(id, _)| id).collect();
    for id in ids {
        let Some(Payload::Node(mut node)) = document.object_payload(id) else {
            continue;
        };
        let NodeParams::ImageInput { source } = &node.params else {
            continue;
        };
        let resolved = match ImageInputSource::parse(source) {
            ImageInputSource::Canvas { index, generation } => {
                ObjectId::from_parts(index, generation).filter(|&target| {
                    matches!(document.object_payload(target), Some(Payload::Image(_)))
                })
            }
            ImageInputSource::Path(value) => value
                .strip_prefix("key:")
                .filter(|key| is_stable_object_key(key))
                .and_then(|key| document.object_by_key(key))
                .filter(|&target| {
                    matches!(document.object_payload(target), Some(Payload::Image(_)))
                }),
            ImageInputSource::Empty => None,
        };
        let Some(target) = resolved else {
            continue;
        };
        node.params = NodeParams::ImageInput {
            source: ImageInputSource::format_canvas(target.index(), target.generation()),
        };
        document.replace_payload(id, Payload::Node(node));
    }
}

fn is_stable_object_key(value: &str) -> bool {
    let Some(rest) = value.strip_prefix('k') else {
        return false;
    };
    rest.len() == 32 && rest.chars().all(|ch| ch.is_ascii_hexdigit())
}

fn is_pack_payload(payload: &Payload) -> bool {
    matches!(payload, Payload::Group(_) | Payload::Frame(_))
}

fn is_top_level_record(
    key: &str,
    rec: &PendingRecord,
    records: &HashMap<String, PendingRecord>,
) -> bool {
    if matches!(rec.payload, Payload::Node(_)) {
        return rec.parent.is_none();
    }
    let mut parent = rec.parent.clone();
    let mut guard = 0usize;
    while let Some(parent_key) = parent {
        if parent_key == key || guard > records.len() {
            return false;
        }
        let Some(parent_rec) = records.get(&parent_key) else {
            return rec.parent.is_none();
        };
        if is_pack_payload(&parent_rec.payload) {
            return false;
        }
        parent = parent_rec.parent.clone();
        guard += 1;
    }
    true
}

fn stacking_order(
    canvas_order: &[String],
    records: &HashMap<String, PendingRecord>,
    children_of: &HashMap<String, Vec<String>>,
) -> Result<Vec<String>, IoError> {
    let top_level: HashSet<&str> = records
        .iter()
        .filter(|(key, rec)| is_top_level_record(key, rec, records))
        .map(|(key, _)| key.as_str())
        .collect();
    if canvas_order.len() != top_level.len() {
        return Err(IoError::Invalid("canvas order length mismatch"));
    }
    let mut seen = HashSet::new();
    for key in canvas_order {
        if !top_level.contains(key.as_str()) || !seen.insert(key.as_str()) {
            return Err(IoError::Invalid("invalid canvas order entry"));
        }
    }

    let mut node_children: HashMap<String, Vec<(i32, String)>> = HashMap::new();
    for (key, rec) in records {
        if matches!(rec.payload, Payload::Node(_))
            && let Some(parent) = &rec.parent
        {
            node_children
                .entry(parent.clone())
                .or_default()
                .push((rec.z, key.clone()));
        }
    }
    for kids in node_children.values_mut() {
        kids.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    }

    fn emit(
        key: &str,
        records: &HashMap<String, PendingRecord>,
        children_of: &HashMap<String, Vec<String>>,
        node_children: &HashMap<String, Vec<(i32, String)>>,
        order: &mut Vec<String>,
        seen: &mut HashSet<String>,
    ) -> Result<(), IoError> {
        if !records.contains_key(key) {
            return Err(IoError::Invalid("missing stacked object"));
        }
        if !seen.insert(key.to_string()) {
            return Ok(());
        }
        order.push(key.to_string());
        let mut kids: Vec<(i32, usize, String)> = Vec::new();
        if let Some(children) = children_of.get(key) {
            for (index, child) in children.iter().enumerate() {
                let z = records.get(child).map(|rec| rec.z).unwrap_or(0);
                kids.push((z, index, child.clone()));
            }
        }
        if let Some(children) = node_children.get(key) {
            for (z, child) in children {
                kids.push((*z, usize::MAX, child.clone()));
            }
        }
        kids.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        });
        for (_, _, child) in kids {
            emit(&child, records, children_of, node_children, order, seen)?;
        }
        Ok(())
    }

    let mut order = Vec::with_capacity(records.len());
    let mut placed = HashSet::new();
    for key in canvas_order {
        emit(
            key,
            records,
            children_of,
            &node_children,
            &mut order,
            &mut placed,
        )?;
    }
    if order.len() != records.len() {
        return Err(IoError::Invalid("canvas order does not cover every object"));
    }
    Ok(order)
}

fn is_pack_container(document: &Document, id: ObjectId) -> bool {
    is_group(document, id)
}

fn packed_under_container(document: &Document, id: ObjectId) -> bool {
    let mut current = document.object(id).and_then(|object| object.parent());
    for _ in 0..64 {
        let Some(parent) = current else {
            return false;
        };
        if is_group(document, parent) {
            return true;
        }
        if is_frame(document, parent) {
            return false;
        }
        current = document.object(parent).and_then(|object| object.parent());
    }
    false
}

fn children_in_z_order(document: &Document, parent: ObjectId) -> Vec<ObjectId> {
    let mut members: Vec<(i32, ObjectId)> = document
        .children(parent)
        .into_iter()
        .filter(|id| {
            document
                .object_payload(*id)
                .is_some_and(|payload| !matches!(payload, Payload::Node(_)))
        })
        .filter_map(|id| Some((document.object(id)?.z_index(), id)))
        .collect();
    members.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.index().cmp(&b.1.index())));
    members.into_iter().map(|(_, id)| id).collect()
}

fn original_name_for(document: &Document, id: ObjectId) -> String {
    document
        .object(id)
        .map(|object| {
            if object.original_name().is_empty() {
                String::new()
            } else {
                object.original_name().to_string()
            }
        })
        .unwrap_or_default()
}

fn slug_source_for_asset(document: &Document, id: ObjectId) -> String {
    let original = original_name_for(document, id);
    if !original.is_empty() {
        return original;
    }
    document
        .object(id)
        .map(|object| object.name().to_string())
        .unwrap_or_default()
}

struct AssetCatalog {
    filenames: HashMap<AssetId, String>,
    assets: Vec<(String, Arc<[u8]>)>,
    cache: Vec<(String, Arc<[u8]>)>,
}

fn doc_asset_extension(filename: &str, fallback: &str) -> String {
    if let Some((_, ext)) = filename.trim().rsplit_once('.') {
        let lower = ext.to_ascii_lowercase();
        if !lower.is_empty() && lower.len() <= 12 && lower.chars().all(|c| c.is_ascii_alphanumeric())
        {
            return lower;
        }
    }
    fallback.to_string()
}

fn object_slug_source<'a>(kind: &str, name: &'a str, data: &'a serde_json::Value) -> &'a str {
    if matches!(kind, "code_block" | "markdown")
        && let Some(filename) = data
            .get("filename")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
    {
        return filename;
    }
    name
}

fn catalog_assets(document: &Document) -> AssetCatalog {
    let mut live_assets: HashSet<AssetId> = HashSet::new();
    let mut cache_only: HashSet<AssetId> = HashSet::new();
    let mut slug_for: HashMap<AssetId, String> = HashMap::new();
    let mut doc_blobs: HashMap<AssetId, (String, Arc<[u8]>)> = HashMap::new();

    for (obj_id, object) in document.iter_objects() {
        let Some(payload) = document.payload(object.payload()) else {
            continue;
        };
        payload.for_each_asset(&mut |id| {
            live_assets.insert(id);
            slug_for
                .entry(id)
                .or_insert_with(|| sanitize_slug(&slug_source_for_asset(document, obj_id)));
        });
        match &payload {
            Payload::CodeBlock(code) => {
                let bytes: Arc<[u8]> = Arc::from(code.code.as_bytes());
                let id = content_digest(&bytes);
                let slug_src = if !code.filename.trim().is_empty() {
                    code.filename.as_ref()
                } else {
                    object.name()
                };
                let ext = doc_asset_extension(
                    code.filename.as_ref(),
                    crate::data::code_extension_for_language(code.language.as_ref()),
                );
                live_assets.insert(id);
                slug_for
                    .entry(id)
                    .or_insert_with(|| sanitize_slug(slug_src));
                doc_blobs.entry(id).or_insert_with(|| (ext, bytes));
            }
            Payload::Markdown(md) => {
                let bytes: Arc<[u8]> = Arc::from(md.markdown.as_bytes());
                let id = content_digest(&bytes);
                let slug_src = if !md.filename.trim().is_empty() {
                    md.filename.as_ref()
                } else {
                    object.name()
                };
                let ext = doc_asset_extension(md.filename.as_ref(), "md");
                live_assets.insert(id);
                slug_for
                    .entry(id)
                    .or_insert_with(|| sanitize_slug(slug_src));
                doc_blobs.entry(id).or_insert_with(|| (ext, bytes));
            }
            _ => {}
        }
        if matches!(payload, Payload::Node(node) if node.kind() == NodeKind::ImageOutput)
            && let Some(preview_asset) = document.output_preview(obj_id)
        {
            let connected = !document.connected_image_preview_targets(obj_id).is_empty();
            if connected {
                live_assets.insert(preview_asset);
            } else if !live_assets.contains(&preview_asset) {
                cache_only.insert(preview_asset);
            }
            slug_for.entry(preview_asset).or_insert_with(|| {
                let original = original_name_for(document, obj_id);
                if original.is_empty() {
                    sanitize_slug(object.name())
                } else {
                    sanitize_slug(&original)
                }
            });
        }
    }

    for (id, name) in document.pinned_assets() {
        live_assets.insert(*id);
        slug_for
            .entry(*id)
            .or_insert_with(|| sanitize_slug(name));
    }

    // A preview that is also a live canvas asset stays in assets/.
    cache_only.retain(|id| !live_assets.contains(id));

    let mut used_asset_names = HashSet::new();
    let mut assets_vec: Vec<(AssetId, String, Arc<[u8]>)> = Vec::new();
    let mut live_list: Vec<(AssetId, String, Arc<[u8]>)> = Vec::new();
    let mut seen_live: HashSet<AssetId> = HashSet::new();
    // Prefer document blob extensions (.md, .rs, etc.) over generic asset_extension(bytes) (.bin).
    for (id, (ext, bytes)) in doc_blobs {
        if live_assets.contains(&id) && seen_live.insert(id) {
            live_list.push((id, ext, bytes));
        }
    }
    for (id, bytes) in document.assets().iter() {
        if live_assets.contains(&id) && seen_live.insert(id) {
            live_list.push((id, asset_extension(bytes).to_string(), Arc::clone(bytes)));
        }
    }
    live_list.sort_by_key(|(id, _, _)| id.as_bytes());
    for (id, ext, bytes) in live_list {
        let slug = slug_for.get(&id).cloned().unwrap_or_default();
        let name = unique_blob_filename(&slug, id, &ext, &mut used_asset_names)
            .expect("asset digest is unique");
        assets_vec.push((id, name, bytes));
    }

    let mut used_cache_names = HashSet::new();
    let mut cache_vec: Vec<(AssetId, String, Arc<[u8]>)> = Vec::new();
    let mut cache_sorted: Vec<_> = document
        .assets()
        .iter()
        .filter(|(id, _)| cache_only.contains(id))
        .collect();
    cache_sorted.sort_by_key(|(id, _)| id.as_bytes());
    for (id, bytes) in cache_sorted {
        let slug = slug_for.get(&id).cloned().unwrap_or_default();
        let name = unique_blob_filename(&slug, id, asset_extension(bytes), &mut used_cache_names)
            .expect("cache digest is unique");
        cache_vec.push((id, name, Arc::clone(bytes)));
    }

    let mut filenames = HashMap::new();
    for (id, name, _) in assets_vec.iter().chain(cache_vec.iter()) {
        filenames.insert(*id, name.clone());
    }

    AssetCatalog {
        filenames,
        assets: assets_vec
            .into_iter()
            .map(|(_, name, bytes)| (name, bytes))
            .collect(),
        cache: cache_vec
            .into_iter()
            .map(|(_, name, bytes)| (name, bytes))
            .collect(),
    }
}

fn restore_missing_comic_asset_names(node: &mut crate::io::FileComicNode, document: &Document) {
    match node {
        crate::io::FileComicNode::Leaf { image_asset, .. } => {
            if let Some(hex) = image_asset.as_mut()
                && let Ok(id) = crate::io::parse_asset_name(hex)
                && let Some(name) = document.missing_asset_alias(id)
            {
                *hex = name.to_string();
            }
        }
        crate::io::FileComicNode::Cut { left, right, .. } => {
            restore_missing_comic_asset_names(left, document);
            restore_missing_comic_asset_names(right, document);
        }
    }
}

fn serialize_object(
    document: &Document,
    id: ObjectId,
    asset_filenames: &HashMap<AssetId, String>,
    include_children: bool,
) -> Option<V3Object> {
    let object = document.object(id)?;
    let payload = document.payload(object.payload())?;
    if matches!(payload, Payload::Node(_)) {
        return None;
    }
    let is_image_or_svg = matches!(
        payload,
        Payload::Image(_) | Payload::AnimatedImage(_) | Payload::Svg(_)
    );
    let doc_filename: Option<String> = match &payload {
        Payload::CodeBlock(code) => Some(code.filename.to_string()),
        Payload::Markdown(md) => Some(md.filename.to_string()),
        _ => None,
    };
    let mut fp = FilePayload::from(payload);
    match &mut fp {
        FilePayload::Image { asset, .. }
        | FilePayload::AnimatedImage { asset, .. }
        | FilePayload::Svg { asset, .. } => {
            if let Ok(aid) = crate::io::parse_asset_name(asset)
                && let Some(filename) = asset_filenames.get(&aid)
            {
                *asset = filename.clone();
            } else if let Some(missing) = document.missing_asset_name(id) {
                *asset = missing.to_string();
            } else if let Ok(aid) = crate::io::parse_asset_name(asset)
                && let Some(missing) = document.missing_asset_alias(aid)
            {
                *asset = missing.to_string();
            }
        }
        FilePayload::CodeBlock { code, asset, .. } => {
            let aid = content_digest(code.as_bytes());
            if let Some(filename) = asset_filenames.get(&aid) {
                *asset = Some(filename.clone());
                code.clear();
            }
        }
        FilePayload::Markdown {
            markdown, asset, ..
        } => {
            let aid = content_digest(markdown.as_bytes());
            if let Some(filename) = asset_filenames.get(&aid) {
                *asset = Some(filename.clone());
                markdown.clear();
            }
        }
        FilePayload::ComicGrid { root, .. } => {
            rewrite_comic_node_assets_for_v2(root, asset_filenames);
            restore_missing_comic_asset_names(root, document);
        }
        FilePayload::Flow { start, end, .. } => {
            for target in [start.target_mut(), end.target_mut()].into_iter().flatten() {
                if let Some(key) = crate::io_flow::parse_flow_target_token(target)
                    .and_then(|tid| document.object(tid))
                    .map(|o| o.key().to_string())
                {
                    *target = key;
                }
            }
        }
        _ => {}
    }
    let mut val = serde_json::to_value(&fp).expect("serialize file payload");
    let obj_map = val.as_object_mut().expect("tagged enum is object");
    let mut kind = obj_map
        .remove("type")
        .and_then(|v| v.as_str().map(str::to_owned))
        .expect("tagged enum has type");
    if kind == "group" && is_clip_group(document, id) {
        kind = "clip_group".to_string();
    }
    let parent = object
        .parent()
        .and_then(|p| document.object(p).map(|o| o.key().to_string()));
    let children = if include_children && is_pack_container(document, id) {
        children_in_z_order(document, id)
            .into_iter()
            .filter_map(|child| serialize_object(document, child, asset_filenames, true))
            .collect()
    } else {
        Vec::new()
    };
    let original_name = {
        let stored = object.original_name();
        if stored.is_empty() && (is_image_or_svg || doc_filename.is_some()) {
            if let Some(fname) = doc_filename.filter(|s| !s.trim().is_empty()) {
                fname
            } else {
                object.name().to_string()
            }
        } else {
            stored.to_string()
        }
    };
    Some(V3Object {
        kind,
        name: object.name().to_string(),
        key: object.key().to_string(),
        original_name,
        parent,
        z: Some(object.z_index()),
        transform: V2Transform::from(object.transform()),
        data: serde_json::Value::Object(obj_map.clone()),
        meta: object.meta().clone(),
        children,
    })
}

fn shift_v3_object(obj: &mut V3Object, dx: f32, dy: f32) {
    obj.transform.position[0] += dx;
    obj.transform.position[1] += dy;
    if obj.kind == "flow"
        && let Some(map) = obj.data.as_object_mut()
    {
        for end_key in ["start", "end"] {
            if let Some(pt) = map
                .get_mut(end_key)
                .and_then(|v| v.as_object_mut())
                .and_then(|m| m.get_mut("point"))
                .and_then(|v| v.as_array_mut())
                && pt.len() == 2
                && let (Some(x), Some(y)) = (pt[0].as_f64(), pt[1].as_f64())
            {
                pt[0] = serde_json::json!(x + dx as f64);
                pt[1] = serde_json::json!(y + dy as f64);
            }
        }
    }
    for child in &mut obj.children {
        shift_v3_object(child, dx, dy);
    }
}

pub(crate) fn build_v3_snapshot(document: &Document, options: SaveOptions) -> V3SnapshotData {
    let catalog = catalog_assets(document);
    let ordered_ids = document.stack_order();

    let mut objects = Vec::new();
    let mut containers: Vec<V4ContainerFolder> = Vec::new();
    let mut container_folder_idx: HashMap<ObjectId, usize> = HashMap::new();
    let mut nodes = Vec::new();
    let mut top_level_order = Vec::new();

    // First create folder entries for every top-level Container (Payload::Frame).
    for &id in &ordered_ids {
        if !is_frame(document, id) {
            continue;
        }
        let Some(object) = document.object(id) else {
            continue;
        };
        let Some(mut serialized) = serialize_object(document, id, &catalog.filenames, false) else {
            continue;
        };
        let slug = sanitize_slug(&serialized.name);
        let dir = format!("containers/{slug}_{}", serialized.key);
        serialized.kind = "container".to_string();
        let origin = serialized.transform.position;
        let child_order: Vec<String> = {
            let mut kids: Vec<(i32, ObjectId, String)> = document
                .children(id)
                .into_iter()
                .filter_map(|cid| {
                    let co = document.object(cid)?;
                    Some((co.z_index(), cid, co.key().to_string()))
                })
                .collect();
            kids.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.index().cmp(&b.1.index())));
            kids.into_iter().map(|(_, _, k)| k).collect()
        };
        let folder = V4ContainerFolder {
            dir,
            manifest: V4Container {
                kind: serialized.kind,
                name: serialized.name,
                key: serialized.key,
                original_name: serialized.original_name,
                z: serialized.z,
                transform: V2Transform {
                    position: origin,
                    ..serialized.transform
                },
                coordinate_space: "local".to_string(),
                data: serialized.data,
                meta: serialized.meta,
                order: child_order,
            },
            objects: Vec::new(),
            nodes: Vec::new(),
            wires: Vec::new(),
        };
        let idx = containers.len();
        containers.push(folder);
        container_folder_idx.insert(id, idx);
        top_level_order.push(object.key().to_string());
    }

    for &id in &ordered_ids {
        let Some(object) = document.object(id) else {
            continue;
        };
        if is_frame(document, id) {
            continue;
        }
        let Some(payload) = document.payload(object.payload()) else {
            continue;
        };
        let enc_container = enclosing_frame(document, id);
        match payload {
            Payload::Node(node) => {
                let (kind, collapsed, mut params, output) = node_to_serde_parts(&node);
                rewrite_image_input_source_to_key(document, &node, &mut params);
                let parent = object
                    .parent()
                    .and_then(|p| document.object(p).map(|o| o.key().to_string()));
                let preview_cache = if node.kind() == NodeKind::ImageOutput {
                    document
                        .output_preview(id)
                        .and_then(|aid| catalog.filenames.get(&aid).cloned())
                } else {
                    None
                };
                let mut pos = [
                    object.transform().translation.x,
                    object.transform().translation.y,
                ];
                if let Some(cid) = enc_container
                    && let Some(&idx) = container_folder_idx.get(&cid)
                {
                    let origin = containers[idx].manifest.transform.position;
                    pos[0] -= origin[0];
                    pos[1] -= origin[1];
                    containers[idx].nodes.push(V3Node {
                        kind,
                        name: object.name().to_string(),
                        key: object.key().to_string(),
                        original_name: object.original_name().to_string(),
                        parent,
                        z: Some(object.z_index()),
                        position: pos,
                        collapsed,
                        width: node.width_locked.then_some(node.width),
                        height: node.height_locked.then_some(node.height),
                        content_scale: node.content_scale,
                        width_locked: node.width_locked,
                        height_locked: node.height_locked,
                        frame_locked: node.height_locked,
                        params,
                        output,
                        preview_cache,
                        meta: object.meta().clone(),
                    });
                } else {
                    nodes.push(V3Node {
                        kind,
                        name: object.name().to_string(),
                        key: object.key().to_string(),
                        original_name: object.original_name().to_string(),
                        parent,
                        z: Some(object.z_index()),
                        position: pos,
                        collapsed,
                        width: node.width_locked.then_some(node.width),
                        height: node.height_locked.then_some(node.height),
                        content_scale: node.content_scale,
                        width_locked: node.width_locked,
                        height_locked: node.height_locked,
                        frame_locked: node.height_locked,
                        params,
                        output,
                        preview_cache,
                        meta: object.meta().clone(),
                    });
                    if object.parent().is_none() {
                        top_level_order.push(object.key().to_string());
                    }
                }
            }
            _ => {
                if packed_under_container(document, id) {
                    continue;
                }
                if let Some(mut serialized) =
                    serialize_object(document, id, &catalog.filenames, true)
                {
                    let slug_src =
                        object_slug_source(&serialized.kind, &serialized.name, &serialized.data);
                    let slug = sanitize_slug(slug_src);
                    let path = object_filename(&serialized.kind, &slug, &serialized.key);
                    if let Some(cid) = enc_container
                        && let Some(&idx) = container_folder_idx.get(&cid)
                    {
                        let origin = containers[idx].manifest.transform.position;
                        shift_v3_object(&mut serialized, -origin[0], -origin[1]);
                        containers[idx].objects.push((path, serialized));
                    } else {
                        objects.push((path, serialized));
                        top_level_order.push(object.key().to_string());
                    }
                }
            }
        }
    }

    nodes.sort_by_key(|node| node.z.unwrap_or(0));
    for folder in &mut containers {
        folder.nodes.sort_by_key(|node| node.z.unwrap_or(0));
    }

    let mut raw_conns: Vec<_> = document.iter_connections().collect();
    raw_conns.sort_by_key(|(cid, _)| (cid.index(), cid.generation()));
    let mut wires = Vec::new();
    let mut next_wire = 1usize;
    for (_, conn) in raw_conns {
        let Some(from_key) = document
            .object(conn.from_object)
            .map(|o| o.key().to_string())
        else {
            continue;
        };
        let Some(to_key) = document.object(conn.to_object).map(|o| o.key().to_string()) else {
            continue;
        };
        let wire = V2Wire {
            id: format!("w{next_wire}"),
            from: format!("{from_key}.{}", conn.from_socket.as_str()),
            to: format!("{to_key}.{}", conn.to_socket.as_str()),
        };
        next_wire += 1;
        let from_c = enclosing_frame(document, conn.from_object);
        let to_c = enclosing_frame(document, conn.to_object);
        if let (Some(c1), Some(c2)) = (from_c, to_c)
            && c1 == c2
            && let Some(&idx) = container_folder_idx.get(&c1)
        {
            containers[idx].wires.push(wire);
        } else {
            wires.push(wire);
        }
    }

    let view = options.view.filter(|v| {
        v.pan[0].is_finite() && v.pan[1].is_finite() && v.zoom.is_finite() && v.zoom > 0.0
    });
    let mut seen_sel = HashSet::new();
    let selection: Vec<String> = options
        .selection
        .into_iter()
        .filter(|id| seen_sel.insert(*id))
        .filter_map(|id| document.object(id).map(|o| o.key().to_string()))
        .collect();

    let object_count = count_objects(&objects)
        + containers
            .iter()
            .map(|c| 1 + count_objects(&c.objects))
            .sum::<usize>();
    let node_count = nodes.len() + containers.iter().map(|c| c.nodes.len()).sum::<usize>();
    let wire_count = wires.len() + containers.iter().map(|c| c.wires.len()).sum::<usize>();
    let saved_at = Local::now().to_rfc3339();
    let manifest = V3Manifest {
        format: FORMAT.to_string(),
        version: VERSION,
        app_name: options.app_name.unwrap_or_default(),
        app_version: options.app_version.unwrap_or_default(),
        saved_at,
        counts: V3Counts {
            objects: object_count,
            nodes: node_count,
            wires: wire_count,
            assets: catalog.assets.len(),
            cache: catalog.cache.len(),
        },
        meta: document.meta().clone(),
    };
    let canvas = V2Canvas {
        view,
        selection,
        order: top_level_order,
    };
    let mut extra_entries: Vec<(String, Arc<[u8]>)> = document
        .extra_archive_entries()
        .iter()
        .map(|(k, v)| (k.clone(), Arc::clone(v)))
        .collect();
    for (path, bytes) in document.recovery_entries() {
        extra_entries.push((path.clone(), Arc::clone(bytes)));
    }

    V3SnapshotData {
        manifest,
        canvas,
        objects,
        containers,
        nodes,
        wires,
        assets: catalog.assets,
        cache: catalog.cache,
        extra_entries,
    }
}

fn count_objects(objects: &[(String, V3Object)]) -> usize {
    fn walk(obj: &V3Object) -> usize {
        1 + obj.children.iter().map(walk).sum::<usize>()
    }
    objects.iter().map(|(_, obj)| walk(obj)).sum()
}

pub(crate) fn write_v3_to<W: Write + std::io::Seek>(
    snapshot: &V3SnapshotData,
    writer: W,
) -> Result<(), IoError> {
    let mut zip = ZipWriter::new(writer);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

    let json_entries: Vec<(String, Vec<u8>)> = {
        let mut entries = vec![
            (
                MANIFEST_PATH.to_string(),
                serde_json::to_vec_pretty(&snapshot.manifest)?,
            ),
            (
                CANVAS_PATH.to_string(),
                serde_json::to_vec_pretty(&snapshot.canvas)?,
            ),
            (
                NODES_PATH.to_string(),
                serde_json::to_vec_pretty(&snapshot.nodes)?,
            ),
            (
                WIRES_PATH.to_string(),
                serde_json::to_vec_pretty(&snapshot.wires)?,
            ),
        ];
        for (path, object) in &snapshot.objects {
            entries.push((path.clone(), serde_json::to_vec_pretty(object)?));
        }
        for container in &snapshot.containers {
            entries.push((
                format!("{}/container.json", container.dir),
                serde_json::to_vec_pretty(&container.manifest)?,
            ));
            for (path, object) in &container.objects {
                entries.push((
                    format!("{}/{path}", container.dir),
                    serde_json::to_vec_pretty(object)?,
                ));
            }
            if !container.nodes.is_empty() {
                entries.push((
                    format!("{}/graph/nodes.json", container.dir),
                    serde_json::to_vec_pretty(&container.nodes)?,
                ));
            }
            if !container.wires.is_empty() {
                entries.push((
                    format!("{}/graph/wires.json", container.dir),
                    serde_json::to_vec_pretty(&container.wires)?,
                ));
            }
        }
        entries
    };
    for (path, bytes) in json_entries {
        zip.start_file(path, deflated)?;
        zip.write_all(&bytes)?;
    }

    for (filename, bytes) in &snapshot.assets {
        zip.start_file(format!("assets/{filename}"), stored)?;
        zip.write_all(bytes)?;
    }
    for (filename, bytes) in &snapshot.cache {
        zip.start_file(format!("cache/{filename}"), stored)?;
        zip.write_all(bytes)?;
    }
    for (path, bytes) in &snapshot.extra_entries {
        zip.start_file(path, deflated)?;
        zip.write_all(bytes)?;
    }
    zip.finish()?;
    Ok(())
}

pub(crate) type V3ArchiveData = (
    Document,
    Option<SavedView>,
    Vec<ObjectId>,
    Option<DocumentMeta>,
);

pub(crate) fn resolve_image_input_sources_with_report(
    document: &mut Document,
    report: &mut crate::recovery::RecoveryReport,
) {
    let ids: Vec<ObjectId> = document.iter_objects().map(|(id, _)| id).collect();
    for id in ids {
        let Some(Payload::Node(node)) = document.object_payload(id) else {
            continue;
        };
        let NodeParams::ImageInput { source } = &node.params else {
            continue;
        };
        let original = source.clone();
        let parsed = ImageInputSource::parse(&original);
        let canvas_ref = match &parsed {
            ImageInputSource::Canvas { .. } => true,
            ImageInputSource::Path(value) => value
                .strip_prefix("key:")
                .is_some_and(is_stable_object_key),
            ImageInputSource::Empty => false,
        };
        let resolved = match parsed {
            ImageInputSource::Canvas { index, generation } => {
                ObjectId::from_parts(index, generation).filter(|&target| {
                    matches!(
                        document.object_payload(target),
                        Some(Payload::Image(_) | Payload::Placeholder(_))
                    )
                })
            }
            ImageInputSource::Path(value) => value
                .strip_prefix("key:")
                .filter(|key| is_stable_object_key(key))
                .and_then(|key| document.object_by_key(key))
                .filter(|&target| {
                    matches!(
                        document.object_payload(target),
                        Some(Payload::Image(_) | Payload::Placeholder(_))
                    )
                }),
            ImageInputSource::Empty => None,
        };
        if canvas_ref && resolved.is_none() {
            let key = document
                .object(id)
                .map(|object| object.key().to_string())
                .unwrap_or_default();
            report.push(
                crate::recovery::RecoveryIssue::new(
                    "image_input_missing",
                    "Image Input points at a canvas image that is gone",
                )
                .with_key(key),
            );
        }
    }
    resolve_image_input_sources(document);
}

fn is_object_entry(name: &str) -> bool {
    name.starts_with("objects/")
        && name.ends_with(".json")
        && name != "objects/_index.json"
        && !name["objects/".len()..].contains('/')
}

#[allow(dead_code)]
pub(crate) fn read_manifest_version(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
) -> Result<u32, IoError> {
    let mut entry = archive
        .by_name(MANIFEST_PATH)
        .map_err(|_| IoError::Invalid("missing manifest.json"))?;
    let mut buf = Vec::new();
    entry.read_to_end(&mut buf)?;
    let value: serde_json::Value = serde_json::from_slice(&buf)?;
    value
        .get("version")
        .and_then(|v| v.as_u64())
        .map(|v| v as u32)
        .ok_or(IoError::Invalid("unsupported version"))
}

pub(crate) fn read_v3_archive(
    scanned: &crate::recovery::ScannedPackage,
    report: &mut crate::recovery::RecoveryReport,
) -> Result<V3ArchiveData, IoError> {
    crate::io_recover::load_v3_recovered(scanned, report)
}

#[allow(dead_code)]
fn read_v3_archive_strict(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
) -> Result<V3ArchiveData, IoError> {
    let mut manifest_bytes = None;
    let mut canvas_bytes = None;
    let mut nodes_bytes = None;
    let mut wires_bytes = None;
    let mut object_files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut asset_blobs: HashMap<String, (AssetId, Vec<u8>)> = HashMap::new();
    let mut cache_blobs: HashMap<String, (AssetId, Vec<u8>)> = HashMap::new();
    let mut extra_entries: Vec<(String, Vec<u8>)> = Vec::new();

    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let name = entry.name()?.to_string();
        if name.ends_with('/') {
            continue;
        }
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf)?;
        match name.as_str() {
            MANIFEST_PATH => manifest_bytes = Some(buf),
            CANVAS_PATH => canvas_bytes = Some(buf),
            NODES_PATH => nodes_bytes = Some(buf),
            WIRES_PATH => wires_bytes = Some(buf),
            _ if is_object_entry(&name) => object_files.push((name, buf)),
            _ if name.starts_with("assets/") => {
                let filename = name.strip_prefix("assets/").unwrap();
                let (short, _) = parse_stored_blob_filename(filename)?;
                let actual_id = content_digest(&buf);
                if !actual_id.to_string().starts_with(&short) {
                    return Err(IoError::Invalid("asset hash does not match its path"));
                }
                if asset_blobs
                    .insert(filename.to_string(), (actual_id, buf))
                    .is_some()
                {
                    return Err(IoError::Invalid("duplicate asset entry"));
                }
            }
            _ if name.starts_with("cache/") => {
                let filename = name.strip_prefix("cache/").unwrap();
                let (short, _) = parse_stored_blob_filename(filename)?;
                let actual_id = content_digest(&buf);
                if !actual_id.to_string().starts_with(&short) {
                    return Err(IoError::Invalid("asset hash does not match its path"));
                }
                cache_blobs.insert(filename.to_string(), (actual_id, buf));
            }
            _ if is_safe_extension_entry(&name) => extra_entries.push((name, buf)),
            _ => return Err(IoError::Invalid("unknown zip entry")),
        }
    }

    let manifest: V3Manifest = serde_json::from_slice(
        manifest_bytes
            .as_deref()
            .ok_or(IoError::Invalid("missing manifest.json"))?,
    )?;
    if manifest.format != FORMAT {
        return Err(IoError::Invalid("unsupported format"));
    }
    if manifest.version != VERSION {
        return Err(IoError::Invalid("unsupported version"));
    }

    let canvas: V2Canvas = serde_json::from_slice(
        canvas_bytes
            .as_deref()
            .ok_or(IoError::Invalid("missing canvas.json"))?,
    )?;
    let nodes: Vec<V3Node> = serde_json::from_slice(
        nodes_bytes
            .as_deref()
            .ok_or(IoError::Invalid("missing graph/nodes.json"))?,
    )?;
    let wires: Vec<V2Wire> = serde_json::from_slice(
        wires_bytes
            .as_deref()
            .ok_or(IoError::Invalid("missing graph/wires.json"))?,
    )?;

    let mut packed_objects = Vec::new();
    for (_, bytes) in object_files {
        let object: V3Object = serde_json::from_slice(&bytes)?;
        packed_objects.push(object);
    }

    if manifest.counts.nodes != nodes.len()
        || manifest.counts.wires != wires.len()
        || manifest.counts.assets != asset_blobs.len()
    {
        return Err(IoError::Invalid("manifest counts mismatch"));
    }

    let mut blobs_by_filename: HashMap<String, AssetId> = HashMap::new();
    let mut blobs_by_id: HashMap<AssetId, Vec<u8>> = HashMap::new();
    for (name, (id, bytes)) in asset_blobs.into_iter().chain(cache_blobs.into_iter()) {
        blobs_by_filename.insert(name, id);
        blobs_by_id.entry(id).or_insert(bytes);
    }

    let mut records: HashMap<String, PendingRecord> = HashMap::new();
    let mut used_assets: HashSet<AssetId> = HashSet::new();
    let mut pending_flows = Vec::new();

    fn flatten_objects(
        object: V3Object,
        out: &mut Vec<V3Object>,
        children_of: &mut HashMap<String, Vec<String>>,
    ) {
        let mut object = object;
        let children = std::mem::take(&mut object.children);
        children_of.insert(
            object.key.clone(),
            children.iter().map(|child| child.key.clone()).collect(),
        );
        out.push(object);
        for child in children {
            flatten_objects(child, out, children_of);
        }
    }

    let mut flat_objects = Vec::new();
    let mut children_of: HashMap<String, Vec<String>> = HashMap::new();
    for object in packed_objects {
        flatten_objects(object, &mut flat_objects, &mut children_of);
    }
    if manifest.counts.objects != flat_objects.len() {
        return Err(IoError::Invalid("manifest counts mismatch"));
    }

    for obj in flat_objects {
        if obj.key.is_empty() || records.contains_key(&obj.key) {
            return Err(IoError::Invalid("duplicate object id"));
        }
        let mut map = match obj.data {
            serde_json::Value::Object(m) => m,
            _ => return Err(IoError::Invalid("object data must be an object")),
        };
        if map.contains_key("type") {
            return Err(IoError::Invalid("unexpected type field in object data"));
        }
        let kind = if obj.kind == "clip_group" {
            "group".to_string()
        } else {
            obj.kind.clone()
        };
        map.insert("type".to_string(), serde_json::Value::String(kind));
        let mut fp: FilePayload = serde_json::from_value(serde_json::Value::Object(map))?;
        match &mut fp {
            FilePayload::Image { asset, .. }
            | FilePayload::AnimatedImage { asset, .. }
            | FilePayload::Svg { asset, .. } => {
                let id = blobs_by_filename
                    .get(asset.as_str())
                    .copied()
                    .ok_or(IoError::Invalid("missing asset"))?;
                *asset = id.to_string();
            }
            FilePayload::CodeBlock { code, asset, .. } => {
                if let Some(asset_name) = asset.as_deref() {
                    let id = blobs_by_filename
                        .get(asset_name)
                        .copied()
                        .ok_or(IoError::Invalid("missing asset"))?;
                    let bytes = blobs_by_id
                        .get(&id)
                        .ok_or(IoError::Invalid("missing asset"))?;
                    *code = String::from_utf8_lossy(bytes).into_owned();
                    used_assets.insert(id);
                }
            }
            FilePayload::Markdown {
                markdown, asset, ..
            } => {
                if let Some(asset_name) = asset.as_deref() {
                    let id = blobs_by_filename
                        .get(asset_name)
                        .copied()
                        .ok_or(IoError::Invalid("missing asset"))?;
                    let bytes = blobs_by_id
                        .get(&id)
                        .ok_or(IoError::Invalid("missing asset"))?;
                    *markdown = String::from_utf8_lossy(bytes).into_owned();
                    used_assets.insert(id);
                }
            }
            FilePayload::ComicGrid { root, .. } => {
                rewrite_comic_node_assets_from_v2(root, &blobs_by_filename)?;
            }
            FilePayload::Flow { start, end, .. } => {
                pending_flows.push((
                    obj.key.clone(),
                    crate::io_flow::take_for_placeholder(start),
                    crate::io_flow::take_for_placeholder(end),
                ));
            }
            _ => {}
        }
        let payload = file_payload_into_payload(fp, &blobs_by_id, &mut used_assets)?;
        records.insert(
            obj.key.clone(),
            PendingRecord {
                key: obj.key,
                name: obj.name,
                original_name: obj.original_name,
                parent: obj.parent,
                z: obj.z.unwrap_or(0),
                transform: obj.transform.into(),
                payload,
                preview_cache: None,
                meta: obj.meta,
            },
        );
    }

    for mut node in nodes {
        if node.key.is_empty() {
            node.key = crate::data::new_object_key();
        }
        if records.contains_key(&node.key) {
            return Err(IoError::Invalid("duplicate node id"));
        }
        let width_locked = node.width_locked;
        let height_locked = node.height_locked;
        let frame_locked = node.frame_locked;
        let width = node.width;
        let height = node.height;
        let content_scale = node.content_scale;
        let mut node_payload =
            node_from_serde_parts(&node.kind, node.collapsed, node.params, node.output)?;
        let preview_cache = if let Some(asset_name) = node.preview_cache {
            if node_payload.kind() != NodeKind::ImageOutput {
                return Err(IoError::Invalid("preview_cache on non-output node"));
            }
            match blobs_by_filename.get(asset_name.as_str()).copied() {
                Some(aid) => {
                    used_assets.insert(aid);
                    Some(aid)
                }
                None => None, // Missing cache is recomputed after load.
            }
        } else {
            None
        };
        apply_saved_node_frame(
            &mut node_payload,
            width_locked,
            height_locked,
            frame_locked,
            width,
            height,
            content_scale,
        );
        let name = if node.name.trim().is_empty() {
            match &node_payload.params {
                NodeParams::Custom(c) if !c.title.trim().is_empty() => c.title.clone(),
                NodeParams::Custom(c) => c.type_id.clone(),
                _ => NodeKind::parse(&node.kind)
                    .map(|k| k.default_title().to_string())
                    .unwrap_or_else(|| node.kind.clone()),
            }
        } else {
            node.name
        };
        records.insert(
            node.key.clone(),
            PendingRecord {
                key: node.key,
                name,
                original_name: node.original_name,
                parent: node.parent,
                z: node.z.unwrap_or(0),
                transform: Transform2D {
                    translation: Vec2::new(node.position[0], node.position[1]),
                    rotation: 0.0,
                    scale: Vec2::new(1.0, 1.0),
                },
                payload: Payload::Node(node_payload),
                preview_cache,
                meta: node.meta,
            },
        );
    }

    for rec in records.values() {
        let Some(mut p) = rec.parent.clone() else {
            continue;
        };
        let mut guard = 0usize;
        loop {
            if p == rec.key || guard > records.len() {
                return Err(IoError::Invalid("parent cycle"));
            }
            let Some(parent_rec) = records.get(&p) else {
                return Err(IoError::Invalid("missing parent"));
            };
            guard += 1;
            match &parent_rec.parent {
                Some(next) => p = next.clone(),
                None => break,
            }
        }
    }

    let mut document = Document::new();
    for (k, v) in manifest.meta {
        document.set_meta(k, Some(v));
    }
    for (path, bytes) in extra_entries {
        document.set_extra_archive_entry(path, Some(Arc::from(bytes)));
    }
    for (asset, bytes) in &blobs_by_id {
        let staged = document.stage_asset(bytes);
        if staged != *asset {
            return Err(IoError::Invalid("asset hash does not match its path"));
        }
    }

    let insert_order = stacking_order(&canvas.order, &records, &children_of)?;

    let mut key_to_obj: HashMap<String, ObjectId> = HashMap::with_capacity(records.len());
    let mut pending_parents: Vec<(ObjectId, String)> = Vec::new();
    for (z, key) in insert_order.into_iter().enumerate() {
        let rec = records.remove(&key).expect("record");
        let obj_id = document
            .objects_insert_loaded_v3(
                rec.name,
                rec.key.clone(),
                rec.original_name,
                rec.transform,
                z as i32,
                rec.payload,
            )
            .ok_or(IoError::Invalid("could not insert v3 object"))?;
        if let Some(preview_asset) = rec.preview_cache {
            let _ = document.set_output_preview_staged(obj_id, preview_asset);
        }
        for (mk, mv) in rec.meta {
            document.set_object_meta(obj_id, mk, Some(mv));
        }
        key_to_obj.insert(rec.key, obj_id);
        if let Some(parent_str) = rec.parent {
            pending_parents.push((obj_id, parent_str));
        }
    }
    for (child, parent_str) in pending_parents {
        let parent_id = key_to_obj
            .get(&parent_str)
            .copied()
            .ok_or(IoError::Invalid("missing parent"))?;
        document
            .set_parent(child, Some(parent_id))
            .map_err(|_| IoError::Invalid("bad parent"))?;
    }

    resolve_image_input_sources(&mut document);

    for (key, start, end) in pending_flows {
        let id = key_to_obj[&key];
        let Some(Payload::Flow(mut flow)) = document.object_payload(id) else {
            continue;
        };
        let mut resolve = |name: &str| {
            document
                .object_by_key(name)
                .or_else(|| key_to_obj.get(name).copied())
                .filter(|&target| document.is_flow_target(target))
        };
        flow.start = crate::io_flow::end_from_file(start, &mut resolve)
            .map_err(|_| IoError::Invalid("missing flow target"))?;
        flow.end = crate::io_flow::end_from_file(end, &mut resolve)
            .map_err(|_| IoError::Invalid("missing flow target"))?;
        document.replace_payload(id, Payload::Flow(flow));
    }

    let mut wire_ids = HashSet::with_capacity(wires.len());
    for wire in wires {
        if wire.id.is_empty() || !wire_ids.insert(wire.id) {
            return Err(IoError::Invalid("duplicate wire id"));
        }
        let (from_str, from_sock_str) = wire
            .from
            .rsplit_once('.')
            .ok_or(IoError::Invalid("bad wire source endpoint"))?;
        let (to_str, to_sock_str) = wire
            .to
            .rsplit_once('.')
            .ok_or(IoError::Invalid("bad wire target endpoint"))?;
        let from_object = key_to_obj
            .get(from_str)
            .copied()
            .or_else(|| document.object_by_key(from_str))
            .ok_or(IoError::Invalid("missing wire source object"))?;
        let to_object = key_to_obj
            .get(to_str)
            .copied()
            .or_else(|| document.object_by_key(to_str))
            .ok_or(IoError::Invalid("missing wire target object"))?;
        let from_socket =
            SocketKey::intern(from_sock_str).ok_or(IoError::Invalid("unknown socket"))?;
        let to_socket = SocketKey::intern(to_sock_str).ok_or(IoError::Invalid("unknown socket"))?;
        if matches!(
            document.object_payload(to_object),
            Some(Payload::Node(node)) if matches!(node.params, NodeParams::ResizeImage { .. })
        ) && matches!(
            to_socket,
            SocketKey::VECTOR | SocketKey::WIDTH | SocketKey::HEIGHT
        ) {
            continue;
        }
        if from_socket == SocketKey::VECTOR
            && matches!(
                document.object_payload(from_object),
                Some(Payload::Node(node)) if matches!(node.params, NodeParams::ImageInput { .. })
            )
        {
            continue;
        }
        document
            .connect(from_object, from_socket, to_object, to_socket)
            .map_err(crate::io::connection_error)?;
    }

    let saved_view = canvas.view.filter(|v| {
        v.pan[0].is_finite() && v.pan[1].is_finite() && v.zoom.is_finite() && v.zoom > 0.0
    });
    let mut seen_sel = HashSet::new();
    let selection: Vec<ObjectId> = canvas
        .selection
        .into_iter()
        .filter_map(|s| {
            key_to_obj
                .get(&s)
                .copied()
                .or_else(|| document.object_by_key(&s))
        })
        .filter(|id| seen_sel.insert(*id))
        .collect();

    let saved_at_unix = DateTime::parse_from_rfc3339(&manifest.saved_at)
        .map(|dt| dt.timestamp().max(0) as u64)
        .unwrap_or(0);
    let meta =
        if !manifest.app_name.is_empty() || !manifest.app_version.is_empty() || saved_at_unix > 0 {
            Some(DocumentMeta {
                saved_at_unix,
                app_name: manifest.app_name,
                app_version: manifest.app_version,
            })
        } else {
            None
        };

    Ok((document, saved_view, selection, meta))
}

impl Document {
    fn objects_insert_loaded_v3(
        &mut self,
        name: String,
        key: String,
        original_name: String,
        transform: Transform2D,
        z_index: i32,
        payload: Payload,
    ) -> Option<ObjectId> {
        if !self.retain_payload_checked(&payload) {
            return None;
        }
        let payload_id = self.insert_loaded_payload_record(payload);
        let id = self.insert_loaded_object_record(name, None, transform, z_index, payload_id, key);
        if !original_name.is_empty() {
            self.set_original_name(id, original_name);
        }
        Some(id)
    }
}

#[cfg(test)]
mod animated_image_tests {
    use crate::{
        AddObject, Document, NewObject, OpResult, Payload, Session, Transform2D, Vec2,
        can_clip_members, load_duckx, save_duckx, socket_defs,
    };

    #[test]
    fn animated_image_v3_round_trip_and_constraints() {
        let mut session = Session::new(Vec2::new(1280.0, 720.0));
        let fake_gif = b"GIF89a\x02\x00\x02\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff!\xf9\x04\x00\x05\x00\x00\x00,\x00\x00\x00\x00\x02\x00\x02\x00\x00\x02\x02\x44\x01\x00!\xf9\x04\x00\x05\x00\x00\x00,\x00\x00\x00\x00\x02\x00\x02\x00\x00\x02\x02\x44\x01\x00;";
        let anim_id = match session.exec(AddObject {
            name: "Spinner".into(),
            object: NewObject::AnimatedImage {
                width: 120.0,
                height: 80.0,
                bytes: fake_gif.to_vec(),
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            other => panic!("expected Done, got {other:?}"),
        };

        let payload = session.document().object_payload(anim_id).unwrap();
        assert!(!payload.supports_rotation());
        assert!(payload.supports_resize());
        assert!(socket_defs(&payload).is_empty());

        // Non-history playback state setter should not push an undo entry.
        let history_before = session.history().can_undo();
        assert!(session.set_animated_image_playback(anim_id, false, 3));
        assert_eq!(session.history().can_undo(), history_before);
        let Some(Payload::AnimatedImage(anim)) = session.document().object_payload(anim_id) else {
            panic!("expected AnimatedImage");
        };
        assert!(!anim.playing);
        assert_eq!(anim.current_frame, 3);

        // Clipping masks must reject any selection containing an AnimatedImage.
        let mask_id = match session.exec(AddObject {
            name: "Mask".into(),
            object: NewObject::Path(crate::VectorPath::rectangle(64.0, 64.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) {
            OpResult::Done(id) => id,
            other => panic!("expected Done, got {other:?}"),
        };
        assert!(!can_clip_members(session.document(), &[anim_id, mask_id]));

        // Save and reload via v3 .duckx package.
        let mut doc = Document::new();
        let saved_id = doc
            .add_animated_image(
                "Spinner",
                120.0,
                80.0,
                fake_gif,
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let mut s2 = Session::new(Vec2::new(1280.0, 720.0));
        s2.replace_document(doc);
        assert!(s2.set_animated_image_playback(saved_id, false, 2));
        let bytes = save_duckx(s2.document()).expect("save v3");
        let loaded = load_duckx(&bytes).expect("load v3");
        let (reloaded_id, _) = loaded
            .iter_objects()
            .next()
            .expect("reloaded object");
        let Some(Payload::AnimatedImage(reloaded)) = loaded.object_payload(reloaded_id) else {
            panic!("expected AnimatedImage after reload");
        };
        assert_eq!(reloaded.width, 120.0);
        assert_eq!(reloaded.height, 80.0);
        assert!(!reloaded.playing);
        assert_eq!(reloaded.current_frame, 2);
        assert_eq!(
            loaded.asset_bytes(reloaded.asset).as_deref(),
            Some(fake_gif.as_slice())
        );
    }
}
