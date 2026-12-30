//! Read-only import of legacy `.duckx` version 4 (ROADMAP 2.9).
//!
//! Imports 16 legacy object kinds into the current document model (including
//! `Image`, `Rectangle`, `Ellipse`, `Polygon`, `Path`, `Draw`, `Line`, `Text`,
//! `CodeBlock`, `Markdown`, `Frame`, `Bookmark`, `TodoList`, `ScheduledTasks`,
//! `CopyFiles`, `AsciiArtboard`, and `ComicGrid`), while reporting any
//! unsupported/broken entries, legacy node graphs, or link relationships in
//! [`LegacyImport`] instead of dropping data silently.

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};

use serde::Deserialize;
use zip::ZipArchive;

use std::sync::Arc;

use crate::data::{
    AsciiArtboard, Bookmark, CodeBlock, ComicGrid, ComicNode, CopyFiles, CopyFilesMode,
    CopyFilesNodeStatus, CopyFilesSummaryStatus, Document, DocumentTheme, Draw, DrawStroke, Frame,
    Line, Markdown, ObjectState, PathPoint, Payload, Rgba, ScheduledBar, ScheduledTask,
    ScheduledTasks, Text, TextAlign, TimeGranularity, TodoList, TodoTask, VectorPath,
    default_code_filename, default_markdown_filename, default_view_range, sanitize_code_filename,
    sanitize_embedded_url, sanitize_markdown_filename,
};
use crate::io::{DocumentMeta, IoError};
use crate::math::{Transform2D, Vec2};
use crate::{AssetId, Image, ObjectId, PayloadId};

const LEGACY_VERSION: u32 = 4;
const MANIFEST_PATH: &str = "document.json";
const NODE_CONNECTIONS_PATH: &str = "node_connections.json";
const LINK_RELATIONSHIPS_PATH: &str = "link_relationship.json";

/// Result of [`load_legacy_v4`].
#[derive(Debug)]
pub struct LegacyImport {
    pub document: Document,
    pub canvas_zoom: Option<f32>,
    pub canvas_pan: Option<Vec2>,
    pub selected_object_ids: Vec<ObjectId>,
    pub meta: Option<DocumentMeta>,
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
    // Deterministic per-package key prefix: reloading the same legacy file
    // reproduces the same object keys, so frame sync can match its members.
    let digest = crate::content_digest(bytes).to_string();
    let key_prefix = format!("l{}", &digest[..16]);
    let manifest: Manifest = serde_json::from_slice(&read_entry(&mut archive, MANIFEST_PATH)?)?;
    if manifest.format != "duckx" {
        return Err(IoError::Invalid("not a duckx package"));
    }
    if manifest.version != LEGACY_VERSION {
        return Err(IoError::Invalid("unsupported legacy version"));
    }

    let canvas_zoom = manifest
        .canvas
        .as_ref()
        .map(|c| c.zoom)
        .filter(|z| z.is_finite() && *z > 0.0);
    let canvas_pan = manifest
        .canvas
        .as_ref()
        .map(|c| Vec2::new(c.pan.x, c.pan.y))
        .filter(|p| p.x.is_finite() && p.y.is_finite());
    let raw_selected_ids = manifest
        .editor
        .as_ref()
        .map(|e| e.selected_object_ids.clone())
        .unwrap_or_default();
    let meta = manifest.meta.map(|m| DocumentMeta {
        saved_at_unix: m.saved_at_unix,
        app_name: m.app_name,
        app_version: m.app_version,
    });

    let mut import = LegacyImport {
        document: Document::new(),
        canvas_zoom,
        canvas_pan,
        selected_object_ids: Vec::new(),
        meta,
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
            .filter_map(Result::ok)
            .filter(|name| name.starts_with("frames/") && name.ends_with("/frame.json"))
            .count(),
    };
    enum Pass1Item {
        Skipped(SkippedObject),
        Ignore,
        Object {
            z_index: i32,
            kind: String,
            legacy_id: u32,
            object: serde_json::Value,
        },
    }

    let mut seen = HashSet::new();
    let mut legacy_tasks: HashMap<u32, LegacyTodoTask> = HashMap::new();
    let mut pass1: Vec<Pass1Item> = Vec::with_capacity(manifest.objects.len());
    for (z_index, entry) in manifest.objects.into_iter().enumerate() {
        let z_index = i32::try_from(z_index).map_err(|_| IoError::Invalid("too many objects"))?;
        let (object, kind, legacy_id) = match resolve_entry(&mut archive, entry) {
            Ok(resolved) => resolved,
            Err(skip) => {
                pass1.push(Pass1Item::Skipped(skip));
                continue;
            }
        };
        let Some(legacy_id) = legacy_id else {
            pass1.push(Pass1Item::Skipped(SkippedObject {
                legacy_id: None,
                kind,
                reason: SkipReason::Broken,
            }));
            continue;
        };
        if !seen.insert(legacy_id) {
            return Err(IoError::Invalid("duplicate legacy object id"));
        }
        if kind == "todotask" {
            match serde_json::from_value::<LegacyTodoTask>(object) {
                Ok(task) => {
                    legacy_tasks.insert(legacy_id, task);
                    pass1.push(Pass1Item::Ignore);
                }
                Err(_) => {
                    pass1.push(Pass1Item::Skipped(SkippedObject {
                        legacy_id: Some(legacy_id),
                        kind,
                        reason: SkipReason::Broken,
                    }));
                }
            }
            continue;
        }
        if kind == "todotaskpointer" {
            pass1.push(Pass1Item::Ignore);
            continue;
        }
        pass1.push(Pass1Item::Object {
            z_index,
            kind,
            legacy_id,
            object,
        });
    }

    let mut next_payload = 0u32;
    let mut legacy_image_assets: HashMap<u32, AssetId> = HashMap::new();
    let mut deferred_comics: Vec<(i32, u32, serde_json::Value)> = Vec::new();
    for item in pass1 {
        let Pass1Item::Object {
            z_index,
            kind,
            legacy_id,
            object,
        } = item
        else {
            if let Pass1Item::Skipped(skip) = item {
                import.skipped.push(skip);
            }
            continue;
        };
        if kind == "comic_grid" {
            deferred_comics.push((z_index, legacy_id, object));
            continue;
        }
        let converted = match kind.as_str() {
            "image" => convert_image(&mut archive, &mut import.document, object),
            "svg" => convert_svg(&mut archive, &mut import.document, object),
            "rectangle" => convert_rectangle(object),
            "ellipse" => convert_ellipse(object),
            "polygon" => convert_polygon(object),
            "path" => convert_path(object),
            "text" => convert_text(object),
            "code" => convert_code_block(&mut archive, object, legacy_id),
            "markdown" => convert_markdown(&mut archive, object, legacy_id),
            "bookmark" => convert_bookmark(object),
            "todolist" => convert_todo_list(object, legacy_id, &mut legacy_tasks),
            "scheduledtasks" => convert_scheduled_tasks(object),
            "copyfiles" => convert_copy_files(object),
            "asciiartboard" => convert_ascii_artboard(object),
            "frame" => convert_frame(object),
            "draw" => convert_draw(object),
            "line" => convert_line(object),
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
        if let Payload::Image(img) = &payload {
            legacy_image_assets.insert(legacy_id, img.asset);
        }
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
                key: format!("{key_prefix}-{legacy_id}"),
                meta: Default::default(),
                original_name: String::new(),
            },
        );
        if !placed {
            return Err(IoError::Invalid("could not place legacy object id"));
        }
    }
    for (z_index, legacy_id, object) in deferred_comics {
        let Some((name, transform, payload)) = convert_comic_grid(object, &legacy_image_assets)
        else {
            import.skipped.push(SkippedObject {
                legacy_id: Some(legacy_id),
                kind: "comic_grid".to_string(),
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
                key: format!("{key_prefix}-{legacy_id}"),
                meta: Default::default(),
                original_name: String::new(),
            },
        );
        if !placed {
            return Err(IoError::Invalid("could not place legacy object id"));
        }
    }
    import.selected_object_ids = raw_selected_ids
        .into_iter()
        .filter_map(|legacy_id| ObjectId::from_parts(legacy_id, 1))
        .filter(|id| import.document.object(*id).is_some())
        .collect();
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
    let pip_state = image.pip_state.map(|pip| {
        crate::PipState {
            position: Vec2::new(pip.position.x, pip.position.y),
            scale: pip.scale,
            opacity: pip.opacity,
            locked: pip.locked,
            flipped_h: false,
        }
        .sanitized()
    });
    Some((
        image.name,
        legacy_transform(&image.transform, size),
        Payload::Image(Image {
            asset,
            width: size.x,
            height: size.y,
            pip_state,
            url: image.url.as_deref().and_then(sanitize_embedded_url),
            opacity: 1.0,
        }),
    ))
}

fn convert_svg(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    document: &mut Document,
    object: serde_json::Value,
) -> Option<(String, Transform2D, Payload)> {
    let svg: LegacySvg = serde_json::from_value(object).ok()?;
    let bytes = read_entry(archive, &svg.asset_path).ok()?;
    let asset = document.stage_asset(&bytes);
    let size = Vec2::new(svg.size.width, svg.size.height);
    Some((
        svg.name,
        legacy_transform(&svg.transform, size),
        Payload::Svg(crate::Svg {
            asset,
            width: size.x,
            height: size.y,
            color: svg.color.into(),
            preserve_colors: svg.preserve_colors,
            url: svg.url.as_deref().and_then(sanitize_embedded_url),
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
        letter_spacing: 0.0,
        kerning: true,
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
        spans: Vec::new(),
        url: text.url.as_deref().and_then(sanitize_embedded_url),
    };
    Some((
        text.name,
        legacy_transform(&text.transform, size),
        Payload::Text(payload),
    ))
}

fn apply_legacy_shape_style(
    path: &mut VectorPath,
    fill: Option<LegacyRgba>,
    stroke: Option<LegacyRgba>,
    border_width: Option<f32>,
    border_dashed: bool,
    border_dash_length: f32,
    border_dash_gap: f32,
    url: Option<String>,
) {
    path.fill = fill.map(|c| crate::Paint::Solid(Rgba::from(c)));
    if let Some(stroke) = stroke {
        path.stroke = crate::Paint::Solid(stroke.into());
    }
    if let Some(width) = border_width {
        path.stroke_width = if width.is_finite() {
            width.max(0.0)
        } else {
            0.0
        };
    }
    path.border_dashed = border_dashed;
    if border_dash_length.is_finite() && border_dash_length > 0.0 {
        path.border_dash_length = border_dash_length;
    }
    if border_dash_gap.is_finite() && border_dash_gap > 0.0 {
        path.border_dash_gap = border_dash_gap;
    }
    path.url = url.as_deref().and_then(sanitize_embedded_url);
}

fn convert_frame(object: serde_json::Value) -> Option<(String, Transform2D, Payload)> {
    let legacy: LegacyFrame = serde_json::from_value(object).ok()?;
    let size = Vec2::new(
        legacy.size.width.max(Frame::MIN_EXTENT),
        legacy.size.height.max(Frame::MIN_EXTENT),
    );
    let mut frame = Frame::new(size.x, size.y);
    if let Some(fill) = legacy.fill {
        frame.fill = fill.into();
    }
    if let Some(stroke) = legacy.stroke {
        frame.stroke = stroke.into();
    }
    if let Some(width) = legacy.border_width {
        frame.stroke_width = width.clamp(0.0, 255.0);
    }
    if let Some(radius) = legacy.radius {
        frame.corner_radius = radius.clamp(0.0, 512.0);
    }
    Some((
        legacy.name,
        legacy_transform(&legacy.transform, size),
        Payload::Frame(frame),
    ))
}

fn convert_rectangle(object: serde_json::Value) -> Option<(String, Transform2D, Payload)> {
    let rect: LegacyRectangle = serde_json::from_value(object).ok()?;
    let size = Vec2::new(rect.size.width, rect.size.height);
    let mut path = VectorPath::rectangle(size.x, size.y, rect.radius);
    apply_legacy_shape_style(
        &mut path,
        rect.fill,
        rect.stroke,
        rect.border_width,
        rect.border_dashed,
        rect.border_dash_length,
        rect.border_dash_gap,
        rect.url,
    );
    Some((
        rect.name,
        legacy_transform(&rect.transform, size),
        Payload::Path(path),
    ))
}

fn convert_ellipse(object: serde_json::Value) -> Option<(String, Transform2D, Payload)> {
    let ellipse: LegacyEllipse = serde_json::from_value(object).ok()?;
    let diameter = (ellipse.radius * 2.0).max(1.0);
    let size = Vec2::new(diameter, diameter);
    let mut path = VectorPath::ellipse(diameter, diameter);
    apply_legacy_shape_style(
        &mut path,
        ellipse.fill,
        ellipse.stroke,
        ellipse.border_width,
        ellipse.border_dashed,
        ellipse.border_dash_length,
        ellipse.border_dash_gap,
        ellipse.url,
    );
    Some((
        ellipse.name,
        legacy_transform(&ellipse.transform, size),
        Payload::Path(path),
    ))
}

fn convert_polygon(object: serde_json::Value) -> Option<(String, Transform2D, Payload)> {
    let poly: LegacyPolygon = serde_json::from_value(object).ok()?;
    let size = Vec2::new(poly.size.width, poly.size.height);
    let mut path = VectorPath::polygon(poly.sides.max(3), size.x, size.y);
    path.corner_radius = if poly.radius.is_finite() {
        poly.radius.max(0.0)
    } else {
        0.0
    };
    apply_legacy_shape_style(
        &mut path,
        poly.fill,
        poly.stroke,
        poly.border_width,
        poly.border_dashed,
        poly.border_dash_length,
        poly.border_dash_gap,
        poly.url,
    );
    Some((
        poly.name,
        legacy_transform(&poly.transform, size),
        Payload::Path(path),
    ))
}

fn convert_path(object: serde_json::Value) -> Option<(String, Transform2D, Payload)> {
    let legacy: LegacyPath = serde_json::from_value(object).ok()?;
    let points: Vec<PathPoint> = legacy
        .points
        .into_iter()
        .map(|p| PathPoint {
            anchor: Vec2::new(p.anchor.x, p.anchor.y),
            handle_in: p.handle_in.map(|h| Vec2::new(h.x, h.y)),
            handle_out: p.handle_out.map(|h| Vec2::new(h.x, h.y)),
        })
        .collect();
    let mut path = VectorPath::try_new(points, legacy.closed)?;
    apply_legacy_shape_style(
        &mut path,
        legacy.fill,
        legacy.stroke,
        legacy.border_width,
        legacy.border_dashed,
        legacy.border_dash_length,
        legacy.border_dash_gap,
        legacy.url,
    );
    let size = Vec2::new(legacy.size.width, legacy.size.height);
    Some((
        legacy.name,
        legacy_transform(&legacy.transform, size),
        Payload::Path(path),
    ))
}

fn convert_draw(object: serde_json::Value) -> Option<(String, Transform2D, Payload)> {
    let draw: LegacyDraw = serde_json::from_value(object).ok()?;
    if draw.strokes.is_empty() || draw.strokes.iter().any(|s| s.points.is_empty()) {
        return None;
    }
    let size = Vec2::new(draw.size.width.max(1.0), draw.size.height.max(1.0));
    let payload = Draw {
        strokes: draw
            .strokes
            .into_iter()
            .map(|s| DrawStroke {
                points: s.points.into_iter().map(|p| Vec2::new(p.x, p.y)).collect(),
                color: s.color.into(),
                width: s.width,
                dashed: s.dashed,
                dash_length: s.dash_length,
                dash_gap: s.dash_gap,
            })
            .collect(),
        size,
        default_stroke: draw.default_stroke.into(),
        default_width: draw.default_width,
        default_dashed: draw.default_dashed,
        default_dash_length: draw.default_dash_length,
        default_dash_gap: draw.default_dash_gap,
    };
    Some((
        draw.name,
        legacy_transform(&draw.transform, size),
        Payload::Draw(payload),
    ))
}

fn convert_line(object: serde_json::Value) -> Option<(String, Transform2D, Payload)> {
    let line: LegacyLine = serde_json::from_value(object).ok()?;
    let from = Vec2::new(line.from.x, line.from.y);
    let to = Vec2::new(line.to.x, line.to.y);
    let mut payload = Line {
        from,
        to,
        stroke: line
            .stroke
            .map(Into::into)
            .unwrap_or_else(|| Rgba::new(64.0 / 255.0, 67.0 / 255.0, 76.0 / 255.0, 1.0)),
        stroke_width: 0.0,
        stroke_dashed: line.stroke_dashed.unwrap_or(false),
        stroke_dash_length: 6.0,
        stroke_dash_gap: 6.0,
        arrow_start: line.arrow_start.unwrap_or(false),
        arrow_end: line.arrow_end.unwrap_or(false),
        arrow_size_ratio: Line::DEFAULT_ARROW_SIZE_RATIO,
    };
    payload.set_stroke_width(line.stroke_width.unwrap_or(2.0));
    payload.set_dash_length(line.stroke_dash_length.unwrap_or(6.0));
    payload.set_dash_gap(line.stroke_dash_gap.unwrap_or(6.0));
    payload.set_arrow_size_ratio(
        line.arrow_size_ratio
            .unwrap_or(Line::DEFAULT_ARROW_SIZE_RATIO),
    );
    let size = payload.size();
    Some((
        line.name,
        legacy_transform(&line.transform, size),
        Payload::Line(payload),
    ))
}

fn convert_code_block(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    object: serde_json::Value,
    legacy_id: u32,
) -> Option<(String, Transform2D, Payload)> {
    let code: LegacyCodeBlock = serde_json::from_value(object).ok()?;
    let size = Vec2::new(
        code.size.width.max(CodeBlock::MIN_WIDTH),
        code.size.height.max(CodeBlock::MIN_HEIGHT),
    );
    let asset_code = code
        .asset_path
        .as_deref()
        .and_then(|rel| read_entry(archive, rel).ok())
        .and_then(|bytes| String::from_utf8(bytes).ok());
    let theme = code
        .theme
        .as_deref()
        .map(DocumentTheme::parse)
        .unwrap_or_default();
    let language = if code.language.trim().is_empty() {
        "plain".to_string()
    } else {
        code.language
    };
    let filename = code
        .filename
        .map(|name| sanitize_code_filename(&name, &language))
        .unwrap_or_else(|| default_code_filename(legacy_id as usize, &language));
    let payload = CodeBlock {
        code: Arc::from(asset_code.unwrap_or(code.code)),
        filename: Arc::from(filename),
        language: Arc::from(language),
        theme,
        font_family: code
            .font_family
            .filter(|family| !family.is_empty())
            .map(Arc::from),
        width: size.x,
        height: size.y,
        font_size: code.font_size.unwrap_or(CodeBlock::DEFAULT_FONT_SIZE),
        line_height: code.line_height.unwrap_or(CodeBlock::DEFAULT_LINE_HEIGHT),
        padding: code.padding.unwrap_or(CodeBlock::DEFAULT_PADDING),
        fill: code.fill.map(Into::into).unwrap_or_else(|| theme.fill()),
        stroke: code
            .stroke
            .map(Into::into)
            .unwrap_or_else(|| theme.stroke()),
        corner_radius: code.radius.unwrap_or(CodeBlock::DEFAULT_CORNER_RADIUS),
    };
    Some((
        code.name,
        legacy_transform(&code.transform, size),
        Payload::CodeBlock(payload),
    ))
}

fn convert_markdown(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    object: serde_json::Value,
    legacy_id: u32,
) -> Option<(String, Transform2D, Payload)> {
    let md: LegacyMarkdown = serde_json::from_value(object).ok()?;
    let size = Vec2::new(
        md.size.width.max(Markdown::MIN_WIDTH),
        md.size.height.max(Markdown::MIN_HEIGHT),
    );
    let asset_md = md
        .asset_path
        .as_deref()
        .and_then(|rel| read_entry(archive, rel).ok())
        .and_then(|bytes| String::from_utf8(bytes).ok());
    let theme = md
        .theme
        .as_deref()
        .map(DocumentTheme::parse)
        .unwrap_or_default();
    let filename = md
        .filename
        .map(|name| sanitize_markdown_filename(&name, legacy_id as usize))
        .unwrap_or_else(|| default_markdown_filename(legacy_id as usize));
    let payload = Markdown {
        markdown: Arc::from(asset_md.unwrap_or(md.markdown)),
        filename: Arc::from(filename),
        theme,
        font_family: md
            .font_family
            .filter(|family| !family.is_empty())
            .map(Arc::from),
        preview: md.preview.unwrap_or(true),
        width: size.x,
        height: size.y,
        font_size: md.font_size.unwrap_or(Markdown::DEFAULT_FONT_SIZE),
        line_height: md.line_height.unwrap_or(Markdown::DEFAULT_LINE_HEIGHT),
        padding: md.padding.unwrap_or(Markdown::DEFAULT_PADDING),
        fill: md.fill.map(Into::into).unwrap_or_else(|| theme.fill()),
        stroke: md.stroke.map(Into::into).unwrap_or_else(|| theme.stroke()),
        corner_radius: md.radius.unwrap_or(Markdown::DEFAULT_CORNER_RADIUS),
        text_color: md
            .text_color
            .map(Into::into)
            .unwrap_or_else(|| theme.text_color()),
        muted_color: md
            .muted_color
            .map(Into::into)
            .unwrap_or_else(|| theme.muted_color()),
        accent_color: md
            .accent_color
            .map(Into::into)
            .unwrap_or_else(|| theme.accent_color()),
    };
    Some((
        md.name,
        legacy_transform(&md.transform, size),
        Payload::Markdown(payload),
    ))
}

fn convert_bookmark(object: serde_json::Value) -> Option<(String, Transform2D, Payload)> {
    let bm: LegacyBookmark = serde_json::from_value(object).ok()?;
    let size = Vec2::new(
        bm.size.width.max(Bookmark::MIN_WIDTH),
        bm.size.height.max(Bookmark::MIN_HEIGHT),
    );
    let payload = Bookmark {
        label: Arc::from(bm.label),
        width: size.x,
        height: size.y,
        font_size: bm.font_size.unwrap_or(Bookmark::DEFAULT_FONT_SIZE),
        line_height: bm.line_height.unwrap_or(Bookmark::DEFAULT_LINE_HEIGHT),
        padding: bm.padding.unwrap_or(Bookmark::DEFAULT_PADDING),
        fill: bm.fill.map(Into::into).unwrap_or(Bookmark::DEFAULT_FILL),
        stroke: bm
            .stroke
            .map(Into::into)
            .unwrap_or(Bookmark::DEFAULT_STROKE),
        corner_radius: bm.radius.unwrap_or(Bookmark::DEFAULT_CORNER_RADIUS),
        text_color: bm
            .text_color
            .map(Into::into)
            .unwrap_or(Bookmark::DEFAULT_TEXT_COLOR),
    };
    Some((
        bm.name,
        legacy_transform(&bm.transform, size),
        Payload::Bookmark(payload),
    ))
}

fn convert_todo_list(
    object: serde_json::Value,
    legacy_id: u32,
    legacy_tasks: &mut HashMap<u32, LegacyTodoTask>,
) -> Option<(String, Transform2D, Payload)> {
    let list: LegacyTodoList = serde_json::from_value(object).ok()?;
    let title = list
        .title
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| {
            if list.name.trim().is_empty() {
                TodoList::DEFAULT_TITLE.to_string()
            } else {
                list.name.clone()
            }
        });
    let name = if list.name.trim().is_empty() {
        title.clone()
    } else {
        list.name
    };

    let mut tasks = Vec::new();
    let mut next_id = 1u64;
    let mut font_size = None;
    let mut line_height = None;
    let mut task_corner_radius = None;

    for tid in list.task_ids {
        if let Some(task) = legacy_tasks.remove(&tid) {
            if font_size.is_none() {
                font_size = task.font_size;
            }
            if line_height.is_none() {
                line_height = task.line_height;
            }
            if task_corner_radius.is_none() {
                task_corner_radius = task.radius;
            }
            let detail = task
                .detail
                .as_deref()
                .map(TodoList::detail_for_edit)
                .unwrap_or("");
            tasks.push(TodoTask {
                id: u64::from(tid).max(next_id),
                label: Arc::from(task.label),
                detail: Arc::from(detail),
                completed: task.completed,
                expanded: task.expanded,
            });
            next_id = next_id.max(u64::from(tid) + 1);
        }
    }

    let mut remaining_ids: Vec<u32> = legacy_tasks
        .iter()
        .filter_map(|(&tid, task)| (task.list_id == legacy_id).then_some(tid))
        .collect();
    remaining_ids.sort_unstable();
    for tid in remaining_ids {
        if let Some(task) = legacy_tasks.remove(&tid) {
            if font_size.is_none() {
                font_size = task.font_size;
            }
            if line_height.is_none() {
                line_height = task.line_height;
            }
            if task_corner_radius.is_none() {
                task_corner_radius = task.radius;
            }
            let detail = task
                .detail
                .as_deref()
                .map(TodoList::detail_for_edit)
                .unwrap_or("");
            tasks.push(TodoTask {
                id: u64::from(tid).max(next_id),
                label: Arc::from(task.label),
                detail: Arc::from(detail),
                completed: task.completed,
                expanded: task.expanded,
            });
            next_id = next_id.max(u64::from(tid) + 1);
        }
    }

    if tasks.is_empty() {
        for embedded in list.tasks {
            let id = next_id;
            next_id += 1;
            let detail = embedded
                .detail
                .as_deref()
                .map(TodoList::detail_for_edit)
                .unwrap_or("");
            tasks.push(TodoTask {
                id,
                label: Arc::from(embedded.label),
                detail: Arc::from(detail),
                completed: embedded.completed,
                expanded: embedded.expanded,
            });
        }
    }

    let mut payload = TodoList {
        title: Arc::from(title),
        tasks,
        next_task_id: next_id,
        width: list.size.width,
        height: list.size.height,
        padding: list.padding.unwrap_or(TodoList::DEFAULT_PADDING),
        row_gap: list.row_gap.unwrap_or(TodoList::DEFAULT_ROW_GAP),
        header_height: list
            .header_height
            .unwrap_or(TodoList::DEFAULT_HEADER_HEIGHT),
        footer_height: list
            .footer_height
            .unwrap_or(TodoList::DEFAULT_FOOTER_HEIGHT),
        corner_radius: list.radius.unwrap_or(TodoList::DEFAULT_CORNER_RADIUS),
        task_corner_radius: task_corner_radius.unwrap_or(TodoList::DEFAULT_TASK_CORNER_RADIUS),
        font_size: font_size.unwrap_or(TodoList::DEFAULT_FONT_SIZE),
        line_height: line_height.unwrap_or(TodoList::DEFAULT_LINE_HEIGHT),
        task_collapsed_height: TodoList::DEFAULT_TASK_COLLAPSED_HEIGHT,
        task_detail_height: TodoList::DEFAULT_TASK_DETAIL_HEIGHT,
    };
    payload.ensure_height();
    let size = Vec2::new(payload.width, payload.height);
    Some((
        name,
        legacy_transform(&list.transform, size),
        Payload::TodoList(payload),
    ))
}

fn convert_scheduled_tasks(object: serde_json::Value) -> Option<(String, Transform2D, Payload)> {
    let grid: LegacyScheduledTasks = serde_json::from_value(object).ok()?;
    let title = grid
        .title
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| {
            if grid.name.trim().is_empty() {
                ScheduledTasks::DEFAULT_TITLE.to_string()
            } else {
                grid.name.clone()
            }
        });
    let name = if grid.name.trim().is_empty() {
        title.clone()
    } else {
        grid.name
    };
    let granularity = grid
        .granularity
        .as_deref()
        .map(TimeGranularity::parse)
        .unwrap_or(TimeGranularity::Day);
    let (default_start, default_end) = default_view_range(TimeGranularity::Day);
    let mut next_task_id = 1u64;
    let tasks: Vec<ScheduledTask> = grid
        .tasks
        .into_iter()
        .enumerate()
        .map(|(index, task)| {
            let color = task
                .color
                .map(Into::into)
                .unwrap_or_else(|| ScheduledTasks::row_palette_color(index));
            let mut bars: Vec<ScheduledBar> = task
                .bars
                .into_iter()
                .map(|bar| ScheduledBar {
                    id: u64::from(bar.id).max(1),
                    name: Arc::from(bar.name),
                    start: bar.start,
                    end: bar.end.max(bar.start + 1),
                })
                .collect();
            if bars.is_empty()
                && let (Some(start), Some(end)) = (task.start, task.end)
            {
                bars.push(ScheduledBar {
                    id: 1,
                    name: Arc::from(task.name.clone()),
                    start,
                    end: end.max(start + 1),
                });
            }
            let max_bar = bars.iter().map(|b| b.id).max().unwrap_or(0);
            let next_bar_id = task
                .next_bar_id
                .map(u64::from)
                .unwrap_or(max_bar + 1)
                .max(max_bar + 1);
            let task_id = u64::from(task.id).max(1);
            next_task_id = next_task_id.max(task_id + 1);
            ScheduledTask {
                id: task_id,
                name: Arc::from(task.name),
                color,
                bars,
                next_bar_id,
            }
        })
        .collect();
    let mut payload = ScheduledTasks {
        title: Arc::from(title),
        tasks,
        granularity,
        view_start: grid.view_start.unwrap_or(default_start),
        view_end: grid.view_end.unwrap_or(default_end),
        next_task_id: grid
            .next_task_id
            .map(u64::from)
            .unwrap_or(next_task_id)
            .max(next_task_id),
        time_zoom: grid.time_zoom.unwrap_or(1.0),
        scroll_x: grid.scroll_x.unwrap_or(0.0),
        width: grid.size.width,
        height: grid.size.height,
        corner_radius: grid.radius.unwrap_or(ScheduledTasks::DEFAULT_CORNER_RADIUS),
        header_height: grid
            .header_height
            .unwrap_or(ScheduledTasks::DEFAULT_HEADER_HEIGHT),
        axis_header_height: ScheduledTasks::DEFAULT_AXIS_HEADER_HEIGHT,
        footer_height: grid
            .footer_height
            .unwrap_or(ScheduledTasks::DEFAULT_FOOTER_HEIGHT),
        row_height: grid
            .row_height
            .unwrap_or(ScheduledTasks::DEFAULT_ROW_HEIGHT),
        label_col_width: grid
            .label_col_width
            .unwrap_or(ScheduledTasks::DEFAULT_LABEL_COL_WIDTH),
        scrollbar_height: ScheduledTasks::DEFAULT_SCROLLBAR_HEIGHT,
        title_font_size: ScheduledTasks::DEFAULT_TITLE_FONT_SIZE,
        small_font_size: ScheduledTasks::DEFAULT_SMALL_FONT_SIZE,
    };
    payload.ensure_layout();
    let size = Vec2::new(payload.width, payload.height);
    Some((
        name,
        legacy_transform(&grid.transform, size),
        Payload::ScheduledTasks(payload),
    ))
}

fn convert_copy_files(object: serde_json::Value) -> Option<(String, Transform2D, Payload)> {
    let cf: LegacyCopyFiles = serde_json::from_value(object).ok()?;
    let label = if cf.label.trim().is_empty() {
        CopyFiles::DEFAULT_LABEL.to_string()
    } else {
        cf.label
    };
    let name = if cf.name.trim().is_empty() {
        label.clone()
    } else {
        cf.name
    };
    let from_summary_status = cf
        .from_summary_status
        .as_deref()
        .and_then(CopyFilesSummaryStatus::parse)
        .or(if cf.new_in_from_count > 0 {
            Some(CopyFilesSummaryStatus::New)
        } else if cf.modified_in_from_count > 0 {
            Some(CopyFilesSummaryStatus::Modified)
        } else {
            None
        });
    let mut payload = CopyFiles::with_label(label);
    payload.width = cf.size.width;
    payload.height = cf.size.height;
    payload.from_path = Arc::from(cf.from_path);
    payload.to_path = Arc::from(cf.to_path);
    payload.mode = CopyFilesMode::parse(&cf.mode);
    payload.from_name_column_width = cf.from_name_column_width;
    payload.modal_position = cf.modal_position.map(|p| Vec2::new(p.x, p.y));
    payload.selected_paths = cf.selected_paths.into_iter().map(Arc::from).collect();
    payload.auto_select_new = cf.auto_select_new;
    payload.background_scan_enabled = cf.background_scan_enabled;
    payload.background_scan_interval_secs = cf.background_scan_interval_secs;
    payload.from_folder_expansion_overrides = cf
        .from_folder_expansion_overrides
        .into_iter()
        .map(Arc::from)
        .collect();
    payload.to_folder_expansion_overrides = cf
        .to_folder_expansion_overrides
        .into_iter()
        .map(Arc::from)
        .collect();
    payload.from_summary_status = from_summary_status;
    payload.last_scan_at = cf.last_scan_at;
    payload.scroll_y = cf.scroll_y;
    payload.status_filter = cf
        .status_filter
        .as_deref()
        .and_then(CopyFilesNodeStatus::parse);
    payload.ensure_layout();
    let size = Vec2::new(payload.width, payload.height);
    Some((
        name,
        legacy_transform(&cf.transform, size),
        Payload::CopyFiles(payload),
    ))
}

fn convert_ascii_artboard(object: serde_json::Value) -> Option<(String, Transform2D, Payload)> {
    let ascii: LegacyAsciiArtboard = serde_json::from_value(object).ok()?;
    let w = ascii.grid_width.clamp(1, AsciiArtboard::MAX_GRID_DIM);
    let h = ascii.grid_height.clamp(1, AsciiArtboard::MAX_GRID_DIM);
    let title = if ascii.title.trim().is_empty() {
        AsciiArtboard::DEFAULT_TITLE.to_string()
    } else {
        ascii.title
    };
    let name = if ascii.name.trim().is_empty() {
        title.clone()
    } else {
        ascii.name
    };
    let cells = Arc::new(AsciiArtboard::from_content(w, h, &ascii.content));
    let payload = AsciiArtboard {
        title: Arc::from(title),
        grid_width: w,
        grid_height: h,
        cell_width: ascii.cell_width.max(1.0),
        cell_height: ascii.cell_height.max(1.0),
        cells,
        primary_char: ascii.primary_char.chars().next().unwrap_or('+'),
        secondary_char: ascii.secondary_char.chars().next().unwrap_or('.'),
        font_size: ascii
            .font_size
            .clamp(AsciiArtboard::MIN_FONT_SIZE, AsciiArtboard::MAX_FONT_SIZE),
        header_height: ascii.header_height.max(1.0),
        border_width: ascii.border_width.max(0.5),
        corner_radius: ascii.radius.max(0.0),
        theme: ascii
            .theme
            .as_deref()
            .map(DocumentTheme::parse)
            .unwrap_or(DocumentTheme::Light),
        show_grid: ascii.show_grid,
        layers: Vec::new(),
        next_layer_id: 1,
    };
    let size = payload.size();
    Some((
        name,
        legacy_transform(&ascii.transform, size),
        Payload::AsciiArtboard(payload),
    ))
}

fn convert_comic_node(node: LegacyComicNode, image_assets: &HashMap<u32, AssetId>) -> ComicNode {
    match node {
        LegacyComicNode::Leaf {
            id,
            content_ids,
            content_offset,
            content_scale,
        } => {
            let image_asset = content_ids
                .first()
                .and_then(|img_id| image_assets.get(img_id).copied());
            ComicNode::Leaf {
                id,
                fill: None,
                image_asset,
                content_offset: (content_offset[0], content_offset[1]),
                content_scale: content_scale.clamp(1.0, 8.0),
            }
        }
        LegacyComicNode::Cut {
            id,
            vertical,
            angle,
            t,
            left,
            right,
        } => ComicNode::Cut {
            id,
            vertical,
            angle_deg: angle.clamp(-45.0, 45.0),
            t: t.clamp(0.05, 0.95),
            left: Box::new(convert_comic_node(*left, image_assets)),
            right: Box::new(convert_comic_node(*right, image_assets)),
        },
    }
}

fn convert_comic_grid(
    object: serde_json::Value,
    image_assets: &HashMap<u32, AssetId>,
) -> Option<(String, Transform2D, Payload)> {
    let grid: LegacyComicGrid = serde_json::from_value(object).ok()?;
    let root = convert_comic_node(grid.root, image_assets);
    let max_id = root.max_node_id();
    let payload = ComicGrid {
        width: grid.size.width.max(ComicGrid::MIN_SIZE),
        height: grid.size.height.max(ComicGrid::MIN_SIZE),
        gap: grid.gap.clamp(0.0, ComicGrid::MAX_GAP),
        fill: grid.fill.into(),
        stroke: grid.stroke.into(),
        border_width: grid.border_width.clamp(0.0, ComicGrid::MAX_BORDER_WIDTH),
        corner_radius: grid.radius.clamp(0.0, ComicGrid::MAX_CORNER_RADIUS),
        root,
        next_node_id: grid.next_node_id.max(max_id + 1),
    };
    let size = payload.size();
    let name = if grid.name.trim().is_empty() {
        "Comic Grid".to_string()
    } else {
        grid.name
    };
    Some((
        name,
        legacy_transform(&grid.transform, size),
        Payload::ComicGrid(payload),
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
    meta: Option<LegacyMeta>,
    #[serde(default)]
    canvas: Option<LegacyCanvas>,
    #[serde(default)]
    editor: Option<LegacyEditor>,
    #[serde(default)]
    objects: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct LegacyMeta {
    #[serde(default)]
    saved_at_unix: u64,
    #[serde(default)]
    app_name: String,
    #[serde(default)]
    app_version: String,
}

#[derive(Deserialize)]
struct LegacyCanvas {
    zoom: f32,
    pan: LegacyVec2,
}

#[derive(Deserialize)]
struct LegacyEditor {
    #[serde(default)]
    selected_object_ids: Vec<u32>,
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
struct LegacyPipState {
    position: LegacyVec2,
    scale: f32,
    opacity: f32,
    #[serde(default)]
    locked: bool,
}

#[derive(Deserialize)]
struct LegacyImage {
    name: String,
    transform: LegacyTransform,
    asset_path: String,
    size: LegacySize,
    #[serde(default)]
    pip_state: Option<LegacyPipState>,
    #[serde(default)]
    url: Option<String>,
}

#[derive(Deserialize)]
struct LegacySvg {
    name: String,
    transform: LegacyTransform,
    asset_path: String,
    size: LegacySize,
    color: LegacyRgba,
    #[serde(default)]
    preserve_colors: bool,
    #[serde(default)]
    url: Option<String>,
}

#[derive(Deserialize)]
struct LegacyFrame {
    name: String,
    transform: LegacyTransform,
    size: LegacySize,
    #[serde(default)]
    fill: Option<LegacyRgba>,
    #[serde(default)]
    stroke: Option<LegacyRgba>,
    #[serde(default)]
    border_width: Option<f32>,
    #[serde(default)]
    radius: Option<f32>,
}

#[derive(Deserialize)]
struct LegacyRectangle {
    name: String,
    transform: LegacyTransform,
    size: LegacySize,
    #[serde(default)]
    fill: Option<LegacyRgba>,
    #[serde(default)]
    stroke: Option<LegacyRgba>,
    #[serde(default)]
    border_width: Option<f32>,
    #[serde(default)]
    border_dashed: bool,
    #[serde(default = "default_dash")]
    border_dash_length: f32,
    #[serde(default = "default_dash")]
    border_dash_gap: f32,
    #[serde(default)]
    radius: f32,
    #[serde(default)]
    url: Option<String>,
}

#[derive(Deserialize)]
struct LegacyEllipse {
    name: String,
    transform: LegacyTransform,
    radius: f32,
    #[serde(default)]
    fill: Option<LegacyRgba>,
    #[serde(default)]
    stroke: Option<LegacyRgba>,
    #[serde(default)]
    border_width: Option<f32>,
    #[serde(default)]
    border_dashed: bool,
    #[serde(default = "default_dash")]
    border_dash_length: f32,
    #[serde(default = "default_dash")]
    border_dash_gap: f32,
    #[serde(default)]
    url: Option<String>,
}

#[derive(Deserialize)]
struct LegacyPolygon {
    name: String,
    transform: LegacyTransform,
    sides: u32,
    size: LegacySize,
    #[serde(default)]
    fill: Option<LegacyRgba>,
    #[serde(default)]
    stroke: Option<LegacyRgba>,
    #[serde(default)]
    border_width: Option<f32>,
    #[serde(default)]
    border_dashed: bool,
    #[serde(default = "default_dash")]
    border_dash_length: f32,
    #[serde(default = "default_dash")]
    border_dash_gap: f32,
    #[serde(default)]
    radius: f32,
    #[serde(default)]
    url: Option<String>,
}

#[derive(Deserialize)]
struct LegacyBezierPoint {
    anchor: LegacyVec2,
    #[serde(default)]
    handle_in: Option<LegacyVec2>,
    #[serde(default)]
    handle_out: Option<LegacyVec2>,
}

#[derive(Deserialize)]
struct LegacyPath {
    name: String,
    transform: LegacyTransform,
    closed: bool,
    size: LegacySize,
    #[serde(default)]
    fill: Option<LegacyRgba>,
    #[serde(default)]
    stroke: Option<LegacyRgba>,
    #[serde(default)]
    border_width: Option<f32>,
    #[serde(default)]
    border_dashed: bool,
    #[serde(default = "default_dash")]
    border_dash_length: f32,
    #[serde(default = "default_dash")]
    border_dash_gap: f32,
    points: Vec<LegacyBezierPoint>,
    #[serde(default)]
    url: Option<String>,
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
    #[serde(default)]
    url: Option<String>,
}

fn default_dash() -> f32 {
    6.0
}

#[derive(Deserialize)]
struct LegacyDrawStroke {
    points: Vec<LegacyVec2>,
    color: LegacyRgba,
    width: f32,
    #[serde(default)]
    dashed: bool,
    #[serde(default = "default_dash")]
    dash_length: f32,
    #[serde(default = "default_dash")]
    dash_gap: f32,
}

#[derive(Deserialize)]
struct LegacyDraw {
    name: String,
    transform: LegacyTransform,
    size: LegacySize,
    default_stroke: LegacyRgba,
    default_width: f32,
    #[serde(default)]
    default_dashed: bool,
    #[serde(default = "default_dash")]
    default_dash_length: f32,
    #[serde(default = "default_dash")]
    default_dash_gap: f32,
    strokes: Vec<LegacyDrawStroke>,
}

#[derive(Deserialize)]
struct LegacyLine {
    name: String,
    transform: LegacyTransform,
    from: LegacyVec2,
    to: LegacyVec2,
    #[serde(default)]
    stroke: Option<LegacyRgba>,
    #[serde(default)]
    stroke_width: Option<f32>,
    #[serde(default)]
    stroke_dashed: Option<bool>,
    #[serde(default)]
    stroke_dash_length: Option<f32>,
    #[serde(default)]
    stroke_dash_gap: Option<f32>,
    #[serde(default)]
    arrow_start: Option<bool>,
    #[serde(default)]
    arrow_end: Option<bool>,
    #[serde(default)]
    arrow_size_ratio: Option<f32>,
}

#[derive(Deserialize)]
struct LegacyCodeBlock {
    name: String,
    transform: LegacyTransform,
    #[serde(default)]
    filename: Option<String>,
    #[serde(default)]
    asset_path: Option<String>,
    #[serde(default)]
    language: String,
    #[serde(default)]
    theme: Option<String>,
    #[serde(default)]
    font_family: Option<String>,
    #[serde(default)]
    code: String,
    size: LegacySize,
    #[serde(default)]
    font_size: Option<f32>,
    #[serde(default)]
    line_height: Option<f32>,
    #[serde(default)]
    padding: Option<f32>,
    #[serde(default)]
    fill: Option<LegacyRgba>,
    #[serde(default)]
    stroke: Option<LegacyRgba>,
    #[serde(default)]
    radius: Option<f32>,
}

#[derive(Deserialize)]
struct LegacyMarkdown {
    name: String,
    transform: LegacyTransform,
    #[serde(default)]
    filename: Option<String>,
    #[serde(default)]
    asset_path: Option<String>,
    #[serde(default)]
    markdown: String,
    size: LegacySize,
    #[serde(default)]
    theme: Option<String>,
    #[serde(default)]
    font_family: Option<String>,
    #[serde(default)]
    preview: Option<bool>,
    #[serde(default)]
    font_size: Option<f32>,
    #[serde(default)]
    line_height: Option<f32>,
    #[serde(default)]
    padding: Option<f32>,
    #[serde(default)]
    fill: Option<LegacyRgba>,
    #[serde(default)]
    stroke: Option<LegacyRgba>,
    #[serde(default)]
    radius: Option<f32>,
    #[serde(default)]
    text_color: Option<LegacyRgba>,
    #[serde(default)]
    muted_color: Option<LegacyRgba>,
    #[serde(default)]
    accent_color: Option<LegacyRgba>,
}

#[derive(Deserialize)]
struct LegacyBookmark {
    name: String,
    transform: LegacyTransform,
    label: String,
    size: LegacySize,
    #[serde(default)]
    font_size: Option<f32>,
    #[serde(default)]
    line_height: Option<f32>,
    #[serde(default)]
    padding: Option<f32>,
    #[serde(default)]
    fill: Option<LegacyRgba>,
    #[serde(default)]
    stroke: Option<LegacyRgba>,
    #[serde(default)]
    radius: Option<f32>,
    #[serde(default)]
    text_color: Option<LegacyRgba>,
}

#[derive(Deserialize)]
struct LegacyEmbeddedTodoTask {
    label: String,
    #[serde(default)]
    detail: Option<String>,
    #[serde(default)]
    completed: bool,
    #[serde(default)]
    expanded: bool,
}

#[derive(Deserialize)]
struct LegacyTodoList {
    name: String,
    transform: LegacyTransform,
    size: LegacySize,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    task_ids: Vec<u32>,
    #[serde(default)]
    tasks: Vec<LegacyEmbeddedTodoTask>,
    #[serde(default)]
    radius: Option<f32>,
    #[serde(default)]
    padding: Option<f32>,
    #[serde(default)]
    row_gap: Option<f32>,
    #[serde(default)]
    header_height: Option<f32>,
    #[serde(default)]
    footer_height: Option<f32>,
}

#[derive(Deserialize)]
struct LegacyTodoTask {
    list_id: u32,
    label: String,
    #[serde(default)]
    detail: Option<String>,
    #[serde(default)]
    completed: bool,
    #[serde(default)]
    expanded: bool,
    #[serde(default)]
    radius: Option<f32>,
    #[serde(default)]
    font_size: Option<f32>,
    #[serde(default)]
    line_height: Option<f32>,
}

#[derive(Deserialize)]
struct LegacyScheduledBar {
    id: u32,
    name: String,
    start: i64,
    end: i64,
}

#[derive(Deserialize)]
struct LegacyScheduledTask {
    id: u32,
    name: String,
    #[serde(default)]
    color: Option<LegacyRgba>,
    #[serde(default)]
    bars: Vec<LegacyScheduledBar>,
    #[serde(default)]
    next_bar_id: Option<u32>,
    #[serde(default)]
    start: Option<i64>,
    #[serde(default)]
    end: Option<i64>,
}

#[derive(Deserialize)]
struct LegacyScheduledTasks {
    name: String,
    transform: LegacyTransform,
    size: LegacySize,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    tasks: Vec<LegacyScheduledTask>,
    #[serde(default)]
    granularity: Option<String>,
    #[serde(default)]
    view_start: Option<i64>,
    #[serde(default)]
    view_end: Option<i64>,
    #[serde(default)]
    next_task_id: Option<u32>,
    #[serde(default)]
    time_zoom: Option<f32>,
    #[serde(default)]
    scroll_x: Option<f32>,
    #[serde(default)]
    radius: Option<f32>,
    #[serde(default)]
    header_height: Option<f32>,
    #[serde(default)]
    footer_height: Option<f32>,
    #[serde(default)]
    row_height: Option<f32>,
    #[serde(default)]
    label_col_width: Option<f32>,
}

fn default_legacy_copy_files_mode() -> String {
    "modified".to_string()
}

fn default_legacy_copy_files_name_col_width() -> f32 {
    CopyFiles::DEFAULT_NAME_COL_WIDTH
}

fn default_legacy_copy_files_bg_interval() -> u32 {
    CopyFiles::BG_SCAN_DEFAULT_INTERVAL_SECS
}

#[derive(Deserialize)]
struct LegacyCopyFiles {
    #[serde(default)]
    name: String,
    transform: LegacyTransform,
    size: LegacySize,
    #[serde(default)]
    label: String,
    #[serde(default)]
    from_path: String,
    #[serde(default)]
    to_path: String,
    #[serde(default = "default_legacy_copy_files_mode")]
    mode: String,
    #[serde(default = "default_legacy_copy_files_name_col_width")]
    from_name_column_width: f32,
    #[serde(default)]
    modal_position: Option<LegacyVec2>,
    #[serde(default)]
    #[allow(dead_code)]
    modal_size: Option<LegacySize>,
    #[serde(default)]
    selected_paths: Vec<String>,
    #[serde(default)]
    auto_select_new: bool,
    #[serde(default)]
    background_scan_enabled: bool,
    #[serde(default = "default_legacy_copy_files_bg_interval")]
    background_scan_interval_secs: u32,
    #[serde(default)]
    #[allow(dead_code)]
    deselected_paths: Vec<String>,
    #[serde(default)]
    from_folder_expansion_overrides: Vec<String>,
    #[serde(default)]
    to_folder_expansion_overrides: Vec<String>,
    #[serde(default)]
    new_in_from_count: u32,
    #[serde(default)]
    modified_in_from_count: u32,
    #[serde(default)]
    from_summary_status: Option<String>,
    #[serde(default)]
    last_scan_at: Option<u64>,
    #[serde(default)]
    scroll_y: f32,
    #[serde(default)]
    status_filter: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    pip_state: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct LegacyAsciiArtboard {
    #[serde(default)]
    name: String,
    transform: LegacyTransform,
    #[serde(default)]
    title: String,
    grid_width: usize,
    grid_height: usize,
    #[serde(default = "default_ascii_cell_w")]
    cell_width: f32,
    #[serde(default = "default_ascii_cell_h")]
    cell_height: f32,
    #[serde(default)]
    content: String,
    #[serde(default)]
    primary_char: String,
    #[serde(default)]
    secondary_char: String,
    #[serde(default = "default_ascii_border")]
    border_width: f32,
    #[serde(default)]
    radius: f32,
    #[serde(default = "default_ascii_header")]
    header_height: f32,
    #[serde(default = "default_ascii_font_size")]
    font_size: f32,
    #[serde(default)]
    theme: Option<String>,
    #[serde(default = "default_true")]
    show_grid: bool,
}

fn default_ascii_cell_w() -> f32 {
    AsciiArtboard::DEFAULT_CELL_W
}
fn default_ascii_cell_h() -> f32 {
    AsciiArtboard::DEFAULT_CELL_H
}
fn default_ascii_border() -> f32 {
    AsciiArtboard::DEFAULT_BORDER_WIDTH
}
fn default_ascii_header() -> f32 {
    AsciiArtboard::DEFAULT_HEADER_HEIGHT
}
fn default_ascii_font_size() -> f32 {
    AsciiArtboard::DEFAULT_FONT_SIZE
}
fn default_true() -> bool {
    true
}

#[derive(Deserialize)]
struct LegacyComicGrid {
    #[serde(default)]
    name: String,
    transform: LegacyTransform,
    size: LegacySize,
    gap: f32,
    fill: LegacyRgba,
    stroke: LegacyRgba,
    border_width: f32,
    #[serde(default)]
    radius: f32,
    root: LegacyComicNode,
    #[serde(default)]
    next_node_id: u32,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum LegacyComicNode {
    Leaf {
        id: u32,
        #[serde(default)]
        content_ids: Vec<u32>,
        #[serde(default)]
        content_offset: [f32; 2],
        #[serde(default = "default_comic_content_scale")]
        content_scale: f32,
    },
    Cut {
        id: u32,
        vertical: bool,
        angle: f32,
        t: f32,
        left: Box<LegacyComicNode>,
        right: Box<LegacyComicNode>,
    },
}

fn default_comic_content_scale() -> f32 {
    1.0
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
                assert!(path.primary_closed());
                assert!((path.corner_radius - 3.0).abs() < 1e-4);
                assert!(path.resolved_points(Vec2::new(1.0, 1.0)).len() > 4);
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
            Some(Payload::Path(path)) => assert_eq!(path.primary_points().len(), 4),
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
    fn imports_legacy_draw_with_strokes_and_bounds() {
        let draw_json = format!(
            r#"{{
  "kind": "draw",
  "id": 8,
  "name": "Draw",
  {},
  "size": {{ "width": 20.0, "height": 10.0 }},
  "default_stroke": {{ "r": 0.1, "g": 0.2, "b": 0.3, "a": 1.0 }},
  "default_width": 3.0,
  "default_dashed": true,
  "default_dash_length": 7.0,
  "default_dash_gap": 4.0,
  "strokes": [
    {{
      "points": [{{ "x": 2.0, "y": 2.0 }}, {{ "x": 18.0, "y": 8.0 }}],
      "color": {{ "r": 0.1, "g": 0.2, "b": 0.3, "a": 1.0 }},
      "width": 3.0,
      "dashed": true,
      "dash_length": 7.0,
      "dash_gap": 4.0
    }}
  ]
}}"#,
            transform(100.0, 50.0, 0.0, 2.0, 1.0)
        );
        let objects = r#"{ "id": 8, "kind": "draw", "path": "objects/draw/8.json" }"#;
        let manifest = manifest(objects);
        let pkg = package(&[
            ("document.json", manifest.as_bytes()),
            ("objects/draw/8.json", draw_json.as_bytes()),
        ]);
        let import = load_legacy_v4(&pkg).unwrap();
        assert!(import.skipped.is_empty());
        let id = ObjectId::from_parts(8, 1).unwrap();
        close(
            import.document.world_aabb(id).unwrap(),
            Vec2::new(100.0, 50.0),
            Vec2::new(140.0, 60.0),
        );
        let Payload::Draw(draw) = import.document.object_payload(id).unwrap() else {
            panic!("expected draw payload");
        };
        assert_eq!(draw.strokes.len(), 1);
        assert!(draw.default_dashed);
        assert!((draw.default_dash_length - 7.0).abs() < 1e-4);
    }

    #[test]
    fn imports_legacy_line_and_arrow_with_bounds() {
        let line_json = format!(
            r#"{{
  "kind": "line",
  "id": 9,
  "name": "Line",
  {},
  "from": {{ "x": 0.0, "y": 20.0 }},
  "to": {{ "x": 40.0, "y": 0.0 }},
  "stroke": {{ "r": 0.8, "g": 0.1, "b": 0.2, "a": 1.0 }},
  "stroke_width": 3.0,
  "stroke_dashed": true,
  "stroke_dash_length": 10.0,
  "stroke_dash_gap": 5.0,
  "arrow_start": false,
  "arrow_end": true,
  "arrow_size_ratio": 7.5
}}"#,
            transform(100.0, 50.0, 0.0, 1.0, 1.0)
        );
        let objects = r#"{ "id": 9, "kind": "line", "path": "objects/line/9.json" }"#;
        let manifest = manifest(objects);
        let pkg = package(&[
            ("document.json", manifest.as_bytes()),
            ("objects/line/9.json", line_json.as_bytes()),
        ]);
        let import = load_legacy_v4(&pkg).unwrap();
        assert!(import.skipped.is_empty());
        let id = ObjectId::from_parts(9, 1).unwrap();
        close(
            import.document.world_aabb(id).unwrap(),
            Vec2::new(100.0, 50.0),
            Vec2::new(140.0, 70.0),
        );
        let Payload::Line(line) = import.document.object_payload(id).unwrap() else {
            panic!("expected line payload");
        };
        assert!(!line.arrow_start);
        assert!(line.arrow_end);
        assert!((line.arrow_size_ratio - 7.5).abs() < 1e-4);
        assert!(line.stroke_dashed);
        assert!((line.stroke_dash_length - 10.0).abs() < 1e-4);
    }

    #[test]
    fn imports_legacy_code_and_markdown_inline_and_from_asset_path() {
        let code_json = format!(
            r#"{{
  "kind": "code",
  "id": 10,
  "name": "Code",
  {},
  "filename": "hello.rs",
  "asset_path": "assets/hello.rs",
  "language": "rust",
  "theme": "light",
  "size": {{ "width": 320.0, "height": 200.0 }},
  "font_size": 13.0,
  "line_height": 20.0,
  "padding": 10.0,
  "radius": 6.0
}}"#,
            transform(10.0, 20.0, 0.0, 1.0, 1.0)
        );
        let md_json = format!(
            r##"{{
  "kind": "markdown",
  "id": 11,
  "name": "Markdown",
  {},
  "markdown": "# Inline Note",
  "theme": "dark",
  "preview": false,
  "size": {{ "width": 360.0, "height": 240.0 }}
}}"##,
            transform(400.0, 20.0, 0.0, 1.0, 1.0)
        );
        let objects = r#"
    { "id": 10, "kind": "code", "path": "objects/code/10.json" },
    { "id": 11, "kind": "markdown", "path": "objects/markdown/11.json" }"#;
        let manifest = manifest(objects);
        let pkg = package(&[
            ("document.json", manifest.as_bytes()),
            ("objects/code/10.json", code_json.as_bytes()),
            ("objects/markdown/11.json", md_json.as_bytes()),
            ("assets/hello.rs", b"fn main() {}"),
        ]);
        let import = load_legacy_v4(&pkg).unwrap();
        assert!(import.skipped.is_empty());

        let code_id = ObjectId::from_parts(10, 1).unwrap();
        let Payload::CodeBlock(cb) = import.document.object_payload(code_id).unwrap() else {
            panic!("expected code block");
        };
        assert_eq!(cb.code.as_ref(), "fn main() {}");
        assert_eq!(cb.filename.as_ref(), "hello.rs");
        assert_eq!(cb.language.as_ref(), "rust");
        assert_eq!(cb.theme, DocumentTheme::Light);

        let md_id = ObjectId::from_parts(11, 1).unwrap();
        let Payload::Markdown(md) = import.document.object_payload(md_id).unwrap() else {
            panic!("expected markdown");
        };
        assert_eq!(md.markdown.as_ref(), "# Inline Note");
        assert_eq!(md.filename.as_ref(), "markdown-11.md");
        assert!(!md.preview);
        assert_eq!(md.theme, DocumentTheme::Dark);
    }

    #[test]
    fn imports_legacy_bookmark_with_defaults_and_bounds() {
        let bm_json = format!(
            r#"{{
  "kind": "bookmark",
  "id": 12,
  "name": "Bookmark",
  {},
  "label": "Hero Section",
  "size": {{ "width": 110.0, "height": 32.0 }},
  "fill": {{ "r": 0.9, "g": 0.15, "b": 0.16, "a": 1.0 }},
  "radius": 8.0
}}"#,
            transform(50.0, -30.0, 0.0, 1.0, 1.0)
        );
        let objects = r#"{ "id": 12, "kind": "bookmark", "path": "objects/bookmark/12.json" }"#;
        let manifest = manifest(objects);
        let pkg = package(&[
            ("document.json", manifest.as_bytes()),
            ("objects/bookmark/12.json", bm_json.as_bytes()),
        ]);
        let import = load_legacy_v4(&pkg).unwrap();
        assert!(import.skipped.is_empty());
        let id = ObjectId::from_parts(12, 1).unwrap();
        close(
            import.document.world_aabb(id).unwrap(),
            Vec2::new(50.0, -30.0),
            Vec2::new(160.0, 2.0),
        );
        let Payload::Bookmark(bm) = import.document.object_payload(id).unwrap() else {
            panic!("expected bookmark");
        };
        assert_eq!(bm.label.as_ref(), "Hero Section");
        assert_eq!(bm.font_size, Bookmark::DEFAULT_FONT_SIZE);
        assert_eq!(bm.line_height, Bookmark::DEFAULT_LINE_HEIGHT);
        assert_eq!(bm.padding, Bookmark::DEFAULT_PADDING);
        assert_eq!(bm.corner_radius, 8.0);
        assert_eq!(bm.text_color, Bookmark::DEFAULT_TEXT_COLOR);
    }

    #[test]
    fn imports_legacy_todo_list_separate_and_embedded_tasks() {
        let task1_json = format!(
            r#"{{
  "kind": "todotask",
  "id": 21,
  "name": "Todo Task",
  {},
  "size": {{ "width": 304.0, "height": 36.0 }},
  "list_id": 20,
  "label": "Design UI",
  "detail": "Add details…",
  "completed": true,
  "expanded": false
}}"#,
            transform(18.0, 68.0, 0.0, 1.0, 1.0)
        );
        let task2_json = format!(
            r#"{{
  "kind": "todotask",
  "id": 22,
  "name": "Todo Task",
  {},
  "size": {{ "width": 304.0, "height": 92.0 }},
  "list_id": 20,
  "label": "Write tests",
  "detail": "Check legacy v4 import",
  "completed": false,
  "expanded": true
}}"#,
            transform(18.0, 112.0, 0.0, 1.0, 1.0)
        );
        let list_json = format!(
            r#"{{
  "kind": "todolist",
  "id": 20,
  "name": "Sprint List",
  {},
  "size": {{ "width": 320.0, "height": 232.0 }},
  "title": "Sprint List",
  "task_ids": [21, 22]
}}"#,
            transform(10.0, 20.0, 0.0, 1.0, 1.0)
        );
        let pointer_json = format!(
            r#"{{
  "kind": "todotaskpointer",
  "id": 23,
  "name": "Todo Task Pointer",
  {},
  "task_id": 21
}}"#,
            transform(0.0, 0.0, 0.0, 1.0, 1.0)
        );
        let embedded_json = format!(
            r#"{{
  "kind": "todolist",
  "id": 30,
  "name": "Old List",
  {},
  "size": {{ "width": 320.0, "height": 140.0 }},
  "tasks": [
    {{ "label": "Legacy item", "detail": "Note", "completed": false, "expanded": true }}
  ]
}}"#,
            transform(400.0, 20.0, 0.0, 1.0, 1.0)
        );
        let objects = [
            r#"{ "id": 21, "kind": "todotask", "path": "objects/todotask/21.json" }"#,
            r#"{ "id": 20, "kind": "todolist", "path": "objects/todolist/20.json" }"#,
            r#"{ "id": 22, "kind": "todotask", "path": "objects/todotask/22.json" }"#,
            r#"{ "id": 23, "kind": "todotaskpointer", "path": "objects/todotaskpointer/23.json" }"#,
            r#"{ "id": 30, "kind": "todolist", "path": "objects/todolist/30.json" }"#,
        ]
        .join(", ");
        let manifest = manifest(&objects);
        let pkg = package(&[
            ("document.json", manifest.as_bytes()),
            ("objects/todotask/21.json", task1_json.as_bytes()),
            ("objects/todolist/20.json", list_json.as_bytes()),
            ("objects/todotask/22.json", task2_json.as_bytes()),
            ("objects/todotaskpointer/23.json", pointer_json.as_bytes()),
            ("objects/todolist/30.json", embedded_json.as_bytes()),
        ]);
        let import = load_legacy_v4(&pkg).unwrap();
        assert!(import.skipped.is_empty());

        let id20 = ObjectId::from_parts(20, 1).unwrap();
        let Payload::TodoList(list20) = import.document.object_payload(id20).unwrap() else {
            panic!("expected todo list 20");
        };
        assert_eq!(list20.title.as_ref(), "Sprint List");
        assert_eq!(list20.tasks.len(), 2);
        assert_eq!(list20.tasks[0].label.as_ref(), "Design UI");
        assert_eq!(list20.tasks[0].detail.as_ref(), "");
        assert!(list20.tasks[0].completed);
        assert_eq!(list20.tasks[1].label.as_ref(), "Write tests");
        assert_eq!(list20.tasks[1].detail.as_ref(), "Check legacy v4 import");
        assert!(list20.tasks[1].expanded);

        let id30 = ObjectId::from_parts(30, 1).unwrap();
        let Payload::TodoList(list30) = import.document.object_payload(id30).unwrap() else {
            panic!("expected todo list 30");
        };
        assert_eq!(list30.title.as_ref(), "Old List");
        assert_eq!(list30.tasks.len(), 1);
        assert_eq!(list30.tasks[0].label.as_ref(), "Legacy item");
        assert!(list30.height >= list30.needed_height());
    }

    #[test]
    fn imports_legacy_scheduled_tasks_with_bars_and_single_bar_migration() {
        let sched_json = format!(
            r#"{{
  "kind": "scheduledtasks",
  "id": 40,
  "name": "Roadmap",
  "title": "Q4 Plan",
  {},
  "size": {{ "width": 640.0, "height": 200.0 }},
  "granularity": "week",
  "view_start": 1700000000,
  "view_end": 1704838400,
  "next_task_id": 3,
  "time_zoom": 1.2,
  "scroll_x": 12.0,
  "tasks": [
    {{
      "id": 1,
      "name": "Backend",
      "color": {{ "r": 0.2, "g": 0.5, "b": 0.9, "a": 1.0 }},
      "bars": [
        {{ "id": 1, "name": "API", "start": 1700000000, "end": 1700604800 }}
      ],
      "next_bar_id": 2
    }},
    {{
      "id": 2,
      "name": "Legacy Single",
      "start": 1700604800,
      "end": 1701209600
    }}
  ]
}}"#,
            transform(10.0, 20.0, 0.0, 1.0, 1.0)
        );
        let objects =
            r#"{ "id": 40, "kind": "scheduledtasks", "path": "objects/scheduledtasks/40.json" }"#;
        let manifest = manifest(objects);
        let pkg = package(&[
            ("document.json", manifest.as_bytes()),
            ("objects/scheduledtasks/40.json", sched_json.as_bytes()),
        ]);
        let import = load_legacy_v4(&pkg).unwrap();
        assert!(import.skipped.is_empty());

        let id40 = ObjectId::from_parts(40, 1).unwrap();
        let Payload::ScheduledTasks(grid) = import.document.object_payload(id40).unwrap() else {
            panic!("expected scheduled tasks 40");
        };
        assert_eq!(grid.title.as_ref(), "Q4 Plan");
        assert_eq!(grid.granularity, TimeGranularity::Week);
        assert_eq!(grid.tasks.len(), 2);
        assert_eq!(grid.tasks[0].bars[0].name.as_ref(), "API");
        assert_eq!(grid.tasks[1].bars.len(), 1);
        assert_eq!(grid.tasks[1].bars[0].name.as_ref(), "Legacy Single");
        assert_eq!(grid.tasks[1].bars[0].start, 1700604800);
    }

    #[test]
    fn imports_legacy_copy_files_widget_preserving_config_and_fallback_summary() {
        let cf_json = format!(
            r#"{{
  "kind": "copyfiles",
  "id": 45,
  "name": "Sync Assets",
  "label": "Sync Assets",
  {},
  "size": {{ "width": 280.0, "height": 200.0 }},
  "from_path": "C:/src",
  "to_path": "D:/dst",
  "mode": "new_only",
  "from_name_column_width": 250.0,
  "modal_position": {{ "x": 120.0, "y": 80.0 }},
  "modal_size": {{ "width": 900.0, "height": 500.0 }},
  "selected_paths": ["a.txt", "sub/b.txt"],
  "auto_select_new": true,
  "background_scan_enabled": true,
  "background_scan_interval_secs": 30,
  "deselected_paths": ["old.txt"],
  "from_folder_expansion_overrides": ["sub"],
  "to_folder_expansion_overrides": ["dst_sub"],
  "new_in_from_count": 0,
  "modified_in_from_count": 3,
  "last_scan_at": 1700000100,
  "scroll_y": 18.5,
  "status_filter": "modified"
}}"#,
            transform(15.0, 25.0, 0.0, 1.0, 1.0)
        );
        let objects = r#"{ "id": 45, "kind": "copyfiles", "path": "objects/copyfiles/45.json" }"#;
        let manifest = manifest(objects);
        let pkg = package(&[
            ("document.json", manifest.as_bytes()),
            ("objects/copyfiles/45.json", cf_json.as_bytes()),
        ]);
        let import = load_legacy_v4(&pkg).unwrap();
        assert!(import.skipped.is_empty());

        let id45 = ObjectId::from_parts(45, 1).unwrap();
        let Payload::CopyFiles(cf) = import.document.object_payload(id45).unwrap() else {
            panic!("expected copy files 45");
        };
        assert_eq!(cf.label.as_ref(), "Sync Assets");
        assert_eq!(cf.from_path.as_ref(), "C:/src");
        assert_eq!(cf.to_path.as_ref(), "D:/dst");
        assert_eq!(cf.mode, CopyFilesMode::NewOnly);
        assert_eq!(cf.from_name_column_width, 250.0);
        assert_eq!(cf.modal_position, Some(Vec2::new(120.0, 80.0)));
        assert_eq!(cf.selected_paths.len(), 2);
        assert!(cf.auto_select_new);
        assert!(cf.background_scan_enabled);
        assert_eq!(cf.background_scan_interval_secs, 30);
        assert_eq!(cf.from_folder_expansion_overrides.len(), 1);
        assert_eq!(cf.to_folder_expansion_overrides.len(), 1);
        assert_eq!(
            cf.from_summary_status,
            Some(CopyFilesSummaryStatus::Modified)
        );
        assert_eq!(cf.last_scan_at, Some(1700000100));
        assert_eq!(cf.scroll_y, 18.5);
        assert_eq!(cf.status_filter, Some(CopyFilesNodeStatus::Modified));
    }

    #[test]
    fn imports_legacy_ascii_artboard_preserving_grid_and_theme() {
        let mut content = vec![' '; 10 * 5];
        content[0] = '┌';
        content[1] = '─';
        content[2] = '┐';
        let content_str: String = content.into_iter().collect();
        let ascii_json = format!(
            r#"{{
  "kind": "asciiartboard",
  "id": 50,
  "name": "Ascii Artboard",
  "title": "Architecture",
  {},
  "size": {{ "width": 102.0, "height": 119.0 }},
  "grid_width": 10,
  "grid_height": 5,
  "cell_width": 10.0,
  "cell_height": 17.0,
  "content": "{content_str}",
  "primary_char": "*",
  "secondary_char": ".",
  "border_width": 1.0,
  "radius": 8.0,
  "header_height": 32.0,
  "font_size": 17.0,
  "theme": "dark",
  "show_grid": false
}}"#,
            transform(20.0, 30.0, 0.0, 1.0, 1.0)
        );
        let objects =
            r#"{ "id": 50, "kind": "asciiartboard", "path": "objects/asciiartboard/50.json" }"#;
        let manifest = manifest(objects);
        let pkg = package(&[
            ("document.json", manifest.as_bytes()),
            ("objects/asciiartboard/50.json", ascii_json.as_bytes()),
        ]);
        let import = load_legacy_v4(&pkg).unwrap();
        assert!(import.skipped.is_empty());

        let id50 = ObjectId::from_parts(50, 1).unwrap();
        let Payload::AsciiArtboard(ascii) = import.document.object_payload(id50).unwrap() else {
            panic!("expected ascii artboard 50");
        };
        assert_eq!(ascii.title.as_ref(), "Architecture");
        assert_eq!(ascii.grid_width, 10);
        assert_eq!(ascii.grid_height, 5);
        assert_eq!(ascii.char_at(0, 0), '┌');
        assert_eq!(ascii.char_at(1, 0), '─');
        assert_eq!(ascii.char_at(2, 0), '┐');
        assert_eq!(ascii.primary_char, '*');
        assert_eq!(ascii.theme, DocumentTheme::Dark);
        assert!(!ascii.show_grid);
    }

    #[test]
    fn imports_legacy_comic_grid_and_resolves_panel_image_asset() {
        let img_bytes = b"legacy-panel-png-bytes";
        let expected_asset = crate::content_digest(img_bytes);
        let img_json = format!(
            r#"{{
  "kind": "image",
  "id": 10,
  "name": "Panel Source",
  {},
  "asset_path": "assets/panel.png",
  "size": {{ "width": 200.0, "height": 150.0 }}
}}"#,
            transform(0.0, 0.0, 0.0, 1.0, 1.0)
        );
        let comic_json = format!(
            r#"{{
  "kind": "comic_grid",
  "id": 20,
  "name": "Page 1",
  {},
  "size": {{ "width": 480.0, "height": 640.0 }},
  "gap": 10.0,
  "fill": {{ "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 }},
  "stroke": {{ "r": 0.1, "g": 0.1, "b": 0.1, "a": 1.0 }},
  "border_width": 4.0,
  "radius": 6.0,
  "next_node_id": 4,
  "root": {{
    "type": "cut",
    "id": 1,
    "vertical": false,
    "angle": 8.0,
    "t": 0.45,
    "left": {{
      "type": "leaf",
      "id": 2,
      "content_ids": [10],
      "content_offset": [5.0, -3.0],
      "content_scale": 1.5
    }},
    "right": {{
      "type": "leaf",
      "id": 3,
      "content_ids": []
    }}
  }}
}}"#,
            transform(100.0, 50.0, 15.0, 1.0, 1.0)
        );
        let objects = r#"{ "id": 20, "kind": "comic_grid", "path": "objects/comic_grid/20.json" }, { "id": 10, "kind": "image", "path": "objects/image/10.json" }"#;
        let manifest = manifest(objects);
        let pkg = package(&[
            ("document.json", manifest.as_bytes()),
            ("assets/panel.png", img_bytes),
            ("objects/image/10.json", img_json.as_bytes()),
            ("objects/comic_grid/20.json", comic_json.as_bytes()),
        ]);
        let import = load_legacy_v4(&pkg).unwrap();
        assert!(import.skipped.is_empty());
        let id20 = ObjectId::from_parts(20, 1).unwrap();
        let Payload::ComicGrid(grid) = import.document.object_payload(id20).unwrap() else {
            panic!("expected comic grid 20");
        };
        assert_eq!(grid.gap, 10.0);
        assert_eq!(grid.border_width, 4.0);
        assert_eq!(grid.corner_radius, 6.0);
        assert_eq!(grid.leaf_image(2), Some(expected_asset));
        assert_eq!(grid.leaf_content_transform(2), Some(((5.0, -3.0), 1.5)));
        assert_eq!(grid.leaf_image(3), None);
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
        assert!(import.document.object_count() >= 31);
        assert!(
            import
                .skipped
                .iter()
                .all(|skip| skip.reason == SkipReason::UnsupportedKind)
        );
    }

    #[test]
    fn imports_legacy_ellipse_polygon_path_and_manifest_view() {
        let ellipse = format!(
            r#"{{
  "kind": "ellipse", "id": 1, "name": "Orb", {},
  "radius": 50.0,
  "fill": {{ "r": 0.2, "g": 0.7, "b": 0.5, "a": 1.0 }},
  "stroke": {{ "r": 0.9, "g": 0.1, "b": 0.2, "a": 1.0 }},
  "border_width": 3.0, "border_dashed": true, "border_dash_length": 8.0, "border_dash_gap": 4.0
}}"#,
            transform(100.0, 200.0, 0.0, 1.5, 1.5)
        );
        let polygon = format!(
            r#"{{
  "kind": "polygon", "id": 2, "name": "Hex", {},
  "sides": 6, "size": {{ "width": 80.0, "height": 60.0 }},
  "fill": {{ "r": 0.1, "g": 0.2, "b": 0.3, "a": 1.0 }},
  "stroke": {{ "r": 0.0, "g": 0.0, "b": 0.0, "a": 0.0 }},
  "border_width": 0.0, "radius": 4.0
}}"#,
            transform(10.0, 20.0, 0.0, 1.0, 1.0)
        );
        let path = format!(
            r#"{{
  "kind": "path", "id": 3, "name": "Curve", {},
  "closed": false, "size": {{ "width": 40.0, "height": 30.0 }},
  "fill": {{ "r": 0.0, "g": 0.0, "b": 0.0, "a": 0.0 }},
  "stroke": {{ "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 }},
  "border_width": 2.0,
  "points": [
    {{ "anchor": {{ "x": 0.0, "y": 0.0 }}, "handle_in": null, "handle_out": {{ "x": 10.0, "y": 0.0 }} }},
    {{ "anchor": {{ "x": 40.0, "y": 30.0 }}, "handle_in": {{ "x": -10.0, "y": 0.0 }}, "handle_out": null }}
  ]
}}"#,
            transform(0.0, 0.0, 0.0, 1.0, 1.0)
        );
        let manifest_json = format!(
            r#"{{
  "format": "duckx",
  "version": 4,
  "meta": {{ "saved_at_unix": 1700000000, "app_name": "duckx-canvas", "app_version": "0.3.2" }},
  "canvas": {{ "zoom": 1.25, "pan": {{ "x": -40.0, "y": 25.0 }} }},
  "editor": {{ "next_object_id": 10, "selected_object_ids": [1, 99] }},
  "assets": [],
  "objects": [{ellipse}, {polygon}, {path}]
}}"#
        );
        let pkg = package(&[("document.json", manifest_json.as_bytes())]);
        let import = load_legacy_v4(&pkg).unwrap();
        assert_eq!(import.document.object_count(), 3);
        assert_eq!(import.canvas_zoom, Some(1.25));
        assert_eq!(import.canvas_pan, Some(Vec2::new(-40.0, 25.0)));
        assert_eq!(
            import.selected_object_ids,
            vec![ObjectId::from_parts(1, 1).unwrap()]
        );
        assert_eq!(
            import.meta,
            Some(DocumentMeta {
                saved_at_unix: 1_700_000_000,
                app_name: "duckx-canvas".to_string(),
                app_version: "0.3.2".to_string(),
            })
        );

        let orb_id = ObjectId::from_parts(1, 1).unwrap();
        close(
            import.document.world_aabb(orb_id).unwrap(),
            Vec2::new(100.0, 200.0),
            Vec2::new(250.0, 350.0),
        );
        let Payload::Path(orb) = import.document.object_payload(orb_id).unwrap() else {
            panic!("expected ellipse path");
        };
        assert!(orb.primary_closed());
        assert!(orb.border_dashed);
        assert_eq!(orb.stroke_width, 3.0);

        let hex_id = ObjectId::from_parts(2, 1).unwrap();
        let Payload::Path(hex) = import.document.object_payload(hex_id).unwrap() else {
            panic!("expected polygon path");
        };
        assert_eq!(hex.primary_points().len(), 6);
        assert_eq!(hex.corner_radius, 4.0);

        let curve_id = ObjectId::from_parts(3, 1).unwrap();
        let Payload::Path(curve) = import.document.object_payload(curve_id).unwrap() else {
            panic!("expected bezier path");
        };
        assert!(!curve.primary_closed());
        let curve_pts = curve.primary_points();
        assert_eq!(curve_pts.len(), 2);
        assert_eq!(curve_pts[0].handle_out, Some(Vec2::new(10.0, 0.0)));
    }

    #[test]
    fn imports_legacy_svg_with_embedded_asset_and_skips_missing_asset() {
        let svg_bytes = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M0 0h24v24H0z"/></svg>"#;
        let ok_svg = format!(
            r#"{{
  "kind": "svg", "id": 1, "name": "Logo", {},
  "asset_path": "assets/logo.svg",
  "size": {{ "width": 64.0, "height": 64.0 }},
  "color": {{ "r": 0.1, "g": 0.2, "b": 0.3, "a": 1.0 }},
  "preserve_colors": true
}}"#,
            transform(10.0, 20.0, 15.0, 2.0, 2.0)
        );
        let missing_svg = format!(
            r#"{{
  "kind": "svg", "id": 2, "name": "Missing", {},
  "asset_path": "assets/missing.svg",
  "size": {{ "width": 32.0, "height": 32.0 }},
  "color": {{ "r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0 }},
  "preserve_colors": false
}}"#,
            transform(0.0, 0.0, 0.0, 1.0, 1.0)
        );
        let manifest_json = format!(
            r#"{{
  "format": "duckx",
  "version": 4,
  "assets": [],
  "objects": [{ok_svg}, {missing_svg}]
}}"#
        );
        let pkg = package(&[
            ("document.json", manifest_json.as_bytes()),
            ("assets/logo.svg", svg_bytes),
        ]);
        let import = load_legacy_v4(&pkg).unwrap();
        assert_eq!(import.document.object_count(), 1);
        assert_eq!(import.skipped.len(), 1);
        assert_eq!(import.skipped[0].kind, "svg");
        assert_eq!(import.skipped[0].reason, SkipReason::Broken);

        let id = ObjectId::from_parts(1, 1).unwrap();
        let Payload::Svg(svg) = import.document.object_payload(id).unwrap() else {
            panic!("expected svg");
        };
        assert_eq!(svg.width, 64.0);
        assert_eq!(svg.height, 64.0);
        assert!(svg.preserve_colors);
        assert_eq!(
            &import.document.asset_bytes(svg.asset).unwrap()[..],
            svg_bytes
        );
    }

    #[test]
    fn imports_legacy_image_pip_state() {
        let img = format!(
            r#"{{
  "kind": "image", "id": 10, "name": "RefImg", {},
  "asset_path": "assets/ref.png",
  "size": {{ "width": 120.0, "height": 90.0 }},
  "pip_state": {{
    "position": {{ "x": 180.0, "y": 240.0 }},
    "scale": 1.5,
    "opacity": 0.75,
    "locked": true
  }}
}}"#,
            transform(0.0, 0.0, 0.0, 1.0, 1.0)
        );
        let manifest_json = format!(
            r#"{{
  "format": "duckx",
  "version": 4,
  "assets": [],
  "objects": [{img}]
}}"#
        );
        let pkg = package(&[
            ("document.json", manifest_json.as_bytes()),
            ("assets/ref.png", b"png-data"),
        ]);
        let import = load_legacy_v4(&pkg).unwrap();
        let id = ObjectId::from_parts(10, 1).unwrap();
        let Payload::Image(loaded) = import.document.object_payload(id).unwrap() else {
            panic!("expected image");
        };
        assert_eq!(
            loaded.pip_state,
            Some(crate::PipState {
                position: Vec2::new(180.0, 240.0),
                scale: 1.5,
                opacity: 0.75,
                locked: true,
                flipped_h: false,
            })
        );
    }

    #[test]
    fn imports_legacy_embedded_urls_for_text_image_and_svg() {
        let svg_bytes = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"/>"#;
        let text = format!(
            r#"{{
  "kind": "text", "id": 1, "name": "Note", {},
  "text": "Click me",
  "size": {{ "width": 120.0, "height": 40.0 }},
  "font_size": 16.0,
  "line_height": 22.0,
  "color": {{ "r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0 }},
  "fill": {{ "r": 0.0, "g": 0.0, "b": 0.0, "a": 0.0 }},
  "stroke": {{ "r": 0.0, "g": 0.0, "b": 0.0, "a": 0.0 }},
  "stroke_width": 0.0,
  "radius": 0.0,
  "padding": 4.0,
  "font_weight": 500.0,
  "italic": false,
  "url": "  https://example.com/note  "
}}"#,
            transform(0.0, 0.0, 0.0, 1.0, 1.0)
        );
        let img = format!(
            r#"{{
  "kind": "image", "id": 2, "name": "Photo", {},
  "asset_path": "assets/photo.png",
  "size": {{ "width": 80.0, "height": 60.0 }},
  "url": "example.com/photo"
}}"#,
            transform(20.0, 0.0, 0.0, 1.0, 1.0)
        );
        let svg = format!(
            r#"{{
  "kind": "svg", "id": 3, "name": "Badge", {},
  "asset_path": "assets/badge.svg",
  "size": {{ "width": 40.0, "height": 40.0 }},
  "color": {{ "r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0 }},
  "url": "   "
}}"#,
            transform(40.0, 0.0, 0.0, 1.0, 1.0)
        );
        let manifest_json = format!(
            r#"{{
  "format": "duckx",
  "version": 4,
  "assets": [],
  "objects": [{text}, {img}, {svg}]
}}"#
        );
        let pkg = package(&[
            ("document.json", manifest_json.as_bytes()),
            ("assets/photo.png", b"png"),
            ("assets/badge.svg", svg_bytes),
        ]);
        let import = load_legacy_v4(&pkg).unwrap();
        assert_eq!(
            import
                .document
                .object_payload(ObjectId::from_parts(1, 1).unwrap())
                .and_then(|p| p.url().map(str::to_string)),
            Some("https://example.com/note".to_string())
        );
        assert_eq!(
            import
                .document
                .object_payload(ObjectId::from_parts(2, 1).unwrap())
                .and_then(|p| p.url().map(str::to_string)),
            Some("example.com/photo".to_string())
        );
        assert_eq!(
            import
                .document
                .object_payload(ObjectId::from_parts(3, 1).unwrap())
                .and_then(|p| p.url().map(str::to_string)),
            None
        );
    }
}
