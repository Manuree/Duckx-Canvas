//! Node UI rendering inside `CanvasWorkspace`:
//! - Fixed top-docked Node `ObjectBar` (`Pull Socket` + category dropdowns)
//! - Shared Pull Socket icon button for any object's `ObjectBar`
//! - Wire rendering + hover/slash-cut highlight + non-node `NodeSocketOverlay`s + interactive `NodeCard`s
//! - Compact minimal icon controls and anchored popovers for Output Image
//! - `SocketPicker` popovers for click-pick-click wiring (`PickingOutput` -> `CarryingWire` -> `PickingInput`)

use std::cell::Cell;
use std::rc::Rc;

use duckx_core::{
    AxialFringe, BlankBackground, BlankGradient, BlankGradientStop, BlankUnit, BlendLayer,
    BlendMode, BokehShape, ChannelMode, ClampMode, ColorRampColorMode, ColorRampHueInterpolation,
    ColorRampInterpolation, ColorRampParams, CompareDataType, CompareOp, CompareVecMode,
    CustomNodeData, CustomParamKind, FilterMode,
    GroupPortValue, LensEffects, LogicOp, MAX_BLEND_LAYER_NAME_LEN, MAX_BLEND_LAYERS,
    MAX_CUSTOM_CHANNEL_NAME_LEN, MAX_CUSTOM_CHANNELS, MapRangeInterpolation, MathOp, NodeCategory,
    NodeKind, NodeParams, NodePayload, NoiseColorMode, NoiseDimension, NoiseFractal, NoiseKind,
    NoiseMetric, NoiseParams, ObjectId, OutputImageFormat, Payload, PreviewResolution,
    RASTER_SCALE_MAX, RASTER_SCALE_MIN, ResizeFilter, ResizeFit, SocketDir, SocketKey, SocketType,
    TILE_COUNT_MAX, TILE_COUNT_MIN, TileSizeMode, ToolKind, Vec2, VectorMathOp, VectorSpace,
    VectorXyMode, WorleyFeature, default_blend_layer_name, default_custom_channel_name,
    eval_clamp, eval_map_range, nearest_node_group_parent, next_blend_layer_name,
    next_custom_channel_name, resolved_blend_layer_name, tile_count_from_number, tile_output_size,
};
use gpui::{
    AnyElement, Bounds, Context, CursorStyle, DispatchPhase, ElementId, InteractiveElement,
    IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point,
    SharedString, Size, Styled, canvas, deferred, div, point, px, size,
};
use gpui_duckx::{
    Button, CanvasGesture, ClampedImage, Color, ColorFill, Density, DropdownItem, DropdownOption,
    Frame, FrameTier, GradientStop, Icon, LinearGradient, NodeCard, NodeColor, NodeConnectFlow,
    NodeField,
    NodeFileFilter, NodeFloat, NodeFlowState, NodeSocketOverlay, NodeStatusKind, NodeWireCut,
    NumberInput, ObjectBar, ObjectBarItem, Popover, PopoverPlacement, SegmentedOption,
    SocketDirectionUi, SocketPicker, SocketTypeUi, Submenu, SubmenuItem, Switch, Text as UiText,
    Theme, WireCutOverlay, WirePreview, WireTooltip, WireTooltipHorizontal, canvas_safe_insets,
    socket_picker_at_cursor, socket_picker_height, socket_picker_position, wire_bezier_point,
    wire_tooltip_height, wire_tooltip_placement,
};

use super::nodes::{
    NodeToolMode, OutputPopoverKind, SinkEvalUiState, driven_sources_ui, effective_scalar_input,
    node_wire_anchor, object_screen_bounds, object_sockets_ui, resolve_auto_save_path,
    socket_display_label, socket_type_to_ui,
};
use super::{Editor, core_rgba, ui_color};
use gpui_duckx::desktop::node_card::NodeFrameResize;

use crate::project::object_key;

mod bar;
mod card;
mod card_ai;
mod card_bool;
mod card_color_ramp;
mod card_math;
mod card_params_a;
mod card_params_b;
mod card_photo_color;
mod card_photo_effects;
mod card_photo_tone;
mod card_reroute;
mod card_text;
mod model_info;
mod card_tile;
mod pin;
mod popovers;
mod scope_view;

pub(crate) use card::node_name_edit_spec;

pub(super) struct NodeCardParamCtx<'a> {
    pub obj_id: ObjectId,
    pub node: &'a NodePayload,
    pub doc: &'a duckx_core::Document,
    pub view: &'a gpui::Entity<Editor>,
    pub stage_bounds: &'a Rc<Cell<Option<Bounds<Pixels>>>>,
    pub zoom: f32,
    pub card_width: f32,
    /// Preview height for a pinned image card. `None` on canvas cards.
    pub pin_preview: Option<f32>,
    pub prompt_focused: bool,
    pub prompt_focus_handle: Option<gpui::FocusHandle>,
    pub theme: &'a Theme,
    pub density: Density,
}

pub(super) fn wire_insert_marker(
    from: Point<Pixels>,
    to: Point<Pixels>,
    theme: &Theme,
    density: Density,
) -> AnyElement {
    let mid = wire_bezier_point(from, to, 0.5);
    let icon_xs = theme.control_sizes(density).icon_xs;
    let half = icon_xs * 0.5;
    div()
        .absolute()
        .left(mid.x - px(half))
        .top(mid.y - px(half))
        .child(
            Icon::new("plus")
                .size(px(icon_xs))
                .color(theme.accent)
                .theme(theme.clone())
                .density(density),
        )
        .into_any_element()
}

pub(super) fn to_stage_point(
    global_pos: Point<Pixels>,
    stage_bounds: &Rc<Cell<Option<Bounds<Pixels>>>>,
) -> Point<Pixels> {
    match stage_bounds.get() {
        Some(b) => point(global_pos.x - b.origin.x, global_pos.y - b.origin.y),
        None => global_pos,
    }
}

pub(super) fn to_stage_vec2(
    global_pos: Point<Pixels>,
    stage_bounds: &Rc<Cell<Option<Bounds<Pixels>>>>,
) -> Vec2 {
    let local = to_stage_point(global_pos, stage_bounds);
    Vec2::new(local.x.as_f32(), local.y.as_f32())
}

pub(super) struct SocketMenuSafeArea<'a> {
    pub stage_size: Size<Pixels>,
    pub theme: &'a Theme,
    pub density: Density,
    pub docked_bar: bool,
    pub assets_open: bool,
}

pub(super) fn socket_menu_origin(
    cursor: Point<Pixels>,
    row_count: usize,
    picker_w: Pixels,
    area: &SocketMenuSafeArea<'_>,
) -> Point<Pixels> {
    let insets = canvas_safe_insets(
        area.theme,
        area.density,
        area.docked_bar,
        area.assets_open,
        !area.assets_open,
        true,
    );
    let safe = Bounds::new(
        point(insets.left, insets.top),
        size(
            (area.stage_size.width - insets.left - insets.right).max(px(0.0)),
            (area.stage_size.height - insets.top - insets.bottom).max(px(0.0)),
        ),
    );
    let picker_h = socket_picker_height(row_count, area.theme, area.density);
    let top = if cursor.y + picker_h > safe.bottom() {
        cursor.y - picker_h - px(20.0)
    } else {
        cursor.y
    };
    socket_picker_at_cursor(point(cursor.x, top), size(picker_w, picker_h), safe)
}

pub(super) fn node_key(id: ObjectId) -> String {
    object_key(id.index(), id.generation())
}

/// Back-to-front paint order for node cards.
///
/// Unselected cards keep their incoming order. Selected cards move to the end
/// and keep their relative order, so a selected node always paints above the
/// others.
pub(super) fn node_card_paint_order<T>(
    items: impl IntoIterator<Item = (ObjectId, T)>,
    selected: impl Fn(ObjectId) -> bool,
) -> Vec<(ObjectId, T)> {
    let mut back = Vec::new();
    let mut front = Vec::new();
    for (id, item) in items {
        if selected(id) {
            front.push((id, item));
        } else {
            back.push((id, item));
        }
    }
    back.extend(front);
    back
}

pub(super) fn blank_params(
    dims: (f32, f32),
    unit: BlankUnit,
    ppi: f32,
    background: BlankBackground,
    rgb: (f32, f32, f32),
    gradient: BlankGradient,
) -> NodeParams {
    let (width, height) = dims;
    let (r, g, b) = rgb;
    NodeParams::Blank {
        width,
        height,
        unit,
        ppi,
        background,
        r,
        g,
        b,
        gradient,
    }
}

pub(super) fn blank_gradient_to_linear(gradient: &BlankGradient) -> LinearGradient {
    LinearGradient::new(
        gradient.angle,
        gradient
            .stops
            .iter()
            .map(|stop| {
                let r = stop.r.round().clamp(0.0, 255.0) as u8;
                let g = stop.g.round().clamp(0.0, 255.0) as u8;
                let b = stop.b.round().clamp(0.0, 255.0) as u8;
                let a = if stop.a.is_finite() {
                    stop.a.clamp(0.0, 1.0)
                } else {
                    1.0
                };
                GradientStop::new(stop.position, Color::rgba8(r, g, b, a))
            })
            .collect(),
    )
}

pub(super) fn linear_to_blank_gradient(gradient: &LinearGradient) -> BlankGradient {
    BlankGradient {
        angle: gradient.angle,
        stops: gradient
            .stops
            .iter()
            .map(|stop| {
                let [r, g, b] = stop.color.to_rgb8();
                BlankGradientStop {
                    position: stop.position,
                    r: r as f32,
                    g: g as f32,
                    b: b as f32,
                    a: stop.color.a,
                }
            })
            .collect(),
    }
}

/// Stores a length typed in the resolved unit back into the authored unit.
///
/// Uses the same pixel count the card displayed, so a wired resolution does not
/// change the stored length on the way back.
pub(super) fn blank_length_to_stored(
    typed: f32,
    shown: BlankUnit,
    stored: BlankUnit,
    shown_ppi: f32,
    stored_ppi: f32,
) -> f32 {
    if shown == stored {
        typed
    } else {
        let pixels = shown.pixel_edge(typed, shown_ppi) as f32;
        stored.from_pixels(pixels, stored_ppi)
    }
}

pub(super) fn resize_image_params(
    filter: ResizeFilter,
    fit: ResizeFit,
    width: u32,
    height: u32,
    scale: f32,
    long_edge: u32,
    lock_ratio: bool,
) -> NodeParams {
    NodeParams::ResizeImage {
        filter,
        fit,
        width,
        height,
        scale,
        long_edge,
        lock_ratio,
    }
}

pub(super) fn enum_dropdown_options<'a, T: Copy + 'a>(
    items: impl IntoIterator<Item = &'a T>,
    as_str: impl Fn(T) -> &'static str,
    label: impl Fn(T) -> &'static str,
) -> Vec<DropdownOption> {
    items
        .into_iter()
        .map(|&item| DropdownOption::new(as_str(item), label(item)))
        .collect()
}

pub(super) fn scalar_display(val: Option<duckx_core::ScalarValue>) -> String {
    match val {
        Some(duckx_core::ScalarValue::Number(n)) => format!("{n:.2}"),
        Some(duckx_core::ScalarValue::Bool(b)) => b.to_string(),
        Some(duckx_core::ScalarValue::Text(s)) => s,
        Some(duckx_core::ScalarValue::Vec2(x, y)) => format!("{x:.2}, {y:.2}"),
        None => "—".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn oid(index: u32) -> ObjectId {
        ObjectId::from_parts(index, 1).unwrap()
    }

    #[test]
    fn selected_nodes_paint_after_unselected_and_keep_relative_order() {
        let items = [(oid(1), "a"), (oid(2), "b"), (oid(3), "c"), (oid(4), "d")];
        let selected = [oid(1), oid(3)];
        let order = node_card_paint_order(items, |id| selected.contains(&id));
        assert_eq!(
            order,
            vec![(oid(2), "b"), (oid(4), "d"), (oid(1), "a"), (oid(3), "c")]
        );
    }

    #[test]
    fn paint_order_is_unchanged_when_nothing_is_selected() {
        let items = [(oid(1), ()), (oid(2), ())];
        let order = node_card_paint_order(items, |_| false);
        assert_eq!(order, vec![(oid(1), ()), (oid(2), ())]);
    }
}
