//! Boolean and pathfinder operations on [`PathData`](duckx_geom::PathData).
//!
//! Input order is back-most first and front-most last. Subtract removes every
//! later path from the first path. Callers that want Illustrator Minus Front
//! pass paths in stack order, back to front.
//!
//! [`boolean`] returns one compound path. [`pathfinder`] returns one path for
//! unite, subtract, intersect, and exclude, and one path per filled region for
//! divide. Regions do not overlap. An operation that covers nothing returns an
//! empty path or an empty list, which is success.
//!
//! The curve sweep runs first. If that sweep returns an error, refuses the
//! input as too complex, or panics, the same call flattens the curves and
//! repeats the operation on polygons. The polygon pass uses the back-most
//! path's fill rule for every input. An empty input list is not retried.
//! Result paths use [`FillRule::EvenOdd`](duckx_geom::FillRule::EvenOdd).

#![forbid(unsafe_code)]

mod input;
mod overlay;
mod sweep;
mod tidy;

use duckx_geom::PathData;

pub use overlay::PolygonEngine;
pub use sweep::LinesweeperEngine;

/// Boolean operation folded over the input list.
///
/// The first path is the back-most path. Subtract keeps that path and removes
/// every later path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BooleanOp {
    Union,
    Subtract,
    Intersect,
    Exclude,
}

/// Pathfinder operation. Divide is the operation that returns more than one path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathfinderOp {
    Unite,
    Subtract,
    Intersect,
    Exclude,
    Divide,
}

impl PathfinderOp {
    fn as_boolean(self) -> Option<BooleanOp> {
        match self {
            PathfinderOp::Unite => Some(BooleanOp::Union),
            PathfinderOp::Subtract => Some(BooleanOp::Subtract),
            PathfinderOp::Intersect => Some(BooleanOp::Intersect),
            PathfinderOp::Exclude => Some(BooleanOp::Exclude),
            PathfinderOp::Divide => None,
        }
    }
}

/// Failure from a boolean or pathfinder call.
#[derive(Debug)]
pub enum PathOpError {
    /// The list was empty, or every path had no valid contour.
    EmptyInput,
    /// The engine rejected the geometry.
    EngineFailed(String),
    /// The input is over the segment budget for this engine.
    TooComplex,
    /// The curve sweep panicked. The panic was caught.
    PanicIsolated,
}

impl std::fmt::Display for PathOpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PathOpError::EmptyInput => write!(f, "no valid path input"),
            PathOpError::EngineFailed(msg) => write!(f, "path engine failed: {msg}"),
            PathOpError::TooComplex => write!(f, "path is too complex to sweep"),
            PathOpError::PanicIsolated => write!(f, "path engine panicked"),
        }
    }
}

impl std::error::Error for PathOpError {}

/// One boolean engine. [`boolean`] and [`pathfinder`] try [`LinesweeperEngine`]
/// and then [`PolygonEngine`].
pub trait BooleanEngine {
    fn boolean(
        &self,
        op: BooleanOp,
        inputs: &[PathData],
        tol: f64,
    ) -> Result<PathData, PathOpError>;

    fn pathfinder(
        &self,
        op: PathfinderOp,
        inputs: &[PathData],
        tol: f64,
    ) -> Result<Vec<PathData>, PathOpError>;
}

/// Runs `op` on `inputs`. `tol` is the absolute accuracy in path units.
/// A non-positive or non-finite `tol` selects a scale-aware epsilon.
pub fn boolean(op: BooleanOp, inputs: &[PathData], tol: f64) -> Result<PathData, PathOpError> {
    with_fallback(|engine| engine.boolean(op, inputs, tol))
}

/// Runs `op` on `inputs`. See [`boolean`] for `tol` and input order.
pub fn pathfinder(
    op: PathfinderOp,
    inputs: &[PathData],
    tol: f64,
) -> Result<Vec<PathData>, PathOpError> {
    with_fallback(|engine| engine.pathfinder(op, inputs, tol))
}

fn with_fallback<T>(
    run: impl Fn(&dyn BooleanEngine) -> Result<T, PathOpError>,
) -> Result<T, PathOpError> {
    match run(&LinesweeperEngine) {
        Ok(value) => Ok(value),
        Err(PathOpError::EmptyInput) => Err(PathOpError::EmptyInput),
        Err(_) => run(&PolygonEngine),
    }
}

#[cfg(test)]
mod tests;
