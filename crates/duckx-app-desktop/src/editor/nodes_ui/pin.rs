//! Stage-space pins for node parameter cards.
//!
//! List order is paint order. The last entry is in front.
//! Origins are stage-local and stay put when the viewport pans or zooms.

use duckx_core::{ObjectId, Vec2};
use gpui::{Bounds, Edges, Pixels, Point, point, px, size};
use gpui_duckx::{Density, Theme, canvas_safe_insets};

use super::super::nodes::PinnedNode;

const PIN_SQUARE_PX: f32 = 48.0;
/// Pinned image cards stay within half the usable window width.
const PIN_WIDTH_FRACTION: f32 = 0.5;

/// One `build_node_card` call draws one of these. They do not combine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NodeCardSurface {
    /// World card. Follows the object and draws sockets.
    Canvas,
    /// Parameter card stuck to the stage. No sockets and no wires.
    Pinned,
}

/// Removes `id` when it is already pinned. Otherwise appends it.
///
/// Returns whether `id` is pinned after the call. A given id occupies one entry.
pub(crate) fn toggle_pin(pins: &mut Vec<PinnedNode>, id: ObjectId, origin: Point<Pixels>) -> bool {
    let before = pins.len();
    pins.retain(|pin| pin.id != id);
    if pins.len() != before {
        return false;
    }
    pins.push(PinnedNode { id, origin });
    true
}

/// Moves `id` to the end so it paints above the other pins. Missing ids stay missing.
pub(crate) fn bring_pin_to_front(pins: &mut Vec<PinnedNode>, id: ObjectId) {
    let Some(index) = pins.iter().position(|pin| pin.id == id) else {
        return;
    };
    if index + 1 == pins.len() {
        return;
    }
    let pin = pins.remove(index);
    pins.push(pin);
}

/// Drops pins whose id `exists` rejects. Survivors keep their order.
pub(crate) fn prune_pins(pins: &mut Vec<PinnedNode>, mut exists: impl FnMut(ObjectId) -> bool) {
    pins.retain(|pin| exists(pin.id));
}

/// Preview box and outer card for a pinned image. The canvas frame is not an input.
///
/// The preview keeps the image aspect and is never larger than the bitmap.
/// `chrome_x` and `chrome_y` are the header, controls, and padding around that preview.
/// Height fits in `safe_h`. Width fits in half of `safe_w`.
pub(crate) fn pin_image_box(
    image_w: f32,
    image_h: f32,
    safe_w: f32,
    safe_h: f32,
    chrome_x: f32,
    chrome_y: f32,
) -> PinImageBox {
    let width_limit = (safe_w * PIN_WIDTH_FRACTION).max(1.0);
    let max_inner_w = (width_limit - chrome_x).max(1.0);
    let max_preview_h = (safe_h - chrome_y).max(1.0);
    let iw = positive_side(image_w);
    let ih = positive_side(image_h);
    let scale = (max_inner_w / iw).min(max_preview_h / ih).min(1.0);
    let scale = if scale.is_finite() { scale } else { 1.0 };
    let preview_w = iw * scale;
    let preview_h = ih * scale;
    PinImageBox {
        card_width: (preview_w + chrome_x).min(width_limit),
        card_height: (preview_h + chrome_y).min(safe_h.max(1.0)),
        preview_height: preview_h,
    }
}

/// Width of a pinned parameter card. Uses the kind's default width, capped to the window.
pub(crate) fn pin_param_width(default_width: f32, safe_w: f32) -> f32 {
    let w = positive_side(default_width);
    let limit = positive_side(safe_w);
    w.min(limit)
}

fn positive_side(value: f32) -> f32 {
    if value.is_finite() && value > 1.0 {
        value
    } else {
        1.0
    }
}

/// Outer size of a pinned card. `card_height` is set when the preview box is known.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PinnedCardLayout {
    pub card_width: f32,
    pub card_height: Option<f32>,
    pub preview_height: Option<f32>,
}

/// Header, button row, info line, and padding around a pinned image preview.
pub(crate) fn pin_chrome_reserve(
    pad: f32,
    med_gap: f32,
    small_gap: f32,
    title: f32,
    button: f32,
    info: f32,
) -> (f32, f32) {
    let chrome_x = 4.0 * pad + 2.0;
    let chrome_y =
        2.0 * pad + title + med_gap + 2.0 * pad + button + small_gap + info + small_gap + med_gap;
    (chrome_x, chrome_y)
}

/// Usable window size after chrome insets.
pub(crate) fn pin_safe_size(stage: Bounds<Pixels>, insets: Edges<Pixels>) -> (f32, f32) {
    (
        (stage.size.width - insets.left - insets.right)
            .as_f32()
            .max(1.0),
        (stage.size.height - insets.top - insets.bottom)
            .as_f32()
            .max(1.0),
    )
}

/// Fitted image pin. Sizes are screen pixels, independent of the canvas node frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PinImageBox {
    pub card_width: f32,
    pub card_height: f32,
    pub preview_height: f32,
}

/// Keeps a card of known size inside the stage after `insets`.
///
/// When the card is larger than that rect, falls back to keeping a 48px square visible.
pub(crate) fn clamp_pin_box(
    origin: Point<Pixels>,
    card_w: f32,
    card_h: f32,
    stage: Bounds<Pixels>,
    insets: Edges<Pixels>,
) -> Point<Pixels> {
    let safe_x = (stage.origin.x + insets.left).as_f32();
    let safe_y = (stage.origin.y + insets.top).as_f32();
    let safe_w = (stage.size.width - insets.left - insets.right)
        .as_f32()
        .max(0.0);
    let safe_h = (stage.size.height - insets.top - insets.bottom)
        .as_f32()
        .max(0.0);
    let w = positive_side(card_w);
    let h = positive_side(card_h);
    if w > safe_w || h > safe_h {
        return clamp_pin_origin(origin, stage, insets);
    }
    point(
        px(origin.x.as_f32().clamp(safe_x, safe_x + safe_w - w)),
        px(origin.y.as_f32().clamp(safe_y, safe_y + safe_h - h)),
    )
}

/// Pulls `origin` so a 48px square stays inside `stage` after `insets`.
///
/// When the safe rect is smaller than that square on an axis, that axis uses the safe origin.
pub(crate) fn clamp_pin_origin(
    origin: Point<Pixels>,
    stage: Bounds<Pixels>,
    insets: Edges<Pixels>,
) -> Point<Pixels> {
    let safe_x = stage.origin.x + insets.left;
    let safe_y = stage.origin.y + insets.top;
    let safe_w = (stage.size.width - insets.left - insets.right).max(px(0.0));
    let safe_h = (stage.size.height - insets.top - insets.bottom).max(px(0.0));
    point(
        clamp_axis(origin.x, safe_x, safe_w),
        clamp_axis(origin.y, safe_y, safe_h),
    )
}

fn clamp_axis(value: Pixels, safe_origin: Pixels, safe_len: Pixels) -> Pixels {
    let origin = safe_origin.as_f32();
    let len = safe_len.as_f32();
    if !len.is_finite() || len < PIN_SQUARE_PX {
        return safe_origin;
    }
    let max = origin + len - PIN_SQUARE_PX;
    px(value.as_f32().clamp(origin, max))
}

/// Stage rect in the same space as a pin origin. Missing stage bounds use the viewport screen.
pub(super) fn pin_stage_rect(stage_bounds: Option<Bounds<Pixels>>, screen: Vec2) -> Bounds<Pixels> {
    let stage_size = stage_bounds
        .map(|bounds| bounds.size)
        .unwrap_or_else(|| size(px(screen.x), px(screen.y)));
    Bounds::new(point(px(0.0), px(0.0)), stage_size)
}

/// Same chrome corridor the editor uses when placing object-bar menus.
pub(super) fn pin_chrome_insets(
    theme: &Theme,
    density: Density,
    docked_bar: bool,
    assets_open: bool,
) -> Edges<Pixels> {
    canvas_safe_insets(theme, density, docked_bar, assets_open, !assets_open, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin_id(index: u32) -> ObjectId {
        ObjectId::from_parts(index, 1).unwrap()
    }

    fn pin_at(index: u32, x: f32) -> PinnedNode {
        PinnedNode {
            id: pin_id(index),
            origin: point(px(x), px(x + 1.0)),
        }
    }

    fn pin_ids(pins: &[PinnedNode]) -> Vec<ObjectId> {
        pins.iter().map(|pin| pin.id).collect()
    }

    #[test]
    fn pin_toggle_adds_removes_and_keeps_the_other_pin() {
        let mut pins = Vec::new();
        let first = pin_id(1);
        let second = pin_id(2);
        let first_origin = point(px(1.0), px(2.0));
        let second_origin = point(px(3.0), px(4.0));

        assert!(toggle_pin(&mut pins, first, first_origin));
        assert_eq!(pin_ids(&pins), vec![first]);
        assert_eq!(pins[0].origin, first_origin);

        assert!(!toggle_pin(&mut pins, first, point(px(9.0), px(9.0))));
        assert!(pins.is_empty());

        assert!(toggle_pin(&mut pins, first, first_origin));
        assert!(toggle_pin(&mut pins, second, second_origin));
        assert_eq!(pin_ids(&pins), vec![first, second]);
        assert_eq!(pins[1].origin, second_origin);

        assert!(!toggle_pin(&mut pins, first, point(px(0.0), px(0.0))));
        assert_eq!(pin_ids(&pins), vec![second]);
        assert_eq!(pins[0].origin, second_origin);
    }

    #[test]
    fn pin_bring_to_front_moves_that_id_to_the_end() {
        let mut pins = vec![pin_at(1, 10.0), pin_at(2, 20.0), pin_at(3, 30.0)];
        let kept_second = pins[1];
        let kept_third = pins[2];

        bring_pin_to_front(&mut pins, pin_id(1));
        assert_eq!(pin_ids(&pins), vec![pin_id(2), pin_id(3), pin_id(1)]);
        assert_eq!(pins[0].origin, kept_second.origin);
        assert_eq!(pins[1].origin, kept_third.origin);

        bring_pin_to_front(&mut pins, pin_id(1));
        assert_eq!(pin_ids(&pins), vec![pin_id(2), pin_id(3), pin_id(1)]);

        bring_pin_to_front(&mut pins, pin_id(9));
        assert_eq!(pin_ids(&pins), vec![pin_id(2), pin_id(3), pin_id(1)]);
    }

    #[test]
    fn pin_prune_drops_missing_ids_and_keeps_order() {
        let mut pins = vec![
            pin_at(1, 1.0),
            pin_at(2, 2.0),
            pin_at(3, 3.0),
            pin_at(4, 4.0),
        ];
        prune_pins(&mut pins, |id| id.index() == 1 || id.index() == 3);
        assert_eq!(pin_ids(&pins), vec![pin_id(1), pin_id(3)]);
        assert_eq!(pins[0].origin, point(px(1.0), px(2.0)));
        assert_eq!(pins[1].origin, point(px(3.0), px(4.0)));
    }

    #[test]
    fn pin_image_box_keeps_native_size_when_the_window_allows() {
        let box_ = pin_image_box(384.0, 688.0, 1600.0, 1000.0, 32.0, 148.0);
        assert!((box_.preview_height - 688.0).abs() < 1e-3);
        assert!((box_.card_width - 416.0).abs() < 1e-3);
        assert!(box_.card_width <= 1600.0);
        assert!(box_.card_height <= 1000.0);
        assert!((384.0 / 688.0 - 384.0 / box_.preview_height).abs() < 1e-4);
    }

    #[test]
    fn pin_image_box_shrinks_only_the_preview_and_keeps_aspect() {
        let box_ = pin_image_box(384.0, 688.0, 400.0, 500.0, 32.0, 148.0);
        let inner_w = box_.card_width - 32.0;
        assert!(box_.card_width <= 400.0 + 0.01);
        assert!(box_.card_height <= 500.0 + 0.01);
        assert!(box_.preview_height < 688.0);
        assert!((inner_w / box_.preview_height - 384.0 / 688.0).abs() < 1e-3);

        let wide = pin_image_box(2200.0, 1233.0, 1200.0, 800.0, 32.0, 148.0);
        let wide_inner = wide.card_width - 32.0;
        assert!(wide.card_width <= 1200.0 * 0.5 + 0.01);
        assert!(wide.card_height <= 800.0 + 0.01);
        assert!((wide_inner / wide.preview_height - 2200.0 / 1233.0).abs() < 1e-3);
        assert!(pin_param_width(240.0, 1200.0) - 240.0 < 1e-3);
        assert!((pin_param_width(240.0, 180.0) - 180.0).abs() < 1e-3);
    }

    #[test]
    fn pin_image_box_caps_card_width_at_half_the_window() {
        let safe_w = 1600.0;
        let box_ = pin_image_box(2200.0, 1233.0, safe_w, 1000.0, 32.0, 148.0);
        assert!(box_.card_width <= safe_w * 0.5 + 0.01);
        assert!(box_.card_height <= 1000.0 + 0.01);
        let inner_w = box_.card_width - 32.0;
        assert!((inner_w / box_.preview_height - 2200.0 / 1233.0).abs() < 1e-3);

        let narrow = pin_image_box(384.0, 688.0, safe_w, 1000.0, 32.0, 148.0);
        assert!((narrow.card_width - 416.0).abs() < 1e-3);
    }

    #[test]
    fn pin_box_clamp_keeps_the_whole_card_inside_the_window() {
        let stage = Bounds::new(point(px(0.0), px(0.0)), size(px(800.0), px(600.0)));
        let insets = Edges {
            top: px(40.0),
            right: px(16.0),
            bottom: px(24.0),
            left: px(64.0),
        };
        let origin = clamp_pin_box(point(px(700.0), px(500.0)), 200.0, 300.0, stage, insets);
        assert!(origin.x.as_f32() >= 64.0);
        assert!(origin.y.as_f32() >= 40.0);
        assert!(origin.x.as_f32() + 200.0 <= 800.0 - 16.0 + 0.01);
        assert!(origin.y.as_f32() + 300.0 <= 600.0 - 24.0 + 0.01);
    }

    #[test]
    fn pin_clamp_keeps_a_48px_square_inside_the_stage() {
        let insets = Edges {
            top: px(20.0),
            right: px(30.0),
            bottom: px(40.0),
            left: px(10.0),
        };
        let stage = Bounds::new(point(px(0.0), px(0.0)), size(px(400.0), px(300.0)));
        // Safe span is 360 by 240. The square's far corner sits at (322, 212).
        let outside = clamp_pin_origin(point(px(-50.0), px(500.0)), stage, insets);
        assert_eq!(outside, point(px(10.0), px(212.0)));

        let inside = point(px(100.0), px(80.0));
        assert_eq!(clamp_pin_origin(inside, stage, insets), inside);
        let far_corner = point(px(322.0), px(212.0));
        assert_eq!(clamp_pin_origin(far_corner, stage, insets), far_corner);

        let tiny = Bounds::new(point(px(0.0), px(0.0)), size(px(40.0), px(30.0)));
        let tight = Edges {
            top: px(8.0),
            right: px(4.0),
            bottom: px(6.0),
            left: px(12.0),
        };
        assert_eq!(
            clamp_pin_origin(point(px(100.0), px(-20.0)), tiny, tight),
            point(px(12.0), px(8.0))
        );
    }
}
