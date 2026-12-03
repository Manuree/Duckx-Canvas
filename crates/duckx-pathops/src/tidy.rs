use duckx_geom::{FillRule, PathData};

/// Drops contours whose absolute area is at most `eps` squared and sets even-odd fill.
pub(crate) fn tidy(mut path: PathData, eps: f64) -> PathData {
    let min_area = if eps.is_finite() && eps > 0.0 {
        eps * eps
    } else {
        0.0
    };
    path.subpaths
        .retain(|sub| sub.signed_area().abs() > min_area);
    path.fill_rule = FillRule::EvenOdd;
    path
}
