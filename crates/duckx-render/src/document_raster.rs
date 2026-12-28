//! Headless document-to-raster item collector and batch rasterizer.
//!
//! Decouples `Document` traversal, Clip Group mask-bake resolution, and bundled font
//! discovery from `gpui` / `Editor` so both the desktop app and `duckx-cli` / Python
//! plugins can rasterize canvas objects identically.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use duckx_core::{
    AssetId, Document, ObjectId, Payload, Rgba, Text, TextAlign, Transform2D, Vec2, VectorPath,
    clip_content_ids, clip_mask_id, frame_members, group_ancestors, group_members, is_clip_group,
    is_frame, is_group,
};

use crate::decode::DecodedImage;
use crate::masked_image::BakedMaskedImage;
use crate::multichannel::decode_image_bytes;
use crate::rasterize::{
    ComicRasterSource, RasterCompositeOptions, RasterFormat, RasterItem, RasterItemKind,
    RasterOutput, RasterTextFont, rasterize_items_with_options,
};

/// Returns `true` when `payload` can be rendered into a bitmap by the Rasterize tool.
pub fn is_rasterizable(payload: &Payload) -> bool {
    matches!(
        payload,
        Payload::Image(_)
            | Payload::AnimatedImage(_)
            | Payload::Path(_)
            | Payload::Svg(_)
            | Payload::Text(_)
            | Payload::Line(_)
            | Payload::Flow(_)
            | Payload::Draw(_)
            | Payload::ComicGrid(_)
            | Payload::Group(_)
    )
}

/// Returns `true` when `payload` can be exported to an image (optionally including Frames & cards).
pub fn is_exportable(payload: &Payload, include_cards_and_frames: bool) -> bool {
    if is_rasterizable(payload) {
        return true;
    }
    include_cards_and_frames
        && matches!(
            payload,
            Payload::Frame(_)
                | Payload::Bookmark(_)
                | Payload::ColorPalette(_)
                | Payload::CodeBlock(_)
                | Payload::Markdown(_)
                | Payload::TodoList(_)
                | Payload::AsciiArtboard(_)
                | Payload::PluginObject(_)
        )
}

fn group_has_exportable_content(
    document: &Document,
    group_id: ObjectId,
    include_cards_and_frames: bool,
    visited: &mut HashSet<ObjectId>,
) -> bool {
    if !visited.insert(group_id) || !is_group(document, group_id) {
        return false;
    }
    if is_clip_group(document, group_id) {
        if clip_mask_id(document, group_id).is_none() {
            return false;
        }
        return clip_content_ids(document, group_id).into_iter().any(|id| {
            match document.object_payload(id) {
                Some(Payload::Group(_)) => {
                    group_has_exportable_content(document, id, include_cards_and_frames, visited)
                }
                Some(payload) => is_exportable(&payload, include_cards_and_frames),
                None => false,
            }
        });
    }
    group_members(document, group_id)
        .into_iter()
        .any(|id| match document.object_payload(id) {
            Some(Payload::Group(_)) => {
                group_has_exportable_content(document, id, include_cards_and_frames, visited)
            }
            Some(payload) => is_exportable(&payload, include_cards_and_frames),
            None => false,
        })
}

/// Builds the output object name for a rasterized selection.
pub fn rasterize_output_name(names: &[&str], format: RasterFormat) -> String {
    let ext = format.extension();
    if names.len() != 1 {
        return format!("Rasterized.{ext}");
    }
    let trimmed = names[0].trim();
    let mut base = if trimmed.is_empty() {
        "Object"
    } else {
        trimmed
    };
    for known_ext in [".png", ".jpg", ".jpeg", ".webp", ".bmp"] {
        if let Some(stem) = strip_suffix_ignore_ascii_case(base, known_ext) {
            base = stem;
            break;
        }
    }
    base = base.strip_suffix("-raster").unwrap_or(base).trim();
    if base.is_empty() {
        base = "Object";
    }
    format!("{base}-raster.{ext}")
}

fn strip_suffix_ignore_ascii_case<'a>(value: &'a str, suffix: &str) -> Option<&'a str> {
    if value.len() < suffix.len() {
        return None;
    }
    let split = value.len() - suffix.len();
    if value.is_char_boundary(split) && value[split..].eq_ignore_ascii_case(suffix) {
        Some(&value[..split])
    } else {
        None
    }
}

/// Collapses Clip Group members to their parent Clip Group, deduplicates descendants
/// when an enclosing Group is also selected, drops non-rasterizable or empty groups,
/// and sorts back-to-front in stack order.
pub fn resolve_rasterize_ids(
    document: &Document,
    selected: impl IntoIterator<Item = ObjectId>,
) -> Vec<ObjectId> {
    resolve_export_ids(document, selected, false)
}

/// Like [`resolve_rasterize_ids`], optionally expanding `Frame` members and accepting
/// Frames and card widgets (`Bookmark`, `CodeBlock`, `Markdown`, `TodoList`, `AsciiArtboard`).
pub fn resolve_export_ids(
    document: &Document,
    selected: impl IntoIterator<Item = ObjectId>,
    include_cards_and_frames: bool,
) -> Vec<ObjectId> {
    let mut expanded_input: Vec<ObjectId> = Vec::new();
    let mut seen_input = HashSet::new();
    for id in selected {
        if seen_input.insert(id) {
            expanded_input.push(id);
        }
        if include_cards_and_frames && is_frame(document, id) {
            for member in frame_members(document, id) {
                if seen_input.insert(member) {
                    expanded_input.push(member);
                }
            }
        }
    }

    let mut candidates: Vec<ObjectId> = Vec::new();
    let mut candidate_set = HashSet::new();
    for id in expanded_input {
        let resolved = if is_clip_group(document, id) {
            id
        } else if let Some(parent) = document.object(id).and_then(|o| o.parent())
            && is_clip_group(document, parent)
        {
            parent
        } else {
            id
        };
        if !candidate_set.insert(resolved) {
            continue;
        }
        candidates.push(resolved);
    }

    let mut entries: Vec<(i32, u32, u32, ObjectId)> = Vec::new();
    for resolved in candidates {
        // If an enclosing group is also in `candidate_set`, skip this descendant so
        // marquee or stack-order sweeps never rasterize both the group and its children.
        if group_ancestors(document, resolved)
            .into_iter()
            .any(|ancestor| candidate_set.contains(&ancestor))
        {
            continue;
        }
        let Some(object) = document.object(resolved) else {
            continue;
        };
        let Some(payload) = document.object_payload(resolved) else {
            continue;
        };
        if !is_exportable(&payload, include_cards_and_frames) {
            continue;
        }
        if matches!(payload, Payload::Group(_))
            && !group_has_exportable_content(
                document,
                resolved,
                include_cards_and_frames,
                &mut HashSet::new(),
            )
        {
            continue;
        }
        entries.push((
            object.z_index(),
            resolved.index(),
            resolved.generation(),
            resolved,
        ));
    }
    entries.sort_by_key(|&(z, idx, generation, _)| (z, idx, generation));
    entries.into_iter().map(|(_, _, _, id)| id).collect()
}

/// Discovers `.ttf` / `.otf` font files recursively under `dir` in deterministic sorted order.
pub fn discover_bundled_fonts_in(dir: &Path) -> Vec<RasterTextFont> {
    let mut paths = Vec::new();
    collect_font_paths(dir, &mut paths);
    paths.sort();
    paths.dedup();
    let mut fonts = Vec::with_capacity(paths.len());
    for path in paths {
        if let Ok(bytes) = std::fs::read(&path) {
            fonts.push(bytes);
        }
    }
    fonts
}

fn collect_font_paths(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_font_paths(&path, out);
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "ttf" | "otf"))
        {
            out.push(path);
        }
    }
}

/// Places a pre-masked bake into world space (`rotation` is already in pixels).
pub fn clipped_image_raster_item(
    transform: Transform2D,
    image: &duckx_core::Image,
    baked: &BakedMaskedImage,
) -> RasterItem {
    let pivot = Vec2::new(image.width * 0.5, image.height * 0.5);
    let map = |lx: f32, ly: f32| {
        Vec2::new(
            (lx - pivot.x) * transform.scale.x + pivot.x + transform.translation.x,
            (ly - pivot.y) * transform.scale.y + pivot.y + transform.translation.y,
        )
    };
    let (x0, y0, x1, y1) = baked.aabb;
    let corners = [map(x0, y0), map(x1, y0), map(x1, y1), map(x0, y1)];
    let min_x = corners.iter().map(|c| c.x).fold(f32::INFINITY, f32::min);
    let min_y = corners.iter().map(|c| c.y).fold(f32::INFINITY, f32::min);
    let max_x = corners
        .iter()
        .map(|c| c.x)
        .fold(f32::NEG_INFINITY, f32::max);
    let max_y = corners
        .iter()
        .map(|c| c.y)
        .fold(f32::NEG_INFINITY, f32::max);
    let width = (max_x - min_x).max(1.0);
    let height = (max_y - min_y).max(1.0);
    RasterItem {
        transform: Transform2D {
            translation: Vec2::new(min_x, min_y),
            ..Transform2D::IDENTITY
        },
        kind: RasterItemKind::Image {
            width,
            height,
            bytes: Arc::from([]),
            decoded: Some(DecodedImage::new_rgba(
                baked.width,
                baked.height,
                Arc::from(baked.rgba.as_slice()),
            )),
            opacity: duckx_core::Image::clamp_opacity(image.opacity),
        },
    }
}

fn card_or_frame_raster_item(
    document: &Document,
    payload: &Payload,
    default_font_family: &str,
    has_text: &mut bool,
) -> Option<RasterItemKind> {
    match payload {
        Payload::Frame(frame) => {
            let mut rect = VectorPath::rectangle(frame.width, frame.height, frame.corner_radius);
            rect.fill = Some(duckx_core::Paint::Solid(frame.fill));
            rect.stroke = duckx_core::Paint::Solid(frame.stroke);
            rect.stroke_width = frame.stroke_width;
            rect.border_dashed = frame.border_dashed;
            rect.border_dash_length = frame.border_dash_length;
            rect.border_dash_gap = frame.border_dash_gap;
            Some(RasterItemKind::Path {
                path: rect,
                fallback_fill: frame.fill,
            })
        }
        Payload::Bookmark(bm) => {
            *has_text = true;
            let mut text = Text::new(bm.label.as_ref());
            text.width = bm.width;
            text.height = bm.height;
            text.font_size = bm.font_size;
            text.line_height = bm.line_height;
            text.padding = bm.padding;
            text.fill = bm.fill;
            text.stroke = bm.stroke;
            text.stroke_width = 1.0;
            text.corner_radius = bm.corner_radius;
            text.color = bm.text_color;
            text.weight = 600.0;
            text.align = TextAlign::Center;
            Some(RasterItemKind::Text {
                text,
                default_font_family: default_font_family.to_string(),
            })
        }
        Payload::PluginObject(obj) => {
            if let Some(asset_id) = obj.cached_asset
                && let Some(bytes) = document.asset_bytes(asset_id)
            {
                if obj.cached_format.eq_ignore_ascii_case("svg") {
                    return Some(RasterItemKind::Svg {
                        width: obj.width,
                        height: obj.height,
                        bytes,
                        color: Rgba::BLACK,
                        preserve_colors: true,
                    });
                }
                let decoded = decode_image_bytes(&bytes).ok();
                return Some(RasterItemKind::Image {
                    width: obj.width,
                    height: obj.height,
                    bytes,
                    decoded,
                    opacity: 1.0,
                });
            }
            *has_text = true;
            let mut text = Text::new(obj.display_title());
            text.width = obj.width;
            text.height = obj.height;
            text.font_size = 13.0;
            text.line_height = 18.0;
            text.padding = 12.0;
            text.fill = Rgba::new(0.96, 0.96, 0.98, 1.0);
            text.stroke = Rgba::new(0.75, 0.77, 0.82, 1.0);
            text.stroke_width = 1.0;
            text.corner_radius = obj.corner_radius.max(8.0);
            text.color = Rgba::new(0.25, 0.27, 0.32, 1.0);
            text.align = TextAlign::Center;
            Some(RasterItemKind::Text {
                text,
                default_font_family: default_font_family.to_string(),
            })
        }
        Payload::CodeBlock(code) => {
            *has_text = true;
            let content = format!("{}\n\n{}", code.filename, code.code);
            let mut text = Text::new(content);
            text.width = code.width;
            text.height = code.height;
            text.font_family = Some(
                code.font_family
                    .clone()
                    .unwrap_or_else(|| Arc::from("monospace")),
            );
            text.font_size = code.font_size;
            text.line_height = code.line_height;
            text.padding = code.padding;
            text.fill = code.fill;
            text.stroke = code.stroke;
            text.stroke_width = 1.0;
            text.corner_radius = code.corner_radius;
            text.color = code.theme.text_color();
            Some(RasterItemKind::Text {
                text,
                default_font_family: default_font_family.to_string(),
            })
        }
        Payload::Markdown(md) => {
            *has_text = true;
            let mut text = Text::new(md.markdown.as_ref());
            text.width = md.width;
            text.height = md.height;
            text.font_family = md.font_family.clone();
            text.font_size = md.font_size;
            text.line_height = md.line_height;
            text.padding = md.padding;
            text.fill = md.fill;
            text.stroke = md.stroke;
            text.stroke_width = 1.0;
            text.corner_radius = md.corner_radius;
            text.color = md.text_color;
            Some(RasterItemKind::Text {
                text,
                default_font_family: default_font_family.to_string(),
            })
        }
        Payload::ColorPalette(palette) => {
            *has_text = true;
            Some(RasterItemKind::ColorPalette {
                palette: palette.clone(),
                default_font_family: default_font_family.to_string(),
            })
        }
        Payload::TodoList(todo) => {
            *has_text = true;
            let mut lines = vec![format!("{}  {}", todo.title, todo.progress_label())];
            for task in &todo.tasks {
                let box_mark = if task.completed { "[x]" } else { "[ ]" };
                lines.push(format!("{box_mark} {}", task.label));
            }
            let mut text = Text::new(lines.join("\n"));
            text.width = todo.width;
            text.height = todo.height;
            text.font_size = todo.font_size;
            text.line_height = todo.line_height;
            text.padding = todo.padding;
            text.corner_radius = todo.corner_radius;
            text.fill = Rgba::new(0.14, 0.15, 0.18, 0.96);
            text.stroke = Rgba::new(1.0, 1.0, 1.0, 0.14);
            text.stroke_width = 1.0;
            text.color = Rgba::new(0.94, 0.95, 0.97, 1.0);
            Some(RasterItemKind::Text {
                text,
                default_font_family: default_font_family.to_string(),
            })
        }
        Payload::AsciiArtboard(ascii) => {
            *has_text = true;
            let flat = ascii.content_string();
            let chars: Vec<char> = flat.chars().collect();
            let w = ascii.grid_width.max(1);
            let mut rows = Vec::with_capacity(ascii.grid_height + 1);
            rows.push(ascii.title.to_string());
            for row_idx in 0..ascii.grid_height {
                let start = row_idx * w;
                let end = (start + w).min(chars.len());
                if start < chars.len() {
                    let line: String = chars[start..end].iter().collect();
                    rows.push(line.trim_end().to_string());
                }
            }
            let size = ascii.size();
            let mut text = Text::new(rows.join("\n"));
            text.width = size.x;
            text.height = size.y;
            text.font_family = Some(Arc::from("monospace"));
            text.font_size = ascii.font_size;
            text.line_height = ascii.cell_height.max(ascii.font_size);
            text.padding = 8.0;
            text.fill = ascii.theme.fill();
            text.stroke = ascii.theme.stroke();
            text.stroke_width = ascii.border_width;
            text.corner_radius = ascii.corner_radius;
            text.color = ascii.theme.text_color();
            Some(RasterItemKind::Text {
                text,
                default_font_family: default_font_family.to_string(),
            })
        }
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn raster_item_kind_for_payload(
    document: &Document,
    payload: &Payload,
    fallback_fill: Rgba,
    default_font_family: &str,
    decoded_lookup: &dyn Fn(AssetId) -> Option<DecodedImage>,
    local_cache: &mut HashMap<AssetId, DecodedImage>,
    has_text: &mut bool,
    include_cards_and_frames: bool,
) -> Result<Option<RasterItemKind>, String> {
    Ok(Some(match payload {
        Payload::Image(image) => {
            let Some(bytes) = document.asset_bytes(image.asset) else {
                return Err("Rasterize failed: image data missing".into());
            };
            let decoded = local_cache
                .get(&image.asset)
                .cloned()
                .or_else(|| decoded_lookup(image.asset));
            RasterItemKind::Image {
                width: image.width,
                height: image.height,
                bytes,
                decoded,
                opacity: duckx_core::Image::clamp_opacity(image.opacity),
            }
        }
        Payload::AnimatedImage(anim) => {
            let Some(bytes) = document.asset_bytes(anim.asset) else {
                return Err("Rasterize failed: animated image data missing".into());
            };
            let decoded =
                crate::animation::decode_animation_frame_rgba(&bytes, anim.current_frame as usize)
                    .ok();
            RasterItemKind::Image {
                width: anim.width,
                height: anim.height,
                bytes,
                decoded,
                opacity: duckx_core::AnimatedImage::clamp_opacity(anim.opacity),
            }
        }
        Payload::Path(path) => RasterItemKind::Path {
            path: path.clone(),
            fallback_fill,
        },
        Payload::Svg(svg) => {
            let Some(bytes) = document.asset_bytes(svg.asset) else {
                return Err("Rasterize failed: SVG data missing".into());
            };
            RasterItemKind::Svg {
                width: svg.width,
                height: svg.height,
                bytes,
                color: svg.color,
                preserve_colors: svg.preserve_colors,
            }
        }
        Payload::Text(text) => {
            *has_text = true;
            RasterItemKind::Text {
                text: text.clone(),
                default_font_family: default_font_family.to_string(),
            }
        }
        Payload::Line(line) => RasterItemKind::Line(line.clone()),
        Payload::Draw(draw) => RasterItemKind::Draw(draw.clone()),
        Payload::ComicGrid(grid) => {
            let mut sources = HashMap::new();
            let mut missing = false;
            grid.for_each_asset(&mut |asset| {
                if sources.contains_key(&asset) {
                    return;
                }
                let Some(bytes) = document.asset_bytes(asset) else {
                    missing = true;
                    return;
                };
                let decoded = local_cache
                    .get(&asset)
                    .cloned()
                    .or_else(|| decoded_lookup(asset));
                sources.insert(asset, ComicRasterSource { bytes, decoded });
            });
            if missing {
                return Err("Rasterize failed: comic panel image data missing".into());
            }
            RasterItemKind::ComicGrid {
                grid: grid.clone(),
                sources,
            }
        }
        _ => {
            if include_cards_and_frames {
                return Ok(card_or_frame_raster_item(
                    document,
                    payload,
                    default_font_family,
                    has_text,
                ));
            }
            return Ok(None);
        }
    }))
}

#[allow(clippy::too_many_arguments)]
fn push_clip_group_raster_items(
    document: &Document,
    group_id: ObjectId,
    fallback_fill: Rgba,
    default_font_family: &str,
    decoded_lookup: &dyn Fn(AssetId) -> Option<DecodedImage>,
    local_cache: &mut HashMap<AssetId, DecodedImage>,
    items: &mut Vec<RasterItem>,
    has_text: &mut bool,
) -> Result<(), String> {
    let Some(mask_id) = clip_mask_id(document, group_id) else {
        return Err("Rasterize failed: Clip Group has no mask path".into());
    };
    let Some(mask_obj) = document.object(mask_id) else {
        return Err("Rasterize failed: Clip Group mask missing".into());
    };
    let Some(Payload::Path(mask_path)) = document.object_payload(mask_id) else {
        return Err("Rasterize failed: Clip Group mask is not a path".into());
    };
    let mask_size = mask_path.size();
    let mask_affine = mask_obj.transform().to_affine(mask_size);
    let world_mask = mask_path
        .resolved_geometry(mask_obj.transform().scale)
        .transformed(mask_affine);
    let mut visited = HashSet::from([group_id]);
    let mut child_items = Vec::new();

    for content_id in clip_content_ids(document, group_id) {
        let Some(content_obj) = document.object(content_id) else {
            continue;
        };
        let Some(payload) = document.object_payload(content_id) else {
            continue;
        };
        if matches!(&payload, Payload::Group(group) if group.clip) {
            push_clip_group_raster_items(
                document,
                content_id,
                fallback_fill,
                default_font_family,
                decoded_lookup,
                local_cache,
                &mut child_items,
                has_text,
            )?;
            continue;
        }
        if matches!(&payload, Payload::Group(_)) {
            push_group_raster_items(
                document,
                content_id,
                fallback_fill,
                default_font_family,
                decoded_lookup,
                local_cache,
                &mut child_items,
                has_text,
                &mut visited,
                false,
            )?;
            continue;
        }
        if let Some(kind) = raster_item_kind_for_payload(
            document,
            &payload,
            fallback_fill,
            default_font_family,
            decoded_lookup,
            local_cache,
            has_text,
            false,
        )? {
            child_items.push(RasterItem {
                transform: content_obj.transform(),
                kind,
            });
        }
    }

    if !child_items.is_empty() {
        items.push(RasterItem {
            transform: Transform2D::IDENTITY,
            kind: RasterItemKind::ClipGroup {
                mask_path: world_mask,
                items: child_items,
            },
        });
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn push_group_raster_items(
    document: &Document,
    group_id: ObjectId,
    fallback_fill: Rgba,
    default_font_family: &str,
    decoded_lookup: &dyn Fn(AssetId) -> Option<DecodedImage>,
    local_cache: &mut HashMap<AssetId, DecodedImage>,
    items: &mut Vec<RasterItem>,
    has_text: &mut bool,
    visited: &mut HashSet<ObjectId>,
    include_cards_and_frames: bool,
) -> Result<(), String> {
    if !visited.insert(group_id) || !is_group(document, group_id) {
        return Ok(());
    }
    for member_id in group_members(document, group_id) {
        let Some(member_obj) = document.object(member_id) else {
            continue;
        };
        let Some(payload) = document.object_payload(member_id) else {
            continue;
        };
        if matches!(&payload, Payload::Group(group) if group.clip) {
            push_clip_group_raster_items(
                document,
                member_id,
                fallback_fill,
                default_font_family,
                decoded_lookup,
                local_cache,
                items,
                has_text,
            )?;
            continue;
        }
        if matches!(&payload, Payload::Group(_)) {
            push_group_raster_items(
                document,
                member_id,
                fallback_fill,
                default_font_family,
                decoded_lookup,
                local_cache,
                items,
                has_text,
                visited,
                include_cards_and_frames,
            )?;
            continue;
        }
        if let Some(kind) = raster_item_kind_for_payload(
            document,
            &payload,
            fallback_fill,
            default_font_family,
            decoded_lookup,
            local_cache,
            has_text,
            include_cards_and_frames,
        )? {
            items.push(RasterItem {
                transform: member_obj.transform(),
                kind,
            });
        }
    }
    Ok(())
}

/// Collected rasterizable items plus derived metadata for `ids`.
pub struct CollectedRasterItems {
    pub items: Vec<RasterItem>,
    pub names: Vec<String>,
    pub common_parent: Option<ObjectId>,
    pub has_text: bool,
}

/// Collects [`RasterItem`]s from `document` for `ids` (in caller order) without any UI dependency.
pub fn collect_document_raster_items(
    document: &Document,
    ids: &[ObjectId],
    fallback_fill: Rgba,
    default_font_family: &str,
    decoded_lookup: impl Fn(AssetId) -> Option<DecodedImage>,
) -> Result<CollectedRasterItems, String> {
    collect_document_raster_items_with_mode(
        document,
        ids,
        fallback_fill,
        default_font_family,
        false,
        decoded_lookup,
    )
}

fn collect_document_raster_items_with_mode(
    document: &Document,
    ids: &[ObjectId],
    fallback_fill: Rgba,
    default_font_family: &str,
    include_cards_and_frames: bool,
    decoded_lookup: impl Fn(AssetId) -> Option<DecodedImage>,
) -> Result<CollectedRasterItems, String> {
    let mut items = Vec::with_capacity(ids.len());
    let mut pins = Vec::new();
    let mut names = Vec::with_capacity(ids.len());
    let mut common_parent: Option<Option<ObjectId>> = None;
    let mut has_text = false;
    let mut local_cache = HashMap::new();

    for &id in ids {
        let Some(object) = document.object(id) else {
            continue;
        };
        let Some(payload) = document.object_payload(id) else {
            continue;
        };
        let parent = object.parent();
        common_parent = Some(match common_parent {
            None => parent,
            Some(prev) if prev == parent => prev,
            Some(_) => None,
        });
        names.push(object.name().to_string());

        if matches!(&payload, Payload::Group(group) if group.clip) {
            push_clip_group_raster_items(
                document,
                id,
                fallback_fill,
                default_font_family,
                &decoded_lookup,
                &mut local_cache,
                &mut items,
                &mut has_text,
            )?;
            continue;
        }
        if matches!(&payload, Payload::Group(_)) {
            push_group_raster_items(
                document,
                id,
                fallback_fill,
                default_font_family,
                &decoded_lookup,
                &mut local_cache,
                &mut items,
                &mut has_text,
                &mut HashSet::new(),
                include_cards_and_frames,
            )?;
            continue;
        }

        if let Payload::Flow(flow) = &payload {
            if let Some(geometry) = document.resolve_flow(id) {
                items.push(RasterItem {
                    transform: Transform2D::IDENTITY,
                    kind: RasterItemKind::Flow {
                        points: geometry.control_points(),
                        stroke: flow.stroke,
                        stroke_width: flow.stroke_width,
                        dashed: flow.stroke_dashed,
                        dash_length: flow.stroke_dash_length,
                        dash_gap: flow.stroke_dash_gap,
                        arrow_start: flow.arrow_visible(duckx_core::FlowSide::Start),
                        arrow_end: flow.arrow_visible(duckx_core::FlowSide::End),
                        arrow_size_ratio: flow.arrow_size_ratio,
                    },
                });
                for (index, at) in geometry.pins().enumerate() {
                    pins.push(RasterItem {
                        transform: Transform2D::IDENTITY,
                        kind: RasterItemKind::FlowPin {
                            at,
                            index: index as u32 + 1,
                            color: flow.stroke,
                        },
                    });
                }
            }
            continue;
        }

        if let Some(kind) = raster_item_kind_for_payload(
            document,
            &payload,
            fallback_fill,
            default_font_family,
            &decoded_lookup,
            &mut local_cache,
            &mut has_text,
            include_cards_and_frames,
        )? {
            items.push(RasterItem {
                transform: object.transform(),
                kind,
            });
        }
    }
    items.extend(pins);

    Ok(CollectedRasterItems {
        items,
        names,
        common_parent: common_parent.flatten(),
        has_text,
    })
}

/// Options for headless document rasterization (`duckx-cli`, Python bindings).
pub struct DocumentRasterOptions<'a> {
    pub format: RasterFormat,
    pub fallback_fill: Rgba,
    pub default_font_family: &'a str,
    pub extra_fonts: &'a [RasterTextFont],
    pub scale: Option<f32>,
    pub padding: f32,
    pub background: Option<Rgba>,
    pub include_cards_and_frames: bool,
}

impl Default for DocumentRasterOptions<'static> {
    fn default() -> Self {
        Self {
            format: RasterFormat::Png,
            fallback_fill: Rgba::new(0.25, 0.26, 0.30, 1.0),
            default_font_family: "Google Sans",
            extra_fonts: &[],
            scale: None,
            padding: 0.0,
            background: None,
            include_cards_and_frames: true,
        }
    }
}

/// Appends root-level `Payload::Flow` connectors whose endpoints both target objects
/// inside `resolved` or any of their descendants.
fn append_internal_flow_ids(document: &Document, resolved: &mut Vec<ObjectId>) {
    let resolved_set: HashSet<ObjectId> = resolved.iter().copied().collect();
    let subtree_set: HashSet<ObjectId> = duckx_core::collect_subtree_ids(document, resolved)
        .into_iter()
        .collect();
    for id in document.stack_order() {
        if resolved_set.contains(&id) {
            continue;
        }
        let Some(Payload::Flow(flow)) = document.object_payload_ref(id) else {
            continue;
        };
        if matches!(
            (flow.start.target(), flow.end.target()),
            (Some(a), Some(b)) if subtree_set.contains(&a) && subtree_set.contains(&b)
        ) {
            resolved.push(id);
        }
    }
}

/// Collects [`RasterItem`]s for `rasterize_document_objects` so callers (such as the
/// Live AI Bridge) can snapshot on the UI thread and run [`rasterize_items_with_options`]
/// on a background thread without blocking UI frames.
pub fn collect_document_raster_items_for_export(
    document: &Document,
    target_ids: &[ObjectId],
    options: &DocumentRasterOptions<'_>,
    decoded_lookup: impl Fn(AssetId) -> Option<DecodedImage>,
) -> Result<CollectedRasterItems, String> {
    let raw_ids: Vec<ObjectId> = if target_ids.is_empty() {
        document.stack_order()
    } else {
        target_ids.to_vec()
    };
    let mut resolved = resolve_export_ids(document, raw_ids, options.include_cards_and_frames);
    if !target_ids.is_empty() {
        append_internal_flow_ids(document, &mut resolved);
    }
    resolved.sort_by_key(|id| match document.object_payload_ref(*id) {
        Some(Payload::Frame(_)) => 0u8,
        Some(Payload::Flow(_)) => 2,
        _ => 1,
    });
    if resolved.is_empty() {
        return Err("No rasterizable objects found".to_string());
    }
    let collected = collect_document_raster_items_with_mode(
        document,
        &resolved,
        options.fallback_fill,
        options.default_font_family,
        options.include_cards_and_frames,
        decoded_lookup,
    )?;
    if collected.items.is_empty() {
        return Err("No rasterizable items produced".to_string());
    }
    Ok(collected)
}

/// Resolves `ids` (or all top-level exportable objects when `ids` is empty) and
/// composites them synchronously into encoded image bytes.
pub fn rasterize_document_objects(
    document: &Document,
    target_ids: &[ObjectId],
    options: &DocumentRasterOptions<'_>,
) -> Result<RasterOutput, String> {
    let collected = collect_document_raster_items_for_export(document, target_ids, options, |_| None)?;
    let fonts = if collected.has_text {
        options.extra_fonts
    } else {
        &[]
    };
    let composite = RasterCompositeOptions {
        scale: options.scale,
        padding: options.padding,
        background: options.background,
    };
    rasterize_items_with_options(&collected.items, options.format, fonts, &composite)
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::{AddObject, MakeClippingMask, NewObject, OpResult, Session, VectorPath};

    #[test]
    fn headless_rasterize_document_objects_renders_png() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(rect) = session.exec(AddObject {
            name: "Box".into(),
            object: NewObject::Path(VectorPath::rectangle(64.0, 32.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add rect");
        };
        let out = rasterize_document_objects(
            session.document(),
            &[rect],
            &DocumentRasterOptions::default(),
        )
        .expect("rasterize");
        assert!(out.pixel_width >= 64);
        assert!(out.pixel_height >= 32);
        assert!(out.encoded_bytes.starts_with(b"\x89PNG"));
    }

    #[test]
    fn flow_curve_paints_above_a_shape_and_the_pin_sits_on_the_image() {
        use std::io::Cursor;
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let mut rgba = image::RgbaImage::new(4, 4);
        for pixel in rgba.pixels_mut() {
            *pixel = image::Rgba([0, 180, 0, 255]);
        }
        let mut bytes = Vec::new();
        rgba.write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        let OpResult::Done(image_id) = session.exec(AddObject {
            name: "Shot".into(),
            object: NewObject::Image {
                width: 80.0,
                height: 80.0,
                bytes,
            },
            transform: Transform2D {
                translation: Vec2::new(120.0, 60.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("image");
        };
        let mut cover = VectorPath::rectangle(50.0, 50.0, 0.0);
        cover.fill = Some(duckx_core::Paint::Solid(Rgba::new(0.9, 0.1, 0.1, 1.0)));
        cover.stroke_width = 0.0;
        let OpResult::Done(_) = session.exec(AddObject {
            name: "Cover".into(),
            object: NewObject::Path(cover),
            transform: Transform2D {
                translation: Vec2::new(20.0, 75.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("cover");
        };
        let mut flow = duckx_core::Flow::new(
            duckx_core::FlowEnd::Canvas(Vec2::new(0.0, 100.0)),
            duckx_core::FlowEnd::Object {
                target: image_id,
                anchor: duckx_core::FlowAnchor::Four(None),
                pointer: Some(
                    duckx_core::FlowPointer::new(0.5, 0.5).with_note(Some("center".into())),
                ),
            },
        );
        flow.stroke = Rgba::new(0.1, 0.2, 0.9, 1.0);
        flow.stroke_width = 8.0;
        flow.arrow_end = false;
        let OpResult::Done(_) = session.exec(duckx_core::AddFlow {
            name: "f".into(),
            flow,
        }) else {
            panic!("flow");
        };
        let out = rasterize_document_objects(
            session.document(),
            &[],
            &DocumentRasterOptions {
                background: Some(Rgba::new(1.0, 1.0, 1.0, 1.0)),
                ..DocumentRasterOptions::default()
            },
        )
        .expect("raster");
        let png = image::load_from_memory(&out.encoded_bytes)
            .unwrap()
            .to_rgba8();
        let sample = |world: Vec2| {
            let x = ((world.x - out.world_bounds.min.x) / out.world_bounds.width()
                * (png.width() as f32 - 1.0))
                .round() as u32;
            let y = ((world.y - out.world_bounds.min.y) / out.world_bounds.height()
                * (png.height() as f32 - 1.0))
                .round() as u32;
            png.get_pixel(x.min(png.width() - 1), y.min(png.height() - 1))
                .0
        };
        let visible = sample(Vec2::new(40.0, 100.0));
        assert!(
            visible[2] > visible[0] + 40,
            "flow curve should paint above the shape, got {visible:?}"
        );
        let corner = sample(Vec2::new(128.0, 68.0));
        assert!(
            corner[1] > corner[0] + 40,
            "image corner stays green, got {corner:?}"
        );
        let pin = sample(Vec2::new(160.0, 100.0));
        assert!(
            pin[0] > 200 && pin[1] > 200 && pin[2] > 200,
            "pin sits on the image, got {pin:?}"
        );
    }

    #[test]
    fn resolve_rasterize_ids_folds_clip_members() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(mask) = session.exec(AddObject {
            name: "mask".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add mask");
        };
        let OpResult::Done(photo) = session.exec(AddObject {
            name: "photo".into(),
            object: NewObject::Image {
                width: 100.0,
                height: 100.0,
                bytes: b"px".to_vec(),
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add photo");
        };
        let OpResult::Done(group) = session.exec(MakeClippingMask {
            ids: vec![mask, photo],
        }) else {
            panic!("make clip");
        };
        let resolved = resolve_rasterize_ids(session.document(), [mask, photo, group]);
        assert_eq!(resolved, vec![group]);
    }

    #[test]
    fn resolve_and_rasterize_regular_and_nested_groups() {
        use duckx_core::{Bookmark, DeleteObjectIds, GroupObjects};

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(a) = session.exec(AddObject {
            name: "A".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add a");
        };
        let OpResult::Done(b) = session.exec(AddObject {
            name: "B".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: Transform2D {
                translation: Vec2::new(50.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add b");
        };
        let OpResult::Done(c) = session.exec(AddObject {
            name: "C".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: Transform2D {
                translation: Vec2::new(110.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add c");
        };
        let OpResult::Done(inner) = session.exec(GroupObjects { ids: vec![a, b] }) else {
            panic!("inner");
        };
        let OpResult::Done(outer) = session.exec(GroupObjects {
            ids: vec![inner, c],
        }) else {
            panic!("outer");
        };

        // Selecting a single child inside a regular group stays on that child.
        assert_eq!(resolve_rasterize_ids(session.document(), [a]), vec![a]);

        // Selecting outer + descendants deduplicates to outer only.
        assert_eq!(
            resolve_rasterize_ids(session.document(), [a, b, inner, c, outer]),
            vec![outer]
        );

        // Rasterizing the outer group composites all nested members.
        let out = rasterize_document_objects(
            session.document(),
            &[outer],
            &DocumentRasterOptions::default(),
        )
        .expect("rasterize outer group");
        assert!(out.pixel_width >= 150);
        assert!(out.pixel_height >= 40);
        assert!(out.encoded_bytes.starts_with(b"\x89PNG"));

        // Empty or non-visual groups (only Bookmark) are skipped by resolve_rasterize_ids.
        let OpResult::Done(bm1) = session.exec(AddObject {
            name: "BM1".into(),
            object: NewObject::Bookmark(Bookmark::new(
                "One",
                Rgba::BLACK,
                Rgba::new(1.0, 1.0, 1.0, 1.0),
            )),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("bm1");
        };
        let OpResult::Done(bm2) = session.exec(AddObject {
            name: "BM2".into(),
            object: NewObject::Bookmark(Bookmark::new(
                "Two",
                Rgba::BLACK,
                Rgba::new(1.0, 1.0, 1.0, 1.0),
            )),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("bm2");
        };
        let OpResult::Done(bm_group) = session.exec(GroupObjects {
            ids: vec![bm1, bm2],
        }) else {
            panic!("bm_group");
        };
        assert!(resolve_rasterize_ids(session.document(), [bm_group]).is_empty());

        let OpResult::Done(e1) = session.exec(AddObject {
            name: "E1".into(),
            object: NewObject::Path(VectorPath::rectangle(20.0, 20.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("e1");
        };
        let OpResult::Done(e2) = session.exec(AddObject {
            name: "E2".into(),
            object: NewObject::Path(VectorPath::rectangle(20.0, 20.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("e2");
        };
        let OpResult::Done(empty_group) = session.exec(GroupObjects { ids: vec![e1, e2] }) else {
            panic!("empty group");
        };
        assert!(
            session
                .exec(DeleteObjectIds { ids: vec![e1, e2] })
                .is_done()
        );
        assert!(resolve_rasterize_ids(session.document(), [empty_group]).is_empty());

        // Headless empty-target sweep still includes outer regular group once.
        let out_all =
            rasterize_document_objects(session.document(), &[], &DocumentRasterOptions::default())
                .expect("rasterize all");
        assert!(out_all.pixel_width >= 150);
    }

    #[test]
    fn export_renders_frames_cards_and_composite_options() {
        use duckx_core::{AsciiArtboard, Bookmark, CodeBlock, Frame, Markdown, TodoList};

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let mut frame_cfg = Frame::new(200.0, 120.0);
        frame_cfg.stroke_width = 0.0;
        let OpResult::Done(frame) = session.exec(AddObject {
            name: "Board".into(),
            object: NewObject::Frame(frame_cfg),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("frame");
        };
        let _ = session.exec(AddObject {
            name: "Child".into(),
            object: NewObject::Path(VectorPath::rectangle(40.0, 40.0, 0.0)),
            transform: Transform2D {
                translation: Vec2::new(20.0, 20.0),
                ..Transform2D::IDENTITY
            },
            parent: Some(frame),
        });
        let _ = session.exec(AddObject {
            name: "BM".into(),
            object: NewObject::Bookmark(Bookmark::new(
                "Note",
                Rgba::new(0.2, 0.4, 0.8, 1.0),
                Rgba::new(1.0, 1.0, 1.0, 1.0),
            )),
            transform: Transform2D {
                translation: Vec2::new(240.0, 0.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        });
        let _ = session.exec(AddObject {
            name: "Code".into(),
            object: NewObject::CodeBlock(CodeBlock::new("fn main() {}", "rust", "main.rs")),
            transform: Transform2D {
                translation: Vec2::new(240.0, 80.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        });
        let _ = session.exec(AddObject {
            name: "MD".into(),
            object: NewObject::Markdown(Markdown::new("# Hi", "hi.md")),
            transform: Transform2D {
                translation: Vec2::new(0.0, 160.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        });
        let _ = session.exec(AddObject {
            name: "Todo".into(),
            object: NewObject::TodoList(TodoList::new()),
            transform: Transform2D {
                translation: Vec2::new(300.0, 160.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        });
        let _ = session.exec(AddObject {
            name: "Ascii".into(),
            object: NewObject::AsciiArtboard(AsciiArtboard::new()),
            transform: Transform2D {
                translation: Vec2::new(0.0, 400.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        });

        let opts = DocumentRasterOptions {
            scale: Some(1.0),
            padding: 10.0,
            background: Some(Rgba::new(1.0, 0.0, 0.0, 1.0)),
            ..DocumentRasterOptions::default()
        };
        let frame_out = rasterize_document_objects(session.document(), &[frame], &opts).unwrap();
        assert_eq!(frame_out.pixel_width, 220);
        assert_eq!(frame_out.pixel_height, 140);
        let decoded = decode_image_bytes(&frame_out.encoded_bytes).unwrap();
        // Top-left padding corner is filled with background red.
        assert_eq!(&decoded.rgba[0..4], &[255, 0, 0, 255]);

        let all_out = rasterize_document_objects(
            session.document(),
            &[],
            &DocumentRasterOptions {
                scale: Some(0.5),
                ..DocumentRasterOptions::default()
            },
        )
        .unwrap();
        assert!(all_out.encoded_bytes.starts_with(b"\x89PNG"));
    }

    #[test]
    fn rasterize_group_includes_internal_flow_and_excludes_external_flow() {
        use duckx_core::{AddFlow, Flow, FlowAnchor, FlowEnd, Group, Rgba, Transform2D, Vec2};

        let mut session = Session::new(Vec2::new(1000.0, 600.0));
        let OpResult::Done(group) = session.exec(AddObject {
            name: "Group 1".into(),
            object: NewObject::Group(Group::new(220.0, 100.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("group");
        };
        let mut rect_a = VectorPath::rectangle(40.0, 40.0, 0.0);
        rect_a.fill = Some(duckx_core::Paint::Solid(Rgba::new(0.2, 0.2, 0.2, 1.0)));
        let OpResult::Done(a) = session.exec(AddObject {
            name: "A".into(),
            object: NewObject::Path(rect_a),
            transform: Transform2D {
                translation: Vec2::new(10.0, 30.0),
                ..Transform2D::IDENTITY
            },
            parent: Some(group),
        }) else {
            panic!("a");
        };
        let mut rect_b = VectorPath::rectangle(40.0, 40.0, 0.0);
        rect_b.fill = Some(duckx_core::Paint::Solid(Rgba::new(0.2, 0.2, 0.2, 1.0)));
        let OpResult::Done(b) = session.exec(AddObject {
            name: "B".into(),
            object: NewObject::Path(rect_b),
            transform: Transform2D {
                translation: Vec2::new(170.0, 30.0),
                ..Transform2D::IDENTITY
            },
            parent: Some(group),
        }) else {
            panic!("b");
        };
        let mut ext_rect = VectorPath::rectangle(40.0, 40.0, 0.0);
        ext_rect.fill = Some(duckx_core::Paint::Solid(Rgba::new(0.0, 0.9, 0.0, 1.0)));
        let OpResult::Done(external) = session.exec(AddObject {
            name: "Ext".into(),
            object: NewObject::Path(ext_rect),
            transform: Transform2D {
                translation: Vec2::new(600.0, 30.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("external");
        };

        let mut internal_flow = Flow::new(
            FlowEnd::attached(a, FlowAnchor::Four(None)),
            FlowEnd::attached(b, FlowAnchor::Four(None)),
        );
        internal_flow.stroke = Rgba::new(1.0, 0.1, 0.1, 1.0);
        internal_flow.stroke_width = 6.0;
        let OpResult::Done(_) = session.exec(AddFlow {
            name: "Internal".into(),
            flow: internal_flow,
        }) else {
            panic!("internal flow");
        };

        let mut external_flow = Flow::new(
            FlowEnd::attached(b, FlowAnchor::Four(None)),
            FlowEnd::attached(external, FlowAnchor::Four(None)),
        );
        external_flow.stroke = Rgba::new(0.0, 0.0, 1.0, 1.0);
        external_flow.stroke_width = 6.0;
        let OpResult::Done(_) = session.exec(AddFlow {
            name: "External".into(),
            flow: external_flow,
        }) else {
            panic!("external flow");
        };

        let out = rasterize_document_objects(
            session.document(),
            &[group],
            &DocumentRasterOptions {
                scale: Some(1.0),
                padding: 8.0,
                background: Some(Rgba::new(1.0, 1.0, 1.0, 1.0)),
                ..DocumentRasterOptions::default()
            },
        )
        .unwrap();
        // Width must stay scoped to Group 1 (220 + padding), NOT stretch to External at x=600.
        assert!(
            out.pixel_width < 320,
            "export should not expand to external flow, got width={}",
            out.pixel_width
        );
        let decoded = decode_image_bytes(&out.encoded_bytes).unwrap();
        let has_red_flow = decoded
            .rgba
            .chunks_exact(4)
            .any(|p| p[0] > 200 && p[1] < 80 && p[2] < 80);
        let has_blue_flow = decoded
            .rgba
            .chunks_exact(4)
            .any(|p| p[2] > 200 && p[0] < 80 && p[1] < 80);
        assert!(has_red_flow, "internal red flow should be rendered in group export");
        assert!(!has_blue_flow, "external blue flow should not be rendered in group export");
    }

    #[test]
    fn clip_group_clips_vector_path_content_in_raster_export() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let mut big = VectorPath::rectangle(120.0, 120.0, 0.0);
        big.fill = Some(duckx_core::Paint::Solid(Rgba::new(1.0, 0.0, 0.0, 1.0)));
        big.stroke_width = 0.0;
        let OpResult::Done(content) = session.exec(AddObject {
            name: "BigRed".into(),
            object: NewObject::Path(big),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add content");
        };
        let mut circle = VectorPath::ellipse(80.0, 80.0);
        circle.fill = None;
        circle.stroke_width = 0.0;
        let OpResult::Done(mask) = session.exec(AddObject {
            name: "CircleMask".into(),
            object: NewObject::Path(circle),
            transform: Transform2D {
                translation: Vec2::new(20.0, 20.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add mask");
        };
        let OpResult::Done(clip) = session.exec(MakeClippingMask {
            ids: vec![content, mask],
        }) else {
            panic!("make clip");
        };

        let out = rasterize_document_objects(
            session.document(),
            &[clip],
            &DocumentRasterOptions {
                scale: Some(1.0),
                padding: 0.0,
                background: Some(Rgba::new(1.0, 1.0, 1.0, 1.0)),
                ..DocumentRasterOptions::default()
            },
        )
        .expect("rasterize clip group");
        assert!(
            out.pixel_width <= 84 && out.pixel_height <= 84,
            "bounds should match mask 80x80, got {}x{}",
            out.pixel_width,
            out.pixel_height
        );
        let img = image::load_from_memory(&out.encoded_bytes)
            .unwrap()
            .to_rgba8();
        let center = img.get_pixel(img.width() / 2, img.height() / 2).0;
        let corner = img.get_pixel(1, 1).0;
        assert!(
            center[0] > 200 && center[1] < 40 && center[2] < 40,
            "center inside circle mask should be red, got {center:?}"
        );
        assert!(
            corner[0] > 240 && corner[1] > 240 && corner[2] > 240,
            "corner outside circle mask should remain white, got {corner:?}"
        );
    }
}
