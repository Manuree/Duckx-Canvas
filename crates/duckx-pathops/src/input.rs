use duckx_geom::{BezPath, FillRule, PathData, Rect};

use crate::PathOpError;

pub(crate) struct Prepared {
    pub bezs: Vec<BezPath>,
    pub rules: Vec<FillRule>,
    pub bounds: Rect,
    pub segments: usize,
}

pub(crate) fn prepare(inputs: &[PathData]) -> Result<Prepared, PathOpError> {
    if inputs.is_empty() {
        return Err(PathOpError::EmptyInput);
    }

    let mut bezs = Vec::new();
    let mut rules = Vec::new();
    let mut bounds: Option<Rect> = None;
    let mut segments = 0usize;

    for path in inputs {
        if !path.is_valid() {
            continue;
        }
        let path_bounds = path.tight_bounds().or_else(|| path.control_bounds());
        let Some(path_bounds) = path_bounds else {
            continue;
        };
        if !rect_finite(path_bounds) {
            return Err(PathOpError::EngineFailed(
                "non-finite coordinate".to_string(),
            ));
        }
        segments += path
            .subpaths
            .iter()
            .map(|sub| sub.segment_count())
            .sum::<usize>();
        bounds = Some(match bounds {
            Some(acc) => acc.union(path_bounds),
            None => path_bounds,
        });
        bezs.push(to_closed_bez(path));
        rules.push(path.fill_rule);
    }

    let Some(bounds) = bounds else {
        return Err(PathOpError::EmptyInput);
    };
    if bezs.is_empty() {
        return Err(PathOpError::EmptyInput);
    }

    Ok(Prepared {
        bezs,
        rules,
        bounds,
        segments,
    })
}

pub(crate) fn eps_for(bounds: Rect, tol: f64) -> f64 {
    let magnitude = bounds
        .min_x()
        .abs()
        .max(bounds.min_y().abs())
        .max(bounds.max_x().abs())
        .max(bounds.max_y().abs());
    let scale = (magnitude * f64::EPSILON * 64.0).max(1e-6);
    if tol.is_finite() && tol > 0.0 {
        tol.max(scale)
    } else {
        scale
    }
}

pub(crate) fn to_closed_bez(path: &PathData) -> BezPath {
    let mut out = BezPath::new();
    for sub in &path.subpaths {
        if !sub.is_valid() {
            continue;
        }
        sub.to_bezpath_into(&mut out);
        if !sub.closed {
            out.close_path();
        }
    }
    out
}

fn rect_finite(rect: Rect) -> bool {
    rect.min_x().is_finite()
        && rect.min_y().is_finite()
        && rect.max_x().is_finite()
        && rect.max_y().is_finite()
}
