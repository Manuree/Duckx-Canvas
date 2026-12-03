use std::panic::AssertUnwindSafe;

use duckx_geom::{FillRule, PathData};
use linesweeper::topology::{Contours, Topology, WindingNumber};

use crate::input;
use crate::tidy::tidy;
use crate::{BooleanEngine, BooleanOp, PathOpError, PathfinderOp};

/// Segment count above which the curve sweep is refused.
///
/// The polygon engine still accepts the input up to a higher cap.
pub(crate) const MAX_SWEEP_SEGMENTS: usize = 4096;

/// Curve-preserving boolean engine.
#[derive(Clone, Copy, Debug, Default)]
pub struct LinesweeperEngine;

impl BooleanEngine for LinesweeperEngine {
    fn boolean(
        &self,
        op: BooleanOp,
        inputs: &[PathData],
        tol: f64,
    ) -> Result<PathData, PathOpError> {
        with_topology(inputs, tol, |top, rules, eps| {
            let contours = top.contours(|wind| eval_boolean(op, wind, rules));
            Ok(contours_to_path(&contours, eps))
        })
    }

    fn pathfinder(
        &self,
        op: PathfinderOp,
        inputs: &[PathData],
        tol: f64,
    ) -> Result<Vec<PathData>, PathOpError> {
        match op {
            PathfinderOp::Unite => self
                .boolean(BooleanOp::Union, inputs, tol)
                .map(single_or_empty),
            PathfinderOp::Subtract => self
                .boolean(BooleanOp::Subtract, inputs, tol)
                .map(single_or_empty),
            PathfinderOp::Intersect => self
                .boolean(BooleanOp::Intersect, inputs, tol)
                .map(single_or_empty),
            PathfinderOp::Exclude => self
                .boolean(BooleanOp::Exclude, inputs, tol)
                .map(single_or_empty),
            PathfinderOp::Divide => {
                with_topology(inputs, tol, |top, rules, eps| Ok(divide(top, rules, eps)))
            }
            PathfinderOp::Trim | PathfinderOp::Merge => {
                with_topology(inputs, tol, |top, rules, eps| {
                    Ok(faces_by_owner(top, rules, eps, false))
                })
            }
            PathfinderOp::Crop => with_topology(inputs, tol, |top, rules, eps| {
                Ok(faces_by_owner(top, rules, eps, true))
            }),
        }
    }
}

fn single_or_empty(path: PathData) -> Vec<PathData> {
    if path.subpaths.is_empty() {
        Vec::new()
    } else {
        vec![path]
    }
}

fn with_topology<T>(
    inputs: &[PathData],
    tol: f64,
    finish: impl FnOnce(&Topology<MultiWind>, &[FillRule], f64) -> Result<T, PathOpError>,
) -> Result<T, PathOpError> {
    let prepared = input::prepare(inputs)?;
    if prepared.segments > MAX_SWEEP_SEGMENTS {
        return Err(PathOpError::TooComplex);
    }
    let eps = input::eps_for(prepared.bounds, tol);
    let swept = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let top = Topology::<MultiWind>::from_paths(
            prepared
                .bezs
                .iter()
                .enumerate()
                .map(|(index, path)| (path, index as u32)),
            eps,
        )
        .map_err(|err| PathOpError::EngineFailed(format!("{err:?}")))?;
        finish(&top, &prepared.rules, eps)
    }));
    match swept {
        Ok(result) => result,
        Err(_) => Err(PathOpError::PanicIsolated),
    }
}

fn eval_boolean(op: BooleanOp, wind: &MultiWind, rules: &[FillRule]) -> bool {
    let inside = membership(wind, rules);
    match op {
        BooleanOp::Union => inside.iter().any(|hit| *hit),
        BooleanOp::Subtract => {
            inside.first().copied().unwrap_or(false) && !inside[1..].iter().any(|hit| *hit)
        }
        BooleanOp::Intersect => !inside.is_empty() && inside.iter().all(|hit| *hit),
        BooleanOp::Exclude => inside.iter().filter(|hit| **hit).count() % 2 == 1,
    }
}

fn membership(wind: &MultiWind, rules: &[FillRule]) -> Vec<bool> {
    rules
        .iter()
        .enumerate()
        .map(|(index, rule)| rule_inside(*rule, wind.winding_of(index as u32)))
        .collect()
}

fn rule_inside(rule: FillRule, winding: i32) -> bool {
    match rule {
        FillRule::EvenOdd => winding % 2 != 0,
        FillRule::NonZero => winding != 0,
    }
}

fn divide(top: &Topology<MultiWind>, rules: &[FillRule], eps: f64) -> Vec<PathData> {
    let mut winds = Vec::new();
    for index in top.segment_indices() {
        remember(&mut winds, top.winding_clockwise(index.first_half()));
        remember(
            &mut winds,
            top.winding_counter_clockwise(index.first_half()),
        );
        remember(&mut winds, top.winding_clockwise(index.second_half()));
        remember(
            &mut winds,
            top.winding_counter_clockwise(index.second_half()),
        );
    }

    let mut fragments = Vec::new();
    for wind in winds {
        if !membership(&wind, rules).iter().any(|hit| *hit) {
            continue;
        }
        let contours = top.contours(|candidate| candidate == &wind);
        push_groups(&contours, eps, &mut fragments);
    }
    fragments
}

/// One compound path per top-most input. `crop` keeps only faces inside the
/// front-most path and assigns each face to the top-most lower input.
fn faces_by_owner(
    top: &Topology<MultiWind>,
    rules: &[FillRule],
    eps: f64,
    crop: bool,
) -> Vec<PathData> {
    let owners = if crop {
        rules.len().saturating_sub(1)
    } else {
        rules.len()
    };
    let mut out = Vec::new();
    for owner in 0..owners {
        let contours = top.contours(|wind| {
            let inside = membership(wind, rules);
            if crop {
                inside.last().copied().unwrap_or(false)
                    && topmost_before_last(&inside) == Some(owner)
            } else {
                topmost(&inside) == Some(owner)
            }
        });
        let path = contours_to_path(&contours, eps);
        if !path.subpaths.is_empty() {
            out.push(path);
        }
    }
    out
}

fn topmost(inside: &[bool]) -> Option<usize> {
    inside.iter().rposition(|hit| *hit)
}

fn topmost_before_last(inside: &[bool]) -> Option<usize> {
    let end = inside.len().saturating_sub(1);
    inside[..end].iter().rposition(|hit| *hit)
}

fn remember(winds: &mut Vec<MultiWind>, wind: &MultiWind) {
    if !winds.iter().any(|existing| existing == wind) {
        winds.push(wind.clone());
    }
}

fn push_groups(contours: &Contours, eps: f64, out: &mut Vec<PathData>) {
    for group in contours.grouped() {
        let mut bez = duckx_geom::BezPath::new();
        for index in group {
            for element in contours[index].path.elements() {
                bez.push(*element);
            }
        }
        let path = tidy(PathData::from_bezpath(&bez, FillRule::EvenOdd), eps);
        if !path.subpaths.is_empty() {
            out.push(path);
        }
    }
}

fn contours_to_path(contours: &Contours, eps: f64) -> PathData {
    let mut bez = duckx_geom::BezPath::new();
    for contour in contours.contours() {
        for element in contour.path.elements() {
            bez.push(*element);
        }
    }
    tidy(PathData::from_bezpath(&bez, FillRule::EvenOdd), eps)
}

/// Sparse per-input winding. Absent tags are zero.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct MultiWind(Vec<(u32, i32)>);

impl MultiWind {
    fn winding_of(&self, tag: u32) -> i32 {
        self.0
            .iter()
            .find(|(index, _)| *index == tag)
            .map(|(_, winding)| *winding)
            .unwrap_or(0)
    }

    fn normalize(&mut self) {
        self.0.retain(|(_, winding)| *winding != 0);
        self.0.sort_by_key(|(index, _)| *index);
        let mut merged: Vec<(u32, i32)> = Vec::with_capacity(self.0.len());
        for (index, winding) in self.0.drain(..) {
            if let Some(last) = merged.last_mut()
                && last.0 == index
            {
                last.1 += winding;
            } else {
                merged.push((index, winding));
            }
        }
        merged.retain(|(_, winding)| *winding != 0);
        self.0 = merged;
    }
}

impl WindingNumber for MultiWind {
    type Tag = u32;

    fn single(tag: Self::Tag, positive: bool) -> Self {
        let winding = if positive { 1 } else { -1 };
        Self(vec![(tag, winding)])
    }

    fn of_tag(&self, tag: Self::Tag) -> Self {
        match self.0.iter().find(|(index, _)| *index == tag) {
            Some(&(index, winding)) => Self(vec![(index, winding)]),
            None => Self::default(),
        }
    }
}

impl std::ops::Add for MultiWind {
    type Output = Self;

    fn add(mut self, rhs: Self) -> Self::Output {
        self.0.extend(rhs.0);
        self.normalize();
        self
    }
}

impl std::ops::AddAssign for MultiWind {
    fn add_assign(&mut self, rhs: Self) {
        self.0.extend(rhs.0);
        self.normalize();
    }
}
