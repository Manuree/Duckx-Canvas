//! Color Palette card UI state, hover/HEX-copy interaction, and editing helpers.

use std::sync::Arc;
use std::time::Duration;

use crate::project::TextPaint;
use duckx_core::point_in_poly;
use gpui::ClipboardItem;
use gpui_duckx::{ColorPaletteHitZone, ColorPaletteLayout};

use super::*;

#[derive(Default)]
pub(crate) struct ColorPaletteUiState {
    pub(crate) hovered: Option<(ObjectId, u64)>,
    pub(crate) hovered_label: Option<(ObjectId, u64)>,
    pub(crate) hovered_add: Option<ObjectId>,
    pub(crate) copied: Option<(ObjectId, u64)>,
    pub(crate) copied_gen: u64,
    pub(crate) active_swatch: Option<(ObjectId, u64)>,
    pub(crate) reorder_mode: Option<ObjectId>,
}

impl ColorPaletteUiState {
    pub(crate) fn reset(&mut self) {
        self.hovered = None;
        self.hovered_label = None;
        self.hovered_add = None;
        self.copied = None;
        self.active_swatch = None;
        self.reorder_mode = None;
    }

    pub(crate) fn close_popovers(&mut self) {
        self.hovered = None;
        self.hovered_label = None;
        self.hovered_add = None;
    }
}

const EXTRA_SWATCH_PRESETS: [(&str, [f32; 3]); 8] = [
    ("Coral", [0.953, 0.545, 0.659]),
    ("Amber", [0.976, 0.886, 0.686]),
    ("Teal", [0.580, 0.886, 0.835]),
    ("Sapphire", [0.455, 0.780, 0.925]),
    ("Mauve", [0.796, 0.651, 0.969]),
    ("Flamingo", [0.949, 0.804, 0.804]),
    ("Green", [0.651, 0.890, 0.631]),
    ("Slate", [0.424, 0.439, 0.525]),
];

impl Editor {
    pub(super) fn add_color_palette_at(
        &mut self,
        world: Vec2,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pal = ColorPalette::new();
        let pos = Vec2::new(world.x - pal.width * 0.5, world.y - pal.height * 0.5);
        if let OpResult::Done(id) = self.session.exec(AddObject {
            name: "Color Palette".into(),
            object: NewObject::ColorPalette(pal),
            transform: Transform2D {
                translation: pos,
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) {
            self.session.select_only(id);
            self.set_tool("select", window, cx);
            cx.notify();
        }
    }

    pub(crate) fn edit_active_color_palette(
        &mut self,
        cx: &mut Context<Self>,
        coalesce: bool,
        f: impl FnOnce(&mut ColorPalette) -> bool,
    ) {
        let Some(id) = (self.session.selection().len() == 1)
            .then(|| self.session.selection().iter().next())
            .flatten()
        else {
            return;
        };
        let Some(Payload::ColorPalette(mut pal)) = self.session.document().object_payload(id)
        else {
            return;
        };
        if f(&mut pal) {
            pal.recompute_size();
            let _ = self.session.exec(SetColorPalette {
                id,
                palette: pal,
                coalesce,
            });
            cx.notify();
        }
    }

    pub(super) fn copy_palette_swatch_hex(
        &mut self,
        id: ObjectId,
        swatch_id: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(Payload::ColorPalette(pal)) = self.session.document().object_payload(id) else {
            return;
        };
        let Some(swatch) = pal.swatches.iter().find(|s| s.id == swatch_id) else {
            return;
        };
        let hex = swatch.hex_string();
        cx.write_to_clipboard(ClipboardItem::new_string(hex));
        self.color_palette_ui.copied = Some((id, swatch_id));
        self.color_palette_ui.copied_gen = self.color_palette_ui.copied_gen.wrapping_add(1);
        let gen_id = self.color_palette_ui.copied_gen;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1200))
                .await;
            let _ = this.update(cx, |editor, cx| {
                if editor.color_palette_ui.copied_gen == gen_id {
                    editor.color_palette_ui.copied = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn update_color_palette_hover(
        &mut self,
        stage_pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut new_hovered: Option<(ObjectId, u64)> = None;
        let mut new_hovered_label: Option<(ObjectId, u64)> = None;
        let mut new_hovered_add: Option<ObjectId> = None;
        let zoom = self.session.context().viewport().zoom().max(0.05);
        let selection = self.session.selection().clone();

        for id in self.session.document().stack_order().into_iter().rev() {
            let Some(Payload::ColorPalette(pal)) = self.session.document().object_payload(id)
            else {
                continue;
            };
            let Some(layout) = color_palette_layout_for(&self.session, id, &pal) else {
                continue;
            };
            let show_add = selection.contains(id);
            if let Some(zone) = layout.hit_test(
                stage_pos,
                show_add && pal.swatches.len() < ColorPalette::MAX_SWATCHES,
            ) {
                match zone {
                    ColorPaletteHitZone::AddSwatch => {
                        new_hovered_add = Some(id);
                    }
                    ColorPaletteHitZone::Swatch(sid) => {
                        new_hovered = Some((id, sid));
                    }
                    ColorPaletteHitZone::SwatchLabel(sid) => {
                        new_hovered = Some((id, sid));
                        new_hovered_label = Some((id, sid));
                    }
                    ColorPaletteHitZone::HeaderTitle | ColorPaletteHitZone::Card => {}
                }
                break;
            }
            let _ = zoom;
        }

        if new_hovered != self.color_palette_ui.hovered
            || new_hovered_label != self.color_palette_ui.hovered_label
            || new_hovered_add != self.color_palette_ui.hovered_add
        {
            self.color_palette_ui.hovered = new_hovered;
            self.color_palette_ui.hovered_label = new_hovered_label;
            self.color_palette_ui.hovered_add = new_hovered_add;
            cx.notify();
        }
        new_hovered.is_some() || new_hovered_add.is_some()
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn try_color_palette_pointer_down(
        &mut self,
        id: ObjectId,
        at: Point<Pixels>,
        shift: bool,
        alt: bool,
        click_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if alt || shift {
            return false;
        }
        if self.session.selection().len() > 1 && self.session.selection().contains(id) {
            return false;
        }
        let Some(Payload::ColorPalette(mut pal)) = self.session.document().object_payload(id)
        else {
            return false;
        };
        let Some(layout) = color_palette_layout_for(&self.session, id, &pal) else {
            return false;
        };
        let show_add =
            self.session.selection().contains(id) && pal.swatches.len() < ColorPalette::MAX_SWATCHES;
        let Some(zone) = layout.hit_test(at, show_add) else {
            return false;
        };
        let reorder_mode = self.color_palette_ui.reorder_mode == Some(id);
        match zone {
            ColorPaletteHitZone::AddSwatch => {
                self.session.select_only(id);
                let idx = pal.swatches.len() % EXTRA_SWATCH_PRESETS.len();
                let (name, rgb) = EXTRA_SWATCH_PRESETS[idx];
                if let Some(new_id) = pal.add_swatch(name, Rgba::new(rgb[0], rgb[1], rgb[2], 1.0)) {
                    self.color_palette_ui.active_swatch = Some((id, new_id));
                    let _ = self.session.exec(SetColorPalette {
                        id,
                        palette: pal,
                        coalesce: false,
                    });
                }
                cx.notify();
                true
            }
            ColorPaletteHitZone::HeaderTitle if click_count >= 2 => {
                self.session.select_only(id);
                self.begin_color_palette_title_edit(id, window, cx);
                true
            }
            ColorPaletteHitZone::SwatchLabel(swatch_id) if click_count >= 2 => {
                self.session.select_only(id);
                self.color_palette_ui.active_swatch = Some((id, swatch_id));
                if self.color_palette_ui.copied == Some((id, swatch_id)) {
                    self.color_palette_ui.copied = None;
                }
                self.begin_color_palette_swatch_name_edit(id, swatch_id, window, cx);
                true
            }
            ColorPaletteHitZone::Swatch(swatch_id) if click_count >= 2 => {
                self.session.select_only(id);
                self.color_palette_ui.active_swatch = Some((id, swatch_id));
                if !reorder_mode {
                    self.picker = Some(TextChrome::PaletteSwatch);
                }
                cx.notify();
                true
            }
            ColorPaletteHitZone::Swatch(swatch_id)
            | ColorPaletteHitZone::SwatchLabel(swatch_id) => {
                self.session.select_only(id);
                self.color_palette_ui.active_swatch = Some((id, swatch_id));
                let from_label = matches!(zone, ColorPaletteHitZone::SwatchLabel(_));
                let origin_screen = Vec2::new(at.x.as_f32(), at.y.as_f32());
                if reorder_mode {
                    self.drag = Some(Drag::PaletteSwatchReorder(PaletteSwatchReorderDrag {
                        palette_id: id,
                        swatch_id,
                        origin_screen,
                        active: false,
                    }));
                    self.ensure_drag_poll(window, cx);
                } else if let Some(swatch) = pal.swatches.iter().find(|s| s.id == swatch_id) {
                    self.drag = Some(Drag::PaletteSwatchColor(PaletteSwatchColorDrag {
                        palette_id: id,
                        swatch_id,
                        color: swatch.color,
                        name: Arc::clone(&swatch.name),
                        origin_screen,
                        current_screen: origin_screen,
                        last_sample_screen: origin_screen,
                        angle_rad: 0.0,
                        angular_vel: 0.0,
                        last_step: Instant::now(),
                        active: false,
                        from_label,
                    }));
                    self.ensure_drag_poll(window, cx);
                }
                cx.notify();
                true
            }
            ColorPaletteHitZone::HeaderTitle | ColorPaletteHitZone::Card => false,
        }
    }

    pub(super) fn finish_palette_swatch_drag(
        &mut self,
        drag: PaletteSwatchColorDrag,
        screen: Vec2,
        keys: GestureKeys,
        cx: &mut Context<Self>,
    ) {
        let consumed_by_picker = cx
            .try_global::<ActiveColorDrop>()
            .is_some_and(|d| d.consumed);
        if cx.has_global::<ActiveColorDrop>() {
            cx.remove_global::<ActiveColorDrop>();
        }
        if !drag.active {
            if !drag.from_label {
                self.copy_palette_swatch_hex(drag.palette_id, drag.swatch_id, cx);
            }
            return;
        }
        if consumed_by_picker {
            self.confirm_node_param_gesture(cx);
            cx.notify();
            return;
        }
        self.apply_dropped_palette_color(drag, screen, keys.alt, cx);
    }

    fn apply_dropped_palette_color(
        &mut self,
        drag: PaletteSwatchColorDrag,
        screen: Vec2,
        alt: bool,
        cx: &mut Context<Self>,
    ) {
        let at = point(px(screen.x), px(screen.y));
        let viewport = self.session.context().viewport();
        let zoom = viewport.zoom().max(0.05);
        let world = viewport.screen_to_world(screen);
        let color = drag.color;
        let stack: Vec<ObjectId> = self
            .session
            .document()
            .stack_order()
            .into_iter()
            .rev()
            .collect();

        // 1. Node card fallback (Color, Blank, ChromaKey).
        for &id in &stack {
            let Some(Payload::Node(mut node)) = self.session.document().object_payload(id) else {
                continue;
            };
            let Some(bounds) = project_bounds(&self.session, id) else {
                continue;
            };
            if !bounds.contains(&at) {
                continue;
            }
            let changed = match &mut node.params {
                NodeParams::Color {
                    r,
                    g,
                    b,
                    a,
                    is_gradient,
                    ..
                } => {
                    *r = color.r;
                    *g = color.g;
                    *b = color.b;
                    *a = color.a;
                    *is_gradient = false;
                    true
                }
                NodeParams::Blank {
                    background,
                    r,
                    g,
                    b,
                    ..
                } => {
                    *background = BlankBackground::Custom;
                    *r = (color.r.clamp(0.0, 1.0) * 255.0).round();
                    *g = (color.g.clamp(0.0, 1.0) * 255.0).round();
                    *b = (color.b.clamp(0.0, 1.0) * 255.0).round();
                    true
                }
                NodeParams::ChromaKey {
                    key_r,
                    key_g,
                    key_b,
                    ..
                } => {
                    *key_r = (color.r.clamp(0.0, 1.0) * 255.0).round();
                    *key_g = (color.g.clamp(0.0, 1.0) * 255.0).round();
                    *key_b = (color.b.clamp(0.0, 1.0) * 255.0).round();
                    true
                }
                _ => false,
            };
            if changed {
                self.set_node_params(id, node.params, false, cx);
            } else {
                cx.notify();
            }
            return;
        }

        // 2. Flow connector hit-test.
        let flow_tol = FLOW_HIT_TOLERANCE / zoom;
        for &id in &stack {
            let Some(Payload::Flow(mut flow)) = self.session.document().object_payload(id) else {
                continue;
            };
            let Some(geom) = self.session.document().resolve_flow(id) else {
                continue;
            };
            if geom.distance_to(world) <= flow_tol {
                flow.stroke = color;
                if color.a > 0.001 && flow.stroke_width <= 0.001 {
                    flow.stroke_width = 2.0;
                }
                let _ = self.session.exec(ApplyPayloads {
                    updates: vec![(id, Payload::Flow(flow))],
                    transforms: Vec::new(),
                    coalesce: false,
                });
                cx.notify();
                return;
            }
        }

        // 3. Canvas objects in reverse z-order.
        for &id in &stack {
            let Some(payload) = self.session.document().object_payload(id) else {
                continue;
            };
            if matches!(payload, Payload::Node(_) | Payload::Group(_) | Payload::Flow(_)) {
                continue;
            }
            let Some(object) = self.session.document().object(id) else {
                continue;
            };
            let local_size = payload.size();
            let hit = if object.transform().rotation.abs() > 1e-4 {
                let local = world_to_local_point(world, object.transform(), local_size);
                local.x >= 0.0
                    && local.x <= local_size.x
                    && local.y >= 0.0
                    && local.y <= local_size.y
            } else {
                project_bounds(&self.session, id).is_some_and(|b| b.contains(&at))
            };
            if !hit {
                continue;
            }

            match payload {
                Payload::ColorPalette(mut target_pal) => {
                    let hit_swatch = color_palette_layout_for(&self.session, id, &target_pal)
                        .and_then(|layout| layout.hit_test(at, false))
                        .and_then(|zone| match zone {
                            ColorPaletteHitZone::Swatch(sid)
                            | ColorPaletteHitZone::SwatchLabel(sid) => Some(sid),
                            _ => None,
                        });
                    let changed = if id == drag.palette_id {
                        false
                    } else if let Some(target_sid) = hit_swatch {
                        target_pal.update_swatch(target_sid, None, Some(color))
                    } else {
                        target_pal.add_swatch(Arc::clone(&drag.name), color).is_some()
                    };
                    if changed {
                        let _ = self.session.exec(SetColorPalette {
                            id,
                            palette: target_pal,
                            coalesce: false,
                        });
                    }
                    cx.notify();
                    return;
                }
                Payload::Path(mut path) => {
                    let stroke_only_open = !path.geometry.subpaths.iter().any(|s| s.closed)
                        && path.fill.is_none()
                        && path.stroke_width > 0.001;
                    if alt || stroke_only_open {
                        path.stroke = Paint::Solid(color);
                        if color.a > 0.001 && path.stroke_width <= 0.001 {
                            path.stroke_width = 2.0;
                        }
                    } else {
                        path.fill = Some(Paint::Solid(color));
                    }
                    let _ = self.session.exec(ApplyPayloads {
                        updates: vec![(id, Payload::Path(path))],
                        transforms: Vec::new(),
                        coalesce: false,
                    });
                    cx.notify();
                    return;
                }
                Payload::Text(mut text) => {
                    if alt {
                        text.fill = color;
                    } else {
                        text.color = color;
                    }
                    let _ = self.session.exec(ApplyPayloads {
                        updates: vec![(id, Payload::Text(text))],
                        transforms: Vec::new(),
                        coalesce: false,
                    });
                    cx.notify();
                    return;
                }
                Payload::Line(mut line) => {
                    line.stroke = color;
                    if color.a > 0.001 && line.stroke_width <= 0.001 {
                        line.stroke_width = 2.0;
                    }
                    let _ = self.session.exec(ApplyPayloads {
                        updates: vec![(id, Payload::Line(line))],
                        transforms: Vec::new(),
                        coalesce: false,
                    });
                    cx.notify();
                    return;
                }
                Payload::Draw(mut draw) => {
                    draw.set_stroke_color(color);
                    if color.a > 0.001 && draw.default_width <= 0.001 {
                        draw.adjust_stroke_width(2.0);
                    }
                    let _ = self.session.exec(ApplyPayloads {
                        updates: vec![(id, Payload::Draw(draw))],
                        transforms: Vec::new(),
                        coalesce: false,
                    });
                    cx.notify();
                    return;
                }
                Payload::Frame(mut frame) => {
                    if alt {
                        frame.stroke = color;
                        if color.a > 0.001 && frame.stroke_width <= 0.001 {
                            frame.stroke_width = 2.0;
                        }
                    } else {
                        frame.fill = color;
                    }
                    let _ = self.session.exec(ApplyPayloads {
                        updates: vec![(id, Payload::Frame(frame))],
                        transforms: Vec::new(),
                        coalesce: false,
                    });
                    cx.notify();
                    return;
                }
                Payload::Bookmark(mut bm) => {
                    if alt {
                        bm.text_color = color;
                    } else {
                        bm.fill = color;
                    }
                    let _ = self.session.exec(ApplyPayloads {
                        updates: vec![(id, Payload::Bookmark(bm))],
                        transforms: Vec::new(),
                        coalesce: false,
                    });
                    cx.notify();
                    return;
                }
                Payload::Svg(mut svg) => {
                    svg.color = color;
                    svg.preserve_colors = false;
                    let _ = self.session.exec(ApplyPayloads {
                        updates: vec![(id, Payload::Svg(svg))],
                        transforms: Vec::new(),
                        coalesce: false,
                    });
                    cx.notify();
                    return;
                }
                Payload::ComicGrid(mut grid) => {
                    let local = world_to_local_point(world, object.transform(), local_size);
                    let eval = grid.evaluate();
                    let hit_leaf = eval
                        .leaves
                        .iter()
                        .find(|leaf| point_in_poly((local.x, local.y), &leaf.polygon))
                        .map(|leaf| leaf.node_id);
                    if let Some(leaf_id) = hit_leaf {
                        grid.set_leaf_fill(leaf_id, Some(color));
                    } else {
                        grid.fill = color;
                    }
                    let _ = self.session.exec(ApplyPayloads {
                        updates: vec![(id, Payload::ComicGrid(grid))],
                        transforms: Vec::new(),
                        coalesce: false,
                    });
                    cx.notify();
                    return;
                }
                _ => {
                    cx.notify();
                    return;
                }
            }
        }
        cx.notify();
    }

    pub(super) fn step_palette_swatch_sway(&mut self) -> bool {
        let Some(Drag::PaletteSwatchColor(drag)) = &mut self.drag else {
            return false;
        };
        if !drag.active {
            return false;
        }
        let now = Instant::now();
        let dt = now.duration_since(drag.last_step).as_secs_f32().clamp(0.0, 0.05);
        drag.last_step = now;
        if dt > 0.0 {
            let accel = -260.0 * drag.angle_rad - 12.0 * drag.angular_vel;
            drag.angular_vel += accel * dt;
            drag.angle_rad = (drag.angle_rad + drag.angular_vel * dt).clamp(-0.55, 0.55);
        }
        drag.angle_rad.abs() > 0.002 || drag.angular_vel.abs() > 0.01
    }

    pub(super) fn palette_swatch_drag_overlay(&self, theme: &Theme) -> Option<AnyElement> {
        let Some(Drag::PaletteSwatchColor(drag)) = &self.drag else {
            return None;
        };
        if !drag.active {
            return None;
        }
        let center_x = drag.current_screen.x - 4.0;
        let center_y = drag.current_screen.y - 4.0;
        let angle = drag.angle_rad;
        let radius = theme.frame.radius(FrameTier::Small);
        let shadows = floating_drag_shadows(theme);
        let fill_color = to_hsla(ui_color(drag.color));

        let overlay = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let ox = bounds.origin.x.as_f32();
                let oy = bounds.origin.y.as_f32();
                let cx = ox + center_x;
                let cy = oy + center_y;
                if !shadows.is_empty() {
                    let shadow_bounds = Bounds {
                        origin: point(px(cx - 16.0), px(cy - 16.0)),
                        size: size(px(32.0), px(32.0)),
                    };
                    window.paint_drop_shadows(
                        shadow_bounds,
                        gpui::Corners::all(px(radius)),
                        &shadows,
                    );
                }
                if let Some(fill_path) =
                    rotated_rounded_rect_path(cx, cy, 32.0, 32.0, radius, angle)
                {
                    window.paint_path(fill_path, fill_color);
                }
            },
        )
        .absolute()
        .inset_0();
        Some(overlay.into_any_element())
    }
}

/// Shared floating drag-and-drop shadow stack used by the color palette preview
/// swatch and the live bridge cursor/badge.
pub(super) fn floating_drag_shadows(theme: &Theme) -> Vec<gpui::BoxShadow> {
    let mut shadows = elevation_shadows(theme, Elevation::Floating);
    if theme.panel_shadow_opacity > 0.0 {
        let key_alpha = (theme.panel_shadow_opacity * 1.6).clamp(0.12, 0.35);
        shadows.push(gpui::BoxShadow {
            color: to_hsla(Color::BLACK.with_alpha(key_alpha)),
            offset: point(px(0.0), px(3.0)),
            blur_radius: px(8.0),
            spread_radius: px(0.0),
            inset: false,
        });
    }
    shadows
}

fn rotated_rounded_rect_path(
    cx: f32,
    cy: f32,
    w: f32,
    h: f32,
    r: f32,
    angle: f32,
) -> Option<gpui::Path> {
    let hw = w * 0.5;
    let hh = h * 0.5;
    let cr = r.clamp(0.0, hw.min(hh));
    let k = 0.552_284_75 * cr;
    let (sin, cos) = angle.sin_cos();
    let xform = |lx: f32, ly: f32| point(px(cx + lx * cos - ly * sin), px(cy + lx * sin + ly * cos));

    let mut pb = PathBuilder::fill();
    pb.move_to(xform(-hw + cr, -hh));
    pb.line_to(xform(hw - cr, -hh));
    pb.cubic_bezier_to(
        xform(hw, -hh + cr),
        xform(hw - cr + k, -hh),
        xform(hw, -hh + cr - k),
    );
    pb.line_to(xform(hw, hh - cr));
    pb.cubic_bezier_to(
        xform(hw - cr, hh),
        xform(hw, hh - cr + k),
        xform(hw - cr + k, hh),
    );
    pb.line_to(xform(-hw + cr, hh));
    pb.cubic_bezier_to(
        xform(-hw, hh - cr),
        xform(-hw + cr - k, hh),
        xform(-hw, hh - cr + k),
    );
    pb.line_to(xform(-hw, -hh + cr));
    pb.cubic_bezier_to(
        xform(-hw + cr, -hh),
        xform(-hw, -hh + cr - k),
        xform(-hw + cr - k, -hh),
    );
    pb.close();
    pb.build().ok()
}

fn world_to_local_point(world: Vec2, transform: Transform2D, local_size: Vec2) -> Vec2 {
    let sx = if transform.scale.x.abs() > 1e-6 {
        transform.scale.x
    } else {
        1.0
    };
    let sy = if transform.scale.y.abs() > 1e-6 {
        transform.scale.y
    } else {
        1.0
    };
    let half = Vec2::new(local_size.x * sx * 0.5, local_size.y * sy * 0.5);
    let center = Vec2::new(
        transform.translation.x + half.x,
        transform.translation.y + half.y,
    );
    let dx = world.x - center.x;
    let dy = world.y - center.y;
    let (sin, cos) = (-transform.rotation).sin_cos();
    let rx = dx * cos - dy * sin;
    let ry = dx * sin + dy * cos;
    Vec2::new((rx + half.x) / sx, (ry + half.y) / sy)
}

/// Computes stage-local pill bounds, text-input bounds, swatch color, and typography
/// for inline renaming a Color Palette swatch name.
pub(super) fn color_palette_swatch_name_edit_spec(
    layout: &ColorPaletteLayout,
    swatch_id: u64,
    pal: &ColorPalette,
    zoom: f32,
    theme: &Theme,
) -> Option<(Bounds<Pixels>, Bounds<Pixels>, Rgba, TextPaint)> {
    let slot = layout.swatches.iter().find(|s| s.swatch_id == swatch_id)?;
    let swatch = pal.swatches.iter().find(|s| s.id == swatch_id)?;
    let z = zoom.max(0.05);
    let label_w = f32::from(slot.label_bounds.size.width);
    let label_h = f32::from(slot.label_bounds.size.height);
    let pill_w = label_w.max((132.0 * z).clamp(116.0, 210.0));
    let pill_h = label_h.max(26.0);
    let center_x = f32::from(slot.label_bounds.origin.x) + label_w * 0.5;
    let center_y = f32::from(slot.label_bounds.origin.y) + label_h * 0.5;
    let pill_bounds = Bounds {
        origin: point(px(center_x - pill_w * 0.5), px(center_y - pill_h * 0.5)),
        size: size(px(pill_w), px(pill_h)),
    };
    let left_inset = 22.0_f32;
    let right_inset = 6.0_f32;
    let text_bounds = Bounds {
        origin: point(
            px(f32::from(pill_bounds.origin.x) + left_inset),
            pill_bounds.origin.y,
        ),
        size: size(
            px((pill_w - left_inset - right_inset).max(24.0)),
            pill_bounds.size.height,
        ),
    };
    let font_size = (pal.label_font_size * z).max(11.5);
    let line_height = (font_size * 1.25).max(14.0);
    let paint = TextPaint {
        font_family: SharedString::from(UI_FONT_FAMILY),
        font_size: px(font_size),
        line_height: px(line_height),
        color: to_hsla(theme.text.primary),
        weight: 500.0,
        italic: false,
        strikethrough: false,
        align: gpui::TextAlign::Left,
        padding_x: px(2.0),
        padding_y: ((text_bounds.size.height - px(line_height)) * 0.5).max(px(0.0)),
        spans: Vec::new(),
    };
    Some((pill_bounds, text_bounds, swatch.color, paint))
}
