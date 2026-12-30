//! Render caches for Duckx Canvas (ROADMAP 2.10).
//!
//! Path meshes are tessellated in local space with [Lyon](https://github.com/nical/lyon)
//! and reused while an object's geometry generation and zoom bucket stay the
//! same. Decoded images are cached by [`AssetId`] on top of the raw asset bytes.

pub mod algorithms;
mod alpha;
mod animation;
mod blend;
mod comic;
mod decode;
mod depth_of_field;
mod document_raster;
mod fill_stroke;
mod formats;
pub mod image_export;
mod image_ops;
mod masked_image;
mod math_ops;
mod multichannel;
mod node_eval;
mod node_ops;
mod noise;
pub mod photo_ops;
mod rasterize;
mod svg;
mod tessellate;
mod text_engine;
mod text_outline;
mod tile;
pub mod wasm_plugin;
pub mod wgsl_shader;

pub use alpha::{
    GPU_IMAGE_EDGE_PAD, MAX_PADDED_GPU_EDGE, bleed_bgra_transparent_rgb, fit_thumbnail_dimensions,
    pad_bgra_edge_clamp, resize_rgba_premultiplied, rgba_to_gpu_bgra, rgba_to_gpu_bgra_cancellable,
};
pub use animation::{
    AnimationDecodeCache, DEFAULT_FALLBACK_DELAY_MS, DecodedAnimation, DecodedAnimationFrame,
    MAX_ANIMATION_DECODED_BYTES, MAX_ANIMATION_FRAMES, MIN_FRAME_DELAY_MS, PreparedAnimation,
    PreparedAnimationFrame, decode_animation_bytes, decode_animation_frame_rgba,
    encode_animation_frame_png, inspect_animation_frame_count, normalize_frame_delay_ms,
};
pub use comic::{BakedComicPanel, rasterize_comic_panel_image};
pub use decode::{
    AlphaHitMask, DecodeCache, DecodeCounts, DecodeState, DecodedImage, ExtraChannel,
};
pub use document_raster::{
    CollectedRasterItems, DocumentRasterOptions, clipped_image_raster_item,
    collect_document_raster_items, collect_document_raster_items_for_export,
    discover_bundled_fonts_in, is_exportable, is_rasterizable, rasterize_document_objects,
    rasterize_output_name, resolve_export_ids, resolve_rasterize_ids,
};
pub use duckx_core::MAX_RASTER_EDGE;
pub use fill_stroke::{
    FillStrokePaint, fill_stroke_paint, fill_stroke_source_stamp, styled_path_from_fill_stroke,
};
pub use image_export::{
    FormatEncoder, ImageEncodeOptions, encode_bmp, encode_exr, encode_hdr, encode_image,
    encode_jpeg, encode_png, encode_pnm, encode_qoi, encode_tga, encode_tiff, encode_webp,
    save_image_atomic_no_mkdir, save_image_to_path,
};
pub use image_ops::{FlipAxis, crop_image_bytes, flip_image_bytes};
pub use masked_image::{
    BakedMaskedImage, Coverage, FitMode, MaskShape, MaskedImageOptions, rasterize_mask_coverage,
    rasterize_masked_image,
};
pub use multichannel::{
    ImageMetadata, decode_image_bytes, image_dimensions_from_bytes, inspect_image_metadata,
    inspect_image_metadata_from_path, is_exr_bytes, is_tiff_bytes,
};
pub use node_eval::{
    AsciiEvalOutput, CustomNodeEvalInput, CustomNodeExecutor, CustomSocketValue, EvalNodeSpec,
    EvalResolution, NodeEvalEngine, NodeEvalEvent, NodeEvalSnapshot, NodeJobLane, NodeJobPriority,
    SharedNodeCache, SourceImageInput, encode_decoded_asset, eval_ascii_snapshot_blocking,
    eval_custom_node_blocking, eval_snapshot_blocking, eval_snapshot_blocking_with_cache,
};
pub use photo_ops::{LinearRgbaBuffer, NodeScopeTelemetry};
pub use rasterize::{
    ComicRasterSource, RasterCompositeOptions, RasterFormat, RasterItem, RasterItemKind,
    RasterOutput, RasterTextFont, path_visual_bounds, rasterize_items, rasterize_items_exact,
    rasterize_items_masked_rgba, rasterize_items_with_options, rasterize_path_bgra,
};
pub use svg::{
    MAX_SVG_BYTES, SvgExportOutput, SvgTree, SvgVectorImport, can_export_objects_to_svg,
    document_scene_svg, export_document_objects_to_svg, is_svg_exportable_payload, parse_svg_tree,
    rasterize_svg_bgra, rasterize_svg_thumbnail_bgra, svg_intrinsic_size,
    svg_to_compound_vector_path, svg_to_vector, svg_to_vector_in_world, vector_paths_to_svg,
    vector_paths_to_svg_output,
};
pub use tessellate::{Mesh, PathGeometryCache, TessellationCache};
pub use text_engine::{
    CosmicTextMeasurer, FontFamilyInfo, align_to_cosmic, build_text_buffer, is_text_engine_ready,
    list_font_families, measure_rich_text_max_line_width, measure_text_max_line_width,
    resolve_font_family, warm_up_text_engine, with_text_engine,
};
pub use text_outline::{
    CachedTextGlyph, CachedTextOutlines, TextOutlineCache, TextVectorImport, text_background_path,
    text_to_vector_in_world, text_to_vector_in_world_opts, text_to_vector_in_world_with_options,
    text_to_vector_local, text_to_vector_local_opts, text_to_vector_local_with_options,
};
