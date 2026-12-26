//! Floating Picture-in-Picture (PIP) reference window view.
//!
//! Renders a borderless, always-on-top reference image that supports smooth
//! drag-move, 4-corner anchored proportional resize, center-anchored scroll zoom,
//! Shift+Scroll opacity adjustment, horizontal mirror preview, keyboard shortcuts,
//! click-through lock, and a hover-only Floating Island HUD.

use std::sync::Arc;
use std::time::Duration;

use duckx_core::{AssetId, ObjectId, PipState, Vec2};
use gpui::{
    Bounds, Context, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement, Pixels, Point, Render,
    RenderImage, ScrollDelta, ScrollEvent, Size, StatefulInteractiveElement, Styled, WeakEntity,
    Window, div, point, prelude::*, px, size,
};
use gpui_duckx::{
    Button, ButtonSize, ClampedImage, Elevation, Frame, SurfaceKind, Text as UiText,
    clamped_content_size, to_hsla, ui_theme,
};

use crate::editor::Editor;
use crate::images::{gpu_image_edge_pad, upload_bgra_raw};
use crate::pip_native::{
    capture_window_mouse, cursor_screen_logical, is_left_mouse_down, make_window_topmost,
    max_window_size_logical, release_window_mouse, set_window_bounds_topmost,
    set_window_clickthrough, set_window_origin_topmost, window_bounds_logical,
};

pub(crate) const MIN_PIP_SIDE: f32 = 48.0;
const MIN_BASE_SIDE: f32 = 16.0;
const CORNER_HIT_SIZE: f32 = 14.0;
const ZOOM_STEP_FACTOR: f32 = 1.08;
const FINE_ZOOM_STEP_FACTOR: f32 = 1.01;
const OPACITY_STEP: f32 = 0.05;
const FINE_OPACITY_STEP: f32 = 0.01;
const HUD_BADGE_DURATION_MS: u64 = 1100;

fn zoom_factor_for_step(direction: f32, fine: bool) -> f32 {
    let step = if fine {
        FINE_ZOOM_STEP_FACTOR
    } else {
        ZOOM_STEP_FACTOR
    };
    if direction > 0.0 { step } else { 1.0 / step }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PipCorner {
    NorthWest,
    NorthEast,
    SouthWest,
    SouthEast,
}

#[derive(Clone, Copy)]
pub(crate) enum PipInteraction {
    Move {
        start_bounds: Bounds<Pixels>,
        start_cursor: Point<Pixels>,
        last_cursor: Point<Pixels>,
    },
    Resize {
        corner: PipCorner,
        start_bounds: Bounds<Pixels>,
        start_cursor: Point<Pixels>,
        last_cursor: Point<Pixels>,
        start_scale: f32,
    },
}

/// Normalizes a base PIP size without distorting aspect ratio.
///
/// Replaces non-finite or non-positive axes with [`MIN_BASE_SIDE`], and only
/// scales up proportionally when the longest side is below [`MIN_BASE_SIDE`].
pub(crate) fn normalize_pip_base_size(width: f32, height: f32) -> Size<Pixels> {
    let mut w = if width.is_finite() && width > 0.0 {
        width
    } else {
        MIN_BASE_SIDE
    };
    let mut h = if height.is_finite() && height > 0.0 {
        height
    } else {
        MIN_BASE_SIDE
    };
    let max_dim = w.max(h);
    if max_dim < MIN_BASE_SIDE {
        let boost = MIN_BASE_SIDE / max_dim;
        w *= boost;
        h *= boost;
    }
    size(px(w), px(h))
}

/// Computes the base PIP size for an image object, preserving the uploaded
/// texture's natural pixel aspect ratio whenever available.
pub(crate) fn pip_base_size_for_image(
    canvas_w: f32,
    canvas_h: f32,
    texture: Option<&RenderImage>,
) -> Size<Pixels> {
    let raw_w = if canvas_w.is_finite() && canvas_w > 0.0 {
        canvas_w
    } else {
        MIN_BASE_SIDE
    };
    let raw_h = if canvas_h.is_finite() && canvas_h > 0.0 {
        canvas_h
    } else {
        MIN_BASE_SIDE
    };
    if let Some(tex) = texture {
        let edge_pad = gpu_image_edge_pad(tex);
        let content = clamped_content_size(tex.size(0), edge_pad);
        if content.width.0 > 0 && content.height.0 > 0 {
            let tw = content.width.0 as f32;
            let th = content.height.0 as f32;
            let target_max = raw_w.max(raw_h).max(MIN_BASE_SIDE);
            let s = target_max / tw.max(th);
            return size(px(tw * s), px(th * s));
        }
    }
    normalize_pip_base_size(raw_w, raw_h)
}

/// Computes the outer PIP window size for `base_size * scale`, keeping the
/// largest side at least [`MIN_PIP_SIDE`] while preserving aspect ratio, and
/// optionally capping both axes proportionally inside `max_size`.
pub(crate) fn pip_display_size_clamped(
    base_size: Size<Pixels>,
    scale: f32,
    max_size: Option<Size<Pixels>>,
) -> Size<Pixels> {
    let norm = normalize_pip_base_size(base_size.width.as_f32(), base_size.height.as_f32());
    let bw = norm.width.as_f32();
    let bh = norm.height.as_f32();
    let scale = if scale.is_finite() {
        scale.clamp(PipState::MIN_SCALE, PipState::MAX_SCALE)
    } else {
        1.0
    };
    let mut w = bw * scale;
    let mut h = bh * scale;
    let max_dim = w.max(h);
    if max_dim < MIN_PIP_SIDE {
        let boost = MIN_PIP_SIDE / max_dim;
        w *= boost;
        h *= boost;
    }
    if let Some(max_sz) = max_size {
        let mw = max_sz.width.as_f32().max(1.0);
        let mh = max_sz.height.as_f32().max(1.0);
        if w > mw || h > mh {
            let cap = (mw / w).min(mh / h);
            w *= cap;
            h *= cap;
        }
    }
    size(px(w.round().max(1.0)), px(h.round().max(1.0)))
}

/// Computes the outer PIP window size for `base_size * scale`, keeping the
/// largest side at least [`MIN_PIP_SIDE`] (when `base_size` is positive) while
/// preserving aspect ratio and avoiding tiny 0-sized windows.
#[allow(dead_code)]
pub(crate) fn pip_display_size(base_size: Size<Pixels>, scale: f32) -> Size<Pixels> {
    pip_display_size_clamped(base_size, scale, None)
}

/// Effective scale factor matching [`pip_display_size`] so scale math stays consistent
/// even if a very small image hit the [`MIN_PIP_SIDE`] floor.
pub(crate) fn effective_min_scale(base_size: Size<Pixels>) -> f32 {
    let norm = normalize_pip_base_size(base_size.width.as_f32(), base_size.height.as_f32());
    let floor_scale = MIN_PIP_SIDE / norm.width.as_f32().max(norm.height.as_f32());
    PipState::MIN_SCALE
        .max(floor_scale)
        .min(PipState::MAX_SCALE)
}

/// Maximum scale factor keeping `base_size * scale` inside `max_size`.
pub(crate) fn effective_max_scale(
    base_size: Size<Pixels>,
    max_size: Option<Size<Pixels>>,
) -> f32 {
    let norm = normalize_pip_base_size(base_size.width.as_f32(), base_size.height.as_f32());
    let mut max_scale = PipState::MAX_SCALE;
    if let Some(max_sz) = max_size {
        let mw = max_sz.width.as_f32().max(1.0);
        let mh = max_sz.height.as_f32().max(1.0);
        let cap_scale = (mw / norm.width.as_f32()).min(mh / norm.height.as_f32());
        max_scale = max_scale.min(cap_scale);
    }
    max_scale.clamp(PipState::MIN_SCALE, PipState::MAX_SCALE)
}

/// Clamps `scale` between [`effective_min_scale`] and [`effective_max_scale`]
/// without panicking if `max_size` forces the upper bound below the floor.
pub(crate) fn clamp_pip_scale(
    scale: f32,
    base_size: Size<Pixels>,
    max_size: Option<Size<Pixels>>,
) -> f32 {
    let min_s = effective_min_scale(base_size);
    let max_s = effective_max_scale(base_size, max_size);
    let low = min_s.min(max_s);
    let finite = if scale.is_finite() { scale } else { 1.0 };
    finite.clamp(low, max_s)
}

/// Computes `(next_origin, next_size, next_scale)` for a 4-corner proportional
/// resize drag, keeping the corner opposite `corner` fixed in screen space and
/// optionally capping the window within `max_size`.
pub(crate) fn compute_corner_resize_clamped(
    corner: PipCorner,
    start_bounds: Bounds<Pixels>,
    base_size: Size<Pixels>,
    start_scale: f32,
    delta: Point<Pixels>,
    max_size: Option<Size<Pixels>>,
) -> (Point<Pixels>, Size<Pixels>, f32) {
    let sw = start_bounds.size.width.as_f32().max(1.0);
    let sh = start_bounds.size.height.as_f32().max(1.0);
    let dx = delta.x.as_f32();
    let dy = delta.y.as_f32();

    // Signed outward motion along the corner's diagonal relative to the opposite anchor.
    let (cw, ch) = match corner {
        PipCorner::SouthEast => (sw + dx, sh + dy),
        PipCorner::SouthWest => (sw - dx, sh + dy),
        PipCorner::NorthEast => (sw + dx, sh - dy),
        PipCorner::NorthWest => (sw - dx, sh - dy),
    };

    let diag_len2 = (sw * sw + sh * sh).max(1.0);
    let ratio = ((cw * sw + ch * sh) / diag_len2).max(0.01);

    let next_scale = clamp_pip_scale(start_scale * ratio, base_size, max_size);
    let next_size = pip_display_size_clamped(base_size, next_scale, max_size);

    // Anchor the opposite corner of `start_bounds`.
    let anchor_right = start_bounds.origin.x + start_bounds.size.width;
    let anchor_bottom = start_bounds.origin.y + start_bounds.size.height;
    let next_origin = match corner {
        PipCorner::SouthEast => start_bounds.origin,
        PipCorner::SouthWest => point(anchor_right - next_size.width, start_bounds.origin.y),
        PipCorner::NorthEast => point(start_bounds.origin.x, anchor_bottom - next_size.height),
        PipCorner::NorthWest => point(
            anchor_right - next_size.width,
            anchor_bottom - next_size.height,
        ),
    };

    (next_origin, next_size, next_scale)
}

/// Computes `(next_origin, next_size, next_scale)` for a 4-corner proportional
/// resize drag, keeping the corner opposite `corner` fixed in screen space.
#[allow(dead_code)]
pub(crate) fn compute_corner_resize(
    corner: PipCorner,
    start_bounds: Bounds<Pixels>,
    base_size: Size<Pixels>,
    start_scale: f32,
    delta: Point<Pixels>,
) -> (Point<Pixels>, Size<Pixels>, f32) {
    compute_corner_resize_clamped(corner, start_bounds, base_size, start_scale, delta, None)
}

/// Computes `(next_origin, next_size)` when zooming around the current window center,
/// optionally capping the window within `max_size`.
pub(crate) fn compute_centered_zoom_clamped(
    current_bounds: Bounds<Pixels>,
    base_size: Size<Pixels>,
    next_scale: f32,
    max_size: Option<Size<Pixels>>,
) -> (Point<Pixels>, Size<Pixels>) {
    let next_size = pip_display_size_clamped(base_size, next_scale, max_size);
    let center_x = current_bounds.origin.x + current_bounds.size.width * 0.5;
    let center_y = current_bounds.origin.y + current_bounds.size.height * 0.5;
    let next_origin = point(
        center_x - next_size.width * 0.5,
        center_y - next_size.height * 0.5,
    );
    (next_origin, next_size)
}

/// Computes `(next_origin, next_size)` when zooming around the current window center.
#[allow(dead_code)]
pub(crate) fn compute_centered_zoom(
    current_bounds: Bounds<Pixels>,
    base_size: Size<Pixels>,
    next_scale: f32,
) -> (Point<Pixels>, Size<Pixels>) {
    compute_centered_zoom_clamped(current_bounds, base_size, next_scale, None)
}

/// Builds a horizontally mirrored copy of a BGRA `RenderImage`.
pub(crate) fn mirror_render_image_h(src: &RenderImage) -> Option<Arc<RenderImage>> {
    let bytes = src.as_bytes(0)?;
    let dim = src.size(0);
    let width = u32::try_from(dim.width.0).ok()?;
    let height = u32::try_from(dim.height.0).ok()?;
    mirror_bgra_h(width, height, bytes).and_then(|bgra| upload_bgra_raw(width, height, bgra))
}

pub(crate) fn mirror_bgra_h(width: u32, height: u32, src: &[u8]) -> Option<Vec<u8>> {
    let w = width as usize;
    let h = height as usize;
    let row_bytes = w.checked_mul(4)?;
    let expected = row_bytes.checked_mul(h)?;
    if w == 0 || h == 0 || src.len() != expected {
        return None;
    }
    let mut out = vec![0u8; expected];
    for y in 0..h {
        let row_start = y * row_bytes;
        let src_row = &src[row_start..row_start + row_bytes];
        let dst_row = &mut out[row_start..row_start + row_bytes];
        for x in 0..w {
            let s = x * 4;
            let d = (w - 1 - x) * 4;
            dst_row[d..d + 4].copy_from_slice(&src_row[s..s + 4]);
        }
    }
    Some(out)
}

pub(crate) struct PipWindow {
    object_id: ObjectId,
    asset_id: AssetId,
    image: Option<Arc<RenderImage>>,
    mirrored_image: Option<Arc<RenderImage>>,
    base_size: Size<Pixels>,
    desired_bounds: Option<Bounds<Pixels>>,
    scale: f32,
    opacity: f32,
    locked: bool,
    flipped_h: bool,
    hovered: bool,
    interaction: Option<PipInteraction>,
    hud_badge: Option<(String, u64)>,
    hud_seq: u64,
    focus: FocusHandle,
    editor: WeakEntity<Editor>,
    close_handler_registered: bool,
    close_notified: bool,
}

impl PipWindow {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        object_id: ObjectId,
        asset_id: AssetId,
        image: Option<Arc<RenderImage>>,
        base_size: Size<Pixels>,
        initial_state: PipState,
        initial_bounds: Option<Bounds<Pixels>>,
        editor: WeakEntity<Editor>,
        cx: &mut Context<Self>,
    ) -> Self {
        let normalized_base =
            normalize_pip_base_size(base_size.width.as_f32(), base_size.height.as_f32());
        let state = initial_state.sanitized();
        let min_scale = effective_min_scale(normalized_base);
        let scale = if initial_bounds.is_some() {
            state.scale
        } else {
            state.scale.max(min_scale)
        };
        Self {
            object_id,
            asset_id,
            image,
            mirrored_image: None,
            base_size: normalized_base,
            desired_bounds: initial_bounds,
            scale,
            opacity: state.opacity,
            locked: state.locked,
            flipped_h: state.flipped_h,
            hovered: false,
            interaction: None,
            hud_badge: None,
            hud_seq: 0,
            focus: cx.focus_handle(),
            editor,
            close_handler_registered: false,
            close_notified: false,
        }
    }

    fn current_bounds(&self, window: &Window) -> Bounds<Pixels> {
        self.desired_bounds
            .unwrap_or_else(|| window_bounds_logical(window))
    }

    fn apply_origin(&mut self, origin: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        let current = self.current_bounds(window);
        self.desired_bounds = Some(Bounds {
            origin,
            size: current.size,
        });
        set_window_origin_topmost(window, origin, cx.foreground_executor());
    }

    fn apply_bounds(
        &mut self,
        origin: Point<Pixels>,
        next_size: Size<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.desired_bounds = Some(Bounds {
            origin,
            size: next_size,
        });
        set_window_bounds_topmost(window, origin, next_size, cx.foreground_executor());
    }

    pub(crate) fn locked(&self) -> bool {
        self.locked
    }

    pub(crate) fn snapshot_state(&self, window: &Window) -> PipState {
        let bounds = self.current_bounds(window);
        PipState {
            position: Vec2::new(bounds.origin.x.as_f32(), bounds.origin.y.as_f32()),
            scale: self.scale,
            opacity: self.opacity,
            locked: self.locked,
            flipped_h: self.flipped_h,
        }
        .sanitized()
    }

    pub(crate) fn set_locked(&mut self, locked: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked == locked {
            return;
        }
        self.locked = locked;
        if locked {
            self.hovered = false;
            self.interaction = None;
            release_window_mouse();
        }
        set_window_clickthrough(window, locked);
        make_window_topmost(window);
        cx.notify();
    }

    pub(crate) fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let max_size = max_window_size_logical(window.scale_factor());
        self.scale = clamp_pip_scale(1.0, self.base_size, max_size);
        self.opacity = 1.0;
        self.flipped_h = false;
        self.locked = false;
        set_window_clickthrough(window, false);
        let bounds = self.current_bounds(window);
        let (next_origin, next_size) =
            compute_centered_zoom_clamped(bounds, self.base_size, self.scale, max_size);
        self.apply_bounds(next_origin, next_size, window, cx);
        let pct = (self.scale * 100.0).round() as i32;
        if pct == 100 {
            self.show_badge("Reset 100%", cx);
        } else {
            self.show_badge(format!("Reset {pct}%"), cx);
        }
        cx.notify();
    }

    pub(crate) fn update_source(
        &mut self,
        asset_id: AssetId,
        image: Option<Arc<RenderImage>>,
        base_size: Size<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let normalized_base =
            normalize_pip_base_size(base_size.width.as_f32(), base_size.height.as_f32());
        let size_changed = (self.base_size.width - normalized_base.width).abs() > px(0.5)
            || (self.base_size.height - normalized_base.height).abs() > px(0.5);
        let image_ptr_changed = match (&self.image, &image) {
            (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
            (None, None) => false,
            _ => true,
        };
        if self.asset_id == asset_id && !image_ptr_changed && !size_changed {
            return;
        }

        self.asset_id = asset_id;
        if image_ptr_changed {
            if let Some(old_mirror) = self.mirrored_image.take() {
                let _ = window.drop_image(old_mirror);
            }
            self.image = image;
        }
        if size_changed {
            self.base_size = normalized_base;
            let max_size = max_window_size_logical(window.scale_factor());
            self.scale = clamp_pip_scale(self.scale, self.base_size, max_size);
            let bounds = self.current_bounds(window);
            let next_size = pip_display_size_clamped(self.base_size, self.scale, max_size);
            self.apply_bounds(bounds.origin, next_size, window, cx);
        }
        cx.notify();
    }

    pub(crate) fn prepare_close(&mut self, window: &mut Window) {
        self.close_notified = true;
        self.interaction = None;
        release_window_mouse();
        if self.locked {
            set_window_clickthrough(window, false);
        }
        if let Some(old_mirror) = self.mirrored_image.take() {
            let _ = window.drop_image(old_mirror);
        }
    }

    fn ensure_close_handler(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_handler_registered {
            return;
        }
        self.close_handler_registered = true;
        let view = cx.entity();
        window.on_window_should_close(cx, move |window, cx| {
            view.update(cx, |this, cx| {
                if !this.close_notified {
                    let final_state = this.snapshot_state(window);
                    this.prepare_close(window);
                    let id = this.object_id;
                    let _ = this.editor.update(cx, |editor, cx| {
                        editor.on_pip_window_closed(id, Some(final_state), cx);
                    });
                }
                true
            })
        });
    }

    fn active_display_image(&mut self) -> Option<Arc<RenderImage>> {
        if self.flipped_h {
            if self.mirrored_image.is_none()
                && let Some(src) = &self.image
            {
                self.mirrored_image = mirror_render_image_h(src);
            }
            if let Some(mirrored) = &self.mirrored_image {
                return Some(Arc::clone(mirrored));
            }
        }
        self.image.clone()
    }

    fn sync_state_to_editor(
        &self,
        window: &Window,
        locked_changed_to: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        let state = self.snapshot_state(window);
        let id = self.object_id;
        let _ = self.editor.update(cx, |editor, cx| {
            editor.sync_single_pip_state_from_window(id, state, locked_changed_to, cx);
        });
    }

    fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.close_notified {
            let final_state = self.snapshot_state(window);
            self.prepare_close(window);
            let id = self.object_id;
            let _ = self.editor.update(cx, |editor, cx| {
                editor.on_pip_window_closed(id, Some(final_state), cx);
            });
        }
        window.remove_window();
    }

    fn show_badge(&mut self, label: impl Into<String>, cx: &mut Context<Self>) {
        self.hud_seq = self.hud_seq.wrapping_add(1);
        let seq = self.hud_seq;
        self.hud_badge = Some((label.into(), seq));
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(HUD_BADGE_DURATION_MS))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.hud_badge.as_ref().is_some_and(|(_, id)| *id == seq) {
                    this.hud_badge = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn begin_move(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked {
            return;
        }
        self.focus.focus(window, cx);
        let start_bounds = window_bounds_logical(window);
        let start_cursor = cursor_screen_logical(window);
        self.desired_bounds = Some(start_bounds);
        self.interaction = Some(PipInteraction::Move {
            start_bounds,
            start_cursor,
            last_cursor: start_cursor,
        });
        capture_window_mouse(window);
        cx.on_next_frame(window, Self::poll_interaction_frame);
    }

    fn begin_resize(&mut self, corner: PipCorner, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked {
            return;
        }
        self.focus.focus(window, cx);
        let start_bounds = window_bounds_logical(window);
        let start_cursor = cursor_screen_logical(window);
        self.desired_bounds = Some(start_bounds);
        self.interaction = Some(PipInteraction::Resize {
            corner,
            start_bounds,
            start_cursor,
            last_cursor: start_cursor,
            start_scale: self.scale,
        });
        capture_window_mouse(window);
        cx.on_next_frame(window, Self::poll_interaction_frame);
    }

    fn update_interaction(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(interaction) = self.interaction else {
            return false;
        };
        let cursor = cursor_screen_logical(window);
        match interaction {
            PipInteraction::Move {
                start_bounds,
                start_cursor,
                last_cursor,
            } => {
                if (cursor.x - last_cursor.x).abs() < px(0.5)
                    && (cursor.y - last_cursor.y).abs() < px(0.5)
                {
                    return false;
                }
                self.interaction = Some(PipInteraction::Move {
                    start_bounds,
                    start_cursor,
                    last_cursor: cursor,
                });
                let delta = point(cursor.x - start_cursor.x, cursor.y - start_cursor.y);
                self.apply_origin(
                    point(
                        start_bounds.origin.x + delta.x,
                        start_bounds.origin.y + delta.y,
                    ),
                    window,
                    cx,
                );
                true
            }
            PipInteraction::Resize {
                corner,
                start_bounds,
                start_cursor,
                last_cursor,
                start_scale,
            } => {
                if (cursor.x - last_cursor.x).abs() < px(0.5)
                    && (cursor.y - last_cursor.y).abs() < px(0.5)
                {
                    return false;
                }
                self.interaction = Some(PipInteraction::Resize {
                    corner,
                    start_bounds,
                    start_cursor,
                    last_cursor: cursor,
                    start_scale,
                });
                let delta = point(cursor.x - start_cursor.x, cursor.y - start_cursor.y);
                let max_size = max_window_size_logical(window.scale_factor());
                let (next_origin, next_size, next_scale) = compute_corner_resize_clamped(
                    corner,
                    start_bounds,
                    self.base_size,
                    start_scale,
                    delta,
                    max_size,
                );
                self.scale = next_scale;
                self.apply_bounds(next_origin, next_size, window, cx);
                self.show_badge(format!("{}%", (self.scale * 100.0).round() as i32), cx);
                true
            }
        }
    }

    fn finish_interaction(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.interaction.take().is_some() {
            release_window_mouse();
            self.sync_state_to_editor(window, None, cx);
        }
    }

    fn poll_interaction_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.interaction.is_none() {
            return;
        }
        if is_left_mouse_down() {
            if self.update_interaction(window, cx) {
                cx.notify();
            }
            cx.on_next_frame(window, Self::poll_interaction_frame);
        } else {
            self.finish_interaction(window, cx);
            cx.notify();
        }
    }

    fn apply_zoom_factor(&mut self, factor: f32, window: &mut Window, cx: &mut Context<Self>) {
        let max_size = max_window_size_logical(window.scale_factor());
        let next_scale = clamp_pip_scale(self.scale * factor, self.base_size, max_size);
        let bounds = self.current_bounds(window);
        let (next_origin, next_size) =
            compute_centered_zoom_clamped(bounds, self.base_size, next_scale, max_size);
        self.scale = next_scale;
        self.apply_bounds(next_origin, next_size, window, cx);
        self.show_badge(format!("{}%", (self.scale * 100.0).round() as i32), cx);
        self.sync_state_to_editor(window, None, cx);
    }

    fn adjust_opacity(
        &mut self,
        steps: f32,
        fine: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let step = if fine {
            FINE_OPACITY_STEP
        } else {
            OPACITY_STEP
        };
        self.opacity =
            (self.opacity + steps * step).clamp(PipState::MIN_OPACITY, PipState::MAX_OPACITY);
        make_window_topmost(window);
        self.show_badge(
            format!("Opacity {}%", (self.opacity * 100.0).round() as i32),
            cx,
        );
        self.sync_state_to_editor(window, None, cx);
    }

    fn toggle_mirror(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.flipped_h = !self.flipped_h;
        self.show_badge(if self.flipped_h { "Mirrored" } else { "Normal" }, cx);
        self.sync_state_to_editor(window, None, cx);
    }

    fn handle_scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked {
            return;
        }
        let (dx, dy) = match event.delta {
            ScrollDelta::Pixels(p) => (p.x.as_f32(), p.y.as_f32()),
            ScrollDelta::Lines(l) => (l.x * 20.0, l.y * 20.0),
        };
        let delta = if event.modifiers.shift {
            if dy.abs() >= dx.abs() { dy } else { dx }
        } else {
            dy
        };
        if delta.abs() < 1e-4 {
            return;
        }
        let direction = if delta > 0.0 { 1.0 } else { -1.0 };
        let fine = event.modifiers.control || event.modifiers.platform;
        if event.modifiers.shift {
            self.adjust_opacity(direction, fine, window, cx);
        } else {
            self.apply_zoom_factor(zoom_factor_for_step(direction, fine), window, cx);
        }
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked {
            return;
        }
        let mods = ev.keystroke.modifiers;
        if mods.alt {
            return;
        }
        let ctrl = mods.control || mods.platform;
        let key = ev.keystroke.key.as_str();
        let key_char = ev.keystroke.key_char.as_deref();
        match key {
            "escape" if !ctrl => {
                self.request_close(window, cx);
                cx.stop_propagation();
            }
            "0" => {
                self.reset(window, cx);
                self.sync_state_to_editor(window, None, cx);
                cx.stop_propagation();
            }
            "l" if !ctrl => {
                self.set_locked(true, window, cx);
                self.sync_state_to_editor(window, Some(true), cx);
                cx.stop_propagation();
            }
            "h" if !ctrl => {
                self.toggle_mirror(window, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "=" | "+" => {
                self.apply_zoom_factor(zoom_factor_for_step(1.0, ctrl), window, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "-" => {
                self.apply_zoom_factor(zoom_factor_for_step(-1.0, ctrl), window, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "up" | "down" | "left" | "right" if !ctrl => {
                let step = if mods.shift { 10.0 } else { 1.0 };
                let (dx, dy) = match key {
                    "up" => (0.0, -step),
                    "down" => (0.0, step),
                    "left" => (-step, 0.0),
                    "right" => (step, 0.0),
                    _ => (0.0, 0.0),
                };
                let bounds = self.current_bounds(window);
                self.apply_origin(
                    point(bounds.origin.x + px(dx), bounds.origin.y + px(dy)),
                    window,
                    cx,
                );
                self.sync_state_to_editor(window, None, cx);
                cx.stop_propagation();
                cx.notify();
            }
            _ => {
                if key_char == Some("+") {
                    self.apply_zoom_factor(zoom_factor_for_step(1.0, ctrl), window, cx);
                    cx.stop_propagation();
                    cx.notify();
                } else if key_char == Some("-") {
                    self.apply_zoom_factor(zoom_factor_for_step(-1.0, ctrl), window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
        }
    }

    fn corner_handle(&self, corner: PipCorner, cx: &mut Context<Self>) -> impl IntoElement {
        let hit = px(CORNER_HIT_SIZE);
        let mut el = div().absolute().w(hit).h(hit);
        el = match corner {
            PipCorner::NorthWest => el.top(px(0.0)).left(px(0.0)).cursor_nwse_resize(),
            PipCorner::NorthEast => el.top(px(0.0)).right(px(0.0)).cursor_nesw_resize(),
            PipCorner::SouthWest => el.bottom(px(0.0)).left(px(0.0)).cursor_nesw_resize(),
            PipCorner::SouthEast => el.bottom(px(0.0)).right(px(0.0)).cursor_nwse_resize(),
        };
        el.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this: &mut Self, _: &MouseDownEvent, window, cx| {
                this.begin_resize(corner, window, cx);
                cx.stop_propagation();
                cx.notify();
            }),
        )
    }
}

impl Render for PipWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_close_handler(window, cx);
        let (theme, density) = ui_theme(cx);
        let win_size = window.viewport_size();
        let show_controls = !self.locked && self.hovered && self.interaction.is_none();
        let show_frame_highlight = !self.locked && (self.hovered || self.interaction.is_some());
        let display_image = self.active_display_image();
        let hud_inset = px(theme.frame.medium.padding);

        let mut root = div()
            .id("pip-window-root")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .overflow_hidden()
            .on_hover(cx.listener(|this: &mut Self, hovered: &bool, _, cx| {
                if !this.locked && this.hovered != *hovered {
                    this.hovered = *hovered;
                    cx.notify();
                }
            }))
            .when(!self.locked, |pip| {
                pip.cursor_grab()
                    .on_key_down(
                        cx.listener(|this: &mut Self, ev: &KeyDownEvent, window, cx| {
                            this.handle_key_down(ev, window, cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this: &mut Self, _: &MouseDownEvent, window, cx| {
                            this.begin_move(window, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(
                        |this: &mut Self, _: &MouseMoveEvent, window, cx| {
                            if this.interaction.is_some() {
                                if this.update_interaction(window, cx) {
                                    cx.notify();
                                }
                                cx.stop_propagation();
                            }
                        },
                    ))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this: &mut Self, _: &MouseUpEvent, window, cx| {
                            this.finish_interaction(window, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .on_scroll(
                        cx.listener(|this: &mut Self, event: &ScrollEvent, window, cx| {
                            this.handle_scroll(event, window, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
            });

        if let Some(image) = display_image {
            let edge_pad = gpu_image_edge_pad(&image);
            root = root.child(
                div().size_full().opacity(self.opacity).child(
                    ClampedImage::new(image)
                        .edge_pad(edge_pad)
                        .object_fit(ObjectFit::Contain),
                ),
            );
        } else {
            root = root.child(
                div()
                    .size_full()
                    .opacity(self.opacity)
                    .bg(to_hsla(theme.panel_surface_with_blur_fallback())),
            );
        }

        if show_frame_highlight {
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .border_1()
                    .border_color(to_hsla(theme.accent.opacity(0.55))),
            );
        }

        if !self.locked {
            root = root
                .child(self.corner_handle(PipCorner::NorthWest, cx))
                .child(self.corner_handle(PipCorner::NorthEast, cx))
                .child(self.corner_handle(PipCorner::SouthWest, cx))
                .child(self.corner_handle(PipCorner::SouthEast, cx));
        }

        if show_controls && win_size.width >= px(52.0) {
            let full_hud = win_size.width >= px(140.0);
            let view = cx.entity();
            let mut pill = Frame::medium()
                .surface(SurfaceKind::Floating)
                .elevation(Elevation::Floating)
                .bordered(true)
                .theme(theme.clone())
                .density(density)
                .row()
                .align_center();

            if full_hud {
                pill = pill
                    .child(
                        Button::icon_square("flip-horizontal")
                            .id("pip-hud-mirror")
                            .size(ButtonSize::Small)
                            .selected(self.flipped_h)
                            .tooltip("Mirror horizontally")
                            .tooltip_shortcut("H")
                            .on_click({
                                let view = view.clone();
                                move |window, cx| {
                                    let _ = view.update(cx, |this, cx| {
                                        this.toggle_mirror(window, cx);
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .child(
                        Button::icon_square("lock")
                            .id("pip-hud-lock")
                            .size(ButtonSize::Small)
                            .tooltip("Lock click-through")
                            .tooltip_shortcut("L")
                            .tooltip_description("Unlock from the canvas toolbar or context menu")
                            .on_click({
                                let view = view.clone();
                                move |window, cx| {
                                    let _ = view.update(cx, |this, cx| {
                                        this.set_locked(true, window, cx);
                                        this.sync_state_to_editor(window, Some(true), cx);
                                    });
                                }
                            }),
                    )
                    .child(
                        Button::icon_square("refresh")
                            .id("pip-hud-reset")
                            .size(ButtonSize::Small)
                            .tooltip("Reset")
                            .tooltip_shortcut("0")
                            .on_click({
                                let view = view.clone();
                                move |window, cx| {
                                    let _ = view.update(cx, |this, cx| {
                                        this.reset(window, cx);
                                        this.sync_state_to_editor(window, None, cx);
                                    });
                                }
                            }),
                    );
            }

            pill = pill.child(
                Button::icon_square("x")
                    .id("pip-hud-close")
                    .size(ButtonSize::Small)
                    .tooltip("Close PIP")
                    .tooltip_shortcut("Esc")
                    .on_click(move |window, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.request_close(window, cx);
                        });
                    }),
            );

            root = root.child(
                div()
                    .absolute()
                    .top(hud_inset)
                    .right(hud_inset)
                    .cursor_default()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .on_scroll(cx.listener(|_, _: &ScrollEvent, _, cx| {
                        cx.stop_propagation();
                    }))
                    .child(pill),
            );
        }

        if let Some((badge, _)) = &self.hud_badge {
            root = root.child(
                div().absolute().bottom(hud_inset).left(hud_inset).child(
                    Frame::medium()
                        .surface(SurfaceKind::Floating)
                        .elevation(Elevation::Floating)
                        .bordered(true)
                        .theme(theme.clone())
                        .density(density)
                        .row()
                        .align_center()
                        .child(
                            div().px(hud_inset).child(
                                UiText::new(badge.clone())
                                    .xs()
                                    .medium()
                                    .nowrap()
                                    .theme(theme.clone())
                                    .density(density),
                            ),
                        ),
                ),
            );
        } else if show_controls && win_size.width >= px(72.0) && win_size.height >= px(72.0) {
            root = root.child(
                div()
                    .absolute()
                    .bottom(px(3.0))
                    .right(px(3.0))
                    .w(px(7.0))
                    .h(px(7.0))
                    .border_r_2()
                    .border_b_2()
                    .border_color(to_hsla(theme.accent.opacity(0.85))),
            );
        }

        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pip_display_size_preserves_aspect_and_respects_min_side() {
        let base = size(px(200.0), px(100.0));
        assert_eq!(pip_display_size(base, 1.5), size(px(300.0), px(150.0)));
        // At 0.1x, 200*0.1 = 20px < 48px, so largest side scales up to 48px keeping 2:1 aspect.
        assert_eq!(pip_display_size(base, 0.1), size(px(48.0), px(24.0)));
    }

    #[test]
    fn corner_resize_anchors_opposite_corner_for_all_four_corners() {
        let base = size(px(200.0), px(100.0));
        let start = Bounds {
            origin: point(px(100.0), px(200.0)),
            size: size(px(200.0), px(100.0)),
        };

        // SouthEast anchors NorthWest (100, 200).
        let (se_origin, se_size, se_scale) = compute_corner_resize(
            PipCorner::SouthEast,
            start,
            base,
            1.0,
            point(px(40.0), px(20.0)),
        );
        assert_eq!(se_origin, start.origin);
        assert!(se_scale > 1.15);
        assert!(se_size.width > start.size.width);

        // NorthWest anchors SouthEast (300, 300).
        let (nw_origin, nw_size, _) = compute_corner_resize(
            PipCorner::NorthWest,
            start,
            base,
            1.0,
            point(px(-40.0), px(-20.0)),
        );
        assert!(
            (nw_origin.x + nw_size.width - (start.origin.x + start.size.width))
                .as_f32()
                .abs()
                < 0.01
        );
        assert!(
            (nw_origin.y + nw_size.height - (start.origin.y + start.size.height))
                .as_f32()
                .abs()
                < 0.01
        );

        // NorthEast anchors SouthWest (100, 300).
        let (ne_origin, ne_size, _) = compute_corner_resize(
            PipCorner::NorthEast,
            start,
            base,
            1.0,
            point(px(40.0), px(-20.0)),
        );
        assert!((ne_origin.x - start.origin.x).as_f32().abs() < 0.01);
        assert!(
            (ne_origin.y + ne_size.height - (start.origin.y + start.size.height))
                .as_f32()
                .abs()
                < 0.01
        );

        // SouthWest anchors NorthEast (300, 200).
        let (sw_origin, sw_size, _) = compute_corner_resize(
            PipCorner::SouthWest,
            start,
            base,
            1.0,
            point(px(-40.0), px(20.0)),
        );
        assert!(
            (sw_origin.x + sw_size.width - (start.origin.x + start.size.width))
                .as_f32()
                .abs()
                < 0.01
        );
        assert!((sw_origin.y - start.origin.y).as_f32().abs() < 0.01);

        // Wide 200x100 window shrinks smoothly under off-diagonal projection.
        // cw = 150, ch = 100 -> (150*200 + 100*100) / (40000 + 10000) = 40000 / 50000 = 0.8.
        let (_, _, shrink_scale) = compute_corner_resize(
            PipCorner::SouthEast,
            start,
            base,
            1.0,
            point(px(-50.0), px(0.0)),
        );
        assert!((shrink_scale - 0.8).abs() < 0.01);
    }

    #[test]
    fn centered_zoom_keeps_window_center_stationary() {
        let base = size(px(200.0), px(100.0));
        let start = Bounds {
            origin: point(px(100.0), px(100.0)),
            size: size(px(200.0), px(100.0)),
        };
        let (next_origin, next_size) = compute_centered_zoom(start, base, 2.0);
        assert_eq!(next_size, size(px(400.0), px(200.0)));
        assert_eq!(next_origin, point(px(0.0), px(50.0)));
    }

    #[test]
    fn mirror_bgra_h_flips_each_row_independently() {
        // 2x2 image:
        // row 0: [1,1,1,1] [2,2,2,2]
        // row 1: [3,3,3,3] [4,4,4,4]
        let src = vec![
            1, 1, 1, 1, 2, 2, 2, 2, //
            3, 3, 3, 3, 4, 4, 4, 4,
        ];
        let flipped = mirror_bgra_h(2, 2, &src).expect("valid dimensions");
        assert_eq!(
            flipped,
            vec![
                2, 2, 2, 2, 1, 1, 1, 1, //
                4, 4, 4, 4, 3, 3, 3, 3,
            ]
        );
    }

    #[test]
    fn zoom_factor_for_step_uses_finer_increment_when_ctrl_held() {
        assert_eq!(zoom_factor_for_step(1.0, false), ZOOM_STEP_FACTOR);
        assert_eq!(zoom_factor_for_step(-1.0, false), 1.0 / ZOOM_STEP_FACTOR);
        assert_eq!(zoom_factor_for_step(1.0, true), FINE_ZOOM_STEP_FACTOR);
        assert_eq!(
            zoom_factor_for_step(-1.0, true),
            1.0 / FINE_ZOOM_STEP_FACTOR
        );
        assert!(zoom_factor_for_step(1.0, true) < zoom_factor_for_step(1.0, false));
        assert!(zoom_factor_for_step(-1.0, true) > zoom_factor_for_step(-1.0, false));
    }

    #[test]
    fn mirror_render_image_h_preserves_padded_dimensions_and_borders() {
        // 2x1: left red [0, 0, 255, 255], right blue [255, 0, 0, 255] in BGRA.
        let src = vec![0, 0, 255, 255, 255, 0, 0, 255];
        let uploaded = crate::images::upload_bgra(2, 1, src).expect("upload 2x1");
        assert_eq!(
            uploaded.size(0),
            size(gpui::DevicePixels(4), gpui::DevicePixels(3))
        );

        let mirrored = mirror_render_image_h(&uploaded).expect("mirrored");
        assert_eq!(
            mirrored.size(0),
            size(gpui::DevicePixels(4), gpui::DevicePixels(3))
        );

        let bytes = mirrored.as_bytes(0).expect("mirrored bytes");
        // Row 1 (middle row): [blue border, blue, red, red border].
        let row1 = &bytes[16..32];
        assert_eq!(&row1[0..4], &[255, 0, 0, 255]);
        assert_eq!(&row1[4..8], &[255, 0, 0, 255]);
        assert_eq!(&row1[8..12], &[0, 0, 255, 255]);
        assert_eq!(&row1[12..16], &[0, 0, 255, 255]);
    }

    #[test]
    fn normalize_pip_base_size_preserves_aspect_ratio_and_sanitizes_invalid() {
        assert_eq!(normalize_pip_base_size(200.0, 8.0), size(px(200.0), px(8.0)));
        assert_eq!(normalize_pip_base_size(20.0, 10.0), size(px(20.0), px(10.0)));
        assert_eq!(normalize_pip_base_size(10.0, 5.0), size(px(16.0), px(8.0)));
        assert_eq!(
            normalize_pip_base_size(0.0, f32::NAN),
            size(px(MIN_BASE_SIDE), px(MIN_BASE_SIDE))
        );
    }

    #[test]
    fn pip_base_size_for_image_uses_uploaded_texture_aspect_when_available() {
        // 2x1 padded texture -> interior content is 2x1 (2:1 aspect).
        let src = vec![0, 0, 255, 255, 255, 0, 0, 255];
        let uploaded = crate::images::upload_bgra(2, 1, src).expect("upload 2x1");
        let base = pip_base_size_for_image(300.0, 300.0, Some(&uploaded));
        assert_eq!(base, size(px(300.0), px(150.0)));

        // Without texture, falls back proportionally to canvas dimensions.
        assert_eq!(
            pip_base_size_for_image(200.0, 8.0, None),
            size(px(200.0), px(8.0))
        );
    }

    #[test]
    fn pip_display_size_clamped_preserves_aspect_under_max_size() {
        let max_hd = Some(size(px(1920.0), px(1080.0)));

        // Square image capped by height.
        assert_eq!(
            pip_display_size_clamped(size(px(1500.0), px(1500.0)), 1.0, max_hd),
            size(px(1080.0), px(1080.0))
        );
        // Tall image capped by height.
        assert_eq!(
            pip_display_size_clamped(size(px(600.0), px(2000.0)), 1.0, max_hd),
            size(px(324.0), px(1080.0))
        );
        // Wide image capped by width.
        assert_eq!(
            pip_display_size_clamped(size(px(3000.0), px(800.0)), 1.0, max_hd),
            size(px(1920.0), px(512.0))
        );
        // Huge base size still fits proportionally even at MIN_SCALE.
        assert_eq!(
            pip_display_size_clamped(
                size(px(20_000.0), px(10_000.0)),
                PipState::MIN_SCALE,
                max_hd
            ),
            size(px(1920.0), px(960.0))
        );
    }

    #[test]
    fn clamp_pip_scale_handles_max_scale_below_min_scale_without_panicking() {
        let small_max = Some(size(px(30.0), px(30.0)));
        let base = size(px(20.0), px(10.0));
        let min_s = effective_min_scale(base);
        let max_s = effective_max_scale(base, small_max);
        assert!(max_s < min_s);

        let clamped = clamp_pip_scale(1.0, base, small_max);
        assert_eq!(clamped, max_s);
        let clamped_nan = clamp_pip_scale(f32::NAN, base, small_max);
        assert_eq!(clamped_nan, max_s);
    }
}
