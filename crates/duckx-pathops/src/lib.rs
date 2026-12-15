//! Boolean and pathfinder operations on [`PathData`](duckx_geom::PathData).
//!
//! Input order is back-most first and front-most last. Subtract removes every
//! later path from the first path. Callers that want Illustrator Minus Front
//! pass paths in stack order, back to front.
//!
//! [`boolean`] returns one compound path. [`pathfinder`] returns one path for
//! unite, subtract, intersect, and exclude, and one path per filled region for
//! divide. Trim and merge return one path per input that is the top-most cover
//! of some face, so a fully covered back path disappears. Merge has the same
//! geometry as trim. Callers unite same-fill results themselves. Crop returns
//! the part of each lower path that lies inside the front-most path, with
//! hidden overlaps removed. Regions do not overlap. An operation that covers
//! nothing returns an empty path or an empty list, which is success.
//! [`outline_stroke`] expands one path's stroke into a filled path.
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

use duckx_geom::{BezPath, FillRule, PathData, StrokeAlign, StrokeCap, StrokeJoin};

use kurbo::{Cap, Join, Stroke, StrokeOpts};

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

/// Pathfinder operation.
///
/// Divide returns one non-overlapping face per distinct coverage. Trim returns
/// one path per input that is the top-most cover of at least one face, so
/// covered parts of lower inputs are dropped and the front shape stays whole.
/// Merge is the same geometry. Crop uses the front-most path as a clip and
/// returns each lower path's visible part inside that clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathfinderOp {
    Unite,
    Subtract,
    Intersect,
    Exclude,
    Divide,
    Trim,
    Merge,
    Crop,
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
///
/// [`PathfinderOp::Merge`] returns the same paths as [`PathfinderOp::Trim`].
pub fn pathfinder(
    op: PathfinderOp,
    inputs: &[PathData],
    tol: f64,
) -> Result<Vec<PathData>, PathOpError> {
    with_fallback(|engine| engine.pathfinder(op, inputs, tol))
}

/// Full stroke parameters for [`outline_stroke_with_style`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrokeStyle {
    pub width: f64,
    pub cap: StrokeCap,
    pub join: StrokeJoin,
    pub miter_limit: f64,
    pub align: StrokeAlign,
    /// Optional `(dash_length, dash_gap)` in path units.
    pub dash: Option<(f64, f64)>,
}

/// Expands `path`'s stroke into a filled path.
///
/// `width` is the stroke width in path units. `tol` is the kurbo flatten
/// tolerance. A non-positive `tol` uses `0.25`. Dashes are not applied.
/// The miter limit is `4`.
pub fn outline_stroke(
    path: &PathData,
    width: f64,
    cap: StrokeCap,
    join: StrokeJoin,
    tol: f64,
) -> Result<PathData, PathOpError> {
    if !path.is_valid() {
        return Err(PathOpError::EmptyInput);
    }
    if !width.is_finite() || width <= 0.0 {
        return Err(PathOpError::EngineFailed(
            "stroke width must be positive".to_string(),
        ));
    }
    let tolerance = if tol.is_finite() && tol > 0.0 {
        tol
    } else {
        0.25
    };
    let style = Stroke::new(width)
        .with_caps(kurbo_cap(cap))
        .with_join(kurbo_join(join))
        .with_miter_limit(4.0);
    let outlined = kurbo::stroke(path.to_bezpath(), &style, &StrokeOpts::default(), tolerance);
    let filled = tidy::tidy(
        PathData::from_bezpath(&outlined, FillRule::EvenOdd),
        tolerance,
    );
    if filled.subpaths.is_empty() {
        Err(PathOpError::EmptyInput)
    } else {
        Ok(filled)
    }
}

/// Expands `path`'s stroke into a filled [`PathData`] honoring alignment, miter limit, and dashes.
///
/// Open contours always stroke centered regardless of `style.align`.
/// For a degenerate zero-area closed path with [`StrokeAlign::Inner`], returns an empty
/// [`PathData`] (`Ok`) rather than failing.
pub fn outline_stroke_with_style(
    path: &PathData,
    style: StrokeStyle,
    tol: f64,
) -> Result<PathData, PathOpError> {
    if !path.is_valid() {
        return Err(PathOpError::EmptyInput);
    }
    if !style.width.is_finite() || style.width <= 0.0 {
        return Err(PathOpError::EngineFailed(
            "stroke width must be positive".to_string(),
        ));
    }
    let tolerance = if tol.is_finite() && tol > 0.0 {
        tol
    } else {
        0.25
    };

    if style.align == StrokeAlign::Center {
        let mut filled = tidy::tidy(
            stroke_bez(&path.to_bezpath(), style.width, style, tolerance),
            tolerance,
        );
        filled.fill_rule = FillRule::NonZero;
        return if filled.subpaths.is_empty() {
            Err(PathOpError::EmptyInput)
        } else {
            Ok(filled)
        };
    }

    let mut closed_subpaths = Vec::new();
    let mut open_subpaths = Vec::new();
    for sp in &path.subpaths {
        if !sp.is_valid() {
            continue;
        }
        if sp.closed {
            closed_subpaths.push(sp.clone());
        } else {
            open_subpaths.push(sp.clone());
        }
    }

    if closed_subpaths.is_empty() {
        let mut filled = tidy::tidy(
            stroke_bez(&path.to_bezpath(), style.width, style, tolerance),
            tolerance,
        );
        filled.fill_rule = FillRule::NonZero;
        return if filled.subpaths.is_empty() {
            Err(PathOpError::EmptyInput)
        } else {
            Ok(filled)
        };
    }

    let closed_path = PathData::new(closed_subpaths, path.fill_rule);
    let band = stroke_bez(
        &closed_path.to_bezpath(),
        style.width * 2.0,
        style,
        tolerance,
    );
    let op = match style.align {
        StrokeAlign::Inner => BooleanOp::Intersect,
        StrokeAlign::Outer => BooleanOp::Subtract,
        StrokeAlign::Center => unreachable!(),
    };
    let closed_result = boolean(op, &[band, closed_path], tolerance)?;

    if open_subpaths.is_empty() {
        return Ok(closed_result);
    }

    let open_path = PathData::new(open_subpaths, FillRule::NonZero);
    let mut open_band = tidy::tidy(
        stroke_bez(&open_path.to_bezpath(), style.width, style, tolerance),
        tolerance,
    );
    open_band.fill_rule = FillRule::NonZero;
    if open_band.subpaths.is_empty() {
        return Ok(closed_result);
    }
    if closed_result.subpaths.is_empty() {
        return Ok(open_band);
    }
    boolean(BooleanOp::Union, &[closed_result, open_band], tolerance)
}

fn stroke_bez(bez: &BezPath, width: f64, style: StrokeStyle, tolerance: f64) -> PathData {
    let miter = if style.miter_limit.is_finite() {
        style.miter_limit.max(1.0)
    } else {
        4.0
    };
    let mut stroke = Stroke::new(width)
        .with_caps(kurbo_cap(style.cap))
        .with_join(kurbo_join(style.join))
        .with_miter_limit(miter);
    if let Some((dash_len, dash_gap)) = style.dash
        && dash_len.is_finite()
        && dash_gap.is_finite()
        && dash_len > 0.0
        && dash_gap > 0.0
    {
        stroke = stroke.with_dashes(0.0, [dash_len.max(0.5), dash_gap.max(0.5)]);
    }
    let outlined = kurbo::stroke(bez, &stroke, &StrokeOpts::default(), tolerance);
    PathData::from_bezpath(&outlined, FillRule::NonZero)
}

fn kurbo_cap(cap: StrokeCap) -> Cap {
    match cap {
        StrokeCap::Butt => Cap::Butt,
        StrokeCap::Round => Cap::Round,
        StrokeCap::Square => Cap::Square,
    }
}

fn kurbo_join(join: StrokeJoin) -> Join {
    match join {
        StrokeJoin::Miter => Join::Miter,
        StrokeJoin::Round => Join::Round,
        StrokeJoin::Bevel => Join::Bevel,
    }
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
