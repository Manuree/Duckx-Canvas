//! Swappable core rendering & evaluation algorithms.
//!
//! Each submodule here exposes a narrow, stateless (or explicitly cached) boundary so an
//! implementation can be upgraded or replaced in isolation (for example swapping CPU clip-mask
//! rasterization for GPU path-clipping or upgrading SVG/text tessellation) without touching
//! `duckx-core` or unrelated UI modules.

/// CPU polygon/path coverage rasterizer for Clip Groups and Comic panels.
pub mod clip_mask {
    pub use crate::masked_image::*;
}

/// Comic panel cover-fit + border rasterization.
pub mod comic_panel {
    pub use crate::comic::*;
}

/// Headless document-to-raster item collector and batch compositor.
pub mod document_raster {
    pub use crate::document_raster::*;
}

/// Low-level multi-item canvas compositor (images, paths, SVG, text, draw, lines).
pub mod rasterize {
    pub use crate::rasterize::*;
}

/// SVG parsing, vector import (`svg_to_vector`), and thumbnail/canvas rasterization.
pub mod svg_vector {
    pub use crate::svg::*;
}

/// Text glyph-to-vector outline conversion (`cosmic-text` + `swash`).
pub mod text_outline {
    pub use crate::text_outline::*;
}

/// Pull-based, cancellable node graph evaluation engine + blocking evaluator.
pub mod node_eval {
    pub use crate::node_eval::*;
}
