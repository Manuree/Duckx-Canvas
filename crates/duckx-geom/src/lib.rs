//! Pure 2D vector geometry kernel for Duckx Canvas.
//!
//! Built on `kurbo` (`f64`) with zero dependencies on `Document`, styling, GPUI,
//! or OS services so geometry can be shared across document storage, rendering,
//! hit-testing, future non-destructive vector nodes, Boolean/Pathfinder ops,
//! and Smart Guides / snapping.

#![forbid(unsafe_code)]

pub mod bounds;
pub mod flatten;
pub mod flow;
pub mod hit;
pub mod path;
pub mod snap;

#[cfg(test)]
mod tests;

pub use flow::flow_cubic;
pub use hit::NearestHit;
pub use kurbo;
pub use kurbo::{
    Affine, BezPath, CubicBez, Line, ParamCurve, ParamCurveArclen, ParamCurveDeriv,
    ParamCurveExtrema, ParamCurveNearest, PathEl, PathSeg, Point, Rect, Shape, Size, Vec2,
};
pub use path::{
    AnchorKind, AnchorRef, FillRule, PathAnchor, PathData, StrokeAlign, StrokeCap, StrokeJoin,
    SubPath,
};
