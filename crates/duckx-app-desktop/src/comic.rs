//! Interactive Comic Grid authoring & panel editing handlers for [`Editor`].

use std::f32::consts::FRAC_PI_4;
use std::path::PathBuf;

use duckx_core::{
    Aabb, AddObject, AssignComicPanelImages, ClipboardBundle, ClipboardEffects, ClipboardObject,
    ComicGrid, ComicLayoutPreset, ComicNode, ComicPoly, CommittedEdit, EditorMode, Image,
    NewObject, ObjectId, OpResult, Payload, SetComicGrid, Text, TextAlign, ToolKind, Transform2D,
    Vec2, clamp_content_offset, inset_poly, line_to_cut_params, poly_aabb, poly_centroid,
    seam_line_for_panel, seam_segment_on_poly,
};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, PathBuilder, Pixels, Point, Styled, Window,
    canvas, div, point, px,
};
use gpui_duckx::{
    CanvasHandle, CanvasPointer, Color, Density, GestureKeys, SnackbarKind, Theme, to_hsla,
};

use crate::editor::{Drag, Editor, read_image};
use crate::platform_host::GpuiClipboardHost;
use crate::project::{comic_local_to_screen, screen_to_comic_local};

/// Active sub-tool inside [`EditorMode::EditComicGrid`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ComicEditTool {
    #[default]
    Split,
    Move,
}

#[derive(Default)]
pub(crate) struct ComicEditState {
    pub(crate) tool: ComicEditTool,
    pub(crate) selected_leaf: Option<u32>,
    pub(crate) selected_cut: Option<u32>,
    pub(crate) hover_leaf: Option<u32>,
    pub(crate) hover_cut: Option<u32>,
    pub(crate) pending_image_pick: bool,
    pub(crate) layout_popover_open: bool,
}

impl ComicEditState {
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn close_popovers(&mut self) {
        self.layout_popover_open = false;
        self.pending_image_pick = false;
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ComicKnifeDrag {
    pub(crate) id: ObjectId,
    pub(crate) leaf_id: u32,
    pub(crate) start_local: Vec2,
    pub(crate) current_local: Vec2,
    pub(crate) snapped: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ComicSeamDragKind {
    EndpointA,
    EndpointB,
    Body,
}

#[derive(Clone, Debug)]
pub(crate) struct ComicSeamDrag {
    pub(crate) id: ObjectId,
    pub(crate) cut_id: u32,
    pub(crate) kind: ComicSeamDragKind,
    pub(crate) parent_poly: ComicPoly,
    pub(crate) orig_a: (f32, f32),
    pub(crate) orig_b: (f32, f32),
    pub(crate) start_local: Vec2,
}

#[derive(Clone, Debug)]
pub(crate) struct ComicContentDrag {
    pub(crate) id: ObjectId,
    pub(crate) leaf_id: u32,
    pub(crate) start_local: Vec2,
    pub(crate) orig_offset: (f32, f32),
    pub(crate) img_w: f32,
    pub(crate) img_h: f32,
}

fn snap_45_ray(origin: Vec2, target: Vec2) -> Vec2 {
    let dx = target.x - origin.x;
    let dy = target.y - origin.y;
    let len = dx.hypot(dy);
    if len < 1e-4 {
        return target;
    }
    let angle = (dy.atan2(dx) / FRAC_PI_4).round() * FRAC_PI_4;
    let (sin_a, cos_a) = angle.sin_cos();
    Vec2::new(origin.x + cos_a * len, origin.y + sin_a * len)
}

struct DashedSegmentStyle {
    dash_px: f32,
    gap_px: f32,
    width: Pixels,
    color: gpui::Hsla,
}

fn paint_dashed_segment(
    origin: Point<Pixels>,
    a: Point<Pixels>,
    b: Point<Pixels>,
    style: DashedSegmentStyle,
    window: &mut Window,
) {
    let DashedSegmentStyle {
        dash_px,
        gap_px,
        width,
        color,
    } = style;
    let dx = (b.x - a.x).as_f32();
    let dy = (b.y - a.y).as_f32();
    let len = dx.hypot(dy);
    if len < 0.5 {
        return;
    }
    let ux = dx / len;
    let uy = dy / len;
    let step = (dash_px + gap_px).max(1.0);
    let mut path = PathBuilder::stroke(width);
    let mut d = 0.0;
    while d < len {
        let end = (d + dash_px).min(len);
        path.move_to(point(
            origin.x + a.x + px(ux * d),
            origin.y + a.y + px(uy * d),
        ));
        path.line_to(point(
            origin.x + a.x + px(ux * end),
            origin.y + a.y + px(uy * end),
        ));
        d += step;
    }
    if let Ok(built) = path.build() {
        window.paint_path(built, color);
    }
}

impl Editor {
    pub(crate) fn active_comic_grid_id(&self) -> Option<ObjectId> {
        let id = self.session.context().selection().active()?;
        matches!(
            self.session.document().object_payload(id),
            Some(Payload::ComicGrid(_))
        )
        .then_some(id)
    }

    pub(crate) fn is_comic_edit_mode(&self) -> bool {
        self.session.context().mode() == EditorMode::EditComicGrid
            && self.active_comic_grid_id().is_some()
    }

    pub(crate) fn enter_comic_edit_mode(&mut self, id: ObjectId) {
        if !matches!(
            self.session.document().object_payload(id),
            Some(Payload::ComicGrid(_))
        ) {
            return;
        }
        self.session.select_only(id);
        self.session.set_mode(EditorMode::EditComicGrid);
        self.clear_comic_edit_state();
    }

    pub(crate) fn exit_comic_edit_mode(&mut self) {
        if self.session.context().mode() == EditorMode::EditComicGrid {
            self.session.set_mode(EditorMode::Object);
        }
        self.clear_comic_edit_state();
    }

    pub(crate) fn clear_comic_edit_state(&mut self) {
        self.comic.clear();
    }

    pub(crate) fn add_comic_grid_in_box(
        &mut self,
        translation: Vec2,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) {
        let mut grid = ComicGrid::with_size(
            width.max(ComicGrid::MIN_SIZE),
            height.max(ComicGrid::MIN_SIZE),
        );
        let style = &self.styles.recent.comic_grid;
        grid.fill = style.fill;
        grid.stroke = style.stroke;
        grid.border_width = style.border_width;
        grid.corner_radius = style.radius;
        grid.gap = style.gap;

        let name = format!("Comic Grid {}", self.session.document().object_count() + 1);
        let parent = self.session.isolated_group();
        let added = self.session.exec(AddObject {
            name,
            object: NewObject::ComicGrid(grid),
            transform: Transform2D {
                translation,
                ..Transform2D::IDENTITY
            },
            parent,
        });
        if let OpResult::Done(id) = added {
            self.session.select_only(id);
        }
        self.session.set_mode(EditorMode::Object);
        self.session.set_tool(ToolKind::Select);
        cx.notify();
    }

    pub(crate) fn edit_active_comic_grid(
        &mut self,
        coalesce: bool,
        cx: &mut Context<Self>,
        mutate: impl FnOnce(&mut ComicGrid),
    ) {
        let Some(id) = self.active_comic_grid_id() else {
            return;
        };
        let Some(Payload::ComicGrid(before)) = self.session.document().object_payload(id) else {
            return;
        };
        let mut after = before.clone();
        mutate(&mut after);
        if after == before {
            return;
        }
        if self
            .session
            .exec(SetComicGrid {
                id,
                grid: after,
                coalesce,
            })
            .is_done()
        {
            self.checkpoint_recent_style(id);
            if coalesce {
                self.note_comic_interaction(cx);
            }
            cx.notify();
        }
    }

    /// Applies a grid style edit to every selected comic when the selection is only comics.
    pub(crate) fn edit_selected_comic_grids(
        &mut self,
        coalesce: bool,
        cx: &mut Context<Self>,
        mut mutate: impl FnMut(&mut ComicGrid),
    ) {
        let Some(ids) =
            self.uniform_selected_ids(|payload| matches!(payload, Payload::ComicGrid(_)))
        else {
            self.edit_active_comic_grid(coalesce, cx, mutate);
            return;
        };
        if ids.len() <= 1 {
            self.edit_active_comic_grid(coalesce, cx, mutate);
            return;
        }
        let mut updates = Vec::new();
        for id in ids {
            let Some(Payload::ComicGrid(before)) = self.session.document().object_payload(id)
            else {
                continue;
            };
            let mut after = before.clone();
            mutate(&mut after);
            if after != before {
                updates.push((id, Payload::ComicGrid(after)));
            }
        }
        if coalesce && !updates.is_empty() {
            self.note_comic_interaction(cx);
        }
        self.commit_style_updates(updates, coalesce, cx);
    }

    pub(crate) fn apply_comic_layout_preset(
        &mut self,
        preset: ComicLayoutPreset,
        cx: &mut Context<Self>,
    ) {
        self.comic.selected_leaf = None;
        self.comic.selected_cut = None;
        self.comic.pending_image_pick = false;
        self.comic.layout_popover_open = false;
        self.edit_selected_comic_grids(false, cx, |grid| grid.apply_layout_preset(preset));
    }

    pub(crate) fn try_begin_comic_interaction(
        &mut self,
        pointer: CanvasPointer,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.is_comic_edit_mode() {
            return false;
        }
        let Some(id) = self.active_comic_grid_id() else {
            return false;
        };
        let Some(object) = self.session.document().object(id) else {
            return false;
        };
        let Some(Payload::ComicGrid(grid)) = self.session.document().object_payload(id) else {
            return false;
        };

        let viewport = self.session.context().viewport();
        let transform = object.transform();
        let local = screen_to_comic_local(&grid, transform, viewport, pointer.position);
        let eval = grid.evaluate();
        let avg_scale = ((transform.scale.x.abs() + transform.scale.y.abs()) * 0.5).max(0.01);
        let threshold = (12.0 / (viewport.zoom() * avg_scale)).max(6.0);

        match self.comic.tool {
            ComicEditTool::Split => {
                if let Some((cut_id, is_a, _fixed)) = grid.hit_seam_endpoint(local, threshold)
                    && let Some(seam) = eval.seams.iter().find(|s| s.cut_id == cut_id)
                {
                    if !self
                        .session
                        .invoke_payload_edit(id, CommittedEdit::ComicGrid)
                        .is_done()
                    {
                        return false;
                    }
                    self.comic.selected_cut = Some(cut_id);
                    self.comic.selected_leaf = None;
                    self.comic.pending_image_pick = false;
                    self.drag = Some(Drag::ComicSeam(ComicSeamDrag {
                        id,
                        cut_id,
                        kind: if is_a {
                            ComicSeamDragKind::EndpointA
                        } else {
                            ComicSeamDragKind::EndpointB
                        },
                        parent_poly: seam.parent_poly.clone(),
                        orig_a: seam.a,
                        orig_b: seam.b,
                        start_local: local,
                    }));
                    cx.notify();
                    return true;
                }
                if let Some(cut_id) = grid.hit_seam_id(local, threshold)
                    && let Some(seam) = eval.seams.iter().find(|s| s.cut_id == cut_id)
                {
                    if !self
                        .session
                        .invoke_payload_edit(id, CommittedEdit::ComicGrid)
                        .is_done()
                    {
                        return false;
                    }
                    self.comic.selected_cut = Some(cut_id);
                    self.comic.selected_leaf = None;
                    self.comic.pending_image_pick = false;
                    self.drag = Some(Drag::ComicSeam(ComicSeamDrag {
                        id,
                        cut_id,
                        kind: ComicSeamDragKind::Body,
                        parent_poly: seam.parent_poly.clone(),
                        orig_a: seam.a,
                        orig_b: seam.b,
                        start_local: local,
                    }));
                    cx.notify();
                    return true;
                }
                if let Some(leaf_id) = grid.hit_leaf_id(local) {
                    self.comic.pending_image_pick = false;
                    self.drag = Some(Drag::ComicKnife(ComicKnifeDrag {
                        id,
                        leaf_id,
                        start_local: local,
                        current_local: local,
                        snapped: pointer.shift,
                    }));
                    cx.notify();
                    return true;
                }
                false
            }
            ComicEditTool::Move => {
                let Some(leaf_id) = grid.hit_leaf_id(local) else {
                    return false;
                };
                self.comic.selected_leaf = Some(leaf_id);
                self.comic.selected_cut = None;
                self.comic.pending_image_pick = false;
                if let Some(asset) = grid.leaf_image(leaf_id)
                    && let Some(decoded) = self.images.decoded(asset)
                {
                    if !self
                        .session
                        .invoke_payload_edit(id, CommittedEdit::ComicGrid)
                        .is_done()
                    {
                        return false;
                    }
                    let (orig_offset, _) = grid
                        .leaf_content_transform(leaf_id)
                        .unwrap_or(((0.0, 0.0), 1.0));
                    self.drag = Some(Drag::ComicContent(ComicContentDrag {
                        id,
                        leaf_id,
                        start_local: local,
                        orig_offset,
                        img_w: decoded.width as f32,
                        img_h: decoded.height as f32,
                    }));
                }
                cx.notify();
                true
            }
        }
    }

    pub(crate) fn update_comic_knife_drag(
        &mut self,
        drag: &mut ComicKnifeDrag,
        at: Point<Pixels>,
        keys: GestureKeys,
    ) {
        let Some(object) = self.session.document().object(drag.id) else {
            return;
        };
        let Some(Payload::ComicGrid(grid)) = self.session.document().object_payload(drag.id) else {
            return;
        };
        let local = screen_to_comic_local(
            &grid,
            object.transform(),
            self.session.context().viewport(),
            at,
        );
        drag.snapped = keys.shift;
        drag.current_local = if keys.shift {
            snap_45_ray(drag.start_local, local)
        } else {
            local
        };
    }

    pub(crate) fn finish_comic_knife_drag(&mut self, drag: ComicKnifeDrag) {
        let dist = (drag.current_local.x - drag.start_local.x)
            .hypot(drag.current_local.y - drag.start_local.y);
        if dist < 8.0 {
            self.comic.selected_leaf = Some(drag.leaf_id);
            self.comic.selected_cut = None;
            return;
        }
        let Some(Payload::ComicGrid(mut grid)) = self.session.document().object_payload(drag.id)
        else {
            return;
        };
        let eval = grid.evaluate();
        let Some(leaf) = eval.leaves.iter().find(|l| l.node_id == drag.leaf_id) else {
            return;
        };
        let (vertical, angle_deg, t) = line_to_cut_params(
            &leaf.polygon,
            (drag.start_local.x, drag.start_local.y),
            (drag.current_local.x, drag.current_local.y),
        );
        if let Some(new_cut_id) =
            grid.root
                .split_leaf(drag.leaf_id, vertical, angle_deg, t, &mut grid.next_node_id)
            && self
                .session
                .exec(SetComicGrid {
                    id: drag.id,
                    grid,
                    coalesce: false,
                })
                .is_done()
        {
            self.comic.selected_cut = Some(new_cut_id);
            self.comic.selected_leaf = None;
        }
    }

    pub(crate) fn update_comic_seam_drag(
        &mut self,
        drag: &ComicSeamDrag,
        at: Point<Pixels>,
        keys: GestureKeys,
    ) {
        let Some(object) = self.session.document().object(drag.id) else {
            return;
        };
        let Some(Payload::ComicGrid(mut grid)) = self.session.document().object_payload(drag.id)
        else {
            return;
        };
        let local = screen_to_comic_local(
            &grid,
            object.transform(),
            self.session.context().viewport(),
            at,
        );
        let (p0, p1) = match drag.kind {
            ComicSeamDragKind::EndpointA => {
                let fixed = Vec2::new(drag.orig_b.0, drag.orig_b.1);
                let moved = if keys.shift {
                    snap_45_ray(fixed, local)
                } else {
                    local
                };
                ((moved.x, moved.y), drag.orig_b)
            }
            ComicSeamDragKind::EndpointB => {
                let fixed = Vec2::new(drag.orig_a.0, drag.orig_a.1);
                let moved = if keys.shift {
                    snap_45_ray(fixed, local)
                } else {
                    local
                };
                (drag.orig_a, (moved.x, moved.y))
            }
            ComicSeamDragKind::Body => {
                let mut dx = local.x - drag.start_local.x;
                let mut dy = local.y - drag.start_local.y;
                if keys.shift {
                    if dx.abs() >= dy.abs() {
                        dy = 0.0;
                    } else {
                        dx = 0.0;
                    }
                }
                (
                    (drag.orig_a.0 + dx, drag.orig_a.1 + dy),
                    (drag.orig_b.0 + dx, drag.orig_b.1 + dy),
                )
            }
        };
        let (new_vertical, new_angle_deg, new_t) = line_to_cut_params(&drag.parent_poly, p0, p1);
        if let Some(ComicNode::Cut {
            vertical,
            angle_deg,
            t,
            ..
        }) = grid.root.find_mut(drag.cut_id)
        {
            *vertical = new_vertical;
            *angle_deg = new_angle_deg.clamp(-45.0, 45.0);
            *t = new_t.clamp(0.05, 0.95);
            let _ = self.session.modal_update_payload(Payload::ComicGrid(grid));
        }
    }

    pub(crate) fn finish_comic_seam_drag(&mut self, _drag: ComicSeamDrag) {
        let _ = self.session.modal_confirm();
    }

    pub(crate) fn update_comic_content_drag(&mut self, drag: &ComicContentDrag, at: Point<Pixels>) {
        let Some(object) = self.session.document().object(drag.id) else {
            return;
        };
        let Some(Payload::ComicGrid(mut grid)) = self.session.document().object_payload(drag.id)
        else {
            return;
        };
        let local = screen_to_comic_local(
            &grid,
            object.transform(),
            self.session.context().viewport(),
            at,
        );
        let dx = local.x - drag.start_local.x;
        let dy = local.y - drag.start_local.y;
        let eval = grid.evaluate();
        let Some(leaf) = eval.leaves.iter().find(|l| l.node_id == drag.leaf_id) else {
            return;
        };
        let half_stroke = (grid.border_width * 0.5).max(0.0);
        let inset = inset_poly(&leaf.polygon, half_stroke);
        let (xmin, ymin, xmax, ymax) = if inset.len() >= 3 {
            poly_aabb(&inset)
        } else {
            poly_aabb(&leaf.polygon)
        };
        let aw = (xmax - xmin).max(1.0);
        let ah = (ymax - ymin).max(1.0);
        let raw = (drag.orig_offset.0 + dx, drag.orig_offset.1 + dy);
        let clamped = clamp_content_offset(aw, ah, drag.img_w, drag.img_h, leaf.content_scale, raw);
        if grid.set_leaf_content_transform(drag.leaf_id, clamped, leaf.content_scale) {
            let _ = self.session.modal_update_payload(Payload::ComicGrid(grid));
        }
    }

    pub(crate) fn finish_comic_content_drag(&mut self, _drag: ComicContentDrag) {
        let _ = self.session.modal_confirm();
    }

    pub(crate) fn update_comic_hover(&mut self, screen: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(id) = self.active_comic_grid_id() else {
            return;
        };
        let Some(object) = self.session.document().object(id) else {
            return;
        };
        let Some(Payload::ComicGrid(grid)) = self.session.document().object_payload(id) else {
            return;
        };
        let viewport = self.session.context().viewport();
        let transform = object.transform();
        let local = screen_to_comic_local(&grid, transform, viewport, screen);
        let avg_scale = ((transform.scale.x.abs() + transform.scale.y.abs()) * 0.5).max(0.01);
        let threshold = (12.0 / (viewport.zoom() * avg_scale)).max(6.0);

        let next_cut = if self.comic.tool == ComicEditTool::Split {
            grid.hit_seam_id(local, threshold)
        } else {
            None
        };
        let next_leaf = if next_cut.is_none() {
            grid.hit_leaf_id(local)
        } else {
            None
        };
        if next_cut != self.comic.hover_cut || next_leaf != self.comic.hover_leaf {
            self.comic.hover_cut = next_cut;
            self.comic.hover_leaf = next_leaf;
            cx.notify();
        }
    }

    pub(crate) fn try_scroll_comic_panel_content(
        &mut self,
        at: Point<Pixels>,
        delta: f32,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.is_comic_edit_mode() || self.comic.tool != ComicEditTool::Move {
            return false;
        }
        let Some(id) = self.active_comic_grid_id() else {
            return false;
        };
        let Some(object) = self.session.document().object(id) else {
            return false;
        };
        let Some(Payload::ComicGrid(mut grid)) = self.session.document().object_payload(id) else {
            return false;
        };
        let local = screen_to_comic_local(
            &grid,
            object.transform(),
            self.session.context().viewport(),
            at,
        );
        let Some(leaf_id) = grid.hit_leaf_id(local) else {
            return false;
        };
        let Some(asset) = grid.leaf_image(leaf_id) else {
            return false;
        };
        let eval = grid.evaluate();
        let Some(leaf) = eval.leaves.iter().find(|l| l.node_id == leaf_id) else {
            return false;
        };
        let factor = if delta > 0.0 { 1.08 } else { 1.0 / 1.08 };
        let next_scale = (leaf.content_scale * factor).clamp(1.0, 8.0);
        let next_offset = if let Some(decoded) = self.images.decoded(asset) {
            let half_stroke = (grid.border_width * 0.5).max(0.0);
            let inset = inset_poly(&leaf.polygon, half_stroke);
            let (xmin, ymin, xmax, ymax) = if inset.len() >= 3 {
                poly_aabb(&inset)
            } else {
                poly_aabb(&leaf.polygon)
            };
            clamp_content_offset(
                (xmax - xmin).max(1.0),
                (ymax - ymin).max(1.0),
                decoded.width as f32,
                decoded.height as f32,
                next_scale,
                leaf.content_offset,
            )
        } else {
            leaf.content_offset
        };
        if grid.set_leaf_content_transform(leaf_id, next_offset, next_scale) {
            let _ = self.session.exec(SetComicGrid {
                id,
                grid,
                coalesce: true,
            });
            self.note_comic_interaction(cx);
            cx.notify();
        }
        true
    }

    /// Copies the selected panel's image onto the Duckx clipboard as a free Image
    /// object, placed at the panel's cover-fitted world rect so `Ctrl+Shift+V`
    /// pastes it back in place.
    pub(crate) fn copy_selected_comic_panel_image(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.is_comic_edit_mode() {
            return false;
        }
        let Some(leaf_id) = self.comic.selected_leaf else {
            return false;
        };
        let Some(grid_id) = self.active_comic_grid_id() else {
            return false;
        };
        let Some(object) = self.session.document().object(grid_id) else {
            return false;
        };
        let Some(Payload::ComicGrid(grid)) = self.session.document().object_payload(grid_id) else {
            return false;
        };
        let Some(asset) = grid.leaf_image(leaf_id) else {
            return false;
        };
        let Some(bytes) = self.session.document().asset_bytes(asset) else {
            self.show_toast(SnackbarKind::Error, "Panel image data missing", cx);
            return true;
        };
        let Some(decoded) = self.images.decoded(asset) else {
            self.show_toast(
                SnackbarKind::Warning,
                "Wait for the panel image to finish loading",
                cx,
            );
            return true;
        };
        let eval = grid.evaluate();
        let Some(leaf) = eval.leaves.iter().find(|l| l.node_id == leaf_id) else {
            return false;
        };
        let half_stroke = (grid.border_width * 0.5).max(0.0);
        let poly = inset_poly(&leaf.polygon, half_stroke);
        if poly.len() < 3 {
            return false;
        }
        let (xmin, ymin, xmax, ymax) = poly_aabb(&poly);
        let aw = (xmax - xmin).max(1.0);
        let ah = (ymax - ymin).max(1.0);
        let iw = decoded.width as f32;
        let ih = decoded.height as f32;
        let (offset, content_scale) = grid
            .leaf_content_transform(leaf_id)
            .unwrap_or(((0.0, 0.0), 1.0));
        let scale = content_scale.max(1.0);
        let cover = (aw / iw).max(ah / ih) * scale;
        let dw = iw * cover;
        let dh = ih * cover;
        let (ox_off, oy_off) = clamp_content_offset(aw, ah, iw, ih, scale, offset);
        let ox = xmin + (aw - dw) * 0.5 + ox_off;
        let oy = ymin + (ah - dh) * 0.5 + oy_off;
        let grid_size = Vec2::new(grid.width, grid.height);
        let local_center = Vec2::new(ox + dw * 0.5, oy + dh * 0.5);
        let world_center = object.transform().map_point(local_center, grid_size);
        let image_tf = object.transform();
        let translation = Vec2::new(world_center.x - dw * 0.5, world_center.y - dh * 0.5);
        let transform = Transform2D {
            translation,
            rotation: image_tf.rotation,
            scale: image_tf.scale,
        };
        let aabb = transform.world_aabb(Vec2::new(dw, dh));
        let bundle = ClipboardBundle {
            objects: vec![ClipboardObject {
                name: format!("Panel Image {}", leaf_id),
                parent: None,
                transform,
                payload: Payload::Image(Image {
                    asset,
                    width: dw,
                    height: dh,
                    pip_state: None,
                    url: None,
                    opacity: 1.0,
                }),
            }],
            connections: Vec::new(),
            bounds_min: aabb.min,
            bounds_size: Vec2::new(aabb.width().max(0.0), aabb.height().max(0.0)),
            assets: vec![(asset, bytes)],
        };
        match GpuiClipboardHost(&mut *cx).write_bundle(bundle) {
            Ok(()) => {
                self.show_toast(
                    SnackbarKind::Info,
                    "Copied panel image (Ctrl+Shift+V pastes in place)",
                    cx,
                );
                true
            }
            Err(err) => {
                log::warn!("Comic panel image copy failed: {err}");
                self.show_toast(SnackbarKind::Error, "Failed to copy panel image", cx);
                true
            }
        }
    }

    pub(crate) fn try_pick_comic_panel_image(
        &mut self,
        pointer: CanvasPointer,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.is_comic_edit_mode() {
            return false;
        }
        if !self.comic.pending_image_pick && self.comic.selected_leaf.is_none() {
            return false;
        }
        let Some(grid_id) = self.active_comic_grid_id() else {
            return false;
        };
        let Some(Payload::ComicGrid(mut grid)) = self.session.document().object_payload(grid_id)
        else {
            return false;
        };
        let target_leaf = self
            .comic
            .selected_leaf
            .filter(|leaf_id| grid.evaluate().leaves.iter().any(|l| l.node_id == *leaf_id))
            .or_else(|| grid.evaluate().leaves.first().map(|l| l.node_id));
        let Some(leaf_id) = target_leaf else {
            return false;
        };

        let world = self.session.context().viewport().screen_to_world(Vec2::new(
            pointer.position.x.as_f32(),
            pointer.position.y.as_f32(),
        ));
        let mut hit_asset = None;
        for id in self
            .session
            .document()
            .query_viewport(Aabb {
                min: world,
                max: world,
            })
            .into_iter()
            .rev()
        {
            if id == grid_id {
                continue;
            }
            let Some(object) = self.session.document().object(id) else {
                continue;
            };
            if let Some(Payload::Image(img)) = self.session.document().object_payload(id) {
                let local = object
                    .transform()
                    .unmap_point(world, Vec2::new(img.width * 0.5, img.height * 0.5));
                if local.x >= 0.0 && local.x <= img.width && local.y >= 0.0 && local.y <= img.height
                {
                    hit_asset = Some(img.asset);
                    break;
                }
            }
        }
        let Some(asset) = hit_asset else {
            return false;
        };
        if grid.set_leaf_image(leaf_id, Some(asset))
            && self
                .session
                .exec(SetComicGrid {
                    id: grid_id,
                    grid,
                    coalesce: false,
                })
                .is_done()
        {
            self.comic.selected_leaf = Some(leaf_id);
            self.comic.pending_image_pick = false;
            self.show_toast(SnackbarKind::Info, "Panel image assigned", cx);
            cx.notify();
            return true;
        }
        false
    }

    pub(crate) fn try_drop_images_on_comic_grid(
        &mut self,
        world: Vec2,
        image_paths: &[PathBuf],
        cx: &mut Context<Self>,
    ) -> bool {
        // Panel image drops are edit-mode only; outside edit mode files place on the canvas.
        if !self.is_comic_edit_mode() || image_paths.is_empty() {
            return false;
        }
        let mut target: Option<(ObjectId, u32, Vec<u32>)> = None;
        for id in self
            .session
            .document()
            .query_viewport(Aabb {
                min: world,
                max: world,
            })
            .into_iter()
            .rev()
        {
            let Some(object) = self.session.document().object(id) else {
                continue;
            };
            let Some(Payload::ComicGrid(grid)) = self.session.document().object_payload(id) else {
                continue;
            };
            let local = object
                .transform()
                .unmap_point(world, Vec2::new(grid.width * 0.5, grid.height * 0.5));
            if let Some(hit_leaf) = grid.hit_leaf_id(local) {
                let eval = grid.evaluate();
                let mut leaf_ids = Vec::with_capacity(eval.leaves.len());
                leaf_ids.push(hit_leaf);
                for leaf in &eval.leaves {
                    if leaf.node_id != hit_leaf {
                        leaf_ids.push(leaf.node_id);
                    }
                }
                target = Some((id, hit_leaf, leaf_ids));
                break;
            }
        }
        let Some((grid_id, hit_leaf, leaf_ids)) = target else {
            return false;
        };

        let mut decoded_files = Vec::new();
        let mut skipped_animated = false;
        for path in image_paths {
            if let Some((bytes, _, _)) = read_image(path) {
                if duckx_core::is_animated_image_bytes(&bytes) {
                    skipped_animated = true;
                    continue;
                }
                decoded_files.push(bytes);
            }
        }
        if decoded_files.is_empty() {
            if skipped_animated {
                self.show_toast(
                    SnackbarKind::Warning,
                    "Animated images cannot be placed in Comic Grid panels — extract a still frame first",
                    cx,
                );
                return false;
            }
            self.show_toast(SnackbarKind::Warning, "Could not read dropped image", cx);
            return true;
        }

        let assignments: Vec<(u32, Vec<u8>)> = leaf_ids.into_iter().zip(decoded_files).collect();
        if let OpResult::Done(count) = self.session.exec(AssignComicPanelImages {
            id: grid_id,
            assignments,
        }) {
            self.session.select_only(grid_id);
            self.comic.selected_leaf = Some(hit_leaf);
            self.comic.selected_cut = None;
            let msg = if count == 1 {
                "Assigned image to comic panel".to_string()
            } else {
                format!("Assigned images to {count} comic panels")
            };
            self.show_toast(SnackbarKind::Info, msg, cx);
            cx.notify();
        }
        true
    }

    pub(crate) fn delete_selected_comic_cut(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.is_comic_edit_mode() {
            return false;
        }
        let Some(cut_id) = self.comic.selected_cut else {
            return false;
        };
        let Some(grid_id) = self.active_comic_grid_id() else {
            return false;
        };
        let Some(Payload::ComicGrid(mut grid)) = self.session.document().object_payload(grid_id)
        else {
            return false;
        };
        if grid.root.collapse_cut(cut_id)
            && self
                .session
                .exec(SetComicGrid {
                    id: grid_id,
                    grid,
                    coalesce: false,
                })
                .is_done()
        {
            self.comic.selected_cut = None;
            self.comic.hover_cut = None;
            cx.notify();
            return true;
        }
        false
    }

    pub(crate) fn add_quick_comic_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(grid_id) = self.active_comic_grid_id() else {
            return;
        };
        let Some(object) = self.session.document().object(grid_id) else {
            return;
        };
        let Some(Payload::ComicGrid(grid)) = self.session.document().object_payload(grid_id) else {
            return;
        };
        let eval = grid.evaluate();
        let local_center = self
            .comic
            .selected_leaf
            .and_then(|leaf_id| eval.leaves.iter().find(|l| l.node_id == leaf_id))
            .map(|leaf| {
                let (cx, cy) = poly_centroid(&leaf.polygon);
                Vec2::new(cx, cy)
            })
            .unwrap_or_else(|| Vec2::new(grid.width * 0.5, grid.height * 0.5));
        let world_center = object
            .transform()
            .map_point(local_center, Vec2::new(grid.width * 0.5, grid.height * 0.5));

        const TEXT_W: f32 = 160.0;
        const TEXT_H: f32 = 48.0;
        let mut text = Text::new("Dialogue");
        text.width = TEXT_W;
        text.height = TEXT_H;
        text.font_size = 24.0;
        text.line_height = 30.0;
        text.padding = 8.0;
        text.align = TextAlign::Center;
        text.fill = grid.fill;
        text.stroke = grid.stroke;
        text.stroke_width = grid.border_width.max(1.0);
        text.corner_radius = grid.corner_radius;
        text.ensure_height_for_content();

        self.exit_comic_edit_mode();
        let added = self.session.exec(AddObject {
            name: format!("Text {}", self.session.document().object_count() + 1),
            object: NewObject::Text(text),
            transform: Transform2D {
                translation: Vec2::new(
                    world_center.x - TEXT_W * 0.5,
                    world_center.y - TEXT_H * 0.5,
                ),
                ..Transform2D::IDENTITY
            },
            parent: None,
        });
        if let OpResult::Done(new_id) = added {
            self.begin_text_edit(new_id, true, window, cx);
        } else {
            cx.notify();
        }
    }

    pub(crate) fn comic_edit_overlay(&self, theme: &Theme, density: Density) -> Option<AnyElement> {
        if !self.is_comic_edit_mode() {
            return None;
        }
        let id = self.active_comic_grid_id()?;
        let object = self.session.document().object(id)?;
        let Payload::ComicGrid(grid) = self.session.document().object_payload(id)? else {
            return None;
        };

        let viewport = self.session.context().viewport();
        let transform = object.transform();
        let eval = grid.evaluate();
        let map = |pt: (f32, f32)| {
            comic_local_to_screen(&grid, transform, viewport, Vec2::new(pt.0, pt.1))
        };

        let selected_leaf = self.comic.selected_leaf;
        let hover_leaf = self.comic.hover_leaf;
        let selected_cut = self.comic.selected_cut;
        let hover_cut = self.comic.hover_cut;
        let picking_fill = self.picker == Some(crate::editor::TextChrome::ComicFill);
        let accent = theme.accent;

        let leaf_overlays: Vec<(Vec<Point<Pixels>>, bool, bool)> = eval
            .leaves
            .iter()
            .filter_map(|leaf| {
                let is_sel = selected_leaf == Some(leaf.node_id);
                let is_hov = hover_leaf == Some(leaf.node_id);
                if !is_sel && !is_hov {
                    return None;
                }
                let pts: Vec<Point<Pixels>> = leaf.polygon.iter().copied().map(map).collect();
                (pts.len() >= 3).then_some((pts, is_sel, is_hov))
            })
            .collect();

        let seam_lines: Vec<(Point<Pixels>, Point<Pixels>, bool, bool)> = eval
            .seams
            .iter()
            .map(|seam| {
                (
                    map(seam.a),
                    map(seam.b),
                    selected_cut == Some(seam.cut_id),
                    hover_cut == Some(seam.cut_id),
                )
            })
            .collect();

        let knife_preview = match &self.drag {
            Some(Drag::ComicKnife(k)) if k.id == id => {
                let a = map((k.start_local.x, k.start_local.y));
                let b = map((k.current_local.x, k.current_local.y));
                let clipped = eval
                    .leaves
                    .iter()
                    .find(|l| l.node_id == k.leaf_id)
                    .and_then(|leaf| {
                        let dist = (k.current_local.x - k.start_local.x)
                            .hypot(k.current_local.y - k.start_local.y);
                        if dist < 8.0 {
                            return None;
                        }
                        let (vertical, angle_deg, t) = line_to_cut_params(
                            &leaf.polygon,
                            (k.start_local.x, k.start_local.y),
                            (k.current_local.x, k.current_local.y),
                        );
                        let (cut_origin, cut_dir) =
                            seam_line_for_panel(&leaf.polygon, vertical, angle_deg, t);
                        seam_segment_on_poly(&leaf.polygon, cut_origin, cut_dir)
                            .map(|(ca, cb)| (map(ca), map(cb)))
                    });
                Some((a, b, clipped))
            }
            _ => None,
        };

        let seam_handles = seam_lines.clone();
        let mut layer = div().absolute().inset_0().child(
            canvas(
                move |_, _, _| {},
                move |bounds, (), window, _cx| {
                    let origin = bounds.origin;
                    for (pts, is_sel, is_hov) in &leaf_overlays {
                        if !(*is_sel && picking_fill) {
                            let mut fill_path = PathBuilder::fill();
                            fill_path.move_to(point(origin.x + pts[0].x, origin.y + pts[0].y));
                            for p in &pts[1..] {
                                fill_path.line_to(point(origin.x + p.x, origin.y + p.y));
                            }
                            fill_path.close();
                            if let Ok(built) = fill_path.build() {
                                let alpha = if *is_sel { 0.12 } else { 0.06 };
                                window.paint_path(
                                    built,
                                    to_hsla(Color {
                                        r: accent.r,
                                        g: accent.g,
                                        b: accent.b,
                                        a: alpha,
                                    }),
                                );
                            }
                        }
                        if *is_sel || *is_hov {
                            let width = if *is_sel { px(2.0) } else { px(1.0) };
                            let mut stroke_path = PathBuilder::stroke(width);
                            stroke_path.move_to(point(origin.x + pts[0].x, origin.y + pts[0].y));
                            for p in &pts[1..] {
                                stroke_path.line_to(point(origin.x + p.x, origin.y + p.y));
                            }
                            stroke_path.close();
                            if let Ok(built) = stroke_path.build() {
                                window.paint_path(built, to_hsla(accent));
                            }
                        }
                    }

                    for &(a, b, is_sel, is_hov) in &seam_lines {
                        let width = if is_sel {
                            px(2.5)
                        } else if is_hov {
                            px(2.0)
                        } else {
                            px(1.5)
                        };
                        let mut line = PathBuilder::stroke(width);
                        line.move_to(point(origin.x + a.x, origin.y + a.y));
                        line.line_to(point(origin.x + b.x, origin.y + b.y));
                        if let Ok(built) = line.build() {
                            window.paint_path(built, to_hsla(accent));
                        }
                    }

                    if let Some((a, b, clipped)) = knife_preview {
                        if let Some((ca, cb)) = clipped {
                            let mut preview = PathBuilder::stroke(px(2.0));
                            preview.move_to(point(origin.x + ca.x, origin.y + ca.y));
                            preview.line_to(point(origin.x + cb.x, origin.y + cb.y));
                            if let Ok(built) = preview.build() {
                                window.paint_path(
                                    built,
                                    to_hsla(Color {
                                        r: accent.r,
                                        g: accent.g,
                                        b: accent.b,
                                        a: 0.5,
                                    }),
                                );
                            }
                        }
                        paint_dashed_segment(
                            origin,
                            a,
                            b,
                            DashedSegmentStyle {
                                dash_px: 6.0,
                                gap_px: 4.0,
                                width: px(2.0),
                                color: to_hsla(accent),
                            },
                            window,
                        );
                    }
                },
            )
            .size_full(),
        );

        if self.comic.tool == ComicEditTool::Split {
            for (a, b, is_sel, _) in seam_handles {
                for ep in [a, b] {
                    layer = layer.child(
                        div()
                            .absolute()
                            .left(ep.x - px(5.0))
                            .top(ep.y - px(5.0))
                            .child(
                                CanvasHandle::anchor(is_sel)
                                    .theme(theme.clone())
                                    .density(density),
                            ),
                    );
                }
            }
        }

        Some(layer.into_any_element())
    }
}
