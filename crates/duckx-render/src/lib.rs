//! Render caches for Duckx Canvas (ROADMAP 2.10).
//!
//! Path meshes are tessellated in local space with [Lyon](https://github.com/nical/lyon)
//! and reused while an object's geometry generation and zoom bucket stay the
//! same. Decoded images are cached by [`AssetId`] on top of the raw asset bytes.

mod comic;
mod decode;
mod node_eval;
mod node_ops;
mod tessellate;

pub use comic::{BakedComicPanel, rasterize_comic_panel_image};
pub use decode::{DecodeCache, DecodeCounts, DecodeState, DecodedImage};
pub use node_eval::{
    EvalNodeSpec, EvalResolution, NodeEvalEngine, NodeEvalEvent, NodeEvalSnapshot, NodeJobLane,
    SourceImageInput,
};
pub use tessellate::{Mesh, PathGeometryCache, TessellationCache};
