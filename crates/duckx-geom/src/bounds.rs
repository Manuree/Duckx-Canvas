//! Bounding boxes (`control_bounds` vs exact curve `tight_bounds`) and origin normalization.

use kurbo::{ParamCurveExtrema, Rect, Vec2};

use crate::path::PathData;

impl PathData {
    /// Axis-aligned bounding box enclosing every anchor and handle endpoint across all contours.
    ///
    /// Fast broad-phase hull used for local normalization and R-tree culling.
    pub fn control_bounds(&self) -> Option<Rect> {
        let mut rect: Option<Rect> = None;
        for sp in &self.subpaths {
            for pt in &sp.points {
                for sample in pt.samples() {
                    rect = Some(match rect {
                        Some(r) => r.union_pt(sample),
                        None => Rect::from_points(sample, sample),
                    });
                }
            }
        }
        rect
    }

    /// Exact curve bounding box computed via `kurbo::ParamCurveExtrema` across every segment.
    ///
    /// Tighter than [`Self::control_bounds`] when Bézier handles extend past curve extrema,
    /// which is essential for accurate Smart Guides and alignment snapping.
    pub fn tight_bounds(&self) -> Option<Rect> {
        let mut rect: Option<Rect> = None;
        for sp in &self.subpaths {
            let segs = sp.segment_count();
            if segs == 0 {
                for pt in &sp.points {
                    rect = Some(match rect {
                        Some(r) => r.union_pt(pt.anchor),
                        None => Rect::from_points(pt.anchor, pt.anchor),
                    });
                }
                continue;
            }
            for i in 0..segs {
                let seg_box = sp.segment(i).bounding_box();
                rect = Some(match rect {
                    Some(r) => r.union(seg_box),
                    None => seg_box,
                });
            }
        }
        rect
    }

    /// Shifts all anchors across every contour so [`Self::control_bounds`] minimum is `(0, 0)`.
    ///
    /// Returns the offset that was subtracted from each anchor. Handle offsets stay unchanged.
    pub fn shift_to_origin(&mut self) -> Vec2 {
        let Some(bounds) = self.control_bounds() else {
            return Vec2::ZERO;
        };
        let min = Vec2::new(bounds.x0, bounds.y0);
        if !min.x.is_finite() || !min.y.is_finite() || (min.x == 0.0 && min.y == 0.0) {
            return Vec2::ZERO;
        }
        for sp in &mut self.subpaths {
            for pt in &mut sp.points {
                pt.anchor.x -= min.x;
                pt.anchor.y -= min.y;
            }
        }
        min
    }
}
