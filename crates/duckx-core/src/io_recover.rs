//! Tolerant `.duckx` v2/v3 load path used by [`crate::io::load_duckx_package`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use chrono::DateTime;

use crate::data::{
    Document, NodeKind, NodeParams, NodePayload, Payload, Placeholder, SocketKey, new_object_key,
};
use crate::io::{
    DocumentMeta, FilePayload, IoError, SavedView, file_payload_into_payload, parse_asset_name,
};
use crate::io_v2::{
    CANVAS_PATH, FORMAT, MANIFEST_PATH, NODES_PATH, OBJECTS_PATH, V2Canvas, V2Manifest, V2Node,
    V2Object, V2Wire, WIRES_PATH, apply_saved_node_frame, is_safe_extension_entry,
    node_from_serde_parts,
};
use crate::io_v3::{V3Manifest, V3Node, V3Object};
use crate::math::{Transform2D, Vec2};
use crate::recovery::{
    RecoveryIssue, RecoveryReport, ScannedPackage, UnreferencedAsset, asset_bytes_decodable,
    finite_or, original_asset_stem, sentinel_asset_id, stash_recovery, usable_size,
};
use crate::{AssetId, ObjectId, content_digest};

struct LoadedAsset {
    filename: String,
    id: AssetId,
    bytes: Vec<u8>,
}

struct Pending {
    key: String,
    stable_key: String,
    name: String,
    original_name: String,
    parent: Option<String>,
    z: i32,
    transform: Transform2D,
    payload: Payload,
    preview_cache: Option<AssetId>,
    meta: BTreeMap<String, serde_json::Value>,
    missing_asset: Option<String>,
    doc_asset: Option<AssetId>,
    asset_aliases: Vec<(AssetId, String)>,
    flow_ends: Option<(crate::io_flow::FileFlowEnd, crate::io_flow::FileFlowEnd)>,
    place_beside: bool,
}

pub(crate) fn load_v3_recovered(
    scanned: &ScannedPackage,
    report: &mut RecoveryReport,
) -> Result<(Document, Option<SavedView>, Vec<ObjectId>, Option<DocumentMeta>), IoError> {
    let manifest = parse_v3_manifest(scanned, report)?;
    let canvas = parse_canvas(scanned, report);
    let assets = ingest_assets(scanned, report, true);
    let cache = ingest_cache(scanned, report);
    let mut blobs_by_filename: HashMap<String, AssetId> = HashMap::new();
    let mut blobs_by_id: HashMap<AssetId, Vec<u8>> = HashMap::new();
    for asset in assets.iter().chain(cache.iter()) {
        blobs_by_filename.insert(asset.filename.clone(), asset.id);
        blobs_by_id.entry(asset.id).or_insert_with(|| asset.bytes.clone());
    }

    let mut records: HashMap<String, Pending> = HashMap::new();
    let mut children_of: HashMap<String, Vec<String>> = HashMap::new();
    let mut recovery_raw: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let object_files = collect_named(scanned, |name| {
        name.starts_with("objects/")
            && name.ends_with(".json")
            && name != "objects/_index.json"
            && !name["objects/".len()..].contains('/')
    });
    let container_manifests = collect_named(scanned, |name| {
        name.starts_with("containers/")
            && name.ends_with("/container.json")
            && name["containers/".len()..].matches('/').count() == 1
    });
    let objects_expected = manifest
        .as_ref()
        .is_some_and(|manifest| manifest.counts.objects > 0)
        || canvas.order.iter().any(|key| {
            scanned.files.get(NODES_PATH).is_none_or(|bytes| {
                !String::from_utf8_lossy(bytes).contains(key)
            })
        });
    if object_files.is_empty() && container_manifests.is_empty() && objects_expected {
        report.push(RecoveryIssue::new(
            "objects_missing",
            "No object files were found",
        ));
    }
    for (path, bytes) in object_files {
        match serde_json::from_slice::<serde_json::Value>(&bytes) {
            Ok(value) => {
                let _ = flatten_v3_value(
                    value,
                    &path,
                    &blobs_by_filename,
                    &blobs_by_id,
                    &mut records,
                    &mut children_of,
                    report,
                    &mut recovery_raw,
                );
            }
            Err(_) => {
                let key = key_from_object_path(&path).unwrap_or_else(new_object_key);
                stash_recovery(&mut recovery_raw, &path, &bytes);
                report.push(
                    RecoveryIssue::new("object_unreadable", format!("Object file `{path}` cannot be read"))
                        .with_key(key.clone())
                        .with_path(path.clone()),
                );
                insert_placeholder(
                    &mut records,
                    key,
                    "Damaged object",
                    "unknown",
                    Some(crate::recovery::recovery_path_for(&path)),
                    report,
                );
            }
        }
    }

    let mut wires = parse_wires(scanned, report, &mut recovery_raw);

    // Load `.duckx` v4 nested container folders (`containers/<slug>_<key>/`).
    let mut container_dirs: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for (path, bytes) in container_manifests {
        if let Some(dir) = path.strip_suffix("/container.json") {
            container_dirs.insert(dir.to_string(), bytes);
        }
    }
    for (dir, manifest_bytes) in container_dirs {
        let manifest_path = format!("{dir}/container.json");
        let parsed = serde_json::from_slice::<serde_json::Value>(&manifest_bytes);
        let (container_key, origin, is_local, declared_order) = match parsed {
            Ok(mut value) => {
                let is_local = value
                    .get("coordinate_space")
                    .and_then(|v| v.as_str())
                    .is_none_or(|s| s == "local");
                let declared_order: Vec<String> = value
                    .get("order")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                if let Some(map) = value.as_object_mut() {
                    map.remove("coordinate_space");
                    map.remove("order");
                    if map.get("kind").and_then(|v| v.as_str()) == Some("container") {
                        map.insert("kind".into(), serde_json::Value::String("frame".into()));
                    }
                }
                let origin = value
                    .get("transform")
                    .and_then(|t| t.get("position"))
                    .and_then(|p| p.as_array())
                    .filter(|arr| arr.len() == 2)
                    .map(|arr| {
                        Vec2::new(
                            arr[0].as_f64().unwrap_or(0.0) as f32,
                            arr[1].as_f64().unwrap_or(0.0) as f32,
                        )
                    })
                    .unwrap_or(Vec2::ZERO);
                let key = flatten_v3_value(
                    value,
                    &manifest_path,
                    &blobs_by_filename,
                    &blobs_by_id,
                    &mut records,
                    &mut children_of,
                    report,
                    &mut recovery_raw,
                );
                (key, origin, is_local, declared_order)
            }
            Err(_) => {
                let key = key_from_container_dir(&dir).unwrap_or_else(new_object_key);
                stash_recovery(&mut recovery_raw, &manifest_path, &manifest_bytes);
                report.push(
                    RecoveryIssue::new(
                        "object_unreadable",
                        format!("Container file `{manifest_path}` cannot be read"),
                    )
                    .with_key(key.clone())
                    .with_path(manifest_path.clone()),
                );
                insert_placeholder(
                    &mut records,
                    key.clone(),
                    "Damaged container",
                    "container",
                    Some(crate::recovery::recovery_path_for(&manifest_path)),
                    report,
                );
                (key, Vec2::ZERO, false, Vec::new())
            }
        };
        if !declared_order.is_empty() {
            children_of.insert(container_key.clone(), declared_order);
        }

        let obj_prefix = format!("{dir}/objects/");
        let c_objects = collect_named(scanned, |name| {
            name.starts_with(&obj_prefix)
                && name.ends_with(".json")
                && !name[obj_prefix.len()..].contains('/')
        });
        for (path, bytes) in c_objects {
            match serde_json::from_slice::<serde_json::Value>(&bytes) {
                Ok(mut value) => {
                    if is_local {
                        shift_v3_json_value(&mut value, origin.x, origin.y);
                    }
                    let child_key = flatten_v3_value(
                        value,
                        &path,
                        &blobs_by_filename,
                        &blobs_by_id,
                        &mut records,
                        &mut children_of,
                        report,
                        &mut recovery_raw,
                    );
                    if let Some(rec) = records.get_mut(&child_key)
                        && rec.parent.is_none()
                    {
                        rec.parent = Some(container_key.clone());
                        rec.place_beside = false;
                    }
                }
                Err(_) => {
                    let key = key_from_object_path(&path).unwrap_or_else(new_object_key);
                    stash_recovery(&mut recovery_raw, &path, &bytes);
                    report.push(
                        RecoveryIssue::new(
                            "object_unreadable",
                            format!("Object file `{path}` cannot be read"),
                        )
                        .with_key(key.clone())
                        .with_path(path.clone()),
                    );
                    insert_placeholder(
                        &mut records,
                        key,
                        "Damaged object",
                        "unknown",
                        Some(crate::recovery::recovery_path_for(&path)),
                        report,
                    );
                }
            }
        }

        let c_nodes_path = format!("{dir}/graph/nodes.json");
        if let Some(node_bytes) = scanned.files.get(&c_nodes_path) {
            match serde_json::from_slice::<Vec<serde_json::Value>>(node_bytes) {
                Ok(items) => {
                    let mut c_nodes = Vec::new();
                    for item in items {
                        match serde_json::from_value::<V3Node>(item) {
                            Ok(mut node) => {
                                if is_local {
                                    node.position[0] += origin.x;
                                    node.position[1] += origin.y;
                                }
                                if node.parent.is_none() {
                                    node.parent = Some(container_key.clone());
                                }
                                c_nodes.push(node);
                            }
                            Err(_) => {
                                report.push(
                                    RecoveryIssue::new(
                                        "node_unreadable",
                                        format!("A node in `{c_nodes_path}` cannot be read"),
                                    )
                                    .with_path(c_nodes_path.clone()),
                                );
                            }
                        }
                    }
                    ingest_nodes(
                        c_nodes,
                        &blobs_by_filename,
                        &mut records,
                        report,
                        &mut recovery_raw,
                        true,
                    );
                }
                Err(_) => {
                    stash_recovery(&mut recovery_raw, &c_nodes_path, node_bytes);
                    report.push(
                        RecoveryIssue::new(
                            "nodes_unreadable",
                            format!("`{c_nodes_path}` cannot be read"),
                        )
                        .with_path(c_nodes_path.clone()),
                    );
                }
            }
        }

        let c_wires_path = format!("{dir}/graph/wires.json");
        if let Some(wire_bytes) = scanned.files.get(&c_wires_path) {
            match serde_json::from_slice::<Vec<V2Wire>>(wire_bytes) {
                Ok(c_wires) => wires.extend(c_wires),
                Err(_) => {
                    stash_recovery(&mut recovery_raw, &c_wires_path, wire_bytes);
                    report.push(
                        RecoveryIssue::new(
                            "wires_unreadable",
                            format!("`{c_wires_path}` cannot be read"),
                        )
                        .with_path(c_wires_path.clone()),
                    );
                }
            }
        }
    }

    let nodes = parse_nodes_v3(scanned, report, &mut recovery_raw, &mut records);
    ingest_nodes(
        nodes,
        &blobs_by_filename,
        &mut records,
        report,
        &mut recovery_raw,
        true,
    );

    if let Some(counts) = manifest.as_ref().map(|m| &m.counts) {
        let object_count = records
            .values()
            .filter(|rec| !matches!(rec.payload, Payload::Node(_)))
            .count();
        let node_count = records
            .values()
            .filter(|rec| matches!(rec.payload, Payload::Node(_)))
            .count();
        if counts.objects != object_count
            || counts.nodes != node_count
            || counts.assets != assets.len()
        {
            report.push(RecoveryIssue::new(
                "manifest_counts_mismatch",
                format!(
                    "Manifest counts do not match package contents (objects {}/{}, nodes {}/{}, assets {}/{})",
                    counts.objects, object_count, counts.nodes, node_count, counts.assets, assets.len()
                ),
            ));
        }
    }

    place_missing_order_placeholders(&canvas.order, &mut records, report);
    place_missing_wire_placeholders(&wires, &mut records, report);
    place_loose_placeholders(&mut records);
    repair_parents(&mut records, report);
    finish_load(
        scanned,
        report,
        manifest.as_ref().map(|m| m.meta.clone()).unwrap_or_default(),
        manifest.as_ref().and_then(v3_meta),
        canvas,
        records,
        &children_of,
        wires,
        assets,
        cache,
        blobs_by_id,
        recovery_raw,
        true,
    )
}

pub(crate) fn load_v2_recovered(
    scanned: &ScannedPackage,
    report: &mut RecoveryReport,
) -> Result<(Document, Option<SavedView>, Vec<ObjectId>, Option<DocumentMeta>), IoError> {
    let manifest = parse_v2_manifest(scanned, report)?;
    let canvas = parse_canvas(scanned, report);
    let assets = ingest_assets(scanned, report, false);
    let mut blobs_by_filename: HashMap<String, AssetId> = HashMap::new();
    let mut blobs_by_id: HashMap<AssetId, Vec<u8>> = HashMap::new();
    for asset in &assets {
        blobs_by_filename.insert(asset.filename.clone(), asset.id);
        blobs_by_id.entry(asset.id).or_insert_with(|| asset.bytes.clone());
    }

    let mut records: HashMap<String, Pending> = HashMap::new();
    let mut recovery_raw: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    match scanned.files.get(OBJECTS_PATH) {
        None => {
            report.push(
                RecoveryIssue::new("objects_missing", "objects.json is missing")
                    .with_path(OBJECTS_PATH),
            );
        }
        Some(bytes) => match serde_json::from_slice::<Vec<serde_json::Value>>(bytes) {
            Ok(items) => {
                for (index, item) in items.into_iter().enumerate() {
                    match serde_json::from_value::<V2Object>(item.clone()) {
                        Ok(object) => ingest_v2_object(
                            object,
                            &blobs_by_filename,
                            &blobs_by_id,
                            &mut records,
                            report,
                            &mut recovery_raw,
                        ),
                        Err(_) => {
                            let raw = serde_json::to_vec(&item).unwrap_or_default();
                            let path = format!("objects.json#{index}");
                            stash_recovery(&mut recovery_raw, &path, &raw);
                            let key = item
                                .get("key")
                                .and_then(|v| v.as_str())
                                .filter(|k| !k.is_empty())
                                .map(str::to_string)
                                .or_else(|| {
                                    item.get("id")
                                        .and_then(|v| v.as_str())
                                        .map(str::to_string)
                                })
                                .unwrap_or_else(new_object_key);
                            report.push(
                                RecoveryIssue::new(
                                    "object_unreadable",
                                    format!("Object {index} in objects.json cannot be read"),
                                )
                                .with_key(key.clone())
                                .with_path(path.clone()),
                            );
                            insert_placeholder(
                                &mut records,
                                key,
                                "Damaged object",
                                "unknown",
                                Some(crate::recovery::recovery_path_for(&path)),
                                report,
                            );
                        }
                    }
                }
            }
            Err(_) => {
                stash_recovery(&mut recovery_raw, OBJECTS_PATH, bytes);
                report.push(
                    RecoveryIssue::new("objects_unreadable", "objects.json cannot be read")
                        .with_path(OBJECTS_PATH),
                );
            }
        },
    }

    let nodes = parse_nodes_v2(scanned, report, &mut recovery_raw, &mut records);
    ingest_nodes(
        nodes,
        &blobs_by_filename,
        &mut records,
        report,
        &mut recovery_raw,
        false,
    );

    if let Some(counts) = manifest.as_ref().map(|m| &m.counts) {
        let object_count = records
            .values()
            .filter(|rec| !matches!(rec.payload, Payload::Node(_)))
            .count();
        let node_count = records
            .values()
            .filter(|rec| matches!(rec.payload, Payload::Node(_)))
            .count();
        if counts.objects != object_count
            || counts.nodes != node_count
            || counts.assets != assets.len()
        {
            report.push(RecoveryIssue::new(
                "manifest_counts_mismatch",
                "Manifest counts do not match package contents",
            ));
        }
    }

    place_missing_order_placeholders(&canvas.order, &mut records, report);
    let wires = parse_wires(scanned, report, &mut recovery_raw);
    place_missing_wire_placeholders(&wires, &mut records, report);
    place_loose_placeholders(&mut records);
    repair_parents(&mut records, report);
    finish_load(
        scanned,
        report,
        manifest.as_ref().map(|m| m.meta.clone()).unwrap_or_default(),
        manifest.as_ref().and_then(v2_meta),
        canvas,
        records,
        &HashMap::new(),
        wires,
        assets,
        Vec::new(),
        blobs_by_id,
        recovery_raw,
        false,
    )
}

fn parse_v3_manifest(
    scanned: &ScannedPackage,
    report: &mut RecoveryReport,
) -> Result<Option<V3Manifest>, IoError> {
    let Some(bytes) = scanned.files.get(MANIFEST_PATH) else {
        return Ok(None);
    };
    match serde_json::from_slice::<V3Manifest>(bytes) {
        Ok(manifest) => {
            if manifest.format != FORMAT {
                return Err(IoError::Invalid("unsupported format"));
            }
            if manifest.version > 4 {
                return Err(IoError::Invalid("unsupported version"));
            }
            Ok(Some(manifest))
        }
        Err(_) => {
            report.push(
                RecoveryIssue::new("manifest_corrupt", "manifest.json is corrupt")
                    .with_path(MANIFEST_PATH),
            );
            Ok(None)
        }
    }
}

fn parse_v2_manifest(
    scanned: &ScannedPackage,
    report: &mut RecoveryReport,
) -> Result<Option<V2Manifest>, IoError> {
    let Some(bytes) = scanned.files.get(MANIFEST_PATH) else {
        return Ok(None);
    };
    match serde_json::from_slice::<V2Manifest>(bytes) {
        Ok(manifest) => {
            if manifest.format != FORMAT {
                return Err(IoError::Invalid("unsupported format"));
            }
            Ok(Some(manifest))
        }
        Err(_) => {
            report.push(
                RecoveryIssue::new("manifest_corrupt", "manifest.json is corrupt")
                    .with_path(MANIFEST_PATH),
            );
            Ok(None)
        }
    }
}

fn parse_canvas(scanned: &ScannedPackage, report: &mut RecoveryReport) -> V2Canvas {
    let Some(bytes) = scanned.files.get(CANVAS_PATH) else {
        report.push(
            RecoveryIssue::new("canvas_missing", "canvas.json is missing; using a default view")
                .with_path(CANVAS_PATH),
        );
        return V2Canvas {
            view: None,
            selection: Vec::new(),
            order: Vec::new(),
        };
    };
    match serde_json::from_slice::<V2Canvas>(bytes) {
        Ok(canvas) => canvas,
        Err(_) => {
            report.push(
                RecoveryIssue::new(
                    "canvas_corrupt",
                    "canvas.json is corrupt; rebuilding order from existing objects",
                )
                .with_path(CANVAS_PATH),
            );
            V2Canvas {
                view: None,
                selection: Vec::new(),
                order: Vec::new(),
            }
        }
    }
}

fn collect_named(
    scanned: &ScannedPackage,
    pred: impl Fn(&str) -> bool,
) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    for (name, bytes) in &scanned.files {
        if pred(name) {
            out.push((name.clone(), bytes.clone()));
        }
    }
    for (name, bytes) in &scanned.duplicate_files {
        if pred(name) {
            out.push((name.clone(), bytes.clone()));
        }
    }
    out
}

fn ingest_assets(
    scanned: &ScannedPackage,
    report: &mut RecoveryReport,
    v3: bool,
) -> Vec<LoadedAsset> {
    let entries = collect_named(scanned, |name| name.starts_with("assets/"));
    let mut loaded: Vec<LoadedAsset> = Vec::new();
    let mut seen_names: HashMap<String, usize> = HashMap::new();
    for (path, bytes) in entries {
        let filename = path.strip_prefix("assets/").unwrap_or(&path).to_string();
        if filename.contains('/') {
            report.push(
                RecoveryIssue::new(
                    "nested_asset",
                    format!("Nested asset `{path}` was kept"),
                )
                .with_path(path.clone()),
            );
        }
        let filename = filename
            .rsplit('/')
            .next()
            .unwrap_or(filename.as_str())
            .to_string();
        let actual = content_digest(&bytes);
        let parsed_ok = if v3 {
            crate::io_v3::parse_stored_blob_filename_pub(&filename)
                .map(|(short, _)| actual.to_string().starts_with(&short))
                .unwrap_or(false)
        } else {
            crate::io_v2::parse_v2_asset_filename_pub(&filename)
                .map(|id| id == actual)
                .unwrap_or(false)
        };
        if !parsed_ok {
            report.push(
                RecoveryIssue::new(
                    "asset_renamed",
                    format!("Asset `{filename}` was renamed to match its content hash"),
                )
                .with_path(path.clone()),
            );
        }
        let claims_image = crate::image_format::detect_image_asset_extension(&bytes).is_some()
            || filename.rsplit_once('.').is_some_and(|(_, ext)| {
                crate::image_format::is_supported_image_extension(ext)
            });
        if claims_image && !asset_bytes_decodable(&bytes) {
            report.push(
                RecoveryIssue::new(
                    "asset_undecodable",
                    format!("Asset `{filename}` cannot be decoded as an image"),
                )
                .with_path(path.clone()),
            );
        }
        if let Some(&prev) = seen_names.get(&filename) {
            if loaded[prev].bytes == bytes {
                report.push(
                    RecoveryIssue::new(
                        "duplicate_asset",
                        format!("Duplicate asset `{filename}` with identical bytes was ignored"),
                    )
                    .with_path(path),
                );
                continue;
            }
            report.push(
                RecoveryIssue::new(
                    "duplicate_asset",
                    format!("Duplicate asset `{filename}` with different bytes was kept"),
                )
                .with_path(path.clone()),
            );
        }
        let mut stored_name = filename.clone();
        if seen_names.contains_key(&filename) {
            stored_name = format!("{}_{}", actual, filename);
        }
        seen_names.insert(filename.clone(), loaded.len());
        loaded.push(LoadedAsset {
            filename: stored_name,
            id: actual,
            bytes,
        });
        let _ = parsed_ok;
    }
    loaded
}

fn ingest_cache(scanned: &ScannedPackage, report: &mut RecoveryReport) -> Vec<LoadedAsset> {
    let entries = collect_named(scanned, |name| name.starts_with("cache/"));
    let mut loaded = Vec::new();
    for (path, bytes) in entries {
        let filename = path.strip_prefix("cache/").unwrap_or(&path).to_string();
        let actual = content_digest(&bytes);
        let parsed_ok = crate::io_v3::parse_stored_blob_filename_pub(&filename)
            .map(|(short, _)| actual.to_string().starts_with(&short))
            .unwrap_or(false);
        if !parsed_ok {
            report.push(
                RecoveryIssue::new(
                    "cache_dropped",
                    format!("Cache `{filename}` is corrupt or has a hash mismatch and will be recomputed"),
                )
                .with_path(path),
            );
            continue;
        }
        loaded.push(LoadedAsset {
            filename,
            id: actual,
            bytes,
        });
    }
    loaded
}

fn flatten_v3_value(
    value: serde_json::Value,
    path: &str,
    blobs_by_filename: &HashMap<String, AssetId>,
    blobs_by_id: &HashMap<AssetId, Vec<u8>>,
    records: &mut HashMap<String, Pending>,
    children_of: &mut HashMap<String, Vec<String>>,
    report: &mut RecoveryReport,
    recovery_raw: &mut BTreeMap<String, Vec<u8>>,
) -> String {
    let Some(map) = value.as_object() else {
        let key = key_from_object_path(path).unwrap_or_else(new_object_key);
        let key = unique_key(&key, records, report);
        stash_recovery(recovery_raw, path, &serde_json::to_vec(&value).unwrap_or_default());
        report.push(
            RecoveryIssue::new("object_unreadable", format!("Object `{path}` is not a JSON object"))
                .with_key(key.clone())
                .with_path(path),
        );
        insert_placeholder(records, key.clone(), "Damaged object", "unknown", Some(crate::recovery::recovery_path_for(path)), report);
        return key;
    };
    let children = map
        .get("children")
        .and_then(|value| value.as_array())
        .cloned()
        .unwrap_or_default();
    let mut envelope = map.clone();
    envelope.remove("children");
    let object = match serde_json::from_value::<V3Object>(serde_json::Value::Object(envelope.clone())) {
        Ok(object) => object,
        Err(_) => repair_v3_envelope(envelope, path, report),
    };
    flatten_v3_object(
        object,
        children,
        path,
        blobs_by_filename,
        blobs_by_id,
        records,
        children_of,
        report,
        recovery_raw,
    )
}

fn repair_v3_envelope(
    mut map: serde_json::Map<String, serde_json::Value>,
    path: &str,
    report: &mut RecoveryReport,
) -> V3Object {
    let key = map
        .get("key")
        .and_then(|value| value.as_str())
        .filter(|key| !key.is_empty())
        .map(str::to_string)
        .or_else(|| key_from_object_path(path))
        .unwrap_or_else(new_object_key);
    if map.get("kind").and_then(|value| value.as_str()).is_none() {
        report.push(
            RecoveryIssue::new("field_repaired", "Repaired unusable field `kind`")
                .with_key(key.clone()),
        );
        map.insert("kind".into(), serde_json::Value::String("placeholder".into()));
    }
    if map.get("name").and_then(|value| value.as_str()).is_none() {
        report.push(
            RecoveryIssue::new("field_repaired", "Repaired unusable field `name`")
                .with_key(key.clone()),
        );
        map.insert("name".into(), serde_json::Value::String("Recovered object".into()));
    }
    map.insert("key".into(), serde_json::Value::String(key.clone()));
    if map.get("transform").and_then(|value| value.as_object()).is_none() {
        report.push(
            RecoveryIssue::new("field_repaired", "Repaired unusable field `transform`")
                .with_key(key.clone()),
        );
        map.insert(
            "transform".into(),
            serde_json::json!({"position":[0.0,0.0],"rotation":0.0,"scale":[1.0,1.0]}),
        );
    } else if let Some(transform) = map.get_mut("transform").and_then(|value| value.as_object_mut()) {
        if transform.get("position").and_then(|value| value.as_array()).is_none() {
            transform.insert("position".into(), serde_json::json!([0.0, 0.0]));
        }
        if transform.get("rotation").and_then(|value| value.as_f64()).is_none() {
            transform.insert("rotation".into(), serde_json::json!(0.0));
        }
        if transform.get("scale").and_then(|value| value.as_array()).is_none() {
            transform.insert("scale".into(), serde_json::json!([1.0, 1.0]));
        }
    }
    if !map.get("data").is_some_and(|value| value.is_object()) {
        report.push(
            RecoveryIssue::new("field_repaired", "Repaired unusable field `data`")
                .with_key(key.clone()),
        );
        map.insert("data".into(), serde_json::json!({}));
    }
    serde_json::from_value(serde_json::Value::Object(map)).unwrap_or(V3Object {
        kind: "placeholder".into(),
        name: "Damaged object".into(),
        key,
        original_name: String::new(),
        parent: None,
        z: Some(0),
        transform: crate::io_v2::V2Transform {
            position: [0.0, 0.0],
            rotation: 0.0,
            scale: [1.0, 1.0],
        },
        data: serde_json::json!({}),
        meta: BTreeMap::new(),
        children: Vec::new(),
    })
}

fn flatten_v3_object(
    object: V3Object,
    children: Vec<serde_json::Value>,
    path: &str,
    blobs_by_filename: &HashMap<String, AssetId>,
    blobs_by_id: &HashMap<AssetId, Vec<u8>>,
    records: &mut HashMap<String, Pending>,
    children_of: &mut HashMap<String, Vec<String>>,
    report: &mut RecoveryReport,
    recovery_raw: &mut BTreeMap<String, Vec<u8>>,
) -> String {
    let mut object = object;
    object.children.clear();
    let parent_key = unique_key(&object.key, records, report);
    let parent_stable = unique_stable_key(&parent_key, records, report);
    children_of.insert(
        parent_key.clone(),
        children
            .iter()
            .filter_map(|child| {
                child.get("key")
                    .and_then(|value| value.as_str())
                    .map(str::to_string)
            })
            .collect(),
    );
    ingest_object_record(
        parent_key.clone(),
        parent_stable,
        object.kind,
        object.name,
        object.original_name,
        object.parent,
        object.z.unwrap_or(0),
        object.transform.into(),
        object.data,
        object.meta,
        path,
        blobs_by_filename,
        blobs_by_id,
        records,
        report,
        recovery_raw,
    );
    for (index, child) in children.into_iter().enumerate() {
        let child_path = format!("{path}#child{index}");
        let original_child_key = child
            .get("key")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string();
        let child_key = flatten_v3_value(
            child,
            &child_path,
            blobs_by_filename,
            blobs_by_id,
            records,
            children_of,
            report,
            recovery_raw,
        );
        if let Some(keys) = children_of.get_mut(&parent_key)
            && !keys.iter().any(|key| key == &child_key)
        {
            keys.push(child_key.clone());
        }
        let _ = original_child_key;
        if let Some(rec) = records.get_mut(&child_key)
            && rec.parent.is_none()
        {
            rec.parent = Some(parent_key.clone());
            rec.place_beside = false;
        }
    }
    parent_key
}

fn ingest_v2_object(
    object: V2Object,
    blobs_by_filename: &HashMap<String, AssetId>,
    blobs_by_id: &HashMap<AssetId, Vec<u8>>,
    records: &mut HashMap<String, Pending>,
    report: &mut RecoveryReport,
    recovery_raw: &mut BTreeMap<String, Vec<u8>>,
) {
    // v2 canvas.order and wire endpoints address objects by file id.
    let key = if object.id.is_empty() {
        if object.key.is_empty() {
            new_object_key()
        } else {
            object.key.clone()
        }
    } else {
        object.id.clone()
    };
    let key = unique_key(&key, records, report);
    let stable = unique_stable_key(
        if object.key.is_empty() {
            &key
        } else {
            &object.key
        },
        records,
        report,
    );
    ingest_object_record(
        key,
        stable,
        object.kind,
        object.name,
        String::new(),
        object.parent,
        0,
        object.transform.into(),
        object.data,
        object.meta,
        OBJECTS_PATH,
        blobs_by_filename,
        blobs_by_id,
        records,
        report,
        recovery_raw,
    );
}

fn ingest_object_record(
    key: String,
    stable_key: String,
    kind: String,
    name: String,
    original_name: String,
    parent: Option<String>,
    z: i32,
    transform: Transform2D,
    data: serde_json::Value,
    meta: BTreeMap<String, serde_json::Value>,
    path: &str,
    blobs_by_filename: &HashMap<String, AssetId>,
    blobs_by_id: &HashMap<AssetId, Vec<u8>>,
    records: &mut HashMap<String, Pending>,
    report: &mut RecoveryReport,
    recovery_raw: &mut BTreeMap<String, Vec<u8>>,
) {
    let transform = sanitize_transform(transform, report, &key);
    let kind_name = if kind == "clip_group" {
        "group".to_string()
    } else {
        kind.clone()
    };
    if kind_name == "placeholder" {
        match payload_from_kind_data("placeholder", data.clone(), blobs_by_filename, blobs_by_id) {
            Ok((payload, missing)) => {
                records.insert(
                    key.clone(),
                    Pending {
                        key,
                    stable_key: stable_key.clone(),
                        name: if name.is_empty() {
                            "Damaged object".into()
                        } else {
                            name
                        },
                        original_name,
                        parent,
                        z,
                        transform,
                        payload,
                        preview_cache: None,
                        meta,
                        missing_asset: missing,
                        doc_asset: None,
                        asset_aliases: Vec::new(),
                        place_beside: false,
                        flow_ends: None,
                    },
                );
                return;
            }
            Err(_) => {}
        }
    }
    if kind_name == "flow" {
        if let Ok(flow_payload) = flow_placeholder_payload(&data) {
            records.insert(
                key.clone(),
                Pending {
                    key,
                    stable_key: stable_key.clone(),
                    name,
                    original_name,
                    parent,
                    z,
                    transform,
                    payload: flow_payload.0,
                    preview_cache: None,
                    meta,
                    missing_asset: None,
                    doc_asset: None,
                    asset_aliases: Vec::new(),
                    place_beside: false,
                    flow_ends: Some(flow_payload.1),
                },
            );
            return;
        }
    }
    match payload_from_kind_data(&kind_name, data.clone(), blobs_by_filename, blobs_by_id) {
        Ok((payload, missing)) => {
            if missing.is_some() {
                report.push(
                    RecoveryIssue::new(
                        "missing_asset",
                        format!(
                            "Object `{name}` references a missing asset `{}`",
                            missing.as_deref().unwrap_or("")
                        ),
                    )
                    .with_key(key.clone()),
                );
            }
            let asset_aliases = comic_missing_aliases(&data, &blobs_by_filename);
            records.insert(
                key.clone(),
                Pending {
                    key,
                    stable_key: stable_key.clone(),
                    name,
                    original_name,
                    parent,
                    z,
                    transform,
                    payload,
                    preview_cache: None,
                    meta,
                    missing_asset: missing,
                    doc_asset: doc_asset_id_for_data(&kind_name, &data, blobs_by_filename),
                    asset_aliases,
                    place_beside: false,
                    flow_ends: None,
                },
            );
        }
        Err(_) => {
            if let Ok((payload, missing)) =
                repair_payload(&kind_name, &data, blobs_by_filename, blobs_by_id, report, &key)
            {
                records.insert(
                    key.clone(),
                    Pending {
                        key,
                    stable_key: stable_key.clone(),
                        name,
                        original_name,
                        parent,
                        z,
                        transform,
                        payload,
                        preview_cache: None,
                        meta,
                        missing_asset: missing,
                        doc_asset: doc_asset_id_for_data(&kind_name, &data, blobs_by_filename),
                        asset_aliases: Vec::new(),
                        place_beside: false,
                        flow_ends: None,
                    },
                );
                return;
            }
            let raw = serde_json::to_vec(&data).unwrap_or_default();
            stash_recovery(recovery_raw, path, &raw);
            report.push(
                RecoveryIssue::new(
                    "unknown_or_damaged_object",
                    format!("Object `{name}` could not be recovered as `{kind}`"),
                )
                .with_key(key.clone())
                .with_path(path),
            );
            records.insert(
                key.clone(),
                Pending {
                    key,
                    stable_key: stable_key.clone(),
                    name: if name.is_empty() {
                        "Damaged object".into()
                    } else {
                        name
                    },
                    original_name,
                    parent,
                    z,
                    transform,
                    payload: Payload::Placeholder(Placeholder {
                        width: Placeholder::DEFAULT_WIDTH,
                        height: Placeholder::DEFAULT_HEIGHT,
                        reason: format!("Could not recover `{kind}`"),
                        original_kind: kind,
                        recovery_path: Some(crate::recovery::recovery_path_for(path)),
                    }),
                    preview_cache: None,
                    meta,
                    missing_asset: None,
                    doc_asset: None,
                    asset_aliases: Vec::new(),
                    place_beside: false,
                    flow_ends: None,
                },
            );
        }
    }
}

fn flow_placeholder_payload(
    data: &serde_json::Value,
) -> Result<(Payload, (crate::io_flow::FileFlowEnd, crate::io_flow::FileFlowEnd)), IoError> {
    let mut map = match data {
        serde_json::Value::Object(m) => m.clone(),
        _ => return Err(IoError::Invalid("object data must be an object")),
    };
    map.remove("type");
    map.insert(
        "type".to_string(),
        serde_json::Value::String("flow".to_string()),
    );
    let fp: FilePayload = serde_json::from_value(serde_json::Value::Object(map))?;
    let FilePayload::Flow {
        start,
        end,
        direction,
        label,
        style,
    } = fp
    else {
        return Err(IoError::Invalid("not a flow"));
    };
    let payload = Payload::Flow(crate::io_flow::flow_from_parts(
        crate::data::FlowEnd::Canvas(Vec2::ZERO),
        crate::data::FlowEnd::Canvas(Vec2::new(1.0, 0.0)),
        direction,
        label,
        style,
    ));
    Ok((payload, (start, end)))
}

fn payload_from_kind_data(
    kind: &str,
    data: serde_json::Value,
    blobs_by_filename: &HashMap<String, AssetId>,
    blobs_by_id: &HashMap<AssetId, Vec<u8>>,
) -> Result<(Payload, Option<String>), IoError> {
    let mut map = match data {
        serde_json::Value::Object(m) => m,
        _ => return Err(IoError::Invalid("object data must be an object")),
    };
    map.remove("type");
    map.insert("type".to_string(), serde_json::Value::String(kind.to_string()));
    let mut fp: FilePayload = serde_json::from_value(serde_json::Value::Object(map))?;
    let mut missing = None;
    match &mut fp {
        FilePayload::Image { asset, .. }
        | FilePayload::AnimatedImage { asset, .. }
        | FilePayload::Svg { asset, .. } => {
            missing = remap_asset_ref(asset, blobs_by_filename);
        }
        FilePayload::CodeBlock { code, asset, .. } => {
            if let Some(asset_name) = asset.as_deref() {
                if let Some(&id) = blobs_by_filename.get(asset_name) {
                    if let Some(bytes) = blobs_by_id.get(&id) {
                        *code = String::from_utf8_lossy(bytes).into_owned();
                    }
                } else {
                    missing = Some(asset_name.to_string());
                }
            }
        }
        FilePayload::Markdown {
            markdown, asset, ..
        } => {
            if let Some(asset_name) = asset.as_deref() {
                if let Some(&id) = blobs_by_filename.get(asset_name) {
                    if let Some(bytes) = blobs_by_id.get(&id) {
                        *markdown = String::from_utf8_lossy(bytes).into_owned();
                    }
                } else {
                    missing = Some(asset_name.to_string());
                }
            }
        }
        FilePayload::ComicGrid { root, .. } => {
            remap_comic_assets(root, blobs_by_filename, &mut missing);
        }
        FilePayload::Flow { .. } => {}
        _ => {}
    }
    let mut used = HashSet::new();
    let payload = file_payload_into_payload(fp, blobs_by_id, &mut used)?;
    Ok((payload, missing))
}

fn doc_asset_id_for_data(
    kind: &str,
    data: &serde_json::Value,
    blobs_by_filename: &HashMap<String, AssetId>,
) -> Option<AssetId> {
    if !matches!(kind, "code_block" | "markdown") {
        return None;
    }
    let asset_name = data.get("asset").and_then(|v| v.as_str())?;
    blobs_by_filename.get(asset_name).copied()
}

fn repair_payload(
    kind: &str,
    data: &serde_json::Value,
    blobs_by_filename: &HashMap<String, AssetId>,
    blobs_by_id: &HashMap<AssetId, Vec<u8>>,
    report: &mut RecoveryReport,
    key: &str,
) -> Result<(Payload, Option<String>), IoError> {
    let Some(map) = data.as_object() else {
        return Err(IoError::Invalid("object data must be an object"));
    };
    let mut repaired = serde_json::Map::new();
    if let Ok(default) = crate::schema::default_payload_for_kind(kind) {
        if let Some((_, json)) = crate::io::non_node_payload_to_parts(&default) {
            if let Some(obj) = json.as_object() {
                repaired = obj.clone();
            }
        }
    }
    for (field, value) in map {
        let mut trial = repaired.clone();
        trial.insert(field.clone(), value.clone());
        if payload_from_kind_data(
            kind,
            serde_json::Value::Object(trial.clone()),
            blobs_by_filename,
            blobs_by_id,
        )
        .is_ok()
        {
            repaired = trial;
        } else {
            report.push(
                RecoveryIssue::new(
                    "field_repaired",
                    format!("Repaired unusable field `{field}` on object `{key}`"),
                )
                .with_key(key),
            );
        }
    }
    payload_from_kind_data(
        kind,
        serde_json::Value::Object(repaired),
        blobs_by_filename,
        blobs_by_id,
    )
}

fn comic_missing_aliases(
    data: &serde_json::Value,
    blobs_by_filename: &HashMap<String, AssetId>,
) -> Vec<(AssetId, String)> {
    let mut aliases = Vec::new();
    collect_comic_missing_aliases(data.get("root").unwrap_or(data), blobs_by_filename, &mut aliases);
    aliases
}

fn collect_comic_missing_aliases(
    node: &serde_json::Value,
    blobs_by_filename: &HashMap<String, AssetId>,
    aliases: &mut Vec<(AssetId, String)>,
) {
    if let Some(name) = node.get("image_asset").and_then(|value| value.as_str())
        && !blobs_by_filename.contains_key(name)
        && parse_asset_name(name).is_err()
    {
        aliases.push((sentinel_asset_id(name), name.to_string()));
    }
    if let Some(left) = node.get("left") {
        collect_comic_missing_aliases(left, blobs_by_filename, aliases);
    }
    if let Some(right) = node.get("right") {
        collect_comic_missing_aliases(right, blobs_by_filename, aliases);
    }
}

fn remap_asset_ref(asset: &mut String, blobs_by_filename: &HashMap<String, AssetId>) -> Option<String> {
    if let Some(id) = blobs_by_filename.get(asset.as_str()).copied() {
        *asset = id.to_string();
        return None;
    }
    if parse_asset_name(asset).is_ok() {
        return Some(asset.clone());
    }
    let original = asset.clone();
    *asset = sentinel_asset_id(&original).to_string();
    Some(original)
}

fn remap_comic_assets(
    node: &mut crate::io::FileComicNode,
    blobs_by_filename: &HashMap<String, AssetId>,
    missing: &mut Option<String>,
) {
    remap_comic_assets_with_aliases(node, blobs_by_filename, missing, &mut Vec::new());
}

fn remap_comic_assets_with_aliases(
    node: &mut crate::io::FileComicNode,
    blobs_by_filename: &HashMap<String, AssetId>,
    missing: &mut Option<String>,
    aliases: &mut Vec<(AssetId, String)>,
) {
    match node {
        crate::io::FileComicNode::Leaf { image_asset, .. } => {
            if let Some(name) = image_asset.as_mut() {
                if let Some(found) = remap_asset_ref(name, blobs_by_filename) {
                    if let Ok(id) = parse_asset_name(name) {
                        aliases.push((id, found.clone()));
                    }
                    *missing = Some(found);
                }
            }
        }
        crate::io::FileComicNode::Cut { left, right, .. } => {
            remap_comic_assets_with_aliases(left, blobs_by_filename, missing, aliases);
            remap_comic_assets_with_aliases(right, blobs_by_filename, missing, aliases);
        }
    }
}

fn repair_node_params(
    kind: &str,
    params: &serde_json::Value,
    report: &mut RecoveryReport,
    key: &str,
    recovery_raw: &mut BTreeMap<String, Vec<u8>>,
) -> serde_json::Value {
    if kind == "node_group" || kind == "group" {
        return repair_node_group_params(params, report, key, recovery_raw);
    }
    if node_from_serde_parts(kind, false, params.clone(), None).is_ok() {
        return params.clone();
    }
    let Some(map) = params.as_object() else {
        report.push(
            RecoveryIssue::new("node_param_repaired", format!("Node `{key}` parameters were unusable"))
                .with_key(key),
        );
        return serde_json::json!({});
    };
    let mut repaired = NodeKind::parse(kind)
        .map(|parsed| {
            let payload = NodePayload::new(parsed);
            crate::io_v2::node_to_serde_parts(&payload).2
        })
        .unwrap_or_else(|| serde_json::json!({}));
    let mut repaired_map = repaired.as_object().cloned().unwrap_or_default();
    for (field, value) in map {
        let mut trial = repaired_map.clone();
        trial.insert(field.clone(), value.clone());
        if node_from_serde_parts(kind, false, serde_json::Value::Object(trial.clone()), None).is_ok() {
            repaired_map = trial;
        } else {
            report.push(
                RecoveryIssue::new(
                    "node_param_repaired",
                    format!("Repaired unusable node field `{field}` on `{key}`"),
                )
                .with_key(key),
            );
        }
    }
    repaired = serde_json::Value::Object(repaired_map);
    repaired
}

fn repair_node_group_params(
    params: &serde_json::Value,
    report: &mut RecoveryReport,
    key: &str,
    recovery_raw: &mut BTreeMap<String, Vec<u8>>,
) -> serde_json::Value {
    let Some(map) = params.as_object() else {
        stash_recovery(
            recovery_raw,
            &format!("node-group-{key}"),
            &serde_json::to_vec(params).unwrap_or_default(),
        );
        report.push(
            RecoveryIssue::new(
                "node_group_repaired",
                format!("Node Group `{key}` parameters were unusable"),
            )
            .with_key(key),
        );
        return serde_json::json!({"next_index": 0, "ports": []});
    };
    let mut ports = Vec::new();
    if let Some(items) = map.get("ports").and_then(|value| value.as_array()) {
        for (index, item) in items.iter().enumerate() {
            if serde_json::from_value::<crate::io_v2::V2GroupPort>(item.clone()).is_ok() {
                ports.push(item.clone());
            } else {
                stash_recovery(
                    recovery_raw,
                    &format!("node-group-{key}-port-{index}"),
                    &serde_json::to_vec(item).unwrap_or_default(),
                );
                report.push(
                    RecoveryIssue::new(
                        "node_group_repaired",
                        format!("Node Group `{key}` port {index} was damaged and skipped"),
                    )
                    .with_key(key),
                );
            }
        }
    } else if map.contains_key("ports") {
        stash_recovery(
            recovery_raw,
            &format!("node-group-{key}-ports"),
            &serde_json::to_vec(&map["ports"]).unwrap_or_default(),
        );
        report.push(
            RecoveryIssue::new(
                "node_group_repaired",
                format!("Node Group `{key}` ports were unusable"),
            )
            .with_key(key),
        );
    }
    let next_index = map
        .get("next_index")
        .and_then(|value| value.as_u64())
        .unwrap_or(0);
    serde_json::json!({ "next_index": next_index, "ports": ports })
}

fn parse_nodes_v3(
    scanned: &ScannedPackage,
    report: &mut RecoveryReport,
    recovery_raw: &mut BTreeMap<String, Vec<u8>>,
    records: &mut HashMap<String, Pending>,
) -> Vec<V3Node> {
    parse_node_array(scanned, report, recovery_raw, records)
}

fn parse_nodes_v2(
    scanned: &ScannedPackage,
    report: &mut RecoveryReport,
    recovery_raw: &mut BTreeMap<String, Vec<u8>>,
    records: &mut HashMap<String, Pending>,
) -> Vec<V2Node> {
    parse_node_array(scanned, report, recovery_raw, records)
}

fn parse_node_array<T: serde::de::DeserializeOwned>(
    scanned: &ScannedPackage,
    report: &mut RecoveryReport,
    recovery_raw: &mut BTreeMap<String, Vec<u8>>,
    records: &mut HashMap<String, Pending>,
) -> Vec<T> {
    let Some(bytes) = scanned.files.get(NODES_PATH) else {
        report.push(
            RecoveryIssue::new("nodes_missing", "graph/nodes.json is missing")
                .with_path(NODES_PATH),
        );
        return Vec::new();
    };
    match serde_json::from_slice::<Vec<serde_json::Value>>(bytes) {
        Ok(items) => {
            let mut nodes = Vec::new();
            for (index, item) in items.into_iter().enumerate() {
                match serde_json::from_value::<T>(item.clone()) {
                    Ok(node) => nodes.push(node),
                    Err(_) => {
                        let raw = serde_json::to_vec(&item).unwrap_or_default();
                        let path = format!("graph/nodes.json#{index}");
                        stash_recovery(recovery_raw, &path, &raw);
                        let key = item
                            .get("key")
                            .and_then(|value| value.as_str())
                            .filter(|key| !key.is_empty())
                            .or_else(|| item.get("id").and_then(|value| value.as_str()))
                            .filter(|key| !key.is_empty())
                            .map(str::to_string)
                            .unwrap_or_else(new_object_key);
                        report.push(
                            RecoveryIssue::new(
                                "node_unreadable",
                                format!("Node {index} cannot be read"),
                            )
                            .with_key(key.clone())
                            .with_path(path.clone()),
                        );
                        insert_placeholder(
                            records,
                            key,
                            "Damaged node",
                            "node",
                            Some(crate::recovery::recovery_path_for(&path)),
                            report,
                        );
                    }
                }
            }
            nodes
        }
        Err(_) => {
            stash_recovery(recovery_raw, NODES_PATH, bytes);
            report.push(
                RecoveryIssue::new("nodes_unreadable", "graph/nodes.json cannot be read")
                    .with_path(NODES_PATH),
            );
            Vec::new()
        }
    }
}

fn ingest_nodes<N>(
    nodes: Vec<N>,
    blobs_by_filename: &HashMap<String, AssetId>,
    records: &mut HashMap<String, Pending>,
    report: &mut RecoveryReport,
    recovery_raw: &mut BTreeMap<String, Vec<u8>>,
    v3: bool,
) where
    N: NodeParts,
{
    for node in nodes {
        let parts = node.into_parts();
        let mut key = parts.key;
        if key.is_empty() {
            key = new_object_key();
        }
        key = unique_key(&key, records, report);
        let stable_key = unique_stable_key(
            if parts.stable_key.is_empty() {
                &key
            } else {
                &parts.stable_key
            },
            records,
            report,
        );
        let repaired_params =
            repair_node_params(&parts.kind, &parts.params, report, &key, recovery_raw);
        let parsed = node_from_serde_parts(
            &parts.kind,
            parts.collapsed,
            repaired_params,
            parts.output.clone(),
        );
        let mut node_payload = match parsed {
            Ok(payload) => {
                // Plugin nodes are saved as `plugin:<type_id>` and always load as custom
                // nodes; that is normal, not damage.
                if NodeKind::parse(&parts.kind).is_none() && !parts.kind.starts_with("plugin:") {
                    report.push(
                        RecoveryIssue::new(
                            "unknown_node_kind",
                            format!("Unknown node kind `{}` was kept as a custom node", parts.kind),
                        )
                        .with_key(key.clone()),
                    );
                }
                payload
            }
            Err(_) => {
                if let Some(kind) = NodeKind::parse(&parts.kind) {
                    report.push(
                        RecoveryIssue::new(
                            "node_param_repaired",
                            format!("Node `{key}` had invalid parameters; defaults were used"),
                        )
                        .with_key(key.clone()),
                    );
                    NodePayload::new(kind)
                } else {
                    let raw = serde_json::to_vec(&parts.params).unwrap_or_default();
                    stash_recovery(recovery_raw, &format!("node-{key}"), &raw);
                    report.push(
                        RecoveryIssue::new("node_unreadable", "Damaged node became a placeholder")
                            .with_key(key.clone()),
                    );
                    records.insert(
                        key.clone(),
                        Pending {
                            key: key.clone(),
                            stable_key: stable_key.clone(),
                            name: if parts.name.is_empty() {
                                "Damaged node".into()
                            } else {
                                parts.name
                            },
                            original_name: parts.original_name,
                            parent: parts.parent,
                            z: parts.z,
                            transform: Transform2D {
                                translation: Vec2::new(
                                    finite_or(parts.position[0], 0.0),
                                    finite_or(parts.position[1], 0.0),
                                ),
                                rotation: 0.0,
                                scale: Vec2::new(1.0, 1.0),
                            },
                            payload: Payload::Placeholder(Placeholder {
                                width: Placeholder::DEFAULT_WIDTH,
                                height: Placeholder::DEFAULT_HEIGHT,
                                reason: "Damaged node".into(),
                                original_kind: parts.kind,
                                recovery_path: Some(crate::recovery::recovery_path_for(&format!(
                                    "node-{key}"
                                ))),
                            }),
                            preview_cache: None,
                            meta: parts.meta,
                            missing_asset: None,
                            doc_asset: None,
                            asset_aliases: Vec::new(),
                            place_beside: false,
                            flow_ends: None,
                        },
                    );
                    continue;
                }
            }
        };
        apply_saved_node_frame(
            &mut node_payload,
            parts.width_locked,
            parts.height_locked,
            parts.frame_locked,
            parts.width,
            parts.height,
            parts.content_scale,
        );
        let preview_name = parts.preview_cache.clone();
        let preview_cache = if let Some(asset_name) = preview_name.as_ref() {
            if node_payload.kind() != NodeKind::ImageOutput {
                report.push(
                    RecoveryIssue::new(
                        "preview_cache_skipped",
                        "preview_cache on a node that is not Output Image was skipped",
                    )
                    .with_key(key.clone()),
                );
                None
            } else {
                blobs_by_filename.get(asset_name.as_str()).copied()
            }
        } else {
            None
        };
        if preview_name.is_some() && preview_cache.is_none() && node_payload.kind() == NodeKind::ImageOutput
        {
            report.push(
                RecoveryIssue::new(
                    "cache_missing",
                    "Missing preview cache will be recomputed",
                )
                .with_key(key.clone()),
            );
        }
        let name = if parts.name.trim().is_empty() {
            NodeKind::parse(&parts.kind)
                .map(|k| k.default_title().to_string())
                .unwrap_or_else(|| parts.kind.clone())
        } else {
            parts.name
        };
        let _ = v3;
        records.insert(
            key.clone(),
            Pending {
                key: key.clone(),
                stable_key: stable_key.clone(),
                name,
                original_name: parts.original_name,
                parent: parts.parent,
                z: parts.z,
                transform: Transform2D {
                    translation: Vec2::new(
                        finite_or(parts.position[0], 0.0),
                        finite_or(parts.position[1], 0.0),
                    ),
                    rotation: 0.0,
                    scale: Vec2::new(1.0, 1.0),
                },
                payload: Payload::Node(node_payload),
                preview_cache,
                meta: parts.meta,
                missing_asset: None,
                doc_asset: None,
                asset_aliases: Vec::new(),
                place_beside: false,
                flow_ends: None,
            },
        );
    }
}

struct NodeOwned {
    kind: String,
    name: String,
    key: String,
    stable_key: String,
    original_name: String,
    parent: Option<String>,
    z: i32,
    position: [f32; 2],
    collapsed: bool,
    width: Option<f32>,
    height: Option<f32>,
    content_scale: f32,
    width_locked: bool,
    height_locked: bool,
    frame_locked: bool,
    params: serde_json::Value,
    output: Option<crate::io_v2::V2OutputSettings>,
    preview_cache: Option<String>,
    meta: BTreeMap<String, serde_json::Value>,
}

trait NodeParts {
    fn into_parts(self) -> NodeOwned;
}

impl NodeParts for V3Node {
    fn into_parts(self) -> NodeOwned {
        NodeOwned {
            kind: self.kind,
            name: self.name,
            key: self.key.clone(),
            stable_key: self.key,
            original_name: self.original_name,
            parent: self.parent,
            z: self.z.unwrap_or(0),
            position: self.position,
            collapsed: self.collapsed,
            width: self.width,
            height: self.height,
            content_scale: self.content_scale,
            width_locked: self.width_locked,
            height_locked: self.height_locked,
            frame_locked: self.frame_locked,
            params: self.params,
            output: self.output,
            preview_cache: self.preview_cache,
            meta: self.meta,
        }
    }
}

impl NodeParts for V2Node {
    fn into_parts(self) -> NodeOwned {
        NodeOwned {
            kind: self.kind,
            name: self.name,
            key: if self.id.is_empty() {
                self.key.clone()
            } else {
                self.id.clone()
            },
            stable_key: if self.key.is_empty() {
                self.id
            } else {
                self.key
            },
            original_name: String::new(),
            parent: self.parent,
            z: 0,
            position: self.position,
            collapsed: self.collapsed,
            width: self.width,
            height: self.height,
            content_scale: self.content_scale,
            width_locked: self.width_locked,
            height_locked: self.height_locked,
            frame_locked: self.frame_locked,
            params: self.params,
            output: self.output,
            preview_cache: self.preview_cache,
            meta: self.meta,
        }
    }
}

fn parse_wires(
    scanned: &ScannedPackage,
    report: &mut RecoveryReport,
    recovery_raw: &mut BTreeMap<String, Vec<u8>>,
) -> Vec<V2Wire> {
    let Some(bytes) = scanned.files.get(WIRES_PATH) else {
        report.push(
            RecoveryIssue::new("wires_missing", "graph/wires.json is missing")
                .with_path(WIRES_PATH),
        );
        return Vec::new();
    };
    match serde_json::from_slice::<Vec<serde_json::Value>>(bytes) {
        Ok(items) => {
            let mut wires = Vec::new();
            for (index, item) in items.into_iter().enumerate() {
                match serde_json::from_value::<V2Wire>(item.clone()) {
                    Ok(wire) => wires.push(wire),
                    Err(_) => {
                        let raw = serde_json::to_vec(&item).unwrap_or_default();
                        let path = format!("graph/wires.json#{index}");
                        stash_recovery(recovery_raw, &path, &raw);
                        report.push(
                            RecoveryIssue::new("wire_unreadable", format!("Wire {index} cannot be read"))
                                .with_path(path),
                        );
                    }
                }
            }
            wires
        }
        Err(_) => {
            stash_recovery(recovery_raw, WIRES_PATH, bytes);
            report.push(
                RecoveryIssue::new("wires_unreadable", "graph/wires.json cannot be read")
                    .with_path(WIRES_PATH),
            );
            Vec::new()
        }
    }
}

fn place_missing_wire_placeholders(
    wires: &[V2Wire],
    records: &mut HashMap<String, Pending>,
    report: &mut RecoveryReport,
) {
    for wire in wires {
        for endpoint in [&wire.from, &wire.to] {
            let Some((key, _)) = endpoint.rsplit_once('.') else {
                continue;
            };
            if key.is_empty() || records.contains_key(key) {
                continue;
            }
            if records.values().any(|rec| rec.stable_key == key) {
                continue;
            }
            report.push(
                RecoveryIssue::new(
                    "missing_object",
                    format!("Wire `{}` points at missing object `{key}`", wire.id),
                )
                .with_key(key),
            );
            insert_placeholder(records, key.to_string(), "Missing object", "unknown", None, report);
        }
    }
}

fn place_loose_placeholders(records: &mut HashMap<String, Pending>) {
    let mut max_x = 0.0f32;
    let mut any = false;
    for rec in records.values() {
        if rec.place_beside {
            continue;
        }
        any = true;
        let size = rec.payload.size();
        max_x = max_x.max(rec.transform.translation.x + size.x.abs());
    }
    let mut index = 0.0f32;
    for rec in records.values_mut() {
        if !rec.place_beside || rec.parent.is_some() {
            continue;
        }
        rec.transform.translation.x = if any { max_x + 40.0 } else { 40.0 };
        rec.transform.translation.y = 40.0 + index * 120.0;
        index += 1.0;
    }
}

fn place_missing_order_placeholders(
    order: &[String],
    records: &mut HashMap<String, Pending>,
    report: &mut RecoveryReport,
) {
    for key in order {
        if key.is_empty() || records.contains_key(key) {
            continue;
        }
        report.push(
            RecoveryIssue::new(
                "missing_object",
                format!("Object `{key}` is listed in canvas.order but its data is missing"),
            )
            .with_key(key.clone()),
        );
        insert_placeholder(
            records,
            key.clone(),
            "Missing object",
            "unknown",
            None,
            report,
        );
    }
}

fn insert_placeholder(
    records: &mut HashMap<String, Pending>,
    key: String,
    name: &str,
    kind: &str,
    recovery_path: Option<String>,
    _report: &mut RecoveryReport,
) {
    records.entry(key.clone()).or_insert(Pending {
        key: key.clone(),
        stable_key: key,
        name: name.to_string(),
        original_name: String::new(),
        parent: None,
        z: 0,
        transform: Transform2D::IDENTITY,
        payload: Payload::Placeholder(Placeholder {
            width: Placeholder::DEFAULT_WIDTH,
            height: Placeholder::DEFAULT_HEIGHT,
            reason: name.to_string(),
            original_kind: kind.to_string(),
            recovery_path,
        }),
        preview_cache: None,
        meta: BTreeMap::new(),
        missing_asset: None,
        doc_asset: None,
        asset_aliases: Vec::new(),
        flow_ends: None,
        place_beside: true,
    });
}

fn unique_stable_key(
    key: &str,
    records: &HashMap<String, Pending>,
    report: &mut RecoveryReport,
) -> String {
    let candidate = if key.is_empty() {
        new_object_key()
    } else {
        key.to_string()
    };
    let taken = records.contains_key(&candidate)
        || records.values().any(|rec| rec.stable_key == candidate);
    if !taken {
        return candidate;
    }
    let fresh = new_object_key();
    report.push(
        RecoveryIssue::new(
            "duplicate_object_key",
            format!("Duplicate stable key `{candidate}` was replaced with `{fresh}`"),
        )
        .with_key(fresh.clone()),
    );
    fresh
}

fn unique_key(
    key: &str,
    records: &HashMap<String, Pending>,
    report: &mut RecoveryReport,
) -> String {
    if key.is_empty() {
        let fresh = new_object_key();
        report.push(
            RecoveryIssue::new("empty_object_key", "An object had an empty key; a new key was assigned")
                .with_key(fresh.clone()),
        );
        return fresh;
    }
    if !records.contains_key(key) {
        return key.to_string();
    }
    let fresh = new_object_key();
    report.push(
        RecoveryIssue::new(
            "duplicate_object_key",
            format!("Duplicate object key `{key}` was replaced with `{fresh}`"),
        )
        .with_key(fresh.clone()),
    );
    fresh
}

fn sanitize_transform(transform: Transform2D, report: &mut RecoveryReport, key: &str) -> Transform2D {
    let mut next = transform;
    let mut repaired = false;
    if !next.translation.x.is_finite() {
        next.translation.x = 0.0;
        repaired = true;
    }
    if !next.translation.y.is_finite() {
        next.translation.y = 0.0;
        repaired = true;
    }
    if !next.rotation.is_finite() {
        next.rotation = 0.0;
        repaired = true;
    }
    if !next.scale.x.is_finite() || next.scale.x == 0.0 {
        next.scale.x = 1.0;
        repaired = true;
    }
    if !next.scale.y.is_finite() || next.scale.y == 0.0 {
        next.scale.y = 1.0;
        repaired = true;
    }
    if repaired {
        report.push(
            RecoveryIssue::new(
                "transform_repaired",
                "Object position or size was unusable and was reset",
            )
            .with_key(key),
        );
    }
    next
}

fn repair_parents(records: &mut HashMap<String, Pending>, report: &mut RecoveryReport) {
    let keys: Vec<String> = records.keys().cloned().collect();
    for key in keys {
        let Some(parent) = records.get(&key).and_then(|rec| rec.parent.clone()) else {
            continue;
        };
        if parent == key || !records.contains_key(&parent) {
            if let Some(rec) = records.get_mut(&key) {
                rec.parent = None;
            }
            report.push(
                RecoveryIssue::new(
                    "parent_missing",
                    format!("Parent of `{key}` is missing; the object was moved to the top level"),
                )
                .with_key(key),
            );
            continue;
        }
        if !parent_accepts(records.get(&parent).map(|rec| &rec.payload), records.get(&key).map(|rec| &rec.payload))
        {
            if let Some(rec) = records.get_mut(&key) {
                rec.parent = None;
            }
            report.push(
                RecoveryIssue::new(
                    "parent_rejected",
                    format!("Parent of `{key}` cannot accept that child; the object was moved to the top level"),
                )
                .with_key(key),
            );
        }
    }
    // Break cycles.
    let keys: Vec<String> = records.keys().cloned().collect();
    for key in keys {
        let mut seen = HashSet::new();
        let mut current = records.get(&key).and_then(|rec| rec.parent.clone());
        let mut cycle = false;
        while let Some(parent) = current {
            if parent == key || !seen.insert(parent.clone()) {
                cycle = true;
                break;
            }
            current = records.get(&parent).and_then(|rec| rec.parent.clone());
        }
        if cycle {
            if let Some(rec) = records.get_mut(&key) {
                rec.parent = None;
            }
            report.push(
                RecoveryIssue::new(
                    "parent_cycle",
                    format!("Parent cycle involving `{key}` was cut"),
                )
                .with_key(key),
            );
        }
    }
}

fn parent_accepts(parent: Option<&Payload>, child: Option<&Payload>) -> bool {
    match (parent, child) {
        (Some(Payload::Flow(_)), _) => false,
        (Some(Payload::Frame(_)), Some(Payload::Flow(_))) => true,
        (_, Some(Payload::Flow(_))) => false,
        (Some(_), Some(_)) => true,
        _ => false,
    }
}

fn finish_load(
    scanned: &ScannedPackage,
    report: &mut RecoveryReport,
    meta_map: BTreeMap<String, serde_json::Value>,
    meta: Option<DocumentMeta>,
    canvas: V2Canvas,
    mut records: HashMap<String, Pending>,
    children_of: &HashMap<String, Vec<String>>,
    wires: Vec<V2Wire>,
    assets: Vec<LoadedAsset>,
    cache: Vec<LoadedAsset>,
    blobs_by_id: HashMap<AssetId, Vec<u8>>,
    recovery_raw: BTreeMap<String, Vec<u8>>,
    v3: bool,
) -> Result<(Document, Option<SavedView>, Vec<ObjectId>, Option<DocumentMeta>), IoError> {
    let mut document = Document::new();
    for (k, v) in meta_map {
        document.set_meta(k, Some(v));
    }
    for (path, bytes) in scanned
        .files
        .iter()
        .map(|(path, bytes)| (path, bytes))
        .chain(scanned.duplicate_files.iter().map(|(path, bytes)| (path, bytes)))
    {
        if is_safe_extension_entry(path) || (!is_core_path(path) && crate::recovery::is_safe_zip_path(path))
        {
            if !is_core_path(path) {
                document.set_extra_archive_entry(path.clone(), Some(Arc::from(bytes.clone())));
            }
        }
    }
    for (path, bytes) in recovery_raw {
        document.set_recovery_entry(path, Some(Arc::from(bytes)));
    }
    for bytes in blobs_by_id.values() {
        document.stage_asset(bytes);
    }

    let order = salvage_order(&canvas.order, &records, children_of, report, v3);
    let mut key_to_obj: HashMap<String, ObjectId> = HashMap::new();
    let mut pending_parents = Vec::new();
    let mut pending_flows: Vec<(
        String,
        (
            crate::io_flow::FileFlowEnd,
            crate::io_flow::FileFlowEnd,
        ),
    )> = Vec::new();
    let mut used_doc_assets: HashSet<AssetId> = HashSet::new();
    for (z, key) in order.into_iter().enumerate() {
        let Some(rec) = records.remove(&key) else {
            continue;
        };
        if !document.retain_payload_checked(&rec.payload) {
            continue;
        }
        if let Some(doc_asset) = rec.doc_asset {
            used_doc_assets.insert(doc_asset);
        }
        let payload_id = document.insert_loaded_payload_record(rec.payload);
        let obj_id = document.insert_loaded_object_record(
            rec.name,
            None,
            rec.transform,
            z as i32,
            payload_id,
            rec.stable_key.clone(),
        );
        if !rec.original_name.is_empty() {
            document.set_original_name(obj_id, rec.original_name);
        }
        if let Some(preview) = rec.preview_cache {
            let _ = document.set_output_preview_staged(obj_id, preview);
        }
        for (mk, mv) in rec.meta {
            document.set_object_meta(obj_id, mk, Some(mv));
        }
        if let Some(missing) = rec.missing_asset {
            document.set_missing_asset_name(obj_id, Some(missing));
        }
        for (asset, name) in rec.asset_aliases {
            document.set_missing_asset_alias(asset, name);
        }
        if let Some(ends) = rec.flow_ends {
            pending_flows.push((rec.key.clone(), ends));
        }
        key_to_obj.insert(rec.key.clone(), obj_id);
        key_to_obj.insert(rec.stable_key, obj_id);
        if let Some(parent) = rec.parent {
            pending_parents.push((obj_id, parent));
        }
    }
    for (child, parent_key) in pending_parents {
        if let Some(&parent_id) = key_to_obj.get(&parent_key) {
            let _ = document.set_parent(child, Some(parent_id));
        }
    }

    resolve_pending_flows(&mut document, pending_flows, &key_to_obj, report);
    resolve_flows(&mut document, report);
    // Validate that any Flow parented to a Container keeps all attached targets inside it.
    let invalid_flow_parents: Vec<(ObjectId, String)> = document
        .iter_objects()
        .filter_map(|(id, obj)| {
            let parent = obj.parent()?;
            if !matches!(document.object_payload(id), Some(Payload::Flow(_))) {
                return None;
            }
            (!crate::data::flow_can_belong_to_container(&document, id, parent))
                .then(|| (id, obj.key().to_string()))
        })
        .collect();
    for (flow_id, key) in invalid_flow_parents {
        let _ = document.set_parent(flow_id, None);
        report.push(
            RecoveryIssue::new(
                "parent_rejected",
                format!("Flow `{key}` has targets outside its Container; it was moved to the top level"),
            )
            .with_key(key),
        );
    }
    connect_wires(&mut document, wires, &key_to_obj, report);
    report_persisted_placeholders(&document, report);

    let mut used: HashSet<AssetId> = used_doc_assets;
    for (_, object) in document.iter_objects() {
        if let Some(payload) = document.payload(object.payload()) {
            payload.for_each_asset(&mut |id| {
                used.insert(id);
            });
        }
        if let Some(id) = document.object_by_key(object.key())
            && let Some(preview) = document.output_preview(id)
        {
            used.insert(preview);
        }
    }
    for asset in assets {
        if !used.contains(&asset.id) {
            document.pin_asset(asset.id, original_asset_stem(&asset.filename));
            report.unreferenced_assets.push(UnreferencedAsset {
                filename: asset.filename.clone(),
                asset_id: asset.id.to_string(),
                original_name: original_asset_stem(&asset.filename),
            });
            report.push(
                RecoveryIssue::new(
                    "unreferenced_asset",
                    format!("Asset `{}` is not referenced by any object", asset.filename),
                )
                .with_path(format!("assets/{}", asset.filename)),
            );
        }
    }
    let _ = cache;

    let saved_view = canvas.view.filter(|v| {
        v.pan[0].is_finite() && v.pan[1].is_finite() && v.zoom.is_finite() && v.zoom > 0.0
    });
    if canvas.view.is_some() && saved_view.is_none() {
        report.push(RecoveryIssue::new(
            "view_unusable",
            "Saved view was unusable; the default view was used",
        ));
    }
    let mut seen_sel = HashSet::new();
    let mut selection = Vec::new();
    for key in canvas.selection {
        if let Some(&id) = key_to_obj.get(&key) {
            if seen_sel.insert(id) {
                selection.push(id);
            }
        } else {
            report.push(
                RecoveryIssue::new(
                    "selection_dropped",
                    format!("Saved selection key `{key}` was dropped"),
                )
                .with_key(key),
            );
        }
    }
    Ok((document, saved_view, selection, meta))
}

fn salvage_order(
    canvas_order: &[String],
    records: &HashMap<String, Pending>,
    children_of: &HashMap<String, Vec<String>>,
    report: &mut RecoveryReport,
    v3: bool,
) -> Vec<String> {
    let mut roots = Vec::new();
    let mut in_canvas_order = HashSet::new();
    for key in canvas_order {
        if records.contains_key(key) && in_canvas_order.insert(key.clone()) {
            roots.push(key.clone());
        } else if !key.is_empty() {
            report.push(
                RecoveryIssue::new(
                    "order_skipped",
                    format!("canvas.order key `{key}` does not match an object"),
                )
                .with_key(key.clone()),
            );
        }
    }
    let mut missing_top: Vec<_> = records
        .iter()
        .filter(|(key, rec)| !in_canvas_order.contains(*key) && rec.parent.is_none())
        .map(|(key, rec)| (rec.z, key.clone()))
        .collect();
    if v3 {
        missing_top.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    } else {
        missing_top.sort_by(|a, b| a.1.cmp(&b.1));
    }
    if !missing_top.is_empty() && !canvas_order.is_empty() {
        report.push(RecoveryIssue::new(
            "order_appended",
            format!(
                "{} objects missing from canvas.order were appended",
                missing_top.len()
            ),
        ));
    }
    roots.extend(missing_top.into_iter().map(|(_, key)| key));

    let mut kids_by_parent: HashMap<String, Vec<(i32, usize, String)>> = HashMap::new();
    let mut listed_children: HashMap<String, HashSet<String>> = HashMap::new();
    for (parent, kids) in children_of {
        let entry = kids_by_parent.entry(parent.clone()).or_default();
        let seen_kids = listed_children.entry(parent.clone()).or_default();
        for (index, child) in kids.iter().enumerate() {
            if let Some(rec) = records.get(child)
                && seen_kids.insert(child.clone())
            {
                entry.push((rec.z, index, child.clone()));
            }
        }
    }
    for (key, rec) in records {
        if let Some(parent) = &rec.parent {
            let seen_kids = listed_children.entry(parent.clone()).or_default();
            if seen_kids.insert(key.clone()) {
                kids_by_parent
                    .entry(parent.clone())
                    .or_default()
                    .push((rec.z, usize::MAX, key.clone()));
            }
        }
    }
    for kids in kids_by_parent.values_mut() {
        kids.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        });
    }

    fn emit(
        key: &str,
        in_canvas_order: &HashSet<String>,
        kids_by_parent: &HashMap<String, Vec<(i32, usize, String)>>,
        order: &mut Vec<String>,
        placed: &mut HashSet<String>,
    ) {
        if !placed.insert(key.to_string()) {
            return;
        }
        order.push(key.to_string());
        if let Some(kids) = kids_by_parent.get(key) {
            for (_, _, child) in kids {
                // Leave children that are explicitly listed in canvas.order in their
                // canvas.order slot (e.g. v2 archives).
                if !in_canvas_order.contains(child) {
                    emit(child, in_canvas_order, kids_by_parent, order, placed);
                }
            }
        }
    }

    let mut order = Vec::with_capacity(records.len());
    let mut placed = HashSet::new();
    for key in &roots {
        emit(key, &in_canvas_order, &kids_by_parent, &mut order, &mut placed);
    }

    let mut remaining: Vec<_> = records
        .iter()
        .filter(|(key, _)| !placed.contains(*key))
        .map(|(key, rec)| (rec.z, key.clone()))
        .collect();
    if v3 {
        remaining.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    } else {
        remaining.sort_by(|a, b| a.1.cmp(&b.1));
    }
    for (_, key) in remaining {
        emit(&key, &in_canvas_order, &kids_by_parent, &mut order, &mut placed);
    }

    if order.is_empty() {
        let mut keys: Vec<_> = records.keys().cloned().collect();
        keys.sort();
        return keys;
    }
    order
}

fn resolve_pending_flows(
    document: &mut Document,
    pending: Vec<(
        String,
        (
            crate::io_flow::FileFlowEnd,
            crate::io_flow::FileFlowEnd,
        ),
    )>,
    key_to_obj: &HashMap<String, ObjectId>,
    report: &mut RecoveryReport,
) {
    for (key, (start, end)) in pending {
        let Some(&id) = key_to_obj.get(&key) else {
            continue;
        };
        let Some(Payload::Flow(mut flow)) = document.object_payload(id) else {
            continue;
        };
        let fallback = document
            .object(id)
            .map(|object| object.transform().translation)
            .unwrap_or(Vec2::ZERO);
        let mut resolve = |name: &str| {
            document
                .object_by_key(name)
                .or_else(|| key_to_obj.get(name).copied())
                .filter(|&target| document.is_flow_target(target))
        };
        flow.start = match crate::io_flow::end_from_file(start, &mut resolve) {
            Ok(end) => end,
            Err(_) => {
                report.push(
                    RecoveryIssue::new(
                        "flow_target_missing",
                        "A Flow end pointed at a missing object and became a free point",
                    )
                    .with_key(key.clone()),
                );
                crate::data::FlowEnd::Canvas(fallback)
            }
        };
        flow.end = match crate::io_flow::end_from_file(end, &mut resolve) {
            Ok(end) => end,
            Err(_) => {
                report.push(
                    RecoveryIssue::new(
                        "flow_target_missing",
                        "A Flow end pointed at a missing object and became a free point",
                    )
                    .with_key(key.clone()),
                );
                crate::data::FlowEnd::Canvas(fallback)
            }
        };
        document.replace_payload(id, Payload::Flow(flow));
    }
}

fn resolve_flows(document: &mut Document, report: &mut RecoveryReport) {
    let ids: Vec<ObjectId> = document.iter_objects().map(|(id, _)| id).collect();
    for id in ids {
        let Some(Payload::Flow(mut flow)) = document.object_payload(id) else {
            continue;
        };
        let start_fallback = document
            .object(id)
            .map(|o| o.transform().translation)
            .unwrap_or(Vec2::ZERO);
        flow.start = recover_flow_end(document, flow.start, start_fallback, report, id);
        flow.end = recover_flow_end(document, flow.end, start_fallback, report, id);
        document.replace_payload(id, Payload::Flow(flow));
    }
}

fn recover_flow_end(
    document: &Document,
    end: crate::data::FlowEnd,
    fallback: Vec2,
    report: &mut RecoveryReport,
    flow_id: ObjectId,
) -> crate::data::FlowEnd {
    match end {
        crate::data::FlowEnd::Canvas(_) => end,
        crate::data::FlowEnd::Object { target, anchor, pointer } => {
            if document.object(target).is_some() && document.is_flow_target(target) {
                crate::data::FlowEnd::Object {
                    target,
                    anchor,
                    pointer,
                }
            } else {
                let key = document
                    .object(flow_id)
                    .map(|o| o.key().to_string())
                    .unwrap_or_default();
                report.push(
                    RecoveryIssue::new(
                        "flow_target_missing",
                        "A Flow end pointed at a missing object and became a free point",
                    )
                    .with_key(key),
                );
                crate::data::FlowEnd::Canvas(fallback)
            }
        }
    }
}

fn report_persisted_placeholders(document: &Document, report: &mut RecoveryReport) {
    for (_, object) in document.iter_objects() {
        if matches!(
            document.payload(object.payload()),
            Some(Payload::Placeholder(_))
        ) {
            let key = object.key().to_string();
            if report
                .issues
                .iter()
                .any(|issue| issue.object_key.as_deref() == Some(key.as_str()))
            {
                continue;
            }
            report.push(
                RecoveryIssue::new(
                    "placeholder_persisted",
                    format!("Object `{key}` is still a recovered placeholder"),
                )
                .with_key(key),
            );
        }
    }
}

fn connect_wires(
    document: &mut Document,
    wires: Vec<V2Wire>,
    key_to_obj: &HashMap<String, ObjectId>,
    report: &mut RecoveryReport,
) {
    let mut wire_ids = HashSet::new();
    for mut wire in wires {
        if wire.id.is_empty() || !wire_ids.insert(wire.id.clone()) {
            let fresh = format!("w{}", new_object_key());
            report.push(RecoveryIssue::new(
                "duplicate_wire_id",
                format!("Duplicate wire id `{}` was replaced", wire.id),
            ));
            wire.id = fresh;
            wire_ids.insert(wire.id.clone());
        }
        let parsed = wire
            .from
            .rsplit_once('.')
            .zip(wire.to.rsplit_once('.'));
        let Some(((from_key, from_sock), (to_key, to_sock))) = parsed else {
            report.push(RecoveryIssue::new(
                "wire_malformed",
                format!("Wire `{}` has a malformed endpoint", wire.id),
            ));
            stash_wire(document, &wire);
            continue;
        };
        let Some(from_object) = key_to_obj
            .get(from_key)
            .copied()
            .or_else(|| document.object_by_key(from_key))
        else {
            report.push(
                RecoveryIssue::new(
                    "wire_missing_object",
                    format!("Wire `{}` points at missing object `{from_key}`", wire.id),
                )
                .with_key(from_key),
            );
            stash_wire(document, &wire);
            continue;
        };
        let Some(to_object) = key_to_obj
            .get(to_key)
            .copied()
            .or_else(|| document.object_by_key(to_key))
        else {
            report.push(
                RecoveryIssue::new(
                    "wire_missing_object",
                    format!("Wire `{}` points at missing object `{to_key}`", wire.id),
                )
                .with_key(to_key),
            );
            stash_wire(document, &wire);
            continue;
        };
        let Some(from_socket) = SocketKey::intern(from_sock) else {
            report.push(RecoveryIssue::new(
                "wire_bad_socket",
                format!("Wire `{}` has an unknown socket", wire.id),
            ));
            stash_wire(document, &wire);
            continue;
        };
        let Some(to_socket) = SocketKey::intern(to_sock) else {
            report.push(RecoveryIssue::new(
                "wire_bad_socket",
                format!("Wire `{}` has an unknown socket", wire.id),
            ));
            stash_wire(document, &wire);
            continue;
        };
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
        if document
            .connect(from_object, from_socket, to_object, to_socket)
            .is_err()
        {
            report.push(RecoveryIssue::new(
                "wire_unconnectable",
                format!("Wire `{}` could not be connected and was kept in recovery/", wire.id),
            ));
            stash_wire(document, &wire);
        }
    }
}

fn stash_wire(document: &mut Document, wire: &V2Wire) {
    let raw = serde_json::to_vec(wire).unwrap_or_default();
    let path = format!("recovery/wire-{}.json", wire.id);
    document.set_recovery_entry(path, Some(Arc::from(raw)));
}

fn is_core_path(path: &str) -> bool {
    matches!(
        path,
        MANIFEST_PATH | CANVAS_PATH | OBJECTS_PATH | NODES_PATH | WIRES_PATH
    ) || path.starts_with("objects/")
        || path.starts_with("containers/")
        || path.starts_with("assets/")
        || path.starts_with("cache/")
        || path.starts_with("graph/")
        || path.starts_with("recovery/")
}

fn key_from_container_dir(dir: &str) -> Option<String> {
    let name = dir.rsplit('/').next()?;
    let key = name.rsplit('_').next()?;
    if key.starts_with('k') {
        Some(key.to_string())
    } else {
        None
    }
}

fn shift_v3_json_value(value: &mut serde_json::Value, dx: f32, dy: f32) {
    let Some(map) = value.as_object_mut() else {
        return;
    };
    if let Some(pos) = map
        .get_mut("transform")
        .and_then(|t| t.as_object_mut())
        .and_then(|t| t.get_mut("position"))
        .and_then(|p| p.as_array_mut())
        && pos.len() == 2
        && let (Some(x), Some(y)) = (pos[0].as_f64(), pos[1].as_f64())
    {
        pos[0] = serde_json::json!(x + dx as f64);
        pos[1] = serde_json::json!(y + dy as f64);
    }
    if map.get("kind").and_then(|v| v.as_str()) == Some("flow")
        && let Some(data) = map.get_mut("data").and_then(|d| d.as_object_mut())
    {
        for end_key in ["start", "end"] {
            if let Some(pt) = data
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
    if let Some(children) = map.get_mut("children").and_then(|c| c.as_array_mut()) {
        for child in children {
            shift_v3_json_value(child, dx, dy);
        }
    }
}

fn key_from_object_path(path: &str) -> Option<String> {
    let name = path.rsplit('/').next()?;
    let stem = name.strip_suffix(".json")?;
    let key = stem.rsplit('_').next()?;
    if key.starts_with('k') {
        Some(key.to_string())
    } else {
        None
    }
}

fn v3_meta(manifest: &V3Manifest) -> Option<DocumentMeta> {
    let saved_at_unix = DateTime::parse_from_rfc3339(&manifest.saved_at)
        .map(|dt| dt.timestamp().max(0) as u64)
        .unwrap_or(0);
    if !manifest.app_name.is_empty() || !manifest.app_version.is_empty() || saved_at_unix > 0 {
        Some(DocumentMeta {
            saved_at_unix,
            app_name: manifest.app_name.clone(),
            app_version: manifest.app_version.clone(),
        })
    } else {
        None
    }
}

fn v2_meta(manifest: &V2Manifest) -> Option<DocumentMeta> {
    let saved_at_unix = DateTime::parse_from_rfc3339(&manifest.saved_at)
        .map(|dt| dt.timestamp().max(0) as u64)
        .unwrap_or(0);
    if !manifest.app_name.is_empty() || !manifest.app_version.is_empty() || saved_at_unix > 0 {
        Some(DocumentMeta {
            saved_at_unix,
            app_name: manifest.app_name.clone(),
            app_version: manifest.app_version.clone(),
        })
    } else {
        None
    }
}

// Silence unused helper warnings until size repair is wired through payload recovery.
#[allow(dead_code)]
fn _keep_size_helpers(value: f32) -> f32 {
    usable_size(value, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::Group;

    fn pending(key: &str, parent: Option<&str>, z: i32) -> Pending {
        Pending {
            key: key.to_string(),
            stable_key: key.to_string(),
            name: key.to_string(),
            original_name: String::new(),
            parent: parent.map(str::to_string),
            z,
            transform: Transform2D::IDENTITY,
            payload: Payload::Group(Group::new(10.0, 10.0)),
            preview_cache: None,
            meta: BTreeMap::new(),
            missing_asset: None,
            doc_asset: None,
            asset_aliases: Vec::new(),
            flow_ends: None,
            place_beside: false,
        }
    }

    #[test]
    fn salvage_order_preserves_group_child_z_order_over_key_order() {
        let mut records = HashMap::new();
        records.insert("group".into(), pending("group", None, 41));
        // Keys sort alphabetically as: k_a_front < k_b_mid < k_c_back,
        // while saved z-order is reversed: k_c_back (40) < k_b_mid (42) < k_a_front (43).
        records.insert("k_c_back".into(), pending("k_c_back", Some("group"), 40));
        records.insert("k_b_mid".into(), pending("k_b_mid", Some("group"), 42));
        records.insert("k_a_front".into(), pending("k_a_front", Some("group"), 43));

        let mut children_of = HashMap::new();
        children_of.insert(
            "group".into(),
            vec!["k_c_back".into(), "k_b_mid".into(), "k_a_front".into()],
        );
        let canvas_order = vec!["group".into()];
        let mut report = RecoveryReport::default();

        let order = salvage_order(&canvas_order, &records, &children_of, &mut report, true);
        assert_eq!(order, vec!["group", "k_c_back", "k_b_mid", "k_a_front"]);
    }

    #[test]
    fn salvage_order_breaks_child_z_ties_by_children_array_index() {
        let mut records = HashMap::new();
        records.insert("group".into(), pending("group", None, 1));
        records.insert("k_a_second".into(), pending("k_a_second", Some("group"), 10));
        records.insert("k_z_first".into(), pending("k_z_first", Some("group"), 10));

        let mut children_of = HashMap::new();
        children_of.insert(
            "group".into(),
            vec!["k_z_first".into(), "k_a_second".into()],
        );
        let canvas_order = vec!["group".into()];
        let mut report = RecoveryReport::default();

        let order = salvage_order(&canvas_order, &records, &children_of, &mut report, true);
        assert_eq!(order, vec!["group", "k_z_first", "k_a_second"]);
    }

    #[test]
    fn salvage_order_sorts_unlisted_node_group_children_by_z() {
        let mut records = HashMap::new();
        records.insert("node_group".into(), pending("node_group", None, 5));
        records.insert("k_a_top".into(), pending("k_a_top", Some("node_group"), 9));
        records.insert("k_z_bottom".into(), pending("k_z_bottom", Some("node_group"), 6));

        let children_of = HashMap::new();
        let canvas_order = vec!["node_group".into()];
        let mut report = RecoveryReport::default();

        let order = salvage_order(&canvas_order, &records, &children_of, &mut report, true);
        assert_eq!(order, vec!["node_group", "k_z_bottom", "k_a_top"]);
    }
}
