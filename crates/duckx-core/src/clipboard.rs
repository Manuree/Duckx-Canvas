//! Portable cross-window and cross-process clipboard bundle.
//!
//! Captures selected objects, internal connections, parent-child links, and
//! deduplicated asset bytes into a self-contained [`ClipboardBundle`] that can be
//! serialized as inline JSON (when asset-free) or a self-contained ZIP package
//! (`.duckxclip` spool) and pasted into any open Duckx Canvas window or process.

use std::collections::{HashMap, HashSet};
use std::io::{BufWriter, Cursor, Read, Write};
use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::data::{Document, Payload, SocketKey};
use crate::io::{
    FilePayload, FileTransform, IoError, asset_path, create_unique_temp_file,
    file_payload_into_payload, is_already_compressed_asset, parse_asset_name,
};
use crate::math::{Aabb, Transform2D, Vec2};
use crate::{AssetId, ObjectId};

const CLIPBOARD_FORMAT: &str = "duckx-clipboard";
const CLIPBOARD_VERSION: u32 = 1;
const CLIPBOARD_JSON_ENTRY: &str = "clipboard.json";

/// Flow targets inside a bundle name another bundle object by its index, with
/// this generation. Targets outside the bundle become canvas points at capture.
const BUNDLE_GENERATION: u32 = u32::MAX;

fn bundle_ref(index: usize) -> ObjectId {
    ObjectId::from_parts(index as u32, BUNDLE_GENERATION).expect("nonzero generation")
}

/// Bundle index named by a flow target inside a [`ClipboardBundle`].
pub(crate) fn bundle_index(id: ObjectId) -> Option<usize> {
    (id.generation() == BUNDLE_GENERATION).then_some(id.index() as usize)
}

/// One serialized object inside a [`ClipboardBundle`].
#[derive(Clone, Debug, PartialEq)]
pub struct ClipboardObject {
    pub name: String,
    pub parent: Option<usize>,
    pub transform: Transform2D,
    pub payload: Payload,
}

/// One internal wire connecting two objects inside a [`ClipboardBundle`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardConnection {
    pub from_object: usize,
    pub from_socket: SocketKey,
    pub to_object: usize,
    pub to_socket: SocketKey,
}

/// Self-contained snapshot of copied objects, wires, bounds, and deduplicated assets.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipboardBundle {
    pub objects: Vec<ClipboardObject>,
    pub connections: Vec<ClipboardConnection>,
    pub bounds_min: Vec2,
    pub bounds_size: Vec2,
    pub assets: Vec<(AssetId, Arc<[u8]>)>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClipboardFile {
    format: String,
    version: u32,
    bounds_min: [f32; 2],
    bounds_size: [f32; 2],
    objects: Vec<ClipboardFileObject>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    connections: Vec<ClipboardFileConnection>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClipboardFileObject {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parent: Option<usize>,
    transform: FileTransform,
    payload: FilePayload,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClipboardFileConnection {
    from_object: usize,
    from_socket: String,
    to_object: usize,
    to_socket: String,
}

impl ClipboardBundle {
    /// Captures `selection` from `document` in back-to-front stack order.
    pub fn capture(document: &Document, selection: &[ObjectId]) -> Option<Self> {
        let mut selected: HashSet<ObjectId> = selection.iter().copied().collect();
        if selected.is_empty() {
            return None;
        }
        selected.extend(document.flows_between(&selected));
        let ordered_ids: Vec<ObjectId> = document
            .stack_order()
            .into_iter()
            .filter(|id| selected.contains(id))
            .collect();
        if ordered_ids.is_empty() {
            return None;
        }

        let mut id_to_idx: HashMap<ObjectId, usize> = HashMap::with_capacity(ordered_ids.len());
        for (idx, &id) in ordered_ids.iter().enumerate() {
            id_to_idx.insert(id, idx);
        }

        let mut objects = Vec::with_capacity(ordered_ids.len());
        let mut union_aabb: Option<Aabb> = None;
        let mut seen_assets = HashSet::new();
        let mut assets = Vec::new();

        for &id in &ordered_ids {
            let object = document.object(id)?;
            let mut payload = document.object_payload(id)?;
            if let Payload::Flow(flow) = &mut payload {
                flow.remap_targets(
                    document.resolve_flow(id).as_ref(),
                    document.flow_origin(id),
                    |target| id_to_idx.get(&target).map(|&idx| bundle_ref(idx)),
                );
            }
            if let Some(aabb) = document.world_aabb(id) {
                union_aabb = Some(match union_aabb {
                    Some(prev) => Aabb {
                        min: Vec2::new(prev.min.x.min(aabb.min.x), prev.min.y.min(aabb.min.y)),
                        max: Vec2::new(prev.max.x.max(aabb.max.x), prev.max.y.max(aabb.max.y)),
                    },
                    None => aabb,
                });
            }
            payload.for_each_asset(&mut |asset_id| {
                if seen_assets.insert(asset_id)
                    && let Some(bytes) = document.asset_bytes(asset_id)
                {
                    assets.push((asset_id, bytes));
                }
            });
            let parent = object
                .parent()
                .and_then(|parent_id| id_to_idx.get(&parent_id).copied());
            objects.push(ClipboardObject {
                name: object.name().to_string(),
                parent,
                transform: object.transform(),
                payload,
            });
        }

        let mut connections = Vec::new();
        for (_, connection) in document.iter_connections() {
            if let (Some(&from_object), Some(&to_object)) = (
                id_to_idx.get(&connection.from_object),
                id_to_idx.get(&connection.to_object),
            ) {
                connections.push(ClipboardConnection {
                    from_object,
                    from_socket: connection.from_socket,
                    to_object,
                    to_socket: connection.to_socket,
                });
            }
        }
        assets.sort_by_key(|(id, _)| id.as_bytes());

        let bounds = union_aabb.unwrap_or(Aabb {
            min: Vec2::ZERO,
            max: Vec2::ZERO,
        });
        Some(Self {
            objects,
            connections,
            bounds_min: bounds.min,
            bounds_size: Vec2::new(bounds.width().max(0.0), bounds.height().max(0.0)),
            assets,
        })
    }

    pub fn has_assets(&self) -> bool {
        !self.assets.is_empty()
    }

    /// Plain-text representation when copying a single text-bearing object (for external paste).
    pub fn plain_text_fallback(&self) -> Option<String> {
        if self.objects.len() != 1 {
            return None;
        }
        match &self.objects[0].payload {
            Payload::Text(text) => Some(text.content.to_string()),
            Payload::CodeBlock(code) => Some(code.code.to_string()),
            Payload::Markdown(md) => Some(md.markdown.to_string()),
            Payload::Bookmark(bm) => Some(bm.label.to_string()),
            Payload::AsciiArtboard(ascii) => Some(ascii.copy_text_raw()),
            Payload::TodoList(todo) => {
                let mut lines = Vec::with_capacity(todo.tasks.len() + 1);
                if !todo.title.trim().is_empty() {
                    lines.push(todo.title.to_string());
                }
                for task in &todo.tasks {
                    let box_mark = if task.completed { "x" } else { " " };
                    lines.push(format!("- [{box_mark}] {}", task.label));
                }
                (!lines.is_empty()).then(|| lines.join("\n"))
            }
            _ => None,
        }
    }

    /// Asset bytes when copying a single [`Payload::Image`] object (for external image paste).
    pub fn single_image_asset(&self) -> Option<(AssetId, Arc<[u8]>)> {
        if self.objects.len() != 1 {
            return None;
        }
        let Payload::Image(img) = &self.objects[0].payload else {
            return None;
        };
        self.assets
            .iter()
            .find(|(id, _)| *id == img.asset)
            .map(|(id, bytes)| (*id, Arc::clone(bytes)))
    }

    /// Encodes an asset-free bundle as JSON. Returns an error if `assets` is non-empty.
    pub fn encode_json(&self) -> Result<String, IoError> {
        if self.has_assets() {
            return Err(IoError::Invalid(
                "clipboard bundle with assets requires package encoding",
            ));
        }
        let file = self.to_file();
        Ok(serde_json::to_string(&file)?)
    }

    /// Decodes an asset-free JSON bundle.
    pub fn decode_json(json: &str) -> Result<Self, IoError> {
        let file: ClipboardFile = serde_json::from_str(json)?;
        Self::from_file(file, HashMap::new())
    }

    /// Encodes the bundle (metadata + deduplicated asset blobs) as an in-memory ZIP package.
    pub fn encode_package(&self) -> Result<Vec<u8>, IoError> {
        let mut cursor = Cursor::new(Vec::new());
        self.write_package_to(&mut cursor)?;
        Ok(cursor.into_inner())
    }

    /// Atomically writes the ZIP package to `path` via a sibling temp file + fsync + rename.
    pub fn write_package_atomic(&self, path: &Path) -> Result<(), IoError> {
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(dir)?;

        let (tmp_path, file) = create_unique_temp_file(dir)?;
        let write_result = (|| -> Result<(), IoError> {
            let mut writer = BufWriter::new(file);
            self.write_package_to(&mut writer)?;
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

    /// Decodes a ZIP package encoded by [`Self::encode_package`], verifying asset SHA-256 digests.
    pub fn decode_package(bytes: &[u8]) -> Result<Self, IoError> {
        let mut archive = ZipArchive::new(Cursor::new(bytes))?;
        let mut json = None;
        let mut blobs = HashMap::new();
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index)?;
            let name = entry.name()?.to_string();
            if name.ends_with('/') {
                continue;
            }
            let mut buf = Vec::new();
            entry.read_to_end(&mut buf)?;
            if name == CLIPBOARD_JSON_ENTRY {
                json = Some(buf);
            } else if let Some(hex) = name.strip_prefix("assets/") {
                let id = parse_asset_name(hex)?;
                let digest = crate::content_digest(&buf);
                if digest != id {
                    return Err(IoError::Invalid("clipboard asset hash mismatch"));
                }
                blobs.insert(id, buf);
            } else {
                return Err(IoError::Invalid("unknown clipboard zip entry"));
            }
        }
        let json = json.ok_or(IoError::Invalid("missing clipboard.json"))?;
        let file: ClipboardFile = serde_json::from_slice(&json)?;
        Self::from_file(file, blobs)
    }

    fn write_package_to<W: Write + std::io::Seek>(&self, writer: W) -> Result<(), IoError> {
        let json = serde_json::to_vec(&self.to_file())?;
        let mut zip = ZipWriter::new(writer);
        let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        zip.start_file(CLIPBOARD_JSON_ENTRY, deflated)?;
        zip.write_all(&json)?;
        for (id, bytes) in &self.assets {
            let options = if is_already_compressed_asset(bytes) {
                stored
            } else {
                deflated
            };
            zip.start_file(asset_path(id), options)?;
            zip.write_all(bytes)?;
        }
        zip.finish()?;
        Ok(())
    }

    fn to_file(&self) -> ClipboardFile {
        ClipboardFile {
            format: CLIPBOARD_FORMAT.to_string(),
            version: CLIPBOARD_VERSION,
            bounds_min: [self.bounds_min.x, self.bounds_min.y],
            bounds_size: [self.bounds_size.x, self.bounds_size.y],
            objects: self
                .objects
                .iter()
                .map(|obj| ClipboardFileObject {
                    name: obj.name.clone(),
                    parent: obj.parent,
                    transform: FileTransform::from(obj.transform),
                    payload: FilePayload::from(obj.payload.clone()),
                })
                .collect(),
            connections: self
                .connections
                .iter()
                .map(|c| ClipboardFileConnection {
                    from_object: c.from_object,
                    from_socket: c.from_socket.as_str().to_string(),
                    to_object: c.to_object,
                    to_socket: c.to_socket.as_str().to_string(),
                })
                .collect(),
        }
    }

    fn from_file(
        file: ClipboardFile,
        mut blobs: HashMap<AssetId, Vec<u8>>,
    ) -> Result<Self, IoError> {
        if file.format != CLIPBOARD_FORMAT {
            return Err(IoError::Invalid("unsupported clipboard format"));
        }
        if file.version != CLIPBOARD_VERSION {
            return Err(IoError::Invalid("unsupported clipboard version"));
        }
        if file.objects.is_empty() {
            return Err(IoError::Invalid("empty clipboard bundle"));
        }
        let count = file.objects.len();
        let mut used_assets = HashSet::new();
        let mut objects = Vec::with_capacity(count);
        for obj in file.objects {
            if let Some(parent) = obj.parent
                && parent >= count
            {
                return Err(IoError::Invalid("clipboard parent index out of range"));
            }
            let payload = file_payload_into_payload(obj.payload, &blobs, &mut used_assets)?;
            objects.push(ClipboardObject {
                name: obj.name,
                parent: obj.parent,
                transform: obj.transform.into(),
                payload,
            });
        }
        if blobs.len() != used_assets.len() {
            return Err(IoError::Invalid("unreferenced clipboard asset"));
        }

        // Validate no parent cycles.
        for i in 0..count {
            let mut cur = objects[i].parent;
            let mut steps = 0usize;
            while let Some(p) = cur {
                if p == i || steps > count {
                    return Err(IoError::Invalid("clipboard parent cycle"));
                }
                steps += 1;
                cur = objects[p].parent;
            }
        }

        let mut connections = Vec::with_capacity(file.connections.len());
        for c in file.connections {
            if c.from_object >= count || c.to_object >= count {
                return Err(IoError::Invalid("clipboard connection index out of range"));
            }
            let from_socket = SocketKey::parse(&c.from_socket)
                .ok_or(IoError::Invalid("unknown clipboard socket"))?;
            let to_socket = SocketKey::parse(&c.to_socket)
                .ok_or(IoError::Invalid("unknown clipboard socket"))?;
            connections.push(ClipboardConnection {
                from_object: c.from_object,
                from_socket,
                to_object: c.to_object,
                to_socket,
            });
        }

        let mut assets: Vec<(AssetId, Arc<[u8]>)> = used_assets
            .into_iter()
            .filter_map(|id| blobs.remove(&id).map(|b| (id, Arc::<[u8]>::from(b))))
            .collect();
        assets.sort_by_key(|(id, _)| id.as_bytes());

        Ok(Self {
            objects,
            connections,
            bounds_min: Vec2::new(file.bounds_min[0], file.bounds_min[1]),
            bounds_size: Vec2::new(file.bounds_size[0].max(0.0), file.bounds_size[1].max(0.0)),
            assets,
        })
    }
}

/// Returns a JSON summary of a [`ClipboardBundle`] for CLI, MCP, Live Bridge, and AI inspection.
/// When `include_bundle_base64` is `true` and a bundle is present, encodes it as a base64
/// `.duckxclip` package (or inline JSON fallback).
pub fn inspect_clipboard_json(
    bundle: Option<&ClipboardBundle>,
    include_bundle_base64: bool,
) -> serde_json::Value {
    let Some(bundle) = bundle else {
        return serde_json::json!({
            "has_clipboard": false,
            "count": 0,
        });
    };
    let objects: Vec<serde_json::Value> = bundle
        .objects
        .iter()
        .map(|obj| {
            serde_json::json!({
                "name": obj.name,
                "kind": crate::schema::payload_kind(&obj.payload),
            })
        })
        .collect();
    let mut out = serde_json::json!({
        "has_clipboard": true,
        "count": bundle.objects.len(),
        "bounds_min": [bundle.bounds_min.x, bundle.bounds_min.y],
        "bounds_size": [bundle.bounds_size.x, bundle.bounds_size.y],
        "has_assets": bundle.has_assets(),
        "connections": bundle.connections.len(),
        "objects": objects,
    });
    if include_bundle_base64 {
        if let Ok(bytes) = bundle.encode_package() {
            out["bundle_base64"] = serde_json::Value::String(crate::encode_base64(&bytes));
        } else if !bundle.has_assets()
            && let Ok(json) = bundle.encode_json()
        {
            out["bundle_base64"] = serde_json::Value::String(crate::encode_base64(json.as_bytes()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{SocketKey, Text, TodoList, VectorPath};
    use crate::ops::{AddObject, ConnectSockets, NewObject, OpResult};
    use crate::session::Session;

    #[test]
    fn json_round_trip_preserves_objects_parent_and_text_fallback() {
        let mut doc = Document::new();
        let parent = doc
            .add_path(
                "Box",
                VectorPath::rectangle(120.0, 80.0, 8.0),
                Transform2D {
                    translation: Vec2::new(10.0, 20.0),
                    ..Transform2D::IDENTITY
                },
                None,
            )
            .unwrap();
        let child = doc
            .add_text(
                "Note",
                Text::new("Hello Duckx"),
                Transform2D {
                    translation: Vec2::new(24.0, 36.0),
                    ..Transform2D::IDENTITY
                },
                Some(parent),
            )
            .unwrap();

        let bundle = ClipboardBundle::capture(&doc, &[child, parent]).unwrap();
        assert!(!bundle.has_assets());
        assert_eq!(bundle.objects.len(), 2);
        // Back-to-front stack order: parent first, child second.
        assert_eq!(bundle.objects[0].name, "Box");
        assert_eq!(bundle.objects[1].name, "Note");
        assert_eq!(bundle.objects[1].parent, Some(0));

        let json = bundle.encode_json().unwrap();
        let decoded = ClipboardBundle::decode_json(&json).unwrap();
        assert_eq!(decoded, bundle);

        let single_text = ClipboardBundle::capture(&doc, &[child]).unwrap();
        assert_eq!(
            single_text.plain_text_fallback().as_deref(),
            Some("Hello Duckx")
        );

        let todo = doc
            .add_todo_list("Todo", TodoList::new(), Transform2D::IDENTITY, None)
            .unwrap();
        let single_todo = ClipboardBundle::capture(&doc, &[todo]).unwrap();
        assert!(single_todo.plain_text_fallback().is_some());
    }

    #[test]
    fn package_round_trip_preserves_images_nodes_and_connections() {
        use crate::data::{NodeKind, NodePayload};

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(a) = session.exec(AddObject {
            name: "ImgA".into(),
            object: NewObject::Image {
                width: 64.0,
                height: 48.0,
                bytes: b"fake-png-a".to_vec(),
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add a");
        };
        let OpResult::Done(b) = session.exec(AddObject {
            name: "Out".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::ImageOutput)),
            transform: Transform2D {
                translation: Vec2::new(100.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add b");
        };
        assert!(
            session
                .exec(ConnectSockets {
                    from_object: a,
                    from_socket: SocketKey::IMAGE,
                    to_object: b,
                    to_socket: SocketKey::IMAGE,
                })
                .is_done()
        );

        let bundle = ClipboardBundle::capture(session.document(), &[a, b]).unwrap();
        assert!(bundle.has_assets());
        assert_eq!(bundle.assets.len(), 1);
        assert_eq!(bundle.connections.len(), 1);
        assert!(bundle.encode_json().is_err());

        let pkg = bundle.encode_package().unwrap();
        let decoded = ClipboardBundle::decode_package(&pkg).unwrap();
        assert_eq!(decoded, bundle);

        let single_img = ClipboardBundle::capture(session.document(), &[a]).unwrap();
        let (_, bytes) = single_img.single_image_asset().unwrap();
        assert_eq!(&bytes[..], b"fake-png-a");
    }
}
