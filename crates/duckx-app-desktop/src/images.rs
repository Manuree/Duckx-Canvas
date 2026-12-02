//! Turns stored image bytes into GPU textures using a frame-budgeted upload queue.
//!
//! Decode and RGBA->BGRA swizzle run on the bounded worker pool inside
//! `duckx-render::DecodeCache`. This module prioritizes visible assets and
//! uploads a bounded number of textures per frame so large drops stay responsive.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::Arc;

use duckx_core::{AssetId, Document, ObjectId, Payload, inset_poly};
use duckx_render::{DecodeCache, DecodeState, DecodedImage, rasterize_comic_panel_image};
use gpui::{RenderImage, Window};
use image::{Frame as ImageFrame, ImageBuffer, Rgba};
use smallvec::SmallVec;

const SPIN_LIMIT: usize = 16;
/// Longest edge of a rotated upload. The unrotated frame keeps the decoded size.
const SPIN_EDGE: u32 = 1024;
/// Maximum newly-decoded textures uploaded to GPUI per render frame.
const MAX_UPLOADS_PER_FRAME: usize = 3;
/// Maximum comic panel rasterizations baked per render frame.
const MAX_COMIC_PANELS_PER_FRAME: usize = 2;

pub type BakedPanelImage = (Arc<RenderImage>, (f32, f32, f32, f32));

#[derive(Clone)]
struct ComicPanelPaint {
    texture: Arc<RenderImage>,
    aabb: (f32, f32, f32, f32),
    fingerprint: u64,
}

pub struct ImageGallery {
    decode: DecodeCache,
    gpu: HashMap<AssetId, Arc<RenderImage>>,
    spun: HashMap<(AssetId, i32), Arc<RenderImage>>,
    spin_order: Vec<(AssetId, i32)>,
    comic_panels: HashMap<(ObjectId, u32), ComicPanelPaint>,
}

impl ImageGallery {
    pub fn new() -> Self {
        Self {
            decode: DecodeCache::new(),
            gpu: HashMap::new(),
            spun: HashMap::new(),
            spin_order: Vec::new(),
            comic_panels: HashMap::new(),
        }
    }

    pub fn decoded(&self, asset: AssetId) -> Option<&DecodedImage> {
        self.decode.get(asset)
    }

    pub fn is_uploaded(&self, asset: AssetId) -> bool {
        self.gpu.contains_key(&asset)
    }

    pub fn uploaded(&self, asset: AssetId) -> Option<Arc<RenderImage>> {
        self.gpu.get(&asset).cloned()
    }

    /// Returns `Some(progress)` while an image is queued, decoding, or waiting for GPU upload,
    /// or `None` when its GPU texture is uploaded or decoding permanently failed.
    pub fn asset_loading_progress(&self, asset: AssetId) -> Option<Option<f32>> {
        if self.gpu.contains_key(&asset) {
            return None;
        }
        match self.decode.state(asset) {
            None | Some(DecodeState::Queued) => Some(Some(0.12)),
            Some(DecodeState::Decoding) => Some(None),
            Some(DecodeState::Ready) => Some(Some(0.9)),
            Some(DecodeState::Failed) => None,
        }
    }

    /// Cancels every queued or running decode job and returns their [`AssetId`]s.
    pub fn cancel_pending_decodes(&mut self) -> Vec<AssetId> {
        self.decode.cancel_all_pending()
    }

    /// Starts missing decodes (prioritizing `visible_assets`) and uploads up to
    /// `MAX_UPLOADS_PER_FRAME` ready textures using pre-swizzled BGRA buffers.
    ///
    /// Returns `true` while decode threads or pending GPU uploads remain.
    pub fn sync(
        &mut self,
        window: &mut Window,
        document: &Document,
        visible_assets: &HashSet<AssetId>,
    ) -> bool {
        self.decode.poll();
        let mut live: HashSet<AssetId> = HashSet::new();
        for (_, object) in document.iter_objects() {
            if let Some(payload) = document.payload(object.payload())
                && !matches!(payload, Payload::Svg(_))
            {
                payload.for_each_asset(&mut |asset| {
                    live.insert(asset);
                });
            }
        }
        self.drop_stale(window, &live);

        // Request visible assets with priority first, then remaining offscreen assets.
        let mut ordered_live: Vec<AssetId> = Vec::with_capacity(live.len());
        for &id in &live {
            if visible_assets.contains(&id) {
                ordered_live.push(id);
            }
        }
        for &id in &live {
            if !visible_assets.contains(&id) {
                ordered_live.push(id);
            }
        }

        for &id in &ordered_live {
            let Some(bytes) = document.asset_bytes(id) else {
                continue;
            };
            if visible_assets.contains(&id) {
                self.decode.request_priority(id, bytes);
            } else {
                self.decode.request(id, bytes);
            }
        }
        self.decode.prioritize(visible_assets);

        // Frame-budgeted GPU upload (visible assets first).
        let mut uploads_left = MAX_UPLOADS_PER_FRAME;
        let mut pending_upload = false;
        for &id in &ordered_live {
            if self.gpu.contains_key(&id) || self.decode.state(id) != Some(DecodeState::Ready) {
                continue;
            }
            if uploads_left == 0 {
                pending_upload = true;
                break;
            }
            let image = if let Some((w, h, bgra)) = self.decode.take_bgra(id) {
                upload_bgra(w, h, bgra)
            } else if let Some(decoded) = self.decode.get(id) {
                upload_rgba(decoded.width, decoded.height, &decoded.rgba)
            } else {
                None
            };
            if let Some(image) = image {
                self.gpu.insert(id, image);
                uploads_left -= 1;
            }
        }

        self.decode.pending() || pending_upload
    }

    /// Rebuilds baked cover-fitted polygon-masked textures for Comic Grid panels whose
    /// geometry, rotation, image, or crop changed (capped per frame to avoid UI hitches).
    pub fn sync_comic_panels(
        &mut self,
        window: &mut Window,
        document: &Document,
        skip_rebuild: bool,
        preview_leaf: Option<(ObjectId, u32)>,
    ) -> bool {
        if skip_rebuild {
            return false;
        }
        let mut live_keys = HashSet::new();
        let mut jobs = Vec::new();
        for (id, object) in document.iter_objects() {
            let Some(Payload::ComicGrid(grid)) = document.payload(object.payload()) else {
                continue;
            };
            let half_stroke = (grid.border_width * 0.5).max(0.0);
            let rotation = object.transform().rotation;
            let grid_center = (grid.width * 0.5, grid.height * 0.5);
            let eval = grid.evaluate();
            for leaf in eval.leaves {
                let Some(asset) = leaf.image_asset else {
                    continue;
                };
                let poly = inset_poly(&leaf.polygon, half_stroke);
                if poly.len() < 3 {
                    continue;
                }
                let key = (id, leaf.node_id);
                live_keys.insert(key);
                let preview = preview_leaf == Some(key);
                let radius = grid.corner_radius.max(0.0);
                let fp = comic_panel_fingerprint(
                    asset,
                    &poly,
                    grid.gap,
                    grid.border_width,
                    radius,
                    grid.width,
                    grid.height,
                    rotation,
                    leaf.content_offset,
                    leaf.content_scale,
                    preview,
                );
                if self
                    .comic_panels
                    .get(&key)
                    .is_some_and(|entry| entry.fingerprint == fp)
                {
                    continue;
                }
                jobs.push((
                    key,
                    asset,
                    poly,
                    grid_center,
                    rotation,
                    leaf.content_offset,
                    leaf.content_scale,
                    radius,
                    preview,
                    fp,
                ));
            }
        }

        let mut built = 0usize;
        let mut has_remaining = false;
        for (key, asset, poly, grid_center, rotation, offset, scale, radius, preview, fp) in jobs {
            let Some(decoded) = self.decode.get(asset) else {
                continue;
            };
            if !preview && built >= MAX_COMIC_PANELS_PER_FRAME {
                has_remaining = true;
                continue;
            }
            let max_dim = if preview { 768.0 } else { 4096.0 };
            let Some(baked) = rasterize_comic_panel_image(
                &decoded.rgba,
                decoded.width,
                decoded.height,
                &poly,
                grid_center,
                rotation,
                offset,
                scale,
                max_dim,
                radius,
            ) else {
                continue;
            };
            let Some(texture) = upload_rgba(baked.width, baked.height, &baked.rgba) else {
                continue;
            };
            built += 1;
            if let Some(old) = self.comic_panels.insert(
                key,
                ComicPanelPaint {
                    texture,
                    aabb: baked.aabb,
                    fingerprint: fp,
                },
            ) {
                let _ = window.drop_image(old.texture);
            }
        }

        let stale: Vec<(ObjectId, u32)> = self
            .comic_panels
            .keys()
            .copied()
            .filter(|k| !live_keys.contains(k))
            .collect();
        for key in stale {
            if let Some(old) = self.comic_panels.remove(&key) {
                let _ = window.drop_image(old.texture);
            }
        }
        has_remaining
    }

    pub fn comic_panel_map(&self) -> HashMap<(ObjectId, u32), BakedPanelImage> {
        self.comic_panels
            .iter()
            .map(|(&key, entry)| (key, (Arc::clone(&entry.texture), entry.aabb)))
            .collect()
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
        self.decode.retain_live(live);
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
                "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" | "tif" | "tiff" | "exr"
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

pub(crate) fn upload_bgra(width: u32, height: u32, bgra: Vec<u8>) -> Option<Arc<RenderImage>> {
    if width == 0 || height == 0 || bgra.len() != (width as usize) * (height as usize) * 4 {
        return None;
    }
    let buffer = ImageBuffer::<Rgba<u8>, _>::from_raw(width, height, bgra)?;
    Some(Arc::new(RenderImage::new(
        SmallVec::<[ImageFrame; 1]>::from_elem(ImageFrame::new(buffer), 1),
    )))
}

fn upload_rgba(width: u32, height: u32, rgba: &[u8]) -> Option<Arc<RenderImage>> {
    if width == 0 || height == 0 || rgba.len() != (width as usize) * (height as usize) * 4 {
        return None;
    }
    let mut bgra = Vec::with_capacity(rgba.len());
    for chunk in rgba.chunks_exact(4) {
        bgra.extend_from_slice(&[chunk[2], chunk[1], chunk[0], chunk[3]]);
    }
    upload_bgra(width, height, bgra)
}

#[allow(clippy::too_many_arguments)]
fn comic_panel_fingerprint(
    asset: AssetId,
    poly: &[(f32, f32)],
    gap: f32,
    border: f32,
    radius: f32,
    grid_w: f32,
    grid_h: f32,
    rotation_rad: f32,
    content_offset: (f32, f32),
    content_scale: f32,
    preview: bool,
) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    1_u64.hash(&mut hasher);
    asset.as_bytes().hash(&mut hasher);
    preview.hash(&mut hasher);
    ((gap * 10.0).round() as i32).hash(&mut hasher);
    ((border * 10.0).round() as i32).hash(&mut hasher);
    ((radius * 10.0).round() as i32).hash(&mut hasher);
    ((grid_w * 10.0).round() as i32).hash(&mut hasher);
    ((grid_h * 10.0).round() as i32).hash(&mut hasher);
    ((rotation_rad.to_degrees().rem_euclid(360.0) * 2.0).round() as i32).hash(&mut hasher);
    ((content_offset.0 * 10.0).round() as i32).hash(&mut hasher);
    ((content_offset.1 * 10.0).round() as i32).hash(&mut hasher);
    ((content_scale * 100.0).round() as i32).hash(&mut hasher);
    for &(x, y) in poly {
        ((x * 10.0).round() as i32).hash(&mut hasher);
        ((y * 10.0).round() as i32).hash(&mut hasher);
    }
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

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
