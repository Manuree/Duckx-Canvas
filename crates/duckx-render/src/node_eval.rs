//! Pull-based, per-node cached, cancellable background graph evaluation for Image nodes.
//!
//! Work is triggered from terminal sink nodes (such as [`NodeKind::ImageOutput`]),
//! runs off the UI thread on a bounded worker pool from immutable [`NodeEvalSnapshot`]s,
//! caches intermediate node results by `(node_id, input_fingerprint, params_hash, dims)`,
//! and checks `AtomicBool` cancellation flags every 64 rows for responsive scrubbing.

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

use duckx_core::{
    Aabb, AssetId, ChannelMode, CustomNodeData, Document, ImageInputSource, MAX_BLEND_LAYERS,
    MAX_CUSTOM_CHANNELS, NodeKind, NodeParams, ObjectId, OutputImageFormat, Payload,
    NoiseParams, PreviewResolution, ResizeFit, Rgba, SocketDir, SocketKey, SocketType,
    Transform2D, raster_pixel_size,
};
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::ImageEncoder;
#[cfg(test)]
use image::{DynamicImage, ImageFormat, RgbaImage};
#[cfg(test)]
use std::io::Cursor;

use crate::decode::{DecodedImage, ExtraChannel};
use crate::document_raster::{collect_document_raster_items, is_rasterizable};
use crate::image_export::{ImageEncodeOptions, save_image_atomic_no_mkdir};
use crate::node_ops::{self, COLOR_DEFAULT_SIZE, PixelRequest, RGB_NATIVE_SIZE};
use crate::photo_ops::{self, LinearRgbaBuffer, NodeScopeTelemetry};
use crate::rasterize::{RasterItem, RasterTextFont, rasterize_items_exact};

const STRIP_ROWS: u32 = 64;
const CACHE_MAX_BYTES: usize = 256 * 1024 * 1024;
const CACHE_MAX_ENTRIES: usize = 64;
pub const OUTPUT_PREVIEW_CACHE_MAX_EDGE: u32 = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NodeJobLane {
    Preview,
    FullSave,
    /// Full-resolution bake used to drop the sink image onto the canvas.
    Place,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NodeJobPriority {
    #[default]
    Interactive,
    Hydration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EvalResolution {
    Preview(PreviewResolution),
    Full,
}

#[derive(Clone, Debug)]
pub enum SourceImageInput {
    Decoded(Arc<DecodedImage>),
    Encoded(Arc<[u8]>),
    /// Read on the worker. The paired [`AssetId`] is a path/mtime/length fingerprint.
    File(PathBuf),
}

/// One image wire captured into a snapshot.
#[derive(Clone, Copy, Debug)]
pub struct ImageWire {
    pub to_socket: SocketKey,
    pub from_object: ObjectId,
    pub from_socket: SocketKey,
}

/// Canvas object baked into a Rasterize node at capture time.
#[derive(Clone, Debug)]
pub struct RasterBake {
    pub items: Vec<RasterItem>,
    pub fonts: Vec<RasterTextFont>,
    pub world_bounds: Aabb,
    pub full_width: u32,
    pub full_height: u32,
    pub source_id: ObjectId,
    /// [`Document::raster_source_stamp`] at capture. Covers child edits inside a group.
    pub source_stamp: u64,
}

/// Metadata for a [`NodeKind::TextToImage`] node wired directly from a [`NodeKind::ImageToAscii`] node.
#[derive(Clone, Debug)]
pub struct TtiAsciiWireSpec {
    pub fonts: Vec<RasterTextFont>,
    pub target_width: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct EvalNodeSpec {
    pub id: ObjectId,
    pub params: NodeParams,
    pub image_wires: Vec<ImageWire>,
    /// Non-image wires (e.g. `SocketType::Handle`, `Text`, `Number`) feeding from upstream nodes.
    pub value_wires: Vec<ImageWire>,
    /// Pre-evaluated lightweight upstream values feeding into a [`NodeParams::Custom`] node.
    pub custom_inputs: HashMap<SocketKey, CustomSocketValue>,
    pub scalar_inputs: HashMap<SocketKey, f32>,
    pub vec2_inputs: HashMap<SocketKey, (f32, f32)>,
    /// Set only for [`NodeKind::Rasterize`] and static [`NodeKind::TextToImage`].
    pub raster: Option<RasterBake>,
    /// Set when [`NodeKind::TextToImage`] is driven live from an upstream [`NodeKind::ImageToAscii`] node.
    pub tti_ascii_spec: Option<TtiAsciiWireSpec>,
}

/// Immutable, `Send`-safe snapshot of one sink's upstream subgraph.
#[derive(Clone, Debug)]
pub struct NodeEvalSnapshot {
    pub sink_id: ObjectId,
    pub nodes_topo: Vec<EvalNodeSpec>,
    pub source_images: HashMap<ObjectId, (AssetId, SourceImageInput)>,
    /// Image Input nodes in this subgraph that could not be opened.
    pub load_errors: HashMap<ObjectId, String>,
    pub resolution: EvalResolution,
    pub save_path: Option<PathBuf>,
    pub save_format: OutputImageFormat,
    /// When true and lane is `Preview`, worker encodes `final_image` into `encoded_asset`.
    pub encode_asset: bool,
    /// When true and lane is `Preview`, worker encodes a compact preview PNG for `.duckx` persistence.
    pub encode_preview_cache: bool,
}

impl NodeEvalSnapshot {
    /// Captures the upstream subgraph for `sink_id` without copying decoded pixel buffers.
    pub fn capture(
        doc: &Document,
        sink_id: ObjectId,
        resolution: EvalResolution,
        save_path: Option<PathBuf>,
        decoded_lookup: impl Fn(AssetId) -> Option<DecodedImage>,
    ) -> Option<Self> {
        Self::capture_with_fonts(doc, sink_id, resolution, save_path, decoded_lookup, &[])
    }

    /// Like [`Self::capture`], plus bundled font bytes for Rasterize / TextToImage text.
    pub fn capture_with_fonts(
        doc: &Document,
        sink_id: ObjectId,
        resolution: EvalResolution,
        save_path: Option<PathBuf>,
        decoded_lookup: impl Fn(AssetId) -> Option<DecodedImage>,
        extra_fonts: &[RasterTextFont],
    ) -> Option<Self> {
        Self::capture_inner(
            doc,
            sink_id,
            resolution,
            save_path,
            decoded_lookup,
            extra_fonts,
            false,
        )
    }

    /// Captures a full-resolution upstream subgraph rooted at a [`NodeKind::ImageToText`] node
    /// so OCR can run on any wired image or filter graph.
    pub fn capture_for_ocr_with_fonts(
        doc: &Document,
        node_id: ObjectId,
        decoded_lookup: impl Fn(AssetId) -> Option<DecodedImage>,
        extra_fonts: &[RasterTextFont],
    ) -> Option<Self> {
        Self::capture_inner(
            doc,
            node_id,
            EvalResolution::Full,
            None,
            decoded_lookup,
            extra_fonts,
            true,
        )
    }

    fn capture_inner(
        doc: &Document,
        sink_id: ObjectId,
        resolution: EvalResolution,
        save_path: Option<PathBuf>,
        decoded_lookup: impl Fn(AssetId) -> Option<DecodedImage>,
        extra_fonts: &[RasterTextFont],
        allow_ocr_root: bool,
    ) -> Option<Self> {
        let Some(Payload::Node(sink_node)) = doc.object_payload(sink_id) else {
            return None;
        };
        let is_valid_root = sink_node.kind().is_sink()
            || (allow_ocr_root && sink_node.kind() == NodeKind::ImageToText);
        if !is_valid_root {
            return None;
        }
        let sink_format = match &sink_node.params {
            NodeParams::ImageOutput(settings) => settings.format,
            _ => OutputImageFormat::default(),
        };
        let save_format = save_path
            .as_deref()
            .and_then(OutputImageFormat::from_path)
            .unwrap_or(sink_format);
        let subgraph = collect_image_upstream(doc, sink_id);
        let mut nodes_topo = Vec::new();
        let mut source_images = HashMap::new();
        let mut load_errors = HashMap::new();

        for obj_id in subgraph {
            let Some(payload) = doc.object_payload(obj_id) else {
                continue;
            };
            match payload {
                Payload::Image(img) => {
                    let input = if let Some(decoded) = decoded_lookup(img.asset) {
                        SourceImageInput::Decoded(Arc::new(decoded))
                    } else if let Some(bytes) = doc.asset_bytes(img.asset) {
                        SourceImageInput::Encoded(bytes)
                    } else {
                        return None;
                    };
                    source_images.insert(obj_id, (img.asset, input));
                }
                Payload::Node(node) => {
                    if node.kind() == NodeKind::ImageInput {
                        match prepare_image_input(doc, &node.params) {
                            Ok(prepared) => {
                                source_images.insert(obj_id, prepared);
                            }
                            Err(err) => {
                                load_errors.insert(obj_id, err);
                            }
                        }
                        continue;
                    }
                    if let NodeParams::Ai(ai) = &node.params {
                        if let Some(asset_id) = ai.last_image_asset {
                            if let Some(decoded) = decoded_lookup(asset_id) {
                                source_images.insert(
                                    obj_id,
                                    (asset_id, SourceImageInput::Decoded(Arc::new(decoded))),
                                );
                            } else if let Some(bytes) = doc.asset_bytes(asset_id) {
                                source_images
                                    .insert(obj_id, (asset_id, SourceImageInput::Encoded(bytes)));
                            } else {
                                load_errors.insert(
                                    obj_id,
                                    "AI node image asset is missing".to_string(),
                                );
                            }
                        } else if !ai.last_svg.trim().is_empty() {
                            let svg_bytes = ai.last_svg.as_bytes();
                            match crate::svg::parse_svg_tree(svg_bytes) {
                                Ok(tree) => {
                                    let size = tree.size();
                                    let (w, h) = (size.width().max(1.0), size.height().max(1.0));
                                    let max_edge = match resolution {
                                        EvalResolution::Preview(PreviewResolution::LongEdge(px)) => {
                                            px.clamp(16, 4096)
                                        }
                                        EvalResolution::Preview(PreviewResolution::Percent(_)) => {
                                            1024
                                        }
                                        EvalResolution::Full => 2048,
                                    };
                                    if let Some((rw, rh, mut bgra)) =
                                        crate::svg::rasterize_svg_bgra(
                                            &tree, w, h, 0.0, None, max_edge,
                                        )
                                    {
                                        // BGRA -> RGBA in place for DecodedImage.
                                        for px in bgra.chunks_exact_mut(4) {
                                            px.swap(0, 2);
                                        }
                                        let decoded =
                                            DecodedImage::new_rgba(rw, rh, Arc::from(bgra));
                                        let digest = duckx_core::content_digest(svg_bytes);
                                        source_images.insert(
                                            obj_id,
                                            (digest, SourceImageInput::Decoded(Arc::new(decoded))),
                                        );
                                    } else {
                                        load_errors.insert(
                                            obj_id,
                                            "AI node SVG could not be rasterized".to_string(),
                                        );
                                    }
                                }
                                Err(err) => {
                                    load_errors
                                        .insert(obj_id, format!("AI node SVG is invalid: {err}"));
                                }
                            }
                        } else {
                            load_errors.insert(
                                obj_id,
                                "AI node has no image output yet — run the AI node first"
                                    .to_string(),
                            );
                        }
                        continue;
                    }
                    if node.kind().is_lightweight() {
                        continue;
                    }
                    let mut raster = None;
                    let mut resolved_tti: Option<duckx_core::TextToImageParams> = None;
                    let mut tti_ascii_spec: Option<TtiAsciiWireSpec> = None;
                    if let NodeParams::Rasterize { scale } = &node.params {
                        match capture_rasterize(doc, obj_id, *scale, &decoded_lookup, extra_fonts) {
                            Ok(bake) => raster = Some(bake),
                            Err(err) => {
                                load_errors.insert(obj_id, err);
                            }
                        }
                    } else if let NodeParams::TextToImage(stored) = &node.params {
                        let resolved = doc.resolve_text_to_image(obj_id, stored);
                        let target_w = (resolved.width >= duckx_core::MIN_TEXT_IMAGE_DIM)
                            .then_some(resolved.width);
                        if let Some((art_id, ascii)) =
                            doc.connected_ascii_artboard_for_text_to_image(obj_id)
                        {
                            match build_ascii_artboard_bake(
                                art_id,
                                &ascii,
                                &resolved,
                                target_w,
                                extra_fonts,
                            ) {
                                Ok(bake) => {
                                    raster = Some(bake);
                                    resolved_tti = Some(resolved);
                                }
                                Err(err) => {
                                    load_errors.insert(obj_id, err);
                                }
                            }
                        } else if doc
                            .connected_image_to_ascii_for_text_to_image(obj_id)
                            .is_some()
                        {
                            tti_ascii_spec = Some(TtiAsciiWireSpec {
                                fonts: extra_fonts.to_vec(),
                                target_width: target_w,
                            });
                            resolved_tti = Some(resolved);
                        } else {
                            match build_text_to_image_bake(obj_id, &resolved, extra_fonts) {
                                Ok(bake) => {
                                    raster = Some(bake);
                                    resolved_tti = Some(resolved);
                                }
                                Err(err) => {
                                    load_errors.insert(obj_id, err);
                                }
                            }
                        }
                    }
                    let sockets = doc.object_sockets(obj_id);
                    let is_custom = node.kind() == NodeKind::Custom;
                    let mut image_wires = Vec::new();
                    let mut value_wires = Vec::new();
                    let mut custom_inputs = HashMap::new();
                    let mut scalar_inputs = HashMap::new();
                    let mut vec2_inputs = HashMap::new();
                    for (to_socket, from_object, from_socket) in doc.input_feeds(obj_id) {
                        let Some(def) = sockets
                            .iter()
                            .find(|d| d.key == to_socket && d.dir == SocketDir::In)
                        else {
                            continue;
                        };
                        let from_is_custom = matches!(
                            doc.object_payload(from_object),
                            Some(Payload::Node(n)) if n.kind() == NodeKind::Custom
                        );
                        match def.ty {
                            SocketType::Image => image_wires.push(ImageWire {
                                to_socket,
                                from_object,
                                from_socket,
                            }),
                            SocketType::Handle => value_wires.push(ImageWire {
                                to_socket,
                                from_object,
                                from_socket,
                            }),
                            SocketType::Number | SocketType::Bool => {
                                let from_is_image = doc
                                    .get_socket(from_object, from_socket, SocketDir::Out)
                                    .is_some_and(|src| src.ty == SocketType::Image);
                                if def.mask && from_is_image {
                                    image_wires.push(ImageWire {
                                        to_socket,
                                        from_object,
                                        from_socket,
                                    });
                                } else if is_custom && from_is_custom {
                                    value_wires.push(ImageWire {
                                        to_socket,
                                        from_object,
                                        from_socket,
                                    });
                                } else if let Some(val) =
                                    doc.eval_lightweight_output(from_object, from_socket)
                                {
                                    if def.ty == SocketType::Bool
                                        && let duckx_core::ScalarValue::Bool(b) = val
                                    {
                                        scalar_inputs.insert(to_socket, if b { 1.0 } else { 0.0 });
                                        if is_custom {
                                            custom_inputs
                                                .insert(to_socket, CustomSocketValue::Bool(b));
                                        }
                                    } else if let Some(num) = val.as_number() {
                                        scalar_inputs.insert(to_socket, num);
                                        if is_custom {
                                            custom_inputs
                                                .insert(to_socket, CustomSocketValue::Number(num));
                                        }
                                    }
                                }
                            }
                            SocketType::Vec2 => {
                                let from_is_image = doc
                                    .get_socket(from_object, from_socket, SocketDir::Out)
                                    .is_some_and(|src| src.ty == SocketType::Image);
                                if def.mask && from_is_image {
                                    image_wires.push(ImageWire {
                                        to_socket,
                                        from_object,
                                        from_socket,
                                    });
                                } else if is_custom && from_is_custom {
                                    value_wires.push(ImageWire {
                                        to_socket,
                                        from_object,
                                        from_socket,
                                    });
                                } else if let Some(val) =
                                    doc.eval_lightweight_output(from_object, from_socket)
                                    && let Some(v2) = val.as_vec2()
                                {
                                    vec2_inputs.insert(to_socket, v2);
                                    if is_custom {
                                        custom_inputs.insert(
                                            to_socket,
                                            CustomSocketValue::Json(serde_json::json!([v2.0, v2.1])),
                                        );
                                    }
                                }
                            }
                            SocketType::Color if is_custom => {
                                if from_is_custom {
                                    value_wires.push(ImageWire {
                                        to_socket,
                                        from_object,
                                        from_socket,
                                    });
                                } else if let Some(val) =
                                    extract_color_socket_json(doc, from_object, from_socket)
                                {
                                    custom_inputs
                                        .insert(to_socket, CustomSocketValue::Json(val));
                                }
                            }
                            SocketType::Path | SocketType::Object | SocketType::Style
                                if is_custom =>
                            {
                                if from_is_custom {
                                    value_wires.push(ImageWire {
                                        to_socket,
                                        from_object,
                                        from_socket,
                                    });
                                } else if let Some(val) =
                                    extract_canvas_socket_json(doc, from_object, def.ty)
                                {
                                    custom_inputs
                                        .insert(to_socket, CustomSocketValue::Json(val));
                                }
                            }
                            SocketType::Text
                                if tti_ascii_spec.is_some()
                                    && to_socket == SocketKey::TEXT
                                    && matches!(
                                        doc.object_payload(from_object),
                                        Some(Payload::Node(n)) if n.kind() == NodeKind::ImageToAscii
                                    ) =>
                            {
                                value_wires.push(ImageWire {
                                    to_socket,
                                    from_object,
                                    from_socket,
                                });
                            }
                            SocketType::Text if is_custom => {
                                if from_is_custom {
                                    value_wires.push(ImageWire {
                                        to_socket,
                                        from_object,
                                        from_socket,
                                    });
                                } else if let Some(duckx_core::ScalarValue::Text(s)) =
                                    doc.eval_lightweight_output(from_object, from_socket)
                                {
                                    custom_inputs
                                        .insert(to_socket, CustomSocketValue::Text(s));
                                }
                            }
                            _ if is_custom && from_is_custom => {
                                value_wires.push(ImageWire {
                                    to_socket,
                                    from_object,
                                    from_socket,
                                });
                            }
                            _ => {}
                        }
                    }
                    // Blank text wires (unit, background) are not scalar numbers.
                    // Bake the resolved page so the worker fills the wired size.
                    let mut params = node.params.clone();
                    if let Some(tti) = resolved_tti {
                        params = NodeParams::TextToImage(tti);
                    } else if params.kind() == NodeKind::Blank
                        && let Some(resolved) = doc.resolved_blank_params(obj_id)
                    {
                        params = resolved;
                    }
                    nodes_topo.push(EvalNodeSpec {
                        id: obj_id,
                        params,
                        image_wires,
                        value_wires,
                        custom_inputs,
                        scalar_inputs,
                        vec2_inputs,
                        raster,
                        tti_ascii_spec,
                    });
                }
                _ => {}
            }
        }

        Some(Self {
            sink_id,
            nodes_topo,
            source_images,
            load_errors,
            resolution,
            save_path,
            save_format,
            encode_asset: false,
            encode_preview_cache: false,
        })
    }

    /// Overrides the output encoding format used when saving `save_path`.
    pub fn with_save_format(mut self, save_format: OutputImageFormat) -> Self {
        self.save_format = save_format;
        self
    }

    /// Configures whether preview evaluation should also encode asset bytes on the worker.
    pub fn with_encode_asset(mut self, encode_asset: bool) -> Self {
        self.encode_asset = encode_asset;
        self
    }

    /// Configures whether preview evaluation should encode a compact PNG cache on the worker.
    pub fn with_encode_preview_cache(mut self, encode_preview_cache: bool) -> Self {
        self.encode_preview_cache = encode_preview_cache;
        self
    }
}

fn build_ascii_artboard_bake(
    source_id: ObjectId,
    ascii: &duckx_core::AsciiArtboard,
    params: &duckx_core::TextToImageParams,
    target_width: Option<u32>,
    extra_fonts: &[RasterTextFont],
) -> Result<RasterBake, String> {
    let gw = ascii.grid_width.max(1);
    let gh = ascii.grid_height.max(1);
    let cw = ascii.cell_width.max(1.0);
    let ch = ascii.cell_height.max(1.0);
    let pad = params.padding as f32;
    let lw = gw as f32 * cw + pad * 2.0;
    let lh = gh as f32 * ch + pad * 2.0;
    let (full_width, full_height) =
        duckx_core::ascii_artboard_image_dims(ascii, params.padding, target_width);

    let color = Rgba::new(
        params.color[0],
        params.color[1],
        params.color[2],
        params.color[3],
    );
    let bg_color = Rgba::new(
        params.bg_color[0],
        params.bg_color[1],
        params.bg_color[2],
        params.bg_color[3],
    );

    let mut stamp_hasher = std::collections::hash_map::DefaultHasher::new();
    gw.hash(&mut stamp_hasher);
    gh.hash(&mut stamp_hasher);
    cw.to_bits().hash(&mut stamp_hasher);
    ch.to_bits().hash(&mut stamp_hasher);
    ascii.font_size.to_bits().hash(&mut stamp_hasher);
    ascii.cells.as_ref().hash(&mut stamp_hasher);
    params.hash_bits(&mut stamp_hasher);
    full_width.hash(&mut stamp_hasher);
    full_height.hash(&mut stamp_hasher);
    let source_stamp = stamp_hasher.finish();

    let item = RasterItem {
        transform: Transform2D::IDENTITY,
        kind: crate::rasterize::RasterItemKind::AsciiGrid {
            cells: Arc::clone(&ascii.cells),
            grid_width: gw,
            grid_height: gh,
            cell_width: cw,
            cell_height: ch,
            font_size: ascii.font_size.max(1.0),
            color,
            bg_color,
            padding: pad,
            corner_radius: params.corner_radius as f32,
        },
    };
    let world_bounds = Aabb {
        min: duckx_core::Vec2::new(0.0, 0.0),
        max: duckx_core::Vec2::new(lw, lh),
    };
    Ok(RasterBake {
        items: vec![item],
        fonts: extra_fonts.to_vec(),
        world_bounds,
        full_width,
        full_height,
        source_id,
        source_stamp,
    })
}

fn build_text_to_image_bake(
    source_id: ObjectId,
    params: &duckx_core::TextToImageParams,
    extra_fonts: &[RasterTextFont],
) -> Result<RasterBake, String> {
    let params = params.sanitized();
    let default_font = "Google Sans".to_string();
    let opt_family = (!params.font_family.trim().is_empty()).then(|| params.font_family.trim());
    let w = if params.width > 0 {
        params.width
    } else if params.text.is_empty() {
        (params.padding * 2 + 16).clamp(
            duckx_core::MIN_TEXT_IMAGE_DIM,
            duckx_core::MAX_TEXT_IMAGE_DIM,
        )
    } else {
        let max_line = crate::text_engine::measure_text_max_line_width(
            &params.text,
            opt_family,
            params.font_size,
            params.font_weight as f32,
            params.italic,
            0.0,
            true,
            &default_font,
            extra_fonts,
        );
        (max_line + params.padding as f32 * 2.0 + 4.0)
            .ceil()
            .clamp(
                duckx_core::MIN_TEXT_IMAGE_DIM as f32,
                duckx_core::MAX_TEXT_IMAGE_DIM as f32,
            ) as u32
    };
    let mut text = duckx_core::Text {
        content: Arc::from(params.text.as_str()),
        width: w as f32,
        height: if params.height > 0 {
            params.height as f32
        } else {
            params.font_size * params.line_height + params.padding as f32 * 2.0
        },
        font_family: opt_family.map(Arc::from),
        font_size: params.font_size,
        line_height: (params.font_size * params.line_height).max(1.0),
        letter_spacing: 0.0,
        kerning: true,
        color: Rgba::new(
            params.color[0],
            params.color[1],
            params.color[2],
            params.color[3],
        ),
        fill: Rgba::new(
            params.bg_color[0],
            params.bg_color[1],
            params.bg_color[2],
            params.bg_color[3],
        ),
        stroke: Rgba::TRANSPARENT,
        stroke_width: 0.0,
        border_dashed: false,
        border_dash_length: 0.0,
        border_dash_gap: 0.0,
        corner_radius: params.corner_radius as f32,
        padding: params.padding as f32,
        weight: params.font_weight as f32,
        italic: params.italic,
        strikethrough: false,
        align: params.align,
        spans: Vec::new(),
        url: None,
    };

    let h = if params.height > 0 {
        params.height.clamp(
            duckx_core::MIN_TEXT_IMAGE_DIM,
            duckx_core::MAX_TEXT_IMAGE_DIM,
        )
    } else if params.text.is_empty() {
        (text.line_height + text.padding * 2.0).ceil().clamp(
            duckx_core::MIN_TEXT_IMAGE_DIM as f32,
            duckx_core::MAX_TEXT_IMAGE_DIM as f32,
        ) as u32
    } else {
        let measured_h = crate::text_engine::with_text_engine(extra_fonts, |fs, _| {
            let buf = crate::text_engine::build_text_buffer(fs, &text, &default_font);
            let mut max_y = 0.0f32;
            for run in buf.layout_runs() {
                max_y = max_y.max(run.line_top + run.line_height);
            }
            if max_y <= 0.0 {
                text.line_height
            } else {
                max_y
            }
        })
        .unwrap_or(text.line_height);
        (measured_h + text.padding * 2.0).ceil().clamp(
            duckx_core::MIN_TEXT_IMAGE_DIM as f32,
            duckx_core::MAX_TEXT_IMAGE_DIM as f32,
        ) as u32
    };
    text.height = h as f32;

    let mut stamp_hasher = std::collections::hash_map::DefaultHasher::new();
    params.hash_bits(&mut stamp_hasher);
    let source_stamp = stamp_hasher.finish();

    let item = RasterItem {
        transform: Transform2D::IDENTITY,
        kind: crate::rasterize::RasterItemKind::Text {
            text,
            default_font_family: default_font,
        },
    };
    let world_bounds = Aabb {
        min: duckx_core::Vec2::new(0.0, 0.0),
        max: duckx_core::Vec2::new(w as f32, h as f32),
    };

    Ok(RasterBake {
        items: vec![item],
        fonts: extra_fonts.to_vec(),
        world_bounds,
        full_width: w,
        full_height: h,
        source_id,
        source_stamp,
    })
}

fn capture_rasterize(
    doc: &Document,
    node_id: ObjectId,
    scale: f32,
    decoded_lookup: &impl Fn(AssetId) -> Option<DecodedImage>,
    extra_fonts: &[RasterTextFont],
) -> Result<RasterBake, String> {
    // A pinned path lands on Group Input. Follow the group's external wire to the real path.
    if let Some((source, _)) = doc.effective_input(node_id, SocketKey::PATH) {
        return capture_rasterize_path(doc, source, scale, extra_fonts);
    }
    let Some((source, _)) = doc.effective_input(node_id, SocketKey::OBJECT) else {
        return Err("No object connected".to_string());
    };
    capture_rasterize_object(doc, source, scale, decoded_lookup, extra_fonts)
}

fn capture_rasterize_path(
    doc: &Document,
    source_id: ObjectId,
    scale: f32,
    extra_fonts: &[RasterTextFont],
) -> Result<RasterBake, String> {
    let Some(payload) = doc.object_payload(source_id) else {
        return Err("Path cannot be rasterized".to_string());
    };
    if let Payload::Node(node) = &payload
        && let NodeParams::CreateOutline { split_by_color } = node.params
    {
        return capture_outline_path(doc, source_id, split_by_color, scale, extra_fonts);
    }
    if let Payload::Node(node) = &payload
        && matches!(node.params, NodeParams::FillStroke { .. })
    {
        return capture_fill_stroke_path(doc, source_id, scale, extra_fonts);
    }
    if let Payload::Node(node) = &payload
        && let NodeParams::Ai(ai) = &node.params
    {
        if ai.last_svg.trim().is_empty() {
            return Err("Run AI node (SVG output) first".to_string());
        }
        let svg_bytes = ai.last_svg.as_bytes();
        let (w, h) = crate::svg::svg_intrinsic_size(svg_bytes).unwrap_or((240.0, 240.0));
        let imported = crate::svg::svg_to_vector(svg_bytes, w, h, None)?;
        let fallback_fill = Rgba::new(0.25, 0.26, 0.30, 1.0);
        let items: Vec<RasterItem> = imported
            .items
            .into_iter()
            .map(|(_, path, transform)| RasterItem {
                transform,
                kind: crate::rasterize::RasterItemKind::Path {
                    path,
                    fallback_fill,
                },
            })
            .collect();
        if items.is_empty() {
            return Err("Path cannot be rasterized".to_string());
        }
        let world_bounds = duckx_core::Aabb {
            min: duckx_core::Vec2::new(0.0, 0.0),
            max: duckx_core::Vec2::new(w, h),
        };
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        source_id.hash(&mut hasher);
        ai.last_svg.hash(&mut hasher);
        return finish_raster_bake(
            source_id,
            hasher.finish(),
            world_bounds,
            scale,
            items,
            false,
            extra_fonts,
        );
    }
    if !is_rasterizable(&payload) {
        return Err("Path cannot be rasterized".to_string());
    }
    capture_rasterize_object(doc, source_id, scale, &|_| None, extra_fonts)
}

fn capture_outline_path(
    doc: &Document,
    outline_id: ObjectId,
    split_by_color: bool,
    scale: f32,
    extra_fonts: &[RasterTextFont],
) -> Result<RasterBake, String> {
    let Some((text_id, text)) = doc.connected_text_source(outline_id) else {
        return Err("Connect a Text source".to_string());
    };
    let transform = if matches!(doc.object_payload(text_id), Some(Payload::Text(_))) {
        doc.object(text_id)
            .map(|object| object.transform())
            .unwrap_or(Transform2D::IDENTITY)
    } else {
        Transform2D::IDENTITY
    };
    let imported = crate::text_outline::text_to_vector_in_world_with_options(
        &text,
        transform,
        "Google Sans",
        extra_fonts,
        split_by_color,
        true,
    )?;
    let fallback_fill = Rgba::new(0.25, 0.26, 0.30, 1.0);
    let items: Vec<RasterItem> = imported
        .items
        .into_iter()
        .map(|(_, path, transform)| RasterItem {
            transform,
            kind: crate::rasterize::RasterItemKind::Path {
                path,
                fallback_fill,
            },
        })
        .collect();
    if items.is_empty() {
        return Err("Path cannot be rasterized".to_string());
    }
    let Some(world_bounds) = doc.rasterize_path_source_bounds(outline_id) else {
        return Err("Path cannot be rasterized".to_string());
    };
    finish_raster_bake(
        text_id,
        outline_source_stamp(doc, text_id, &text),
        world_bounds,
        scale,
        items,
        false,
        extra_fonts,
    )
}

fn outline_source_stamp(doc: &Document, text_id: ObjectId, text: &duckx_core::Text) -> u64 {
    if matches!(doc.object_payload(text_id), Some(Payload::Text(_))) {
        return doc.raster_source_stamp(text_id);
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text_id.hash(&mut hasher);
    text.content.hash(&mut hasher);
    text.font_size.to_bits().hash(&mut hasher);
    text.width.to_bits().hash(&mut hasher);
    text.height.to_bits().hash(&mut hasher);
    hasher.finish()
}

fn capture_fill_stroke_path(
    doc: &Document,
    node_id: ObjectId,
    scale: f32,
    extra_fonts: &[RasterTextFont],
) -> Result<RasterBake, String> {
    let path = crate::styled_path_from_fill_stroke(doc, node_id, "Google Sans", extra_fonts)?;
    let world_bounds = crate::fill_stroke::fill_stroke_raster_bounds(&path);
    let items = vec![RasterItem {
        transform: Transform2D::IDENTITY,
        kind: crate::rasterize::RasterItemKind::Path {
            path,
            fallback_fill: Rgba::new(0.25, 0.26, 0.30, 1.0),
        },
    }];
    finish_raster_bake(
        node_id,
        crate::fill_stroke_source_stamp(doc, node_id),
        world_bounds,
        scale,
        items,
        false,
        extra_fonts,
    )
}

fn capture_rasterize_object(
    doc: &Document,
    source_id: ObjectId,
    scale: f32,
    decoded_lookup: &impl Fn(AssetId) -> Option<DecodedImage>,
    extra_fonts: &[RasterTextFont],
) -> Result<RasterBake, String> {
    let Some(payload) = doc.object_payload(source_id) else {
        return Err("Object cannot be rasterized".to_string());
    };
    if !is_rasterizable(&payload) {
        return Err("Object cannot be rasterized".to_string());
    }
    let Some(world_bounds) = doc.object_raster_bounds(source_id) else {
        return Err("Object cannot be rasterized".to_string());
    };
    let collected = collect_document_raster_items(
        doc,
        &[source_id],
        Rgba::new(0.25, 0.26, 0.30, 1.0),
        "Google Sans",
        decoded_lookup,
    )?;
    if collected.items.is_empty() {
        return Err("Object cannot be rasterized".to_string());
    }
    finish_raster_bake(
        source_id,
        doc.raster_source_stamp(source_id),
        world_bounds,
        scale,
        collected.items,
        collected.has_text,
        extra_fonts,
    )
}

fn finish_raster_bake(
    source_id: ObjectId,
    source_stamp: u64,
    world_bounds: duckx_core::Aabb,
    scale: f32,
    items: Vec<RasterItem>,
    has_text: bool,
    extra_fonts: &[RasterTextFont],
) -> Result<RasterBake, String> {
    let (full_width, full_height) = raster_pixel_size(world_bounds, scale);
    let fonts = if has_text {
        extra_fonts.to_vec()
    } else {
        Vec::new()
    };
    Ok(RasterBake {
        items,
        fonts,
        world_bounds,
        full_width,
        full_height,
        source_id,
        source_stamp,
    })
}

/// Collects only the image-carrying upstream subgraph for `sink_id` in topological order.
///
/// Scalar-only wires (such as `Output Image.Width` feeding a `Math` node) are evaluated
/// synchronously via `eval_lightweight_output`, so their upstream pixel graphs must not be
/// pulled into `nodes_topo`. Canvas `Payload::Image` nodes also act as leaf sources.
fn collect_image_upstream(doc: &Document, sink_id: ObjectId) -> Vec<ObjectId> {
    fn visit(
        doc: &Document,
        sink_id: ObjectId,
        id: ObjectId,
        visited: &mut HashSet<ObjectId>,
        stack: &mut HashSet<ObjectId>,
        order: &mut Vec<ObjectId>,
    ) {
        if visited.contains(&id) || !stack.insert(id) {
            return;
        }
        let Some(payload) = doc.object_payload(id) else {
            stack.remove(&id);
            return;
        };
        let is_image_leaf = id != sink_id && matches!(payload, Payload::Image(_));
        let is_custom = matches!(&payload, Payload::Node(n) if n.kind() == NodeKind::Custom);
        let is_text_to_image = matches!(&payload, Payload::Node(n) if n.kind() == NodeKind::TextToImage)
            && doc.connected_ascii_artboard_for_text_to_image(id).is_none();
        if !is_image_leaf {
            let sockets = doc.object_sockets(id);
            // `input_feeds` jumps a node-group port to the member that produces it.
            // Raw wires stop on the group card, which never stores an image.
            let mut feeds = doc.input_feeds(id);
            feeds.sort_by_key(|(to_socket, from_object, _)| {
                (to_socket.as_str(), from_object.index())
            });
            for (to_socket, from_object, from_socket) in feeds {
                let Some(def) = sockets
                    .iter()
                    .find(|d| d.key == to_socket && d.dir == SocketDir::In)
                else {
                    continue;
                };
                let carries_eval = match def.ty {
                    SocketType::Image | SocketType::Handle => true,
                    SocketType::Text if is_text_to_image && to_socket == SocketKey::TEXT => {
                        matches!(
                            doc.object_payload(from_object),
                            Some(Payload::Node(n)) if n.kind() == NodeKind::ImageToAscii
                        )
                    }
                    SocketType::Number | SocketType::Vec2 if def.mask => doc
                        .get_socket(from_object, from_socket, SocketDir::Out)
                        .is_some_and(|src| src.ty == SocketType::Image),
                    _ if is_custom => matches!(
                        doc.object_payload(from_object),
                        Some(Payload::Node(n)) if n.kind() == NodeKind::Custom
                    ),
                    _ => false,
                };
                if carries_eval {
                    visit(doc, sink_id, from_object, visited, stack, order);
                }
            }
        }
        stack.remove(&id);
        visited.insert(id);
        order.push(id);
    }

    let mut order = Vec::new();
    let mut visited = HashSet::new();
    let mut stack = HashSet::new();
    visit(doc, sink_id, sink_id, &mut visited, &mut stack, &mut order);
    order
}

fn prepare_image_input(
    doc: &Document,
    params: &NodeParams,
) -> Result<(AssetId, SourceImageInput), String> {
    let NodeParams::ImageInput { source } = params else {
        return Err("Image Input has no file".to_string());
    };
    match ImageInputSource::parse(source) {
        ImageInputSource::Empty => Err("Image Input has no file".to_string()),
        ImageInputSource::Path(path) => {
            let path = PathBuf::from(path);
            let asset = file_fingerprint(&path)?;
            Ok((asset, SourceImageInput::File(path)))
        }
        ImageInputSource::Canvas { index, generation } => {
            let Some(id) = duckx_core::ObjectId::from_parts(index, generation) else {
                return Err("Canvas image reference was not found".to_string());
            };
            let Some(Payload::Image(img)) = doc.object_payload(id) else {
                return Err("Canvas image reference was not found".to_string());
            };
            let Some(bytes) = doc.asset_bytes(img.asset) else {
                return Err("Canvas image has no pixel data".to_string());
            };
            Ok((img.asset, SourceImageInput::Encoded(bytes)))
        }
    }
}

fn file_fingerprint(path: &Path) -> Result<AssetId, String> {
    let meta =
        std::fs::metadata(path).map_err(|_| format!("Image file not found: {}", path.display()))?;
    if !meta.is_file() {
        return Err("Image Input source is not a file".to_string());
    }
    let mut buf = Vec::new();
    buf.extend_from_slice(path.to_string_lossy().as_bytes());
    buf.extend_from_slice(&meta.len().to_le_bytes());
    if let Ok(modified) = meta.modified()
        && let Ok(dur) = modified.duration_since(std::time::UNIX_EPOCH)
    {
        buf.extend_from_slice(&dur.as_nanos().to_le_bytes());
    }
    Ok(hash_32(&buf))
}

fn hash_32(bytes: &[u8]) -> AssetId {
    let mut out = [0u8; 32];
    for (i, chunk) in out.chunks_mut(8).enumerate() {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        i.hash(&mut hasher);
        bytes.hash(&mut hasher);
        chunk.copy_from_slice(&hasher.finish().to_le_bytes());
    }
    AssetId::from_digest(out)
}

/// Output grid produced when evaluating a [`NodeKind::ImageToAscii`] sink.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AsciiEvalOutput {
    pub width: usize,
    pub height: usize,
    pub cells: Vec<char>,
    pub resize_board: bool,
}

impl AsciiEvalOutput {
    /// Joins rows with trailing spaces trimmed and trailing blank rows dropped,
    /// matching `AsciiArtboard::copy_text_raw()`.
    pub fn to_plain_text(&self) -> String {
        let mut rows = Vec::with_capacity(self.height);
        for y in 0..self.height {
            let start = y * self.width;
            let end = (start + self.width).min(self.cells.len());
            if start >= self.cells.len() {
                break;
            }
            let row: String = self.cells[start..end].iter().collect();
            rows.push(row.trim_end().to_string());
        }
        while rows.last().is_some_and(String::is_empty) {
            rows.pop();
        }
        rows.join("\n")
    }
}

#[derive(Debug)]
pub enum NodeEvalEvent {
    Progress {
        sink_id: ObjectId,
        job_id: u64,
        lane: NodeJobLane,
        progress: f32,
        stage: String,
    },
    Preview {
        sink_id: ObjectId,
        job_id: u64,
        lane: NodeJobLane,
        image: DecodedImage,
    },
    Log {
        sink_id: ObjectId,
        job_id: u64,
        lane: NodeJobLane,
        node_title: String,
        message: String,
    },
    Finished {
        sink_id: ObjectId,
        job_id: u64,
        lane: NodeJobLane,
        image: DecodedImage,
        full_dims: (u32, u32),
        bgra: Option<Vec<u8>>,
        encoded_asset: Option<Vec<u8>>,
        preview_cache: Option<Vec<u8>>,
        saved_path: Option<PathBuf>,
        ascii_output: Option<AsciiEvalOutput>,
        node_telemetry: HashMap<ObjectId, Arc<NodeScopeTelemetry>>,
        elapsed_ms: u64,
    },
    Cancelled {
        sink_id: ObjectId,
        job_id: u64,
        lane: NodeJobLane,
    },
    Failed {
        sink_id: ObjectId,
        job_id: u64,
        lane: NodeJobLane,
        failed_node_id: Option<ObjectId>,
        error: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum CacheKey {
    Source {
        asset: AssetId,
        width: u32,
        height: u32,
    },
    Node {
        node_id: ObjectId,
        input_fp: u64,
        params_fp: u64,
        socket: SocketKey,
        width: u32,
        height: u32,
    },
}

const CUSTOM_CACHE_MAX_ENTRIES: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CustomCacheKey {
    type_id: String,
    input_fp: u64,
    params_fp: u64,
    model_fp: u64,
    runtime_epoch: u64,
}

struct CachedImage {
    image: Arc<DecodedImage>,
    linear: Option<Arc<LinearRgbaBuffer>>,
    telemetry: Option<Arc<NodeScopeTelemetry>>,
    fingerprint: u64,
    bytes: usize,
}

struct CachedCustomOutput {
    outputs: Vec<(SocketKey, CustomSocketValue)>,
}

#[derive(Default)]
struct NodeImageCache {
    entries: HashMap<CacheKey, CachedImage>,
    lru: VecDeque<CacheKey>,
    total_bytes: usize,
    custom_entries: HashMap<CustomCacheKey, CachedCustomOutput>,
    custom_lru: VecDeque<CustomCacheKey>,
}

impl NodeImageCache {
    fn get(&mut self, key: &CacheKey) -> Option<(Arc<DecodedImage>, u64)> {
        let entry = self.entries.get(key)?;
        let out = (Arc::clone(&entry.image), entry.fingerprint);
        if let Some(pos) = self.lru.iter().position(|k| k == key) {
            self.lru.remove(pos);
        }
        self.lru.push_back(key.clone());
        Some(out)
    }

    fn get_photo(
        &mut self,
        key: &CacheKey,
    ) -> Option<(
        Arc<DecodedImage>,
        Option<Arc<LinearRgbaBuffer>>,
        Option<Arc<NodeScopeTelemetry>>,
        u64,
    )> {
        let entry = self.entries.get(key)?;
        let out = (
            Arc::clone(&entry.image),
            entry.linear.clone(),
            entry.telemetry.clone(),
            entry.fingerprint,
        );
        if let Some(pos) = self.lru.iter().position(|k| k == key) {
            self.lru.remove(pos);
        }
        self.lru.push_back(key.clone());
        Some(out)
    }

    fn insert(&mut self, key: CacheKey, image: Arc<DecodedImage>, fingerprint: u64) {
        self.insert_full(key, image, None, None, fingerprint);
    }

    fn insert_full(
        &mut self,
        key: CacheKey,
        image: Arc<DecodedImage>,
        linear: Option<Arc<LinearRgbaBuffer>>,
        telemetry: Option<Arc<NodeScopeTelemetry>>,
        fingerprint: u64,
    ) {
        let lin_bytes = linear.as_ref().map(|l| l.rgba.len() * 4).unwrap_or(0);
        let bytes = image.byte_len() + lin_bytes;
        if bytes > CACHE_MAX_BYTES {
            return;
        }
        if let Some(old) = self.entries.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
            if let Some(pos) = self.lru.iter().position(|k| k == &key) {
                self.lru.remove(pos);
            }
        }
        while (self.total_bytes + bytes > CACHE_MAX_BYTES
            || self.entries.len() >= CACHE_MAX_ENTRIES)
            && let Some(evict_key) = self.lru.pop_front()
        {
            if let Some(evicted) = self.entries.remove(&evict_key) {
                self.total_bytes = self.total_bytes.saturating_sub(evicted.bytes);
            }
        }
        self.total_bytes += bytes;
        self.lru.push_back(key.clone());
        self.entries.insert(
            key,
            CachedImage {
                image,
                linear,
                telemetry,
                fingerprint,
                bytes,
            },
        );
    }

    fn get_custom(&mut self, key: &CustomCacheKey) -> Option<Vec<(SocketKey, CustomSocketValue)>> {
        let entry = self.custom_entries.get(key)?;
        let out = entry.outputs.clone();
        if let Some(pos) = self.custom_lru.iter().position(|k| k == key) {
            self.custom_lru.remove(pos);
        }
        self.custom_lru.push_back(key.clone());
        Some(out)
    }

    fn insert_custom(
        &mut self,
        key: CustomCacheKey,
        outputs: Vec<(SocketKey, CustomSocketValue)>,
    ) {
        if self.custom_entries.remove(&key).is_some()
            && let Some(pos) = self.custom_lru.iter().position(|k| k == &key)
        {
            self.custom_lru.remove(pos);
        }
        while self.custom_entries.len() >= CUSTOM_CACHE_MAX_ENTRIES
            && let Some(evict) = self.custom_lru.pop_front()
        {
            self.custom_entries.remove(&evict);
        }
        self.custom_lru.push_back(key.clone());
        self.custom_entries
            .insert(key, CachedCustomOutput { outputs });
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.lru.clear();
        self.total_bytes = 0;
        self.custom_entries.clear();
        self.custom_lru.clear();
    }
}

struct EvalJob {
    job_id: u64,
    lane: NodeJobLane,
    priority: NodeJobPriority,
    snapshot: NodeEvalSnapshot,
    cancel: Arc<AtomicBool>,
}

fn enqueue_eval_job(queue: &mut VecDeque<EvalJob>, job: EvalJob) {
    match job.priority {
        NodeJobPriority::Hydration => queue.push_back(job),
        NodeJobPriority::Interactive => {
            if let Some(pos) = queue
                .iter()
                .position(|q| q.priority == NodeJobPriority::Hydration)
            {
                queue.insert(pos, job);
            } else {
                queue.push_back(job);
            }
        }
    }
}

#[derive(Default)]
struct QueueState {
    queue: VecDeque<EvalJob>,
    shutdown: bool,
}

/// Typed runtime value flowing across [`NodeParams::Custom`] sockets (images, opaque worker
/// handles such as `MODEL`/`CLIP`/`VAE`/`LATENT`, text prompts, scalars, booleans, or JSON).
#[derive(Clone, Debug)]
pub enum CustomSocketValue {
    Image(Arc<DecodedImage>),
    Handle(String),
    Text(String),
    Number(f32),
    Bool(bool),
    Json(serde_json::Value),
}

impl CustomSocketValue {
    /// Deterministic content fingerprint used to key downstream content-addressed node caches.
    pub fn fingerprint(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        std::mem::discriminant(self).hash(&mut h);
        match self {
            Self::Image(img) => {
                img.width.hash(&mut h);
                img.height.hash(&mut h);
                img.rgba.len().hash(&mut h);
                // Sample up to 64 evenly spaced bytes + full prefix/suffix for fast fingerprinting.
                let len = img.rgba.len();
                if len <= 256 {
                    img.rgba.hash(&mut h);
                } else {
                    img.rgba[..64].hash(&mut h);
                    img.rgba[len - 64..].hash(&mut h);
                    let stride = (len / 64).max(1);
                    for idx in (0..len).step_by(stride).take(64) {
                        img.rgba[idx].hash(&mut h);
                    }
                }
            }
            Self::Handle(id) => id.hash(&mut h),
            Self::Text(s) => s.hash(&mut h),
            Self::Number(n) => n.to_bits().hash(&mut h),
            Self::Bool(b) => b.hash(&mut h),
            Self::Json(v) => {
                if let Ok(s) = serde_json::to_string(v) {
                    s.hash(&mut h);
                }
            }
        }
        h.finish()
    }
}

/// Inputs supplied to a pluggable [`CustomNodeExecutor`] (for Python plugins / extensions).
pub struct CustomNodeEvalInput<'a> {
    pub node_id: ObjectId,
    pub data: &'a CustomNodeData,
    pub images: &'a HashMap<SocketKey, Arc<DecodedImage>>,
    pub scalars: &'a HashMap<SocketKey, f32>,
    /// All resolved typed inputs (including `Handle`, `Text`, `Number`, `Bool`, `Json`, and `Image`).
    pub values: &'a HashMap<SocketKey, CustomSocketValue>,
    pub resolution: EvalResolution,
    pub cancel: &'a AtomicBool,
    /// Optional live progress reporter (`fraction: 0.0..=1.0`, `stage`).
    pub progress: Option<&'a (dyn Fn(f32, &str) + Send + Sync)>,
    /// Optional live intermediate preview frame reporter (for `ctx.preview()`).
    pub preview: Option<&'a (dyn Fn(&DecodedImage) + Send + Sync)>,
    /// Optional live log message reporter (for `ctx.log()`).
    pub log: Option<&'a (dyn Fn(&str) + Send + Sync)>,
}

/// Evaluates a single [`NodeKind::Custom`] node (and any upstream custom/handle/lightweight
/// inputs) directly without requiring an [`NodeKind::ImageOutput`] sink in the document.
///
/// Useful for Python add-on nodes whose outputs are `Text`, `Number`, `Bool`, `Handle`, `Vec2`,
/// `Path`, `Object`, `Style`, or `Json`.
pub fn eval_custom_node_blocking(
    doc: &Document,
    node_id: ObjectId,
    executor: &dyn CustomNodeExecutor,
) -> Result<Vec<(SocketKey, CustomSocketValue)>, String> {
    let mut memo: HashMap<ObjectId, Vec<(SocketKey, CustomSocketValue)>> = HashMap::new();
    let mut visiting: HashSet<ObjectId> = HashSet::new();
    let cancel = AtomicBool::new(false);
    eval_custom_node_recursive(doc, node_id, executor, &cancel, &mut memo, &mut visiting)
}

fn eval_custom_node_recursive(
    doc: &Document,
    node_id: ObjectId,
    executor: &dyn CustomNodeExecutor,
    cancel: &AtomicBool,
    memo: &mut HashMap<ObjectId, Vec<(SocketKey, CustomSocketValue)>>,
    visiting: &mut HashSet<ObjectId>,
) -> Result<Vec<(SocketKey, CustomSocketValue)>, String> {
    if let Some(cached) = memo.get(&node_id) {
        return Ok(cached.clone());
    }
    if !visiting.insert(node_id) {
        return Err("Cycle detected while evaluating custom node graph".to_string());
    }
    let Some(Payload::Node(node)) = doc.object_payload(node_id) else {
        visiting.remove(&node_id);
        return Err("Target object is not a node".to_string());
    };
    let duckx_core::NodeParams::Custom(custom) = &node.params else {
        visiting.remove(&node_id);
        return Err("Target node is not a custom plugin node".to_string());
    };

    let sockets = doc.object_sockets(node_id);
    let mut values: HashMap<SocketKey, CustomSocketValue> = HashMap::new();
    let mut images: HashMap<SocketKey, Arc<DecodedImage>> = HashMap::new();
    let mut scalars: HashMap<SocketKey, f32> = HashMap::new();

    for (to_socket, from_object, from_socket) in doc.input_feeds(node_id) {
        let Some(def) = sockets
            .iter()
            .find(|d| d.key == to_socket && d.dir == SocketDir::In)
        else {
            continue;
        };
        let from_is_custom = matches!(
            doc.object_payload(from_object),
            Some(Payload::Node(n)) if n.kind() == NodeKind::Custom
        );
        if from_is_custom {
            let upstream = eval_custom_node_recursive(doc, from_object, executor, cancel, memo, visiting)?;
            if let Some((_, val)) = upstream.into_iter().find(|(k, _)| *k == from_socket) {
                if let CustomSocketValue::Image(img) = &val {
                    images.insert(to_socket, Arc::clone(img));
                } else if let CustomSocketValue::Number(n) = &val {
                    scalars.insert(to_socket, *n);
                }
                values.insert(to_socket, val);
            }
            continue;
        }
        match def.ty {
            SocketType::Number => {
                if let Some(n) = doc
                    .eval_lightweight_output(from_object, from_socket)
                    .and_then(|v| v.as_number())
                {
                    scalars.insert(to_socket, n);
                    values.insert(to_socket, CustomSocketValue::Number(n));
                }
            }
            SocketType::Bool => {
                if let Some(duckx_core::ScalarValue::Bool(b)) =
                    doc.eval_lightweight_output(from_object, from_socket)
                {
                    scalars.insert(to_socket, if b { 1.0 } else { 0.0 });
                    values.insert(to_socket, CustomSocketValue::Bool(b));
                }
            }
            SocketType::Text => {
                if let Some(duckx_core::ScalarValue::Text(s)) =
                    doc.eval_lightweight_output(from_object, from_socket)
                {
                    values.insert(to_socket, CustomSocketValue::Text(s));
                }
            }
            SocketType::Vec2 => {
                if let Some(v2) = doc
                    .eval_lightweight_output(from_object, from_socket)
                    .and_then(|v| v.as_vec2())
                {
                    values.insert(
                        to_socket,
                        CustomSocketValue::Json(serde_json::json!([v2.0, v2.1])),
                    );
                }
            }
            SocketType::Color => {
                if let Some(val) = extract_color_socket_json(doc, from_object, from_socket) {
                    values.insert(to_socket, CustomSocketValue::Json(val));
                }
            }
            SocketType::Path | SocketType::Object | SocketType::Style => {
                if let Some(val) = extract_canvas_socket_json(doc, from_object, def.ty) {
                    values.insert(to_socket, CustomSocketValue::Json(val));
                }
            }
            _ => {}
        }
    }

    let produced = executor.evaluate_hybrid(CustomNodeEvalInput {
        node_id,
        data: custom,
        images: &images,
        scalars: &scalars,
        values: &values,
        resolution: EvalResolution::Full,
        cancel,
        progress: None,
        preview: None,
        log: None,
    });
    visiting.remove(&node_id);
    let out = produced?;
    memo.insert(node_id, out.clone());
    Ok(out)
}

fn paint_socket_json(paint: &duckx_core::Paint) -> serde_json::Value {
    match paint {
        duckx_core::Paint::Solid(c) => serde_json::json!([c.r, c.g, c.b, c.a]),
        other => serde_json::to_value(other).unwrap_or(serde_json::Value::Null),
    }
}

fn extract_color_socket_json(
    doc: &Document,
    object_id: ObjectId,
    from_socket: SocketKey,
) -> Option<serde_json::Value> {
    if let Some(c) = doc.eval_color_output(object_id, from_socket) {
        return Some(serde_json::json!([c.r, c.g, c.b, c.a]));
    }
    let payload = doc.object_payload(object_id)?;
    match payload {
        Payload::Node(n) => match &n.params {
            duckx_core::NodeParams::Color { r, g, b, a, .. } => {
                Some(serde_json::json!([r, g, b, a]))
            }
            _ => None,
        },
        Payload::Path(p) => p
            .fill
            .as_ref()
            .map(|paint| {
                let c = paint.representative_rgba();
                serde_json::json!([c.r, c.g, c.b, c.a])
            }),
        Payload::Frame(f) => Some(serde_json::json!([f.fill.r, f.fill.g, f.fill.b, f.fill.a])),
        Payload::Text(t) => Some(serde_json::json!([t.color.r, t.color.g, t.color.b, t.color.a])),
        _ => None,
    }
}

fn extract_canvas_socket_json(
    doc: &Document,
    object_id: ObjectId,
    ty: SocketType,
) -> Option<serde_json::Value> {
    let obj = doc.object(object_id)?;
    let payload = doc.object_payload(object_id)?;
    let size = payload.size();
    match ty {
        SocketType::Object => Some(serde_json::json!({
            "key": obj.key(),
            "name": obj.name(),
            "kind": duckx_core::schema::payload_kind(&payload),
            "size": [size.x, size.y],
        })),
        SocketType::Path => {
            if let Payload::Path(p) = &payload {
                let point_count: usize = p
                    .geometry
                    .subpaths
                    .iter()
                    .map(|sp| sp.points.len())
                    .sum();
                let closed = p.geometry.subpaths.iter().all(|sp| sp.closed);
                let fill = p.fill.as_ref().map(paint_socket_json);
                let stroke = paint_socket_json(&p.stroke);
                Some(serde_json::json!({
                    "key": obj.key(),
                    "name": obj.name(),
                    "width": size.x,
                    "height": size.y,
                    "closed": closed,
                    "subpath_count": p.geometry.subpaths.len(),
                    "point_count": point_count,
                    "fill": fill,
                    "stroke": stroke,
                    "stroke_width": p.stroke_width,
                }))
            } else {
                Some(serde_json::json!({
                    "key": obj.key(),
                    "name": obj.name(),
                    "width": size.x,
                    "height": size.y,
                }))
            }
        }
        SocketType::Style => match &payload {
            Payload::Path(p) => {
                let fill = p.fill.as_ref().map(paint_socket_json);
                let stroke = paint_socket_json(&p.stroke);
                Some(serde_json::json!({
                    "fill": fill,
                    "stroke": stroke,
                    "stroke_width": p.stroke_width,
                    "corner_radius": p.corner_radius,
                }))
            }
            Payload::Frame(f) => Some(serde_json::json!({
                "fill": [f.fill.r, f.fill.g, f.fill.b, f.fill.a],
                "stroke": [f.stroke.r, f.stroke.g, f.stroke.b, f.stroke.a],
                "stroke_width": f.stroke_width,
                "corner_radius": f.corner_radius,
            })),
            Payload::Text(t) => Some(serde_json::json!({
                "color": [t.color.r, t.color.g, t.color.b, t.color.a],
                "fill": [t.fill.r, t.fill.g, t.fill.b, t.fill.a],
                "font_size": t.font_size,
                "line_height": t.line_height,
            })),
            _ => None,
        },
        _ => None,
    }
}

/// Pluggable evaluator for [`NodeParams::Custom`] nodes.
pub trait CustomNodeExecutor: Send + Sync {
    /// Legacy image-only evaluation hook. Override [`Self::evaluate_hybrid`] to produce typed
    /// [`CustomSocketValue`] outputs (such as `Handle`, `Text`, and `Image`).
    fn evaluate(
        &self,
        input: CustomNodeEvalInput<'_>,
    ) -> Result<Vec<(SocketKey, Arc<DecodedImage>)>, String>;

    /// Hybrid evaluation hook supporting both `Image` and non-image (`Handle`, `Text`, `Number`,
    /// `Bool`, `Json`) socket outputs. Defaults to delegating to [`Self::evaluate`].
    fn evaluate_hybrid(
        &self,
        input: CustomNodeEvalInput<'_>,
    ) -> Result<Vec<(SocketKey, CustomSocketValue)>, String> {
        self.evaluate(input).map(|imgs| {
            imgs.into_iter()
                .map(|(k, img)| (k, CustomSocketValue::Image(img)))
                .collect()
        })
    }

    /// Returns a content fingerprint (e.g. file size + mtime) for a `CustomParamKind::ModelFile`
    /// so replacing weights on disk invalidates the content-addressed node cache automatically.
    fn model_fingerprint(&self, _category: &str, _relative_path: &str) -> Option<u64> {
        None
    }

    /// Monotonic runtime epoch incremented whenever opaque worker handles are cleared
    /// (e.g. worker restart or VRAM unload). Included in `CustomCacheKey` so stale handles
    /// are never reused across worker lifecycles.
    fn runtime_epoch(&self) -> u64 {
        0
    }
}

/// Opaque cloneable handle to a [`NodeEvalEngine`]'s intermediate node LRU cache.
///
/// Allows background Live Bridge `RenderNode` evaluations to reuse warm intermediate
/// buffers produced by interactive desktop node processing.
#[derive(Clone)]
pub struct SharedNodeCache(Arc<Mutex<NodeImageCache>>);

#[derive(Clone)]
struct NodeEventTx {
    tx: mpsc::Sender<NodeEvalEvent>,
    ready: Arc<AtomicBool>,
}

impl NodeEventTx {
    fn send(&self, event: NodeEvalEvent) -> Result<(), mpsc::SendError<NodeEvalEvent>> {
        let res = self.tx.send(event);
        if res.is_ok() {
            self.ready.store(true, Ordering::Release);
        }
        res
    }
}

/// Persistent worker pool and per-node LRU cache for async graph evaluation.
pub struct NodeEvalEngine {
    next_job_id: u64,
    active_cancels: HashMap<(ObjectId, NodeJobLane), (u64, Arc<AtomicBool>)>,
    shared: Arc<(Mutex<QueueState>, Condvar)>,
    cache: Arc<Mutex<NodeImageCache>>,
    custom_executor: Arc<Mutex<Option<Arc<dyn CustomNodeExecutor>>>>,
    tx: NodeEventTx,
    events_ready: Arc<AtomicBool>,
    rx: Receiver<NodeEvalEvent>,
    workers: Vec<JoinHandle<()>>,
}

impl Default for NodeEvalEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl NodeEvalEngine {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let events_ready = Arc::new(AtomicBool::new(false));
        Self {
            next_job_id: 0,
            active_cancels: HashMap::new(),
            shared: Arc::new((Mutex::new(QueueState::default()), Condvar::new())),
            cache: Arc::new(Mutex::new(NodeImageCache::default())),
            custom_executor: Arc::new(Mutex::new(None)),
            tx: NodeEventTx {
                tx,
                ready: Arc::clone(&events_ready),
            },
            events_ready,
            rx,
            workers: Vec::new(),
        }
    }

    /// Returns a cloneable handle to the engine's intermediate node image cache.
    pub fn shared_cache(&self) -> SharedNodeCache {
        SharedNodeCache(Arc::clone(&self.cache))
    }

    /// Lock-free hint indicating at least one worker event is waiting to be drained by [`Self::poll`].
    pub fn has_pending_events(&self) -> bool {
        self.events_ready.load(Ordering::Acquire)
    }

    /// Registers or clears the executor used to evaluate [`NodeParams::Custom`] nodes.
    pub fn set_custom_executor(&mut self, executor: Option<Arc<dyn CustomNodeExecutor>>) {
        if let Ok(mut slot) = self.custom_executor.lock() {
            *slot = executor;
        }
        self.invalidate_cache();
    }

    fn ensure_workers(&mut self) {
        if !self.workers.is_empty() {
            return;
        }
        let count = std::thread::available_parallelism()
            .map(|n| (n.get() / 2).clamp(1, 2))
            .unwrap_or(1);
        for idx in 0..count {
            let shared = Arc::clone(&self.shared);
            let cache = Arc::clone(&self.cache);
            let custom_executor = Arc::clone(&self.custom_executor);
            let tx = self.tx.clone();
            let handle = std::thread::Builder::new()
                .name(format!("duckx-node-eval-{idx}"))
                .stack_size(4 * 1024 * 1024)
                .spawn(move || worker_loop(&shared, &cache, &custom_executor, &tx))
                .expect("spawn node eval worker");
            self.workers.push(handle);
        }
    }

    /// Submits an evaluation job for `(snapshot.sink_id, lane)`, immediately cancelling
    /// any previous queued or in-flight job for that same sink and lane.
    pub fn submit(
        &mut self,
        lane: NodeJobLane,
        snapshot: NodeEvalSnapshot,
    ) -> (u64, Arc<AtomicBool>) {
        self.submit_with_priority(lane, NodeJobPriority::Interactive, snapshot)
    }

    /// Submits an evaluation job with explicit scheduling [`NodeJobPriority`].
    pub fn submit_with_priority(
        &mut self,
        lane: NodeJobLane,
        priority: NodeJobPriority,
        snapshot: NodeEvalSnapshot,
    ) -> (u64, Arc<AtomicBool>) {
        self.ensure_workers();
        let sink_id = snapshot.sink_id;
        if let Some((_, old_cancel)) = self.active_cancels.remove(&(sink_id, lane)) {
            old_cancel.store(true, Ordering::Relaxed);
        }
        self.next_job_id = self.next_job_id.saturating_add(1);
        let job_id = self.next_job_id;
        let cancel = Arc::new(AtomicBool::new(false));
        self.active_cancels
            .insert((sink_id, lane), (job_id, Arc::clone(&cancel)));

        let (lock, cvar) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            for queued in &state.queue {
                if queued.snapshot.sink_id == sink_id && queued.lane == lane {
                    queued.cancel.store(true, Ordering::Relaxed);
                }
            }
            state
                .queue
                .retain(|q| !(q.snapshot.sink_id == sink_id && q.lane == lane));
            enqueue_eval_job(
                &mut state.queue,
                EvalJob {
                    job_id,
                    lane,
                    priority,
                    snapshot,
                    cancel: Arc::clone(&cancel),
                },
            );
            cvar.notify_one();
        }
        (job_id, cancel)
    }

    /// Cancels both preview and full-save jobs for `sink_id`.
    pub fn cancel_sink(&mut self, sink_id: ObjectId) {
        for lane in [
            NodeJobLane::Preview,
            NodeJobLane::FullSave,
            NodeJobLane::Place,
        ] {
            if let Some((_, cancel)) = self.active_cancels.remove(&(sink_id, lane)) {
                cancel.store(true, Ordering::Relaxed);
            }
        }
        let (lock, _) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            for queued in &state.queue {
                if queued.snapshot.sink_id == sink_id {
                    queued.cancel.store(true, Ordering::Relaxed);
                }
            }
            state.queue.retain(|q| q.snapshot.sink_id != sink_id);
        }
    }

    /// Cancels a specific job by `job_id`.
    pub fn cancel_job(&mut self, job_id: u64) {
        self.active_cancels.retain(|_, (id, cancel)| {
            if *id == job_id {
                cancel.store(true, Ordering::Relaxed);
                false
            } else {
                true
            }
        });
        let (lock, _) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.queue.retain(|q| q.job_id != job_id);
        }
    }

    /// Cancels all queued and running jobs.
    pub fn cancel_all(&mut self) {
        for (_, (_, cancel)) in self.active_cancels.drain() {
            cancel.store(true, Ordering::Relaxed);
        }
        let (lock, _) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            for q in state.queue.drain(..) {
                q.cancel.store(true, Ordering::Relaxed);
            }
        }
    }

    /// Clears the intermediate node image cache (e.g., on document switch).
    pub fn invalidate_cache(&mut self) {
        if let Ok(mut cache) = self.cache.lock() {
            cache.clear();
        }
    }

    pub fn has_pending(&self) -> bool {
        !self.active_cancels.is_empty()
    }

    /// Drains all pending worker events. Safe to call every UI frame.
    pub fn poll(&mut self) -> Vec<NodeEvalEvent> {
        self.events_ready.store(false, Ordering::Release);
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            match &ev {
                NodeEvalEvent::Finished {
                    sink_id,
                    job_id,
                    lane,
                    ..
                }
                | NodeEvalEvent::Cancelled {
                    sink_id,
                    job_id,
                    lane,
                }
                | NodeEvalEvent::Failed {
                    sink_id,
                    job_id,
                    lane,
                    ..
                } => {
                    if let Some((active_id, _)) = self.active_cancels.get(&(*sink_id, *lane))
                        && *active_id == *job_id
                    {
                        self.active_cancels.remove(&(*sink_id, *lane));
                    }
                }
                NodeEvalEvent::Progress { .. }
                | NodeEvalEvent::Preview { .. }
                | NodeEvalEvent::Log { .. } => {}
            }
            out.push(ev);
        }
        out
    }
}

impl Drop for NodeEvalEngine {
    fn drop(&mut self) {
        self.cancel_all();
        let (lock, cvar) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.shutdown = true;
            cvar.notify_all();
        }
        for handle in self.workers.drain(..) {
            let _ = handle.join();
        }
    }
}

fn worker_loop(
    shared: &Arc<(Mutex<QueueState>, Condvar)>,
    cache: &Arc<Mutex<NodeImageCache>>,
    custom_executor: &Arc<Mutex<Option<Arc<dyn CustomNodeExecutor>>>>,
    tx: &NodeEventTx,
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
                if let Some(job) = state.queue.pop_front() {
                    break job;
                }
                let Ok(guard) = cvar.wait(state) else {
                    return;
                };
                state = guard;
            }
        };

        if job.cancel.load(Ordering::Relaxed) {
            let _ = tx.send(NodeEvalEvent::Cancelled {
                sink_id: job.snapshot.sink_id,
                job_id: job.job_id,
                lane: job.lane,
            });
            continue;
        }

        let started = Instant::now();
        let executor = custom_executor.lock().ok().and_then(|g| g.clone());
        let eval_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            execute_snapshot_with_epoch_retry(
                &job.snapshot,
                job.lane,
                &job.cancel,
                cache,
                executor.as_deref(),
                Some((tx, job.job_id)),
            )
        }))
        .unwrap_or_else(|_| {
            Err(EvalFailure {
                node_id: Some(job.snapshot.sink_id),
                message: "Node evaluation panicked".to_string(),
            })
        });
        // Load the flag after the job returns. A parameter edit can set it while
        // this worker is already on an error path (`No image connected`, and similar).
        let cancel = job.cancel.load(Ordering::Relaxed);
        match classify_terminal(cancel, eval_result) {
            Ok(Some((image, full_dims, bgra, encoded_asset, preview_cache, saved_path, ascii_output, node_telemetry))) => {
                let _ = tx.send(NodeEvalEvent::Finished {
                    sink_id: job.snapshot.sink_id,
                    job_id: job.job_id,
                    lane: job.lane,
                    image,
                    full_dims,
                    bgra,
                    encoded_asset,
                    preview_cache,
                    saved_path,
                    ascii_output,
                    node_telemetry,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                });
            }
            Ok(None) => {
                let _ = tx.send(NodeEvalEvent::Cancelled {
                    sink_id: job.snapshot.sink_id,
                    job_id: job.job_id,
                    lane: job.lane,
                });
            }
            Err(failure) => {
                let _ = tx.send(NodeEvalEvent::Failed {
                    sink_id: job.snapshot.sink_id,
                    job_id: job.job_id,
                    lane: job.lane,
                    failed_node_id: failure.node_id,
                    error: failure.message,
                });
            }
        }
    }
}

/// Evaluates `snapshot` synchronously on the current thread while reusing a shared
/// [`SharedNodeCache`] (e.g. from the desktop app's [`NodeEvalEngine::shared_cache`]).
pub fn eval_snapshot_blocking_with_cache(
    snapshot: &NodeEvalSnapshot,
    cache: &SharedNodeCache,
    custom_executor: Option<&dyn CustomNodeExecutor>,
) -> Result<DecodedImage, String> {
    let cancel = AtomicBool::new(false);
    let Some((image, _, _, _, _, _, _, _)) = execute_snapshot_with_epoch_retry(
        snapshot,
        NodeJobLane::FullSave,
        &cancel,
        &cache.0,
        custom_executor,
        None,
    )
    .map_err(|e| e.message)?
    else {
        return Err("Evaluation was cancelled".to_string());
    };
    Ok(image)
}

/// Evaluates an [`NodeKind::ImageToAscii`] snapshot synchronously for CLI / MCP / batch tools.
pub fn eval_ascii_snapshot_blocking(
    snapshot: &NodeEvalSnapshot,
    custom_executor: Option<&dyn CustomNodeExecutor>,
) -> Result<AsciiEvalOutput, String> {
    let cache = SharedNodeCache(Arc::new(Mutex::new(NodeImageCache::default())));
    let cancel = AtomicBool::new(false);
    let Some((_, _, _, _, _, _, ascii_output, _)) = execute_snapshot_with_epoch_retry(
        snapshot,
        NodeJobLane::FullSave,
        &cancel,
        &cache.0,
        custom_executor,
        None,
    )
    .map_err(|e| e.message)?
    else {
        return Err("Evaluation was cancelled".to_string());
    };
    ascii_output.ok_or_else(|| "Selected node is not an ImageToAscii sink".to_string())
}

/// Evaluates `snapshot` synchronously on the current thread for CLI / Python / batch tools.
///
/// Writes `snapshot.save_path` atomically when present and returns the resulting sink [`DecodedImage`].
pub fn eval_snapshot_blocking(
    snapshot: &NodeEvalSnapshot,
    custom_executor: Option<&dyn CustomNodeExecutor>,
) -> Result<DecodedImage, String> {
    let cache = SharedNodeCache(Arc::new(Mutex::new(NodeImageCache::default())));
    eval_snapshot_blocking_with_cache(snapshot, &cache, custom_executor)
}

/// Runs `execute_snapshot_inner` and retries once if a `CustomNodeExecutor`'s
/// `runtime_epoch()` advanced mid-flight (e.g. sidecar worker crashed/restarted
/// and cleared upstream opaque `handle:*` values).
fn execute_snapshot_with_epoch_retry(
    snapshot: &NodeEvalSnapshot,
    lane: NodeJobLane,
    cancel: &AtomicBool,
    cache: &Arc<Mutex<NodeImageCache>>,
    custom_executor: Option<&dyn CustomNodeExecutor>,
    progress: Option<(&NodeEventTx, u64)>,
) -> Result<Option<JobOutput>, EvalFailure> {
    let epoch_before = custom_executor.map(|e| e.runtime_epoch()).unwrap_or(0);
    match execute_snapshot_inner(snapshot, lane, cancel, cache, custom_executor, progress) {
        Err(_err)
            if !cancel.load(Ordering::Relaxed)
                && custom_executor.is_some_and(|e| e.runtime_epoch() != epoch_before) =>
        {
            execute_snapshot_inner(snapshot, lane, cancel, cache, custom_executor, progress)
        }
        other => other,
    }
}

type JobOutput = (
    DecodedImage,
    (u32, u32),
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<PathBuf>,
    Option<AsciiEvalOutput>,
    HashMap<ObjectId, Arc<NodeScopeTelemetry>>,
);

fn encode_preview_cache_cancellable(
    image: &DecodedImage,
    cancel: &AtomicBool,
) -> Result<Option<Vec<u8>>, String> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let w = image.width.max(1);
    let h = image.height.max(1);
    let longest = w.max(h);
    let scaled;
    let target = if longest > OUTPUT_PREVIEW_CACHE_MAX_EDGE {
        let scale = OUTPUT_PREVIEW_CACHE_MAX_EDGE as f64 / longest as f64;
        let tw = ((w as f64) * scale).round().max(1.0) as u32;
        let th = ((h as f64) * scale).round().max(1.0) as u32;
        let Some(resized) = resize_bilinear_cancellable(image, tw, th, cancel) else {
            return Ok(None);
        };
        scaled = resized;
        &scaled
    } else {
        image
    };
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let expected = (target.width as usize)
        .checked_mul(target.height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "Preview cache dimensions overflow".to_string())?;
    if target.rgba.len() != expected {
        return Err("Invalid preview cache RGBA buffer".to_string());
    }
    let mut out = Vec::new();
    let encoder =
        PngEncoder::new_with_quality(&mut out, CompressionType::Default, FilterType::Adaptive);
    encoder
        .write_image(
            &target.rgba,
            target.width,
            target.height,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| format!("Encode preview cache PNG failed: {e}"))?;
    Ok(Some(out))
}

/// Deterministically encodes a [`DecodedImage`] into asset bytes (TIFF when custom
/// extra channels exist, otherwise fast PNG).
pub fn encode_decoded_asset(image: &DecodedImage) -> Result<Vec<u8>, String> {
    if !image.extra_channels.is_empty() {
        return crate::image_export::encode_tiff(image);
    }
    let expected = (image.width as usize)
        .checked_mul(image.height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "Image dimensions overflow".to_string())?;
    if image.rgba.len() != expected {
        return Err("Invalid decoded image RGBA buffer".to_string());
    }
    let mut out = Vec::new();
    let encoder = PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Sub);
    encoder
        .write_image(
            &image.rgba,
            image.width,
            image.height,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| format!("Encode PNG failed: {e}"))?;
    Ok(out)
}

/// Internal evaluation error optionally attributed to a specific node in the graph.
#[derive(Debug)]
struct EvalFailure {
    node_id: Option<ObjectId>,
    message: String,
}

impl EvalFailure {
    fn at(node_id: ObjectId, message: impl Into<String>) -> Self {
        Self {
            node_id: Some(node_id),
            message: message.into(),
        }
    }
}

impl From<String> for EvalFailure {
    fn from(message: String) -> Self {
        Self {
            node_id: None,
            message,
        }
    }
}

/// A job whose cancel flag is set has been superseded (parameter edit, new submit,
/// or an explicit stop). Its error is not a failure of the graph the user still has.
fn classify_terminal<T, E>(
    cancel: bool,
    result: Result<Option<T>, E>,
) -> Result<Option<T>, E> {
    match result {
        Err(_) if cancel => Ok(None),
        other => other,
    }
}

fn execute_snapshot_inner(
    snap: &NodeEvalSnapshot,
    lane: NodeJobLane,
    cancel: &AtomicBool,
    cache: &Arc<Mutex<NodeImageCache>>,
    custom_executor: Option<&dyn CustomNodeExecutor>,
    progress: Option<(&NodeEventTx, u64)>,
) -> Result<Option<JobOutput>, EvalFailure> {
    let total_steps = (snap.nodes_topo.len() + snap.source_images.len()).max(1) as f32;
    let mut step = 0usize;

    let mut resolved: HashMap<(ObjectId, SocketKey), (Arc<DecodedImage>, u64)> =
        HashMap::with_capacity(snap.source_images.len() + snap.nodes_topo.len());
    // Linear-light f32 sidecar buffers propagated directly between chained photo nodes.
    let mut resolved_linear: HashMap<(ObjectId, SocketKey), Arc<LinearRgbaBuffer>> =
        HashMap::new();
    // Live scope/histogram telemetry collected for Scopes and ToneCurve nodes.
    let mut node_telemetry: HashMap<ObjectId, Arc<NodeScopeTelemetry>> = HashMap::new();
    // Resolved non-image (and mirrored image) typed outputs for hybrid Custom/Python subgraphs.
    let mut resolved_values: HashMap<(ObjectId, SocketKey), (CustomSocketValue, u64)> =
        HashMap::new();
    // Intermediate ASCII grids produced by ImageToAscii nodes feeding TextToImage.
    let mut resolved_ascii: HashMap<ObjectId, (Arc<AsciiEvalOutput>, u64)> = HashMap::new();
    // Full pixel size of every resolved image. Preview buffers are smaller.
    let mut full_sizes: HashMap<(ObjectId, SocketKey), (u32, u32)> =
        HashMap::with_capacity(snap.source_images.len() + snap.nodes_topo.len());
    // Buffer-to-full-resolution ratio of every resolved image, for long-edge
    // previews where each source scales differently.
    let mut buffer_scales: HashMap<(ObjectId, SocketKey), f32> =
        HashMap::with_capacity(snap.source_images.len() + snap.nodes_topo.len());

    let mut decoded_sources: Vec<(ObjectId, AssetId, Arc<DecodedImage>, (u32, u32))> =
        Vec::with_capacity(snap.source_images.len());
    for (&obj_id, (asset_id, src)) in &snap.source_images {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let decoded: Arc<DecodedImage> = match src {
            SourceImageInput::Decoded(img) => Arc::clone(img),
            SourceImageInput::Encoded(bytes) => {
                let Some(img) = decode_encoded(bytes, cancel)? else {
                    return Ok(None);
                };
                img
            }
            SourceImageInput::File(path) => {
                let bytes = std::fs::read(path)
                    .map_err(|e| format!("Read image failed ({}): {e}", path.display()))?;
                let Some(img) = decode_encoded(&bytes, cancel)? else {
                    return Ok(None);
                };
                img
            }
        };
        let src_dims = (decoded.width.max(1), decoded.height.max(1));
        full_sizes.insert((obj_id, SocketKey::IMAGE), src_dims);
        decoded_sources.push((obj_id, *asset_id, decoded, src_dims));
    }

    // Compute a single uniform graph-wide pixel scale so multi-source compositions,
    // `Transform { x, y }`, and `Filters { radius }` stay registered in preview mode.
    let graph_pixel_scale = match snap.resolution {
        EvalResolution::Full => 1.0,
        EvalResolution::Preview(PreviewResolution::Percent(percent)) => {
            (percent as f32 / 100.0).clamp(0.01, 1.0)
        }
        EvalResolution::Preview(PreviewResolution::LongEdge(max_edge)) => {
            let mut max_native_edge = 0u32;
            let mut est_full: HashMap<ObjectId, (u32, u32)> = HashMap::new();
            for &(obj_id, _, _, dims) in &decoded_sources {
                est_full.insert(obj_id, dims);
                max_native_edge = max_native_edge.max(dims.0.max(dims.1));
            }
            for node in &snap.nodes_topo {
                if let Some((w, h)) = node.params.blank_pixel_size() {
                    est_full.insert(node.id, (w, h));
                    max_native_edge = max_native_edge.max(w.max(h));
                }
                if let Some(bake) = &node.raster {
                    est_full.insert(node.id, (bake.full_width, bake.full_height));
                    max_native_edge = max_native_edge.max(bake.full_width.max(bake.full_height));
                } else if let (NodeParams::TextToImage(params), Some(spec)) =
                    (&node.params, &node.tti_ascii_spec)
                    && let Some(wire) = node
                        .value_wires
                        .iter()
                        .find(|w| w.to_socket == SocketKey::TEXT)
                    && let Some(&(iw, ih)) = est_full.get(&wire.from_object)
                    && let Some(i2a_spec) =
                        snap.nodes_topo.iter().find(|n| n.id == wire.from_object)
                    && let NodeParams::ImageToAscii(opts) = resolve_node_params(i2a_spec)
                {
                    let (gw, gh) = duckx_core::compute_ascii_image_dims(iw, ih, &opts);
                    let (tw, th) = duckx_core::ascii_grid_image_dims(
                        gw,
                        gh,
                        duckx_core::AsciiArtboard::DEFAULT_CELL_W,
                        duckx_core::AsciiArtboard::DEFAULT_CELL_H,
                        params.padding,
                        spec.target_width,
                    );
                    est_full.insert(node.id, (tw, th));
                    max_native_edge = max_native_edge.max(tw.max(th));
                }
                match &node.params {
                    NodeParams::ResizeImage { width, height, .. } => {
                        est_full.insert(node.id, (*width, *height));
                        max_native_edge = max_native_edge.max((*width).max(*height));
                    }
                    NodeParams::Noise(noise) if node.image_wires.is_empty() => {
                        est_full.insert(node.id, (noise.width, noise.height));
                        max_native_edge = max_native_edge.max(noise.width.max(noise.height));
                    }
                    NodeParams::Tile {
                        size_mode,
                        columns,
                        rows,
                        ..
                    } => {
                        if let Some(wire) = node
                            .image_wires
                            .iter()
                            .find(|w| w.to_socket == SocketKey::IMAGE)
                            && let Some(&(src_w, src_h)) = est_full.get(&wire.from_object)
                            && let Ok((tw, th)) = duckx_core::tile_output_size(
                                src_w, src_h, *columns, *rows, *size_mode,
                            )
                        {
                            est_full.insert(node.id, (tw, th));
                            max_native_edge = max_native_edge.max(tw.max(th));
                        }
                    }
                    _ => {
                        if let Some(dims) = node
                            .image_wires
                            .iter()
                            .find(|w| w.to_socket == SocketKey::IMAGE)
                            .or_else(|| node.image_wires.first())
                            .and_then(|w| est_full.get(&w.from_object).copied())
                        {
                            est_full.insert(node.id, dims);
                        }
                    }
                }
            }
            if max_native_edge > 0 {
                (max_edge.max(1) as f32 / max_native_edge as f32).clamp(0.0001, 1.0)
            } else {
                1.0
            }
        }
    };

    for (obj_id, asset_id, decoded, src_dims) in decoded_sources {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let (tw, th) = scale_dims_uniform(src_dims.0, src_dims.1, graph_pixel_scale);
        let (final_img, fp) = if (tw, th) == src_dims {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            asset_id.hash(&mut h);
            src_dims.hash(&mut h);
            (decoded, h.finish())
        } else {
            let key = CacheKey::Source {
                asset: asset_id,
                width: tw,
                height: th,
            };
            let cached = cache.lock().ok().and_then(|mut c| c.get(&key));
            if let Some(hit) = cached {
                hit
            } else {
                let Some(resized) = resize_bilinear_cancellable(&decoded, tw, th, cancel) else {
                    return Ok(None);
                };
                let arc = Arc::new(resized);
                let mut h = std::collections::hash_map::DefaultHasher::new();
                asset_id.hash(&mut h);
                tw.hash(&mut h);
                th.hash(&mut h);
                let fp = h.finish();
                if let Ok(mut c) = cache.lock() {
                    c.insert(key, Arc::clone(&arc), fp);
                }
                (arc, fp)
            }
        };
        resolved.insert((obj_id, SocketKey::IMAGE), (final_img, fp));
        buffer_scales.insert((obj_id, SocketKey::IMAGE), dims_ratio((tw, th), src_dims));
        step += 1;
        if let Some((tx, job_id)) = progress {
            let _ = tx.send(NodeEvalEvent::Progress {
                sink_id: snap.sink_id,
                job_id,
                lane,
                progress: (step as f32 / total_steps).clamp(0.05, 0.9),
                stage: "Preparing source".to_string(),
            });
        }
    }

    let mut sink_image: Option<Arc<DecodedImage>> = None;
    let mut sink_ascii_opts: Option<duckx_core::AsciiImageOptions> = None;

    for node in &snap.nodes_topo {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let mut images: HashMap<SocketKey, Arc<DecodedImage>> = HashMap::new();
        let mut linear_images: HashMap<SocketKey, Arc<LinearRgbaBuffer>> = HashMap::new();
        let mut input_fp_hasher = std::collections::hash_map::DefaultHasher::new();
        snap.resolution.hash(&mut input_fp_hasher);
        let mut wires = node.image_wires.clone();
        wires.sort_by_key(|wire| wire.to_socket.as_str());
        for wire in &wires {
            if let Some(err) = snap.load_errors.get(&wire.from_object) {
                return Err(EvalFailure::at(node.id, err.clone()));
            }
            let Some((img, fp)) = resolved.get(&(wire.from_object, wire.from_socket)) else {
                return Err(EvalFailure::at(
                    node.id,
                    format!(
                        "Missing upstream image ({})",
                        wire.to_socket.display_label()
                    ),
                ));
            };
            wire.to_socket.hash(&mut input_fp_hasher);
            fp.hash(&mut input_fp_hasher);
            images.insert(wire.to_socket, Arc::clone(img));
            if let Some(lin) = resolved_linear.get(&(wire.from_object, wire.from_socket)) {
                linear_images.insert(wire.to_socket, Arc::clone(lin));
            }
        }
        if let Some(spec) = &node.tti_ascii_spec
            && let Some(wire) = node
                .value_wires
                .iter()
                .find(|w| w.to_socket == SocketKey::TEXT)
        {
            if let Some(err) = snap.load_errors.get(&wire.from_object) {
                return Err(EvalFailure::at(node.id, err.clone()));
            }
            if let Some((_, ascii_fp)) = resolved_ascii.get(&wire.from_object) {
                SocketKey::TEXT.hash(&mut input_fp_hasher);
                ascii_fp.hash(&mut input_fp_hasher);
                spec.target_width.hash(&mut input_fp_hasher);
            }
        }
        let input_fp = input_fp_hasher.finish();
        let effective_params = resolve_node_params(node);
        let params_fp = hash_params_for_node(&effective_params, node);
        let rgb_size = scale_dims_uniform(RGB_NATIVE_SIZE, RGB_NATIVE_SIZE, graph_pixel_scale);
        let is_fill_node = matches!(effective_params, NodeParams::Color { .. })
            || (matches!(effective_params, NodeParams::ColorRamp(_))
                && !images.contains_key(&SocketKey::FACTOR))
            || (matches!(effective_params, NodeParams::PhotoMask(_))
                && !images.contains_key(&SocketKey::IMAGE));
        let fill_native = is_fill_node
            .then(|| resolve_fill_native_size(node.id, snap, &full_sizes));
        let color_size = fill_native
            .map(|(w, h)| scale_dims_uniform(w, h, graph_pixel_scale))
            .unwrap_or_else(|| {
                scale_dims_uniform(COLOR_DEFAULT_SIZE, COLOR_DEFAULT_SIZE, graph_pixel_scale)
            });
        let blank_native = effective_params.blank_pixel_size();
        let blank_size = blank_native
            .map(|(w, h)| scale_dims_uniform(w, h, graph_pixel_scale))
            .unwrap_or((1, 1));
        let pixel_scale = graph_pixel_scale;
        let buffer_scale = input_buffer_scale(&wires, &buffer_scales)
            .or_else(|| blank_native.map(|native| dims_ratio(blank_size, native)))
            .or_else(|| fill_native.map(|native| dims_ratio(color_size, native)))
            .unwrap_or(pixel_scale);
        let effective_raster_full = node
            .raster
            .as_ref()
            .map(|bake| (bake.full_width, bake.full_height))
            .or_else(|| {
                if let (NodeParams::TextToImage(params), Some(spec)) =
                    (&effective_params, node.tti_ascii_spec.as_ref())
                    && let Some(wire) = node
                        .value_wires
                        .iter()
                        .find(|w| w.to_socket == SocketKey::TEXT)
                    && let Some((ascii_out, _)) = resolved_ascii.get(&wire.from_object)
                {
                    Some(duckx_core::ascii_grid_image_dims(
                        ascii_out.width.max(1),
                        ascii_out.height.max(1),
                        duckx_core::AsciiArtboard::DEFAULT_CELL_W,
                        duckx_core::AsciiArtboard::DEFAULT_CELL_H,
                        params.padding,
                        spec.target_width,
                    ))
                } else {
                    None
                }
            });
        let native = native_output_size(
            node,
            &effective_params,
            &wires,
            &images,
            &full_sizes,
            blank_native,
            fill_native,
            effective_raster_full,
        );
        let resize_to = matches!(effective_params, NodeParams::ResizeImage { .. })
            .then(|| scale_dims_uniform(native.0, native.1, graph_pixel_scale));
        let tile_full_src = matches!(effective_params, NodeParams::Tile { .. })
            .then(|| wired_full_size(&wires, SocketKey::IMAGE, &full_sizes, &images))
            .flatten();
        let tile_target = matches!(effective_params, NodeParams::Tile { .. })
            .then(|| scale_dims_uniform(native.0, native.1, graph_pixel_scale));
        let noise_full = match &effective_params {
            NodeParams::Noise(_) => {
                wired_full_size(&wires, SocketKey::IMAGE, &full_sizes, &images)
            }
            _ => None,
        };
        let planned = if let NodeParams::Noise(noise) = &effective_params {
            let wired = crate::noise::wired_noise(
                images.get(&SocketKey::IMAGE).map(|img| img.as_ref()),
                noise_full,
            );
            let request = crate::noise::noise_render_request(noise, wired, snap.resolution);
            (request.width, request.height)
        } else {
            node_ops::planned_output_size(
                &effective_params,
                &images,
                resize_to,
                tile_target,
                rgb_size,
                color_size,
                blank_size,
                pixel_scale,
            )
        };

        let outputs = match &effective_params {
            NodeParams::ImageOutput(_) => {
                let Some(img) = images.get(&SocketKey::IMAGE) else {
                    return Err(EvalFailure::at(node.id, "No image connected"));
                };
                if let Some(lin) = linear_images.get(&SocketKey::IMAGE) {
                    resolved_linear.insert((node.id, SocketKey::IMAGE), Arc::clone(lin));
                }
                vec![(SocketKey::IMAGE, Arc::clone(img))]
            }
            NodeParams::ImageToAscii(opts) => {
                let Some(img) = images.get(&SocketKey::IMAGE) else {
                    return Err(EvalFailure::at(node.id, "No image connected"));
                };
                if node.id == snap.sink_id {
                    sink_ascii_opts = Some(opts.clone());
                } else {
                    if cancel.load(Ordering::Relaxed) {
                        return Ok(None);
                    }
                    let expected = (img.width as usize)
                        .checked_mul(img.height as usize)
                        .and_then(|px| px.checked_mul(4))
                        .ok_or_else(|| EvalFailure::at(node.id, "Image dimensions overflow"))?;
                    if img.rgba.len() != expected {
                        return Err(EvalFailure::at(node.id, "Invalid RGBA image buffer"));
                    }
                    let rgba_img =
                        image::RgbaImage::from_raw(img.width, img.height, img.rgba.to_vec())
                            .ok_or_else(|| {
                                EvalFailure::at(node.id, "Failed to build RGBA image buffer")
                            })?;
                    let (w, h, cells) = duckx_core::rgba_image_to_ascii_grid(&rgba_img, opts);
                    let mut ah = std::collections::hash_map::DefaultHasher::new();
                    node.id.hash(&mut ah);
                    input_fp.hash(&mut ah);
                    params_fp.hash(&mut ah);
                    w.hash(&mut ah);
                    h.hash(&mut ah);
                    let ascii_fp = ah.finish();
                    resolved_ascii.insert(
                        node.id,
                        (
                            Arc::new(AsciiEvalOutput {
                                width: w,
                                height: h,
                                cells,
                                resize_board: opts.resize_board,
                            }),
                            ascii_fp,
                        ),
                    );
                }
                vec![(SocketKey::IMAGE, Arc::clone(img))]
            }
            NodeParams::ImageToText(_) => {
                let Some(img) = images.get(&SocketKey::IMAGE) else {
                    return Err(EvalFailure::at(node.id, "No image connected"));
                };
                vec![(SocketKey::IMAGE, Arc::clone(img))]
            }
            p if photo_ops::is_photo_node(p) => {
                let key = CacheKey::Node {
                    node_id: node.id,
                    input_fp,
                    params_fp,
                    socket: SocketKey::IMAGE,
                    width: planned.0,
                    height: planned.1,
                };
                let cached = cache.lock().ok().and_then(|mut c| c.get_photo(&key));
                if let Some((hit, lin, tel, _)) = cached {
                    if let Some(lin_arc) = lin {
                        resolved_linear.insert((node.id, SocketKey::IMAGE), lin_arc);
                    }
                    if let Some(tel_arc) = tel {
                        node_telemetry.insert(node.id, tel_arc);
                    }
                    vec![(SocketKey::IMAGE, hit)]
                } else {
                    let Some(out) = photo_ops::apply_photo_node(
                        p,
                        &images,
                        &linear_images,
                        color_size,
                        pixel_scale,
                        buffer_scale,
                        cancel,
                    )
                    .map_err(|msg| EvalFailure::at(node.id, msg))?
                    else {
                        return Ok(None);
                    };
                    let arc = Arc::new(out.decoded);
                    if let Some(ref lin_arc) = out.linear {
                        resolved_linear.insert((node.id, SocketKey::IMAGE), Arc::clone(lin_arc));
                    }
                    if let Some(ref tel_arc) = out.telemetry {
                        node_telemetry.insert(node.id, Arc::clone(tel_arc));
                    }
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    input_fp.hash(&mut h);
                    params_fp.hash(&mut h);
                    SocketKey::IMAGE.hash(&mut h);
                    if let Ok(mut guard) = cache.lock() {
                        guard.insert_full(
                            key,
                            Arc::clone(&arc),
                            out.linear,
                            out.telemetry,
                            h.finish(),
                        );
                    }
                    vec![(SocketKey::IMAGE, arc)]
                }
            }
            NodeParams::Invert { .. } | NodeParams::Levels { .. } => {
                let Some(img) = images.get(&SocketKey::IMAGE) else {
                    return Err(EvalFailure::at(node.id, "No image connected"));
                };
                let key = CacheKey::Node {
                    node_id: node.id,
                    input_fp,
                    params_fp,
                    socket: SocketKey::IMAGE,
                    width: img.width,
                    height: img.height,
                };
                let cached = cache.lock().ok().and_then(|mut c| c.get(&key));
                if let Some((hit, _)) = cached {
                    vec![(SocketKey::IMAGE, hit)]
                } else {
                    let Some(processed) = eval_image_node(img, &effective_params, cancel)? else {
                        return Ok(None);
                    };
                    let arc = Arc::new(processed);
                    remember(cache, key, &arc, input_fp, params_fp);
                    vec![(SocketKey::IMAGE, arc)]
                }
            }
            NodeParams::Rasterize { .. } | NodeParams::TextToImage(_) => {
                if let Some(err) = snap.load_errors.get(&node.id) {
                    return Err(EvalFailure::at(node.id, err.clone()));
                }
                if let Some(bake) = node.raster.as_ref() {
                    let (tw, th) =
                        scale_dims_uniform(bake.full_width, bake.full_height, graph_pixel_scale);
                    let key = CacheKey::Node {
                        node_id: node.id,
                        input_fp,
                        params_fp,
                        socket: SocketKey::IMAGE,
                        width: tw,
                        height: th,
                    };
                    let cached = cache.lock().ok().and_then(|mut c| c.get(&key));
                    if let Some((hit, _)) = cached {
                        vec![(SocketKey::IMAGE, hit)]
                    } else {
                        if cancel.load(Ordering::Relaxed) {
                            return Ok(None);
                        }
                        let image = rasterize_items_exact(
                            &bake.items,
                            bake.world_bounds,
                            tw,
                            th,
                            &bake.fonts,
                        )?;
                        let arc = Arc::new(image);
                        remember(cache, key, &arc, input_fp, params_fp);
                        vec![(SocketKey::IMAGE, arc)]
                    }
                } else if let (NodeParams::TextToImage(params), Some(spec)) =
                    (&effective_params, node.tti_ascii_spec.as_ref())
                {
                    let Some(wire) = node
                        .value_wires
                        .iter()
                        .find(|w| w.to_socket == SocketKey::TEXT)
                    else {
                        return Err(EvalFailure::at(
                            node.id,
                            "Connect an image to Image to ASCII",
                        ));
                    };
                    let Some((ascii_out, _)) = resolved_ascii.get(&wire.from_object) else {
                        return Err(EvalFailure::at(
                            node.id,
                            "Connect an image to Image to ASCII",
                        ));
                    };
                    let gw = ascii_out.width.max(1);
                    let gh = ascii_out.height.max(1);
                    let cw = duckx_core::AsciiArtboard::DEFAULT_CELL_W;
                    let ch = duckx_core::AsciiArtboard::DEFAULT_CELL_H;
                    let font_size = duckx_core::AsciiArtboard::DEFAULT_FONT_SIZE;
                    let pad = params.padding as f32;
                    let lw = gw as f32 * cw + pad * 2.0;
                    let lh = gh as f32 * ch + pad * 2.0;
                    let (full_w, full_h) = duckx_core::ascii_grid_image_dims(
                        gw,
                        gh,
                        cw,
                        ch,
                        params.padding,
                        spec.target_width,
                    );
                    let (tw, th) = scale_dims_uniform(full_w, full_h, graph_pixel_scale);
                    let key = CacheKey::Node {
                        node_id: node.id,
                        input_fp,
                        params_fp,
                        socket: SocketKey::IMAGE,
                        width: tw,
                        height: th,
                    };
                    let cached = cache.lock().ok().and_then(|mut c| c.get(&key));
                    if let Some((hit, _)) = cached {
                        vec![(SocketKey::IMAGE, hit)]
                    } else {
                        if cancel.load(Ordering::Relaxed) {
                            return Ok(None);
                        }
                        let color = Rgba::new(
                            params.color[0],
                            params.color[1],
                            params.color[2],
                            params.color[3],
                        );
                        let bg_color = Rgba::new(
                            params.bg_color[0],
                            params.bg_color[1],
                            params.bg_color[2],
                            params.bg_color[3],
                        );
                        let item = RasterItem {
                            transform: Transform2D::IDENTITY,
                            kind: crate::rasterize::RasterItemKind::AsciiGrid {
                                cells: Arc::new(ascii_out.cells.clone()),
                                grid_width: gw,
                                grid_height: gh,
                                cell_width: cw,
                                cell_height: ch,
                                font_size,
                                color,
                                bg_color,
                                padding: pad,
                                corner_radius: params.corner_radius as f32,
                            },
                        };
                        let world_bounds = Aabb {
                            min: duckx_core::Vec2::new(0.0, 0.0),
                            max: duckx_core::Vec2::new(lw, lh),
                        };
                        let image = rasterize_items_exact(
                            &[item],
                            world_bounds,
                            tw,
                            th,
                            &spec.fonts,
                        )?;
                        let arc = Arc::new(image);
                        remember(cache, key, &arc, input_fp, params_fp);
                        vec![(SocketKey::IMAGE, arc)]
                    }
                } else {
                    return Err(EvalFailure::at(
                        node.id,
                        if matches!(effective_params, NodeParams::TextToImage(_)) {
                            "Text render bake unavailable"
                        } else {
                            "No object connected"
                        },
                    ));
                }
            }
            NodeParams::Custom(custom) => {
                let Some(executor) = custom_executor else {
                    return Err(EvalFailure::at(
                        node.id,
                        format!("No custom node executor registered for `{}`", custom.type_id),
                    ));
                };

                // Assemble all typed inputs (images + pre-evaluated lightweight values + upstream value/handle wires).
                let mut custom_values: HashMap<SocketKey, CustomSocketValue> =
                    node.custom_inputs.clone();
                for (sock, img) in &images {
                    custom_values.insert(*sock, CustomSocketValue::Image(Arc::clone(img)));
                }
                let mut custom_input_hasher = std::collections::hash_map::DefaultHasher::new();
                let touches_image = !node.image_wires.is_empty()
                    || custom.sockets.iter().any(|s| s.ty == SocketType::Image);
                if touches_image {
                    snap.resolution.hash(&mut custom_input_hasher);
                    input_fp.hash(&mut custom_input_hasher);
                }
                let mut val_wires = node.value_wires.clone();
                val_wires.sort_by_key(|w| w.to_socket.as_str());
                for vw in &val_wires {
                    let Some((val, vfp)) = resolved_values.get(&(vw.from_object, vw.from_socket))
                    else {
                        return Err(EvalFailure::at(
                            node.id,
                            format!(
                                "Missing upstream value ({})",
                                vw.to_socket.display_label()
                            ),
                        ));
                    };
                    vw.to_socket.hash(&mut custom_input_hasher);
                    vfp.hash(&mut custom_input_hasher);
                    custom_values.insert(vw.to_socket, val.clone());
                }
                let mut static_keys: Vec<SocketKey> = node.custom_inputs.keys().copied().collect();
                static_keys.sort_by_key(|k| k.as_str());
                for sk in static_keys {
                    sk.hash(&mut custom_input_hasher);
                    if let Some(v) = node.custom_inputs.get(&sk) {
                        v.fingerprint().hash(&mut custom_input_hasher);
                    }
                }
                let custom_input_fp = custom_input_hasher.finish();

                // Fingerprint referenced ModelFile parameters so weight replacements invalidate cache.
                let mut model_fp_hasher = std::collections::hash_map::DefaultHasher::new();
                for def in &custom.param_defs {
                    if let duckx_core::CustomParamKind::ModelFile { category, .. } = &def.kind {
                        let chosen = custom
                            .params
                            .get(&def.key)
                            .and_then(|v| v.as_str())
                            .or_else(|| def.default.as_str())
                            .unwrap_or("");
                        def.key.hash(&mut model_fp_hasher);
                        category.hash(&mut model_fp_hasher);
                        chosen.hash(&mut model_fp_hasher);
                        if !chosen.is_empty()
                            && let Some(mfp) = executor.model_fingerprint(category, chosen)
                        {
                            mfp.hash(&mut model_fp_hasher);
                        }
                    }
                }
                let model_fp = model_fp_hasher.finish();

                let runtime_epoch = executor.runtime_epoch();
                let cache_key = CustomCacheKey {
                    type_id: custom.type_id.clone(),
                    input_fp: custom_input_fp,
                    params_fp,
                    model_fp,
                    runtime_epoch,
                };

                let produced_values = if let Some(hit) =
                    cache.lock().ok().and_then(|mut c| c.get_custom(&cache_key))
                {
                    hit
                } else {
                    let step_start = step as f32 / total_steps;
                    let step_span = (1.0 / total_steps).max(0.05);
                    let sink_id = snap.sink_id;
                    let node_title = if custom.title.trim().is_empty() {
                        custom.type_id.clone()
                    } else {
                        custom.title.clone()
                    };
                    let progress_cb = progress.map(|(tx, job_id)| {
                        let tx = tx.clone();
                        let title = node_title.clone();
                        move |frac: f32, stage: &str| {
                            let label = if stage.trim().is_empty() {
                                title.clone()
                            } else {
                                format!("{title}: {stage}")
                            };
                            let overall = (step_start + frac.clamp(0.0, 1.0) * step_span)
                                .clamp(0.05, 0.94);
                            let _ = tx.send(NodeEvalEvent::Progress {
                                sink_id,
                                job_id,
                                lane,
                                progress: overall,
                                stage: label,
                            });
                        }
                    });
                    let progress_ref: Option<&(dyn Fn(f32, &str) + Send + Sync)> = progress_cb
                        .as_ref()
                        .map(|f| f as &(dyn Fn(f32, &str) + Send + Sync));
                    let preview_cb = progress.map(|(tx, job_id)| {
                        let tx = tx.clone();
                        move |img: &DecodedImage| {
                            let _ = tx.send(NodeEvalEvent::Preview {
                                sink_id,
                                job_id,
                                lane,
                                image: img.clone(),
                            });
                        }
                    });
                    let preview_ref: Option<&(dyn Fn(&DecodedImage) + Send + Sync)> = preview_cb
                        .as_ref()
                        .map(|f| f as &(dyn Fn(&DecodedImage) + Send + Sync));
                    let log_cb = progress.map(|(tx, job_id)| {
                        let tx = tx.clone();
                        let title = node_title.clone();
                        move |msg: &str| {
                            let _ = tx.send(NodeEvalEvent::Log {
                                sink_id,
                                job_id,
                                lane,
                                node_title: title.clone(),
                                message: msg.to_string(),
                            });
                        }
                    });
                    let log_ref: Option<&(dyn Fn(&str) + Send + Sync)> =
                        log_cb.as_ref().map(|f| f as &(dyn Fn(&str) + Send + Sync));

                    let produced = executor
                        .evaluate_hybrid(CustomNodeEvalInput {
                            node_id: node.id,
                            data: custom,
                            images: &images,
                            scalars: &node.scalar_inputs,
                            values: &custom_values,
                            resolution: snap.resolution,
                            cancel,
                            progress: progress_ref,
                            preview: preview_ref,
                            log: log_ref,
                        })
                        .map_err(|msg| EvalFailure::at(node.id, msg))?;
                    if cancel.load(Ordering::Relaxed) {
                        return Ok(None);
                    }
                    if let Ok(mut guard) = cache.lock() {
                        guard.insert_custom(cache_key, produced.clone());
                    }
                    produced
                };

                let mut image_outputs = Vec::new();
                for (socket, val) in produced_values {
                    let mut vh = std::collections::hash_map::DefaultHasher::new();
                    node.id.hash(&mut vh);
                    socket.hash(&mut vh);
                    custom_input_fp.hash(&mut vh);
                    params_fp.hash(&mut vh);
                    model_fp.hash(&mut vh);
                    val.fingerprint().hash(&mut vh);
                    let vfp = vh.finish();
                    if let CustomSocketValue::Image(ref img) = val {
                        let key = CacheKey::Node {
                            node_id: node.id,
                            input_fp: custom_input_fp,
                            params_fp,
                            socket,
                            width: img.width,
                            height: img.height,
                        };
                        remember(cache, key, img, custom_input_fp, params_fp);
                        image_outputs.push((socket, Arc::clone(img)));
                    }
                    resolved_values.insert((node.id, socket), (val, vfp));
                }
                image_outputs
            }
            _ => {
                let sockets = output_sockets(&effective_params);
                let mut cached_outputs = Vec::with_capacity(sockets.len());
                let mut all_hit = true;
                for socket in sockets {
                    let key = CacheKey::Node {
                        node_id: node.id,
                        input_fp,
                        params_fp,
                        socket: *socket,
                        width: planned.0,
                        height: planned.1,
                    };
                    if let Some((hit, _)) = cache.lock().ok().and_then(|mut c| c.get(&key)) {
                        cached_outputs.push((*socket, hit));
                    } else {
                        all_hit = false;
                        break;
                    }
                }
                if all_hit && cached_outputs.len() == sockets.len() {
                    cached_outputs
                } else {
                    let request = PixelRequest {
                        images: &images,
                        params: &effective_params,
                        resize_to,
                        rgb_size,
                        color_size,
                        blank_size,
                        pixel_scale,
                        buffer_scale,
                        resolution: snap.resolution,
                        noise_full,
                        tile_target,
                        tile_full_src,
                        cancel,
                    };
                    let Some(produced) = node_ops::apply(&request)? else {
                        return Ok(None);
                    };
                    let mut stored = Vec::with_capacity(produced.len());
                    for (socket, image) in produced {
                        let arc = Arc::new(image);
                        let key = CacheKey::Node {
                            node_id: node.id,
                            input_fp,
                            params_fp,
                            socket,
                            width: arc.width,
                            height: arc.height,
                        };
                        remember(cache, key, &arc, input_fp, params_fp);
                        stored.push((socket, arc));
                    }
                    stored
                }
            }
        };

        for (socket, img) in &outputs {
            if node.id == snap.sink_id && *socket == SocketKey::IMAGE {
                sink_image = Some(Arc::clone(img));
            }
            let out_fp = if let Some((_, vfp)) = resolved_values.get(&(node.id, *socket)) {
                *vfp
            } else {
                let mut h = std::collections::hash_map::DefaultHasher::new();
                node.id.hash(&mut h);
                socket.hash(&mut h);
                input_fp.hash(&mut h);
                params_fp.hash(&mut h);
                h.finish()
            };
            resolved.insert((node.id, *socket), (Arc::clone(img), out_fp));
            full_sizes.insert((node.id, *socket), native);
            buffer_scales.insert(
                (node.id, *socket),
                dims_ratio((img.width, img.height), native),
            );
        }
        step += 1;
        if let Some((tx, job_id)) = progress {
            let _ = tx.send(NodeEvalEvent::Progress {
                sink_id: snap.sink_id,
                job_id,
                lane,
                progress: (step as f32 / total_steps).clamp(0.1, 0.92),
                stage: node.params.kind().default_title().to_string(),
            });
        }
    }

    let Some(final_arc) = sink_image else {
        return Err(EvalFailure::from("Output node produced no image".to_string()));
    };
    let final_image = (*final_arc).clone();
    let full_dims = full_sizes
        .get(&(snap.sink_id, SocketKey::IMAGE))
        .copied()
        .unwrap_or((final_image.width, final_image.height));

    let (bgra, encoded_asset, preview_cache, saved_path, ascii_output) =
        if let Some(ascii_opts) = sink_ascii_opts {
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            let expected = (final_image.width as usize)
                .checked_mul(final_image.height as usize)
                .and_then(|px| px.checked_mul(4))
                .ok_or_else(|| EvalFailure::at(snap.sink_id, "Image dimensions overflow"))?;
            if final_image.rgba.len() != expected {
                return Err(EvalFailure::at(snap.sink_id, "Invalid RGBA image buffer"));
            }
            let rgba_img = image::RgbaImage::from_raw(
                final_image.width,
                final_image.height,
                final_image.rgba.to_vec(),
            )
            .ok_or_else(|| EvalFailure::at(snap.sink_id, "Failed to build RGBA image buffer"))?;
            let (w, h, cells) = duckx_core::rgba_image_to_ascii_grid(&rgba_img, &ascii_opts);
            (
                None,
                None,
                None,
                None,
                Some(AsciiEvalOutput {
                    width: w,
                    height: h,
                    cells,
                    resize_board: ascii_opts.resize_board,
                }),
            )
        } else {
            let bgra = if lane == NodeJobLane::Preview {
                let Some(swizzled) = crate::alpha::rgba_to_gpu_bgra_cancellable(
                    final_image.width,
                    final_image.height,
                    &final_image.rgba,
                    cancel,
                ) else {
                    return Ok(None);
                };
                Some(swizzled)
            } else {
                None
            };

            let encoded_asset = if lane == NodeJobLane::Preview && snap.encode_asset {
                if cancel.load(Ordering::Relaxed) {
                    return Ok(None);
                }
                let encoded = encode_decoded_asset(&final_image)?;
                if cancel.load(Ordering::Relaxed) {
                    return Ok(None);
                }
                Some(encoded)
            } else {
                None
            };

            let preview_cache = if lane == NodeJobLane::Preview && snap.encode_preview_cache {
                let Some(encoded) = encode_preview_cache_cancellable(&final_image, cancel)? else {
                    return Ok(None);
                };
                Some(encoded)
            } else {
                None
            };

            let saved_path = if let Some(path) = &snap.save_path {
                if cancel.load(Ordering::Relaxed) {
                    return Ok(None);
                }
                if let Some((tx, job_id)) = progress {
                    let _ = tx.send(NodeEvalEvent::Progress {
                        sink_id: snap.sink_id,
                        job_id,
                        lane,
                        progress: 0.95,
                        stage: "Saving file".to_string(),
                    });
                }
                if !save_image_atomic_no_mkdir(
                    &final_image,
                    path,
                    snap.save_format,
                    &ImageEncodeOptions::default(),
                    cancel,
                )? {
                    return Ok(None);
                }
                Some(path.clone())
            } else {
                None
            };

            (bgra, encoded_asset, preview_cache, saved_path, None)
        };

    Ok(Some((
        final_image,
        full_dims,
        bgra,
        encoded_asset,
        preview_cache,
        saved_path,
        ascii_output,
        node_telemetry,
    )))
}

fn resolve_node_params(node: &EvalNodeSpec) -> NodeParams {
    let mut params = node.params.clone();
    let take = |slot: &mut f32, key: SocketKey| {
        if let Some(&v) = node.scalar_inputs.get(&key) {
            *slot = v;
        }
    };
    match &mut params {
        NodeParams::Invert { amount } => take(amount, SocketKey::AMOUNT),
        NodeParams::Levels {
            in_black,
            in_white,
            gamma,
            out_black,
            out_white,
        } => {
            take(in_black, SocketKey::IN_BLACK);
            take(in_white, SocketKey::IN_WHITE);
            take(gamma, SocketKey::GAMMA);
            take(out_black, SocketKey::OUT_BLACK);
            take(out_white, SocketKey::OUT_WHITE);
        }
        NodeParams::Math { a, b, c, .. } => {
            take(a, SocketKey::A);
            take(b, SocketKey::B);
            take(c, SocketKey::C);
        }
        NodeParams::VectorMath {
            a, b, c, scale, ..
        } => {
            if let Some(&(x, y)) = node.vec2_inputs.get(&SocketKey::VECTOR_A) {
                a[0] = x;
                a[1] = y;
            }
            if let Some(&(x, y)) = node.vec2_inputs.get(&SocketKey::VECTOR_B) {
                b[0] = x;
                b[1] = y;
            }
            if let Some(&(x, y)) = node.vec2_inputs.get(&SocketKey::VECTOR_C) {
                c[0] = x;
                c[1] = y;
            }
            take(scale, SocketKey::SCALE);
        }
        NodeParams::MapRange {
            value,
            from_min,
            from_max,
            to_min,
            to_max,
            steps,
            ..
        } => {
            take(value, SocketKey::VALUE);
            take(from_min, SocketKey::FROM_MIN);
            take(from_max, SocketKey::FROM_MAX);
            take(to_min, SocketKey::TO_MIN);
            take(to_max, SocketKey::TO_MAX);
            take(steps, SocketKey::STEPS);
        }
        NodeParams::Clamp {
            value, min, max, ..
        } => {
            take(value, SocketKey::VALUE);
            take(min, SocketKey::MIN);
            take(max, SocketKey::MAX);
        }
        NodeParams::ColorRamp(ramp) => take(&mut ramp.factor, SocketKey::FACTOR),
        NodeParams::Hsl {
            hue,
            saturation,
            lightness,
        } => {
            take(hue, SocketKey::HUE);
            take(saturation, SocketKey::SATURATION);
            take(lightness, SocketKey::LIGHTNESS);
        }
        NodeParams::Threshold { threshold } => take(threshold, SocketKey::THRESHOLD),
        NodeParams::ImageToAscii(opts) => {
            if let Some(&v) = node.scalar_inputs.get(&SocketKey::WIDTH) {
                opts.width = v
                    .round()
                    .clamp(4.0, duckx_core::AsciiArtboard::MAX_GRID_DIM as f32)
                    as usize;
            }
            if let Some(&v) = node.scalar_inputs.get(&SocketKey::BRIGHTNESS) {
                opts.brightness = v.clamp(-1.0, 1.0);
            }
            if let Some(&v) = node.scalar_inputs.get(&SocketKey::CONTRAST) {
                opts.contrast = v.clamp(-1.0, 1.0);
            }
            if let Some(&v) = node.scalar_inputs.get(&SocketKey::THRESHOLD) {
                opts.threshold = v.clamp(0.0, 1.0);
            }
        }
        NodeParams::ChromaKey {
            similarity,
            smoothness,
            spill,
            clip_black,
            clip_white,
            choke,
            feather,
            invert_matte,
            ..
        } => {
            take(similarity, SocketKey::SIMILARITY);
            take(smoothness, SocketKey::SMOOTHNESS);
            take(spill, SocketKey::SPILL);
            take(clip_black, SocketKey::CLIP_BLACK);
            take(clip_white, SocketKey::CLIP_WHITE);
            take(choke, SocketKey::CHOKE);
            take(feather, SocketKey::FEATHER);
            if let Some(&v) = node.scalar_inputs.get(&SocketKey::INVERT_MATTE) {
                *invert_matte = v > 0.5;
            }
        }
        NodeParams::Filters { radius, .. } => take(radius, SocketKey::RADIUS),
        NodeParams::Light(p) => {
            take(&mut p.exposure, SocketKey::EXPOSURE);
            take(&mut p.contrast, SocketKey::CONTRAST);
            take(&mut p.highlights, SocketKey::HIGHLIGHTS);
            take(&mut p.shadows, SocketKey::SHADOWS);
            take(&mut p.whites, SocketKey::WHITES);
            take(&mut p.blacks, SocketKey::BLACKS);
            take(&mut p.strength, SocketKey::STRENGTH);
        }
        NodeParams::WhiteBalance(p) => {
            take(&mut p.temperature, SocketKey::TEMPERATURE);
            take(&mut p.tint, SocketKey::TINT);
            take(&mut p.vibrance, SocketKey::VIBRANCE);
            take(&mut p.saturation, SocketKey::SATURATION);
            take(&mut p.strength, SocketKey::STRENGTH);
        }
        NodeParams::Presence(p) => {
            take(&mut p.texture, SocketKey::TEXTURE);
            take(&mut p.clarity, SocketKey::CLARITY);
            take(&mut p.dehaze, SocketKey::DEHAZE);
            take(&mut p.strength, SocketKey::STRENGTH);
        }
        NodeParams::Vignette(p) => {
            take(&mut p.amount, SocketKey::AMOUNT);
            take(&mut p.midpoint, SocketKey::MIDPOINT);
            take(&mut p.roundness, SocketKey::ROUNDNESS);
            take(&mut p.feather, SocketKey::FEATHER);
            take(&mut p.highlights, SocketKey::HIGHLIGHTS);
            take(&mut p.center_x, SocketKey::CENTER_X);
            take(&mut p.center_y, SocketKey::CENTER_Y);
            take(&mut p.strength, SocketKey::STRENGTH);
        }
        NodeParams::FilmGrain(p) => {
            take(&mut p.amount, SocketKey::AMOUNT);
            take(&mut p.size, SocketKey::SIZE);
            take(&mut p.roughness, SocketKey::ROUGHNESS);
            if let Some(&v) = node.scalar_inputs.get(&SocketKey::SEED) {
                p.seed = v.round() as i32;
            }
            take(&mut p.strength, SocketKey::STRENGTH);
        }
        NodeParams::Glow(p) => {
            take(&mut p.amount, SocketKey::AMOUNT);
            take(&mut p.threshold, SocketKey::THRESHOLD);
            take(&mut p.radius, SocketKey::RADIUS);
            take(&mut p.spread, SocketKey::SPREAD);
            take(&mut p.halation, SocketKey::HALATION);
            take(&mut p.strength, SocketKey::STRENGTH);
        }
        NodeParams::ToneCurve(p) => take(&mut p.strength, SocketKey::STRENGTH),
        NodeParams::ColorMixer(p) => take(&mut p.strength, SocketKey::STRENGTH),
        NodeParams::ColorGrading(p) => {
            take(&mut p.blending, SocketKey::BLENDING);
            take(&mut p.balance, SocketKey::BALANCE);
            take(&mut p.strength, SocketKey::STRENGTH);
        }
        NodeParams::Sharpen(p) => {
            take(&mut p.amount, SocketKey::AMOUNT);
            take(&mut p.radius, SocketKey::RADIUS);
            take(&mut p.detail, SocketKey::DETAIL);
            take(&mut p.masking, SocketKey::MASKING);
            take(&mut p.strength, SocketKey::STRENGTH);
        }
        NodeParams::Denoise(p) => {
            take(&mut p.luminance, SocketKey::LUMINANCE_NR);
            take(&mut p.color, SocketKey::COLOR_NR);
            take(&mut p.detail, SocketKey::DETAIL);
            take(&mut p.strength, SocketKey::STRENGTH);
        }
        NodeParams::Lut3d(p) => {
            take(&mut p.intensity, SocketKey::INTENSITY);
            take(&mut p.strength, SocketKey::STRENGTH);
        }
        NodeParams::CropStraighten(p) => take(&mut p.straighten, SocketKey::STRAIGHTEN),
        NodeParams::LensCorrection(p) => {
            take(&mut p.distortion, SocketKey::DISTORTION);
            take(&mut p.chromatic_aberration, SocketKey::CHROMATIC_ABERRATION);
            take(&mut p.vertical, SocketKey::VERTICAL);
            take(&mut p.horizontal, SocketKey::HORIZONTAL);
        }
        NodeParams::Offset(p) => {
            take(&mut p.offset_x, SocketKey::OFFSET_X);
            take(&mut p.offset_y, SocketKey::OFFSET_Y);
        }
        NodeParams::PhotoMask(p) => {
            take(&mut p.feather, SocketKey::FEATHER);
            take(&mut p.tolerance, SocketKey::TOLERANCE);
            take(&mut p.softness, SocketKey::SOFTNESS);
        }
        NodeParams::BlackAndWhite(p) => take(&mut p.strength, SocketKey::STRENGTH),
        NodeParams::ColorCalibration(p) => take(&mut p.strength, SocketKey::STRENGTH),
        NodeParams::BlendingEffect { layers } => {
            for (idx, layer) in layers.iter_mut().take(MAX_BLEND_LAYERS).enumerate() {
                take(&mut layer.opacity, SocketKey::BLEND_LAYER_OPACITIES[idx]);
            }
        }
        NodeParams::Mix { factor } => take(factor, SocketKey::FACTOR),
        NodeParams::DepthOfField { focus, size, .. } => {
            take(focus, SocketKey::FOCUS);
            take(size, SocketKey::SIZE);
        }
        NodeParams::Transform {
            x,
            y,
            rotation,
            scale,
        } => {
            take(x, SocketKey::X);
            take(y, SocketKey::Y);
            take(rotation, SocketKey::ROTATION);
            take(scale, SocketKey::SCALE);
        }
        NodeParams::Tile {
            columns,
            rows,
            offset_x,
            offset_y,
            ..
        } => {
            if let Some(&v) = node.scalar_inputs.get(&SocketKey::COLUMNS) {
                *columns = duckx_core::tile_count_from_number(v);
            }
            if let Some(&v) = node.scalar_inputs.get(&SocketKey::ROWS) {
                *rows = duckx_core::tile_count_from_number(v);
            }
            take(offset_x, SocketKey::OFFSET_X);
            take(offset_y, SocketKey::OFFSET_Y);
        }
        // New W / New H stay in scalar inputs. They replace the typed pixel size.
        NodeParams::ResizeImage { .. } => {}
        NodeParams::Noise(noise) => {
            for key in NoiseParams::NUMBER_SOCKETS {
                if let Some(&value) = node.scalar_inputs.get(&key) {
                    noise.apply_number(key, f64::from(value));
                }
            }
            *noise = noise.sanitized();
        }
        _ => {}
    }
    params.sanitize();
    params
}

/// Long-edge ratio of a scaled buffer to its full-resolution size, at most `1.0`.
fn dims_ratio(scaled: (u32, u32), full: (u32, u32)) -> f32 {
    let full_edge = full.0.max(full.1).max(1) as f32;
    let scaled_edge = scaled.0.max(scaled.1).max(1) as f32;
    (scaled_edge / full_edge).clamp(0.0001, 1.0)
}

/// Buffer scale a node works at: its `IMAGE` input, else its first image input.
fn input_buffer_scale(
    wires: &[ImageWire],
    scales: &HashMap<(ObjectId, SocketKey), f32>,
) -> Option<f32> {
    let pick = wires
        .iter()
        .find(|wire| wire.to_socket == SocketKey::IMAGE)
        .or_else(|| wires.first())?;
    scales.get(&(pick.from_object, pick.from_socket)).copied()
}

fn scale_dims_uniform(w: u32, h: u32, scale: f32) -> (u32, u32) {
    let w = w.max(1);
    let h = h.max(1);
    if !scale.is_finite() || scale >= 1.0 - 1e-6 {
        return (w, h);
    }
    let s = scale.clamp(0.0001, 1.0);
    (
        (w as f32 * s).round().max(1.0) as u32,
        (h as f32 * s).round().max(1.0) as u32,
    )
}

fn dim_from_scalar(v: f32) -> u32 {
    if !v.is_finite() {
        return 1;
    }
    v.round().clamp(1.0, 16_384.0) as u32
}

fn static_node_native_size(
    id: ObjectId,
    snap: &NodeEvalSnapshot,
    full_sizes: &HashMap<(ObjectId, SocketKey), (u32, u32)>,
    visited: &mut HashSet<ObjectId>,
) -> Option<(u32, u32)> {
    if !visited.insert(id) {
        return None;
    }
    if let Some(&sz) = full_sizes.get(&(id, SocketKey::IMAGE)) {
        return Some(sz);
    }
    let spec = snap.nodes_topo.iter().find(|n| n.id == id)?;
    match &spec.params {
        NodeParams::Color { .. } => None,
        NodeParams::ColorRamp(_) => spec
            .image_wires
            .iter()
            .find(|w| w.to_socket == SocketKey::FACTOR)
            .and_then(|w| static_node_native_size(w.from_object, snap, full_sizes, visited)),
        NodeParams::Blank { .. } => spec.params.blank_pixel_size(),
        NodeParams::Noise(noise) => spec
            .image_wires
            .iter()
            .find(|w| w.to_socket == SocketKey::IMAGE)
            .and_then(|w| static_node_native_size(w.from_object, snap, full_sizes, visited))
            .or(Some((noise.width, noise.height))),
        NodeParams::Rasterize { .. } | NodeParams::TextToImage(_) => spec
            .raster
            .as_ref()
            .map(|b| (b.full_width, b.full_height))
            .or_else(|| {
                if let (NodeParams::TextToImage(params), Some(tti_spec)) =
                    (&spec.params, spec.tti_ascii_spec.as_ref())
                    && let Some(wire) = spec
                        .value_wires
                        .iter()
                        .find(|w| w.to_socket == SocketKey::TEXT)
                    && let Some((iw, ih)) =
                        static_node_native_size(wire.from_object, snap, full_sizes, visited)
                    && let Some(i2a_spec) =
                        snap.nodes_topo.iter().find(|n| n.id == wire.from_object)
                    && let NodeParams::ImageToAscii(opts) = resolve_node_params(i2a_spec)
                {
                    let (gw, gh) = duckx_core::compute_ascii_image_dims(iw, ih, &opts);
                    Some(duckx_core::ascii_grid_image_dims(
                        gw,
                        gh,
                        duckx_core::AsciiArtboard::DEFAULT_CELL_W,
                        duckx_core::AsciiArtboard::DEFAULT_CELL_H,
                        params.padding,
                        tti_spec.target_width,
                    ))
                } else {
                    None
                }
            }),
        NodeParams::BlendingEffect { .. } | NodeParams::Mix { .. } => spec
            .image_wires
            .iter()
            .find_map(|w| static_node_native_size(w.from_object, snap, full_sizes, visited)),
        _ => spec
            .image_wires
            .iter()
            .find(|w| w.to_socket == SocketKey::IMAGE)
            .or_else(|| spec.image_wires.first())
            .and_then(|w| static_node_native_size(w.from_object, snap, full_sizes, visited)),
    }
}

/// Resolves the target native canvas size for resolution-independent fill nodes
/// (`Color`, unwired `ColorRamp`) by inspecting concrete sibling image inputs on
/// downstream nodes (e.g. `Layers`, `Mix`). Falls back to `COLOR_DEFAULT_SIZE`.
fn resolve_fill_native_size(
    node_id: ObjectId,
    snap: &NodeEvalSnapshot,
    full_sizes: &HashMap<(ObjectId, SocketKey), (u32, u32)>,
) -> (u32, u32) {
    let mut seen = HashSet::new();
    let mut queue = VecDeque::new();
    seen.insert(node_id);
    queue.push_back(node_id);
    while let Some(curr) = queue.pop_front() {
        for downstream in &snap.nodes_topo {
            if !downstream.image_wires.iter().any(|w| w.from_object == curr) {
                continue;
            }
            for wire in &downstream.image_wires {
                if wire.from_object == curr {
                    continue;
                }
                if let Some(sz) =
                    static_node_native_size(wire.from_object, snap, full_sizes, &mut HashSet::new())
                {
                    return (sz.0.max(1), sz.1.max(1));
                }
            }
            if seen.insert(downstream.id) {
                queue.push_back(downstream.id);
            }
        }
    }
    (COLOR_DEFAULT_SIZE, COLOR_DEFAULT_SIZE)
}

fn wired_full_size(
    wires: &[ImageWire],
    socket: SocketKey,
    full_sizes: &HashMap<(ObjectId, SocketKey), (u32, u32)>,
    images: &HashMap<SocketKey, Arc<DecodedImage>>,
) -> Option<(u32, u32)> {
    if let Some(wire) = wires.iter().find(|wire| wire.to_socket == socket)
        && let Some(size) = full_sizes.get(&(wire.from_object, wire.from_socket))
    {
        return Some(*size);
    }
    images
        .get(&socket)
        .map(|img| (img.width.max(1), img.height.max(1)))
}

/// Full pixel size this node writes, before preview scaling.
fn native_output_size(
    node: &EvalNodeSpec,
    params: &NodeParams,
    wires: &[ImageWire],
    images: &HashMap<SocketKey, Arc<DecodedImage>>,
    full_sizes: &HashMap<(ObjectId, SocketKey), (u32, u32)>,
    blank_native: Option<(u32, u32)>,
    fill_native: Option<(u32, u32)>,
    raster_full: Option<(u32, u32)>,
) -> (u32, u32) {
    match params {
        NodeParams::Color { .. } => fill_native.unwrap_or((COLOR_DEFAULT_SIZE, COLOR_DEFAULT_SIZE)),
        NodeParams::Math { .. } => crate::math_ops::MATH_IMAGE_KEYS
            .into_iter()
            .find_map(|key| wired_full_size(wires, key, full_sizes, images))
            .unwrap_or((RGB_NATIVE_SIZE, RGB_NATIVE_SIZE)),
        NodeParams::VectorMath { .. } => crate::math_ops::VMATH_IMAGE_KEYS
            .into_iter()
            .find_map(|key| wired_full_size(wires, key, full_sizes, images))
            .unwrap_or((RGB_NATIVE_SIZE, RGB_NATIVE_SIZE)),
        NodeParams::MapRange { .. } => crate::math_ops::MAP_RANGE_IMAGE_KEYS
            .into_iter()
            .find_map(|key| wired_full_size(wires, key, full_sizes, images))
            .unwrap_or((RGB_NATIVE_SIZE, RGB_NATIVE_SIZE)),
        NodeParams::Clamp { .. } => crate::math_ops::CLAMP_IMAGE_KEYS
            .into_iter()
            .find_map(|key| wired_full_size(wires, key, full_sizes, images))
            .unwrap_or((RGB_NATIVE_SIZE, RGB_NATIVE_SIZE)),
        NodeParams::ColorRamp(_) => wired_full_size(wires, SocketKey::FACTOR, full_sizes, images)
            .or(fill_native)
            .unwrap_or((COLOR_DEFAULT_SIZE, COLOR_DEFAULT_SIZE)),
        NodeParams::Blank { .. } => blank_native.unwrap_or((1, 1)),
        NodeParams::Rasterize { .. } | NodeParams::TextToImage(_) => {
            raster_full.unwrap_or((1, 1))
        }
        NodeParams::ResizeImage { .. } => {
            resize_full_target(node, wires, images, full_sizes, params).unwrap_or((1, 1))
        }
        NodeParams::CropStraighten(p) => wired_full_size(wires, SocketKey::IMAGE, full_sizes, images)
            .map(|(w, h)| p.output_dims(w, h))
            .unwrap_or((1, 1)),
        NodeParams::PhotoMask(_) => wired_full_size(wires, SocketKey::IMAGE, full_sizes, images)
            .or(fill_native)
            .unwrap_or((COLOR_DEFAULT_SIZE, COLOR_DEFAULT_SIZE)),
        NodeParams::Transform {
            x,
            y,
            rotation,
            scale,
        } => {
            let (src_w, src_h) =
                wired_full_size(wires, SocketKey::IMAGE, full_sizes, images).unwrap_or((1, 1));
            node_ops::transform_canvas_size(src_w, src_h, *x, *y, *rotation, *scale)
        }
        NodeParams::Tile {
            size_mode,
            columns,
            rows,
            ..
        } => {
            let (src_w, src_h) =
                wired_full_size(wires, SocketKey::IMAGE, full_sizes, images).unwrap_or((1, 1));
            duckx_core::tile_output_size(src_w, src_h, *columns, *rows, *size_mode)
                .unwrap_or((1, 1))
        }
        NodeParams::Mix { .. } => wired_full_size(wires, SocketKey::IMAGE_A, full_sizes, images)
            .or_else(|| wired_full_size(wires, SocketKey::IMAGE_B, full_sizes, images))
            .unwrap_or((1, 1)),
        NodeParams::BlendingEffect { layers } => layers
            .iter()
            .take(MAX_BLEND_LAYERS)
            .enumerate()
            .filter(|(_, layer)| layer.visible)
            .find_map(|(idx, _)| {
                wired_full_size(
                    wires,
                    SocketKey::BLEND_LAYER_IMAGES[idx],
                    full_sizes,
                    images,
                )
            })
            .unwrap_or((1, 1)),
        NodeParams::Noise(noise) => wired_full_size(wires, SocketKey::IMAGE, full_sizes, images)
            .unwrap_or((noise.width.max(1), noise.height.max(1))),
        NodeParams::Channels {
            mode: ChannelMode::Combine,
            custom_channels,
        } => {
            let mut keys = vec![
                SocketKey::RGB,
                SocketKey::R,
                SocketKey::G,
                SocketKey::BL,
                SocketKey::ALPHA,
            ];
            let extra = custom_channels.len().min(MAX_CUSTOM_CHANNELS);
            keys.extend_from_slice(&SocketKey::CUSTOM_CHANNELS[..extra]);
            keys.into_iter()
                .find_map(|key| wired_full_size(wires, key, full_sizes, images))
                .unwrap_or((1, 1))
        }
        _ => wired_full_size(wires, SocketKey::IMAGE, full_sizes, images)
            .or_else(|| {
                wires.iter().find_map(|wire| {
                    full_sizes
                        .get(&(wire.from_object, wire.from_socket))
                        .copied()
                })
            })
            .unwrap_or((1, 1)),
    }
}

fn resize_full_target(
    node: &EvalNodeSpec,
    wires: &[ImageWire],
    images: &HashMap<SocketKey, Arc<DecodedImage>>,
    full_sizes: &HashMap<(ObjectId, SocketKey), (u32, u32)>,
    params: &NodeParams,
) -> Option<(u32, u32)> {
    let NodeParams::ResizeImage {
        fit,
        width,
        height,
        scale,
        long_edge,
        ..
    } = params
    else {
        return None;
    };
    let (base_w, base_h) =
        wired_full_size(wires, SocketKey::IMAGE, full_sizes, images).unwrap_or((1, 1));
    let (size_w, size_h) = match fit {
        ResizeFit::Pixels => (
            node.scalar_inputs
                .get(&SocketKey::OUT_W)
                .copied()
                .map(dim_from_scalar)
                .unwrap_or(*width),
            node.scalar_inputs
                .get(&SocketKey::OUT_H)
                .copied()
                .map(dim_from_scalar)
                .unwrap_or(*height),
        ),
        ResizeFit::Scale | ResizeFit::LongEdge => (base_w, base_h),
    };
    Some(fit.output_size(size_w, size_h, *scale, *long_edge, base_w, base_h))
}

const OUT_IMAGE: [SocketKey; 1] = [SocketKey::IMAGE];
const OUT_CHROMA_KEY: [SocketKey; 2] = [SocketKey::IMAGE, SocketKey::BW];
const OUT_COLOR_RAMP: [SocketKey; 2] = [SocketKey::IMAGE, SocketKey::ALPHA];
const OUT_CHANNELS_ALL: [SocketKey; 12] = [
    SocketKey::R,
    SocketKey::G,
    SocketKey::BL,
    SocketKey::ALPHA,
    SocketKey::CUSTOM_0,
    SocketKey::CUSTOM_1,
    SocketKey::CUSTOM_2,
    SocketKey::CUSTOM_3,
    SocketKey::CUSTOM_4,
    SocketKey::CUSTOM_5,
    SocketKey::CUSTOM_6,
    SocketKey::CUSTOM_7,
];

fn output_sockets(params: &NodeParams) -> &'static [SocketKey] {
    match params {
        NodeParams::Channels {
            mode: ChannelMode::Separate,
            custom_channels,
        } => {
            let extra = custom_channels.len().min(MAX_CUSTOM_CHANNELS);
            &OUT_CHANNELS_ALL[..4 + extra]
        }
        NodeParams::ChromaKey { .. } => &OUT_CHROMA_KEY,
        NodeParams::ColorRamp(_) => &OUT_COLOR_RAMP,
        _ => &OUT_IMAGE,
    }
}

fn remember(
    cache: &Arc<Mutex<NodeImageCache>>,
    key: CacheKey,
    image: &Arc<DecodedImage>,
    input_fp: u64,
    params_fp: u64,
) {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    input_fp.hash(&mut hasher);
    params_fp.hash(&mut hasher);
    if let CacheKey::Node { socket, .. } = &key {
        socket.hash(&mut hasher);
    }
    if let Ok(mut guard) = cache.lock() {
        guard.insert(key, Arc::clone(image), hasher.finish());
    }
}

fn decode_encoded(bytes: &[u8], cancel: &AtomicBool) -> Result<Option<Arc<DecodedImage>>, String> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let decoded = crate::multichannel::decode_image_bytes(bytes)?;
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    Ok(Some(Arc::new(decoded)))
}

fn hash_params_for_node(params: &NodeParams, node: &EvalNodeSpec) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    params.eval_hash(&mut h);
    if matches!(
        params,
        NodeParams::Rasterize { .. } | NodeParams::TextToImage(_)
    ) {
        if let Some(bake) = &node.raster {
            bake.source_id.hash(&mut h);
            bake.source_stamp.hash(&mut h);
            bake.world_bounds.min.x.to_bits().hash(&mut h);
            bake.world_bounds.min.y.to_bits().hash(&mut h);
            bake.world_bounds.max.x.to_bits().hash(&mut h);
            bake.world_bounds.max.y.to_bits().hash(&mut h);
        } else {
            0u8.hash(&mut h);
        }
    }
    if let NodeParams::ResizeImage { fit, .. } = params
        && *fit == ResizeFit::Pixels
    {
        hash_resize_scalar(node.scalar_inputs.get(&SocketKey::OUT_W), &mut h);
        hash_resize_scalar(node.scalar_inputs.get(&SocketKey::OUT_H), &mut h);
    }
    h.finish()
}

fn hash_resize_scalar(value: Option<&f32>, hasher: &mut impl std::hash::Hasher) {
    match value {
        Some(v) => v.to_bits().hash(hasher),
        None => 0u8.hash(hasher),
    }
}

fn eval_image_node(
    input: &DecodedImage,
    params: &NodeParams,
    cancel: &AtomicBool,
) -> Result<Option<DecodedImage>, String> {
    let w = input.width;
    let h = input.height;
    let src = &input.rgba;
    if src.len() < (w as usize) * (h as usize) * 4 {
        return Err("Corrupt image buffer".to_string());
    }
    let mut dst = vec![0u8; (w as usize) * (h as usize) * 4];
    let row_bytes = (w as usize) * 4;

    match params {
        NodeParams::Invert { amount } => {
            let t = (amount / 100.0).clamp(0.0, 1.0);
            let mut y = 0u32;
            while y < h {
                if cancel.load(Ordering::Relaxed) {
                    return Ok(None);
                }
                let y_end = (y + STRIP_ROWS).min(h);
                let start = y as usize * row_bytes;
                let end = y_end as usize * row_bytes;
                for (s, d) in src[start..end]
                    .chunks_exact(4)
                    .zip(dst[start..end].chunks_exact_mut(4))
                {
                    if (t - 1.0).abs() <= 1e-4 {
                        d[0] = 255 - s[0];
                        d[1] = 255 - s[1];
                        d[2] = 255 - s[2];
                    } else if t <= 1e-4 {
                        d[0] = s[0];
                        d[1] = s[1];
                        d[2] = s[2];
                    } else {
                        for c in 0..3 {
                            let inv = 255.0 - s[c] as f32;
                            d[c] = (s[c] as f32 + (inv - s[c] as f32) * t)
                                .round()
                                .clamp(0.0, 255.0) as u8;
                        }
                    }
                    d[3] = s[3];
                }
                y = y_end;
            }
        }
        NodeParams::Levels {
            in_black,
            in_white,
            gamma,
            out_black,
            out_white,
        } => {
            let lut = build_levels_lut(*in_black, *in_white, *gamma, *out_black, *out_white);
            let mut y = 0u32;
            while y < h {
                if cancel.load(Ordering::Relaxed) {
                    return Ok(None);
                }
                let y_end = (y + STRIP_ROWS).min(h);
                let start = y as usize * row_bytes;
                let end = y_end as usize * row_bytes;
                for (s, d) in src[start..end]
                    .chunks_exact(4)
                    .zip(dst[start..end].chunks_exact_mut(4))
                {
                    d[0] = lut[s[0] as usize];
                    d[1] = lut[s[1] as usize];
                    d[2] = lut[s[2] as usize];
                    d[3] = s[3];
                }
                y = y_end;
            }
        }
        NodeParams::ImageOutput(_) | NodeParams::Value { .. } => {
            return Ok(Some(input.clone()));
        }
        other => {
            return Err(format!(
                "{} is not implemented on the single-image path",
                other.kind().default_title()
            ));
        }
    }

    Ok(Some(DecodedImage {
        width: w,
        height: h,
        rgba: Arc::<[u8]>::from(dst),
        extra_channels: input.extra_channels.clone(),
    }))
}

fn build_levels_lut(
    in_black: f32,
    in_white: f32,
    gamma: f32,
    out_black: f32,
    out_white: f32,
) -> [u8; 256] {
    let mut lut = [0u8; 256];
    let ib = in_black.clamp(0.0, 255.0);
    let iw = in_white.clamp(0.0, 255.0);
    let inv_gamma = 1.0 / gamma.clamp(0.01, 10.0);
    let ob = out_black.clamp(0.0, 255.0);
    let ow = out_white.clamp(0.0, 255.0);
    let in_span = (iw - ib).max(1.0);

    for (idx, slot) in lut.iter_mut().enumerate() {
        let v = idx as f32;
        let norm = ((v - ib) / in_span).clamp(0.0, 1.0);
        let gamma_adj = norm.powf(inv_gamma);
        let mapped = ob + gamma_adj * (ow - ob);
        *slot = mapped.round().clamp(0.0, 255.0) as u8;
    }
    lut
}

fn resize_bilinear_cancellable(
    src: &DecodedImage,
    dst_w: u32,
    dst_h: u32,
    cancel: &AtomicBool,
) -> Option<DecodedImage> {
    let sw = src.width.max(1);
    let sh = src.height.max(1);
    let dw = dst_w.max(1);
    let dh = dst_h.max(1);
    let mut out = vec![0u8; (dw as usize) * (dh as usize) * 4];
    let x_ratio = sw as f32 / dw as f32;
    let y_ratio = sh as f32 / dh as f32;

    for dy in 0..dh {
        if dy % STRIP_ROWS == 0 && cancel.load(Ordering::Relaxed) {
            return None;
        }
        let sy = ((dy as f32 + 0.5) * y_ratio - 0.5).clamp(0.0, (sh - 1) as f32);
        let y0 = sy.floor() as u32;
        let y1 = (y0 + 1).min(sh - 1);
        let fy = sy - y0 as f32;

        for dx in 0..dw {
            let sx = ((dx as f32 + 0.5) * x_ratio - 0.5).clamp(0.0, (sw - 1) as f32);
            let x0 = sx.floor() as u32;
            let x1 = (x0 + 1).min(sw - 1);
            let fx = sx - x0 as f32;

            let i00 = ((y0 * sw + x0) * 4) as usize;
            let i10 = ((y0 * sw + x1) * 4) as usize;
            let i01 = ((y1 * sw + x0) * 4) as usize;
            let i11 = ((y1 * sw + x1) * 4) as usize;
            let dst_idx = ((dy * dw + dx) * 4) as usize;

            let a00 = src.rgba[i00 + 3] as f32 / 255.0;
            let a10 = src.rgba[i10 + 3] as f32 / 255.0;
            let a01 = src.rgba[i01 + 3] as f32 / 255.0;
            let a11 = src.rgba[i11 + 3] as f32 / 255.0;
            let top_a = a00 + (a10 - a00) * fx;
            let bot_a = a01 + (a11 - a01) * fx;
            let out_a = top_a + (bot_a - top_a) * fy;

            if out_a <= 1.0 / 512.0 {
                out[dst_idx..dst_idx + 4].copy_from_slice(&[0, 0, 0, 0]);
            } else {
                let inv_a = 1.0 / out_a;
                for c in 0..3 {
                    let p00 = src.rgba[i00 + c] as f32 * a00;
                    let p10 = src.rgba[i10 + c] as f32 * a10;
                    let p01 = src.rgba[i01 + c] as f32 * a01;
                    let p11 = src.rgba[i11 + c] as f32 * a11;
                    let top = p00 + (p10 - p00) * fx;
                    let bot = p01 + (p11 - p01) * fx;
                    let premul = top + (bot - top) * fy;
                    out[dst_idx + c] = (premul * inv_a).round().clamp(0.0, 255.0) as u8;
                }
                out[dst_idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }

    let mut extra_channels = Vec::with_capacity(src.extra_channels.len());
    for ch in &src.extra_channels {
        let mut ch_out = vec![0u8; (dw as usize) * (dh as usize)];
        for dy in 0..dh {
            if dy % STRIP_ROWS == 0 && cancel.load(Ordering::Relaxed) {
                return None;
            }
            let sy = ((dy as f32 + 0.5) * y_ratio - 0.5).clamp(0.0, (sh - 1) as f32);
            let y0 = sy.floor() as u32;
            let y1 = (y0 + 1).min(sh - 1);
            let fy = sy - y0 as f32;
            for dx in 0..dw {
                let sx = ((dx as f32 + 0.5) * x_ratio - 0.5).clamp(0.0, (sw - 1) as f32);
                let x0 = sx.floor() as u32;
                let x1 = (x0 + 1).min(sw - 1);
                let fx = sx - x0 as f32;
                let p00 = ch.data.get((y0 * sw + x0) as usize).copied().unwrap_or(0) as f32;
                let p10 = ch.data.get((y0 * sw + x1) as usize).copied().unwrap_or(0) as f32;
                let p01 = ch.data.get((y1 * sw + x0) as usize).copied().unwrap_or(0) as f32;
                let p11 = ch.data.get((y1 * sw + x1) as usize).copied().unwrap_or(0) as f32;
                let top = p00 + (p10 - p00) * fx;
                let bot = p01 + (p11 - p01) * fx;
                ch_out[(dy * dw + dx) as usize] =
                    (top + (bot - top) * fy).round().clamp(0.0, 255.0) as u8;
            }
        }
        extra_channels.push(ExtraChannel {
            name: ch.name.clone(),
            data: Arc::<[u8]>::from(ch_out),
        });
    }

    Some(DecodedImage {
        width: dw,
        height: dh,
        rgba: Arc::<[u8]>::from(out),
        extra_channels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::{
        BlankBackground, BlankGradient, BlankUnit, NodeKind, NodeParams, NodePayload,
        OutputSettings, Transform2D,
    };
    use std::time::Duration;

    fn solid_png(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
        let img = RgbaImage::from_pixel(w, h, image::Rgba(rgba));
        let mut out = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(img)
            .write_to(&mut out, ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    fn drain_until_done(
        engine: &mut NodeEvalEngine,
        sink_id: ObjectId,
        job_id: u64,
    ) -> NodeEvalEvent {
        let start = Instant::now();
        loop {
            for ev in engine.poll() {
                match &ev {
                    NodeEvalEvent::Finished {
                        sink_id: s,
                        job_id: j,
                        ..
                    }
                    | NodeEvalEvent::Cancelled {
                        sink_id: s,
                        job_id: j,
                        ..
                    }
                    | NodeEvalEvent::Failed {
                        sink_id: s,
                        job_id: j,
                        ..
                    } if *s == sink_id && *j == job_id => return ev,
                    _ => {}
                }
            }
            if start.elapsed() > Duration::from_secs(5) {
                panic!("timed out waiting for node eval job {job_id}");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn invert_and_levels_eval_produces_expected_pixels() {
        let mut doc = Document::new();
        let bytes = solid_png(4, 4, [100, 150, 200, 255]);
        let img = doc
            .add_image("src", 4.0, 4.0, &bytes, Transform2D::IDENTITY, None)
            .unwrap();
        let inv = doc
            .add_node(
                "Invert",
                NodePayload::from_params(NodeParams::Invert { amount: 100.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let lvl = doc
            .add_node(
                "Levels",
                NodePayload::from_params(
                    NodeParams::Levels {
                        in_black: 0.0,
                        in_white: 255.0,
                        gamma: 1.0,
                        out_black: 10.0,
                        out_white: 255.0,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out = doc
            .add_node(
                "Output",
                NodePayload::from_params(
                    NodeParams::ImageOutput(OutputSettings {
                        preview: PreviewResolution::Percent(100),
                        ..OutputSettings::default()
                    }),
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(img, SocketKey::IMAGE, inv, SocketKey::IMAGE)
            .unwrap();
        doc.connect(inv, SocketKey::IMAGE, lvl, SocketKey::IMAGE)
            .unwrap();
        doc.connect(lvl, SocketKey::IMAGE, out, SocketKey::IMAGE)
            .unwrap();

        let snap = NodeEvalSnapshot::capture(
            &doc,
            out,
            EvalResolution::Preview(PreviewResolution::Percent(100)),
            None,
            |_| None,
        )
        .unwrap();
        let mut engine = NodeEvalEngine::new();
        let (job_id, _) = engine.submit(NodeJobLane::Preview, snap);
        let NodeEvalEvent::Finished {
            image,
            bgra,
            full_dims,
            ..
        } = drain_until_done(&mut engine, out, job_id)
        else {
            panic!("expected Finished");
        };
        assert_eq!(full_dims, (4, 4));
        assert_eq!((image.width, image.height), (4, 4));
        // Inverted [100, 150, 200] -> [155, 105, 55], then Levels out_black=10..255:
        // 10 + (155/255)*245 = 158.9 -> 159
        assert_eq!(&image.rgba[0..4], &[159, 111, 63, 255]);
        assert_eq!(&bgra.unwrap()[0..4], &[63, 111, 159, 255]);
    }

    #[test]
    fn preview_downscale_percent_and_long_edge_preserves_aspect_ratio() {
        let mut doc = Document::new();
        let bytes = solid_png(320, 180, [40, 80, 120, 255]);
        let img = doc
            .add_image("4k-ish", 320.0, 180.0, &bytes, Transform2D::IDENTITY, None)
            .unwrap();
        let out = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(img, SocketKey::IMAGE, out, SocketKey::IMAGE)
            .unwrap();

        let mut engine = NodeEvalEngine::new();
        let snap_pct = NodeEvalSnapshot::capture(
            &doc,
            out,
            EvalResolution::Preview(PreviewResolution::Percent(25)),
            None,
            |_| None,
        )
        .unwrap();
        let (j1, _) = engine.submit(NodeJobLane::Preview, snap_pct);
        let NodeEvalEvent::Finished {
            image, full_dims, ..
        } = drain_until_done(&mut engine, out, j1)
        else {
            panic!("expected Finished");
        };
        assert_eq!(full_dims, (320, 180));
        assert_eq!((image.width, image.height), (80, 45));

        let snap_edge = NodeEvalSnapshot::capture(
            &doc,
            out,
            EvalResolution::Preview(PreviewResolution::LongEdge(128)),
            None,
            |_| None,
        )
        .unwrap();
        let (j2, _) = engine.submit(NodeJobLane::Preview, snap_edge);
        let NodeEvalEvent::Finished { image, .. } = drain_until_done(&mut engine, out, j2) else {
            panic!("expected Finished");
        };
        assert_eq!((image.width, image.height), (128, 72));
    }

    #[test]
    fn long_edge_preview_scales_multi_source_and_transform_uniformly() {
        let mut doc = Document::new();
        let bg_bytes = solid_png(400, 200, [0, 0, 255, 255]);
        let fg_bytes = solid_png(100, 200, [255, 0, 0, 255]);
        let bg = doc
            .add_image("BG", 400.0, 200.0, &bg_bytes, Transform2D::IDENTITY, None)
            .unwrap();
        let fg = doc
            .add_image("FG", 100.0, 200.0, &fg_bytes, Transform2D::IDENTITY, None)
            .unwrap();
        let xf = doc
            .add_node(
                "XF",
                NodePayload::from_params(
                    NodeParams::Transform {
                        x: 150.0,
                        y: 0.0,
                        rotation: 0.0,
                        scale: 1.0,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let comp = doc
            .add_node(
                "Comp",
                NodePayload::new(NodeKind::BlendingEffect),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(fg, SocketKey::IMAGE, xf, SocketKey::IMAGE)
            .unwrap();
        doc.connect(bg, SocketKey::IMAGE, comp, SocketKey::IMAGE_A)
            .unwrap();
        doc.connect(xf, SocketKey::IMAGE, comp, SocketKey::IMAGE_B)
            .unwrap();
        doc.connect(comp, SocketKey::IMAGE, out, SocketKey::IMAGE)
            .unwrap();

        let snap_full =
            NodeEvalSnapshot::capture(&doc, out, EvalResolution::Full, None, |_| None).unwrap();
        let full = eval_snapshot_blocking(&snap_full, None).unwrap();
        assert_eq!((full.width, full.height), (400, 200));

        let snap_prev = NodeEvalSnapshot::capture(
            &doc,
            out,
            EvalResolution::Preview(PreviewResolution::LongEdge(100)),
            None,
            |_| None,
        )
        .unwrap();
        let prev = eval_snapshot_blocking(&snap_prev, None).unwrap();
        assert_eq!((prev.width, prev.height), (100, 50));

        let px = |img: &DecodedImage, x: u32, y: u32| -> [u8; 4] {
            let i = ((y * img.width + x) * 4) as usize;
            [img.rgba[i], img.rgba[i + 1], img.rgba[i + 2], img.rgba[i + 3]]
        };
        // Full-res: red FG spans x=[150..250], so center (200, 100) is red and edges are blue.
        assert!(px(&full, 200, 100)[0] > 200 && px(&full, 200, 100)[2] < 40);
        assert!(px(&full, 40, 100)[2] > 200);
        assert!(px(&full, 360, 100)[2] > 200);
        // LongEdge(100) preview (0.25x): red FG must STILL sit at center (50, 25), NOT pushed off canvas.
        let center = px(&prev, 50, 25);
        assert!(
            center[0] > 200 && center[2] < 40,
            "preview center should be red FG, got {center:?}"
        );
        assert!(px(&prev, 10, 25)[2] > 200);
        assert!(px(&prev, 90, 25)[2] > 200);
    }

    #[test]
    fn per_node_cache_reuses_upstream_when_downstream_changes() {
        let mut doc = Document::new();
        let bytes = solid_png(16, 16, [50, 100, 150, 255]);
        let img = doc
            .add_image("src", 16.0, 16.0, &bytes, Transform2D::IDENTITY, None)
            .unwrap();
        let inv = doc
            .add_node(
                "Invert",
                NodePayload::new(NodeKind::Invert),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let lvl = doc
            .add_node(
                "Levels",
                NodePayload::new(NodeKind::Levels),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(img, SocketKey::IMAGE, inv, SocketKey::IMAGE)
            .unwrap();
        doc.connect(inv, SocketKey::IMAGE, lvl, SocketKey::IMAGE)
            .unwrap();
        doc.connect(lvl, SocketKey::IMAGE, out, SocketKey::IMAGE)
            .unwrap();

        let mut engine = NodeEvalEngine::new();
        let snap1 = NodeEvalSnapshot::capture(
            &doc,
            out,
            EvalResolution::Preview(PreviewResolution::Percent(100)),
            None,
            |_| None,
        )
        .unwrap();
        let (j1, _) = engine.submit(NodeJobLane::Preview, snap1);
        assert!(matches!(
            drain_until_done(&mut engine, out, j1),
            NodeEvalEvent::Finished { .. }
        ));
        let entries_after_first = engine.cache.lock().unwrap().entries.len();
        assert_eq!(entries_after_first, 2); // Invert + Levels

        // Mutate downstream Levels only -> Invert stays cached (still 2 entries total for same node key? No, Levels creates a new CacheKey)
        doc.replace_payload(
            lvl,
            Payload::Node(NodePayload::from_params(
                NodeParams::Levels {
                    in_black: 20.0,
                    in_white: 255.0,
                    gamma: 1.0,
                    out_black: 0.0,
                    out_white: 255.0,
                },
                false,
            )),
        );
        let snap2 = NodeEvalSnapshot::capture(
            &doc,
            out,
            EvalResolution::Preview(PreviewResolution::Percent(100)),
            None,
            |_| None,
        )
        .unwrap();
        let (j2, _) = engine.submit(NodeJobLane::Preview, snap2);
        assert!(matches!(
            drain_until_done(&mut engine, out, j2),
            NodeEvalEvent::Finished { .. }
        ));
        // Only 1 new cache entry was added (Levels); Invert was a cache hit!
        assert_eq!(engine.cache.lock().unwrap().entries.len(), 3);
    }

    #[test]
    fn cancel_flag_turns_missing_image_error_into_cancellation() {
        let kept: Result<Option<()>, String> = Err("No image connected".into());
        assert_eq!(
            classify_terminal(false, kept).unwrap_err(),
            "No image connected"
        );
        let raced: Result<Option<()>, String> = Err("No image connected".into());
        assert!(classify_terminal(true, raced).unwrap().is_none());
        let stopped: Result<Option<u8>, String> = Ok(None);
        assert!(classify_terminal(false, stopped).unwrap().is_none());
    }

    #[test]
    fn cancellation_aborts_mid_strip_and_new_submit_supersedes_old() {
        let decoded = DecodedImage::new_rgba(512, 512, Arc::from(vec![128u8; 512 * 512 * 4]));
        let cancel_mid = AtomicBool::new(true);
        let res =
            eval_image_node(&decoded, &NodeParams::Invert { amount: 100.0 }, &cancel_mid).unwrap();
        assert!(res.is_none(), "expected strip cancellation");

        let mut doc = Document::new();
        let bytes = solid_png(8, 8, [10, 20, 30, 255]);
        let img = doc
            .add_image("src", 8.0, 8.0, &bytes, Transform2D::IDENTITY, None)
            .unwrap();
        let out = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(img, SocketKey::IMAGE, out, SocketKey::IMAGE)
            .unwrap();

        let mut engine = NodeEvalEngine::new();
        let snap1 =
            NodeEvalSnapshot::capture(&doc, out, EvalResolution::Full, None, |_| None).unwrap();
        let snap2 = snap1.clone();
        let (_, flag1) = engine.submit(NodeJobLane::Preview, snap1);
        let (j2, flag2) = engine.submit(NodeJobLane::Preview, snap2);
        assert!(flag1.load(Ordering::Relaxed));
        assert!(!flag2.load(Ordering::Relaxed));
        assert!(matches!(
            drain_until_done(&mut engine, out, j2),
            NodeEvalEvent::Finished { .. }
        ));
    }

    #[test]
    fn auto_save_writes_full_res_and_refuses_missing_parent_directory() {
        let dir = std::env::temp_dir().join(format!("duckx-node-save-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut doc = Document::new();
        let bytes = solid_png(12, 8, [200, 100, 50, 255]);
        let img = doc
            .add_image("src", 12.0, 8.0, &bytes, Transform2D::IDENTITY, None)
            .unwrap();
        let inv = doc
            .add_node(
                "Invert",
                NodePayload::new(NodeKind::Invert),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(img, SocketKey::IMAGE, inv, SocketKey::IMAGE)
            .unwrap();
        doc.connect(inv, SocketKey::IMAGE, out, SocketKey::IMAGE)
            .unwrap();

        let mut engine = NodeEvalEngine::new();

        // Missing parent directory must fail and MUST NOT create the directory.
        let missing_dir = dir.join("does_not_exist");
        let bad_target = missing_dir.join("out.png");
        let snap_bad = NodeEvalSnapshot::capture(
            &doc,
            out,
            EvalResolution::Full,
            Some(bad_target.clone()),
            |_| None,
        )
        .unwrap();
        let (jb, _) = engine.submit(NodeJobLane::FullSave, snap_bad);
        let ev = drain_until_done(&mut engine, out, jb);
        assert!(matches!(ev, NodeEvalEvent::Failed { .. }));
        assert!(!missing_dir.exists());

        // Existing directory writes full-res PNG and overwrites cleanly.
        let good_target = dir.join("final.png");
        let snap_good = NodeEvalSnapshot::capture(
            &doc,
            out,
            EvalResolution::Full,
            Some(good_target.clone()),
            |_| None,
        )
        .unwrap();
        let (jg, _) = engine.submit(NodeJobLane::FullSave, snap_good);
        let NodeEvalEvent::Finished { saved_path, .. } = drain_until_done(&mut engine, out, jg)
        else {
            panic!("expected Finished");
        };
        assert_eq!(saved_path.as_deref(), Some(good_target.as_path()));
        let saved_img = image::open(&good_target).unwrap().to_rgba8();
        assert_eq!(saved_img.dimensions(), (12, 8));
        assert_eq!(saved_img.get_pixel(0, 0).0, [55, 155, 205, 255]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_input_threshold_resize_wh_and_rgb_evaluate() {
        use duckx_core::{NodeParams, ResizeFilter, ResizeFit, SocketKey};

        let dir = std::env::temp_dir().join(format!("duckx-node-proc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("src.png");
        image::RgbaImage::from_pixel(4, 2, image::Rgba([240, 10, 10, 255]))
            .save(&path)
            .unwrap();

        let mut doc = Document::new();
        let input = doc
            .add_node(
                "In",
                NodePayload::from_params(
                    NodeParams::ImageInput {
                        source: path.display().to_string(),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let threshold = doc
            .add_node(
                "Threshold",
                NodePayload::from_params(NodeParams::Threshold { threshold: 40.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let vw = doc
            .add_node(
                "W",
                NodePayload::from_params(NodeParams::Value { value: 6.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let vh = doc
            .add_node(
                "H",
                NodePayload::from_params(NodeParams::Value { value: 3.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let resize = doc
            .add_node(
                "Resize",
                NodePayload::from_params(
                    NodeParams::ResizeImage {
                        filter: ResizeFilter::Nearest,
                        fit: ResizeFit::Pixels,
                        width: 2,
                        height: 2,
                        scale: 100.0,
                        long_edge: 1920,
                        lock_ratio: false,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(input, SocketKey::IMAGE, threshold, SocketKey::IMAGE)
            .unwrap();
        doc.connect(threshold, SocketKey::IMAGE, resize, SocketKey::IMAGE)
            .unwrap();
        doc.connect(vw, SocketKey::VALUE, resize, SocketKey::OUT_W)
            .unwrap();
        doc.connect(vh, SocketKey::VALUE, resize, SocketKey::OUT_H)
            .unwrap();
        doc.connect(resize, SocketKey::IMAGE, out, SocketKey::IMAGE)
            .unwrap();

        let resize_px = doc
            .add_node(
                "ResizePx",
                NodePayload::from_params(
                    NodeParams::ResizeImage {
                        filter: ResizeFilter::Nearest,
                        fit: ResizeFit::Pixels,
                        width: 2,
                        height: 2,
                        scale: 50.0,
                        long_edge: 64,
                        lock_ratio: false,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out_px = doc
            .add_node(
                "OutPx",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(threshold, SocketKey::IMAGE, resize_px, SocketKey::IMAGE)
            .unwrap();
        doc.connect(resize_px, SocketKey::IMAGE, out_px, SocketKey::IMAGE)
            .unwrap();

        let mut engine = NodeEvalEngine::new();
        let snap_px =
            NodeEvalSnapshot::capture(&doc, out_px, EvalResolution::Full, None, |_| None).unwrap();
        let (job_px, _) = engine.submit(NodeJobLane::Preview, snap_px);
        let NodeEvalEvent::Finished { image, .. } = drain_until_done(&mut engine, out_px, job_px)
        else {
            panic!("expected Finished");
        };
        assert_eq!(
            (image.width, image.height),
            (2, 2),
            "typed W/H are the output when New W and New H are not connected"
        );

        let snap =
            NodeEvalSnapshot::capture(&doc, out, EvalResolution::Full, None, |_| None).unwrap();
        let (job, _) = engine.submit(NodeJobLane::Preview, snap);
        let NodeEvalEvent::Finished {
            image, full_dims, ..
        } = drain_until_done(&mut engine, out, job)
        else {
            panic!("expected Finished");
        };
        assert_eq!(full_dims, (6, 3));
        assert_eq!((image.width, image.height), (6, 3));
        assert_eq!(&image.rgba[..4], &[255, 255, 255, 255]);

        let rgb = doc
            .add_node(
                "RGB",
                NodePayload::from_params(
                    NodeParams::Color {
                        r: 0.0,
                        g: 128.0 / 255.0,
                        b: 1.0,
                        a: 1.0,
                        is_gradient: false,
                        gradient: duckx_core::BlankGradient::default(),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let rgb_out = doc
            .add_node(
                "RgbOut",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(rgb, SocketKey::IMAGE, rgb_out, SocketKey::IMAGE)
            .unwrap();
        let snap = NodeEvalSnapshot::capture(
            &doc,
            rgb_out,
            EvalResolution::Preview(duckx_core::PreviewResolution::Percent(50)),
            None,
            |_| None,
        )
        .unwrap();
        let (job, _) = engine.submit(NodeJobLane::Preview, snap);
        let NodeEvalEvent::Finished {
            image, full_dims, ..
        } = drain_until_done(&mut engine, rgb_out, job)
        else {
            panic!("expected Finished");
        };
        assert_eq!(full_dims, (512, 512));
        assert_eq!((image.width, image.height), (256, 256));
        assert_eq!(&image.rgba[..4], &[0, 128, 255, 255]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resize_pixels_follows_new_size_and_scale_keeps_the_base() {
        use duckx_core::{ResizeFilter, ResizeFit, SocketKey};

        let out_w = SocketKey::parse("out_w").unwrap();
        let out_h = SocketKey::parse("out_h").unwrap();
        assert_eq!(out_w, SocketKey::OUT_W);
        assert_eq!(out_h, SocketKey::OUT_H);
        assert_eq!(SocketKey::intern("out_w"), Some(SocketKey::OUT_W));
        assert_eq!(SocketKey::intern("out_h"), Some(SocketKey::OUT_H));
        assert_eq!(out_w.display_label(), "New W");
        assert_eq!(out_h.display_label(), "New H");

        let eval = |fit, width, height, scale, wires: &[(f32, SocketKey)]| {
            let mut doc = Document::new();
            let bytes = solid_png(10, 4, [8, 8, 8, 255]);
            let src = doc
                .add_image("src", 10.0, 4.0, &bytes, Transform2D::IDENTITY, None)
                .unwrap();
            let resize = doc
                .add_node(
                    "Resize",
                    NodePayload::from_params(
                        NodeParams::ResizeImage {
                            filter: ResizeFilter::Nearest,
                            fit,
                            width,
                            height,
                            scale,
                            long_edge: 1920,
                            lock_ratio: false,
                        },
                        false,
                    ),
                    Transform2D::IDENTITY,
                    None,
                )
                .unwrap();
            let out = doc
                .add_node(
                    "Out",
                    NodePayload::new(NodeKind::ImageOutput),
                    Transform2D::IDENTITY,
                    None,
                )
                .unwrap();
            doc.connect(src, SocketKey::IMAGE, resize, SocketKey::IMAGE)
                .unwrap();
            for (i, (value, socket)) in wires.iter().enumerate() {
                let value_node = doc
                    .add_node(
                        format!("v{i}"),
                        NodePayload::from_params(NodeParams::Value { value: *value }, false),
                        Transform2D::IDENTITY,
                        None,
                    )
                    .unwrap();
                doc.connect(value_node, SocketKey::VALUE, resize, *socket)
                    .unwrap();
            }
            doc.connect(resize, SocketKey::IMAGE, out, SocketKey::IMAGE)
                .unwrap();
            let mut engine = NodeEvalEngine::new();
            let snap =
                NodeEvalSnapshot::capture(&doc, out, EvalResolution::Full, None, |_| None).unwrap();
            let (job, _) = engine.submit(NodeJobLane::Preview, snap);
            let NodeEvalEvent::Finished { image, .. } = drain_until_done(&mut engine, out, job)
            else {
                panic!("expected Finished");
            };
            (image.width, image.height)
        };

        assert_eq!(
            eval(
                ResizeFit::Pixels,
                2,
                2,
                100.0,
                &[(6.0, SocketKey::OUT_W), (3.0, SocketKey::OUT_H)]
            ),
            (6, 3)
        );
        assert_eq!(
            eval(ResizeFit::Pixels, 2, 2, 100.0, &[(6.0, SocketKey::OUT_W)]),
            (6, 2)
        );
        assert_eq!(eval(ResizeFit::Scale, 2, 2, 100.0, &[]), (10, 4));
        assert_eq!(eval(ResizeFit::Scale, 2, 2, 50.0, &[]), (5, 2));
        assert_eq!(
            eval(
                ResizeFit::LongEdge,
                2,
                2,
                100.0,
                &[(9.0, SocketKey::OUT_W), (9.0, SocketKey::OUT_H)]
            ),
            (1920, 768)
        );
    }

    #[test]
    fn resize_preview_scales_the_image_size_once() {
        use duckx_core::{PreviewResolution, ResizeFilter, ResizeFit};

        let mut doc = Document::new();
        let bytes = solid_png(10, 4, [8, 8, 8, 255]);
        let src = doc
            .add_image("src", 10.0, 4.0, &bytes, Transform2D::IDENTITY, None)
            .unwrap();
        let resize = doc
            .add_node(
                "Resize",
                NodePayload::from_params(
                    NodeParams::ResizeImage {
                        filter: ResizeFilter::Nearest,
                        fit: ResizeFit::Scale,
                        width: 2,
                        height: 2,
                        scale: 50.0,
                        long_edge: 1920,
                        lock_ratio: false,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(src, SocketKey::IMAGE, resize, SocketKey::IMAGE)
            .unwrap();
        doc.connect(resize, SocketKey::IMAGE, out, SocketKey::IMAGE)
            .unwrap();
        let mut engine = NodeEvalEngine::new();
        let snap = NodeEvalSnapshot::capture(
            &doc,
            out,
            EvalResolution::Preview(PreviewResolution::Percent(50)),
            None,
            |_| None,
        )
        .unwrap();
        let (job, _) = engine.submit(NodeJobLane::Preview, snap);
        let NodeEvalEvent::Finished {
            image, full_dims, ..
        } = drain_until_done(&mut engine, out, job)
        else {
            panic!("expected Finished");
        };
        assert_eq!(full_dims, (5, 2));
        assert_eq!((image.width, image.height), (3, 1));
    }

    fn eval_blank(
        params: NodeParams,
        resolution: EvalResolution,
    ) -> (u32, u32, (u32, u32), [u8; 4]) {
        let mut doc = Document::new();
        let blank = doc
            .add_node(
                "Blank",
                NodePayload::from_params(params, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(blank, SocketKey::IMAGE, out, SocketKey::IMAGE)
            .unwrap();
        let mut engine = NodeEvalEngine::new();
        let snap = NodeEvalSnapshot::capture(&doc, out, resolution, None, |_| None).unwrap();
        let (job, _) = engine.submit(NodeJobLane::FullSave, snap);
        let NodeEvalEvent::Finished {
            image, full_dims, ..
        } = drain_until_done(&mut engine, out, job)
        else {
            panic!("expected Finished");
        };
        let last = image.rgba.len() - 4;
        assert_eq!(&image.rgba[..4], &image.rgba[last..]);
        (
            image.width,
            image.height,
            full_dims,
            [image.rgba[0], image.rgba[1], image.rgba[2], image.rgba[3]],
        )
    }

    #[test]
    fn blank_page_fills_the_page_and_preview_keeps_the_native_size() {
        let (w, h, full, px) = eval_blank(
            NodeParams::Blank {
                width: 4.0,
                height: 2.0,
                unit: BlankUnit::Inches,
                ppi: 100.0,
                background: BlankBackground::White,
                r: 9.0,
                g: 9.0,
                b: 9.0,
                gradient: BlankGradient::default(),
            },
            EvalResolution::Preview(PreviewResolution::Percent(50)),
        );
        assert_eq!((w, h), (200, 100));
        assert_eq!(full, (400, 200));
        assert_eq!(px, [255, 255, 255, 255]);

        let (w, h, full, px) = eval_blank(
            NodeParams::Blank {
                width: 80.0,
                height: 40.0,
                unit: BlankUnit::Pixels,
                ppi: 300.0,
                background: BlankBackground::Transparent,
                r: 200.0,
                g: 10.0,
                b: 10.0,
                gradient: BlankGradient::default(),
            },
            EvalResolution::Full,
        );
        assert_eq!((w, h), (80, 40));
        assert_eq!(full, (80, 40));
        assert_eq!(px, [0, 0, 0, 0]);

        let (w, h, full, px) = eval_blank(
            NodeParams::Blank {
                width: 2.0,
                height: 1.0,
                unit: BlankUnit::Centimeters,
                ppi: 254.0,
                background: BlankBackground::Custom,
                r: 1.0,
                g: 2.0,
                b: 3.0,
                gradient: BlankGradient::default(),
            },
            EvalResolution::Full,
        );
        assert_eq!((w, h), (200, 100));
        assert_eq!(full, (200, 100));
        assert_eq!(px, [1, 2, 3, 255]);
    }

    #[test]
    fn blank_gradient_runs_from_the_top_stop_to_the_bottom_stop() {
        let mut doc = Document::new();
        let blank = doc
            .add_node(
                "Blank",
                NodePayload::from_params(
                    NodeParams::Blank {
                        width: 4.0,
                        height: 4.0,
                        unit: BlankUnit::Pixels,
                        ppi: 72.0,
                        background: BlankBackground::Gradient,
                        r: 9.0,
                        g: 9.0,
                        b: 9.0,
                        gradient: BlankGradient::default(),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(blank, SocketKey::IMAGE, out, SocketKey::IMAGE)
            .unwrap();
        let mut engine = NodeEvalEngine::new();
        let snap =
            NodeEvalSnapshot::capture(&doc, out, EvalResolution::Full, None, |_| None).unwrap();
        let (job, _) = engine.submit(NodeJobLane::FullSave, snap);
        let NodeEvalEvent::Finished { image, .. } = drain_until_done(&mut engine, out, job) else {
            panic!("expected Finished");
        };
        assert_eq!((image.width, image.height), (4, 4));
        let gradient = BlankGradient::default();
        assert_eq!(&image.rgba[..4], &gradient.pixel(0, 0, 4, 4));
        let last = image.rgba.len() - 4;
        assert_eq!(&image.rgba[last..], &gradient.pixel(3, 3, 4, 4));
        assert!(image.rgba[0] > image.rgba[last]);
    }

    #[test]
    fn blank_parameter_wires_change_the_bitmap() {
        let mut doc = Document::new();
        let blank = doc
            .add_node(
                "Blank",
                NodePayload::from_params(
                    NodeParams::Blank {
                        width: 10.0,
                        height: 10.0,
                        unit: BlankUnit::Pixels,
                        ppi: 72.0,
                        background: BlankBackground::Custom,
                        r: 4.0,
                        g: 5.0,
                        b: 6.0,
                        gradient: BlankGradient::default(),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let width = doc
            .add_node(
                "W",
                NodePayload::from_params(NodeParams::Value { value: 6.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(width, SocketKey::VALUE, blank, SocketKey::WIDTH)
            .unwrap();
        doc.connect(blank, SocketKey::IMAGE, out, SocketKey::IMAGE)
            .unwrap();
        let (w, h, full, px) = {
            let mut engine = NodeEvalEngine::new();
            let snap =
                NodeEvalSnapshot::capture(&doc, out, EvalResolution::Full, None, |_| None).unwrap();
            let (job, _) = engine.submit(NodeJobLane::FullSave, snap);
            let NodeEvalEvent::Finished {
                image, full_dims, ..
            } = drain_until_done(&mut engine, out, job)
            else {
                panic!("expected Finished");
            };
            (
                image.width,
                image.height,
                full_dims,
                [image.rgba[0], image.rgba[1], image.rgba[2], image.rgba[3]],
            )
        };
        assert_eq!((w, h), (6, 10));
        assert_eq!(full, (6, 10));
        assert_eq!(px, [4, 5, 6, 255]);
    }

    #[test]
    fn channels_pack_saves_tiff_and_exr_and_reloads_with_custom_channels() {
        let dir = std::env::temp_dir().join(format!("duckx-node-pack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut doc = Document::new();
        let rgb_bytes = solid_png(4, 4, [20, 40, 60, 255]);
        let a1_bytes = solid_png(4, 4, [180, 180, 180, 255]);
        let rgb_img = doc
            .add_image("rgb", 4.0, 4.0, &rgb_bytes, Transform2D::IDENTITY, None)
            .unwrap();
        let a1_img = doc
            .add_image("alpha1", 4.0, 4.0, &a1_bytes, Transform2D::IDENTITY, None)
            .unwrap();
        let combine = doc
            .add_node(
                "Channels",
                NodePayload::from_params(
                    NodeParams::Channels {
                        mode: ChannelMode::Combine,
                        custom_channels: vec!["Alpha 1".to_string()],
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(rgb_img, SocketKey::IMAGE, combine, SocketKey::RGB)
            .unwrap();
        doc.connect(a1_img, SocketKey::IMAGE, combine, SocketKey::CUSTOM_0)
            .unwrap();
        doc.connect(combine, SocketKey::IMAGE, out, SocketKey::IMAGE)
            .unwrap();

        let mut engine = NodeEvalEngine::new();
        for ext in ["tif", "exr"] {
            let save_path = dir.join(format!("packed.{ext}"));
            let snap = NodeEvalSnapshot::capture(
                &doc,
                out,
                EvalResolution::Full,
                Some(save_path.clone()),
                |_| None,
            )
            .unwrap();
            let (job, _) = engine.submit(NodeJobLane::FullSave, snap);
            let NodeEvalEvent::Finished {
                image, saved_path, ..
            } = drain_until_done(&mut engine, out, job)
            else {
                panic!("expected Finished for {ext}");
            };
            assert_eq!(saved_path.as_deref(), Some(save_path.as_path()));
            assert_eq!(image.extra_channels.len(), 1);
            assert_eq!(image.extra_channels[0].name, "Alpha 1");

            // Load the saved file back into an ImageInput -> Channels(Separate) -> Output graph.
            let mut reload_doc = Document::new();
            let inp = reload_doc
                .add_node(
                    "In",
                    NodePayload::from_params(
                        NodeParams::ImageInput {
                            source: save_path.display().to_string(),
                        },
                        false,
                    ),
                    Transform2D::IDENTITY,
                    None,
                )
                .unwrap();
            let sep = reload_doc
                .add_node(
                    "Sep",
                    NodePayload::from_params(
                        NodeParams::Channels {
                            mode: ChannelMode::Separate,
                            custom_channels: vec!["Alpha 1".to_string()],
                        },
                        false,
                    ),
                    Transform2D::IDENTITY,
                    None,
                )
                .unwrap();
            let out_r = reload_doc
                .add_node(
                    "OutR",
                    NodePayload::new(NodeKind::ImageOutput),
                    Transform2D::IDENTITY,
                    None,
                )
                .unwrap();
            let out_a1 = reload_doc
                .add_node(
                    "OutA1",
                    NodePayload::new(NodeKind::ImageOutput),
                    Transform2D::IDENTITY,
                    None,
                )
                .unwrap();
            reload_doc
                .connect(inp, SocketKey::IMAGE, sep, SocketKey::IMAGE)
                .unwrap();
            reload_doc
                .connect(sep, SocketKey::R, out_r, SocketKey::IMAGE)
                .unwrap();
            reload_doc
                .connect(sep, SocketKey::CUSTOM_0, out_a1, SocketKey::IMAGE)
                .unwrap();

            let snap_r =
                NodeEvalSnapshot::capture(&reload_doc, out_r, EvalResolution::Full, None, |_| None)
                    .unwrap();
            let (jr, _) = engine.submit(NodeJobLane::Preview, snap_r);
            let NodeEvalEvent::Finished { image: img_r, .. } =
                drain_until_done(&mut engine, out_r, jr)
            else {
                panic!("expected R");
            };
            assert_eq!(&img_r.rgba[..4], &[20, 20, 20, 255]);

            let snap_a1 =
                NodeEvalSnapshot::capture(&reload_doc, out_a1, EvalResolution::Full, None, |_| {
                    None
                })
                .unwrap();
            let (ja1, _) = engine.submit(NodeJobLane::Preview, snap_a1);
            let NodeEvalEvent::Finished { image: img_a1, .. } =
                drain_until_done(&mut engine, out_a1, ja1)
            else {
                panic!("expected Alpha 1");
            };
            assert_eq!(&img_a1.rgba[..4], &[180, 180, 180, 255]);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn blocking_eval_and_custom_node_executor_work_headlessly() {
        use duckx_core::{
            CustomNodeData, NodeKind, NodePayload, SocketDef, SocketDir, SocketType, Transform2D,
        };

        struct BrightenPlugin;
        impl CustomNodeExecutor for BrightenPlugin {
            fn evaluate(
                &self,
                input: CustomNodeEvalInput<'_>,
            ) -> Result<Vec<(SocketKey, Arc<DecodedImage>)>, String> {
                assert_eq!(input.data.type_id, "plugin.brighten");
                let delta = input.data.params["delta"].as_u64().unwrap_or(0) as u8;
                let src = input
                    .images
                    .get(&SocketKey::IMAGE)
                    .ok_or_else(|| "missing image".to_string())?;
                let mut rgba = src.rgba.to_vec();
                for px in rgba.chunks_exact_mut(4) {
                    px[0] = px[0].saturating_add(delta);
                    px[1] = px[1].saturating_add(delta);
                    px[2] = px[2].saturating_add(delta);
                }
                let out_key = SocketKey::intern("image_out").unwrap();
                Ok(vec![(
                    out_key,
                    Arc::new(DecodedImage::new_rgba(
                        src.width,
                        src.height,
                        Arc::from(rgba),
                    )),
                )])
            }
        }

        let mut doc = Document::new();
        let src = doc
            .add_node(
                "RGB",
                NodePayload::from_params(
                    NodeParams::Color {
                        r: 10.0 / 255.0,
                        g: 20.0 / 255.0,
                        b: 30.0 / 255.0,
                        a: 1.0,
                        is_gradient: false,
                        gradient: duckx_core::BlankGradient::default(),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out_sock = SocketKey::intern("image_out").unwrap();
        let custom = CustomNodeData {
            type_id: "plugin.brighten".to_string(),
            plugin_id: String::new(),
            plugin_name: String::new(),
            title: "Brighten".to_string(),
            schema_version: 1,
            sockets: vec![
                SocketDef {
                    key: SocketKey::IMAGE,
                    ty: SocketType::Image,
                    dir: SocketDir::In,
                    multi: false,
                    mask: false,
                    handle_tag: None,
                },
                SocketDef {
                    key: out_sock,
                    ty: SocketType::Image,
                    dir: SocketDir::Out,
                    multi: false,
                    mask: false,
                    handle_tag: None,
                },
            ],
            param_defs: Vec::new(),
            params: serde_json::json!({ "delta": 50 }),
        };
        let plugin_node = doc
            .add_node(
                "Brighten",
                NodePayload::from_params(NodeParams::Custom(custom), false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let sink = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();

        doc.connect(src, SocketKey::IMAGE, plugin_node, SocketKey::IMAGE)
            .unwrap();
        doc.connect(plugin_node, out_sock, sink, SocketKey::IMAGE)
            .unwrap();

        let snap =
            NodeEvalSnapshot::capture(&doc, sink, EvalResolution::Full, None, |_| None).unwrap();
        let err = eval_snapshot_blocking(&snap, None).unwrap_err();
        assert!(err.contains("No custom node executor"));

        let exec = BrightenPlugin;
        let img = eval_snapshot_blocking(&snap, Some(&exec)).expect("blocking eval");
        assert_eq!(&img.rgba[..4], &[60, 70, 80, 255]);
    }

    #[test]
    fn hybrid_handle_pipeline_caches_upstream_model_and_invalidates_on_model_fingerprint() {
        use std::sync::atomic::AtomicUsize;

        struct MockComfyExecutor {
            load_calls: AtomicUsize,
            gen_calls: AtomicUsize,
            model_ver: AtomicUsize,
        }

        impl CustomNodeExecutor for MockComfyExecutor {
            fn evaluate(
                &self,
                _input: CustomNodeEvalInput<'_>,
            ) -> Result<Vec<(SocketKey, Arc<DecodedImage>)>, String> {
                unreachable!("evaluate_hybrid should be invoked")
            }

            fn evaluate_hybrid(
                &self,
                input: CustomNodeEvalInput<'_>,
            ) -> Result<Vec<(SocketKey, CustomSocketValue)>, String> {
                match input.data.type_id.as_str() {
                    "ai.load_model" => {
                        if let Some(cb) = input.progress {
                            cb(0.5, "Loading weights");
                        }
                        let n = self.load_calls.fetch_add(1, Ordering::Relaxed) + 1;
                        let model_sock = SocketKey::intern("model").unwrap();
                        Ok(vec![(
                            model_sock,
                            CustomSocketValue::Handle(format!("handle:MODEL:v{n}")),
                        )])
                    }
                    "ai.generate" => {
                        let _ = self.gen_calls.fetch_add(1, Ordering::Relaxed);
                        let model_sock = SocketKey::intern("model").unwrap();
                        let Some(CustomSocketValue::Handle(hid)) = input.values.get(&model_sock)
                        else {
                            return Err("Missing MODEL handle".to_string());
                        };
                        let boost = input
                            .data
                            .params
                            .get("boost")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(0) as u8;
                        let base = if hid.ends_with("v1") { 40u8 } else { 90u8 };
                        let px = base.saturating_add(boost);
                        let img = Arc::new(DecodedImage {
                            width: 2,
                            height: 2,
                                rgba: [px, px, px, 255].repeat(4).into(),
                            extra_channels: Vec::new(),
                        });
                        Ok(vec![(SocketKey::IMAGE, CustomSocketValue::Image(img))])
                    }
                    other => Err(format!("Unknown custom node `{other}`")),
                }
            }

            fn model_fingerprint(&self, _category: &str, _relative_path: &str) -> Option<u64> {
                Some(self.model_ver.load(Ordering::Relaxed) as u64)
            }
        }

        let model_sock = SocketKey::intern("model").unwrap();
        let mut doc = Document::new();
        let loader_custom = CustomNodeData {
            type_id: "ai.load_model".to_string(),
            plugin_id: String::new(),
            plugin_name: String::new(),
            title: "Load Model".to_string(),
            schema_version: 1,
            sockets: vec![duckx_core::SocketDef::handle_out(
                model_sock,
                Some(duckx_core::HandleTag::MODEL),
            )],
            param_defs: vec![duckx_core::CustomNodeParamDef {
                key: "ckpt".to_string(),
                label: "Checkpoint".to_string(),
                kind: duckx_core::CustomParamKind::ModelFile {
                    category: "checkpoints".to_string(),
                    extensions: vec!["safetensors".to_string()],
                    source_url: None,
                    example_files: Vec::new(),
                    hint: None,
                },
                default: serde_json::json!("flux.safetensors"),
            }],
            params: serde_json::json!({ "ckpt": "flux.safetensors" }),
        };
        let gen_custom = CustomNodeData {
            type_id: "ai.generate".to_string(),
            plugin_id: String::new(),
            plugin_name: String::new(),
            title: "Generate".to_string(),
            schema_version: 1,
            sockets: vec![
                duckx_core::SocketDef::handle_in(model_sock, Some(duckx_core::HandleTag::MODEL)),
                duckx_core::SocketDef {
                    key: SocketKey::IMAGE,
                    ty: SocketType::Image,
                    dir: SocketDir::Out,
                    multi: false,
                    mask: false,
                    handle_tag: None,
                },
            ],
            param_defs: Vec::new(),
            params: serde_json::json!({ "boost": 10 }),
        };

        let loader = doc
            .add_node(
                "Load Model",
                NodePayload::from_params(NodeParams::Custom(loader_custom), false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let generator = doc
            .add_node(
                "Generate",
                NodePayload::from_params(NodeParams::Custom(gen_custom), false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let invert = doc
            .add_node(
                "Invert",
                NodePayload::from_params(NodeParams::Invert { amount: 0.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let sink = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();

        doc.connect(loader, model_sock, generator, model_sock)
            .unwrap();
        doc.connect(generator, SocketKey::IMAGE, invert, SocketKey::IMAGE)
            .unwrap();
        doc.connect(invert, SocketKey::IMAGE, sink, SocketKey::IMAGE)
            .unwrap();

        let exec = Arc::new(MockComfyExecutor {
            load_calls: AtomicUsize::new(0),
            gen_calls: AtomicUsize::new(0),
            model_ver: AtomicUsize::new(1),
        });
        let mut engine = NodeEvalEngine::new();
        engine.set_custom_executor(Some(exec.clone()));

        let run_once = |engine: &mut NodeEvalEngine, doc: &Document| -> (DecodedImage, Vec<String>) {
            let snap =
                NodeEvalSnapshot::capture(doc, sink, EvalResolution::Full, None, |_| None).unwrap();
            let _ = engine.submit(NodeJobLane::Preview, snap);
            let mut stages = Vec::new();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while std::time::Instant::now() < deadline {
                for ev in engine.poll() {
                    match ev {
                        NodeEvalEvent::Progress { stage, .. } => stages.push(stage),
                        NodeEvalEvent::Finished { image, .. } => return (image, stages),
                        NodeEvalEvent::Failed { error, .. } => panic!("eval failed: {error}"),
                        NodeEvalEvent::Cancelled { .. } => panic!("unexpected cancel"),
                        NodeEvalEvent::Preview { .. } | NodeEvalEvent::Log { .. } => {}
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("timed out waiting for eval");
        };

        // Run 1: both LoadModel and Generate execute; live progress stage is streamed.
        let (img1, stages1) = run_once(&mut engine, &doc);
        assert_eq!(img1.rgba[0], 50); // 40 (v1) + 10 (boost)
        assert_eq!(exec.load_calls.load(Ordering::Relaxed), 1);
        assert_eq!(exec.gen_calls.load(Ordering::Relaxed), 1);
        assert!(stages1.iter().any(|s| s.contains("Loading weights")));

        // Run 2: edit downstream Generate param -> LoadModel hits cache (still 1 call)!
        if let Some(Payload::Node(mut gp)) = doc.object_payload(generator) {
            if let NodeParams::Custom(ref mut c) = gp.params {
                c.params = serde_json::json!({ "boost": 25 });
            }
            assert!(doc.replace_payload(generator, Payload::Node(gp)));
        }
        let (img2, _) = run_once(&mut engine, &doc);
        assert_eq!(img2.rgba[0], 65); // 40 (cached v1) + 25
        assert_eq!(exec.load_calls.load(Ordering::Relaxed), 1);
        assert_eq!(exec.gen_calls.load(Ordering::Relaxed), 2);

        // Run 3: model file fingerprint changes -> LoadModel & Generate both re-evaluate!
        exec.model_ver.store(2, Ordering::Relaxed);
        let (img3, _) = run_once(&mut engine, &doc);
        assert_eq!(img3.rgba[0], 115); // 90 (fresh v2) + 25
        assert_eq!(exec.load_calls.load(Ordering::Relaxed), 2);
        assert_eq!(exec.gen_calls.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn custom_node_runtime_epoch_invalidates_handles_and_retries_once() {
        struct EpochExecutor {
            epoch: std::sync::atomic::AtomicU64,
            load_calls: std::sync::atomic::AtomicUsize,
            gen_calls: std::sync::atomic::AtomicUsize,
            fail_once_and_bump: std::sync::atomic::AtomicBool,
        }

        impl CustomNodeExecutor for EpochExecutor {
            fn evaluate(
                &self,
                _input: CustomNodeEvalInput<'_>,
            ) -> Result<Vec<(SocketKey, Arc<DecodedImage>)>, String> {
                unreachable!("evaluate_hybrid should be invoked")
            }

            fn evaluate_hybrid(
                &self,
                input: CustomNodeEvalInput<'_>,
            ) -> Result<Vec<(SocketKey, CustomSocketValue)>, String> {
                let model_sock = SocketKey::intern("model").unwrap();
                match input.data.type_id.as_str() {
                    "ai.epoch_loader" => {
                        let n = self.load_calls.fetch_add(1, Ordering::Relaxed) + 1;
                        let ep = self.epoch.load(Ordering::Relaxed);
                        Ok(vec![(
                            model_sock,
                            CustomSocketValue::Handle(format!("handle:MODEL:ep{ep}_n{n}")),
                        )])
                    }
                    "ai.epoch_gen" => {
                        let call = self.gen_calls.fetch_add(1, Ordering::Relaxed) + 1;
                        if self.fail_once_and_bump.swap(false, Ordering::Relaxed) {
                            let _ = self.epoch.fetch_add(1, Ordering::AcqRel);
                            return Err("worker restarted mid-flight".to_string());
                        }
                        let Some(CustomSocketValue::Handle(hid)) = input.values.get(&model_sock)
                        else {
                            return Err("Missing handle".to_string());
                        };
                        let val: u8 = if hid.contains("ep1") {
                            120
                        } else if hid.contains("ep2") {
                            200
                        } else {
                            40 + (call as u8)
                        };
                        let img = DecodedImage {
                            width: 1,
                            height: 1,
                            rgba: vec![val, val, val, 255].into(),
                            extra_channels: Vec::new(),
                        };
                        Ok(vec![(SocketKey::IMAGE, CustomSocketValue::Image(Arc::new(img)))])
                    }
                    other => Err(format!("Unknown custom node `{other}`")),
                }
            }

            fn runtime_epoch(&self) -> u64 {
                self.epoch.load(Ordering::Acquire)
            }
        }

        let model_sock = SocketKey::intern("model").unwrap();
        let mut doc = Document::new();
        let loader_custom = CustomNodeData {
            type_id: "ai.epoch_loader".to_string(),
            plugin_id: String::new(),
            plugin_name: String::new(),
            title: "Epoch Loader".to_string(),
            schema_version: 1,
            sockets: vec![duckx_core::SocketDef::handle_out(
                model_sock,
                Some(duckx_core::HandleTag::MODEL),
            )],
            param_defs: Vec::new(),
            params: serde_json::json!({}),
        };
        let gen_custom = CustomNodeData {
            type_id: "ai.epoch_gen".to_string(),
            plugin_id: String::new(),
            plugin_name: String::new(),
            title: "Epoch Gen".to_string(),
            schema_version: 1,
            sockets: vec![
                duckx_core::SocketDef::handle_in(model_sock, Some(duckx_core::HandleTag::MODEL)),
                duckx_core::SocketDef {
                    key: SocketKey::IMAGE,
                    ty: SocketType::Image,
                    dir: SocketDir::Out,
                    multi: false,
                    mask: false,
                    handle_tag: None,
                },
            ],
            param_defs: Vec::new(),
            params: serde_json::json!({}),
        };

        let loader = doc
            .add_node(
                "Loader",
                NodePayload::from_params(NodeParams::Custom(loader_custom), false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let generator = doc
            .add_node(
                "Gen",
                NodePayload::from_params(NodeParams::Custom(gen_custom), false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let sink = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(loader, model_sock, generator, model_sock)
            .unwrap();
        doc.connect(generator, SocketKey::IMAGE, sink, SocketKey::IMAGE)
            .unwrap();

        let exec = Arc::new(EpochExecutor {
            epoch: std::sync::atomic::AtomicU64::new(0),
            load_calls: std::sync::atomic::AtomicUsize::new(0),
            gen_calls: std::sync::atomic::AtomicUsize::new(0),
            fail_once_and_bump: std::sync::atomic::AtomicBool::new(false),
        });

        let mut engine = NodeEvalEngine::new();
        engine.set_custom_executor(Some(exec.clone()));

        let run_engine = |engine: &mut NodeEvalEngine, doc: &Document| -> DecodedImage {
            let snap =
                NodeEvalSnapshot::capture(doc, sink, EvalResolution::Full, None, |_| None).unwrap();
            let _ = engine.submit(NodeJobLane::Preview, snap);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while std::time::Instant::now() < deadline {
                for ev in engine.poll() {
                    match ev {
                        NodeEvalEvent::Finished { image, .. } => return image,
                        NodeEvalEvent::Failed { error, .. } => panic!("eval failed: {error}"),
                        NodeEvalEvent::Cancelled { .. } => panic!("unexpected cancel"),
                        NodeEvalEvent::Progress { .. }
                        | NodeEvalEvent::Preview { .. }
                        | NodeEvalEvent::Log { .. } => {}
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("timed out waiting for epoch eval");
        };

        // Run 1: epoch 0 populates cache.
        let img1 = run_engine(&mut engine, &doc);
        assert_eq!(img1.rgba[0], 41);
        assert_eq!(exec.load_calls.load(Ordering::Relaxed), 1);
        assert_eq!(exec.gen_calls.load(Ordering::Relaxed), 1);

        // Run 2: same epoch -> both loader and generator hit cache.
        let img2 = run_engine(&mut engine, &doc);
        assert_eq!(img2.rgba[0], 41);
        assert_eq!(exec.load_calls.load(Ordering::Relaxed), 1);
        assert_eq!(exec.gen_calls.load(Ordering::Relaxed), 1);

        // Run 3: bumping epoch invalidates cached handle outputs -> both re-run cleanly.
        let _ = exec.epoch.fetch_add(1, Ordering::AcqRel);
        let img3 = run_engine(&mut engine, &doc);
        assert_eq!(img3.rgba[0], 120);
        assert_eq!(exec.load_calls.load(Ordering::Relaxed), 2);
        assert_eq!(exec.gen_calls.load(Ordering::Relaxed), 2);

        // Run 4: downstream fails & bumps epoch mid-flight -> blocking eval retries once from loader.
        exec.fail_once_and_bump.store(true, Ordering::Relaxed);
        let snap =
            NodeEvalSnapshot::capture(&doc, sink, EvalResolution::Full, None, |_| None).unwrap();
        let img4 = eval_snapshot_blocking(&snap, Some(exec.as_ref())).unwrap();
        assert_eq!(img4.rgba[0], 200);
        assert_eq!(exec.load_calls.load(Ordering::Relaxed), 4);
        assert_eq!(exec.gen_calls.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn chroma_key_evaluates_dual_rgba_and_bw_outputs() {
        let mut doc = Document::new();
        let mut raw = Vec::with_capacity(8);
        // Left pixel: chroma green; right pixel: pure red foreground.
        raw.extend_from_slice(&[0, 177, 64, 255]);
        raw.extend_from_slice(&[220, 40, 40, 255]);
        let mut enc = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(RgbaImage::from_raw(2, 1, raw).unwrap())
            .write_to(&mut enc, ImageFormat::Png)
            .unwrap();
        let bytes = enc.into_inner();
        let img_obj = doc
            .add_image("Src", 2.0, 1.0, &bytes, Transform2D::IDENTITY, None)
            .unwrap();
        let ck = doc
            .add_node(
                "Chroma",
                NodePayload::new(NodeKind::ChromaKey),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let sink_rgba = doc
            .add_node(
                "OutRgba",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let sink_bw = doc
            .add_node(
                "OutBw",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();

        doc.connect(img_obj, SocketKey::IMAGE, ck, SocketKey::IMAGE)
            .unwrap();
        doc.connect(ck, SocketKey::IMAGE, sink_rgba, SocketKey::IMAGE)
            .unwrap();
        doc.connect(ck, SocketKey::BW, sink_bw, SocketKey::IMAGE)
            .unwrap();

        let snap_rgba =
            NodeEvalSnapshot::capture(&doc, sink_rgba, EvalResolution::Full, None, |_| None)
                .unwrap();
        let out_rgba = eval_snapshot_blocking(&snap_rgba, None).expect("eval rgba");
        assert_eq!(out_rgba.rgba[3], 0);
        assert_eq!(out_rgba.rgba[7], 255);
        assert!(out_rgba.rgba[4] >= 210);

        let snap_bw =
            NodeEvalSnapshot::capture(&doc, sink_bw, EvalResolution::Full, None, |_| None).unwrap();
        let out_bw = eval_snapshot_blocking(&snap_bw, None).expect("eval bw");
        assert_eq!(&out_bw.rgba[0..4], &[0, 0, 0, 255]);
        assert_eq!(&out_bw.rgba[4..8], &[255, 255, 255, 255]);
    }

    #[test]
    fn preview_with_encode_asset_returns_valid_png_matching_preview_dims() {
        let mut doc = Document::new();
        let bytes = solid_png(16, 8, [12, 34, 56, 255]);
        let img = doc
            .add_image("src", 16.0, 8.0, &bytes, Transform2D::IDENTITY, None)
            .unwrap();
        let out = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(img, SocketKey::IMAGE, out, SocketKey::IMAGE)
            .unwrap();

        let snap = NodeEvalSnapshot::capture(
            &doc,
            out,
            EvalResolution::Preview(PreviewResolution::Percent(50)),
            None,
            |_| None,
        )
        .unwrap()
        .with_encode_asset(true);
        let mut engine = NodeEvalEngine::new();
        let (job_id, _) = engine.submit(NodeJobLane::Preview, snap);
        let NodeEvalEvent::Finished {
            image,
            encoded_asset,
            ..
        } = drain_until_done(&mut engine, out, job_id)
        else {
            panic!("expected Finished");
        };
        assert_eq!((image.width, image.height), (8, 4));
        let encoded = encoded_asset.expect("encoded_asset");
        let decoded = image::load_from_memory(&encoded).expect("decode png");
        assert_eq!((decoded.width(), decoded.height()), (8, 4));
    }

    #[test]
    fn scalar_wire_from_unconnected_output_image_and_image_boundary_do_not_break_eval() {
        let mut doc = Document::new();
        let bytes_a = solid_png(10, 10, [100, 100, 100, 255]);
        let bytes_b = solid_png(4, 4, [20, 40, 60, 255]);
        let img_a = doc
            .add_image("a", 10.0, 10.0, &bytes_a, Transform2D::IDENTITY, None)
            .unwrap();
        let img_b = doc
            .add_image("b", 4.0, 4.0, &bytes_b, Transform2D::IDENTITY, None)
            .unwrap();
        let out1 = doc
            .add_node(
                "Out1",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let unused_out = doc
            .add_node(
                "UnusedOut",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let math = doc
            .add_node(
                "Math",
                NodePayload::from_params(
                    NodeParams::Math {
                        op: duckx_core::MathOp::Add,
                        a: 0.0,
                        b: 100.0,
                        c: 0.0,
                        clamp: false,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let inv2 = doc
            .add_node(
                "Inv2",
                NodePayload::new(NodeKind::Invert),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out2 = doc
            .add_node(
                "Out2",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();

        // Chained Out1 -> img_b -> inv2 -> out2 plus scalar wire from unconnected `unused_out`.
        doc.connect(img_a, SocketKey::IMAGE, out1, SocketKey::IMAGE)
            .unwrap();
        doc.connect(out1, SocketKey::IMAGE, img_b, SocketKey::IMAGE)
            .unwrap();
        doc.connect(unused_out, SocketKey::WIDTH, math, SocketKey::A)
            .unwrap();
        doc.connect(math, SocketKey::RESULT, inv2, SocketKey::AMOUNT)
            .unwrap();
        doc.connect(img_b, SocketKey::IMAGE, inv2, SocketKey::IMAGE)
            .unwrap();
        doc.connect(inv2, SocketKey::IMAGE, out2, SocketKey::IMAGE)
            .unwrap();

        let snap =
            NodeEvalSnapshot::capture(&doc, out2, EvalResolution::Full, None, |_| None).unwrap();
        let result = eval_snapshot_blocking(&snap, None).expect("eval out2");
        assert_eq!((result.width, result.height), (4, 4));
        assert_eq!(&result.rgba[0..4], &[235, 215, 195, 255]);
    }

    #[test]
    fn preview_resize_and_bgra_preserve_clean_alpha_edges() {
        // 4x2: left half opaque yellow, right half transparent black.
        let mut img_buf = image::RgbaImage::new(4, 2);
        for y in 0..2 {
            img_buf.put_pixel(0, y, image::Rgba([255, 220, 0, 255]));
            img_buf.put_pixel(1, y, image::Rgba([255, 220, 0, 255]));
            img_buf.put_pixel(2, y, image::Rgba([0, 0, 0, 0]));
            img_buf.put_pixel(3, y, image::Rgba([0, 0, 0, 0]));
        }
        let mut bytes = Vec::new();
        img_buf
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();

        let src = DecodedImage::new_rgba(4, 2, Arc::<[u8]>::from(img_buf.into_raw()));
        let cancel = AtomicBool::new(false);
        let resized = resize_bilinear_cancellable(&src, 3, 2, &cancel).unwrap();
        let mid_rgba = &resized.rgba[4..8];
        assert!(mid_rgba[3] > 0 && mid_rgba[3] < 255);
        assert!(
            mid_rgba[0] >= 250 && mid_rgba[1] >= 215 && mid_rgba[2] <= 5,
            "preview bilinear resize darkened edge: {mid_rgba:?}"
        );

        // Preview-lane evaluation bleeds BGRA on transparent neighbor while leaving image.rgba untouched.
        let mut doc = Document::new();
        let img = doc
            .add_image("half", 4.0, 2.0, &bytes, Transform2D::IDENTITY, None)
            .unwrap();
        let out = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(img, SocketKey::IMAGE, out, SocketKey::IMAGE)
            .unwrap();
        let snap = NodeEvalSnapshot::capture(
            &doc,
            out,
            EvalResolution::Preview(PreviewResolution::Percent(100)),
            None,
            |_| None,
        )
        .unwrap();
        let mut engine = NodeEvalEngine::new();
        let (job_id, _) = engine.submit(NodeJobLane::Preview, snap);
        let NodeEvalEvent::Finished { image, bgra, .. } =
            drain_until_done(&mut engine, out, job_id)
        else {
            panic!("expected Finished");
        };
        assert_eq!(&image.rgba[8..12], &[0, 0, 0, 0]);
        let bgra = bgra.unwrap();
        assert_eq!(&bgra[8..12], &[0, 220, 255, 0]);
    }

    fn raster_graph(
        doc: &mut duckx_core::Document,
        scale: f32,
    ) -> (duckx_core::ObjectId, duckx_core::ObjectId) {
        let raster = doc
            .add_node(
                "Rasterize",
                NodePayload::from_params(NodeParams::Rasterize { scale }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(
            raster,
            duckx_core::SocketKey::IMAGE,
            out,
            duckx_core::SocketKey::IMAGE,
        )
        .unwrap();
        (raster, out)
    }

    #[test]
    fn rasterize_node_bakes_rectangle_at_x1_and_x2() {
        let mut doc = duckx_core::Document::new();
        let path = doc
            .add_path(
                "Rect",
                duckx_core::VectorPath::rectangle(80.0, 40.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let (raster, out) = raster_graph(&mut doc, 1.0);
        doc.connect(
            path,
            duckx_core::SocketKey::OBJECT,
            raster,
            duckx_core::SocketKey::OBJECT,
        )
        .unwrap();

        let full =
            NodeEvalSnapshot::capture(&doc, out, EvalResolution::Full, None, |_| None).unwrap();
        let image = eval_snapshot_blocking(&full, None).unwrap();
        assert_eq!((image.width, image.height), (80, 40));
        assert_eq!(
            doc.eval_lightweight_output(raster, duckx_core::SocketKey::WIDTH),
            Some(duckx_core::ScalarValue::Number(80.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(raster, duckx_core::SocketKey::HEIGHT),
            Some(duckx_core::ScalarValue::Number(40.0))
        );

        doc.replace_payload(
            raster,
            duckx_core::Payload::Node(NodePayload::from_params(
                NodeParams::Rasterize { scale: 2.0 },
                false,
            )),
        );
        let full =
            NodeEvalSnapshot::capture(&doc, out, EvalResolution::Full, None, |_| None).unwrap();
        let image = eval_snapshot_blocking(&full, None).unwrap();
        assert_eq!((image.width, image.height), (160, 80));
        assert_eq!(
            doc.eval_lightweight_output(raster, duckx_core::SocketKey::WIDTH),
            Some(duckx_core::ScalarValue::Number(160.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(raster, duckx_core::SocketKey::HEIGHT),
            Some(duckx_core::ScalarValue::Number(80.0))
        );

        let preview = NodeEvalSnapshot::capture(
            &doc,
            out,
            EvalResolution::Preview(PreviewResolution::Percent(50)),
            None,
            |_| None,
        )
        .unwrap();
        let small = eval_snapshot_blocking(&preview, None).unwrap();
        assert_eq!((small.width, small.height), (80, 40));
        assert_eq!(
            doc.eval_lightweight_output(raster, duckx_core::SocketKey::WIDTH),
            Some(duckx_core::ScalarValue::Number(160.0))
        );
        assert_eq!(
            doc.eval_lightweight_output(raster, duckx_core::SocketKey::HEIGHT),
            Some(duckx_core::ScalarValue::Number(80.0))
        );
    }

    #[test]
    fn rasterize_node_x5_image_matches_clamped_socket_size() {
        let mut doc = duckx_core::Document::new();
        let path = doc
            .add_path(
                "Wide",
                duckx_core::VectorPath::rectangle(1000.0, 100.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let (raster, out) = raster_graph(&mut doc, 5.0);
        doc.connect(
            path,
            duckx_core::SocketKey::OBJECT,
            raster,
            duckx_core::SocketKey::OBJECT,
        )
        .unwrap();
        let width = doc
            .eval_lightweight_output(raster, duckx_core::SocketKey::WIDTH)
            .and_then(|v| v.as_number())
            .unwrap() as u32;
        let height = doc
            .eval_lightweight_output(raster, duckx_core::SocketKey::HEIGHT)
            .and_then(|v| v.as_number())
            .unwrap() as u32;
        assert_eq!(width, 4096);
        let snap =
            NodeEvalSnapshot::capture(&doc, out, EvalResolution::Full, None, |_| None).unwrap();
        let image = eval_snapshot_blocking(&snap, None).unwrap();
        assert_eq!((image.width, image.height), (width, height));
        assert!(height < 500);
    }

    #[test]
    fn rasterize_node_image_object_uses_canvas_box() {
        let mut doc = duckx_core::Document::new();
        let photo = doc
            .add_image(
                "photo",
                100.0,
                50.0,
                &solid_png(400, 200, [20, 40, 60, 255]),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let (raster, out) = raster_graph(&mut doc, 1.0);
        doc.connect(
            photo,
            duckx_core::SocketKey::OBJECT,
            raster,
            duckx_core::SocketKey::OBJECT,
        )
        .unwrap();
        let snap =
            NodeEvalSnapshot::capture(&doc, out, EvalResolution::Full, None, |_| None).unwrap();
        let image = eval_snapshot_blocking(&snap, None).unwrap();
        assert_eq!((image.width, image.height), (100, 50));
        assert_ne!((image.width, image.height), (400, 200));
    }

    #[test]
    fn rasterize_node_path_socket_bakes_rectangle_and_outline_text() {
        let mut doc = duckx_core::Document::new();
        let path = doc
            .add_path(
                "Rect",
                duckx_core::VectorPath::rectangle(80.0, 40.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let (raster, out) = raster_graph(&mut doc, 1.0);
        doc.connect(
            path,
            duckx_core::SocketKey::PATH,
            raster,
            duckx_core::SocketKey::PATH,
        )
        .unwrap();
        let image = eval_snapshot_blocking(
            &NodeEvalSnapshot::capture(&doc, out, EvalResolution::Full, None, |_| None).unwrap(),
            None,
        )
        .unwrap();
        assert_eq!((image.width, image.height), (80, 40));

        let text_id = doc
            .add_text(
                "Label",
                duckx_core::Text::new("A"),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let outline = doc
            .add_node(
                "Outline",
                NodePayload::new(NodeKind::CreateOutline),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(
            text_id,
            duckx_core::SocketKey::TEXT,
            outline,
            duckx_core::SocketKey::TEXT,
        )
        .unwrap();
        let (path_wire, _) = doc
            .connection_to_input(raster, duckx_core::SocketKey::PATH)
            .unwrap();
        assert!(doc.disconnect(path_wire));
        doc.connect(
            outline,
            duckx_core::SocketKey::PATH,
            raster,
            duckx_core::SocketKey::PATH,
        )
        .unwrap();
        let bounds = doc.object_raster_bounds(text_id).unwrap();
        let (width, height) = raster_pixel_size(bounds, 1.0);
        let outlined = eval_snapshot_blocking(
            &NodeEvalSnapshot::capture(&doc, out, EvalResolution::Full, None, |_| None).unwrap(),
            None,
        )
        .unwrap();
        assert_eq!((outlined.width, outlined.height), (width, height));
        assert!(
            outlined.rgba.chunks(4).any(|px| px[3] > 0),
            "outline raster should draw glyph pixels"
        );
        assert_eq!(
            doc.eval_lightweight_output(raster, duckx_core::SocketKey::WIDTH),
            Some(duckx_core::ScalarValue::Number(width as f32))
        );
    }

    #[test]
    fn rasterize_node_without_object_returns_error_and_no_image() {
        let mut doc = duckx_core::Document::new();
        let (_raster, out) = raster_graph(&mut doc, 2.0);
        let snap =
            NodeEvalSnapshot::capture(&doc, out, EvalResolution::Full, None, |_| None).unwrap();
        let err = eval_snapshot_blocking(&snap, None).unwrap_err();
        assert_eq!(err, "No object connected");
    }

    #[test]
    fn rasterize_node_later_eval_follows_source_size() {
        let mut doc = duckx_core::Document::new();
        let path = doc
            .add_path(
                "Rect",
                duckx_core::VectorPath::rectangle(80.0, 40.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let (raster, out) = raster_graph(&mut doc, 1.0);
        doc.connect(
            path,
            duckx_core::SocketKey::OBJECT,
            raster,
            duckx_core::SocketKey::OBJECT,
        )
        .unwrap();
        let first = eval_snapshot_blocking(
            &NodeEvalSnapshot::capture(&doc, out, EvalResolution::Full, None, |_| None).unwrap(),
            None,
        )
        .unwrap();
        assert_eq!((first.width, first.height), (80, 40));
        doc.replace_payload(
            path,
            duckx_core::Payload::Path(duckx_core::VectorPath::rectangle(120.0, 30.0, 0.0)),
        );
        let second = eval_snapshot_blocking(
            &NodeEvalSnapshot::capture(&doc, out, EvalResolution::Full, None, |_| None).unwrap(),
            None,
        )
        .unwrap();
        assert_eq!((second.width, second.height), (120, 30));
        assert_eq!(
            doc.eval_lightweight_output(raster, duckx_core::SocketKey::WIDTH),
            Some(duckx_core::ScalarValue::Number(120.0))
        );
    }

    #[test]
    fn group_image_output_reaches_the_member_that_produces_it() {
        use duckx_core::{Document, SocketKey};

        let mut doc = Document::new();
        let group = doc
            .add_node(
                "Node Group",
                NodePayload::new(NodeKind::NodeGroup),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let color = doc
            .add_node(
                "Color",
                NodePayload::new(NodeKind::Color),
                Transform2D::IDENTITY,
                Some(group),
            )
            .unwrap();
        let out = doc
            .add_node(
                "Output Image",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(color, SocketKey::IMAGE, out, SocketKey::IMAGE)
            .unwrap();

        let snap =
            NodeEvalSnapshot::capture(&doc, out, EvalResolution::Full, None, |_| None).unwrap();
        assert!(
            snap.nodes_topo.iter().any(|node| node.id == color),
            "the node that produces the group output must be in the image subgraph"
        );
        let sink = snap
            .nodes_topo
            .iter()
            .find(|node| node.id == out)
            .expect("output image");
        assert_eq!(sink.image_wires.len(), 1);
        assert_eq!(sink.image_wires[0].from_object, color);
        assert_eq!(sink.image_wires[0].from_socket, SocketKey::IMAGE);
    }

    #[test]
    fn grouped_rasterize_uses_the_path_behind_group_input() {
        use duckx_core::{Document, Payload, SocketKey};

        let mut doc = Document::new();
        let path = doc
            .add_path(
                "Rect",
                duckx_core::VectorPath::rectangle(80.0, 40.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let group = doc
            .add_node(
                "Node Group",
                NodePayload::new(NodeKind::NodeGroup),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let raster = doc
            .add_node(
                "Rasterize",
                NodePayload::from_params(NodeParams::Rasterize { scale: 1.0 }, false),
                Transform2D::IDENTITY,
                Some(group),
            )
            .unwrap();
        let pinned = doc
            .toggled_group_params(group, raster, SocketKey::PATH)
            .expect("pin path");
        let port = match &pinned {
            NodeParams::NodeGroup(data) => {
                data.ports
                    .iter()
                    .find(|port| port.socket == SocketKey::PATH)
                    .unwrap()
                    .key
            }
            _ => panic!("pin"),
        };
        let Payload::Node(mut group_node) = doc.object_payload(group).unwrap() else {
            panic!("group");
        };
        group_node.params = pinned;
        assert!(doc.replace_payload(group, Payload::Node(group_node)));
        doc.connect(path, SocketKey::PATH, group, port).unwrap();
        let group_in = doc
            .add_node(
                "Group Input",
                NodePayload::new(NodeKind::GroupInput),
                Transform2D::IDENTITY,
                Some(group),
            )
            .unwrap();
        doc.connect(group_in, port, raster, SocketKey::PATH)
            .unwrap();
        let out = doc
            .add_node(
                "Output Image",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(raster, SocketKey::IMAGE, out, SocketKey::IMAGE)
            .unwrap();

        let snap =
            NodeEvalSnapshot::capture(&doc, out, EvalResolution::Full, None, |_| None).unwrap();
        assert!(
            snap.load_errors.is_empty(),
            "rasterize should follow the path outside the group, got {:?}",
            snap.load_errors
        );
    }

    #[test]
    fn nested_node_group_matches_direct_image_evaluation_pixels() {
        use duckx_core::{Document, GroupPortValue, NodeGroupData, Payload, SocketDir, SocketKey, SocketType};

        let mut img_buf = image::RgbaImage::new(4, 2);
        for x in 0..4 {
            for y in 0..2 {
                img_buf.put_pixel(x, y, image::Rgba([40 + x as u8 * 30, 80, 180, 255]));
            }
        }
        let mut png = Vec::new();
        img_buf
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();

        // Direct pipeline: Image -> Invert(amount=0.75) -> ImageOutput
        let mut direct = Document::new();
        let d_img = direct
            .add_image("Src", 4.0, 2.0, &png, Transform2D::IDENTITY, None)
            .unwrap();
        let mut inv_params = NodeParams::default_for(NodeKind::Invert);
        if let NodeParams::Invert { amount } = &mut inv_params {
            *amount = 0.75;
        }
        let d_inv = direct
            .add_node(
                "Inv",
                NodePayload::from_params(inv_params, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let d_out = direct
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        direct
            .connect(d_img, SocketKey::IMAGE, d_inv, SocketKey::IMAGE)
            .unwrap();
        direct
            .connect(d_inv, SocketKey::IMAGE, d_out, SocketKey::IMAGE)
            .unwrap();
        let direct_snap =
            NodeEvalSnapshot::capture(&direct, d_out, EvalResolution::Full, None, |_| None)
                .unwrap();
        let direct_px = eval_snapshot_blocking(&direct_snap, None).expect("direct eval");

        // Nested 2-level NodeGroup pipeline with custom Image + Number(default=0.75) + Image Out.
        let mut grouped = Document::new();
        let g_img = grouped
            .add_image("Src", 4.0, 2.0, &png, Transform2D::IDENTITY, None)
            .unwrap();
        let outer = grouped
            .add_node(
                "Outer",
                NodePayload::new(NodeKind::NodeGroup),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let o_gin = grouped
            .add_node(
                "Group Input",
                NodePayload::new(NodeKind::GroupInput),
                Transform2D::IDENTITY,
                Some(outer),
            )
            .unwrap();
        let o_gout = grouped
            .add_node(
                "Group Output",
                NodePayload::new(NodeKind::GroupOutput),
                Transform2D::IDENTITY,
                Some(outer),
            )
            .unwrap();
        let inner = grouped
            .add_node(
                "Inner",
                NodePayload::new(NodeKind::NodeGroup),
                Transform2D::IDENTITY,
                Some(outer),
            )
            .unwrap();
        let i_gin = grouped
            .add_node(
                "Group Input",
                NodePayload::new(NodeKind::GroupInput),
                Transform2D::IDENTITY,
                Some(inner),
            )
            .unwrap();
        let i_gout = grouped
            .add_node(
                "Group Output",
                NodePayload::new(NodeKind::GroupOutput),
                Transform2D::IDENTITY,
                Some(inner),
            )
            .unwrap();
        let g_inv = grouped
            .add_node(
                "Inv",
                NodePayload::new(NodeKind::Invert),
                Transform2D::IDENTITY,
                Some(inner),
            )
            .unwrap();

        let mut o_data = NodeGroupData::default();
        let o_img_in = o_data
            .add_custom_port(SocketDir::In, SocketType::Image, "Img")
            .unwrap();
        let o_amt_in = o_data
            .add_custom_port(SocketDir::In, SocketType::Number, "Amt")
            .unwrap();
        o_data.port_mut(o_amt_in).unwrap().default_value = GroupPortValue::Number(0.75);
        let o_img_out = o_data
            .add_custom_port(SocketDir::Out, SocketType::Image, "Out")
            .unwrap();
        let Payload::Node(mut ogn) = grouped.object_payload(outer).unwrap() else {
            panic!();
        };
        ogn.params = NodeParams::NodeGroup(o_data);
        grouped.replace_payload(outer, Payload::Node(ogn));

        let mut i_data = NodeGroupData::default();
        let i_img_in = i_data
            .add_custom_port(SocketDir::In, SocketType::Image, "Img")
            .unwrap();
        let i_amt_in = i_data
            .add_custom_port(SocketDir::In, SocketType::Number, "Amt")
            .unwrap();
        let i_img_out = i_data
            .add_custom_port(SocketDir::Out, SocketType::Image, "Out")
            .unwrap();
        let Payload::Node(mut ign) = grouped.object_payload(inner).unwrap() else {
            panic!();
        };
        ign.params = NodeParams::NodeGroup(i_data);
        grouped.replace_payload(inner, Payload::Node(ign));

        let g_out = grouped
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();

        for (a, sa, b, sb) in [
            (g_img, SocketKey::IMAGE, outer, o_img_in),
            (o_gin, o_img_in, inner, i_img_in),
            (o_gin, o_amt_in, inner, i_amt_in),
            (i_gin, i_img_in, g_inv, SocketKey::IMAGE),
            (i_gin, i_amt_in, g_inv, SocketKey::AMOUNT),
            (g_inv, SocketKey::IMAGE, i_gout, i_img_out),
            (inner, i_img_out, o_gout, o_img_out),
            (outer, o_img_out, g_out, SocketKey::IMAGE),
        ] {
            grouped.connect(a, sa, b, sb).unwrap();
        }

        let grouped_snap =
            NodeEvalSnapshot::capture(&grouped, g_out, EvalResolution::Full, None, |_| None)
                .unwrap();
        let grouped_px = eval_snapshot_blocking(&grouped_snap, None).expect("grouped eval");
        assert_eq!(grouped_px.width, direct_px.width);
        assert_eq!(grouped_px.height, direct_px.height);
        assert_eq!(grouped_px.rgba, direct_px.rgba);
    }

    #[test]
    fn enqueue_eval_job_orders_interactive_ahead_of_hydration_fifo() {
        let mut doc = Document::new();
        let sink = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let make_job = |job_id: u64, priority: NodeJobPriority| EvalJob {
            job_id,
            lane: NodeJobLane::Preview,
            priority,
            snapshot: NodeEvalSnapshot::capture(&doc, sink, EvalResolution::Full, None, |_| None)
                .unwrap(),
            cancel: Arc::new(AtomicBool::new(false)),
        };

        let mut queue = VecDeque::new();
        enqueue_eval_job(&mut queue, make_job(1, NodeJobPriority::Hydration));
        enqueue_eval_job(&mut queue, make_job(2, NodeJobPriority::Hydration));
        enqueue_eval_job(&mut queue, make_job(3, NodeJobPriority::Interactive));
        enqueue_eval_job(&mut queue, make_job(4, NodeJobPriority::Interactive));
        enqueue_eval_job(&mut queue, make_job(5, NodeJobPriority::Hydration));

        let ordered_ids: Vec<u64> = queue.iter().map(|job| job.job_id).collect();
        assert_eq!(ordered_ids, vec![3, 4, 1, 2, 5]);
    }

    #[test]
    fn preview_cache_encodes_downscaled_png_only_when_requested() {
        let mut doc = Document::new();
        let src = doc
            .add_image(
                "Large",
                1024.0,
                512.0,
                &solid_png(1024, 512, [100, 150, 200, 255]),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out = doc
            .add_node(
                "Out",
                NodePayload::from_params(
                    NodeParams::ImageOutput(OutputSettings {
                        preview: PreviewResolution::Percent(100),
                        ..OutputSettings::default()
                    }),
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(src, SocketKey::IMAGE, out, SocketKey::IMAGE)
            .unwrap();

        let mut engine = NodeEvalEngine::new();
        let snap_off = NodeEvalSnapshot::capture(
            &doc,
            out,
            EvalResolution::Preview(PreviewResolution::Percent(100)),
            None,
            |_| None,
        )
        .unwrap()
        .with_encode_preview_cache(false);
        let (j_off, _) = engine.submit(NodeJobLane::Preview, snap_off);
        let NodeEvalEvent::Finished { preview_cache, .. } = drain_until_done(&mut engine, out, j_off)
        else {
            panic!("expected Finished");
        };
        assert!(preview_cache.is_none());

        let snap_on = NodeEvalSnapshot::capture(
            &doc,
            out,
            EvalResolution::Preview(PreviewResolution::Percent(100)),
            None,
            |_| None,
        )
        .unwrap()
        .with_encode_preview_cache(true);
        let (j_on, _) = engine.submit(NodeJobLane::Preview, snap_on);
        let NodeEvalEvent::Finished { preview_cache, .. } = drain_until_done(&mut engine, out, j_on)
        else {
            panic!("expected Finished");
        };
        let bytes = preview_cache.expect("preview_cache bytes");
        let decoded = image::load_from_memory(&bytes).expect("decode preview_cache png");
        assert_eq!((decoded.width(), decoded.height()), (512, 256));
    }

    #[test]
    fn color_node_standalone_is_512_and_matches_layers_sibling_size() {
        let mut engine = NodeEvalEngine::new();
        let eval_out = |engine: &mut NodeEvalEngine, doc: &Document, out: ObjectId| -> DecodedImage {
            let snap =
                NodeEvalSnapshot::capture(doc, out, EvalResolution::Full, None, |_| None).unwrap();
            let (job, _) = engine.submit(NodeJobLane::Preview, snap);
            match drain_until_done(engine, out, job) {
                NodeEvalEvent::Finished { image, .. } => image,
                other => panic!("expected Finished, got {other:?}"),
            }
        };

        let mut doc = Document::new();
        let solo_color = doc
            .add_node(
                "SoloColor",
                NodePayload::from_params(
                    NodeParams::Color {
                        r: 1.0,
                        g: 0.0,
                        b: 0.0,
                        a: 1.0,
                        is_gradient: false,
                        gradient: duckx_core::BlankGradient::default(),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let solo_out = doc
            .add_node(
                "SoloOut",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(solo_color, SocketKey::IMAGE, solo_out, SocketKey::IMAGE)
            .unwrap();
        let solo_res = eval_out(&mut engine, &doc, solo_out);
        assert_eq!((solo_res.width, solo_res.height), (512, 512));

        // Encode a 120x80 photo
        let photo_buf = RgbaImage::from_pixel(120, 80, image::Rgba([10, 20, 30, 255]));
        let mut photo_bytes = Vec::new();
        DynamicImage::ImageRgba8(photo_buf)
            .write_to(&mut Cursor::new(&mut photo_bytes), ImageFormat::Png)
            .unwrap();

        // Layer 1 = red Color, Layer 2 = 120x80 photo -> output size must match 120x80
        let mut doc2 = Document::new();
        let photo2 = doc2
            .add_image("Photo", 120.0, 80.0, &photo_bytes, Transform2D::IDENTITY, None)
            .unwrap();
        let fill2 = doc2
            .add_node(
                "Fill",
                NodePayload::from_params(
                    NodeParams::Color {
                        r: 1.0,
                        g: 0.0,
                        b: 0.0,
                        a: 1.0,
                        is_gradient: false,
                        gradient: duckx_core::BlankGradient::default(),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let layers2 = doc2
            .add_node(
                "Layers",
                NodePayload::new(NodeKind::BlendingEffect),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out2 = doc2
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc2.connect(fill2, SocketKey::IMAGE, layers2, SocketKey::IMAGE_A)
            .unwrap();
        doc2.connect(photo2, SocketKey::IMAGE, layers2, SocketKey::IMAGE_B)
            .unwrap();
        doc2.connect(layers2, SocketKey::IMAGE, out2, SocketKey::IMAGE)
            .unwrap();
        let res2 = eval_out(&mut engine, &doc2, out2);
        assert_eq!((res2.width, res2.height), (120, 80));

        // Flip order: Layer 1 = 120x80 photo, Layer 2 = opaque red Color -> entire 120x80 is red!
        let mut doc3 = Document::new();
        let photo3 = doc3
            .add_image("Photo", 120.0, 80.0, &photo_bytes, Transform2D::IDENTITY, None)
            .unwrap();
        let fill3 = doc3
            .add_node(
                "Fill",
                NodePayload::from_params(
                    NodeParams::Color {
                        r: 1.0,
                        g: 0.0,
                        b: 0.0,
                        a: 1.0,
                        is_gradient: false,
                        gradient: duckx_core::BlankGradient::default(),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let layers3 = doc3
            .add_node(
                "Layers",
                NodePayload::new(NodeKind::BlendingEffect),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out3 = doc3
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc3.connect(photo3, SocketKey::IMAGE, layers3, SocketKey::IMAGE_A)
            .unwrap();
        doc3.connect(fill3, SocketKey::IMAGE, layers3, SocketKey::IMAGE_B)
            .unwrap();
        doc3.connect(layers3, SocketKey::IMAGE, out3, SocketKey::IMAGE)
            .unwrap();
        let res3 = eval_out(&mut engine, &doc3, out3);
        assert_eq!((res3.width, res3.height), (120, 80));
        let br = ((79 * 120) + 119) * 4;
        assert_eq!(&res3.rgba[br..br + 4], &[255, 0, 0, 255]);
    }

    #[test]
    fn if_else_image_evaluates_only_active_branch() {
        let mut doc = Document::new();
        let cond = doc
            .add_node(
                "Cond",
                NodePayload::from_params(NodeParams::Boolean { value: true }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let green = doc
            .add_node(
                "Green",
                NodePayload::from_params(
                    NodeParams::Color {
                        r: 0.0,
                        g: 1.0,
                        b: 0.0,
                        a: 1.0,
                        is_gradient: false,
                        gradient: Default::default(),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let broken = doc
            .add_node(
                "Broken",
                NodePayload::from_params(
                    NodeParams::ImageInput {
                        source: "Z:\\definitely_missing_duckx_if_else_test.png".to_string(),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let sw = doc
            .add_node(
                "Switch",
                NodePayload::from_params(
                    NodeParams::IfElse {
                        data_type: SocketType::Image,
                        condition: false,
                        true_value: duckx_core::GroupPortValue::None,
                        false_value: duckx_core::GroupPortValue::None,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();

        doc.connect(cond, SocketKey::VALUE, sw, SocketKey::CONDITION)
            .unwrap();
        doc.connect(green, SocketKey::IMAGE, sw, SocketKey::TRUE)
            .unwrap();
        doc.connect(broken, SocketKey::IMAGE, sw, SocketKey::FALSE)
            .unwrap();
        doc.connect(sw, SocketKey::RESULT, out, SocketKey::IMAGE)
            .unwrap();

        // Active branch is `green` — broken `false` branch must NOT be collected into the snapshot.
        let snap = NodeEvalSnapshot::capture(&doc, out, EvalResolution::Full, None, |_| None)
            .expect("capture should succeed");
        assert!(snap.load_errors.is_empty(), "inactive broken branch leaked");
        let mut engine = NodeEvalEngine::new();
        let (job, _) = engine.submit(NodeJobLane::Preview, snap);
        let res = match drain_until_done(&mut engine, out, job) {
            NodeEvalEvent::Finished { image, .. } => image,
            other => panic!("expected Finished, got {other:?}"),
        };
        assert_eq!(&res.rgba[0..4], &[0, 255, 0, 255]);
    }

    #[test]
    fn reroute_passes_images_masks_and_objects_and_swaps_source_cleanly() {
        let mut doc = Document::new();
        let red = doc
            .add_node(
                "Red",
                NodePayload::from_params(
                    NodeParams::Color {
                        r: 1.0,
                        g: 0.0,
                        b: 0.0,
                        a: 1.0,
                        is_gradient: false,
                        gradient: duckx_core::BlankGradient::default(),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let blue = doc
            .add_node(
                "Blue",
                NodePayload::from_params(
                    NodeParams::Color {
                        r: 0.0,
                        g: 0.0,
                        b: 1.0,
                        a: 1.0,
                        is_gradient: false,
                        gradient: duckx_core::BlankGradient::default(),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let hub1 = doc
            .add_node(
                "Hub1",
                NodePayload::new(NodeKind::Reroute),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let inv = doc
            .add_node(
                "Invert",
                NodePayload::new(NodeKind::Invert),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let hub2 = doc
            .add_node(
                "Hub2",
                NodePayload::new(NodeKind::Reroute),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();

        doc.connect(red, SocketKey::IMAGE, hub1, SocketKey::INPUT)
            .unwrap();
        doc.connect(hub1, SocketKey::OUTPUT, inv, SocketKey::IMAGE)
            .unwrap();
        doc.connect(inv, SocketKey::IMAGE, hub2, SocketKey::INPUT)
            .unwrap();
        doc.connect(hub2, SocketKey::OUTPUT, out, SocketKey::IMAGE)
            .unwrap();

        let mut engine = NodeEvalEngine::new();
        let snap1 = NodeEvalSnapshot::capture(&doc, out, EvalResolution::Full, None, |_| None)
            .expect("capture red through reroutes");
        let (job1, _) = engine.submit(NodeJobLane::Preview, snap1);
        let res1 = match drain_until_done(&mut engine, out, job1) {
            NodeEvalEvent::Finished { image, .. } => image,
            other => panic!("expected Finished, got {other:?}"),
        };
        assert_eq!(&res1.rgba[0..4], &[0, 255, 255, 255]);

        // Rewire only Hub1.input to Blue without touching downstream wires.
        let (old_cid, _) = doc.connection_to_input(hub1, SocketKey::INPUT).unwrap();
        assert!(doc.disconnect(old_cid));
        doc.connect(blue, SocketKey::IMAGE, hub1, SocketKey::INPUT)
            .unwrap();

        let snap2 = NodeEvalSnapshot::capture(&doc, out, EvalResolution::Full, None, |_| None)
            .expect("capture blue through reroutes");
        let (job2, _) = engine.submit(NodeJobLane::Preview, snap2);
        let res2 = match drain_until_done(&mut engine, out, job2) {
            NodeEvalEvent::Finished { image, .. } => image,
            other => panic!("expected Finished, got {other:?}"),
        };
        assert_eq!(&res2.rgba[0..4], &[255, 255, 0, 255]);
    }

    #[test]
    fn custom_node_failure_reports_failed_node_id() {
        struct BoomExecutor;
        impl CustomNodeExecutor for BoomExecutor {
            fn evaluate(
                &self,
                _input: CustomNodeEvalInput<'_>,
            ) -> Result<Vec<(SocketKey, Arc<DecodedImage>)>, String> {
                Err("boom".to_string())
            }
        }

        let mut doc = Document::new();
        let custom_data = CustomNodeData {
            type_id: "demo.boom".to_string(),
            plugin_id: "demo.addon".to_string(),
            plugin_name: "Demo Addon".to_string(),
            title: "Boom".to_string(),
            schema_version: 1,
            sockets: vec![duckx_core::SocketDef {
                key: SocketKey::IMAGE,
                ty: SocketType::Image,
                dir: SocketDir::Out,
                multi: false,
                mask: false,
                handle_tag: None,
            }],
            param_defs: Vec::new(),
            params: serde_json::json!({}),
        };
        let custom_id = doc
            .add_node(
                "Boom",
                NodePayload::from_params(NodeParams::Custom(custom_data), false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(custom_id, SocketKey::IMAGE, out, SocketKey::IMAGE)
            .unwrap();

        let snap = NodeEvalSnapshot::capture(&doc, out, EvalResolution::Full, None, |_| None)
            .expect("capture");
        let mut engine = NodeEvalEngine::new();
        engine.set_custom_executor(Some(Arc::new(BoomExecutor)));
        let (job, _) = engine.submit(NodeJobLane::Preview, snap);
        match drain_until_done(&mut engine, out, job) {
            NodeEvalEvent::Failed {
                failed_node_id,
                error,
                ..
            } => {
                assert_eq!(failed_node_id, Some(custom_id));
                assert_eq!(error, "boom");
            }
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    #[test]
    fn eval_custom_node_blocking_supports_non_image_sink_and_extended_sockets() {
        struct EchoExec;
        impl CustomNodeExecutor for EchoExec {
            fn evaluate(
                &self,
                _input: CustomNodeEvalInput<'_>,
            ) -> Result<Vec<(SocketKey, Arc<DecodedImage>)>, String> {
                Ok(Vec::new())
            }
            fn evaluate_hybrid(
                &self,
                input: CustomNodeEvalInput<'_>,
            ) -> Result<Vec<(SocketKey, CustomSocketValue)>, String> {
                let path_ok = matches!(input.values.get(&SocketKey::PATH), Some(CustomSocketValue::Json(v)) if v["point_count"].as_u64() == Some(4));
                let obj_ok = matches!(input.values.get(&SocketKey::OBJECT), Some(CustomSocketValue::Json(v)) if v["kind"] == "path");
                let num = input.scalars.get(&SocketKey::VALUE).copied().unwrap_or(0.0);
                Ok(vec![
                    (
                        SocketKey::TEXT,
                        CustomSocketValue::Text(format!("path={path_ok},obj={obj_ok},num={num}")),
                    ),
                    (SocketKey::RESULT, CustomSocketValue::Number(num * 2.0)),
                ])
            }
        }

        let mut doc = Document::new();
        let rect = doc
            .add_path(
                "Box",
                duckx_core::VectorPath::rectangle(100.0, 50.0, 0.0),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let val_node = doc
            .add_node(
                "Val",
                NodePayload::from_params(NodeParams::Value { value: 7.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let sock = |key, ty, dir| duckx_core::SocketDef {
            key,
            ty,
            dir,
            multi: false,
            mask: false,
            handle_tag: None,
        };
        let custom = NodePayload::from_params(
            NodeParams::Custom(CustomNodeData {
                type_id: "test.inspector".into(),
                plugin_id: "test".into(),
                plugin_name: "Test".into(),
                title: "Inspector".into(),
                schema_version: 1,
                sockets: vec![
                    sock(SocketKey::PATH, SocketType::Path, SocketDir::In),
                    sock(SocketKey::OBJECT, SocketType::Object, SocketDir::In),
                    sock(SocketKey::VALUE, SocketType::Number, SocketDir::In),
                    sock(SocketKey::TEXT, SocketType::Text, SocketDir::Out),
                    sock(SocketKey::RESULT, SocketType::Number, SocketDir::Out),
                ],
                param_defs: Vec::new(),
                params: serde_json::json!({}),
            }),
            false,
        );
        let custom_id = doc
            .add_node("Inspector", custom, Transform2D::IDENTITY, None)
            .unwrap();

        doc.connect(rect, SocketKey::PATH, custom_id, SocketKey::PATH)
            .unwrap();
        doc.connect(rect, SocketKey::OBJECT, custom_id, SocketKey::OBJECT)
            .unwrap();
        doc.connect(val_node, SocketKey::VALUE, custom_id, SocketKey::VALUE)
            .unwrap();

        let outputs = eval_custom_node_blocking(&doc, custom_id, &EchoExec).unwrap();
        let text = outputs
            .iter()
            .find(|(k, _)| *k == SocketKey::TEXT)
            .and_then(|(_, v)| match v {
                CustomSocketValue::Text(s) => Some(s.as_str()),
                _ => None,
            });
        let num = outputs
            .iter()
            .find(|(k, _)| *k == SocketKey::RESULT)
            .and_then(|(_, v)| match v {
                CustomSocketValue::Number(n) => Some(*n),
                _ => None,
            });
        assert_eq!(text, Some("path=true,obj=true,num=7"));
        assert_eq!(num, Some(14.0));
    }

    #[test]
    fn eval_ascii_snapshot_blocking_converts_color_and_wired_width() {
        let mut doc = Document::new();
        let color = doc
            .add_node(
                "Black",
                NodePayload::from_params(
                    NodeParams::Color {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        a: 1.0,
                        is_gradient: false,
                        gradient: Default::default(),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let width_val = doc
            .add_node(
                "Cols",
                NodePayload::from_params(NodeParams::Value { value: 12.0 }, false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let ascii_node = doc
            .add_node(
                "ToAscii",
                NodePayload::new(NodeKind::ImageToAscii),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(color, SocketKey::IMAGE, ascii_node, SocketKey::IMAGE)
            .unwrap();
        doc.connect(width_val, SocketKey::VALUE, ascii_node, SocketKey::WIDTH)
            .unwrap();

        let snap = NodeEvalSnapshot::capture(
            &doc,
            ascii_node,
            EvalResolution::Full,
            None,
            |_| None,
        )
        .expect("capture ascii sink");
        let out = eval_ascii_snapshot_blocking(&snap, None).expect("eval ascii");
        assert_eq!(out.width, 12);
        assert!(out.height >= 3);
        let text = out.to_plain_text();
        assert!(!text.is_empty());
        assert!(text.chars().any(|c| c == '@'));
    }

    #[test]
    fn text_to_image_and_ocr_snapshot_pull_upstream_graph() {
        use duckx_core::{NodePayload, TextToImageParams};

        let mut doc = Document::new();
        let src_text = doc
            .add_node(
                "Src",
                NodePayload::from_params(
                    NodeParams::Text {
                        value: "DUCKX".to_string(),
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let tti = doc
            .add_node(
                "TTI",
                NodePayload::from_params(
                    NodeParams::TextToImage(TextToImageParams {
                        text: String::new(),
                        width: 240,
                        height: 0,
                        font_size: 36.0,
                        bg_color: [1.0, 1.0, 1.0, 1.0],
                        color: [0.0, 0.0, 0.0, 1.0],
                        padding: 12,
                        ..Default::default()
                    }),
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let ocr = doc
            .add_node(
                "OCR",
                NodePayload::new(NodeKind::ImageToText),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();

        doc.connect(src_text, SocketKey::TEXT, tti, SocketKey::TEXT)
            .unwrap();
        doc.connect(tti, SocketKey::IMAGE, out, SocketKey::IMAGE)
            .unwrap();
        doc.connect(tti, SocketKey::IMAGE, ocr, SocketKey::IMAGE)
            .unwrap();

        let snap = NodeEvalSnapshot::capture(&doc, out, EvalResolution::Full, None, |_| None)
            .expect("capture text_to_image sink");
        let rendered = eval_snapshot_blocking(&snap, None).expect("eval text_to_image");
        assert_eq!(rendered.width, 240);
        assert!(rendered.height >= 36);
        assert!(rendered.rgba.chunks_exact(4).any(|px| px[3] > 0 && px[0] < 128));

        let ocr_snap = NodeEvalSnapshot::capture_for_ocr_with_fonts(&doc, ocr, |_| None, &[])
            .expect("capture ocr snapshot");
        let ocr_img = eval_snapshot_blocking(&ocr_snap, None).expect("eval ocr snapshot");
        assert_eq!((ocr_img.width, ocr_img.height), (rendered.width, rendered.height));
    }

    #[test]
    fn text_to_image_ascii_artboard_renders_exact_aspect_via_artboard_or_text_wire() {
        use duckx_core::{AsciiArtboard, NodePayload, TextToImageParams};

        let mut board = AsciiArtboard::new();
        board.resize_grid(60, 20);
        for y in 0..20 {
            for x in 0..60 {
                let ch = if (x + y) % 2 == 0 { '#' } else { '.' };
                Arc::make_mut(&mut board.cells)[y * 60 + x] = ch;
            }
        }

        for wire_socket in [SocketKey::ARTBOARD, SocketKey::TEXT] {
            let mut doc = Document::new();
            let art_id = doc
                .add_ascii_artboard("Art", board.clone(), Transform2D::IDENTITY, None)
                .unwrap();
            let tti = doc
                .add_node(
                    "TTI",
                    NodePayload::from_params(
                        NodeParams::TextToImage(TextToImageParams {
                            width: 512,
                            font_size: 48.0,
                            bg_color: [1.0, 1.0, 1.0, 1.0],
                            color: [0.0, 0.0, 0.0, 1.0],
                            padding: 8,
                            ..Default::default()
                        }),
                        false,
                    ),
                    Transform2D::IDENTITY,
                    None,
                )
                .unwrap();
            let out = doc
                .add_node(
                    "Out",
                    NodePayload::new(NodeKind::ImageOutput),
                    Transform2D::IDENTITY,
                    None,
                )
                .unwrap();

            let from_sock = if wire_socket == SocketKey::ARTBOARD {
                SocketKey::OBJECT
            } else {
                SocketKey::TEXT
            };
            doc.connect(art_id, from_sock, tti, wire_socket).unwrap();
            doc.connect(tti, SocketKey::IMAGE, out, SocketKey::IMAGE)
                .unwrap();

            let snap = NodeEvalSnapshot::capture(&doc, out, EvalResolution::Full, None, |_| None)
                .expect("capture ascii artboard -> text_to_image");
            let img = eval_snapshot_blocking(&snap, None).expect("eval ascii artboard image");
            assert!(
                img.width > img.height,
                "expected landscape artboard aspect, got {}x{}",
                img.width,
                img.height
            );
            assert!(img.rgba.chunks_exact(4).any(|px| px[3] > 0 && px[0] < 128));
        }
    }

    #[test]
    fn text_to_image_direct_from_image_to_ascii_renders_ascii_pixels() {
        use duckx_core::{AsciiArtboard, AsciiImageOptions, NodePayload, TextToImageParams};

        let (src_w, src_h) = (64u32, 96u32);
        let mut rgba = vec![255u8; (src_w * src_h * 4) as usize];
        for y in 0..src_h {
            for x in 0..src_w {
                if ((x / 8) + (y / 8)) % 2 == 0 {
                    let i = ((y * src_w + x) * 4) as usize;
                    rgba[i] = 16;
                    rgba[i + 1] = 16;
                    rgba[i + 2] = 16;
                    rgba[i + 3] = 255;
                }
            }
        }
        let img = RgbaImage::from_raw(src_w, src_h, rgba).unwrap();
        let mut png_bytes = Vec::new();
        DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
            .unwrap();

        let mut doc = Document::new();
        let src = doc
            .add_image(
                "pattern.png",
                src_w as f32,
                src_h as f32,
                &png_bytes,
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let opts = AsciiImageOptions {
            width: 24,
            ..Default::default()
        };
        let i2a = doc
            .add_node(
                "Image to ASCII",
                NodePayload::from_params(NodeParams::ImageToAscii(opts.clone()), false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let tti_params = TextToImageParams {
            width: 0,
            font_size: 48.0,
            bg_color: [1.0, 1.0, 1.0, 1.0],
            color: [0.0, 0.0, 0.0, 1.0],
            padding: 8,
            ..Default::default()
        };
        let tti = doc
            .add_node(
                "TTI",
                NodePayload::from_params(NodeParams::TextToImage(tti_params.clone()), false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out = doc
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();

        doc.connect(src, SocketKey::IMAGE, i2a, SocketKey::IMAGE)
            .unwrap();
        doc.connect(i2a, SocketKey::TEXT, tti, SocketKey::TEXT)
            .unwrap();
        doc.connect(tti, SocketKey::IMAGE, out, SocketKey::IMAGE)
            .unwrap();

        let (gw, gh) = duckx_core::compute_ascii_image_dims(src_w, src_h, &opts);
        let expected_dims = duckx_core::ascii_grid_image_dims(
            gw,
            gh,
            AsciiArtboard::DEFAULT_CELL_W,
            AsciiArtboard::DEFAULT_CELL_H,
            tti_params.padding,
            None,
        );

        let snap_full =
            NodeEvalSnapshot::capture(&doc, out, EvalResolution::Full, None, |_| None)
                .expect("capture full snapshot");
        let full_img = eval_snapshot_blocking(&snap_full, None).expect("eval full snapshot");
        assert_eq!((full_img.width, full_img.height), expected_dims);
        assert_ne!((full_img.width, full_img.height), (512, 92));
        assert!(full_img.rgba.chunks_exact(4).any(|px| px[3] > 0 && px[0] < 128));

        let snap_preview = NodeEvalSnapshot::capture(
            &doc,
            out,
            EvalResolution::Preview(PreviewResolution::LongEdge(512)),
            None,
            |_| None,
        )
        .expect("capture preview snapshot");
        let preview_img =
            eval_snapshot_blocking(&snap_preview, None).expect("eval preview snapshot");
        assert!(preview_img.width <= 512 && preview_img.height <= 512);
        assert!(preview_img
            .rgba
            .chunks_exact(4)
            .any(|px| px[3] > 0 && px[0] < 128));

        // Verify cache invalidation when ImageToAscii parameters change.
        let cache = Arc::new(Mutex::new(NodeImageCache::default()));
        let cancel = AtomicBool::new(false);
        let first =
            execute_snapshot_inner(&snap_full, NodeJobLane::Preview, &cancel, &cache, None, None)
                .unwrap()
                .unwrap();
        let inverted_opts = AsciiImageOptions {
            invert: true,
            ..opts.clone()
        };
        let mut doc_inv = Document::new();
        let src_inv = doc_inv
            .add_image(
                "pattern.png",
                src_w as f32,
                src_h as f32,
                &png_bytes,
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let i2a_inv = doc_inv
            .add_node(
                "Image to ASCII",
                NodePayload::from_params(NodeParams::ImageToAscii(inverted_opts), false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let tti_inv = doc_inv
            .add_node(
                "TTI",
                NodePayload::from_params(NodeParams::TextToImage(tti_params), false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out_inv = doc_inv
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc_inv
            .connect(src_inv, SocketKey::IMAGE, i2a_inv, SocketKey::IMAGE)
            .unwrap();
        doc_inv
            .connect(i2a_inv, SocketKey::TEXT, tti_inv, SocketKey::TEXT)
            .unwrap();
        doc_inv
            .connect(tti_inv, SocketKey::IMAGE, out_inv, SocketKey::IMAGE)
            .unwrap();
        let snap_inv =
            NodeEvalSnapshot::capture(&doc_inv, out_inv, EvalResolution::Full, None, |_| None)
                .expect("capture inverted snapshot");
        let second =
            execute_snapshot_inner(&snap_inv, NodeJobLane::Preview, &cancel, &cache, None, None)
                .unwrap()
                .unwrap();
        assert_ne!(
            first.0.rgba.as_ref(),
            second.0.rgba.as_ref(),
            "inverting ImageToAscii should invalidate TextToImage cache"
        );

        // Verify explicit Width (e.g. 2048 px) renders crisp high-res output even with small Cols.
        let mut doc_hi = Document::new();
        let src_hi = doc_hi
            .add_image(
                "pattern.png",
                src_w as f32,
                src_h as f32,
                &png_bytes,
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let i2a_hi = doc_hi
            .add_node(
                "Image to ASCII",
                NodePayload::from_params(NodeParams::ImageToAscii(opts), false),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let tti_hi = doc_hi
            .add_node(
                "TTI",
                NodePayload::from_params(
                    NodeParams::TextToImage(TextToImageParams {
                        width: 2048,
                        bg_color: [1.0, 1.0, 1.0, 1.0],
                        color: [0.0, 0.0, 0.0, 1.0],
                        padding: 8,
                        ..Default::default()
                    }),
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let out_hi = doc_hi
            .add_node(
                "Out",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc_hi
            .connect(src_hi, SocketKey::IMAGE, i2a_hi, SocketKey::IMAGE)
            .unwrap();
        doc_hi
            .connect(i2a_hi, SocketKey::TEXT, tti_hi, SocketKey::TEXT)
            .unwrap();
        doc_hi
            .connect(tti_hi, SocketKey::IMAGE, out_hi, SocketKey::IMAGE)
            .unwrap();
        let snap_hi =
            NodeEvalSnapshot::capture(&doc_hi, out_hi, EvalResolution::Full, None, |_| None)
                .expect("capture high-res snapshot");
        let hi_img = eval_snapshot_blocking(&snap_hi, None).expect("eval high-res snapshot");
        assert_eq!(hi_img.width, 2048);
        assert!(hi_img.rgba.chunks_exact(4).any(|px| px[3] > 0 && px[0] < 128));
    }
}
