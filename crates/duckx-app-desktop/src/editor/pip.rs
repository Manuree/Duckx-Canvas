//! Floating Picture-in-Picture (PIP) overlay management for [`Editor`].

use duckx_core::{AssetId, ObjectId, Payload, PipState, Transform2D, Vec2, Viewport};
use gpui::{
    AnyElement, App, AppContext, Bounds, Context, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, ParentElement, PathBuilder, Pixels, Point, SharedString, Styled, Window,
    WindowBackgroundAppearance, WindowBounds, WindowDecorations, WindowHandle, WindowKind,
    WindowOptions, canvas, div, point, px, size,
};
use gpui_duckx::{Density, Elevation, Frame, FrameTier, Icon, Text as UiText, Theme, to_hsla};

use super::Editor;
use crate::pip_native::{
    clamp_origin_to_virtual_screen, make_window_topmost, max_window_size_logical,
    set_window_bounds_topmost, set_window_clickthrough,
};
use crate::pip_window::{
    PipWindow, clamp_pip_scale, pip_base_size_for_image, pip_display_size_clamped,
};
use crate::project::project_visual_bounds;

const CASCADE_STEP_PX: f32 = 24.0;

pub(crate) struct PipOverlay {
    pub(crate) object_id: ObjectId,
    pub(crate) asset_id: AssetId,
    pub(crate) base_size: Vec2,
    pub(crate) has_texture: bool,
    pub(crate) window: WindowHandle<PipWindow>,
}

#[derive(Default)]
pub(crate) struct PipRuntimeState {
    overlays: Vec<PipOverlay>,
    pending: std::collections::HashSet<ObjectId>,
}

impl Editor {
    pub(crate) fn pip_is_active(&self, id: ObjectId) -> bool {
        self.pip.overlays.iter().any(|pip| pip.object_id == id)
    }

    pub(crate) fn pip_is_locked(&self, id: ObjectId, cx: &App) -> bool {
        self.pip
            .overlays
            .iter()
            .find(|pip| pip.object_id == id)
            .and_then(|pip| pip.window.read_with(cx, |win, _| win.locked()).ok())
            .unwrap_or(false)
    }

    pub(crate) fn pip_count(&self) -> usize {
        self.pip.overlays.len()
    }

    pub(crate) fn pip_active_assets(&self) -> Vec<AssetId> {
        self.pip.overlays.iter().map(|pip| pip.asset_id).collect()
    }

    pub(crate) fn toggle_pip_overlay(
        &mut self,
        id: ObjectId,
        anchor_screen: Option<Point<Pixels>>,
        main_window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.pip_is_active(id) {
            self.close_single_pip_overlay(id, cx);
        } else {
            self.open_pip_overlay(id, anchor_screen, main_window, cx);
        }
    }

    pub(crate) fn open_pip_overlay(
        &mut self,
        id: ObjectId,
        anchor_screen: Option<Point<Pixels>>,
        main_window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.pip_is_active(id) || self.pip.pending.contains(&id) {
            return;
        }
        let Some(Payload::Image(image)) = self.session.document().object_payload(id) else {
            return;
        };
        let Some(object) = self.session.document().object(id) else {
            return;
        };
        let transform = object.transform();
        let texture = self.images.uploaded(image.asset);
        let has_texture = texture.is_some();
        let base_size = pip_base_size_for_image(
            image.width * transform.scale.x.abs(),
            image.height * transform.scale.y.abs(),
            texture.as_deref(),
        );
        let base_w = base_size.width.as_f32();
        let base_h = base_size.height.as_f32();

        let max_size = max_window_size_logical(main_window.scale_factor());
        let initial_state = image.pip_state.unwrap_or_default().sanitized();
        let initial_scale = clamp_pip_scale(initial_state.scale, base_size, max_size);
        let win_size = pip_display_size_clamped(base_size, initial_scale, max_size);

        let raw_origin = if let Some(saved) = image.pip_state {
            let s = saved.sanitized();
            point(px(s.position.x), px(s.position.y))
        } else {
            let main_origin = main_window.bounds().origin;
            let mut candidate = if let Some(anchor) = anchor_screen {
                anchor
            } else if let Some(visual) = project_visual_bounds(&self.session, id) {
                point(
                    main_origin.x + visual.origin.x + visual.size.width + px(16.0),
                    main_origin.y + visual.origin.y,
                )
            } else {
                point(main_origin.x + px(64.0), main_origin.y + px(64.0))
            };
            for _ in 0..8 {
                let collides = self.pip.overlays.iter().any(|existing| {
                    existing
                        .window
                        .update(cx, |_, win, _| {
                            let o = win.bounds().origin;
                            (o.x - candidate.x).abs() < px(8.0)
                                && (o.y - candidate.y).abs() < px(8.0)
                        })
                        .unwrap_or(false)
                });
                if !collides {
                    break;
                }
                candidate.x += px(CASCADE_STEP_PX);
                candidate.y += px(CASCADE_STEP_PX);
            }
            candidate
        };

        let mut origin =
            clamp_origin_to_virtual_screen(raw_origin, win_size, main_window.scale_factor());
        if image.pip_state.is_none()
            && let Some(display) = main_window.display(cx)
        {
            let db = display.bounds();
            let ox = if win_size.width <= db.size.width {
                origin
                    .x
                    .clamp(db.origin.x, db.origin.x + db.size.width - win_size.width)
            } else {
                let cx_pt = (origin.x + win_size.width * 0.5)
                    .clamp(db.origin.x, db.origin.x + db.size.width);
                cx_pt - win_size.width * 0.5
            };
            let oy = if win_size.height <= db.size.height {
                origin
                    .y
                    .clamp(db.origin.y, db.origin.y + db.size.height - win_size.height)
            } else {
                let cy_pt = (origin.y + win_size.height * 0.5)
                    .clamp(db.origin.y, db.origin.y + db.size.height);
                cy_pt - win_size.height * 0.5
            };
            origin = point(ox, oy);
        }

        let target_bounds = Bounds {
            origin,
            size: win_size,
        };
        let center = target_bounds.center();
        let display_id = cx
            .displays()
            .into_iter()
            .find(|d| d.bounds().contains(&center))
            .or_else(|| main_window.display(cx))
            .map(|d| d.id());

        let editor_weak = cx.entity().downgrade();
        let asset_id = image.asset;

        self.pip.pending.insert(id);
        let open_task = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(target_bounds)),
                titlebar: None,
                focus: false,
                show: true,
                kind: WindowKind::PopUp,
                is_movable: false,
                display_id,
                window_background: WindowBackgroundAppearance::Transparent,
                window_min_size: Some(size(px(1.0), px(1.0))),
                window_decorations: Some(WindowDecorations::Client),
                ..Default::default()
            },
            move |window, cx| {
                make_window_topmost(window);
                let actual_max_size = max_window_size_logical(window.scale_factor());
                let actual_scale =
                    clamp_pip_scale(initial_state.scale, base_size, actual_max_size);
                let actual_size =
                    pip_display_size_clamped(base_size, actual_scale, actual_max_size);
                set_window_bounds_topmost(window, origin, actual_size, cx.foreground_executor());
                let effective_state = PipState {
                    scale: actual_scale,
                    ..initial_state
                };
                let initial_bounds = Bounds {
                    origin,
                    size: actual_size,
                };
                let pip_view = cx.new(|cx| {
                    PipWindow::new(
                        id,
                        asset_id,
                        texture.clone(),
                        base_size,
                        effective_state,
                        Some(initial_bounds),
                        editor_weak.clone(),
                        cx,
                    )
                });
                if effective_state.locked {
                    set_window_clickthrough(window, true);
                }
                pip_view
            },
        );
        cx.spawn(async move |this, cx| {
            let res = open_task.await;
            let _ = this.update(cx, |editor, cx| {
                let was_pending = editor.pip.pending.remove(&id);
                match res {
                    Ok(window_handle) => {
                        if !was_pending || editor.pip_is_active(id) {
                            let _ = window_handle.update(cx, |_, window, _| window.remove_window());
                        } else {
                            editor.pip.overlays.push(PipOverlay {
                                object_id: id,
                                asset_id,
                                base_size: Vec2::new(base_w, base_h),
                                has_texture,
                                window: window_handle,
                            });
                            cx.notify();
                        }
                    }
                    Err(err) => {
                        log::warn!("failed to open PIP overlay: {err:#}");
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn close_single_pip_overlay(&mut self, id: ObjectId, cx: &mut Context<Self>) {
        self.pip.pending.remove(&id);
        let Some(pos) = self.pip.overlays.iter().position(|pip| pip.object_id == id) else {
            return;
        };
        let pip = self.pip.overlays.remove(pos);
        let mut final_state = None;
        let _ = pip.window.update(cx, |pip_window, window, _| {
            final_state = Some(pip_window.snapshot_state(window));
            pip_window.prepare_close(window);
            window.remove_window();
        });
        if let Some(state) = final_state {
            let _ = self.session.set_image_pip_state(id, Some(state));
        }
        cx.notify();
    }

    pub(crate) fn close_all_pip_overlays(&mut self, cx: &mut Context<Self>) {
        self.pip.pending.clear();
        if self.pip.overlays.is_empty() {
            return;
        }
        let overlays = std::mem::take(&mut self.pip.overlays);
        for pip in overlays {
            let mut final_state = None;
            let _ = pip.window.update(cx, |pip_window, window, _| {
                final_state = Some(pip_window.snapshot_state(window));
                pip_window.prepare_close(window);
                window.remove_window();
            });
            if let Some(state) = final_state {
                let _ = self.session.set_image_pip_state(pip.object_id, Some(state));
            }
        }
        cx.notify();
    }

    pub(crate) fn toggle_pip_lock(&mut self, id: ObjectId, cx: &mut Context<Self>) {
        let Some(pip) = self.pip.overlays.iter().find(|pip| pip.object_id == id) else {
            return;
        };
        let window_handle = pip.window;
        let mut updated: Option<PipState> = None;
        let _ = window_handle.update(cx, |pip_window, window, cx| {
            let next_locked = !pip_window.locked();
            pip_window.set_locked(next_locked, window, cx);
            updated = Some(pip_window.snapshot_state(window));
        });
        if let Some(state) = updated {
            let _ = self.session.set_image_pip_state(id, Some(state));
            if state.locked {
                self.show_toast(
                    gpui_duckx::SnackbarKind::Info,
                    "PIP locked (click-through) — unlock from canvas",
                    cx,
                );
            } else {
                self.show_toast(gpui_duckx::SnackbarKind::Info, "PIP unlocked", cx);
            }
            cx.notify();
        }
    }

    pub(crate) fn reset_pip_overlay(&mut self, id: ObjectId, cx: &mut Context<Self>) {
        let Some(pip) = self.pip.overlays.iter().find(|pip| pip.object_id == id) else {
            return;
        };
        let window_handle = pip.window;
        let mut updated: Option<PipState> = None;
        let _ = window_handle.update(cx, |pip_window, window, cx| {
            pip_window.reset(window, cx);
            updated = Some(pip_window.snapshot_state(window));
        });
        if let Some(state) = updated {
            let _ = self.session.set_image_pip_state(id, Some(state));
            cx.notify();
        }
    }

    pub(crate) fn sync_all_pip_states_to_document(&mut self, cx: &mut Context<Self>) {
        for idx in 0..self.pip.overlays.len() {
            let object_id = self.pip.overlays[idx].object_id;
            let window_handle = self.pip.overlays[idx].window;
            let state = window_handle
                .update(cx, |pip_window, window, _| {
                    pip_window.snapshot_state(window)
                })
                .ok();
            if let Some(state) = state {
                let _ = self.session.set_image_pip_state(object_id, Some(state));
            }
        }
    }

    pub(crate) fn sync_single_pip_state_from_window(
        &mut self,
        id: ObjectId,
        state: PipState,
        locked_changed_to: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        let _ = self.session.set_image_pip_state(id, Some(state));
        if locked_changed_to == Some(true) {
            self.show_toast(
                gpui_duckx::SnackbarKind::Info,
                "PIP locked (click-through) — unlock from canvas",
                cx,
            );
        }
        cx.notify();
    }

    pub(crate) fn on_pip_window_closed(
        &mut self,
        id: ObjectId,
        final_state: Option<PipState>,
        cx: &mut Context<Self>,
    ) {
        self.pip.overlays.retain(|pip| pip.object_id != id);
        if let Some(state) = final_state {
            let _ = self.session.set_image_pip_state(id, Some(state));
        }
        cx.notify();
    }

    pub(crate) fn reconcile_pip_windows(&mut self, cx: &mut Context<Self>) {
        if self.pip.overlays.is_empty() {
            return;
        }
        let mut dead_ids = Vec::new();
        for pip in &self.pip.overlays {
            let valid = matches!(
                self.session.document().object_payload(pip.object_id),
                Some(Payload::Image(_))
            );
            if !valid {
                dead_ids.push(pip.object_id);
            }
        }
        for id in dead_ids {
            if let Some(pos) = self.pip.overlays.iter().position(|p| p.object_id == id) {
                let pip = self.pip.overlays.remove(pos);
                let _ = pip.window.update(cx, |pip_window, window, _| {
                    pip_window.prepare_close(window);
                    window.remove_window();
                });
            }
        }
    }

    pub(crate) fn sync_pip_window_textures(
        &mut self,
        _main_window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reconcile_pip_windows(cx);
        if self.pip.overlays.is_empty() {
            return;
        }
        let mut stale_windows = Vec::new();
        for idx in 0..self.pip.overlays.len() {
            let object_id = self.pip.overlays[idx].object_id;
            let Some(Payload::Image(image)) = self.session.document().object_payload(object_id)
            else {
                continue;
            };
            let Some(object) = self.session.document().object(object_id) else {
                continue;
            };
            let t = object.transform();
            let tex = self.images.uploaded(image.asset);
            let has_tex = tex.is_some();
            let base_size = pip_base_size_for_image(
                image.width * t.scale.x.abs(),
                image.height * t.scale.y.abs(),
                tex.as_deref(),
            );
            let base_w = base_size.width.as_f32();
            let base_h = base_size.height.as_f32();

            let overlay = &self.pip.overlays[idx];
            let needs_update = overlay.asset_id != image.asset
                || overlay.has_texture != has_tex
                || (overlay.base_size.x - base_w).abs() > 0.5
                || (overlay.base_size.y - base_h).abs() > 0.5;
            if !needs_update {
                continue;
            }

            let window_handle = overlay.window;
            let res = window_handle.update(cx, |pip_window, window, cx| {
                pip_window.update_source(image.asset, tex.clone(), base_size, window, cx);
            });
            if res.is_ok() {
                self.pip.overlays[idx].asset_id = image.asset;
                self.pip.overlays[idx].has_texture = has_tex;
                self.pip.overlays[idx].base_size = Vec2::new(base_w, base_h);
            } else {
                stale_windows.push(object_id);
            }
        }
        if !stale_windows.is_empty() {
            self.pip
                .overlays
                .retain(|pip| !stale_windows.contains(&pip.object_id));
        }
    }

    pub(crate) fn notify_pip_windows_theme(&self, cx: &mut Context<Self>) {
        for pip in &self.pip.overlays {
            let _ = pip.window.update(cx, |_, _, cx| {
                cx.notify();
            });
        }
    }

    pub(crate) fn pip_highlights_stage_layer(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.pip.overlays.is_empty() {
            return None;
        }
        let viewport = self.session.context().viewport();
        let screen = viewport.screen_size();
        let doc = self.session.document();
        let badge_h = density.sizes().button_sm;
        let pad_x = density.sizes().inset_x_compact;
        let gap = theme.frame.gap(FrameTier::Small);

        type VisiblePipBadge = (ObjectId, [Point<Pixels>; 4], f32, f32, bool);
        let mut visible: Vec<VisiblePipBadge> = Vec::new();
        for pip in &self.pip.overlays {
            let id = pip.object_id;
            let Some(object) = doc.object(id) else {
                continue;
            };
            let Some(payload @ Payload::Image(_)) = doc.object_payload(id) else {
                continue;
            };
            let corners = pip_highlight_corners(viewport, object.transform(), payload.size(), 2.0);
            let mut min_x = f32::INFINITY;
            let mut min_y = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            for pt in &corners {
                let x = pt.x.as_f32();
                let y = pt.y.as_f32();
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
            if max_x < -40.0 || min_x > screen.x + 40.0 || max_y < -40.0 || min_y > screen.y + 40.0
            {
                continue;
            }
            let locked = self.pip_is_locked(id, cx);
            visible.push((id, corners, min_x, min_y, locked));
        }

        if visible.is_empty() {
            return None;
        }

        let outline_corners: Vec<[Point<Pixels>; 4]> = visible
            .iter()
            .map(|(_, corners, _, _, _)| *corners)
            .collect();
        let halo_color = to_hsla(theme.accent.opacity(0.24));
        let stroke_color = to_hsla(theme.accent.opacity(0.92));

        let outlines = canvas(
            move |_, _, _| {},
            move |bounds, _, window, _| {
                for corners in &outline_corners {
                    let pts: [Point<Pixels>; 4] = [
                        bounds.origin + corners[0],
                        bounds.origin + corners[1],
                        bounds.origin + corners[2],
                        bounds.origin + corners[3],
                    ];
                    for (width, color) in [(px(5.0), halo_color), (px(2.0), stroke_color)] {
                        let mut stroke_path = PathBuilder::stroke(width);
                        stroke_path.move_to(pts[0]);
                        stroke_path.line_to(pts[1]);
                        stroke_path.line_to(pts[2]);
                        stroke_path.line_to(pts[3]);
                        stroke_path.close();
                        if let Ok(path) = stroke_path.build() {
                            window.paint_path(path, color);
                        }
                    }
                }
            },
        )
        .size_full()
        .absolute()
        .inset_0();

        let view = cx.entity();
        let mut badges = Vec::with_capacity(visible.len());
        for (id, _, min_x, min_y, locked) in visible {
            let mut inner = div()
                .h_full()
                .px(px(pad_x))
                .flex()
                .items_center()
                .gap(px(gap))
                .child(
                    Icon::new("picture-in-picture")
                        .size(px(12.0))
                        .color(theme.button.active_fg),
                )
                .child(
                    UiText::new("PIP")
                        .xs()
                        .semibold()
                        .color(theme.button.active_fg)
                        .nowrap()
                        .theme(theme.clone()),
                );
            if locked {
                inner = inner.child(
                    Icon::new("lock")
                        .size(px(11.0))
                        .color(theme.button.active_fg),
                );
            }

            let pill = Frame::small()
                .row()
                .align_center()
                .height(px(badge_h))
                .fill(theme.button.active_bg)
                .border_color(theme.accent)
                .elevation(Elevation::Floating)
                .theme(theme.clone())
                .density(density)
                .child(inner);

            let view = view.clone();
            let badge = div()
                .id(SharedString::from(format!(
                    "canvas-pip-badge-{}",
                    id.index()
                )))
                .absolute()
                .left(px(min_x))
                .top(px(min_y - badge_h - 6.0))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    view.update(cx, |this, cx| {
                        this.session.select_only(id);
                        cx.notify();
                    });
                })
                .child(pill);
            badges.push(badge);
        }

        Some(
            div()
                .absolute()
                .inset_0()
                .child(outlines)
                .children(badges)
                .into_any_element(),
        )
    }
}

/// Computes the 4 oriented screen-space highlight corners around an image object,
/// expanded outward by `outset_px` pixels on each edge.
pub(crate) fn pip_highlight_corners(
    viewport: Viewport,
    transform: Transform2D,
    local_size: Vec2,
    outset_px: f32,
) -> [Point<Pixels>; 4] {
    let zoom = viewport.zoom();
    let screen_w = (local_size.x * transform.scale.x).abs() * zoom;
    let screen_h = (local_size.y * transform.scale.y).abs() * zoom;
    let center = viewport.world_to_screen(Vec2::new(
        transform.translation.x + local_size.x * 0.5,
        transform.translation.y + local_size.y * 0.5,
    ));
    let hw = screen_w * 0.5 + outset_px;
    let hh = screen_h * 0.5 + outset_px;
    let (sin, cos) = transform.rotation.sin_cos();
    let locals = [(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)];
    locals.map(|(lx, ly)| {
        let rx = lx * cos - ly * sin;
        let ry = lx * sin + ly * cos;
        point(px(center.x + rx), px(center.y + ry))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pip_highlight_corners_expands_axis_aligned_and_rotated_boxes() {
        let mut viewport = Viewport::new(Vec2::new(800.0, 600.0));
        viewport.set_pan(Vec2::new(400.0, 300.0));
        viewport.set_zoom(1.0);

        let local = Vec2::new(100.0, 60.0);
        let unrotated = pip_highlight_corners(viewport, Transform2D::IDENTITY, local, 2.0);
        assert_eq!(unrotated[0], point(px(-2.0), px(-2.0)));
        assert_eq!(unrotated[1], point(px(102.0), px(-2.0)));
        assert_eq!(unrotated[2], point(px(102.0), px(62.0)));
        assert_eq!(unrotated[3], point(px(-2.0), px(62.0)));

        let rotated = pip_highlight_corners(
            viewport,
            Transform2D {
                translation: Vec2::ZERO,
                rotation: std::f32::consts::FRAC_PI_2,
                scale: Vec2::new(1.0, 1.0),
            },
            local,
            2.0,
        );
        // Center is (50, 30); rotated half-extents are 32 (X) and 52 (Y).
        assert!((rotated[0].x.as_f32() - 82.0).abs() < 1e-3);
        assert!((rotated[0].y.as_f32() - (-22.0)).abs() < 1e-3);
        assert!((rotated[2].x.as_f32() - 18.0).abs() < 1e-3);
        assert!((rotated[2].y.as_f32() - 82.0).abs() < 1e-3);
    }
}
