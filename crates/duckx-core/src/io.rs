//! `.duckx` package version 1 (ROADMAP 2.8).
//!
//! A zip archive holds `duckx.json` plus one blob per content hash at
//! `assets/<sha256>`. Unknown JSON fields and unknown zip entries are rejected
//! so a newer package is not opened with data stripped out.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::{Cursor, Read, Write};

use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::data::{
    Connection, Document, ObjectState, PathPoint, Payload, Rgba, SocketKey, Text, TextAlign,
    VectorPath,
};
use crate::math::{Transform2D, Vec2};
use crate::{AssetId, ConnectionId, ObjectId, PayloadId};

const FORMAT: &str = "duckx";
const VERSION: u32 = 1;
const DOCUMENT_PATH: &str = "duckx.json";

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
    let file = DuckxFile::from_document(document);
    let json = serde_json::to_vec_pretty(&file)?;
    let mut cursor = Cursor::new(Vec::new());
    let mut zip = ZipWriter::new(&mut cursor);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file(DOCUMENT_PATH, options)?;
    zip.write_all(&json)?;
    let mut assets: Vec<(AssetId, std::sync::Arc<[u8]>)> = document
        .assets()
        .iter()
        .map(|(id, bytes)| (id, std::sync::Arc::clone(bytes)))
        .collect();
    assets.sort_by_key(|(id, _)| id.as_bytes());
    for (id, bytes) in assets {
        zip.start_file(asset_path(&id), options)?;
        zip.write_all(&bytes)?;
    }
    zip.finish()?;
    Ok(cursor.into_inner())
}

/// Reads a version-1 package into a new document.
pub fn load_duckx(bytes: &[u8]) -> Result<Document, IoError> {
    let mut archive = ZipArchive::new(Cursor::new(bytes))?;
    let mut json = None;
    let mut assets = HashMap::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let name = entry.name().to_string();
        if name.ends_with('/') {
            continue;
        }
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf)?;
        if name == DOCUMENT_PATH {
            json = Some(buf);
        } else if let Some(hex) = name.strip_prefix("assets/") {
            let id = parse_asset_name(hex)?;
            let digest = crate::content_digest(&buf);
            if digest != id {
                return Err(IoError::Invalid("asset hash does not match its path"));
            }
            assets.insert(id, buf);
        } else {
            return Err(IoError::Invalid("unknown zip entry"));
        }
    }
    let json = json.ok_or(IoError::Invalid("missing duckx.json"))?;
    let file: DuckxFile = serde_json::from_slice(&json)?;
    file.into_document(assets)
}

fn asset_path(id: &AssetId) -> String {
    format!("assets/{id}")
}

fn parse_asset_name(hex: &str) -> Result<AssetId, IoError> {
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
struct DuckxFile {
    format: String,
    version: u32,
    objects: Vec<FileObject>,
    #[serde(default)]
    connections: Vec<FileConnection>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileObject {
    id: [u32; 2],
    name: String,
    parent: Option<[u32; 2]>,
    transform: FileTransform,
    z: i32,
    revision: u64,
    payload_id: [u32; 2],
    payload: FilePayload,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileTransform {
    translation: [f32; 2],
    rotation: f32,
    scale: [f32; 2],
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum FilePayload {
    /// Old packages. Read into [`VectorPath::rectangle`]. New saves write `Path`.
    Rectangle {
        width: f32,
        height: f32,
        corner_radius: f32,
    },
    Path {
        points: Vec<FilePathPoint>,
        closed: bool,
    },
    Image {
        asset: String,
        width: f32,
        height: f32,
    },
    Text {
        content: String,
        width: f32,
        height: f32,
        #[serde(default)]
        font_family: Option<String>,
        font_size: f32,
        line_height: f32,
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
    },
}

fn default_dash() -> f32 {
    6.0
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FilePathPoint {
    anchor: [f32; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    handle_in: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    handle_out: Option<[f32; 2]>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileRgba {
    r: f32,
    g: f32,
    b: f32,
    a: f32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileConnection {
    id: [u32; 2],
    from_object: [u32; 2],
    from_socket: String,
    to_object: [u32; 2],
    to_socket: String,
}

impl DuckxFile {
    fn from_document(document: &Document) -> Self {
        let mut objects: Vec<FileObject> = document
            .iter_objects()
            .map(|(id, object)| {
                let payload = document
                    .payload(object.payload())
                    .expect("object payload is live");
                FileObject {
                    id: id_parts(id),
                    name: object.name().to_string(),
                    parent: object.parent().map(id_parts),
                    transform: FileTransform::from(object.transform()),
                    z: object.z_index(),
                    revision: object.generation(),
                    payload_id: id_parts(object.payload()),
                    payload: FilePayload::from(payload),
                }
            })
            .collect();
        objects.sort_by_key(|object| (object.id[0], object.id[1]));
        let mut connections: Vec<FileConnection> = document
            .iter_connections()
            .map(|(id, connection)| FileConnection {
                id: id_parts(id),
                from_object: id_parts(connection.from_object),
                from_socket: connection.from_socket.as_str().to_string(),
                to_object: id_parts(connection.to_object),
                to_socket: connection.to_socket.as_str().to_string(),
            })
            .collect();
        connections.sort_by_key(|connection| (connection.id[0], connection.id[1]));
        Self {
            format: FORMAT.to_string(),
            version: VERSION,
            objects,
            connections,
        }
    }

    fn into_document(self, mut blobs: HashMap<AssetId, Vec<u8>>) -> Result<Document, IoError> {
        if self.format != FORMAT {
            return Err(IoError::Invalid("unsupported format"));
        }
        if self.version != VERSION {
            return Err(IoError::Invalid("unsupported version"));
        }
        let mut records = Vec::with_capacity(self.objects.len());
        let mut ids = HashSet::new();
        let mut payload_ids = HashSet::new();
        let mut used_assets = HashSet::new();
        for object in self.objects {
            let id = parse_id::<ObjectId>(object.id)?;
            if !ids.insert(id) {
                return Err(IoError::Invalid("duplicate object id"));
            }
            let payload_id = parse_id::<PayloadId>(object.payload_id)?;
            if !payload_ids.insert(payload_id) {
                return Err(IoError::Invalid("duplicate payload id"));
            }
            let parent = match object.parent {
                Some(parts) => Some(parse_id::<ObjectId>(parts)?),
                None => None,
            };
            let payload = match object.payload {
                FilePayload::Rectangle {
                    width,
                    height,
                    corner_radius,
                } => Payload::Path(VectorPath::rectangle(width, height, corner_radius)),
                FilePayload::Path { points, closed } => {
                    if points.len() < 2 {
                        return Err(IoError::Invalid("path needs at least two points"));
                    }
                    Payload::Path(VectorPath {
                        closed,
                        points: points.into_iter().map(PathPoint::from).collect(),
                    })
                }
                FilePayload::Image {
                    asset,
                    width,
                    height,
                } => {
                    let asset = parse_asset_name(&asset)?;
                    if !blobs.contains_key(&asset) {
                        return Err(IoError::Invalid("missing asset"));
                    }
                    used_assets.insert(asset);
                    Payload::Image(crate::Image {
                        asset,
                        width,
                        height,
                    })
                }
                FilePayload::Text {
                    content,
                    width,
                    height,
                    font_family,
                    font_size,
                    line_height,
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
                } => {
                    let Some(align) = TextAlign::parse(&align) else {
                        return Err(IoError::Invalid("bad text align"));
                    };
                    Payload::Text(Text {
                        content: std::sync::Arc::from(content),
                        width,
                        height,
                        font_family: font_family
                            .filter(|family| !family.is_empty())
                            .map(std::sync::Arc::from),
                        font_size,
                        line_height,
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
                    })
                }
            };
            records.push(LoadedObject {
                id,
                payload_id,
                name: object.name,
                parent,
                transform: object.transform.into(),
                z: object.z,
                revision: object.revision,
                payload,
            });
        }
        if blobs.len() != used_assets.len() {
            return Err(IoError::Invalid("unreferenced asset"));
        }
        validate_parents(&records)?;
        let mut document = Document::new();
        for record in &records {
            if let Payload::Image(image) = record.payload
                && let Some(bytes) = blobs.remove(&image.asset)
            {
                let staged = document.stage_asset(&bytes);
                if staged != image.asset {
                    return Err(IoError::Invalid("asset hash does not match its path"));
                }
            }
        }
        for record in records {
            if !document.insert_loaded(
                record.id,
                ObjectState {
                    name: record.name,
                    parent: record.parent,
                    transform: record.transform,
                    z_index: record.z,
                    generation: record.revision,
                    payload_id: record.payload_id,
                    payload: record.payload,
                },
            ) {
                return Err(IoError::Invalid("could not place object id"));
            }
        }
        for connection in self.connections {
            let id = parse_id::<ConnectionId>(connection.id)?;
            let from_socket = SocketKey::parse(&connection.from_socket)
                .ok_or(IoError::Invalid("unknown socket"))?;
            let to_socket = SocketKey::parse(&connection.to_socket)
                .ok_or(IoError::Invalid("unknown socket"))?;
            document
                .insert_connection_at(
                    id,
                    Connection {
                        from_object: parse_id::<ObjectId>(connection.from_object)?,
                        from_socket,
                        to_object: parse_id::<ObjectId>(connection.to_object)?,
                        to_socket,
                    },
                )
                .map_err(connection_error)?;
        }
        Ok(document)
    }
}

struct LoadedObject {
    id: ObjectId,
    payload_id: PayloadId,
    name: String,
    parent: Option<ObjectId>,
    transform: Transform2D,
    z: i32,
    revision: u64,
    payload: Payload,
}

fn validate_parents(records: &[LoadedObject]) -> Result<(), IoError> {
    let ids: HashSet<ObjectId> = records.iter().map(|record| record.id).collect();
    let parents: HashMap<ObjectId, Option<ObjectId>> = records
        .iter()
        .map(|record| (record.id, record.parent))
        .collect();
    for record in records {
        let Some(mut parent) = record.parent else {
            continue;
        };
        if !ids.contains(&parent) {
            return Err(IoError::Invalid("missing parent"));
        }
        let mut guard = 0;
        loop {
            if parent == record.id {
                return Err(IoError::Invalid("parent cycle"));
            }
            guard += 1;
            if guard > ids.len() {
                return Err(IoError::Invalid("parent cycle"));
            }
            match parents.get(&parent).copied().flatten() {
                Some(next) => parent = next,
                None => break,
            }
        }
    }
    Ok(())
}

fn id_parts<T>(id: T) -> [u32; 2]
where
    T: Copy + crate::id::ArenaKey,
{
    let raw = id.raw();
    [raw.index(), raw.generation()]
}

fn parse_id<T>(parts: [u32; 2]) -> Result<T, IoError>
where
    T: crate::id::ArenaKey,
{
    let raw = crate::GenerationalId::from_parts(parts[0], parts[1])
        .ok_or(IoError::Invalid("id generation is zero"))?;
    Ok(T::from_raw(raw))
}

fn connection_error(err: crate::DocumentError) -> IoError {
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
                closed: path.closed,
                points: path.points.into_iter().map(FilePathPoint::from).collect(),
            },
            Payload::Image(image) => FilePayload::Image {
                asset: image.asset.to_string(),
                width: image.width,
                height: image.height,
            },
            Payload::Text(text) => FilePayload::Text {
                content: text.content.to_string(),
                width: text.width,
                height: text.height,
                font_family: text.font_family.as_ref().map(|family| family.to_string()),
                font_size: text.font_size,
                line_height: text.line_height,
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
            },
        }
    }
}

impl From<PathPoint> for FilePathPoint {
    fn from(point: PathPoint) -> Self {
        Self {
            anchor: [point.anchor.x, point.anchor.y],
            handle_in: point.handle_in.map(|offset| [offset.x, offset.y]),
            handle_out: point.handle_out.map(|offset| [offset.x, offset.y]),
        }
    }
}

impl From<FilePathPoint> for PathPoint {
    fn from(point: FilePathPoint) -> Self {
        Self {
            anchor: Vec2::new(point.anchor[0], point.anchor[1]),
            handle_in: point
                .handle_in
                .map(|offset| Vec2::new(offset[0], offset[1])),
            handle_out: point
                .handle_out
                .map(|offset| Vec2::new(offset[0], offset[1])),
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
    use crate::data::{Rgba, Text, TextAlign, VectorPath};
    use crate::math::Vec2;
    use std::io::Write;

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

    #[test]
    fn rectangle_and_image_round_trip() {
        let (doc, frame, image) = sample();
        let asset = match doc.object_payload(image).unwrap() {
            Payload::Image(image) => image.asset,
            other => panic!("expected image, got {other:?}"),
        };
        let saved = save_duckx(&doc).unwrap();
        let loaded = load_duckx(&saved).unwrap();
        assert_eq!(loaded.object(frame).unwrap().name(), "frame");
        assert_eq!(loaded.object(image).unwrap().parent(), Some(frame));
        assert_eq!(
            loaded.object(frame).unwrap().transform().translation,
            Vec2::new(5.0, 6.0)
        );
        assert_eq!(loaded.object_payload(frame), doc.object_payload(frame));
        assert_eq!(loaded.object_payload(image), doc.object_payload(image));
        assert_eq!(&loaded.asset_bytes(asset).unwrap()[..], b"same-pixels");
        assert_eq!(loaded.asset_count(), 1);
        assert_eq!(loaded.hit_test(Vec2::new(10.0, 10.0)), Some(frame));
        assert_eq!(loaded.object_count(), 3);
    }

    #[test]
    fn a_path_round_trips_handles_and_the_closed_flag() {
        let mut doc = Document::new();
        let path = VectorPath::try_new(
            vec![
                PathPoint {
                    anchor: Vec2::new(1.0, 2.0),
                    handle_in: None,
                    handle_out: Some(Vec2::new(3.0, -1.0)),
                },
                PathPoint::corner(Vec2::new(8.0, 5.0)),
                PathPoint {
                    anchor: Vec2::new(4.0, 9.0),
                    handle_in: Some(Vec2::new(0.5, 0.25)),
                    handle_out: None,
                },
            ],
            false,
        )
        .unwrap();
        let id = doc
            .add_path("stroke", path, Transform2D::IDENTITY, None)
            .unwrap();
        let loaded = load_duckx(&save_duckx(&doc).unwrap()).unwrap();
        assert_eq!(loaded.object_payload(id), doc.object_payload(id));
    }

    #[test]
    fn an_old_rectangle_record_loads_as_a_path() {
        let (doc, frame, _) = sample();
        let sharp = rewrite_json(&save_duckx(&doc).unwrap(), |value| {
            let payload = value.get_mut("objects").unwrap().as_array_mut().unwrap()[0]
                .get_mut("payload")
                .unwrap();
            *payload = serde_json::json!({
                "type": "rectangle",
                "width": 12.0,
                "height": 8.0,
                "corner_radius": 0.0
            });
        });
        let loaded = load_duckx(&sharp).unwrap();
        let Payload::Path(path) = loaded.object_payload(frame).unwrap() else {
            panic!("expected a path");
        };
        assert!(path.closed);
        assert_eq!(path.points.len(), 4);
        assert!(
            path.points
                .iter()
                .all(|point| point.handle_in.is_none() && point.handle_out.is_none())
        );

        let rounded = rewrite_json(&save_duckx(&doc).unwrap(), |value| {
            let payload = value.get_mut("objects").unwrap().as_array_mut().unwrap()[0]
                .get_mut("payload")
                .unwrap();
            *payload = serde_json::json!({
                "type": "rectangle",
                "width": 12.0,
                "height": 8.0,
                "corner_radius": 3.0
            });
        });
        let loaded = load_duckx(&rounded).unwrap();
        let Payload::Path(path) = loaded.object_payload(frame).unwrap() else {
            panic!("expected a path");
        };
        assert!(path.points.len() > 4);
    }

    #[test]
    fn a_package_without_connections_still_loads() {
        let (doc, _, _) = sample();
        let saved = save_duckx(&doc).unwrap();
        let edited = rewrite_json(&saved, |value| {
            value.as_object_mut().unwrap().remove("connections");
        });
        let loaded = load_duckx(&edited).unwrap();
        assert_eq!(loaded.connection_count(), 0);
        assert_eq!(loaded.object_count(), doc.object_count());
    }

    #[test]
    fn image_connection_round_trips() {
        let (mut doc, _, image) = sample();
        let copy = doc
            .iter_objects()
            .find(|(_, object)| object.name() == "photo-copy")
            .map(|(id, _)| id)
            .unwrap();
        let wire = doc
            .connect(
                image,
                crate::SocketKey::IMAGE,
                copy,
                crate::SocketKey::IMAGE,
            )
            .unwrap();
        let saved = save_duckx(&doc).unwrap();
        let mut loaded = load_duckx(&saved).unwrap();
        assert_eq!(loaded.connection(wire).unwrap().to_object, copy);
        assert_eq!(loaded.object_payload(copy), doc.object_payload(copy));
        let source = match doc.object_payload(image).unwrap() {
            Payload::Image(image) => image.asset,
            other => panic!("expected image, got {other:?}"),
        };
        assert_eq!(loaded.evaluated_image(copy), Some(source));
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
                    .starts_with("assets/")
            })
            .count();
        assert_eq!(blobs, 1);
    }

    #[test]
    fn unknown_json_field_is_rejected() {
        let (doc, _, _) = sample();
        let saved = save_duckx(&doc).unwrap();
        let edited = rewrite_json(&saved, |value| {
            value.get_mut("objects").unwrap().as_array_mut().unwrap()[0]
                .as_object_mut()
                .unwrap()
                .insert("future".to_string(), serde_json::json!(1));
        });
        let err = load_duckx(&edited).unwrap_err();
        assert!(err.to_string().contains("unknown field"), "{err}");
    }

    #[test]
    fn asset_hash_mismatch_is_rejected() {
        let (doc, _, _) = sample();
        let saved = save_duckx(&doc).unwrap();
        let edited = rewrite_assets(&saved, b"tampered");
        let err = load_duckx(&edited).unwrap_err();
        assert_eq!(err.to_string(), "asset hash does not match its path");
    }

    fn rewrite_json(pkg: &[u8], edit: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
        let (mut json, files) = split_package(pkg);
        let mut value: serde_json::Value = serde_json::from_slice(&json).unwrap();
        edit(&mut value);
        json = serde_json::to_vec_pretty(&value).unwrap();
        pack_package(&json, &files)
    }

    fn rewrite_assets(pkg: &[u8], bytes: &[u8]) -> Vec<u8> {
        let (json, mut files) = split_package(pkg);
        for (_, blob) in &mut files {
            *blob = bytes.to_vec();
        }
        pack_package(&json, &files)
    }

    #[test]
    fn text_round_trips_content_and_style() {
        let mut doc = Document::new();
        let mut text = Text::new("hello\nสวัสดี");
        text.color = Rgba::new(0.1, 0.2, 0.3, 1.0);
        text.fill = Rgba::new(1.0, 1.0, 1.0, 0.5);
        text.italic = true;
        text.align = TextAlign::Center;
        text.font_family = Some(std::sync::Arc::from("Arial"));
        let id = doc
            .add_text("note", text, Transform2D::IDENTITY, None)
            .unwrap();
        let loaded = load_duckx(&save_duckx(&doc).unwrap()).unwrap();
        let Payload::Text(text) = loaded.object_payload(id).unwrap() else {
            panic!("expected text");
        };
        assert_eq!(text.content.as_ref(), "hello\nสวัสดี");
        assert_eq!(text.align, TextAlign::Center);
        assert!(text.italic);
        assert_eq!(text.font_family.as_deref(), Some("Arial"));
        assert!((text.color.r - 0.1).abs() < 1e-6);
    }

    fn split_package(pkg: &[u8]) -> (Vec<u8>, Vec<(String, Vec<u8>)>) {
        let mut archive = ZipArchive::new(Cursor::new(pkg)).unwrap();
        let mut json = Vec::new();
        let mut files = Vec::new();
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).unwrap();
            let name = entry.name().to_string();
            let mut buf = Vec::new();
            entry.read_to_end(&mut buf).unwrap();
            if name == DOCUMENT_PATH {
                json = buf;
            } else {
                files.push((name, buf));
            }
        }
        (json, files)
    }

    fn pack_package(json: &[u8], files: &[(String, Vec<u8>)]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        let mut zip = ZipWriter::new(&mut cursor);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file(DOCUMENT_PATH, options).unwrap();
        zip.write_all(json).unwrap();
        for (name, bytes) in files {
            zip.start_file(name, options).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        cursor.into_inner()
    }
}
