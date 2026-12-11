//! Depth sampling and the signed circle-of-confusion model.
//!
//! A depth map stores the same kind of 8-bit RGBA data as the colour image.
//! The luma of a depth pixel is the focus distance in the `0..=1` range; a
//! transparent depth pixel means "in focus". The model below is a continuous
//! thin-lens style curve that is zero inside a configurable sharp band.

use crate::DofImage;
use crate::DofSettings;

/// Extracts the depth from one depth-map pixel: Rec.709 luma of the bytes as
/// stored (no sRGB decode), clamped to `0.001..=1`. Bigger is farther.
///
/// Returns `None` for a transparent pixel, which marks it as in focus.
pub fn depth_luma(px: [u8; 4]) -> Option<f32> {
    if px[3] == 0 {
        return None;
    }
    let luma = (0.2126 * px[0] as f32 + 0.7152 * px[1] as f32 + 0.0722 * px[2] as f32) / 255.0;
    Some(luma.clamp(0.001, 1.0))
}

/// The signed circle of confusion (in buffer pixels) for one focus distance.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CocModel {
    pub(crate) near_edge: f32,
    pub(crate) far_edge: f32,
    pub(crate) size_px: f32,
    pub(crate) max_px: f32,
}

impl CocModel {
    /// Builds the model from sanitized settings.
    pub(crate) fn from_settings(settings: &DofSettings) -> Self {
        let focus = settings.focus.clamp(0.0, 1.0);
        let half = settings.range.clamp(0.0, 1.0) / 2.0;
        let size = settings.size.clamp(0.0, 128.0);
        let max_size = settings.max_size.unwrap_or(settings.size).clamp(0.0, 128.0);
        let scale = if settings.scale.is_finite() && settings.scale > 0.0 {
            settings.scale
        } else {
            1.0
        };
        Self {
            near_edge: (focus - half).max(0.0),
            far_edge: (focus + half).min(1.0),
            size_px: size * scale,
            max_px: max_size * scale,
        }
    }

    /// Signed blur radius. Positive values are behind the focus plane.
    pub(crate) fn coc(&self, z: f32) -> f32 {
        let c = if z > self.far_edge {
            self.size_px * (1.0 - self.far_edge / z)
        } else if z < self.near_edge {
            -self.size_px * (self.near_edge / z - 1.0)
        } else {
            0.0
        };
        let c = c.clamp(-self.max_px, self.max_px);
        if c.abs() < 0.25 { 0.0 } else { c }
    }
}

/// Nearest-neighbour resampling of the depth map to `w x h`.
///
/// Output is `None` for transparent depth pixels and `Some(distance)` for
/// opaque ones.
pub(crate) fn resample_depth(depth: &DofImage<'_>, w: u32, h: u32) -> Vec<Option<f32>> {
    let dw = depth.width;
    let dh = depth.height;
    let mut out = vec![None; (w as usize) * (h as usize)];
    for y in 0..h {
        let sy = (((y as f64 + 0.5) * dh as f64 / h as f64).floor() as u32).min(dh - 1);
        for x in 0..w {
            let sx = (((x as f64 + 0.5) * dw as f64 / w as f64).floor() as u32).min(dw - 1);
            let base = (sy as usize * dw as usize + sx as usize) * 4;
            let px = [
                depth.rgba[base],
                depth.rgba[base + 1],
                depth.rgba[base + 2],
                depth.rgba[base + 3],
            ];
            out[y as usize * w as usize + x as usize] = depth_luma(px);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{CocModel, depth_luma, resample_depth};
    use crate::{DofImage, DofSettings};

    fn settings(focus: f32, range: f32, size: f32, max_size: Option<f32>) -> DofSettings {
        DofSettings {
            focus,
            range,
            size,
            max_size,
            ..DofSettings::default()
        }
    }

    #[test]
    fn signed_coc_curve() {
        let model = CocModel::from_settings(&settings(0.5, 0.0, 20.0, None));
        assert!((model.coc(1.0) - 10.0).abs() < 1e-5);
        assert!((model.coc(0.25) + 20.0).abs() < 1e-5);
        assert_eq!(model.coc(0.5), 0.0);
        assert!((model.coc(0.4) + 5.0).abs() < 1e-5);
    }

    #[test]
    fn wide_band_is_sharp() {
        let model = CocModel::from_settings(&settings(0.5, 1.0, 20.0, None));
        assert_eq!(model.coc(0.4), 0.0);
    }

    #[test]
    fn max_size_clamps() {
        let model = CocModel::from_settings(&settings(0.2, 0.0, 40.0, Some(2.0)));
        assert!((model.coc(1.0) - 2.0).abs() < 1e-5);
    }

    #[test]
    fn depth_luma_rules() {
        assert!((depth_luma([255, 255, 255, 255]).unwrap_or(0.0) - 1.0).abs() < 1e-5);
        let black = depth_luma([0, 0, 0, 255]).unwrap_or(0.0);
        assert!((black - 0.001).abs() < 1e-6);
        assert_eq!(depth_luma([12, 34, 56, 0]), None);
    }

    #[test]
    fn nearest_resample_maps_quadrants() {
        // 2x2 depth: top-left dim, bottom-right bright, others mid grey.
        let depth_rgba = [
            64, 64, 64, 255, 128, 128, 128, 255, 128, 128, 128, 255, 255, 255, 255, 255,
        ];
        let depth = DofImage {
            width: 2,
            height: 2,
            rgba: &depth_rgba,
        };
        let resampled = resample_depth(&depth, 4, 4);
        let at = |x: usize, y: usize| resampled[y * 4 + x].unwrap_or(-1.0);
        assert!((at(0, 0) - 64.0 / 255.0).abs() < 1e-5);
        assert!((at(3, 0) - 128.0 / 255.0).abs() < 1e-5);
        assert!((at(0, 3) - 128.0 / 255.0).abs() < 1e-5);
        assert!((at(3, 3) - 1.0).abs() < 1e-5);
    }
}
