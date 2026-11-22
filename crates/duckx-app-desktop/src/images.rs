//! Turns stored image bytes into GPU textures and lays out a drop of several files.
//!
//! Decode stays in `duckx-render`. This module only uploads BGRA frames for GPUI
//! and bakes a clockwise screen rotation into a texture when the object is turned.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use duckx_core::{AssetId, Document};
use duckx_render::{DecodeCache, DecodedImage};
use gpui::{RenderImage, Window};
use image::{Frame as ImageFrame, ImageBuffer, Rgba};
use smallvec::SmallVec;

const SPIN_LIMIT: usize = 16;
/// Longest edge of a rotated upload. The unrotated frame keeps the decoded size.
const SPIN_EDGE: u32 = 1024;

pub struct ImageGallery {
    decode: DecodeCache,
    gpu: HashMap<AssetId, Arc<RenderImage>>,
    spun: HashMap<(AssetId, i32), Arc<RenderImage>>,
    spin_order: Vec<(AssetId, i32)>,
}

impl ImageGallery {
    pub fn new() -> Self {
        Self {
            decode: DecodeCache::new(),
            gpu: HashMap::new(),
            spun: HashMap::new(),
            spin_order: Vec::new(),
        }
    }

    /// Starts missing decodes and uploads finished ones. Returns true while a
    /// decode thread is still running.
    pub fn sync(&mut self, window: &mut Window, document: &Document) -> bool {
        self.decode.poll();
        let live: HashSet<AssetId> = document
            .iter_objects()
            .filter_map(|(_, object)| document.payload(object.payload())?.asset_id())
            .collect();
        self.drop_stale(window, &live);
        for id in live {
            let Some(bytes) = document.asset_bytes(id) else {
                continue;
            };
            self.decode.request(id, bytes);
            if self.gpu.contains_key(&id) {
                continue;
            }
            if let Some(decoded) = self.decode.get(id)
                && let Some(image) = upload_rgba(decoded.width, decoded.height, &decoded.rgba)
            {
                self.gpu.insert(id, image);
            }
        }
        self.decode.pending()
    }

    /// Texture for `rotation_degrees` (clockwise, screen space). Zero uses the
    /// full decode. Other angles reuse a baked frame keyed by whole degrees.
    pub fn frame(
        &mut self,
        window: &mut Window,
        asset: AssetId,
        rotation_degrees: f32,
    ) -> Option<Arc<RenderImage>> {
        let bucket = rotation_bucket(rotation_degrees);
        if bucket == 0 {
            return self.gpu.get(&asset).cloned();
        }
        let key = (asset, bucket);
        if let Some(image) = self.spun.get(&key) {
            return Some(Arc::clone(image));
        }
        let decoded = self.decode.get(asset)?.clone();
        let image = spun_frame(&decoded, bucket)?;
        self.remember_spin(window, key, Arc::clone(&image));
        Some(image)
    }

    fn drop_stale(&mut self, window: &mut Window, live: &HashSet<AssetId>) {
        let stale: Vec<AssetId> = self
            .gpu
            .keys()
            .copied()
            .filter(|id| !live.contains(id))
            .collect();
        for id in stale {
            if let Some(image) = self.gpu.remove(&id) {
                let _ = window.drop_image(image);
            }
            let spun_keys: Vec<(AssetId, i32)> = self
                .spun
                .keys()
                .copied()
                .filter(|(asset, _)| *asset == id)
                .collect();
            for key in spun_keys {
                if let Some(image) = self.spun.remove(&key) {
                    let _ = window.drop_image(image);
                }
                self.spin_order.retain(|stored| *stored != key);
            }
        }
    }

    fn remember_spin(&mut self, window: &mut Window, key: (AssetId, i32), image: Arc<RenderImage>) {
        while self.spin_order.len() >= SPIN_LIMIT {
            let old = self.spin_order.remove(0);
            if let Some(image) = self.spun.remove(&old) {
                let _ = window.drop_image(image);
            }
        }
        self.spin_order.push(key);
        self.spun.insert(key, image);
    }
}

impl Default for ImageGallery {
    fn default() -> Self {
        Self::new()
    }
}

pub fn is_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico"
            )
        })
}

pub fn image_label(path: &Path) -> String {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .map(str::trim)
        .filter(|stem| !stem.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| "Image".to_string())
}

/// Top-left offsets that center the group on the anchor. Rows wrap at `row_limit`.
pub fn image_origins(sizes: &[(f32, f32)], gap: f32, row_limit: f32) -> Vec<(f32, f32)> {
    if sizes.is_empty() {
        return Vec::new();
    }
    let mut rows: Vec<Vec<usize>> = vec![Vec::new()];
    let mut row_width = 0.0;
    for (index, (width, _)) in sizes.iter().enumerate() {
        let width = width.max(1.0);
        let empty = rows.last().is_some_and(Vec::is_empty);
        let next = if empty {
            width
        } else {
            row_width + gap + width
        };
        if !empty && next > row_limit.max(width) {
            rows.push(vec![index]);
            row_width = width;
        } else {
            rows.last_mut().expect("a row exists").push(index);
            row_width = next;
        }
    }

    let mut row_widths = Vec::with_capacity(rows.len());
    let mut row_heights = Vec::with_capacity(rows.len());
    for row in &rows {
        let mut width = 0.0_f32;
        let mut height = 0.0_f32;
        for (slot, index) in row.iter().enumerate() {
            let (item_w, item_h) = sizes[*index];
            width += item_w.max(1.0);
            if slot + 1 != row.len() {
                width += gap;
            }
            height = height.max(item_h.max(1.0));
        }
        row_widths.push(width);
        row_heights.push(height);
    }
    let total_height = row_heights.iter().sum::<f32>() + gap * rows.len().saturating_sub(1) as f32;
    let mut y = -total_height * 0.5;
    let mut origins = vec![(0.0, 0.0); sizes.len()];
    for (row_index, row) in rows.iter().enumerate() {
        let mut x = -row_widths[row_index] * 0.5;
        let row_height = row_heights[row_index];
        for index in row {
            let (item_w, item_h) = sizes[*index];
            origins[*index] = (x, y + (row_height - item_h.max(1.0)) * 0.5);
            x += item_w.max(1.0) + gap;
        }
        y += row_height + gap;
    }
    origins
}

fn rotation_bucket(degrees: f32) -> i32 {
    if !degrees.is_finite() {
        return 0;
    }
    let mut bucket = degrees.rem_euclid(360.0).round() as i32;
    if bucket >= 360 {
        bucket = 0;
    }
    bucket
}

fn spun_frame(decoded: &DecodedImage, degrees: i32) -> Option<Arc<RenderImage>> {
    let (width, height, rgba) =
        fit_edge_rgba(&decoded.rgba, decoded.width, decoded.height, SPIN_EDGE);
    let (width, height, rgba) = rotate_rgba(&rgba, width, height, degrees as f32);
    upload_rgba(width, height, &rgba)
}

fn fit_edge_rgba(rgba: &[u8], width: u32, height: u32, max_edge: u32) -> (u32, u32, Vec<u8>) {
    let edge = width.max(height);
    if edge <= max_edge || width == 0 || height == 0 {
        return (width, height, rgba.to_vec());
    }
    let scale = max_edge as f32 / edge as f32;
    let next_w = ((width as f32) * scale).round().max(1.0) as u32;
    let next_h = ((height as f32) * scale).round().max(1.0) as u32;
    let mut out = vec![0u8; (next_w as usize) * (next_h as usize) * 4];
    for y in 0..next_h {
        let sy = ((y as f32 + 0.5) * height as f32 / next_h as f32)
            .floor()
            .clamp(0.0, height.saturating_sub(1) as f32) as u32;
        for x in 0..next_w {
            let sx = ((x as f32 + 0.5) * width as f32 / next_w as f32)
                .floor()
                .clamp(0.0, width.saturating_sub(1) as f32) as u32;
            let src = ((sy * width + sx) * 4) as usize;
            let dst = ((y * next_w + x) * 4) as usize;
            out[dst..dst + 4].copy_from_slice(&rgba[src..src + 4]);
        }
    }
    (next_w, next_h, out)
}

/// Clockwise screen rotation. Samples with the inverse of the selection overlay's matrix.
fn rotate_rgba(src: &[u8], width: u32, height: u32, degrees: f32) -> (u32, u32, Vec<u8>) {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let src_w = width.max(1) as f32;
    let src_h = height.max(1) as f32;
    let out_w = (src_w * cos.abs() + src_h * sin.abs()).ceil().max(1.0) as u32;
    let out_h = (src_w * sin.abs() + src_h * cos.abs()).ceil().max(1.0) as u32;
    let mut dst = vec![0u8; (out_w as usize) * (out_h as usize) * 4];
    let cx = (src_w - 1.0) * 0.5;
    let cy = (src_h - 1.0) * 0.5;
    let ocx = (out_w as f32 - 1.0) * 0.5;
    let ocy = (out_h as f32 - 1.0) * 0.5;
    for y in 0..out_h {
        for x in 0..out_w {
            let dx = x as f32 - ocx;
            let dy = y as f32 - ocy;
            let sx = dx * cos + dy * sin + cx;
            let sy = -dx * sin + dy * cos + cy;
            if sx < -0.5 || sy < -0.5 || sx > src_w - 0.5 || sy > src_h - 0.5 {
                continue;
            }
            let ix = sx.round().clamp(0.0, src_w - 1.0) as u32;
            let iy = sy.round().clamp(0.0, src_h - 1.0) as u32;
            let from = ((iy * width.max(1) + ix) * 4) as usize;
            let to = ((y * out_w + x) * 4) as usize;
            if from + 4 <= src.len() {
                dst[to..to + 4].copy_from_slice(&src[from..from + 4]);
            }
        }
    }
    (out_w, out_h, dst)
}

fn upload_rgba(width: u32, height: u32, rgba: &[u8]) -> Option<Arc<RenderImage>> {
    if width == 0 || height == 0 || rgba.len() != (width as usize) * (height as usize) * 4 {
        return None;
    }
    let mut bgra = Vec::with_capacity(rgba.len());
    for chunk in rgba.chunks_exact(4) {
        bgra.extend_from_slice(&[chunk[2], chunk[1], chunk[0], chunk[3]]);
    }
    let buffer = ImageBuffer::<Rgba<u8>, _>::from_raw(width, height, bgra)?;
    Some(Arc::new(RenderImage::new(
        SmallVec::<[ImageFrame; 1]>::from_elem(ImageFrame::new(buffer), 1),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_image_is_centered_on_the_anchor() {
        let origins = image_origins(&[(100.0, 40.0)], 16.0, 720.0);
        assert_eq!(origins, vec![(-50.0, -20.0)]);
    }

    #[test]
    fn two_images_share_a_centered_row() {
        let origins = image_origins(&[(40.0, 20.0), (20.0, 20.0)], 10.0, 720.0);
        assert!((origins[0].0 - -35.0).abs() < 0.01);
        assert!((origins[1].0 - 15.0).abs() < 0.01);
        assert!((origins[0].1 - -10.0).abs() < 0.01);
    }

    #[test]
    fn a_narrow_row_limit_wraps_onto_a_second_line() {
        let origins = image_origins(&[(30.0, 10.0), (30.0, 10.0)], 4.0, 40.0);
        assert!(origins[1].1 > origins[0].1);
    }

    #[test]
    fn clockwise_quarter_turn_moves_the_top_edge_toward_the_right() {
        // 2×2: top-left red, top-right green.
        let src = [
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ];
        let (_, _, rotated) = rotate_rgba(&src, 2, 2, 90.0);
        let right = &rotated[4..8];
        assert_eq!(right, &[255, 0, 0, 255]);
    }
}
