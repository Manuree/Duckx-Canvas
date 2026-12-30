//! Narrow non-history view/runtime state setters on [`Session`].
//!
//! These methods update transient UI-driven view fields stored on payloads
//! (scroll offsets, timeline zoom, measured font metrics, scan summaries)
//! without pushing an Undo entry or advancing [`Session::epoch`].

use std::collections::HashMap;
use std::sync::Arc;

use crate::data::{CopyFilesNodeStatus, CopyFilesSummaryStatus, Payload, PipState};
use crate::host::TextMeasurer;
use crate::math::Vec2;
use crate::session::Session;
use crate::{AssetId, ObjectId};

/// Transient runtime/UI state fields for [`crate::data::CopyFiles`] that can
/// be synchronized via [`Session::sync_copy_files_runtime_state`] without
/// recording an undo entry or overwriting persisted configuration.
#[derive(Clone, Debug, PartialEq)]
pub struct CopyFilesRuntimePatch {
    pub from_summary_status: Option<CopyFilesSummaryStatus>,
    pub last_scan_at: Option<u64>,
    pub scroll_y: f32,
    pub from_name_column_width: f32,
    pub modal_position: Option<Vec2>,
    pub selected_paths: Vec<Arc<str>>,
    pub from_folder_expansion_overrides: Vec<Arc<str>>,
    pub to_folder_expansion_overrides: Vec<Arc<str>>,
}

impl Session {
    fn is_payload_locked_by_modal(&self, id: ObjectId) -> bool {
        self.modal_payload_baseline()
            .is_some_and(|(modal_id, _)| modal_id == id)
    }

    /// Sets the horizontal scroll offset of a [`ScheduledTasks`] card without history.
    pub fn set_scheduled_tasks_scroll_x(&mut self, id: ObjectId, scroll_x: f32) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::ScheduledTasks(mut grid)) = self.document.object_payload(id) else {
            return false;
        };
        let next = scroll_x.clamp(0.0, grid.max_scroll_x());
        if (grid.scroll_x - next).abs() <= f32::EPSILON {
            return false;
        }
        grid.scroll_x = next;
        self.document
            .replace_payload(id, Payload::ScheduledTasks(grid))
    }

    /// Scrolls a [`ScheduledTasks`] timeline horizontally by `delta_local` without history.
    pub fn scroll_scheduled_tasks_by(&mut self, id: ObjectId, delta_local: f32) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::ScheduledTasks(mut grid)) = self.document.object_payload(id) else {
            return false;
        };
        if !grid.scroll_by_local(delta_local) {
            return false;
        }
        self.document
            .replace_payload(id, Payload::ScheduledTasks(grid))
    }

    /// Zooms a [`ScheduledTasks`] timeline around `focus_x` without history.
    pub fn zoom_scheduled_tasks_at(&mut self, id: ObjectId, focus_x: f32, zoom_in: bool) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::ScheduledTasks(mut grid)) = self.document.object_payload(id) else {
            return false;
        };
        grid.zoom_timeline_at(focus_x, zoom_in);
        self.document
            .replace_payload(id, Payload::ScheduledTasks(grid))
    }

    /// Updates measured monospace cell dimensions on an [`AsciiArtboard`] without history.
    pub fn sync_ascii_cell_metrics(
        &mut self,
        id: ObjectId,
        cell_width: f32,
        cell_height: f32,
    ) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::AsciiArtboard(mut ascii)) = self.document.object_payload(id) else {
            return false;
        };
        if !ascii.sync_cell_metrics(cell_width, cell_height) {
            return false;
        }
        self.document
            .replace_payload(id, Payload::AsciiArtboard(ascii))
    }

    /// Updates an [`AsciiArtboard`]'s grid from an upstream `ImageToAscii` node without history.
    ///
    /// When the board has layers, updates/inserts the bottom `"Image to ASCII"` paint layer
    /// (or index-0 `"Background"` paint layer) so user-drawn layers above remain intact.
    pub fn overwrite_ascii_grid_from_node(
        &mut self,
        id: ObjectId,
        w: usize,
        h: usize,
        cells: &[char],
        resize_board: bool,
    ) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::AsciiArtboard(mut ascii)) = self.document.object_payload(id) else {
            return false;
        };
        let w = w.clamp(1, crate::data::AsciiArtboard::MAX_GRID_DIM);
        let h = h.clamp(1, crate::data::AsciiArtboard::MAX_GRID_DIM);
        let expected = w * h;
        let mut normalized = Vec::with_capacity(expected);
        normalized.extend(cells.iter().copied().take(expected));
        if normalized.len() < expected {
            normalized.resize(expected, ' ');
        }

        if ascii.layers.is_empty() {
            let (tw, th) = if resize_board {
                (w, h)
            } else {
                (ascii.grid_width, ascii.grid_height)
            };
            let mut next_cells = vec![' '; tw * th];
            let copy_w = w.min(tw);
            let copy_h = h.min(th);
            for y in 0..copy_h {
                for x in 0..copy_w {
                    next_cells[y * tw + x] = normalized[y * w + x];
                }
            }
            if ascii.grid_width == tw && ascii.grid_height == th && *ascii.cells == next_cells {
                return false;
            }
            ascii.grid_width = tw;
            ascii.grid_height = th;
            ascii.cells = Arc::new(next_cells);
        } else {
            let mut dims_changed = false;
            if resize_board && (ascii.grid_width != w || ascii.grid_height != h) {
                ascii.grid_width = w;
                ascii.grid_height = h;
                dims_changed = true;
            }
            let content: String = normalized.iter().collect();
            let existing_idx = ascii
                .layers
                .iter()
                .position(|l| {
                    l.name == "Image to ASCII"
                        && matches!(l.kind, crate::data::AsciiLayerKind::Paint { .. })
                })
                .or_else(|| {
                    ascii.layers.first().and_then(|l| {
                        (l.name == "Background"
                            && matches!(l.kind, crate::data::AsciiLayerKind::Paint { .. }))
                        .then_some(0)
                    })
                });
            if let Some(idx) = existing_idx {
                if let crate::data::AsciiLayerKind::Paint {
                    width: lw,
                    height: lh,
                    content: lcontent,
                } = &mut ascii.layers[idx].kind
                {
                    if *lw == w && *lh == h && *lcontent == content && !dims_changed {
                        return false;
                    }
                    *lw = w;
                    *lh = h;
                    *lcontent = content;
                }
            } else {
                let layer_id = ascii.next_layer_id.max(1);
                ascii.next_layer_id = layer_id + 1;
                ascii.layers.insert(
                    0,
                    crate::data::AsciiLayer {
                        id: layer_id,
                        name: "Image to ASCII".to_string(),
                        visible: true,
                        locked: false,
                        kind: crate::data::AsciiLayerKind::Paint {
                            width: w,
                            height: h,
                            content,
                        },
                    },
                );
            }
            ascii.recompute_cells();
        }

        if self
            .document
            .replace_payload(id, Payload::AsciiArtboard(ascii))
        {
            self.mark_dirty();
            true
        } else {
            false
        }
    }

    /// Updates a canvas `Text`, `Markdown`, or `CodeBlock` object from an upstream node output
    /// without recording undo history.
    pub fn overwrite_text_from_node(&mut self, id: ObjectId, text: &str) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let next_payload = match self.document.object_payload(id) {
            Some(Payload::Text(mut t)) => {
                let clean = text.trim_end_matches('\r');
                if t.content.as_ref() == clean {
                    return false;
                }
                t.set_content(clean);
                Payload::Text(t)
            }
            Some(Payload::Markdown(mut m)) => {
                if m.markdown.as_ref() == text {
                    return false;
                }
                m.markdown = Arc::from(text);
                Payload::Markdown(m)
            }
            Some(Payload::CodeBlock(mut c)) => {
                if c.code.as_ref() == text {
                    return false;
                }
                c.code = Arc::from(text);
                Payload::CodeBlock(c)
            }
            _ => return false,
        };
        if self.document.replace_payload(id, next_payload) {
            self.mark_dirty();
            true
        } else {
            false
        }
    }

    /// Updates a [`NodePayload`]'s measured card height (from UI layout) without history or epoch bump.
    pub fn set_node_measured_height(&mut self, id: ObjectId, height: f32) -> bool {
        if self.is_payload_locked_by_modal(id) || !height.is_finite() {
            return false;
        }
        let Some(Payload::Node(mut node)) = self.document.object_payload(id) else {
            return false;
        };
        if node.height_locked {
            return false;
        }
        let clamped = height.clamp(24.0, 2000.0);
        if (node.height - clamped).abs() <= 0.5 {
            return false;
        }
        node.height = clamped;
        self.document.replace_payload(id, Payload::Node(node))
    }

    /// Updates playback state (`playing` and `current_frame`) on an [`crate::AnimatedImage`]
    /// without pushing an undo history entry or advancing [`Session::epoch`].
    pub fn set_animated_image_playback(
        &mut self,
        id: ObjectId,
        playing: bool,
        current_frame: u32,
    ) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::AnimatedImage(mut anim)) = self.document.object_payload(id) else {
            return false;
        };
        if anim.playing == playing && anim.current_frame == current_frame {
            return false;
        }
        anim.playing = playing;
        anim.current_frame = current_frame;
        self.document
            .replace_payload(id, Payload::AnimatedImage(anim))
    }

    /// Toggles the collapse state of one blend layer on a [`crate::data::NodeKind::BlendingEffect`]
    /// ("Layers") node without recording an undo entry or advancing `epoch`.
    pub fn set_blend_layer_collapsed(
        &mut self,
        id: ObjectId,
        index: usize,
        collapsed: bool,
    ) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::Node(mut node)) = self.document.object_payload(id) else {
            return false;
        };
        let crate::data::NodeParams::BlendingEffect { ref mut layers } = node.params else {
            return false;
        };
        let Some(layer) = layers.get_mut(index) else {
            return false;
        };
        if layer.collapsed == collapsed {
            return false;
        }
        layer.collapsed = collapsed;
        self.document.replace_payload(id, Payload::Node(node))
    }

    /// Updates a [`NodePayload`]'s `height_locked` and `height` without history or epoch bump.
    pub fn set_node_height_override(
        &mut self,
        id: ObjectId,
        height_locked: bool,
        height: f32,
    ) -> bool {
        if self.is_payload_locked_by_modal(id) || !height.is_finite() {
            return false;
        }
        let Some(Payload::Node(mut node)) = self.document.object_payload(id) else {
            return false;
        };
        let clamped = height.clamp(24.0, 2000.0);
        if node.height_locked == height_locked && (node.height - clamped).abs() <= 0.5 {
            return false;
        }
        node.height_locked = height_locked;
        node.height = clamped;
        self.document.replace_payload(id, Payload::Node(node))
    }

    /// Overwrites an [`crate::Image`] object's stored asset from an upstream node output
    /// without creating an Undo entry and without modifying its canvas `width` or `height`.
    ///
    /// Returns `Some(asset)` when the stored asset changed (and marks the session dirty for save).
    /// Returns `None` when the object is missing/locked, bytes are empty, or bytes already match.
    pub fn overwrite_image_bytes_from_node(
        &mut self,
        id: ObjectId,
        bytes: &[u8],
    ) -> Option<AssetId> {
        if self.is_payload_locked_by_modal(id) || bytes.is_empty() {
            return None;
        }
        let Some(Payload::Image(image)) = self.document.object_payload(id) else {
            return None;
        };
        let asset = self.document.insert_asset_bytes(bytes);
        if asset == image.asset {
            self.document.release_asset(asset);
            return None;
        }
        let res = self.document.set_image_asset(id, asset);
        self.document.release_asset(asset);
        match res {
            Ok(()) => {
                self.mark_dirty();
                Some(asset)
            }
            Err(_) => None,
        }
    }

    /// Overwrites a canvas [`crate::Svg`]'s backing bytes and dimensions from a connected node
    /// (such as [`crate::NodeKind::CreateOutline`]) without recording undo history.
    ///
    /// Returns `Some(asset)` when the stored asset or dimensions changed (and marks dirty).
    pub fn overwrite_svg_bytes_from_node(
        &mut self,
        id: ObjectId,
        bytes: &[u8],
        width: f32,
        height: f32,
    ) -> Option<AssetId> {
        if self.is_payload_locked_by_modal(id) || bytes.is_empty() {
            return None;
        }
        if !matches!(self.document.object_payload(id), Some(Payload::Svg(_))) {
            return None;
        }
        let width = width.max(1.0);
        let height = height.max(1.0);
        let asset = self.document.insert_asset_bytes(bytes);
        let res = self.document.set_svg_asset(id, asset, width, height);
        self.document.release_asset(asset);
        match res {
            Ok(true) => {
                self.mark_dirty();
                Some(asset)
            }
            Ok(false) | Err(_) => None,
        }
    }

    /// Stores encoded preview cache bytes for an `ImageOutput` node without recording history or marking dirty.
    pub fn set_output_preview_bytes(&mut self, id: ObjectId, bytes: &[u8]) -> Option<AssetId> {
        if self.is_payload_locked_by_modal(id) {
            return None;
        }
        self.document.set_output_preview_bytes(id, bytes)
    }

    /// Clears any cached preview asset for an `ImageOutput` node without recording history or marking dirty.
    pub fn clear_output_preview(&mut self, id: ObjectId) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        self.document.clear_output_preview(id)
    }

    /// Overwrites only a canvas [`crate::VectorPath`]'s geometry from a connected node
    /// (such as [`crate::NodeKind::CreateOutline`]) without recording undo history.
    ///
    /// Preserves the target path's fill (including gradients), stroke, corner radius,
    /// dash settings, and URL so editing source text does not wipe custom styling.
    /// Returns `false` when the object is missing, locked, invalid, or already matches.
    pub fn overwrite_path_geometry_from_node(
        &mut self,
        id: ObjectId,
        geometry: duckx_geom::PathData,
    ) -> bool {
        if self.is_payload_locked_by_modal(id) || !geometry.is_valid() {
            return false;
        }
        let Some(Payload::Path(mut existing)) = self.document.object_payload(id) else {
            return false;
        };
        if existing.geometry == geometry {
            return false;
        }
        existing.geometry = geometry;
        if self.document.replace_payload(id, Payload::Path(existing)) {
            self.mark_dirty();
            true
        } else {
            false
        }
    }

    /// Overwrites a canvas [`crate::VectorPath`]'s geometry from a `CreateOutline` node
    /// while preserving both custom styling and the target's locked em-scale (`ref_font_size`).
    ///
    /// On the first call for a `(node, target)` pair (`*ref_font_size == None`), captures the
    /// target's effective reference font size from the ratio of `existing` height to `geometry`
    /// height (falling back to `src_font_size` when heights match or the target is degenerate).
    /// Subsequent updates scale incoming glyph outlines by `ref_font_size / src_font_size`
    /// and re-shift to origin so changing source `font_size` does not resize the output path,
    /// while keeping natural glyph proportions (e.g. uppercase vs lowercase) intact.
    ///
    /// Returns `false` when the object is missing, locked, invalid, or already matches.
    pub fn overwrite_outline_path_geometry_from_node(
        &mut self,
        id: ObjectId,
        geometry: duckx_geom::PathData,
        src_font_size: f32,
        ref_font_size: &mut Option<f32>,
    ) -> bool {
        if self.is_payload_locked_by_modal(id) || !geometry.is_valid() {
            return false;
        }
        let Some(Payload::Path(mut existing)) = self.document.object_payload(id) else {
            return false;
        };
        let src_fs = if src_font_size.is_finite() {
            src_font_size.max(1.0)
        } else {
            1.0
        };
        let ref_fs = *ref_font_size.get_or_insert_with(|| {
            let raw_h = geometry
                .control_bounds()
                .map(|r| r.height() as f32)
                .unwrap_or(0.0);
            let existing_h = existing
                .geometry
                .control_bounds()
                .map(|r| r.height() as f32)
                .unwrap_or(0.0);
            if raw_h > 1e-3 && existing_h >= 1.0 {
                let ratio = existing_h / raw_h;
                if (ratio - 1.0).abs() <= 1e-3 {
                    src_fs
                } else {
                    (src_fs * ratio).clamp(1.0, 10_000.0)
                }
            } else {
                src_fs
            }
        });
        let scale = ref_fs / src_fs;
        let next_geometry = if !scale.is_finite() || (scale - 1.0).abs() <= 1e-4 {
            geometry
        } else {
            let mut scaled =
                geometry.transformed(duckx_geom::Affine::scale(f64::from(scale)));
            scaled.shift_to_origin();
            if !scaled.is_valid() {
                return false;
            }
            if path_data_approx_eq(&existing.geometry, &scaled, 1e-2) {
                return false;
            }
            scaled
        };
        if existing.geometry == next_geometry {
            return false;
        }
        existing.geometry = next_geometry;
        if self.document.replace_payload(id, Payload::Path(existing)) {
            self.mark_dirty();
            true
        } else {
            false
        }
    }

    /// Overwrites a canvas [`crate::VectorPath`]'s geometry and fill from a connected node
    /// (such as [`crate::NodeKind::CreateOutline`]) without recording undo history.
    ///
    /// Returns `true` when the path changed (and bumps the document epoch / marks dirty).
    /// Returns `false` when the object is missing/locked or already matches.
    pub fn overwrite_path_from_node(&mut self, id: ObjectId, next: crate::VectorPath) -> bool {
        if self.is_payload_locked_by_modal(id) || !next.is_valid() {
            return false;
        }
        let Some(Payload::Path(mut existing)) = self.document.object_payload(id) else {
            return false;
        };
        if existing.geometry == next.geometry && existing.fill == next.fill {
            return false;
        }
        existing.geometry = next.geometry;
        existing.fill = next.fill;
        if self.document.replace_payload(id, Payload::Path(existing)) {
            self.mark_dirty();
            true
        } else {
            false
        }
    }

    /// Overwrites a canvas path's geometry and paint from a Fill & Stroke node.
    ///
    /// Geometry, corner radius, fill, stroke, and dash travel with `next`. The path's
    /// link stays. Returns `false` when the object is missing, locked, or already matches.
    pub fn overwrite_styled_path_from_node(
        &mut self,
        id: ObjectId,
        next: crate::VectorPath,
    ) -> bool {
        if self.is_payload_locked_by_modal(id) || !next.is_valid() {
            return false;
        }
        let Some(Payload::Path(mut existing)) = self.document.object_payload(id) else {
            return false;
        };
        if existing.geometry == next.geometry
            && existing.corner_radius == next.corner_radius
            && existing.fill == next.fill
            && existing.stroke == next.stroke
            && existing.stroke_width == next.stroke_width
            && existing.stroke_cap == next.stroke_cap
            && existing.stroke_join == next.stroke_join
            && existing.stroke_miter_limit == next.stroke_miter_limit
            && existing.stroke_align == next.stroke_align
            && existing.border_dashed == next.border_dashed
            && existing.border_dash_length == next.border_dash_length
            && existing.border_dash_gap == next.border_dash_gap
        {
            return false;
        }
        existing.geometry = next.geometry;
        existing.corner_radius = next.corner_radius;
        existing.fill = next.fill;
        existing.stroke = next.stroke;
        existing.stroke_width = next.stroke_width;
        existing.stroke_cap = next.stroke_cap;
        existing.stroke_join = next.stroke_join;
        existing.stroke_miter_limit = next.stroke_miter_limit;
        existing.stroke_align = next.stroke_align;
        existing.border_dashed = next.border_dashed;
        existing.border_dash_length = next.border_dash_length;
        existing.border_dash_gap = next.border_dash_gap;
        if self.document.replace_payload(id, Payload::Path(existing)) {
            self.mark_dirty();
            true
        } else {
            false
        }
    }

    /// Updates the cached rendered bytes/format on a [`crate::PluginObject`] without history.
    pub fn set_plugin_object_cache(
        &mut self,
        id: ObjectId,
        bytes: &[u8],
        format: impl Into<String>,
    ) -> Option<AssetId> {
        if self.is_payload_locked_by_modal(id) {
            return None;
        }
        self.document
            .replace_plugin_object_cache(id, bytes, format.into())
    }

    /// Updates persisted PIP window state on an [`crate::Image`] without history or epoch bump.
    pub fn set_image_pip_state(&mut self, id: ObjectId, pip_state: Option<PipState>) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::Image(mut image)) = self.document.object_payload(id) else {
            return false;
        };
        let next = pip_state.map(PipState::sanitized);
        if image.pip_state == next {
            return false;
        }
        image.pip_state = next;
        self.document.replace_payload(id, Payload::Image(image))
    }

    /// Measures and updates monospace cell metrics across all unlocked [`AsciiArtboard`] objects.
    pub fn sync_all_ascii_metrics(&mut self, measurer: &mut impl TextMeasurer) -> usize {
        let mut cache: HashMap<u32, Vec2> = HashMap::new();
        let mut updates = Vec::new();
        for (id, object) in self.document.iter_objects() {
            if self.is_payload_locked_by_modal(id) {
                continue;
            }
            if let Some(Payload::AsciiArtboard(ascii)) = self.document.payload_ref(object.payload())
            {
                let key = ascii.font_size.to_bits();
                let cell = *cache
                    .entry(key)
                    .or_insert_with(|| measurer.measure_monospace_cell(ascii.font_size));
                if (ascii.cell_width - cell.x).abs() > 0.01
                    || (ascii.cell_height - cell.y).abs() > 0.01
                {
                    updates.push((id, cell.x, cell.y));
                }
            }
        }
        let mut synced = 0usize;
        for (id, cell_width, cell_height) in updates {
            if self.sync_ascii_cell_metrics(id, cell_width, cell_height) {
                synced += 1;
            }
        }
        synced
    }

    /// Sets and clamps the vertical preview scroll offset on a [`CopyFiles`] card without history.
    pub fn set_copy_files_scroll_y(
        &mut self,
        id: ObjectId,
        scroll_y: f32,
        visible_count: usize,
        has_filter_row: bool,
    ) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::CopyFiles(mut cf)) = self.document.object_payload(id) else {
            return false;
        };
        let before = cf.scroll_y;
        cf.scroll_y = scroll_y;
        cf.clamp_scroll_y(visible_count, has_filter_row);
        if (cf.scroll_y - before).abs() <= f32::EPSILON {
            return false;
        }
        self.document.replace_payload(id, Payload::CopyFiles(cf))
    }

    /// Clamps the vertical preview scroll offset on a [`CopyFiles`] card without history.
    pub fn clamp_copy_files_scroll_y(
        &mut self,
        id: ObjectId,
        visible_count: usize,
        has_filter_row: bool,
    ) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::CopyFiles(mut cf)) = self.document.object_payload(id) else {
            return false;
        };
        let before = cf.scroll_y;
        cf.clamp_scroll_y(visible_count, has_filter_row);
        if (cf.scroll_y - before).abs() <= f32::EPSILON {
            return false;
        }
        self.document.replace_payload(id, Payload::CopyFiles(cf))
    }

    /// Sets the preview status filter and clamps scroll on a [`CopyFiles`] card without history.
    pub fn set_copy_files_status_filter(
        &mut self,
        id: ObjectId,
        status_filter: Option<CopyFilesNodeStatus>,
        visible_count: usize,
        has_filter_row: bool,
    ) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::CopyFiles(mut cf)) = self.document.object_payload(id) else {
            return false;
        };
        cf.status_filter = status_filter;
        cf.clamp_scroll_y(visible_count, has_filter_row);
        self.document.replace_payload(id, Payload::CopyFiles(cf))
    }

    /// Updates FROM-side folder expansion overrides and clamps scroll on a [`CopyFiles`] card without history.
    pub fn set_copy_files_folder_expansion(
        &mut self,
        id: ObjectId,
        from_folder_expansion_overrides: Vec<Arc<str>>,
        visible_count: usize,
        has_filter_row: bool,
    ) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::CopyFiles(mut cf)) = self.document.object_payload(id) else {
            return false;
        };
        cf.from_folder_expansion_overrides = from_folder_expansion_overrides;
        cf.clamp_scroll_y(visible_count, has_filter_row);
        self.document.replace_payload(id, Payload::CopyFiles(cf))
    }

    /// Updates scan summary badge and timestamp on a [`CopyFiles`] card without history.
    pub fn set_copy_files_scan_summary(
        &mut self,
        id: ObjectId,
        from_summary_status: Option<CopyFilesSummaryStatus>,
        last_scan_at: Option<u64>,
    ) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::CopyFiles(mut cf)) = self.document.object_payload(id) else {
            return false;
        };
        cf.from_summary_status = from_summary_status;
        cf.last_scan_at = last_scan_at;
        self.document.replace_payload(id, Payload::CopyFiles(cf))
    }

    /// Synchronizes transient runtime [`crate::data::CopyFiles`] state without
    /// pushing an undo step or touching persisted paths/mode/metrics.
    pub fn sync_copy_files_runtime_state(
        &mut self,
        id: ObjectId,
        patch: CopyFilesRuntimePatch,
    ) -> bool {
        if self.is_payload_locked_by_modal(id) {
            return false;
        }
        let Some(Payload::CopyFiles(mut cf)) = self.document.object_payload(id) else {
            return false;
        };
        cf.from_summary_status = patch.from_summary_status;
        cf.last_scan_at = patch.last_scan_at;
        cf.scroll_y = patch.scroll_y;
        cf.from_name_column_width = patch.from_name_column_width;
        cf.modal_position = patch.modal_position;
        cf.selected_paths = patch.selected_paths;
        cf.from_folder_expansion_overrides = patch.from_folder_expansion_overrides;
        cf.to_folder_expansion_overrides = patch.to_folder_expansion_overrides;
        cf.ensure_layout();
        self.document.replace_payload(id, Payload::CopyFiles(cf))
    }
}

#[cfg(test)]
mod tests {
    use crate::data::{
        AsciiArtboard, CopyFiles, CopyFilesNodeStatus, CopyFilesSummaryStatus, ScheduledTasks,
    };
    use crate::math::{Transform2D, Vec2};
    use crate::ops::{AddObject, CommittedEdit, NewObject, OpResult};
    use crate::{Payload, Session};

    #[test]
    fn scheduled_tasks_view_state_methods_do_not_record_history_or_advance_epoch() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let mut grid = ScheduledTasks::new();
        grid.time_zoom = 1.8;
        let OpResult::Done(id) = session.exec(AddObject {
            name: "sched".into(),
            object: NewObject::ScheduledTasks(grid),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add scheduled");
        };
        let epoch_before = session.epoch();
        let history_before = session.history().len();

        assert!(session.set_scheduled_tasks_scroll_x(id, 40.0));
        assert!(!session.set_scheduled_tasks_scroll_x(id, 40.0));
        assert!(session.scroll_scheduled_tasks_by(id, -10.0));
        assert!(session.zoom_scheduled_tasks_at(id, 100.0, false));
        assert_eq!(session.epoch(), epoch_before);
        assert_eq!(session.history().len(), history_before);

        assert!(
            session
                .invoke_payload_edit(id, CommittedEdit::ScheduledTasks)
                .is_done()
        );
        assert!(!session.set_scheduled_tasks_scroll_x(id, 0.0));
        assert!(!session.scroll_scheduled_tasks_by(id, 5.0));
        assert!(!session.zoom_scheduled_tasks_at(id, 50.0, true));
        assert!(session.modal_cancel().is_done());
    }

    #[test]
    fn ascii_and_copy_files_view_state_methods_skip_history_and_respect_modal_lock() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(ascii_id) = session.exec(AddObject {
            name: "ascii".into(),
            object: NewObject::AsciiArtboard(AsciiArtboard::new()),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add ascii");
        };
        let OpResult::Done(cf_id) = session.exec(AddObject {
            name: "cf".into(),
            object: NewObject::CopyFiles(CopyFiles::new()),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add copy files");
        };
        let epoch_before = session.epoch();
        let history_before = session.history().len();

        assert!(session.sync_ascii_cell_metrics(ascii_id, 11.5, 21.5));
        assert!(!session.sync_ascii_cell_metrics(ascii_id, 11.5, 21.5));
        assert!(session.set_copy_files_status_filter(
            cf_id,
            Some(CopyFilesNodeStatus::Modified),
            50,
            true,
        ));
        assert!(session.set_copy_files_scroll_y(cf_id, 20.0, 50, true));
        assert!(session.set_copy_files_folder_expansion(cf_id, vec!["src".into()], 50, true));
        assert!(session.set_copy_files_scan_summary(
            cf_id,
            Some(CopyFilesSummaryStatus::Modified),
            Some(12345),
        ));
        assert!(!session.clamp_copy_files_scroll_y(cf_id, 50, true));
        let Some(Payload::CopyFiles(existing_cf)) = session.document().object_payload(cf_id) else {
            panic!("copy files");
        };
        let original_from_path = existing_cf.from_path.clone();
        assert!(session.sync_copy_files_runtime_state(
            cf_id,
            super::CopyFilesRuntimePatch {
                from_summary_status: existing_cf.from_summary_status,
                last_scan_at: Some(99999),
                scroll_y: existing_cf.scroll_y,
                from_name_column_width: existing_cf.from_name_column_width,
                modal_position: existing_cf.modal_position,
                selected_paths: vec!["a.txt".into()],
                from_folder_expansion_overrides:
                    existing_cf.from_folder_expansion_overrides.clone(),
                to_folder_expansion_overrides: existing_cf.to_folder_expansion_overrides.clone(),
            },
        ));
        let Some(Payload::CopyFiles(updated_cf)) = session.document().object_payload(cf_id) else {
            panic!("copy files");
        };
        assert_eq!(updated_cf.last_scan_at, Some(99999));
        assert_eq!(updated_cf.selected_paths, vec!["a.txt".into()]);
        assert_eq!(updated_cf.from_path, original_from_path);

        assert_eq!(session.epoch(), epoch_before);
        assert_eq!(session.history().len(), history_before);

        assert!(
            session
                .invoke_payload_edit(ascii_id, CommittedEdit::AsciiArtboard)
                .is_done()
        );
        assert!(!session.sync_ascii_cell_metrics(ascii_id, 13.0, 23.0));
        assert!(session.modal_cancel().is_done());

        let OpResult::Done(node_id) = session.exec(AddObject {
            name: "Out".into(),
            object: NewObject::Node(crate::NodePayload::new(crate::NodeKind::ImageOutput)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add node");
        };
        let ep = session.epoch();
        let h_len = session.history().len();
        assert!(session.set_node_measured_height(node_id, 212.0));
        assert!(!session.set_node_measured_height(node_id, 212.2));
        assert_eq!(session.epoch(), ep);
        assert_eq!(session.history().len(), h_len);

        let Some(Payload::Node(mut locked)) = session.document().object_payload(node_id) else {
            panic!("node");
        };
        locked.set_frame_size(320.0, 180.0);
        let locked_height = locked.height;
        assert!(
            session
                .document_mut()
                .replace_payload(node_id, Payload::Node(locked))
        );
        assert!(!session.set_node_measured_height(node_id, 480.0));
        let Some(Payload::Node(still)) = session.document().object_payload(node_id) else {
            panic!("node");
        };
        assert!(still.height_locked);
        assert!((still.height - locked_height).abs() < 1e-3);
        assert_eq!(session.epoch(), ep);
        assert_eq!(session.history().len(), h_len);
    }

    #[test]
    fn image_pip_state_setter_sanitizes_skips_history_and_respects_modal_lock() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(image_id) = session.exec(AddObject {
            name: "img".into(),
            object: NewObject::Image {
                width: 120.0,
                height: 80.0,
                bytes: b"png-bytes".to_vec(),
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add image");
        };
        let epoch_before = session.epoch();
        let history_before = session.history().len();

        let state = crate::PipState {
            position: Vec2::new(f32::NAN, 42.0),
            scale: 12.0,
            opacity: 0.01,
            locked: true,
            flipped_h: true,
        };
        assert!(session.set_image_pip_state(image_id, Some(state)));
        assert!(!session.set_image_pip_state(image_id, Some(state)));
        assert_eq!(session.epoch(), epoch_before);
        assert_eq!(session.history().len(), history_before);

        let Some(Payload::Image(img)) = session.document().object_payload(image_id) else {
            panic!("expected image");
        };
        let stored = img.pip_state.expect("pip_state stored");
        assert_eq!(stored.position, Vec2::new(0.0, 42.0));
        assert_eq!(stored.scale, crate::PipState::MAX_SCALE);
        assert_eq!(stored.opacity, crate::PipState::MIN_OPACITY);
        assert!(stored.locked);
        assert!(stored.flipped_h);

        assert!(
            session
                .invoke_payload_edit(image_id, CommittedEdit::Image)
                .is_done()
        );
        assert!(!session.set_image_pip_state(image_id, None));
        assert!(session.modal_cancel().is_done());
    }

    #[test]
    fn overwrite_image_bytes_from_node_updates_asset_without_undo_or_layout_change() {
        use crate::ops::{ConnectSockets, DisconnectSockets};
        use crate::{NodeKind, NodePayload, SocketKey};

        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(image_id) = session.exec(AddObject {
            name: "img".into(),
            object: NewObject::Image {
                width: 240.0,
                height: 160.0,
                bytes: b"initial-png".to_vec(),
            },
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add image");
        };
        let OpResult::Done(out_id) = session.exec(AddObject {
            name: "Out".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::ImageOutput)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add out");
        };
        let OpResult::Done(wire_id) = session.exec(ConnectSockets {
            from_object: out_id,
            from_socket: SocketKey::IMAGE,
            to_object: image_id,
            to_socket: SocketKey::IMAGE,
        }) else {
            panic!("connect");
        };

        session.mark_saved();
        let history_before = session.history().len();
        let epoch_before = session.epoch();
        let old_asset = match session.document().object_payload(image_id) {
            Some(Payload::Image(img)) => img.asset,
            other => panic!("expected image, got {other:?}"),
        };

        let new_asset = session
            .overwrite_image_bytes_from_node(image_id, b"rendered-png")
            .expect("asset overwritten");
        assert_ne!(new_asset, old_asset);
        assert_eq!(session.history().len(), history_before);
        assert!(session.is_dirty());
        assert_ne!(session.epoch(), epoch_before);

        let Some(Payload::Image(updated)) = session.document().object_payload(image_id) else {
            panic!("expected image");
        };
        assert_eq!(updated.asset, new_asset);
        assert_eq!(updated.width, 240.0);
        assert_eq!(updated.height, 160.0);
        assert_eq!(
            session.document().asset_bytes(new_asset).as_deref(),
            Some(b"rendered-png".as_slice())
        );

        // Re-applying identical bytes is a no-op and does not bump epoch.
        let epoch_after = session.epoch();
        assert_eq!(
            session.overwrite_image_bytes_from_node(image_id, b"rendered-png"),
            None
        );
        assert_eq!(session.epoch(), epoch_after);

        // Disconnecting the wire leaves the overwritten image bytes intact.
        assert!(
            session
                .exec(DisconnectSockets {
                    connection: wire_id
                })
                .is_done()
        );
        let Some(Payload::Image(after_disconnect)) = session.document().object_payload(image_id)
        else {
            panic!("expected image");
        };
        assert_eq!(after_disconnect.asset, new_asset);
    }

    #[test]
    fn overwrite_path_from_node_updates_geometry_without_history_and_dedups() {
        let mut session = Session::new(Vec2::new(1280.0, 720.0));
        let OpResult::Done(path_id) = session.exec(AddObject {
            name: "OutPath".into(),
            object: NewObject::Path(crate::VectorPath::rectangle(10.0, 10.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add path");
        };

        session.mark_saved();
        let history_before = session.history().len();
        let next = crate::VectorPath::rectangle(20.0, 30.0, 0.0);

        assert!(session.overwrite_path_from_node(path_id, next.clone()));
        assert_eq!(session.history().len(), history_before);
        assert!(session.is_dirty());
        let epoch_after = session.epoch();

        // Identical overwrite is a no-op
        assert!(!session.overwrite_path_from_node(path_id, next));
        assert_eq!(session.epoch(), epoch_after);
    }

    #[test]
    fn overwrite_path_geometry_from_node_preserves_style_and_dedups() {
        let mut session = Session::new(Vec2::new(1280.0, 720.0));
        let mut styled = crate::VectorPath::rectangle(10.0, 10.0, 4.0);
        let custom_fill = Some(crate::Paint::Solid(crate::Rgba::new(0.2, 0.6, 1.0, 1.0)));
        let custom_stroke = crate::Paint::Solid(crate::Rgba::new(1.0, 0.3, 0.1, 1.0));
        styled.fill = custom_fill.clone();
        styled.stroke = custom_stroke.clone();
        styled.stroke_width = 3.5;
        styled.border_dashed = true;
        styled.border_dash_length = 8.0;
        styled.border_dash_gap = 4.0;
        styled.url = Some(std::sync::Arc::from("https://example.com"));

        let OpResult::Done(path_id) = session.exec(AddObject {
            name: "StyledOutPath".into(),
            object: NewObject::Path(styled),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add path");
        };

        session.mark_saved();
        let history_before = session.history().len();
        let next_geom = crate::VectorPath::rectangle(40.0, 20.0, 0.0).geometry;

        assert!(session.overwrite_path_geometry_from_node(path_id, next_geom.clone()));
        assert_eq!(session.history().len(), history_before);
        assert!(session.is_dirty());
        let epoch_after = session.epoch();

        let Some(Payload::Path(updated)) = session.document().object_payload(path_id) else {
            panic!("expected path");
        };
        assert_eq!(updated.geometry, next_geom);
        assert_eq!(updated.corner_radius, 4.0);
        assert_eq!(updated.fill, custom_fill);
        assert_eq!(updated.stroke, custom_stroke);
        assert_eq!(updated.stroke_width, 3.5);
        assert!(updated.border_dashed);
        assert_eq!(updated.border_dash_length, 8.0);
        assert_eq!(updated.border_dash_gap, 4.0);
        assert_eq!(updated.url.as_deref(), Some("https://example.com"));

        // Identical geometry overwrite is a no-op
        assert!(!session.overwrite_path_geometry_from_node(path_id, next_geom));
        assert_eq!(session.epoch(), epoch_after);

        // Invalid single-anchor subpath is rejected without bumping epoch or dirtying
        session.mark_saved();
        let invalid_geom = duckx_geom::PathData::single(
            duckx_geom::SubPath::new(
                vec![duckx_geom::PathAnchor::corner(duckx_geom::Point::new(
                    0.0, 0.0,
                ))],
                false,
            ),
            duckx_geom::FillRule::EvenOdd,
        );
        assert!(!session.overwrite_path_geometry_from_node(path_id, invalid_geom));
        assert_eq!(session.epoch(), epoch_after);
        assert!(!session.is_dirty());
    }

    #[test]
    fn overwrite_outline_path_geometry_preserves_em_scale_and_avoids_reload_dirty() {
        let mut session = Session::new(Vec2::new(1280.0, 720.0));
        let mut styled = crate::VectorPath::rectangle(10.0, 20.0, 3.0);
        let custom_fill = Some(crate::Paint::Solid(crate::Rgba::new(0.1, 0.8, 0.4, 1.0)));
        let custom_stroke = crate::Paint::Solid(crate::Rgba::new(0.9, 0.2, 0.3, 1.0));
        styled.fill = custom_fill.clone();
        styled.stroke = custom_stroke.clone();
        styled.stroke_width = 2.5;

        let OpResult::Done(path_id) = session.exec(AddObject {
            name: "OutlineTarget".into(),
            object: NewObject::Path(styled),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add path");
        };

        session.mark_saved();
        let history_before = session.history().len();
        let mut ref_font_size = None;

        // Initial sync: raw height matches target height (20.0) at font_size 24.0
        let raw_24 = crate::VectorPath::rectangle(10.0, 20.0, 0.0).geometry;
        assert!(!session.overwrite_outline_path_geometry_from_node(
            path_id,
            raw_24,
            24.0,
            &mut ref_font_size,
        ));
        assert_eq!(ref_font_size, Some(24.0));
        assert!(!session.is_dirty());

        // Source font_size jumps 3x (24 -> 72), raw geometry jumps 3x (20 -> 60).
        // Target height must stay 20.0 and approx-eq dedup keeps it clean.
        let raw_72_same = crate::VectorPath::rectangle(30.0, 60.0, 0.0).geometry;
        assert!(!session.overwrite_outline_path_geometry_from_node(
            path_id,
            raw_72_same,
            72.0,
            &mut ref_font_size,
        ));
        assert!(!session.is_dirty());

        // New text at font_size 72 with 0.75x height (45.0) scales to 0.75x of 20.0 (= 15.0).
        let raw_72_shorter = crate::VectorPath::rectangle(36.0, 45.0, 0.0).geometry;
        assert!(session.overwrite_outline_path_geometry_from_node(
            path_id,
            raw_72_shorter.clone(),
            72.0,
            &mut ref_font_size,
        ));
        assert_eq!(session.history().len(), history_before);
        assert!(session.is_dirty());

        let Some(Payload::Path(updated)) = session.document().object_payload(path_id) else {
            panic!("expected path");
        };
        let b = updated.geometry.control_bounds().expect("bounds");
        assert!((b.width() - 12.0).abs() < 1e-2, "expected width 12, got {}", b.width());
        assert!((b.height() - 15.0).abs() < 1e-2, "expected height 15, got {}", b.height());
        assert_eq!(updated.corner_radius, 3.0);
        assert_eq!(updated.fill, custom_fill);
        assert_eq!(updated.stroke, custom_stroke);
        assert_eq!(updated.stroke_width, 2.5);

        // Simulate reload: fresh ref_font_size recovers ~24.0 and skips dirtying.
        session.mark_saved();
        let mut reloaded_ref = None;
        assert!(!session.overwrite_outline_path_geometry_from_node(
            path_id,
            raw_72_shorter,
            72.0,
            &mut reloaded_ref,
        ));
        let recovered = reloaded_ref.expect("reloaded ref");
        assert!((recovered - 24.0).abs() < 1e-2, "expected ~24.0, got {recovered}");
        assert!(!session.is_dirty());

        // Degenerate flat target (height < 1.0) falls back to src_font_size.
        let OpResult::Done(flat_id) = session.exec(AddObject {
            name: "FlatTarget".into(),
            object: NewObject::Path(crate::VectorPath::rectangle(20.0, 0.5, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add flat path");
        };
        let mut flat_ref = None;
        let incoming = crate::VectorPath::rectangle(10.0, 20.0, 0.0).geometry;
        assert!(session.overwrite_outline_path_geometry_from_node(
            flat_id,
            incoming,
            32.0,
            &mut flat_ref,
        ));
        assert_eq!(flat_ref, Some(32.0));
        let Some(Payload::Path(flat_updated)) = session.document().object_payload(flat_id) else {
            panic!("expected flat path");
        };
        let fb = flat_updated.geometry.control_bounds().expect("flat bounds");
        assert!((fb.height() - 20.0).abs() < 1e-2, "expected height 20, got {}", fb.height());
    }
}

fn opt_vec2_approx_eq(
    a: Option<duckx_geom::Vec2>,
    b: Option<duckx_geom::Vec2>,
    eps: f64,
) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(va), Some(vb)) => (va.x - vb.x).abs() <= eps && (va.y - vb.y).abs() <= eps,
        _ => false,
    }
}

fn path_data_approx_eq(
    a: &duckx_geom::PathData,
    b: &duckx_geom::PathData,
    eps: f64,
) -> bool {
    if a.fill_rule != b.fill_rule || a.subpaths.len() != b.subpaths.len() {
        return false;
    }
    a.subpaths.iter().zip(b.subpaths.iter()).all(|(sa, sb)| {
        sa.closed == sb.closed
            && sa.points.len() == sb.points.len()
            && sa.points.iter().zip(sb.points.iter()).all(|(pa, pb)| {
                (pa.anchor.x - pb.anchor.x).abs() <= eps
                    && (pa.anchor.y - pb.anchor.y).abs() <= eps
                    && opt_vec2_approx_eq(pa.handle_in, pb.handle_in, eps)
                    && opt_vec2_approx_eq(pa.handle_out, pb.handle_out, eps)
            })
    })
}

#[cfg(test)]
mod image_to_ascii_tests {
    use crate::data::{
        AsciiArtboard, AsciiFill, AsciiLayerKind, AsciiStroke, NodeKind, NodePayload,
    };
    use crate::math::{Transform2D, Vec2};
    use crate::ops::{AddObject, ConnectSockets, NewObject, OpResult};
    use crate::{Payload, Session, SocketKey};

    #[test]
    fn overwrite_ascii_grid_from_node_preserves_layers_and_skips_history() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(board_id) = session.exec(AddObject {
            object: NewObject::AsciiArtboard(AsciiArtboard::new()),
            transform: Transform2D::IDENTITY,
            name: "Board".to_string(),
            parent: None,
        }) else {
            panic!("add board");
        };
        let OpResult::Done(node_id) = session.exec(AddObject {
            object: NewObject::Node(NodePayload::new(NodeKind::ImageToAscii)),
            transform: Transform2D::IDENTITY,
            name: "ToAscii".to_string(),
            parent: None,
        }) else {
            panic!("add node");
        };
        assert!(
            session
                .exec(ConnectSockets {
                    from_object: node_id,
                    from_socket: SocketKey::TEXT,
                    to_object: board_id,
                    to_socket: SocketKey::TEXT,
                })
                .is_done()
        );
        assert_eq!(
            session.document().connected_ascii_targets(node_id),
            vec![board_id]
        );

        let cells = vec!['#'; 6 * 3];
        assert!(session.overwrite_ascii_grid_from_node(board_id, 6, 3, &cells, true));
        // Must not push an undo history entry (only AddObject ×2 + ConnectSockets).
        session.undo();
        assert_eq!(session.document().connected_ascii_targets(node_id), vec![]);
        session.redo();
        assert_eq!(
            session.document().connected_ascii_targets(node_id),
            vec![board_id]
        );
        let Payload::AsciiArtboard(mut board) = session.document().object_payload(board_id).unwrap()
        else {
            panic!("board payload");
        };
        assert_eq!(board.grid_width, 6);
        assert_eq!(board.grid_height, 3);
        assert_eq!(board.char_at(0, 0), '#');

        // Repeating the identical update is a no-op.
        assert!(!session.overwrite_ascii_grid_from_node(board_id, 6, 3, &cells, true));

        // Add a Rectangle layer above and ensure ImageToAscii updates the bottom layer only.
        let rect_id = board.add_layer(
            "Overlay",
            AsciiLayerKind::Rect {
                x: 0,
                y: 0,
                width: 4,
                height: 3,
                stroke: AsciiStroke::default(),
                fill: AsciiFill::None,
                border_radius: 0,
                shadow: false,
                merge_junctions: true,
            },
        );
        assert!(
            session
                .document
                .replace_payload(board_id, Payload::AsciiArtboard(board))
        );
        let next_cells = vec!['@'; 6 * 3];
        assert!(session.overwrite_ascii_grid_from_node(board_id, 6, 3, &next_cells, false));
        let Payload::AsciiArtboard(after) = session.document().object_payload(board_id).unwrap()
        else {
            panic!("board payload after");
        };
        assert_eq!(after.layers.len(), 2);
        assert_eq!(after.layers[0].name, "Background");
        assert!(after.layer(rect_id).is_some());
        assert_eq!(after.char_at(1, 1), '@');
    }
}
