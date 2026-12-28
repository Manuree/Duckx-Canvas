//! Generation-keyed GPU texture cache for `VectorPath` objects that use gradient fills or strokes.
//!
//! Solid paths continue to paint directly via GPUI's native vector path pipeline. Paths with
//! `Linear`, `Radial`, `Conic`, `Diamond`, or `Freeform` gradients paint through
//! `duckx_render::rasterize_path_bgra` (`tiny-skia`) so canvas output matches SVG import/export
//! and PNG rasterization pixel-for-pixel.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use duckx_core::{Aabb, Document, ObjectId, Payload, Rgba, Transform2D, Vec2, VectorPath, Viewport};
use duckx_render::{path_visual_bounds, rasterize_path_bgra};
use gpui::{RenderImage, Window};

use crate::custom_svg::{rgba_to_u8, touch_lru};
use crate::images::upload_bgra;

const CANVAS_MAX_GRAD_EDGE: u32 = 2048;
const VIEWPORT_CROP_THRESHOLD_PX: f32 = 1536.0;
const GRAD_TEXTURE_LRU_CAP: usize = 96;
const MAX_GRAD_RASTERS_PER_FRAME: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct GradientPathTextureKey {
    id: ObjectId,
    generation: u64,
    scale_q: (i32, i32),
    rot_deci_deg: i16,
    res_bucket: u32,
    crop_q: Option<[i32; 4]>,
    fallback_rgba: Option<[u8; 4]>,
}

#[derive(Clone, Debug)]
struct GradientPathFrame {
    texture: Arc<RenderImage>,
    /// Bounds relative to `transform.translation` so pure moves hit the cache.
    rel_aabb: Aabb,
}

#[derive(Debug, Default)]
pub struct GradientPathCanvasCache {
    textures: HashMap<GradientPathTextureKey, GradientPathFrame>,
    lru: VecDeque<GradientPathTextureKey>,
    pending_drops: Vec<Arc<RenderImage>>,
    rasters_this_frame: usize,
    has_deferred: bool,
    defer_upgrade: bool,
    #[cfg(test)]
    raster_count: usize,
}

impl GradientPathCanvasCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn begin_frame(&mut self, defer_upgrade: bool) {
        self.rasters_this_frame = 0;
        self.has_deferred = false;
        self.defer_upgrade = defer_upgrade;
    }

    pub fn has_deferred(&self) -> bool {
        self.has_deferred
    }

    pub fn flush_drops(&mut self, window: &mut Window) {
        for tex in self.pending_drops.drain(..) {
            let _ = window.drop_image(tex);
        }
    }

    pub fn clear(&mut self) {
        for (_, frame) in self.textures.drain() {
            self.pending_drops.push(frame.texture);
        }
        self.lru.clear();
    }

    pub fn retain_live(&mut self, window: &mut Window, document: &Document) {
        self.flush_drops(window);
        let stale: Vec<GradientPathTextureKey> = self
            .textures
            .keys()
            .copied()
            .filter(|k| {
                let Some(obj) = document.object(k.id) else {
                    return true;
                };
                if obj.generation() != k.generation {
                    return true;
                }
                !matches!(
                    document.payload_ref(obj.payload()),
                    Some(Payload::Path(p)) if p.has_gradient()
                )
            })
            .collect();
        for key in stale {
            if let Some(frame) = self.textures.remove(&key) {
                let _ = window.drop_image(frame.texture);
            }
            self.lru.retain(|k| *k != key);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn frame(
        &mut self,
        id: ObjectId,
        generation: u64,
        path: &VectorPath,
        transform: Transform2D,
        fallback_fill: Rgba,
        viewport: Viewport,
        scale_factor: f32,
    ) -> Option<(Arc<RenderImage>, Aabb)> {
        let zoom = viewport.zoom().max(1e-4);
        let dpi = if scale_factor.is_finite() {
            scale_factor.clamp(1.0, 4.0)
        } else {
            1.0
        };

        let rel_transform = Transform2D {
            translation: Vec2::ZERO,
            ..transform
        };
        let mut full_rel = path_visual_bounds(rel_transform, path);
        let aa_pad = (1.0 / zoom).clamp(0.5, 2.0);
        full_rel = expand_aabb(full_rel, aa_pad);
        if full_rel.width() <= 1e-4 || full_rel.height() <= 1e-4 {
            return None;
        }

        let full_px_w = full_rel.width() * zoom * dpi;
        let full_px_h = full_rel.height() * zoom * dpi;
        let full_px_long = full_px_w.max(full_px_h);

        let (target_rel, crop_q, res_bucket) = if full_px_long <= VIEWPORT_CROP_THRESHOLD_PX {
            (
                full_rel,
                None,
                quantize_grad_res_bucket(full_px_long, CANVAS_MAX_GRAD_EDGE),
            )
        } else {
            let screen = viewport.screen_size();
            let tl_w = viewport.screen_to_world(Vec2::ZERO);
            let br_w = viewport.screen_to_world(screen);
            let vp_tl = Vec2::new(
                tl_w.x - transform.translation.x,
                tl_w.y - transform.translation.y,
            );
            let vp_br = Vec2::new(
                br_w.x - transform.translation.x,
                br_w.y - transform.translation.y,
            );
            let vp_min_x = vp_tl.x.min(vp_br.x);
            let vp_min_y = vp_tl.y.min(vp_br.y);
            let vp_max_x = vp_tl.x.max(vp_br.x);
            let vp_max_y = vp_tl.y.max(vp_br.y);
            let vp_span = (vp_max_x - vp_min_x).max(vp_max_y - vp_min_y).max(1.0);
            let step = (vp_span * 0.25).max(1.0);

            let c_min_x = ((vp_min_x - step) / step).floor();
            let c_min_y = ((vp_min_y - step) / step).floor();
            let c_max_x = ((vp_max_x + step) / step).ceil();
            let c_max_y = ((vp_max_y + step) / step).ceil();

            let q_bounds = Aabb {
                min: Vec2::new(c_min_x * step, c_min_y * step),
                max: Vec2::new(c_max_x * step, c_max_y * step),
            };
            let clipped = intersect_aabb(full_rel, q_bounds);
            if clipped.width() <= 1e-4 || clipped.height() <= 1e-4 {
                return None;
            }
            let clipped_px_long = (clipped.width() * zoom * dpi).max(clipped.height() * zoom * dpi);
            let step_key = (step * 10.0).round().clamp(1.0, i32::MAX as f32) as i32;
            let crop_key = [
                (clipped.min.x / step).floor().clamp(-100_000.0, 100_000.0) as i32,
                (clipped.min.y / step).floor().clamp(-100_000.0, 100_000.0) as i32,
                (clipped.max.x / step).ceil().clamp(-100_000.0, 100_000.0) as i32,
                step_key,
            ];
            (
                clipped,
                Some(crop_key),
                quantize_grad_res_bucket(clipped_px_long, CANVAS_MAX_GRAD_EDGE),
            )
        };

        let key = GradientPathTextureKey {
            id,
            generation,
            scale_q: (
                (transform.scale.x * 1000.0).round() as i32,
                (transform.scale.y * 1000.0).round() as i32,
            ),
            rot_deci_deg: quantize_deci_deg(transform.rotation.to_degrees()),
            res_bucket,
            crop_q,
            fallback_rgba: path.fill.is_none().then(|| rgba_to_u8(fallback_fill)),
        };

        if let Some(frame) = self.textures.get(&key) {
            let out = (
                Arc::clone(&frame.texture),
                shift_aabb(frame.rel_aabb, transform.translation),
            );
            touch_lru(&mut self.lru, key);
            return Some(out);
        }

        if let Some((fb_key, fb_frame)) = self.fallback_frame(&key)
            && (self.defer_upgrade || self.rasters_this_frame >= MAX_GRAD_RASTERS_PER_FRAME)
        {
            self.has_deferred = true;
            touch_lru(&mut self.lru, fb_key);
            return Some((
                fb_frame.texture,
                shift_aabb(fb_frame.rel_aabb, transform.translation),
            ));
        }

        let (pw, ph) = target_pixel_size(target_rel, res_bucket, CANVAS_MAX_GRAD_EDGE);
        let bgra = rasterize_path_bgra(path, rel_transform, fallback_fill, target_rel, pw, ph)?;
        let texture = upload_bgra(pw, ph, bgra)?;
        self.rasters_this_frame += 1;
        #[cfg(test)]
        {
            self.raster_count += 1;
        }
        let frame = GradientPathFrame {
            texture: Arc::clone(&texture),
            rel_aabb: target_rel,
        };
        self.textures.insert(key, frame);
        touch_lru(&mut self.lru, key);
        while self.lru.len() > GRAD_TEXTURE_LRU_CAP {
            if let Some(old_key) = self.lru.pop_front()
                && let Some(old_frame) = self.textures.remove(&old_key)
            {
                self.pending_drops.push(old_frame.texture);
            }
        }
        Some((texture, shift_aabb(target_rel, transform.translation)))
    }

    fn fallback_frame(
        &self,
        target: &GradientPathTextureKey,
    ) -> Option<(GradientPathTextureKey, GradientPathFrame)> {
        self.textures
            .iter()
            .filter(|(k, _)| {
                k.id == target.id
                    && k.generation == target.generation
                    && k.scale_q == target.scale_q
                    && k.rot_deci_deg == target.rot_deci_deg
                    && k.fallback_rgba == target.fallback_rgba
                    && (k.crop_q == target.crop_q || k.crop_q.is_none())
            })
            .max_by_key(|(k, _)| (k.crop_q == target.crop_q, k.res_bucket))
            .map(|(k, frame)| (*k, frame.clone()))
    }
}

fn shift_aabb(aabb: Aabb, offset: Vec2) -> Aabb {
    Aabb {
        min: Vec2::new(aabb.min.x + offset.x, aabb.min.y + offset.y),
        max: Vec2::new(aabb.max.x + offset.x, aabb.max.y + offset.y),
    }
}

fn expand_aabb(aabb: Aabb, pad: f32) -> Aabb {
    Aabb {
        min: Vec2::new(aabb.min.x - pad, aabb.min.y - pad),
        max: Vec2::new(aabb.max.x + pad, aabb.max.y + pad),
    }
}

fn intersect_aabb(a: Aabb, b: Aabb) -> Aabb {
    Aabb {
        min: Vec2::new(a.min.x.max(b.min.x), a.min.y.max(b.min.y)),
        max: Vec2::new(a.max.x.min(b.max.x), a.max.y.min(b.max.y)),
    }
}

fn quantize_deci_deg(degrees: f32) -> i16 {
    if !degrees.is_finite() {
        return 0;
    }
    let mut d = (degrees.rem_euclid(360.0) * 10.0).round() as i16;
    if d >= 3600 {
        d = 0;
    }
    d
}

fn quantize_grad_res_bucket(long_edge: f32, max_edge: u32) -> u32 {
    let target = long_edge.max(1.0);
    for bucket in [64_u32, 128, 256, 512, 1024, 1536, 2048] {
        if bucket >= max_edge {
            return max_edge;
        }
        if target <= bucket as f32 {
            return bucket;
        }
    }
    max_edge
}

fn target_pixel_size(bounds: Aabb, res_bucket: u32, max_edge: u32) -> (u32, u32) {
    let w = bounds.width().max(1e-4);
    let h = bounds.height().max(1e-4);
    let long = w.max(h);
    let scale = (res_bucket.min(max_edge) as f32) / long;
    let pw = (w * scale).round().clamp(1.0, max_edge as f32) as u32;
    let ph = (h * scale).round().clamp(1.0, max_edge as f32) as u32;
    (pw, ph)
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::{GradientStop, LinearGradient, Paint};

    fn grad_rect(w: f32, h: f32) -> VectorPath {
        let mut p = VectorPath::rectangle(w, h, 0.0);
        p.fill = Some(Paint::Linear(LinearGradient::from_angle(
            90.0,
            vec![
                GradientStop::new(0.0, Rgba::new(1.0, 0.0, 0.0, 1.0)),
                GradientStop::new(1.0, Rgba::new(0.0, 0.0, 1.0, 1.0)),
            ],
        )));
        p
    }

    #[test]
    fn reuses_texture_on_translation_rebuilds_on_generation_and_defers_upgrade() {
        let mut cache = GradientPathCanvasCache::new();
        let path = grad_rect(120.0, 60.0);
        let id = ObjectId::from_parts(1, 1).unwrap();
        let vp = Viewport::new(Vec2::new(800.0, 600.0));

        let t1 = Transform2D {
            translation: Vec2::new(10.0, 20.0),
            ..Transform2D::IDENTITY
        };
        let t2 = Transform2D {
            translation: Vec2::new(200.0, 150.0),
            ..Transform2D::IDENTITY
        };

        let (_, aabb1) = cache
            .frame(id, 1, &path, t1, Rgba::BLACK, vp, 1.0)
            .expect("first frame");
        assert_eq!(cache.raster_count, 1);

        // Moving the path reuses the exact same cached texture (shifted world aabb).
        let (_, aabb2) = cache
            .frame(id, 1, &path, t2, Rgba::BLACK, vp, 1.0)
            .expect("moved frame");
        assert_eq!(cache.raster_count, 1);
        assert!(((aabb2.min.x - aabb1.min.x) - 190.0).abs() < 1e-3);
        assert!(((aabb2.min.y - aabb1.min.y) - 130.0).abs() < 1e-3);

        // Zooming in while defer_upgrade=true falls back to cached texture and flags has_deferred.
        let mut vp_zoom = vp;
        vp_zoom.zoom_at(Vec2::new(400.0, 300.0), 4.0);
        cache.begin_frame(true);
        assert!(cache.frame(id, 1, &path, t2, Rgba::BLACK, vp_zoom, 1.0).is_some());
        assert_eq!(cache.raster_count, 1);
        assert!(cache.has_deferred());

        // Bumping generation rebuilds.
        cache.begin_frame(false);
        assert!(cache.frame(id, 2, &path, t2, Rgba::BLACK, vp, 1.0).is_some());
        assert_eq!(cache.raster_count, 2);
    }

    #[test]
    fn deep_zoom_on_large_path_uses_viewport_crop() {
        let mut cache = GradientPathCanvasCache::new();
        let path = grad_rect(4000.0, 4000.0);
        let id = ObjectId::from_parts(2, 1).unwrap();
        let mut vp = Viewport::new(Vec2::new(800.0, 600.0));
        vp.zoom_at(Vec2::new(400.0, 300.0), 2.0);
        vp.set_pan(Vec2::new(0.0, 0.0));

        let (_, cropped_aabb) = cache
            .frame(id, 1, &path, Transform2D::IDENTITY, Rgba::BLACK, vp, 1.0)
            .expect("cropped frame");
        assert!(cropped_aabb.width() < 2000.0, "aabb={cropped_aabb:?}");
        assert!(cropped_aabb.height() < 2000.0, "aabb={cropped_aabb:?}");
    }
}
