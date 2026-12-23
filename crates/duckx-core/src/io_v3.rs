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
    Document, NodeKind, NodeParams, Payload, SocketKey, is_clip_group, is_frame, is_group,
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

pub(crate) const VERSION: u32 = 3;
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

#[derive(Debug)]
pub(crate) struct V3SnapshotData {
    pub(crate) manifest: V3Manifest,
    pub(crate) canvas: V2Canvas,
    pub(crate) objects: Vec<(String, V3Object)>,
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
                && ext.len() <= 8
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

fn parse_stored_blob_filename(filename: &str) -> Result<(String, String), IoError> {
    if filename.contains('/') || filename.contains('\\') || filename.is_empty() {
        return Err(IoError::Invalid("bad asset name"));
    }
    let Some((stem, ext)) = filename.rsplit_once('.') else {
        return Err(IoError::Invalid("bad asset name"));
    };
    if ext.is_empty() || ext.len() > 8 || !ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(IoError::Invalid("bad asset name"));
    }
    let short = if stem.len() >= SHA256_16_LEN {
        let candidate = &stem[stem.len() - SHA256_16_LEN..];
        if candidate.chars().all(|c| c.is_ascii_hexdigit())
            && (stem.len() == SHA256_16_LEN
                || stem.as_bytes().get(stem.len() - SHA256_16_LEN - 1) == Some(&b'_'))
        {
            candidate.to_ascii_lowercase()
        } else {
            return Err(IoError::Invalid("bad asset name"));
        }
    } else {
        return Err(IoError::Invalid("bad asset name"));
    };
    Ok((short, ext.to_string()))
}

fn is_pack_container(document: &Document, id: ObjectId) -> bool {
    is_group(document, id) || is_frame(document, id)
}

fn packed_under_container(document: &Document, id: ObjectId) -> bool {
    let mut current = document.object(id).and_then(|object| object.parent());
    for _ in 0..64 {
        let Some(parent) = current else {
            return false;
        };
        if is_pack_container(document, parent) {
            return true;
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

fn catalog_assets(document: &Document) -> AssetCatalog {
    let mut live_assets: HashSet<AssetId> = HashSet::new();
    let mut cache_only: HashSet<AssetId> = HashSet::new();
    let mut slug_for: HashMap<AssetId, String> = HashMap::new();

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

    // A preview that is also a live canvas asset stays in assets/.
    cache_only.retain(|id| !live_assets.contains(id));

    let mut assets_vec: Vec<(AssetId, String, Arc<[u8]>)> = document
        .assets()
        .iter()
        .filter(|(id, _)| live_assets.contains(id))
        .map(|(id, bytes)| {
            let slug = slug_for.get(&id).cloned().unwrap_or_default();
            let name = stored_blob_filename(&slug, id, asset_extension(bytes));
            (id, name, Arc::clone(bytes))
        })
        .collect();
    assets_vec.sort_by_key(|(id, _, _)| id.as_bytes());

    let mut cache_vec: Vec<(AssetId, String, Arc<[u8]>)> = document
        .assets()
        .iter()
        .filter(|(id, _)| cache_only.contains(id))
        .map(|(id, bytes)| {
            let slug = slug_for.get(&id).cloned().unwrap_or_default();
            let name = stored_blob_filename(&slug, id, asset_extension(bytes));
            (id, name, Arc::clone(bytes))
        })
        .collect();
    cache_vec.sort_by_key(|(id, _, _)| id.as_bytes());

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
    let is_image_or_svg = matches!(payload, Payload::Image(_) | Payload::Svg(_));
    let mut fp = FilePayload::from(payload);
    match &mut fp {
        FilePayload::Image { asset, .. } | FilePayload::Svg { asset, .. } => {
            if let Ok(aid) = crate::io::parse_asset_name(asset)
                && let Some(filename) = asset_filenames.get(&aid)
            {
                *asset = filename.clone();
            }
        }
        FilePayload::ComicGrid { root, .. } => {
            rewrite_comic_node_assets_for_v2(root, asset_filenames);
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
        if stored.is_empty() && is_image_or_svg {
            object.name().to_string()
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

pub(crate) fn build_v3_snapshot(document: &Document, options: SaveOptions) -> V3SnapshotData {
    let catalog = catalog_assets(document);
    let ordered_ids = document.stack_order();

    let mut objects = Vec::new();
    let mut nodes = Vec::new();
    let mut top_level_order = Vec::new();

    for &id in &ordered_ids {
        let Some(object) = document.object(id) else {
            continue;
        };
        let Some(payload) = document.payload(object.payload()) else {
            continue;
        };
        match payload {
            Payload::Node(node) => {
                let (kind, collapsed, params, output) = node_to_serde_parts(&node);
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
                nodes.push(V3Node {
                    kind,
                    name: object.name().to_string(),
                    key: object.key().to_string(),
                    original_name: object.original_name().to_string(),
                    parent,
                    z: Some(object.z_index()),
                    position: [
                        object.transform().translation.x,
                        object.transform().translation.y,
                    ],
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
                // Top-level nodes share canvas.order with top-level objects.
                // Node Group members stay in nodes.json, structured by z.
                if object.parent().is_none() {
                    top_level_order.push(object.key().to_string());
                }
            }
            _ => {
                if packed_under_container(document, id) {
                    continue;
                }
                if let Some(serialized) = serialize_object(document, id, &catalog.filenames, true) {
                    let slug = sanitize_slug(&serialized.name);
                    let path = object_filename(&serialized.kind, &slug, &serialized.key);
                    objects.push((path, serialized));
                    top_level_order.push(object.key().to_string());
                }
            }
        }
    }

    nodes.sort_by_key(|node| node.z.unwrap_or(0));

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
        wires.push(V2Wire {
            id: format!("w{next_wire}"),
            from: format!("{from_key}.{}", conn.from_socket.as_str()),
            to: format!("{to_key}.{}", conn.to_socket.as_str()),
        });
        next_wire += 1;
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

    let object_count = count_objects(&objects);
    let saved_at = Local::now().to_rfc3339();
    let manifest = V3Manifest {
        format: FORMAT.to_string(),
        version: VERSION,
        app_name: options.app_name.unwrap_or_default(),
        app_version: options.app_version.unwrap_or_default(),
        saved_at,
        counts: V3Counts {
            objects: object_count,
            nodes: nodes.len(),
            wires: wires.len(),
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
    let extra_entries = document
        .extra_archive_entries()
        .iter()
        .map(|(k, v)| (k.clone(), Arc::clone(v)))
        .collect();

    V3SnapshotData {
        manifest,
        canvas,
        objects,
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

fn is_object_entry(name: &str) -> bool {
    name.starts_with("objects/")
        && name.ends_with(".json")
        && name != "objects/_index.json"
        && !name["objects/".len()..].contains('/')
}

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

    let mut records: HashMap<String, PendingRecord> = HashMap::new();
    let mut used_assets: HashSet<AssetId> = HashSet::new();
    let mut pending_flows = Vec::new();

    fn flatten_objects(object: V3Object, out: &mut Vec<V3Object>) {
        let mut object = object;
        let children = std::mem::take(&mut object.children);
        out.push(object);
        for child in children {
            flatten_objects(child, out);
        }
    }

    let mut flat_objects = Vec::new();
    for object in packed_objects {
        flatten_objects(object, &mut flat_objects);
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
            FilePayload::Image { asset, .. } | FilePayload::Svg { asset, .. } => {
                let id = blobs_by_filename
                    .get(asset.as_str())
                    .copied()
                    .ok_or(IoError::Invalid("missing asset"))?;
                *asset = id.to_string();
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

    let mut insert_order: Vec<String> = records.keys().cloned().collect();
    insert_order.sort_by(|a, b| {
        let za = records.get(a).map(|r| r.z).unwrap_or(0);
        let zb = records.get(b).map(|r| r.z).unwrap_or(0);
        za.cmp(&zb).then_with(|| a.cmp(b))
    });

    let mut key_to_obj: HashMap<String, ObjectId> = HashMap::with_capacity(records.len());
    let mut pending_parents: Vec<(ObjectId, String)> = Vec::new();
    for key in insert_order {
        let rec = records.remove(&key).expect("record");
        let obj_id = document
            .objects_insert_loaded_v3(
                rec.name,
                rec.key.clone(),
                rec.original_name,
                rec.transform,
                rec.z,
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
