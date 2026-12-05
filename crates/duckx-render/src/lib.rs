//! Render caches for Duckx Canvas (ROADMAP 2.10).
//!
//! Path meshes are tessellated in local space with [Lyon](https://github.com/nical/lyon)
//! and reused while an object's geometry generation and zoom bucket stay the
//! same. Decoded images are cached by [`AssetId`] on top of the raw asset bytes.

mod comic;
mod decode;
mod multichannel;
mod node_eval;
mod node_ops;
mod rasterize;
mod svg;
mod tessellate;
mod text_outline;

pub use comic::{BakedComicPanel, rasterize_comic_panel_image};
pub use decode::{DecodeCache, DecodeCounts, DecodeState, DecodedImage, ExtraChannel};
pub use multichannel::{
    decode_image_bytes, encode_exr, encode_tiff, image_dimensions_from_bytes, is_exr_bytes,
    is_tiff_bytes,
};
pub use node_eval::{
    EvalNodeSpec, EvalResolution, NodeEvalEngine, NodeEvalEvent, NodeEvalSnapshot, NodeJobLane,
    SourceImageInput,
};
pub use svg::{
    MAX_SVG_BYTES, SvgTree, SvgVectorImport, parse_svg_tree, rasterize_svg_bgra,
    rasterize_svg_thumbnail_bgra, svg_intrinsic_size, svg_to_vector, svg_to_vector_in_world,
    vector_paths_to_svg,
};
pub use tessellate::{Mesh, PathGeometryCache, TessellationCache};
pub use rasterize::{
    ComicRasterSource, MAX_RASTER_EDGE, RasterFormat, RasterItem, RasterItemKind, RasterOutput,
    RasterTextFont, rasterize_items,
};
pub use text_outline::{TextVectorImport, text_to_vector_in_world, text_to_vector_local};
