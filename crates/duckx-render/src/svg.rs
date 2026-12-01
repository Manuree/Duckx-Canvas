//! SVG parsing and `resvg`-backed rasterization for canvas placement and thumbnails.

use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;

/// Maximum accepted SVG payload size (8 MiB).
pub const MAX_SVG_BYTES: usize = 8 * 1024 * 1024;

/// Parsed SVG document tree.
pub type SvgTree = usvg::Tree;

/// Parses raw SVG bytes into a [`usvg::Tree`].
pub fn parse_svg_tree(bytes: &[u8]) -> Result<usvg::Tree, String> {
    if bytes.is_empty() {
        return Err("SVG file is empty".to_string());
    }
    if bytes.len() > MAX_SVG_BYTES {
        return Err(format!(
            "SVG exceeds maximum size of {} MB",
            MAX_SVG_BYTES / (1024 * 1024)
        ));
    }
    let options = usvg::Options::default();
    usvg::Tree::from_data(bytes, &options).map_err(|err| format!("Invalid SVG: {err}"))
}

/// Returns the positive finite intrinsic `(width, height)` declared by `bytes`.
pub fn svg_intrinsic_size(bytes: &[u8]) -> Option<(f32, f32)> {
    let tree = parse_svg_tree(bytes).ok()?;
    let size = tree.size();
    let w = size.width();
    let h = size.height();
    if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 {
        Some((w, h))
    } else {
        None
    }
}

/// Rasterizes a parsed SVG tree into straight BGRA bytes sized to `(box_w, box_h)` and rotated
/// clockwise by `rotation_degrees`, clamped so no output dimension exceeds `max_edge`.
///
/// When `tint` is `Some([r, g, b, a])`, all rendered alpha is tinted to that color.
/// When `tint` is `None`, the SVG's embedded colors are preserved.
pub fn rasterize_svg_bgra(
    tree: &usvg::Tree,
    box_w: f32,
    box_h: f32,
    rotation_degrees: f32,
    tint: Option<[u8; 4]>,
    max_edge: u32,
) -> Option<(u32, u32, Vec<u8>)> {
    if max_edge == 0 || !box_w.is_finite() || !box_h.is_finite() || box_w <= 0.0 || box_h <= 0.0 {
        return None;
    }
    let svg_size = tree.size();
    let vb_w = svg_size.width();
    let vb_h = svg_size.height();
    if !vb_w.is_finite() || !vb_h.is_finite() || vb_w <= 0.0 || vb_h <= 0.0 {
        return None;
    }

    let max_f = max_edge as f32;
    let long = box_w.max(box_h);
    let clamp_scale = if long > max_f { max_f / long } else { 1.0 };
    let rw_f = (box_w * clamp_scale).max(1.0);
    let rh_f = (box_h * clamp_scale).max(1.0);

    let rot = if rotation_degrees.is_finite() {
        rotation_degrees
    } else {
        0.0
    };

    let (out_w, out_h, transform) = if rot.abs() < 0.05 {
        let out_w = rw_f.round().clamp(1.0, max_f) as u32;
        let out_h = rh_f.round().clamp(1.0, max_f) as u32;
        let sx = out_w as f32 / vb_w;
        let sy = out_h as f32 / vb_h;
        (out_w, out_h, Transform::from_scale(sx, sy))
    } else {
        let (raw_sin, raw_cos) = rot.to_radians().sin_cos();
        let snap_trig = |v: f32| -> f32 {
            let a = v.abs();
            if a < 1e-6 {
                0.0
            } else if (a - 1.0).abs() < 1e-6 {
                1.0
            } else {
                a
            }
        };
        let abs_sin = snap_trig(raw_sin);
        let abs_cos = snap_trig(raw_cos);
        let raw_out_w = (rw_f * abs_cos + rh_f * abs_sin).ceil().max(1.0);
        let raw_out_h = (rw_f * abs_sin + rh_f * abs_cos).ceil().max(1.0);
        let out_long = raw_out_w.max(raw_out_h);
        let rot_fit = if out_long > max_f {
            max_f / out_long
        } else {
            1.0
        };
        let adj_rw = (rw_f * rot_fit).max(1.0);
        let adj_rh = (rh_f * rot_fit).max(1.0);
        let out_w = (raw_out_w * rot_fit).round().clamp(1.0, max_f) as u32;
        let out_h = (raw_out_h * rot_fit).round().clamp(1.0, max_f) as u32;
        let transform = Transform::from_scale(adj_rw / vb_w, adj_rh / vb_h)
            .post_translate(-adj_rw * 0.5, -adj_rh * 0.5)
            .post_rotate(rot)
            .post_translate(out_w as f32 * 0.5, out_h as f32 * 0.5);
        (out_w, out_h, transform)
    };

    let mut pixmap = Pixmap::new(out_w, out_h)?;
    resvg::render(tree, transform, &mut pixmap.as_mut());
    let bgra = premul_rgba_to_straight_bgra(pixmap.data(), tint);
    Some((out_w, out_h, bgra))
}

/// Rasterizes raw SVG bytes into an aspect-preserving `edge × edge` square thumbnail in straight BGRA.
pub fn rasterize_svg_thumbnail_bgra(
    bytes: &[u8],
    edge: u32,
    tint: Option<[u8; 4]>,
) -> Option<(u32, u32, Vec<u8>)> {
    if edge == 0 {
        return None;
    }
    let tree = parse_svg_tree(bytes).ok()?;
    let svg_size = tree.size();
    let vb_w = svg_size.width();
    let vb_h = svg_size.height();
    if !vb_w.is_finite() || !vb_h.is_finite() || vb_w <= 0.0 || vb_h <= 0.0 {
        return None;
    }

    let edge_f = edge as f32;
    let scale = (edge_f / vb_w).min(edge_f / vb_h);
    let draw_w = vb_w * scale;
    let draw_h = vb_h * scale;
    let offset_x = (edge_f - draw_w) * 0.5;
    let offset_y = (edge_f - draw_h) * 0.5;

    let mut pixmap = Pixmap::new(edge, edge)?;
    let transform = Transform::from_scale(scale, scale).post_translate(offset_x, offset_y);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    let bgra = premul_rgba_to_straight_bgra(pixmap.data(), tint);
    Some((edge, edge, bgra))
}

fn premul_rgba_to_straight_bgra(premul: &[u8], tint: Option<[u8; 4]>) -> Vec<u8> {
    let mut bgra = Vec::with_capacity(premul.len());
    match tint {
        Some([tr, tg, tb, ta]) => {
            let ta16 = ta as u16;
            for px in premul.chunks_exact(4) {
                let a = px[3];
                if a == 0 || ta == 0 {
                    bgra.extend_from_slice(&[0, 0, 0, 0]);
                } else {
                    let out_a = ((a as u16 * ta16 + 127) / 255) as u8;
                    bgra.extend_from_slice(&[tb, tg, tr, out_a]);
                }
            }
        }
        None => {
            for px in premul.chunks_exact(4) {
                let [r, g, b, a] = [px[0], px[1], px[2], px[3]];
                if a == 0 {
                    bgra.extend_from_slice(&[0, 0, 0, 0]);
                } else if a == 255 {
                    bgra.extend_from_slice(&[b, g, r, 255]);
                } else {
                    let a16 = a as u16;
                    let half = a16 / 2;
                    let ur = (((r as u16 * 255) + half) / a16).min(255) as u8;
                    let ug = (((g as u16 * 255) + half) / a16).min(255) as u8;
                    let ub = (((b as u16 * 255) + half) / a16).min(255) as u8;
                    bgra.extend_from_slice(&[ub, ug, ur, a]);
                }
            }
        }
    }
    bgra
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intrinsic_size_reads_viewbox_and_explicit_dimensions() {
        let vb_svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 24"><rect width="48" height="24"/></svg>"#;
        assert_eq!(svg_intrinsic_size(vb_svg), Some((48.0, 24.0)));

        let wh_svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><rect width="120" height="60"/></svg>"#;
        assert_eq!(svg_intrinsic_size(wh_svg), Some((120.0, 60.0)));

        assert!(svg_intrinsic_size(b"").is_none());
        assert!(svg_intrinsic_size(b"<not-svg").is_none());
    }

    #[test]
    fn rasterize_preserves_original_colors_when_tint_is_none() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 4 4"><rect width="4" height="4" fill="#ff2211"/></svg>"##;
        let tree = parse_svg_tree(svg).unwrap();
        let (w, h, bgra) = rasterize_svg_bgra(&tree, 16.0, 16.0, 0.0, None, 256).unwrap();
        assert_eq!((w, h), (16, 16));
        // Straight BGRA: [B=0x11, G=0x22, R=0xff, A=0xff]
        assert_eq!(&bgra[0..4], &[0x11, 0x22, 0xff, 0xff]);
    }

    #[test]
    fn rasterize_applies_tint_including_current_color_and_alpha() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8" fill="currentColor"><rect width="8" height="8"/></svg>"#;
        let tree = parse_svg_tree(svg).unwrap();
        let (w, h, bgra) =
            rasterize_svg_bgra(&tree, 16.0, 16.0, 0.0, Some([10, 80, 200, 128]), 256).unwrap();
        assert_eq!((w, h), (16, 16));
        assert_eq!(&bgra[0..4], &[200, 80, 10, 128]);
    }

    #[test]
    fn rasterize_rotation_expands_bounds_for_45_and_90_degrees() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 20"><rect width="40" height="20" fill="#00ff00"/></svg>"##;
        let tree = parse_svg_tree(svg).unwrap();

        let (w45, h45, bgra45) = rasterize_svg_bgra(&tree, 40.0, 20.0, 45.0, None, 256).unwrap();
        assert!(w45 > 40 && h45 > 20);
        // Top-left corner of rotated box should be transparent, center should be green.
        assert_eq!(bgra45[3], 0);
        let center_idx = ((h45 as usize / 2) * w45 as usize + (w45 as usize / 2)) * 4;
        assert_eq!(&bgra45[center_idx..center_idx + 4], &[0, 255, 0, 255]);

        let (w90, h90, _) = rasterize_svg_bgra(&tree, 40.0, 20.0, 90.0, None, 256).unwrap();
        assert_eq!((w90, h90), (20, 40));
    }

    #[test]
    fn thumbnail_fits_non_square_svg_inside_square_with_transparent_margins() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 16"><rect width="64" height="16" fill="#0088ff"/></svg>"##;
        let (w, h, bgra) = rasterize_svg_thumbnail_bgra(svg, 64, None).unwrap();
        assert_eq!((w, h), (64, 64));
        // Top row should be transparent margin, middle row should be colored.
        assert_eq!(bgra[3], 0);
        let mid_idx = (32 * 64 + 32) * 4;
        assert_eq!(&bgra[mid_idx..mid_idx + 4], &[0xff, 0x88, 0x00, 0xff]);
    }
}
