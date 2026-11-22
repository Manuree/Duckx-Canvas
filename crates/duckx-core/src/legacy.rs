//! Read-only import of legacy `.duckx` version 4 (ROADMAP 2.9).
//!
//! Image, rectangle, and text objects map onto the current document. Every
//! other kind, broken object file, node connection, link relationship, and
//! frame archive is listed in [`LegacyImport`] instead of being dropped
//! silently. Rectangle fill and stroke still have no payload field. Text keeps
//! its typography, fill, and stroke. Hyperlinks on a text object are ignored.

use std::collections::HashSet;
use std::io::{Cursor, Read};

use serde::Deserialize;
use zip::ZipArchive;

use std::sync::Arc;

use crate::data::{Document, ObjectState, Payload, Rgba, Text, TextAlign};
use crate::io::IoError;
use crate::math::{Transform2D, Vec2};
use crate::{Image, ObjectId, PayloadId};

const LEGACY_VERSION: u32 = 4;
const MANIFEST_PATH: &str = "document.json";
const NODE_CONNECTIONS_PATH: &str = "node_connections.json";
const LINK_RELATIONSHIPS_PATH: &str = "link_relationship.json";

/// Result of [`load_legacy_v4`].
#[derive(Debug)]
pub struct LegacyImport {
    pub document: Document,
    /// Objects that were not imported, in manifest order.
    pub skipped: Vec<SkippedObject>,
    pub skipped_node_connections: usize,
    pub skipped_link_relationships: usize,
    /// `frames/<name>/frame.json` manifests, which are not imported yet.
    pub skipped_frames: usize,
}

/// One legacy object that did not become a document object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedObject {
    pub legacy_id: Option<u32>,
    pub kind: String,
    pub reason: SkipReason,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipReason {
    /// The current core has no payload for this kind.
    UnsupportedKind,
    /// The object file or its asset is missing or does not parse.
    Broken,
}

/// Imports a legacy version-4 package. The legacy file is never written.
///
/// Legacy object ids become [`ObjectId`] indexes with generation 1, so a
/// legacy id `7` loads as `ObjectId(7:1)`.
pub fn load_legacy_v4(bytes: &[u8]) -> Result<LegacyImport, IoError> {
    let mut archive = ZipArchive::new(Cursor::new(bytes))?;
    let manifest: Manifest = serde_json::from_slice(&read_entry(&mut archive, MANIFEST_PATH)?)?;
    if manifest.format != "duckx" {
        return Err(IoError::Invalid("not a duckx package"));
    }
    if manifest.version != LEGACY_VERSION {
        return Err(IoError::Invalid("unsupported legacy version"));
    }

    let mut import = LegacyImport {
        document: Document::new(),
        skipped: Vec::new(),
        skipped_node_connections: count_records(
            &mut archive,
            NODE_CONNECTIONS_PATH,
            "node_connections",
        )?,
        skipped_link_relationships: count_records(
            &mut archive,
            LINK_RELATIONSHIPS_PATH,
            "link_relationships",
        )?,
        skipped_frames: archive
            .file_names()
            .filter(|name| name.starts_with("frames/") && name.ends_with("/frame.json"))
            .count(),
    };
    let mut seen = HashSet::new();
    let mut next_payload = 0u32;
    for (z_index, entry) in manifest.objects.into_iter().enumerate() {
        let z_index = i32::try_from(z_index).map_err(|_| IoError::Invalid("too many objects"))?;
        let (object, kind, legacy_id) = match resolve_entry(&mut archive, entry) {
            Ok(resolved) => resolved,
            Err(skip) => {
                import.skipped.push(skip);
                continue;
            }
        };
        let Some(legacy_id) = legacy_id else {
            import.skipped.push(SkippedObject {
                legacy_id: None,
                kind,
                reason: SkipReason::Broken,
            });
            continue;
        };
        if !seen.insert(legacy_id) {
            return Err(IoError::Invalid("duplicate legacy object id"));
        }
        let converted = match kind.as_str() {
            "image" => convert_image(&mut archive, &mut import.document, object),
            "rectangle" => convert_rectangle(object),
            "text" => convert_text(object),
            _ => {
                import.skipped.push(SkippedObject {
                    legacy_id: Some(legacy_id),
                    kind,
                    reason: SkipReason::UnsupportedKind,
                });
                continue;
            }
        };
        let Some((name, transform, payload)) = converted else {
            import.skipped.push(SkippedObject {
                legacy_id: Some(legacy_id),
                kind,
                reason: SkipReason::Broken,
            });
            continue;
        };
        let id = ObjectId::from_parts(legacy_id, 1).expect("generation 1 is non-zero");
        let payload_id = PayloadId::from_parts(next_payload, 1).expect("generation 1 is non-zero");
        next_payload += 1;
        let placed = import.document.insert_loaded(
            id,
            ObjectState {
                name,
                parent: None,
                transform,
                z_index,
                generation: 1,
                payload_id,
                payload,
            },
        );
        if !placed {
            return Err(IoError::Invalid("could not place legacy object id"));
        }
    }
    Ok(import)
}

/// Legacy places the scaled box with its top-left at `position`, then
/// rotates around that box's center. The core pivots on the unscaled center.
fn legacy_transform(transform: &LegacyTransform, size: Vec2) -> Transform2D {
    let scale = Vec2::new(transform.scale.x, transform.scale.y);
    Transform2D {
        translation: Vec2::new(
            transform.position.x + size.x * (scale.x - 1.0) * 0.5,
            transform.position.y + size.y * (scale.y - 1.0) * 0.5,
        ),
        rotation: transform.rotation_degrees.to_radians(),
        scale,
    }
}

fn convert_image(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    document: &mut Document,
    object: serde_json::Value,
) -> Option<(String, Transform2D, Payload)> {
    let image: LegacyImage = serde_json::from_value(object).ok()?;
    let bytes = read_entry(archive, &image.asset_path).ok()?;
    let asset = document.stage_asset(&bytes);
    let size = Vec2::new(image.size.width, image.size.height);
    Some((
        image.name,
        legacy_transform(&image.transform, size),
        Payload::Image(Image {
            asset,
            width: size.x,
            height: size.y,
        }),
    ))
}

fn convert_text(object: serde_json::Value) -> Option<(String, Transform2D, Payload)> {
    let text: LegacyText = serde_json::from_value(object).ok()?;
    let size = Vec2::new(text.size.width, text.size.height);
    let payload = Text {
        content: Arc::from(text.text),
        width: size.x,
        height: size.y,
        font_family: text
            .font_family
            .filter(|family| !family.is_empty())
            .map(Arc::from),
        font_size: text.font_size,
        line_height: text.line_height,
        color: text.color.into(),
        fill: text.fill.into(),
        stroke: text.stroke.into(),
        stroke_width: text.stroke_width,
        border_dashed: text.border_dashed,
        border_dash_length: text.border_dash_length,
        border_dash_gap: text.border_dash_gap,
        corner_radius: text.radius,
        padding: text.padding,
        weight: text.font_weight,
        italic: text.italic,
        strikethrough: text.strikethrough.unwrap_or(false),
        align: text
            .align
            .as_deref()
            .and_then(TextAlign::parse)
            .unwrap_or_default(),
    };
    Some((
        text.name,
        legacy_transform(&text.transform, size),
        Payload::Text(payload),
    ))
}

fn convert_rectangle(object: serde_json::Value) -> Option<(String, Transform2D, Payload)> {
    let rect: LegacyRectangle = serde_json::from_value(object).ok()?;
    let size = Vec2::new(rect.size.width, rect.size.height);
    Some((
        rect.name,
        legacy_transform(&rect.transform, size),
        Payload::Path(crate::VectorPath::rectangle(size.x, size.y, rect.radius)),
    ))
}

/// Returns the object JSON, its kind, and its id, reading a referenced file when needed.
fn resolve_entry(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    entry: serde_json::Value,
) -> Result<(serde_json::Value, String, Option<u32>), SkippedObject> {
    let entry_kind = string_field(&entry, "kind");
    let entry_id = u32_field(&entry, "id");
    let broken = |kind: Option<String>| SkippedObject {
        legacy_id: entry_id,
        kind: kind.unwrap_or_default(),
        reason: SkipReason::Broken,
    };
    let object = match entry.get("path").and_then(|path| path.as_str()) {
        Some(path) => {
            let raw = read_entry(archive, path).map_err(|_| broken(entry_kind.clone()))?;
            serde_json::from_slice::<serde_json::Value>(&raw)
                .map_err(|_| broken(entry_kind.clone()))?
        }
        None => entry,
    };
    let kind = string_field(&object, "kind")
        .or(entry_kind)
        .ok_or_else(|| broken(None))?;
    let id = u32_field(&object, "id").or(entry_id);
    Ok((object, kind, id))
}

fn read_entry(archive: &mut ZipArchive<Cursor<&[u8]>>, name: &str) -> Result<Vec<u8>, IoError> {
    let mut entry = archive.by_name(name)?;
    let mut buf = Vec::new();
    entry.read_to_end(&mut buf)?;
    Ok(buf)
}

fn count_records(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    name: &str,
    field: &str,
) -> Result<usize, IoError> {
    if archive.index_for_name(name).is_none() {
        return Ok(0);
    }
    let value: serde_json::Value = serde_json::from_slice(&read_entry(archive, name)?)?;
    Ok(value
        .get(field)
        .and_then(|records| records.as_array())
        .map_or(0, Vec::len))
}

fn string_field(value: &serde_json::Value, field: &str) -> Option<String> {
    value.get(field)?.as_str().map(str::to_string)
}

fn u32_field(value: &serde_json::Value, field: &str) -> Option<u32> {
    u32::try_from(value.get(field)?.as_u64()?).ok()
}

#[derive(Deserialize)]
struct Manifest {
    format: String,
    version: u32,
    #[serde(default)]
    objects: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct LegacyVec2 {
    x: f32,
    y: f32,
}

#[derive(Deserialize)]
struct LegacySize {
    width: f32,
    height: f32,
}

#[derive(Deserialize)]
struct LegacyTransform {
    position: LegacyVec2,
    rotation_degrees: f32,
    scale: LegacyVec2,
}

#[derive(Deserialize)]
struct LegacyImage {
    name: String,
    transform: LegacyTransform,
    asset_path: String,
    size: LegacySize,
}

#[derive(Deserialize)]
struct LegacyRectangle {
    name: String,
    transform: LegacyTransform,
    size: LegacySize,
    #[serde(default)]
    radius: f32,
}

#[derive(Deserialize)]
struct LegacyRgba {
    r: f32,
    g: f32,
    b: f32,
    a: f32,
}

impl From<LegacyRgba> for Rgba {
    fn from(color: LegacyRgba) -> Self {
        Self {
            r: color.r,
            g: color.g,
            b: color.b,
            a: color.a,
        }
    }
}

#[derive(Deserialize)]
struct LegacyText {
    name: String,
    transform: LegacyTransform,
    text: String,
    size: LegacySize,
    #[serde(default)]
    font_family: Option<String>,
    font_size: f32,
    line_height: f32,
    color: LegacyRgba,
    fill: LegacyRgba,
    stroke: LegacyRgba,
    stroke_width: f32,
    #[serde(default)]
    border_dashed: bool,
    #[serde(default = "default_dash")]
    border_dash_length: f32,
    #[serde(default = "default_dash")]
    border_dash_gap: f32,
    radius: f32,
    padding: f32,
    font_weight: f32,
    italic: bool,
    #[serde(default)]
    strikethrough: Option<bool>,
    #[serde(default)]
    align: Option<String>,
}

fn default_dash() -> f32 {
    6.0
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    use super::*;
    use crate::math::Aabb;

    const SAMPLE_ENV: &str = "DUCKX_LEGACY_SAMPLE";

    fn package(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        let mut zip = ZipWriter::new(&mut cursor);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for (name, bytes) in files {
            zip.start_file(*name, options).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        cursor.into_inner()
    }

    fn manifest(objects: &str) -> String {
        format!(
            r#"{{
  "format": "duckx",
  "version": 4,
  "meta": {{ "saved_at_unix": 0, "app_name": "test", "app_version": "0" }},
  "canvas": {{ "zoom": 1.0, "pan": {{ "x": 0.0, "y": 0.0 }} }},
  "editor": {{ "next_object_id": 9, "selected_object_ids": [] }},
  "assets": [],
  "objects": [{objects}]
}}"#
        )
    }

    fn transform(x: f32, y: f32, degrees: f32, sx: f32, sy: f32) -> String {
        format!(
            r#""transform": {{ "position": {{ "x": {x}, "y": {y} }}, "rotation_degrees": {degrees}, "scale": {{ "x": {sx}, "y": {sy} }} }}"#
        )
    }

    fn close(a: Aabb, min: Vec2, max: Vec2) {
        let eps = 1e-3;
        assert!(
            (a.min.x - min.x).abs() < eps
                && (a.min.y - min.y).abs() < eps
                && (a.max.x - max.x).abs() < eps
                && (a.max.y - max.y).abs() < eps,
            "{a:?} != {min:?}..{max:?}"
        );
    }

    #[test]
    fn imports_images_and_rectangles_and_reports_the_rest() {
        let rect = format!(
            r#"{{ "kind": "rectangle", "id": 2, "name": "box", "sync_id": "x", {},
  "size": {{ "width": 10.0, "height": 20.0 }}, "fill": {{ "r": 1, "g": 0, "b": 0, "a": 1 }},
  "stroke": {{ "r": 0, "g": 0, "b": 0, "a": 1 }}, "border_width": 0.0, "radius": 3.0, "pip_state": null }}"#,
            transform(100.0, 50.0, 0.0, 2.0, 0.5)
        );
        let turned = format!(
            r#"{{ "kind": "rectangle", "id": 3, "name": "turned", {},
  "size": {{ "width": 10.0, "height": 4.0 }}, "fill": {{ "r": 1, "g": 0, "b": 0, "a": 1 }},
  "stroke": {{ "r": 0, "g": 0, "b": 0, "a": 1 }}, "border_width": 0.0, "radius": 0.0 }}"#,
            transform(0.0, 0.0, 90.0, 1.0, 1.0)
        );
        let image = |id: u32| {
            format!(
                r#"{{ "kind": "image", "id": {id}, "name": "photo", {},
  "asset_path": "assets/a_photo.png", "size": {{ "width": 8.0, "height": 6.0 }}, "pip_state": null }}"#,
                transform(-5.0, 7.0, 0.0, 1.0, 1.0)
            )
        };
        let objects = r#"
    { "id": 2, "kind": "rectangle", "path": "objects/shape/2.json", "bounds": { "x": 0, "y": 0, "width": 0, "height": 0 } },
    { "id": 3, "kind": "rectangle", "path": "objects/shape/3.json", "bounds": { "x": 0, "y": 0, "width": 0, "height": 0 } },
    { "id": 4, "kind": "image", "path": "objects/image/4.json", "bounds": { "x": 0, "y": 0, "width": 0, "height": 0 } },
    { "id": 5, "kind": "image", "path": "objects/image/5.json", "bounds": { "x": 0, "y": 0, "width": 0, "height": 0 } },
    { "id": 6, "kind": "text", "path": "objects/text/6.json", "bounds": { "x": 0, "y": 0, "width": 0, "height": 0 } },
    { "id": 7, "kind": "rectangle", "path": "objects/shape/7.json", "bounds": { "x": 0, "y": 0, "width": 0, "height": 0 } }"#;
        let nodes = br#"{ "version": 1, "node_connections": [ { "id": "c", "from_node": 1, "from_socket": 0, "to_node": 2, "to_socket": 0 } ] }"#;
        let manifest = manifest(objects);
        let pkg = package(&[
            ("document.json", manifest.as_bytes()),
            ("objects/shape/2.json", rect.as_bytes()),
            ("objects/shape/3.json", turned.as_bytes()),
            ("objects/image/4.json", image(4).as_bytes()),
            ("objects/image/5.json", image(5).as_bytes()),
            ("objects/text/6.json", br#"{ "kind": "text", "id": 6 }"#),
            ("objects/shape/7.json", br#"{ "kind": "rectangle", "#),
            ("assets/a_photo.png", b"legacy-pixels"),
            ("node_connections.json", nodes),
        ]);

        let import = load_legacy_v4(&pkg).unwrap();
        let doc = &import.document;
        assert_eq!(doc.object_count(), 4);
        let box_id = ObjectId::from_parts(2, 1).unwrap();
        assert_eq!(doc.object(box_id).unwrap().name(), "box");
        close(
            doc.world_aabb(box_id).unwrap(),
            Vec2::new(100.0, 50.0),
            Vec2::new(120.0, 60.0),
        );
        match doc.object_payload(box_id) {
            Some(Payload::Path(path)) => {
                assert!(path.closed);
                assert!(path.points.len() > 4, "radius 3 bakes corner cubics");
            }
            other => panic!("expected path, got {other:?}"),
        }
        let turned = ObjectId::from_parts(3, 1).unwrap();
        close(
            doc.world_aabb(turned).unwrap(),
            Vec2::new(3.0, -3.0),
            Vec2::new(7.0, 7.0),
        );
        match doc.object_payload(turned) {
            Some(Payload::Path(path)) => assert_eq!(path.points.len(), 4),
            other => panic!("expected a sharp path, got {other:?}"),
        }
        let photo = ObjectId::from_parts(4, 1).unwrap();
        close(
            doc.world_aabb(photo).unwrap(),
            Vec2::new(-5.0, 7.0),
            Vec2::new(3.0, 13.0),
        );
        assert_eq!(doc.asset_count(), 1);
        let asset = doc.object_payload(photo).unwrap().asset_id().unwrap();
        assert_eq!(&doc.asset_bytes(asset).unwrap()[..], b"legacy-pixels");
        assert_eq!(doc.asset_refs(asset), 2);
        assert!(doc.object(box_id).unwrap().z_index() < doc.object(photo).unwrap().z_index());

        assert_eq!(
            import.skipped,
            vec![
                SkippedObject {
                    legacy_id: Some(6),
                    kind: "text".to_string(),
                    reason: SkipReason::Broken,
                },
                SkippedObject {
                    legacy_id: Some(7),
                    kind: "rectangle".to_string(),
                    reason: SkipReason::Broken,
                },
            ]
        );
        assert_eq!(import.skipped_node_connections, 1);
        assert_eq!(import.skipped_link_relationships, 0);
    }

    #[test]
    fn other_versions_are_rejected() {
        let manifest = manifest("").replace("\"version\": 4", "\"version\": 3");
        let pkg = package(&[("document.json", manifest.as_bytes())]);
        assert_eq!(
            load_legacy_v4(&pkg).unwrap_err().to_string(),
            "unsupported legacy version"
        );
    }

    /// Runs against the real legacy sample when `DUCKX_LEGACY_SAMPLE` points at it.
    /// The file is not committed: it is large and holds third-party images.
    #[test]
    fn legacy_sample_matches_saved_bounds() {
        let Ok(path) = std::env::var(SAMPLE_ENV) else {
            eprintln!("{SAMPLE_ENV} not set; skipping the legacy sample check");
            return;
        };
        let bytes = std::fs::read(&path).unwrap();
        let import = load_legacy_v4(&bytes).unwrap();
        let mut archive = ZipArchive::new(Cursor::new(&bytes[..])).unwrap();
        let manifest: serde_json::Value =
            serde_json::from_slice(&read_entry(&mut archive, MANIFEST_PATH).unwrap()).unwrap();
        let mut checked = 0;
        for entry in manifest["objects"].as_array().unwrap() {
            let legacy_id = entry["id"].as_u64().unwrap() as u32;
            let id = ObjectId::from_parts(legacy_id, 1).unwrap();
            let Some(aabb) = import.document.world_aabb(id) else {
                continue;
            };
            let bounds = &entry["bounds"];
            let min = Vec2::new(
                bounds["x"].as_f64().unwrap() as f32,
                bounds["y"].as_f64().unwrap() as f32,
            );
            let max = Vec2::new(
                min.x + bounds["width"].as_f64().unwrap() as f32,
                min.y + bounds["height"].as_f64().unwrap() as f32,
            );
            let eps = 0.05;
            assert!(
                (aabb.min.x - min.x).abs() < eps
                    && (aabb.min.y - min.y).abs() < eps
                    && (aabb.max.x - max.x).abs() < eps
                    && (aabb.max.y - max.y).abs() < eps,
                "object {legacy_id}: {aabb:?} != {min:?}..{max:?}"
            );
            checked += 1;
        }
        assert_eq!(checked, import.document.object_count());
        assert_eq!(import.document.object_count(), 10);
        assert_eq!(import.skipped.len(), 9);
        assert!(
            import
                .skipped
                .iter()
                .all(|skip| skip.reason == SkipReason::UnsupportedKind)
        );
    }
}
