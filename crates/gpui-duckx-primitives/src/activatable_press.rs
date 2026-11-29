//! One-press handoff from an open popup to another activatable control.
//!
//! Outside-dismiss listeners run in the capture phase. Stopping propagation there
//! swallows the press, so the control under the cursor never sees it. Root views
//! call [`begin_activatable_frame`] once per frame. Buttons and popup triggers
//! register a hitbox while they paint. A later outside press is delivered when
//! that hitbox is the one under the cursor, and consumed otherwise.

use std::collections::HashMap;

use gpui::{
    AnyWindowHandle, App, Bounds, Global, HitboxBehavior, HitboxId, MouseButton, Pixels, Window, px,
};

/// Hitboxes painted this frame that should receive a press which also dismisses a popup.
#[derive(Default)]
struct ActivatablePresses {
    by_window: HashMap<AnyWindowHandle, Vec<HitboxId>>,
}

impl Global for ActivatablePresses {}

/// Clears this window's activatable hitboxes. Call at the start of the root view's
/// `render`, before children paint, so the next frame records a fresh set.
pub fn begin_activatable_frame(window: &Window, cx: &mut App) {
    cx.default_global::<ActivatablePresses>()
        .by_window
        .insert(window.window_handle(), Vec::new());
}

/// Records `bounds` as a control that should receive an outside-dismiss press.
pub(crate) fn remember_activatable_hitbox(
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
        return;
    }
    let id = window.insert_hitbox(bounds, HitboxBehavior::Normal).id;
    let handle = window.window_handle();
    cx.default_global::<ActivatablePresses>()
        .by_window
        .entry(handle)
        .or_default()
        .push(id);
}

/// Whether the current mouse position is over a control registered this frame.
pub fn outside_press_hits_activatable(window: &Window, cx: &App) -> bool {
    cx.try_global::<ActivatablePresses>()
        .and_then(|presses| presses.by_window.get(&window.window_handle()))
        .is_some_and(|ids| ids.iter().any(|id| id.is_hovered(window)))
}

/// `consume` keeps a press from reaching whatever is underneath.
/// A left press on a registered control is the exception: that control must see it.
pub fn should_consume_outside_press(
    consume: bool,
    button_is_left: bool,
    hits_activatable: bool,
) -> bool {
    if !consume {
        return false;
    }
    if button_is_left && hits_activatable {
        return false;
    }
    true
}

/// Stops propagation when [`should_consume_outside_press`] says the press stays here.
pub fn stop_outside_press(
    button: MouseButton,
    consume: bool,
    window: &Window,
    cx: &mut App,
) -> bool {
    let hits = outside_press_hits_activatable(window, cx);
    let stop = should_consume_outside_press(consume, button == MouseButton::Left, hits);
    if stop {
        cx.stop_propagation();
    }
    stop
}

#[cfg(test)]
mod tests {
    use super::should_consume_outside_press;

    #[test]
    fn left_press_on_an_activatable_control_is_delivered() {
        assert!(!should_consume_outside_press(true, true, true));
    }

    #[test]
    fn left_press_on_empty_space_is_consumed() {
        assert!(should_consume_outside_press(true, true, false));
    }

    #[test]
    fn non_left_press_stays_consumed_when_consuming() {
        assert!(should_consume_outside_press(true, false, true));
        assert!(should_consume_outside_press(true, false, false));
    }

    #[test]
    fn disabling_consume_always_delivers_the_press() {
        assert!(!should_consume_outside_press(false, true, false));
        assert!(!should_consume_outside_press(false, false, true));
    }
}
