use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};

use duckx_core::MAX_COLOR_RAMP_STOPS;
use gpui::{
    App, AppContext, Corners, CursorStyle, DragMoveEvent, Empty, MouseButton, Pixels, Render,
    RenderImage, StatefulInteractiveElement, Styled, Window, canvas, checkerboard, div, px,
    relative,
};
use gpui_duckx::{FillPreview, FrameTier, Row, SurfaceKind, to_hsla};
use image::{Frame as ImageFrame, ImageBuffer, Rgba as ImgRgba};
use smallvec::SmallVec;

use super::*;

#[derive(Clone, Copy)]
struct ColorRampStopDrag {
    node_id: ObjectId,
}

#[derive(Clone, Copy)]
struct ColorRampPosDrag {
    node_id: ObjectId,
}

struct EmptyRampDragView;

impl Render for EmptyRampDragView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

struct CachedRampImage {
    key: u64,
    width: u32,
    height: u32,
    image: Arc<RenderImage>,
}

fn ramp_image_cache() -> &'static Mutex<Vec<CachedRampImage>> {
    static CACHE: OnceLock<Mutex<Vec<CachedRampImage>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

/// Rasterizes the ramp to a multi-row BGRA straight-alpha `RenderImage` so GPUI's
/// texture atlas bilinear filter never bleeds neighboring atlas rows vertically.
fn cached_ramp_image(
    window: &mut Window,
    ramp: &ColorRampParams,
    width_px: u32,
    height_px: u32,
) -> Arc<RenderImage> {
    let width = width_px.clamp(16, 512);
    let height = height_px.clamp(8, 64);

    let mut hasher = DefaultHasher::new();
    ramp.hash_bits(&mut hasher);
    width.hash(&mut hasher);
    height.hash(&mut hasher);
    let key = hasher.finish();

    let mut cache = ramp_image_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(pos) = cache
        .iter()
        .position(|e| e.key == key && e.width == width && e.height == height)
    {
        let img = cache[pos].image.clone();
        let entry = cache.remove(pos);
        cache.push(entry);
        return img;
    }

    let row_bytes = (width as usize) * 4;
    let mut row = vec![0u8; row_bytes];
    let denom = (width.saturating_sub(1)).max(1) as f32;
    for x in 0..width {
        let t = x as f32 / denom;
        let [r, g, b, a] = ramp.evaluate_rgba8(t);
        let i = x as usize * 4;
        // GPUI samples images as BGRA with straight alpha.
        row[i] = b;
        row[i + 1] = g;
        row[i + 2] = r;
        row[i + 3] = a;
    }

    let mut bytes = vec![0u8; row_bytes * (height as usize)];
    for y in 0..(height as usize) {
        let dst = y * row_bytes;
        bytes[dst..dst + row_bytes].copy_from_slice(&row);
    }

    let buffer = ImageBuffer::<ImgRgba<u8>, _>::from_raw(width, height, bytes)
        .expect("color ramp buffer matches width * height * 4");
    let image = Arc::new(RenderImage::new(SmallVec::<[ImageFrame; 1]>::from_elem(
        ImageFrame::new(buffer),
        1,
    )));

    const CACHE_LIMIT: usize = 32;
    if cache.len() >= CACHE_LIMIT
        && let Some(oldest) = cache.first()
    {
        let _ = window.drop_image(oldest.image.clone());
        cache.remove(0);
    }
    cache.push(CachedRampImage {
        key,
        width,
        height,
        image: image.clone(),
    });
    image
}

fn ramp_ratio_for_x(x: f32, bounds: Bounds<Pixels>) -> f32 {
    let w = bounds.size.width.as_f32().max(1e-4);
    ((x - bounds.origin.x.as_f32()) / w).clamp(0.0, 1.0)
}

fn current_ramp(editor: &Editor, obj_id: ObjectId) -> Option<ColorRampParams> {
    match editor.session.document().object_payload_ref(obj_id) {
        Some(Payload::Node(n)) => match &n.params {
            NodeParams::ColorRamp(r) => Some(r.clone()),
            _ => None,
        },
        _ => None,
    }
}

impl Editor {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn populate_color_card(
        &self,
        mut card: NodeCard,
        ctx: &NodeCardParamCtx<'_>,
        r: f32,
        g: f32,
        b: f32,
        a: f32,
        is_gradient: bool,
        gradient: &BlankGradient,
    ) -> NodeCard {
        let obj_id = ctx.obj_id;
        let view = ctx.view;
        let stored_gradient = gradient.clone();
        let fill = if is_gradient {
            ColorFill::from(blank_gradient_to_linear(&stored_gradient))
        } else {
            ColorFill::Solid(Color { r, g, b, a })
        };
        let (field_key, field_label) = if is_gradient {
            ("gradient", "Gradient")
        } else {
            ("color", "Color")
        };

        let fill_field = NodeField::color_fill(field_key, fill)
            .state_key("fill")
            .socket_key(None)
            .label(field_label)
            .tooltip("Solid color or linear gradient fill")
            .custom_colors(self.themes.custom_palette_colors())
            .custom_gradients(self.themes.custom_palette_gradients())
            .on_add_color({
                let v = view.clone();
                move |next, _, cx| {
                    v.update(cx, |this, cx| {
                        if this.themes.add_palette_color(next) {
                            cx.notify();
                        }
                    });
                }
            })
            .on_remove_color({
                let v = view.clone();
                move |next, _, cx| {
                    v.update(cx, |this, cx| {
                        if this.themes.remove_palette_color(next) {
                            cx.notify();
                        }
                    });
                }
            })
            .on_add_gradient({
                let v = view.clone();
                move |next, _, cx| {
                    v.update(cx, |this, cx| {
                        if this.themes.add_palette_gradient(next) {
                            cx.notify();
                        }
                    });
                }
            })
            .on_remove_gradient({
                let v = view.clone();
                move |next, _, cx| {
                    v.update(cx, |this, cx| {
                        if this.themes.remove_palette_gradient(&next) {
                            cx.notify();
                        }
                    });
                }
            })
            .on_fill_change({
                let v = view.clone();
                move |next, _, cx| {
                    let params = match next {
                        ColorFill::Solid(c) => NodeParams::Color {
                            r: c.r,
                            g: c.g,
                            b: c.b,
                            a: c.a,
                            is_gradient: false,
                            gradient: stored_gradient.clone(),
                        },
                        ColorFill::LinearGradient(grad) => NodeParams::Color {
                            r,
                            g,
                            b,
                            a,
                            is_gradient: true,
                            gradient: linear_to_blank_gradient(&grad),
                        },
                        ColorFill::RadialGradient(rad) => NodeParams::Color {
                            r,
                            g,
                            b,
                            a,
                            is_gradient: true,
                            gradient: linear_to_blank_gradient(&rad.to_linear(90.0)),
                        },
                        ColorFill::ConicGradient(c) => NodeParams::Color {
                            r,
                            g,
                            b,
                            a,
                            is_gradient: true,
                            gradient: linear_to_blank_gradient(&c.to_linear(90.0)),
                        },
                        ColorFill::DiamondGradient(d) => NodeParams::Color {
                            r,
                            g,
                            b,
                            a,
                            is_gradient: true,
                            gradient: linear_to_blank_gradient(&d.to_linear(90.0)),
                        },
                        ColorFill::FreeformGradient(f) => NodeParams::Color {
                            r,
                            g,
                            b,
                            a,
                            is_gradient: true,
                            gradient: linear_to_blank_gradient(&f.to_linear(90.0)),
                        },
                    };
                    v.update(cx, |this, cx| {
                        this.set_node_params(obj_id, params, true, cx);
                    });
                }
            });

        card = card.child(fill_field);
        card
    }

    pub(super) fn populate_color_ramp_card(
        &self,
        mut card: NodeCard,
        ctx: &NodeCardParamCtx<'_>,
        ramp: &ColorRampParams,
    ) -> NodeCard {
        let obj_id = ctx.obj_id;
        let doc = ctx.doc;
        let view = ctx.view;
        let theme = ctx.theme;
        let density = ctx.density;
        let ui_scale = (ctx.zoom
            * if ctx.pin_preview.is_some() {
                1.0
            } else {
                ctx.node.content_scale
            })
        .max(0.05);
        let action_theme = theme.scaled(ui_scale);
        let sizes = action_theme.control_sizes(density);

        let thumb_size = sizes.slider_thumb;
        let thumb_radius = px(action_theme.slider.thumb_radius.min(thumb_size * 0.5));
        let hit_h = thumb_size.max(sizes.min_hit_target);
        let rail_h = (sizes.color_rail * 1.6).round();
        let rail_radius = px(action_theme.frame.radius_min);
        let slider_rail_radius = rail_radius;

        let stop_count = ramp.stops.len();
        let active_idx = self
            .nodes
            .color_ramp_selected_stop
            .get(&obj_id)
            .copied()
            .unwrap_or(0)
            .min(stop_count.saturating_sub(1));
        let active_stop = ramp
            .stops
            .get(active_idx)
            .copied()
            .unwrap_or_else(|| ColorRampParams::default().stops[0]);

        let tools_open = self.nodes.color_ramp_tools_popover == Some(obj_id);
        let id_prefix = format!("ramp-{}", node_key(obj_id));

        // 1. Nested Gradient Editor Frame (matches ColorPicker::build_gradient_section)
        let stop_summary = format!(
            "{}/{} · {:.0}% · α {:.0}%",
            active_idx + 1,
            stop_count,
            active_stop.position * 100.0,
            active_stop.a * 100.0
        );

        let add_btn = Button::icon_square("plus")
            .id(SharedString::from(format!("{id_prefix}-add")))
            .compact()
            .disabled(stop_count >= MAX_COLOR_RAMP_STOPS)
            .tooltip("Add stop")
            .on_click({
                let v = view.clone();
                move |_, cx| {
                    v.update(cx, |this, cx| {
                        let Some(mut next) = current_ramp(this, obj_id) else {
                            return;
                        };
                        let cur = this
                            .nodes
                            .color_ramp_selected_stop
                            .get(&obj_id)
                            .copied()
                            .unwrap_or(0);
                        if let Some(new_idx) = next.add_stop_after(cur) {
                            this.nodes.color_ramp_selected_stop.insert(obj_id, new_idx);
                            this.set_node_params(obj_id, NodeParams::ColorRamp(next), false, cx);
                        }
                    });
                }
            })
            .theme(action_theme.clone())
            .density(density);

        let reverse_btn = Button::icon_square("arrows-left-right")
            .id(SharedString::from(format!("{id_prefix}-flip")))
            .compact()
            .tooltip("Flip stops")
            .on_click({
                let v = view.clone();
                move |_, cx| {
                    v.update(cx, |this, cx| {
                        let Some(mut next) = current_ramp(this, obj_id) else {
                            return;
                        };
                        let cur = this
                            .nodes
                            .color_ramp_selected_stop
                            .get(&obj_id)
                            .copied()
                            .unwrap_or(0);
                        let new_idx = next.flip(cur);
                        this.nodes.color_ramp_selected_stop.insert(obj_id, new_idx);
                        this.set_node_params(obj_id, NodeParams::ColorRamp(next), false, cx);
                    });
                }
            })
            .theme(action_theme.clone())
            .density(density);

        let tools_trigger = Button::icon_square("dots-vertical")
            .id(SharedString::from(format!("{id_prefix}-tools")))
            .compact()
            .selected(tools_open)
            .tooltip("Color Ramp Tools")
            .on_click({
                let v = view.clone();
                move |_, cx| {
                    v.update(cx, |this, cx| {
                        this.nodes.output_popover = None;
                        this.nodes.color_ramp_tools_popover =
                            if this.nodes.color_ramp_tools_popover == Some(obj_id) {
                                None
                            } else {
                                Some(obj_id)
                            };
                        cx.notify();
                    });
                }
            })
            .theme(action_theme.clone())
            .density(density);

        let tools_children: Vec<AnyElement> = if tools_open {
            let can_dist = stop_count >= 2;
            vec![
                Button::list_row("Flip Color Ramp", "")
                    .id(SharedString::from(format!("{id_prefix}-tool-flip")))
                    .icon("arrows-left-right")
                    .small()
                    .on_click({
                        let v = view.clone();
                        move |_, cx| {
                            v.update(cx, |this, cx| {
                                this.nodes.color_ramp_tools_popover = None;
                                let Some(mut next) = current_ramp(this, obj_id) else {
                                    return;
                                };
                                let cur = this
                                    .nodes
                                    .color_ramp_selected_stop
                                    .get(&obj_id)
                                    .copied()
                                    .unwrap_or(0);
                                let new_idx = next.flip(cur);
                                this.nodes.color_ramp_selected_stop.insert(obj_id, new_idx);
                                this.set_node_params(obj_id, NodeParams::ColorRamp(next), false, cx);
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density)
                    .into_any_element(),
                Button::list_row("Distribute Stops from Left", "")
                    .id(SharedString::from(format!("{id_prefix}-tool-dist-left")))
                    .icon("layout-distribute-horizontal")
                    .small()
                    .disabled(!can_dist)
                    .on_click({
                        let v = view.clone();
                        move |_, cx| {
                            v.update(cx, |this, cx| {
                                this.nodes.color_ramp_tools_popover = None;
                                let Some(mut next) = current_ramp(this, obj_id) else {
                                    return;
                                };
                                next.distribute_from_left();
                                this.set_node_params(obj_id, NodeParams::ColorRamp(next), false, cx);
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density)
                    .into_any_element(),
                Button::list_row("Distribute Stops Evenly", "")
                    .id(SharedString::from(format!("{id_prefix}-tool-dist-even")))
                    .icon("layout-distribute-horizontal")
                    .small()
                    .disabled(!can_dist)
                    .on_click({
                        let v = view.clone();
                        move |_, cx| {
                            v.update(cx, |this, cx| {
                                this.nodes.color_ramp_tools_popover = None;
                                let Some(mut next) = current_ramp(this, obj_id) else {
                                    return;
                                };
                                next.distribute_evenly();
                                this.set_node_params(obj_id, NodeParams::ColorRamp(next), false, cx);
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density)
                    .into_any_element(),
                Button::list_row("Reset Color Ramp", "")
                    .id(SharedString::from(format!("{id_prefix}-tool-reset")))
                    .icon("refresh")
                    .small()
                    .on_click({
                        let v = view.clone();
                        move |_, cx| {
                            v.update(cx, |this, cx| {
                                this.nodes.color_ramp_tools_popover = None;
                                this.nodes.color_ramp_selected_stop.insert(obj_id, 0);
                                this.set_node_params(
                                    obj_id,
                                    NodeParams::ColorRamp(ColorRampParams::default()),
                                    false,
                                    cx,
                                );
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density)
                    .into_any_element(),
            ]
        } else {
            Vec::new()
        };

        let tools_popover = Popover::new(SharedString::from(format!("{id_prefix}-tools-pop")))
            .trigger(tools_trigger)
            .open(tools_open)
            .placement(PopoverPlacement::BottomRight)
            .width(px(220.0))
            .col()
            .on_close({
                let v = view.clone();
                move |_, cx| {
                    v.update(cx, |this, cx| {
                        if this.nodes.color_ramp_tools_popover == Some(obj_id) {
                            this.nodes.color_ramp_tools_popover = None;
                            cx.notify();
                        }
                    });
                }
            })
            .theme(theme.clone())
            .density(density)
            .children(tools_children);

        let remove_btn = Button::icon_square("trash")
            .id(SharedString::from(format!("{id_prefix}-remove")))
            .compact()
            .danger(true)
            .disabled(stop_count <= 1)
            .tooltip("Remove stop")
            .on_click({
                let v = view.clone();
                move |_, cx| {
                    v.update(cx, |this, cx| {
                        let Some(mut next) = current_ramp(this, obj_id) else {
                            return;
                        };
                        let cur = this
                            .nodes
                            .color_ramp_selected_stop
                            .get(&obj_id)
                            .copied()
                            .unwrap_or(0);
                        if let Some(new_idx) = next.remove_stop(cur) {
                            this.nodes.color_ramp_selected_stop.insert(obj_id, new_idx);
                            this.set_node_params(obj_id, NodeParams::ColorRamp(next), false, cx);
                        }
                    });
                }
            })
            .theme(action_theme.clone())
            .density(density);

        let header_row = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(action_theme.frame.gap(FrameTier::Small)))
            .child(
                div().flex_1().min_w_0().overflow_hidden().child(
                    UiText::new(stop_summary)
                        .xs()
                        .mono()
                        .secondary()
                        .nowrap()
                        .theme(action_theme.clone()),
                ),
            )
            .child(
                div().flex_shrink_0().child(
                    Row::new()
                        .gap_small()
                        .theme(action_theme.clone())
                        .density(density)
                        .child(add_btn)
                        .child(reverse_btn)
                        .child(tools_popover)
                        .child(remove_btn),
                ),
            );

        // Ramp bar with multi-row RenderImage (no 1px atlas bleed) + FillPreview handles
        let ramp_for_paint = ramp.clone();
        let bounds_cell: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
        let bounds_writer = bounds_cell.clone();

        let gradient_canvas = canvas(
            move |bounds, window, _| {
                bounds_writer.set(Some(bounds));
                let scale = window.scale_factor();
                let w = (bounds.size.width.as_f32() * scale)
                    .round()
                    .clamp(16.0, 512.0) as u32;
                let h = (bounds.size.height.as_f32() * scale)
                    .round()
                    .clamp(8.0, 64.0) as u32;
                cached_ramp_image(window, &ramp_for_paint, w, h)
            },
            move |bounds, image, window, _| {
                let _ = window.paint_image(
                    bounds,
                    bounds,
                    Corners::all(rail_radius),
                    image,
                    0,
                    false,
                );
            },
        )
        .size_full();

        let mut ramp_track = div()
            .id(SharedString::from(format!("{id_prefix}-bar")))
            .relative()
            .w_full()
            .h(px(hit_h))
            .flex()
            .items_center()
            .cursor(CursorStyle::PointingHand)
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(rail_h))
                    .rounded(rail_radius)
                    .overflow_hidden()
                    .bg(to_hsla(action_theme.field.bg))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(rail_radius)
                            .bg(checkerboard(
                                to_hsla(action_theme.text.muted.opacity(0.22)),
                                5.0,
                            )),
                    )
                    .child(div().absolute().inset_0().child(gradient_canvas))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(rail_radius)
                            .border_1()
                            .border_color(to_hsla(action_theme.border)),
                    ),
            )
            .on_mouse_down(MouseButton::Left, {
                let v = view.clone();
                let cell = bounds_cell;
                move |ev, _, cx| {
                    cx.stop_propagation();
                    let Some(b) = cell.get() else {
                        return;
                    };
                    let ratio = ramp_ratio_for_x(ev.position.x.as_f32(), b);
                    v.update(cx, |this, cx| {
                        let Some(mut next) = current_ramp(this, obj_id) else {
                            return;
                        };
                        if let Some(new_idx) = next.add_stop(ratio) {
                            this.nodes.color_ramp_selected_stop.insert(obj_id, new_idx);
                            this.set_node_params(obj_id, NodeParams::ColorRamp(next), false, cx);
                        }
                    });
                }
            })
            .on_drag(ColorRampStopDrag { node_id: obj_id }, |_, _, _, cx| {
                cx.new(|_| EmptyRampDragView)
            })
            .on_drag_move::<ColorRampStopDrag>({
                let v = view.clone();
                move |ev: &DragMoveEvent<ColorRampStopDrag>, _, cx: &mut App| {
                    if ev.drag(cx).node_id != obj_id {
                        return;
                    }
                    let ratio = ramp_ratio_for_x(ev.event.position.x.as_f32(), ev.bounds);
                    v.update(cx, |this, cx| {
                        let Some(mut next) = current_ramp(this, obj_id) else {
                            return;
                        };
                        let cur = this
                            .nodes
                            .color_ramp_selected_stop
                            .get(&obj_id)
                            .copied()
                            .unwrap_or(0);
                        let new_idx = next.move_stop(cur, ratio);
                        this.nodes.color_ramp_selected_stop.insert(obj_id, new_idx);
                        this.set_node_params(obj_id, NodeParams::ColorRamp(next), true, cx);
                    });
                }
            });

        for (i, stop) in ramp.stops.iter().copied().enumerate() {
            let is_sel = i == active_idx;
            let ring_color = if is_sel {
                action_theme.accent
            } else {
                action_theme.text.primary
            };
            let handle = div()
                .id(SharedString::from(format!("{id_prefix}-stop-{i}")))
                .absolute()
                .left(relative(stop.position))
                .ml(px(-thumb_size * 0.5))
                .w(px(thumb_size))
                .h(px(thumb_size))
                .p(px(action_theme.frame.radius_min))
                .rounded(thumb_radius)
                .bg(to_hsla(ring_color))
                .cursor(CursorStyle::PointingHand)
                .child(
                    div().size_full().rounded_full().overflow_hidden().child(
                        FillPreview::new(Color {
                            r: stop.r,
                            g: stop.g,
                            b: stop.b,
                            a: stop.a,
                        })
                        .radius(thumb_radius)
                        .checkerboard(true)
                        .bordered(false)
                        .fill_size()
                        .theme(action_theme.clone())
                        .density(density),
                    ),
                )
                .on_mouse_down(MouseButton::Left, {
                    let v = view.clone();
                    move |_, _, cx| {
                        cx.stop_propagation();
                        v.update(cx, |this, cx| {
                            this.nodes.color_ramp_selected_stop.insert(obj_id, i);
                            cx.notify();
                        });
                    }
                })
                .on_drag(ColorRampStopDrag { node_id: obj_id }, |_, _, _, cx| {
                    cx.new(|_| EmptyRampDragView)
                });
            ramp_track = ramp_track.child(handle);
        }

        let ramp_wrapper = div().w_full().px(px(thumb_size * 0.5)).child(ramp_track);

        // Inline Pos slider row (matches ColorPicker::gradient_slider_row "Angle" row)
        let pos_bounds_cell: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
        let pos_bounds_writer = pos_bounds_cell.clone();
        let pos_tracker = canvas(
            |bounds, _, _| bounds,
            move |bounds, _, _, _| pos_bounds_writer.set(Some(bounds)),
        );
        let pos_ratio = active_stop.position.clamp(0.0, 1.0);
        let pos_slider = div()
            .id(SharedString::from(format!("{id_prefix}-pos-slider")))
            .relative()
            .flex_1()
            .h(px(hit_h))
            .flex()
            .items_center()
            .cursor(CursorStyle::PointingHand)
            .child(div().absolute().inset_0().child(pos_tracker))
            .child(
                div()
                    .w_full()
                    .h(px(sizes.slider_rail))
                    .rounded(slider_rail_radius)
                    .overflow_hidden()
                    .bg(to_hsla(action_theme.scrollbar.track))
                    .border_1()
                    .border_color(to_hsla(action_theme.border))
                    .child(
                        div()
                            .h_full()
                            .w(relative(pos_ratio))
                            .rounded(slider_rail_radius)
                            .bg(to_hsla(action_theme.slider.active_bg)),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left(relative(pos_ratio))
                    .ml(px(-thumb_size * 0.5))
                    .w(px(thumb_size))
                    .h(px(thumb_size))
                    .rounded(thumb_radius)
                    .bg(to_hsla(action_theme.slider.thumb_bg))
                    .border_2()
                    .border_color(to_hsla(action_theme.text.primary)),
            )
            .on_mouse_down(MouseButton::Left, {
                let v = view.clone();
                let cell = pos_bounds_cell;
                move |ev, _, cx| {
                    cx.stop_propagation();
                    let Some(b) = cell.get() else {
                        return;
                    };
                    let ratio = ramp_ratio_for_x(ev.position.x.as_f32(), b);
                    v.update(cx, |this, cx| {
                        let Some(mut next) = current_ramp(this, obj_id) else {
                            return;
                        };
                        let cur = this
                            .nodes
                            .color_ramp_selected_stop
                            .get(&obj_id)
                            .copied()
                            .unwrap_or(0);
                        let new_idx = next.move_stop(cur, ratio);
                        this.nodes.color_ramp_selected_stop.insert(obj_id, new_idx);
                        this.set_node_params(obj_id, NodeParams::ColorRamp(next), true, cx);
                    });
                }
            })
            .on_drag(ColorRampPosDrag { node_id: obj_id }, |_, _, _, cx| {
                cx.new(|_| EmptyRampDragView)
            })
            .on_drag_move::<ColorRampPosDrag>({
                let v = view.clone();
                move |ev: &DragMoveEvent<ColorRampPosDrag>, _, cx: &mut App| {
                    if ev.drag(cx).node_id != obj_id {
                        return;
                    }
                    let ratio = ramp_ratio_for_x(ev.event.position.x.as_f32(), ev.bounds);
                    v.update(cx, |this, cx| {
                        let Some(mut next) = current_ramp(this, obj_id) else {
                            return;
                        };
                        let cur = this
                            .nodes
                            .color_ramp_selected_stop
                            .get(&obj_id)
                            .copied()
                            .unwrap_or(0);
                        let new_idx = next.move_stop(cur, ratio);
                        this.nodes.color_ramp_selected_stop.insert(obj_id, new_idx);
                        this.set_node_params(obj_id, NodeParams::ColorRamp(next), true, cx);
                    });
                }
            });

        let label_w = (sizes.button_md * 0.95).round();
        let pos_row = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(action_theme.frame.gap(FrameTier::Medium)))
            .child(
                div().flex_shrink_0().w(px(label_w)).child(
                    UiText::new("Pos")
                        .xs()
                        .secondary()
                        .nowrap()
                        .theme(action_theme.clone()),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(thumb_size * 0.5))
                    .child(pos_slider),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(sizes.button_md + sizes.inset_icon_compact))
                    .flex()
                    .justify_end()
                    .child(
                        UiText::new(format!("{:.0}%", pos_ratio * 100.0))
                            .xs()
                            .mono()
                            .muted()
                            .nowrap()
                            .theme(action_theme.clone()),
                    ),
            );

        let ramp_frame = Frame::medium()
            .surface(SurfaceKind::Field)
            .bordered(true)
            .fill_width()
            .theme(action_theme.clone())
            .density(density)
            .child(header_row)
            .child(ramp_wrapper)
            .child(pos_row);

        card = card.child(NodeField::custom("ramp_editor", ramp_frame));

        // 2. Color mode + Interpolation / Hue interpolation dropdowns
        let mode_dd = NodeField::dropdown_options(
            "color_mode",
            ColorRampColorMode::ALL
                .iter()
                .map(|m| DropdownOption::new(m.as_str(), m.label()))
                .collect(),
            Some(SharedString::from(ramp.color_mode.as_str())),
        )
        .show_label(false)
        .tooltip("Color interpolation mode")
        .on_select({
            let v = view.clone();
            move |val, _, cx| {
                let Some(next_mode) = ColorRampColorMode::parse(val.as_ref()) else {
                    return;
                };
                v.update(cx, |this, cx| {
                    let Some(mut next) = current_ramp(this, obj_id) else {
                        return;
                    };
                    next.color_mode = next_mode;
                    this.set_node_params(obj_id, NodeParams::ColorRamp(next), false, cx);
                });
            }
        });

        let interp_dd = if ramp.color_mode == ColorRampColorMode::Rgb {
            NodeField::dropdown_options(
                "interpolation",
                ColorRampInterpolation::ALL
                    .iter()
                    .map(|m| DropdownOption::new(m.as_str(), m.label()))
                    .collect(),
                Some(SharedString::from(ramp.interpolation.as_str())),
            )
            .show_label(false)
            .tooltip("Interpolation curve")
            .on_select({
                let v = view.clone();
                move |val, _, cx| {
                    let Some(next_interp) = ColorRampInterpolation::parse(val.as_ref()) else {
                        return;
                    };
                    v.update(cx, |this, cx| {
                        let Some(mut next) = current_ramp(this, obj_id) else {
                            return;
                        };
                        next.interpolation = next_interp;
                        this.set_node_params(obj_id, NodeParams::ColorRamp(next), false, cx);
                    });
                }
            })
        } else {
            NodeField::dropdown_options(
                "hue_interpolation",
                ColorRampHueInterpolation::ALL
                    .iter()
                    .map(|m| DropdownOption::new(m.as_str(), m.label()))
                    .collect(),
                Some(SharedString::from(ramp.hue_interpolation.as_str())),
            )
            .show_label(false)
            .tooltip("Hue interpolation direction")
            .on_select({
                let v = view.clone();
                move |val, _, cx| {
                    let Some(next_hue) = ColorRampHueInterpolation::parse(val.as_ref()) else {
                        return;
                    };
                    v.update(cx, |this, cx| {
                        let Some(mut next) = current_ramp(this, obj_id) else {
                            return;
                        };
                        next.hue_interpolation = next_hue;
                        this.set_node_params(obj_id, NodeParams::ColorRamp(next), false, cx);
                    });
                }
            })
        };

        card = card.child(
            NodeField::row("ramp_modes")
                .child(mode_dd)
                .child(interp_dd),
        );

        // 3. Active stop color
        let palette = self.themes.custom_palette_colors();
        card = card.child(
            NodeField::color(
                "stop_color",
                Color {
                    r: active_stop.r,
                    g: active_stop.g,
                    b: active_stop.b,
                    a: active_stop.a,
                },
            )
            .socket_key(None)
            .label("Color")
            .tooltip("Selected stop color")
            .custom_colors(palette)
            .on_add_color({
                let v = view.clone();
                move |next, _, cx| {
                    v.update(cx, |this, cx| {
                        if this.themes.add_palette_color(next) {
                            cx.notify();
                        }
                    });
                }
            })
            .on_remove_color({
                let v = view.clone();
                move |next, _, cx| {
                    v.update(cx, |this, cx| {
                        if this.themes.remove_palette_color(next) {
                            cx.notify();
                        }
                    });
                }
            })
            .on_change({
                let v = view.clone();
                move |next_col, _, cx| {
                    v.update(cx, |this, cx| {
                        let Some(mut next) = current_ramp(this, obj_id) else {
                            return;
                        };
                        let cur = this
                            .nodes
                            .color_ramp_selected_stop
                            .get(&obj_id)
                            .copied()
                            .unwrap_or(0)
                            .min(next.stops.len().saturating_sub(1));
                        if let Some(stop) = next.stops.get_mut(cur) {
                            stop.r = next_col.r;
                            stop.g = next_col.g;
                            stop.b = next_col.b;
                            stop.a = next_col.a;
                        }
                        this.set_node_params(obj_id, NodeParams::ColorRamp(next), true, cx);
                    });
                }
            }),
        );

        // 4. Factor slider (bound to SocketKey::FACTOR)
        let eff_factor = effective_scalar_input(doc, obj_id, SocketKey::FACTOR, ramp.factor);
        card = card.child(
            NodeField::float(SocketKey::FACTOR.as_str(), eff_factor, 0.0..=1.0)
                .label("Factor")
                .step(0.01)
                .precision(3)
                .slider(true)
                .on_change({
                    let v = view.clone();
                    move |val, _, cx| {
                        v.update(cx, |this, cx| {
                            let Some(mut next) = current_ramp(this, obj_id) else {
                                return;
                            };
                            next.factor = val;
                            this.set_node_params(obj_id, NodeParams::ColorRamp(next), true, cx);
                        });
                    }
                }),
        );

        card
    }
}
