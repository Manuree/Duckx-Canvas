//! CPU panel image rasterizer for Comic Grid panels (supports rounded corners and rotation).
//!
//! Thin behaviour-preserving wrapper around [`crate::masked_image`].

use crate::masked_image::{
    BakedMaskedImage, Coverage, FitMode, MaskShape, MaskedImageOptions, rasterize_masked_image,
};

/// Cover-fitted and polygon-masked RGBA image ready for GPU upload.
#[derive(Clone, Debug, PartialEq)]
pub struct BakedComicPanel {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Bounds `(xmin, ymin, xmax, ymax)` in rotated grid-local coordinates (centered at `grid_center`).
    pub aabb: (f32, f32, f32, f32),
}

impl From<BakedMaskedImage> for BakedComicPanel {
    fn from(baked: BakedMaskedImage) -> Self {
        Self {
            width: baked.width,
            height: baked.height,
            rgba: baked.rgba,
            aabb: baked.aabb,
        }
    }
}

/// Cover-fits `source_rgba` (`src_w × src_h`) into `poly`, applies `content_offset` /
/// `content_scale`, masks to `poly` (filleted by `radius` when `> 0.5`), and bakes
/// clockwise `rotation_radians` around `grid_center` when non-zero.
#[allow(clippy::too_many_arguments)]
pub fn rasterize_comic_panel_image(
    source_rgba: &[u8],
    src_w: u32,
    src_h: u32,
    poly: &[(f32, f32)],
    grid_center: (f32, f32),
    rotation_radians: f32,
    content_offset: (f32, f32),
    content_scale: f32,
    max_dim: f32,
    radius: f32,
) -> Option<BakedComicPanel> {
    let mask = MaskShape::ConvexPoly {
        points: poly.to_vec(),
        radius,
    };
    let baked = rasterize_masked_image(&MaskedImageOptions {
        source_rgba,
        src_w,
        src_h,
        mask: &mask,
        fit: FitMode::Cover,
        coverage: Coverage::AntiAliased,
        content_offset,
        content_scale,
        rotation_radians,
        pivot: grid_center,
        max_dim,
        mask_to_local: None,
        content_bounds: None,
    })?;
    Some(baked.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::rect_poly;

    fn fnv1a64(bytes: &[u8]) -> u64 {
        let mut hash = 0xcbf29ce484222325_u64;
        for &b in bytes {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x100000001b3);
        }
        hash
    }

    fn solid(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
        let mut src = vec![0u8; (w * h * 4) as usize];
        for px in src.chunks_exact_mut(4) {
            px.copy_from_slice(&rgba);
        }
        src
    }

    #[test]
    fn cover_bake_tracks_source_resolution() {
        let mut src = vec![0u8; 200 * 100 * 4];
        for px in src.chunks_exact_mut(4) {
            px.copy_from_slice(&[255, 0, 0, 255]);
        }
        let poly = rect_poly(0.0, 0.0, 50.0, 50.0);
        let baked = rasterize_comic_panel_image(
            &src,
            200,
            100,
            &poly,
            (25.0, 25.0),
            0.0,
            (0.0, 0.0),
            1.0,
            4096.0,
            0.0,
        )
        .expect("bake");
        assert!(baked.width >= 90 && baked.width <= 110);
        assert!(baked.height >= 90 && baked.height <= 110);
        let mid = (((baked.height / 2) * baked.width + baked.width / 2) * 4) as usize;
        assert_eq!(&baked.rgba[mid..mid + 4], &[255, 0, 0, 255]);
    }

    #[test]
    fn rounded_mask_clears_sharp_corner() {
        let mut src = vec![0u8; 64 * 64 * 4];
        for px in src.chunks_exact_mut(4) {
            px.copy_from_slice(&[0, 255, 0, 255]);
        }
        let poly = rect_poly(0.0, 0.0, 64.0, 64.0);
        let baked = rasterize_comic_panel_image(
            &src,
            64,
            64,
            &poly,
            (32.0, 32.0),
            0.0,
            (0.0, 0.0),
            1.0,
            4096.0,
            16.0,
        )
        .expect("bake");
        // Outside the filleted corner stays transparent; centre stays opaque.
        assert_eq!(baked.rgba[3], 0);
        let mid = (((baked.height / 2) * baked.width + baked.width / 2) * 4) as usize;
        assert_eq!(baked.rgba[mid + 3], 255);
        // AA fringe appears somewhere along the rounded edge.
        let mut found_partial = false;
        for px in baked.rgba.chunks_exact(4) {
            if (1..255).contains(&px[3]) {
                found_partial = true;
                break;
            }
        }
        assert!(
            found_partial,
            "expected anti-aliased fringe on rounded edge"
        );
    }

    #[test]
    fn rotated_panel_bake_transforms_aabb_and_masks_correctly() {
        let mut src = vec![0u8; 80 * 80 * 4];
        for px in src.chunks_exact_mut(4) {
            px.copy_from_slice(&[10, 20, 200, 255]);
        }
        // Horizontal strip along top of a 100x100 grid, rotated 90 deg CW -> right vertical strip.
        let poly = rect_poly(0.0, 0.0, 100.0, 20.0);
        let baked = rasterize_comic_panel_image(
            &src,
            80,
            80,
            &poly,
            (50.0, 50.0),
            std::f32::consts::FRAC_PI_2,
            (0.0, 0.0),
            1.0,
            4096.0,
            0.0,
        )
        .expect("rotated bake");
        let (x0, y0, x1, y1) = baked.aabb;
        assert!((x0 - 80.0).abs() < 0.5, "x0={x0}");
        assert!((y0 - 0.0).abs() < 0.5, "y0={y0}");
        assert!((x1 - 100.0).abs() < 0.5, "x1={x1}");
        assert!((y1 - 100.0).abs() < 0.5, "y1={y1}");
        let mid = (((baked.height / 2) * baked.width + baked.width / 2) * 4) as usize;
        assert_eq!(baked.rgba[mid + 3], 255);
    }

    /// Frozen FNV-1a fingerprints of the three Comic fixtures (post-extract baseline).
    /// Re-capture only when an intentional bake change is approved (e.g. R-4 AA).
    #[test]
    fn comic_fixture_rgba_goldens() {
        let cover_src = solid(200, 100, [255, 0, 0, 255]);
        let cover_poly = rect_poly(0.0, 0.0, 50.0, 50.0);
        let cover = rasterize_comic_panel_image(
            &cover_src,
            200,
            100,
            &cover_poly,
            (25.0, 25.0),
            0.0,
            (0.0, 0.0),
            1.0,
            4096.0,
            0.0,
        )
        .expect("cover");

        let rounded_src = solid(64, 64, [0, 255, 0, 255]);
        let rounded_poly = rect_poly(0.0, 0.0, 64.0, 64.0);
        let rounded = rasterize_comic_panel_image(
            &rounded_src,
            64,
            64,
            &rounded_poly,
            (32.0, 32.0),
            0.0,
            (0.0, 0.0),
            1.0,
            4096.0,
            16.0,
        )
        .expect("rounded");

        let rotated_src = solid(80, 80, [10, 20, 200, 255]);
        let rotated_poly = rect_poly(0.0, 0.0, 100.0, 20.0);
        let rotated = rasterize_comic_panel_image(
            &rotated_src,
            80,
            80,
            &rotated_poly,
            (50.0, 50.0),
            std::f32::consts::FRAC_PI_2,
            (0.0, 0.0),
            1.0,
            4096.0,
            0.0,
        )
        .expect("rotated");

        // AA bake: axis-aligned solid panels can match Binary FNV; filleted edges diverge.
        assert_eq!((cover.width, cover.height), (100, 100));
        assert_eq!(fnv1a64(&cover.rgba), 0x907ed5a491f72d05);

        assert_eq!((rounded.width, rounded.height), (64, 64));
        assert_eq!(fnv1a64(&rounded.rgba), 0xbc4098c06b691fe5);

        assert_eq!((rotated.width, rotated.height), (16, 80));
        assert_eq!(fnv1a64(&rotated.rgba), 0xdd6913997d0d5925);
        assert!((rotated.aabb.0 - 80.0).abs() < 0.5);
    }
}
